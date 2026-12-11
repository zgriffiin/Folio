//! Reads and writes the signers file, and reads uploaded pictures, on threads of their own, so
//! the window never waits for the disk. Follows `settings_writer.rs`.

use crate::signers::{self, Picture, Signers};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long closing the window waits for signers that are still being written.
const WAIT_AT_EXIT: Duration = Duration::from_secs(3);

/// What loading the file found: `Ok(None)` when there is no file yet.
pub type Loaded = Result<Option<Signers>, String>;

/// Starts reading the signers file. `wake` is called when it is read.
pub fn load(path: PathBuf, wake: impl Fn() + Send + 'static) -> Receiver<Loaded> {
    let (sender, loaded) = channel();
    let started = std::thread::Builder::new().name("signers-load".into()).spawn({
        let sender = sender.clone();
        move || {
            let _ = sender.send(signers::load(&path));
            wake();
        }
    });
    if let Err(error) = started {
        let _ = sender.send(Err(error.to_string()));
    }
    loaded
}

/// Starts reading a picture file. `wake` is called when it is read.
pub fn read_picture(path: PathBuf, wake: impl Fn() + Send + 'static) -> Receiver<Result<Picture, String>> {
    let (sender, read) = channel();
    let started = std::thread::Builder::new().name("signers-picture".into()).spawn({
        let sender = sender.clone();
        move || {
            let _ = sender.send(picture_file(&path));
            wake();
        }
    });
    if let Err(error) = started {
        let _ = sender.send(Err(error.to_string()));
    }
    read
}

fn picture_file(path: &std::path::Path) -> Result<Picture, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    // Refused before it is read, so a huge file is never loaded into memory.
    if size > signers::MAX_PICTURE_FILE as u64 {
        return Err("The picture is larger than 20 MB.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    signers::picture_from_bytes(&bytes)
}

pub struct SignersWriter {
    lists: Option<Sender<Signers>>,
    /// Messages about lists that could not be written.
    problems: Receiver<String>,
    finished: Receiver<()>,
}

/// Renames a signers file that could not be read to a name of its own beside it, so writing a new
/// list keeps what the file holds: the problem may have been brief and the file whole.
fn set_aside(path: &Path) -> Result<(), String> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let aside = path.with_file_name(format!("signers-unreadable-{secs}.json"));
    match std::fs::rename(path, aside) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!(
            "Folio couldn't rename your old signatures file to keep it. {e}"
        )),
        _ => Ok(()),
    }
}

impl SignersWriter {
    /// `wake` is called after a list could not be written, so the window shows the message. With
    /// `unreadable`, the file there could not be read, so it is set aside before the first write.
    pub fn start(path: PathBuf, unreadable: bool, wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (lists, queue) = channel::<Signers>();
        let (problem_sender, problems) = channel();
        let (finished_sender, finished) = channel();
        std::thread::Builder::new().name("signers-save".into()).spawn(move || {
            let mut unreadable = unreadable;
            while let Ok(list) = queue.recv() {
                // Only the newest list matters; older ones still queued are skipped.
                let list = queue.try_iter().last().unwrap_or(list);
                let set_aside = if unreadable { set_aside(&path) } else { Ok(()) };
                unreadable &= set_aside.is_err();
                if let Err(error) = set_aside.and_then(|()| signers::save(&path, &list)) {
                    let _ = problem_sender.send(format!("Couldn't save your signatures. {error}"));
                    wake();
                }
            }
            let _ = finished_sender.send(());
        })?;
        Ok(Self {
            lists: Some(lists),
            problems,
            finished,
        })
    }

    pub fn send(&self, list: Signers) {
        if let Some(lists) = &self.lists {
            // The thread ends only when this sender is dropped.
            let _ = lists.send(list);
        }
    }

    pub fn problems(&self) -> impl Iterator<Item = String> + '_ {
        self.problems.try_iter()
    }
}

impl Drop for SignersWriter {
    /// Gives the thread a moment to write what is queued, so a change made just before the
    /// window closes is not lost. A folder that does not answer cannot keep the window open.
    fn drop(&mut self) {
        self.lists = None;
        let _ = self.finished.recv_timeout(WAIT_AT_EXIT);
    }
}
