//! Writes settings changes on a thread of their own.
//!
//! The settings file can be on a slow or redirected folder, so the window never waits for it.
//! The changes go through one channel and are written in the order they were made.

use crate::settings::{Change, update_file};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// How long closing the window waits for changes that are still being written.
const WAIT_AT_EXIT: Duration = Duration::from_secs(2);

pub struct SettingsWriter {
    changes: Option<Sender<Change>>,
    /// Messages about changes that could not be written.
    problems: Receiver<String>,
    finished: Receiver<()>,
}

impl SettingsWriter {
    /// `wake` is called after a change could not be written, so the window shows the message.
    pub fn start(path: PathBuf, wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (changes, queue) = channel::<Change>();
        let (problem_sender, problems) = channel();
        let (finished_sender, finished) = channel();
        std::thread::Builder::new().name("settings".into()).spawn(move || {
            for change in queue {
                if let Err(error) = update_file(&path, &change) {
                    let _ = problem_sender.send(format!("Could not save your settings. {error}"));
                    wake();
                }
            }
            let _ = finished_sender.send(());
        })?;
        Ok(Self {
            changes: Some(changes),
            problems,
            finished,
        })
    }

    pub fn send(&self, change: Change) {
        if let Some(changes) = &self.changes {
            // The thread ends only when this sender is dropped.
            let _ = changes.send(change);
        }
    }

    pub fn problems(&self) -> impl Iterator<Item = String> + '_ {
        self.problems.try_iter()
    }
}

impl Drop for SettingsWriter {
    /// Gives the thread a moment to write what is queued, so a change made just before the
    /// window closes is not lost. A folder that does not answer cannot keep the window open.
    fn drop(&mut self) {
        self.changes = None;
        let _ = self.finished.recv_timeout(WAIT_AT_EXIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::TempDir;
    use crate::settings::TabsAt;

    #[test]
    fn a_change_that_cannot_be_written_wakes_the_window_to_say_so() {
        let dir = TempDir::new("writer-fails");
        // The settings folder would be a file, so the write fails.
        let blocker = dir.path().join("Folio");
        std::fs::write(&blocker, b"").unwrap();
        let (woke, wakes) = channel();
        let writer = SettingsWriter::start(blocker.join("settings.txt"), move || {
            let _ = woke.send(());
        })
        .unwrap();
        writer.send(Change::SetTabs(TabsAt::Right));
        wakes
            .recv_timeout(Duration::from_secs(10))
            .expect("the window is woken");
        assert_eq!(writer.problems().count(), 1);
    }
}
