//! Changes to markups, made on a thread of their own so that pages are drawn meanwhile: in a long
//! PDF one takes seconds. The worker only gets the change ready and loads the copy that was made.

use super::{Command, Reply};
use crate::doc::SourceId;
use crate::engine::{Library, MadeMarkup, MarkupChange, Opened, Way};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Weak;
use std::sync::mpsc::Sender;

/// A change to the markups of source `source`, for tab `tab`.
pub struct Making {
    pub tab: u64,
    pub source: SourceId,
    pub change: MarkupChange,
    pub way: Way,
}

/// Starts to make a change. The thread sends the worker `Command::Made` through `commands`. Returns
/// the reply when the change cannot be made.
pub(super) fn start(library: &mut Library, making: Making, commands: &Weak<Sender<Command>>) -> Option<Reply> {
    library.wake([making.source]);
    let (tab, from) = (making.tab, making.source);
    let started = library
        .markup_job(making.source, &making.change, making.way)
        .and_then(|job| {
            // The app has closed when the commands have no sender left.
            let Some(commands) = commands.upgrade() else {
                return Ok(());
            };
            let make = move || {
                let made = catch_unwind(AssertUnwindSafe(|| job.run()));
                let made = made.unwrap_or_else(|_| Err("The PDF is damaged.".into()));
                let _ = commands.send(Command::Made { making, made });
            };
            let thread = std::thread::Builder::new().name("markup".into());
            thread.spawn(make).map(|_| ()).map_err(|e| e.to_string())
        });
    let error = started.err()?;
    Some(Reply::Changed {
        tab,
        from,
        result: Err(error),
    })
}

/// Loads the copy that was made. A PDF that cannot be added to is written again as a whole, which
/// is the last way there is. Returns the reply once the change is made or has failed.
pub(super) fn finish(
    library: &mut Library,
    making: Making,
    made: Result<MadeMarkup, String>,
    commands: &Weak<Sender<Command>>,
) -> Option<Reply> {
    let result: Result<Opened, String> = made.and_then(|made| library.open_made(made));
    if result.is_err() && making.way == Way::Append {
        let way = Way::Rewrite;
        return start(library, Making { way, ..making }, commands);
    }
    Some(Reply::Changed {
        tab: making.tab,
        from: making.source,
        result,
    })
}
