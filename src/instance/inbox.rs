//! Passes files from the thread that receives them to the window.
//!
//! Each batch of paths waits in a slot until the window takes it. The sender can take a batch
//! back that the window did not take in time; the window and the sender both take from the
//! same slot under one lock, so exactly one of them gets the paths. That way a file is opened
//! once: by the window that was asked, or else by the Folio that asked.

use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;

#[derive(Default)]
struct Slot {
    paths: Mutex<Option<Vec<PathBuf>>>,
    taken: Condvar,
}

impl Slot {
    fn take(&self) -> Option<Vec<PathBuf>> {
        self.paths.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// The window's end: it takes the paths that arrived.
pub struct Inbox {
    slots: Receiver<Arc<Slot>>,
    wake: Arc<OnceLock<egui::Context>>,
    closing: Arc<AtomicBool>,
}

/// The receiving thread's end: it puts paths in for the window.
#[derive(Clone)]
pub struct Postbox {
    slots: Sender<Arc<Slot>>,
    wake: Arc<OnceLock<egui::Context>>,
    closing: Arc<AtomicBool>,
}

/// One batch of paths that was posted, to learn whether the window took it.
pub struct Ticket(Arc<Slot>);

/// A connected postbox and inbox.
pub fn inbox() -> (Postbox, Inbox) {
    let (slots, queue) = channel();
    let wake = Arc::new(OnceLock::new());
    let closing = Arc::new(AtomicBool::new(false));
    (
        Postbox {
            slots,
            wake: Arc::clone(&wake),
            closing: Arc::clone(&closing),
        },
        Inbox {
            slots: queue,
            wake,
            closing,
        },
    )
}

impl Postbox {
    /// Puts `paths` in for the window and wakes it. `None` when the window is gone or is
    /// closing, which takes no paths.
    pub fn post(&self, paths: Vec<PathBuf>) -> Option<Ticket> {
        if self.closing.load(Ordering::Acquire) {
            return None;
        }
        let slot = Arc::new(Slot {
            paths: Mutex::new(Some(paths)),
            taken: Condvar::new(),
        });
        self.slots.send(Arc::clone(&slot)).ok()?;
        // Before the window exists there is nothing to wake; its first frame takes the paths.
        if let Some(ctx) = self.wake.get() {
            ctx.request_repaint();
        }
        Some(Ticket(slot))
    }
}

impl Ticket {
    /// Waits up to `limit` for the window to take the paths. When it has not, the paths are
    /// taken back, so the window never opens them, and this returns false.
    pub fn wait(self, limit: Duration) -> bool {
        let paths = self.0.paths.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut paths, _) = self
            .0
            .taken
            .wait_timeout_while(paths, limit, |paths| paths.is_some())
            .unwrap_or_else(PoisonError::into_inner);
        paths.take().is_none()
    }
}

impl Inbox {
    /// Lets the postbox wake the window when paths arrive.
    pub fn wake_with(&self, ctx: &egui::Context) {
        let _ = self.wake.set(ctx.clone());
    }

    /// Tells the postbox whether the window is closing, or asks whether to. While it is, the
    /// postbox takes no paths, so the receiver declines them at once instead of after its wait.
    pub fn set_closing(&self, closing: bool) {
        self.closing.store(closing, Ordering::Release);
    }

    /// The paths that arrived since the last call, in order; `None` when none did. It does not
    /// allocate when nothing arrived, so the window can call it every frame.
    pub fn take(&self) -> Option<Vec<PathBuf>> {
        let mut all: Option<Vec<PathBuf>> = None;
        for slot in self.slots.try_iter() {
            if let Some(paths) = slot.take() {
                all.get_or_insert_with(Vec::new).extend(paths);
            }
            slot.taken.notify_all();
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_window_takes_what_was_posted_in_order() {
        let (postbox, inbox) = inbox();
        assert!(inbox.take().is_none());
        let first = postbox.post(paths(&["a"])).unwrap();
        let second = postbox.post(paths(&["b", "c"])).unwrap();
        assert_eq!(inbox.take(), Some(paths(&["a", "b", "c"])));
        assert!(first.wait(Duration::ZERO));
        assert!(second.wait(Duration::ZERO));
        assert!(inbox.take().is_none());
    }

    #[test]
    fn paths_not_taken_in_time_are_taken_back() {
        let (postbox, inbox) = inbox();
        let ticket = postbox.post(paths(&["a"])).unwrap();
        assert!(!ticket.wait(Duration::from_millis(20)));
        assert!(inbox.take().is_none(), "the window never opens what was taken back");
    }

    #[test]
    fn a_waiting_sender_learns_at_once_that_the_window_took_the_paths() {
        let (postbox, inbox) = inbox();
        let ticket = postbox.post(paths(&["a"])).unwrap();
        let waiter = std::thread::spawn(move || ticket.wait(Duration::from_secs(30)));
        while inbox.take().is_none() {
            std::thread::yield_now();
        }
        assert!(waiter.join().unwrap());
    }

    #[test]
    fn nothing_is_posted_while_the_window_is_closing() {
        let (postbox, inbox) = inbox();
        inbox.set_closing(true);
        assert!(postbox.post(paths(&["a"])).is_none(), "declined at once");
        inbox.set_closing(false);
        assert!(postbox.post(paths(&["b"])).is_some());
        assert_eq!(inbox.take(), Some(paths(&["b"])), "the declined path never arrives");
    }

    #[test]
    fn nothing_is_posted_once_the_window_is_gone() {
        let (postbox, inbox) = inbox();
        drop(inbox);
        assert!(postbox.post(paths(&["a"])).is_none());
    }
}
