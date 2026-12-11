//! Runs the [`Library`] on its own thread.
//!
//! Commands (open, save, close) go through a channel and are handled in order. Page renders use
//! a shared "wanted" list instead: the UI replaces it every frame with the pages it needs now,
//! so pages the user has scrolled past are never rendered.
//!
//! Work runs in this order: commands, then wanted renders, then text reads, then one page of a
//! print job.

mod print;

pub use print::PrintEnd;

use crate::doc::{PageRef, SourceId};
use crate::engine::{Change, Field, Library, Opened, PageSize, Spot};
use crate::print::Printer;
use crate::text::PageText;
use eframe::egui::ColorImage;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};

/// A page render at a pixel width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RenderKey {
    pub page: PageRef,
    pub width: u32,
}

pub enum Command {
    Open(PathBuf),
    Save {
        tab: u64,
        pages: Vec<PageRef>,
        path: PathBuf,
    },
    Close(Vec<SourceId>),
    /// Move sources that only undo or redo can reach out of memory, when nothing else waits.
    /// Anything that needs one later loads it again.
    Park(Vec<SourceId>),
    /// Read the text of a page.
    Text {
        source: SourceId,
        index: u32,
    },
    /// Read the form fields of a page.
    Fields {
        source: SourceId,
        index: u32,
    },
    /// Find the places to sign on a page.
    Spots {
        source: SourceId,
        index: u32,
    },
    /// Make a changed copy of source `source` for tab `tab`, such as one with a field filled in.
    Change {
        tab: u64,
        source: SourceId,
        change: Change,
    },
    /// Make a one-page blank PDF of `size`, to insert at `place` in tab `tab`.
    Blank {
        tab: u64,
        place: Placement,
        size: PageSize,
    },
    /// Print `pages`, a copy of the page list taken when the user confirmed the print dialog.
    /// The printer's job has started (`Printer::begin`). Setting `cancel` stops the job before
    /// its next page. A new job replaces a running one.
    Print {
        pages: Vec<PageRef>,
        printer: Box<dyn Printer>,
        cancel: Arc<AtomicBool>,
    },
    /// The wanted list changed.
    Wake,
}

/// Where a blank page goes: next to a page, found again by what it is and not only where it is,
/// because the list of pages may change while the worker works. Turns do not count.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub source: SourceId,
    pub index: u32,
    /// Where the page was when it was selected, and a fingerprint of the page list then. While
    /// the list is the same, the position tells copies of the same page apart.
    pub position: usize,
    pub list: u64,
    pub after: bool,
}

/// Why a file did not open.
#[derive(Debug)]
pub struct OpenFailure {
    pub message: String,
    /// The file or its folder is not there.
    pub missing: bool,
}

pub enum Reply {
    /// A file opened. The path is the file's canonical path, which the UI uses to tell whether
    /// a tab shows the file already, without touching the file system itself.
    Opened {
        path: PathBuf,
        result: Result<(PathBuf, Opened), OpenFailure>,
    },
    Saved {
        tab: u64,
        path: PathBuf,
        /// The canonical path of the saved file, when it could be found.
        canonical: Option<PathBuf>,
        result: Result<(), String>,
    },
    Text {
        source: SourceId,
        index: u32,
        result: Result<PageText, String>,
    },
    Blank {
        tab: u64,
        place: Placement,
        result: Result<Opened, String>,
    },
    Fields {
        source: SourceId,
        index: u32,
        result: Result<Vec<Field>, String>,
    },
    Spots {
        source: SourceId,
        index: u32,
        result: Result<Vec<Spot>, String>,
    },
    /// The changed copy of source `from` that tab `tab` asked for.
    Changed {
        tab: u64,
        from: SourceId,
        result: Result<Opened, String>,
    },
    /// The print job is about to print page `page` of `of`.
    Printing {
        page: usize,
        of: usize,
    },
    Printed(PrintEnd),
}

#[derive(Default)]
struct Renders {
    wanted: Vec<RenderKey>,
    in_flight: Option<RenderKey>,
    done: Vec<(RenderKey, Result<ColorImage, String>)>,
}

pub struct Worker {
    commands: Sender<Command>,
    replies: Receiver<Reply>,
    renders: Arc<Mutex<Renders>>,
    last_wanted: Vec<RenderKey>,
}

impl Worker {
    /// Starts the worker thread. `notify` is called whenever a result is ready.
    pub fn start(notify: impl Fn() + Send + 'static) -> Result<Self, String> {
        let (commands, command_rx) = channel();
        let (reply_tx, replies) = channel();
        let (ready_tx, ready_rx) = channel();
        let renders = Arc::new(Mutex::new(Renders::default()));
        let shared = renders.clone();
        std::thread::Builder::new()
            .name("pdfium".into())
            .spawn(move || match Library::new() {
                Ok(library) => {
                    let _ = ready_tx.send(Ok(()));
                    run(library, &command_rx, &reply_tx, &shared, &notify);
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            })
            .map_err(|e| e.to_string())?;
        ready_rx.recv().map_err(|e| e.to_string())??;
        Ok(Self {
            commands,
            replies,
            renders,
            last_wanted: Vec::new(),
        })
    }

    pub fn send(&self, command: Command) {
        // The worker thread lives as long as the app, so a failed send cannot be recovered.
        let _ = self.commands.send(command);
    }

    pub fn replies(&self) -> impl Iterator<Item = Reply> + '_ {
        self.replies.try_iter()
    }

    /// Takes finished renders and replaces the wanted list with `wanted`, minus pages that are
    /// finished or being rendered. Both happen under one lock, so a page is never rendered twice.
    /// The caller filters out pages it already has.
    pub fn exchange(&mut self, wanted: Vec<RenderKey>) -> Vec<(RenderKey, Result<ColorImage, String>)> {
        let mut renders = self.renders.lock().unwrap_or_else(|e| e.into_inner());
        let done: Vec<_> = renders.done.drain(..).collect();
        let in_flight = renders.in_flight;
        let wanted: Vec<RenderKey> = wanted
            .into_iter()
            .filter(|k| Some(*k) != in_flight && !done.iter().any(|(d, _)| d == k))
            .collect();
        if wanted != self.last_wanted {
            renders.wanted.clone_from(&wanted);
            self.last_wanted = wanted;
            drop(renders);
            self.send(Command::Wake);
        }
        done
    }
}

fn run(
    mut library: Library,
    commands: &Receiver<Command>,
    replies: &Sender<Reply>,
    renders: &Mutex<Renders>,
    notify: &dyn Fn(),
) {
    let mut background = Background::default();
    loop {
        loop {
            match commands.try_recv() {
                Ok(command) => background.take(&mut library, command, replies, notify),
                Err(TryRecvError::Empty) => break,
                // The app has closed. A running print job is aborted as it drops.
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if render_next(&mut library, renders, notify) || background.step(&mut library, replies, notify) {
            continue;
        }
        match commands.recv() {
            Ok(command) => background.take(&mut library, command, replies, notify),
            Err(_) => return,
        }
    }
}

/// Renders the first wanted page, if any. Returns false when no page is wanted.
fn render_next(library: &mut Library, renders: &Mutex<Renders>, notify: &dyn Fn()) -> bool {
    let next = {
        let mut r = renders.lock().unwrap_or_else(|e| e.into_inner());
        let next = (!r.wanted.is_empty()).then(|| r.wanted.remove(0));
        r.in_flight = next;
        next
    };
    let Some(key) = next else { return false };
    library.wake([key.page.source]);
    // The pixel conversion runs here, not on the UI thread: it is slow for large pages.
    let result = library
        .render(key.page, key.width)
        .map(|b| ColorImage::from_rgba_unmultiplied([b.width, b.height], &b.rgba));
    let mut r = renders.lock().unwrap_or_else(|e| e.into_inner());
    r.done.push((key, result));
    r.in_flight = None;
    drop(r);
    notify();
    true
}

/// Work that waits until no page is waiting to be drawn: text, field and place-to-sign reads,
/// then a print job.
#[derive(Default)]
struct Background {
    /// One read at a time, the newest first: after a long scroll, the pages in view were
    /// asked for last.
    texts: VecDeque<Command>,
    print: Option<print::Job>,
    /// Sources to park, one per turn.
    parks: Vec<SourceId>,
}

impl Background {
    fn take(&mut self, library: &mut Library, command: Command, replies: &Sender<Reply>, notify: &dyn Fn()) {
        match command {
            Command::Text { .. } | Command::Fields { .. } | Command::Spots { .. } => self.texts.push_back(command),
            Command::Print { pages, printer, cancel } => self.print = Some(print::Job::new(pages, printer, cancel)),
            Command::Park(ids) => self.parks.extend(ids),
            _ => handle(library, command, replies, notify),
        }
    }

    /// Reads the text of one page, prints one page, or parks one source. Returns false when
    /// there is nothing to do.
    fn step(&mut self, library: &mut Library, replies: &Sender<Reply>, notify: &dyn Fn()) -> bool {
        if let Some(reply) = self.texts.pop_back().and_then(|command| read_page(library, command)) {
            let _ = replies.send(reply);
            notify();
            return true;
        }
        let Some(job) = &mut self.print else {
            return self.parks.pop().map(|id| library.park(id)).is_some();
        };
        library.wake(job.next_page().map(|page| page.source));
        let send = |reply| {
            let _ = replies.send(reply);
            notify();
        };
        if let Some(end) = job.step(library, |page, of| send(Reply::Printing { page, of })) {
            self.print = None;
            send(Reply::Printed(end));
        }
        true
    }
}

fn handle(library: &mut Library, command: Command, replies: &Sender<Reply>, notify: &dyn Fn()) {
    let reply = match command {
        Command::Open(path) => {
            let result = open_file(library, &path);
            Reply::Opened { path, result }
        }
        Command::Save { tab, pages, path } => {
            library.wake(pages.iter().map(|page| page.source));
            let result = library.save(&pages, &path);
            let canonical = result.as_ref().ok().and_then(|()| std::fs::canonicalize(&path).ok());
            Reply::Saved {
                tab,
                path,
                canonical,
                result,
            }
        }
        Command::Change { tab, source, change } => {
            library.wake([source]);
            Reply::Changed {
                tab,
                from: source,
                result: library.change(source, &change),
            }
        }
        Command::Blank { tab, place, size } => {
            let result = library.blank_pdf(&[size]).and_then(|bytes| library.open_bytes(bytes));
            Reply::Blank { tab, place, result }
        }
        Command::Close(ids) => {
            for id in ids {
                library.close(id);
            }
            return;
        }
        // Page reads and print jobs go to `Background`.
        Command::Text { .. }
        | Command::Fields { .. }
        | Command::Spots { .. }
        | Command::Print { .. }
        | Command::Park(_)
        | Command::Wake => return,
    };
    let _ = replies.send(reply);
    notify();
}

/// Reads the text, the form fields or the places to sign of a page.
fn read_page(library: &mut Library, command: Command) -> Option<Reply> {
    if let Command::Text { source, .. } | Command::Fields { source, .. } | Command::Spots { source, .. } = command {
        library.wake([source]);
    }
    let library = &*library;
    Some(match command {
        Command::Text { source, index } => Reply::Text {
            source,
            index,
            result: library.text(source, index),
        },
        Command::Fields { source, index } => Reply::Fields {
            source,
            index,
            result: library.fields(source, index),
        },
        Command::Spots { source, index } => Reply::Spots {
            source,
            index,
            result: library.spots(source, index),
        },
        _ => return None,
    })
}

/// Reads and loads a file, and finds its canonical path. File system calls live here, on the
/// worker thread, never in the window.
fn open_file(library: &mut Library, path: &Path) -> Result<(PathBuf, Opened), OpenFailure> {
    let bytes = std::fs::read(path).map_err(|error| OpenFailure {
        message: format!("Could not read the file: {error}"),
        missing: error.kind() == std::io::ErrorKind::NotFound,
    })?;
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let opened = library.open_bytes(bytes).map_err(|message| OpenFailure {
        message,
        missing: false,
    })?;
    library.keep_mark(opened.id, path);
    Ok((canonical, opened))
}
