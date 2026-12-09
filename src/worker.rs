//! Runs the [`Library`] on its own thread.
//!
//! Commands (open, save, close) go through a channel and are handled in order. Page renders use
//! a shared "wanted" list instead: the UI replaces it every frame with the pages it needs now,
//! so pages the user has scrolled past are never rendered.

use crate::doc::{PageRef, SourceId};
use crate::engine::{Bitmap, Library, Opened, PageSize};
use crate::text::PageText;
use eframe::egui::ColorImage;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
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
    /// Read the text of a page.
    Text {
        source: SourceId,
        index: u32,
    },
    /// Make a one-page blank PDF of `size`, to insert at `place` in tab `tab`. The assistant's
    /// blank pages carry a ticket, so a stopped request's page is not inserted.
    Blank {
        tab: u64,
        place: Placement,
        size: PageSize,
        ticket: Option<u64>,
    },
    /// Render a page for the AI assistant. It waits, like text reads, until no page in view
    /// waits to be drawn.
    Snapshot {
        ticket: u64,
        page: PageRef,
        width: u32,
    },
    /// The wanted list changed.
    Wake,
}

/// Where a blank page goes: next to a page, found again by what it is and not only where it is,
/// because the list of pages may change while the worker works. Turns do not count.
#[derive(Clone, Copy, Debug, PartialEq)]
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
        ticket: Option<u64>,
        result: Result<Opened, String>,
    },
    Snapshot {
        ticket: u64,
        result: Result<Bitmap, String>,
    },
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
    // Text reads and assistant renders wait until no page is waiting to be drawn, one at a
    // time. The newest goes first: after a long scroll, the pages in view were asked for last.
    let mut texts: VecDeque<Command> = VecDeque::new();
    let take = |library: &mut Library, texts: &mut VecDeque<Command>, command: Command| match command {
        Command::Text { .. } | Command::Snapshot { .. } => texts.push_back(command),
        _ => handle(library, command, replies, notify),
    };
    loop {
        for command in commands.try_iter() {
            take(&mut library, &mut texts, command);
        }
        let next = {
            let mut r = renders.lock().unwrap_or_else(|e| e.into_inner());
            let next = (!r.wanted.is_empty()).then(|| r.wanted.remove(0));
            r.in_flight = next;
            next
        };
        if next.is_none()
            && let Some(command) = texts.pop_back()
        {
            handle(&mut library, command, replies, notify);
            continue;
        }
        if let Some(key) = next {
            // The pixel conversion runs here, not on the UI thread: it is slow for large pages.
            let result = library
                .render(key.page, key.width)
                .map(|b| ColorImage::from_rgba_unmultiplied([b.width, b.height], &b.rgba));
            let mut r = renders.lock().unwrap_or_else(|e| e.into_inner());
            r.done.push((key, result));
            r.in_flight = None;
            drop(r);
            notify();
            continue;
        }
        match commands.recv() {
            Ok(command) => take(&mut library, &mut texts, command),
            Err(_) => return,
        }
    }
}

fn handle(library: &mut Library, command: Command, replies: &Sender<Reply>, notify: &dyn Fn()) {
    let reply = match command {
        Command::Open(path) => {
            let result = open_file(library, &path);
            Reply::Opened { path, result }
        }
        Command::Save { tab, pages, path } => {
            let result = library.save(&pages, &path);
            let canonical = result.as_ref().ok().and_then(|()| std::fs::canonicalize(&path).ok());
            Reply::Saved {
                tab,
                path,
                canonical,
                result,
            }
        }
        Command::Text { source, index } => Reply::Text {
            source,
            index,
            result: library.text(source, index),
        },
        Command::Blank {
            tab,
            place,
            size,
            ticket,
        } => {
            let result = library.blank_pdf(&[size]).and_then(|bytes| library.open_bytes(bytes));
            Reply::Blank {
                tab,
                place,
                ticket,
                result,
            }
        }
        Command::Snapshot { ticket, page, width } => Reply::Snapshot {
            ticket,
            result: library.render(page, width),
        },
        Command::Close(ids) => {
            for id in ids {
                library.close(id);
            }
            return;
        }
        Command::Wake => return,
    };
    let _ = replies.send(reply);
    notify();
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
    Ok((canonical, opened))
}
