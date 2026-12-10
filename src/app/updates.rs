//! The update check: started with the window when the user turned it on, the notice it
//! shows, and "Update now": download the setup, close Folio as the close button would (asking
//! about unsaved changes), then start the setup.

use super::App;
use crate::settings::Change;
use crate::update::{Found, Setup, Updater};
use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// A newer release to tell the user about.
pub struct Notice {
    pub found: Found,
    /// "Folio 1.1.0 is available", made once.
    pub heading: String,
}

pub struct Updates {
    updater: Arc<dyn Updater>,
    /// The answer of the check, while it runs.
    checking: Option<Receiver<Option<Found>>>,
    pub(crate) notice: Option<Notice>,
    /// The setup being downloaded and checked.
    downloading: Option<Receiver<Result<PathBuf, String>>>,
    /// A checked setup, started when the window closes for good.
    ready: Option<(Setup, PathBuf)>,
}

impl Updates {
    pub fn new(updater: Arc<dyn Updater>) -> Self {
        Self {
            updater,
            checking: None,
            notice: None,
            downloading: None,
            ready: None,
        }
    }

    /// True from "Update now" until the update is cancelled or fails.
    pub fn busy(&self) -> bool {
        self.downloading.is_some() || self.ready.is_some()
    }
}

/// Takes the answer of a background thread once it has arrived.
fn take_answer<T>(slot: &mut Option<Receiver<T>>) -> Option<T> {
    let answer = match slot.as_ref()?.try_recv() {
        Ok(answer) => Some(answer),
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => None,
    };
    *slot = None;
    answer
}

impl App {
    /// Checks for a newer release on a thread of its own, so start-up never waits for it.
    pub(super) fn start_update_check(&mut self) {
        let (answer, receiver) = channel();
        let updater = Arc::clone(&self.updates.updater);
        let ctx = self.egui_ctx.clone();
        let started = std::thread::Builder::new().name("update-check".into()).spawn(move || {
            let _ = answer.send(updater.check());
            ctx.request_repaint();
        });
        // A check that cannot start is a failed check, and a failed check is not shown.
        if started.is_ok() {
            self.updates.checking = Some(receiver);
        }
    }

    pub(super) fn set_update_check(&mut self, on: bool) {
        if self.settings.update_check != on {
            self.settings.update_check = on;
            self.persist(Change::SetUpdateCheck(on));
        }
    }

    pub(super) fn poll_updates(&mut self, ctx: &egui::Context) {
        if let Some(found) = take_answer(&mut self.updates.checking) {
            // A check that finishes after the user turned checking off is ignored.
            if let Some(found) = found.filter(|_| self.settings.update_check) {
                let heading = format!("Folio {} is available", found.version);
                self.updates.notice = Some(Notice { found, heading });
            }
        }
        match take_answer(&mut self.updates.downloading) {
            Some(Ok(path)) => {
                let setup = self.updates.notice.as_ref().and_then(|n| n.found.setup.clone());
                match setup {
                    Some(setup) => {
                        self.updates.ready = Some((setup, path));
                        // As the close button: asks about unsaved changes, waits for saves.
                        self.quit(ctx, false);
                    }
                    None => self.updates.updater.discard(&path),
                }
            }
            Some(Err(error)) => self.tell(format!("Could not download the update. {error}"), true),
            None => {}
        }
    }

    pub(super) fn update_now(&mut self) {
        let Some(setup) = self.updates.notice.as_ref().and_then(|n| n.found.setup.clone()) else {
            return;
        };
        if self.updates.busy() {
            return;
        }
        let (answer, receiver) = channel();
        let updater = Arc::clone(&self.updates.updater);
        let ctx = self.egui_ctx.clone();
        let started = std::thread::Builder::new()
            .name("update-download".into())
            .spawn(move || {
                let _ = answer.send(updater.download(&setup));
                ctx.request_repaint();
            });
        match started {
            Ok(_) => self.updates.downloading = Some(receiver),
            Err(error) => self.tell(format!("Could not download the update. {error}"), true),
        }
    }

    pub(super) fn open_release_page(&self) {
        if let Some(notice) = &self.updates.notice {
            self.updates.updater.open_page(&notice.found.page);
        }
    }

    /// Called just before the window closes for good: starts a downloaded setup. False when
    /// it could not start; the window then stays open and says why.
    pub(super) fn start_setup(&mut self) -> bool {
        let Some((setup, path)) = self.updates.ready.take() else {
            return true;
        };
        match self.updates.updater.install(&setup, &path) {
            Ok(()) => true,
            Err(error) => {
                self.updates.updater.discard(&path);
                self.tell(format!("Could not start the update. {error}"), true);
                false
            }
        }
    }

    /// Closing for an update was cancelled, or a save failed: the downloaded setup is deleted
    /// and the notice offers the update again.
    pub(crate) fn cancel_update(&mut self) {
        if let Some((_, path)) = self.updates.ready.take() {
            self.updates.updater.discard(&path);
        }
    }
}
