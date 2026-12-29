//! Work that waits until no page is waiting to be drawn.

use super::change::{self, Making};
use super::{Command, Reply, handle, print};
use crate::doc::SourceId;
use crate::engine::{Change, Library, Way};
use std::collections::VecDeque;
use std::sync::Weak;
use std::sync::mpsc::Sender;

/// Work that waits until no page is waiting to be drawn: reads of text, fields, places to sign
/// and markups, then a print job.
pub(super) struct Background {
    /// Where the threads that make changes send what they made.
    back: Weak<Sender<Command>>,
    /// One read at a time, the newest first: after a long scroll, the pages in view were
    /// asked for last.
    texts: VecDeque<Command>,
    print: Option<print::Job>,
    /// Sources to park, one per turn.
    parks: Vec<SourceId>,
}

impl Background {
    pub(super) fn new(back: Weak<Sender<Command>>) -> Self {
        Self {
            back,
            texts: VecDeque::new(),
            print: None,
            parks: Vec::new(),
        }
    }

    pub(super) fn take(&mut self, library: &mut Library, command: Command, replies: &Sender<Reply>, notify: &dyn Fn()) {
        match command {
            Command::Text { .. } | Command::Fields { .. } | Command::Spots { .. } | Command::Markups { .. } => {
                self.texts.push_back(command);
            }
            Command::Print { pages, printer, cancel } => self.print = Some(print::Job::new(pages, printer, cancel)),
            Command::Park(ids) => self.parks.extend(ids),
            Command::Change {
                tab,
                source,
                change: Change::Markup(change),
            } => {
                let making = Making {
                    tab,
                    source,
                    change,
                    way: Way::AsWritten,
                };
                answer(change::start(library, making, &self.back), replies, notify);
            }
            Command::Made { making, made } => {
                answer(change::finish(library, making, made, &self.back), replies, notify);
            }
            _ => handle(library, command, replies, notify),
        }
    }

    /// Reads the text of one page, prints one page, or parks one source. Returns false when
    /// there is nothing to do.
    pub(super) fn step(&mut self, library: &mut Library, replies: &Sender<Reply>, notify: &dyn Fn()) -> bool {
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

/// Sends `reply`, when there is one already.
fn answer(reply: Option<Reply>, replies: &Sender<Reply>, notify: &dyn Fn()) {
    if let Some(reply) = reply {
        let _ = replies.send(reply);
        notify();
    }
}

/// Reads the text, the form fields, the places to sign or the markups of a page.
fn read_page(library: &mut Library, command: Command) -> Option<Reply> {
    if let Command::Text { source, .. }
    | Command::Fields { source, .. }
    | Command::Spots { source, .. }
    | Command::Markups { source, .. } = command
    {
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
        Command::Markups { source, index } => Reply::Markups {
            source,
            index,
            result: library.markups(source, index),
        },
        _ => return None,
    })
}
