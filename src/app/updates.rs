//! The update check: started with the window when the user turned it on, the notice it
//! shows, and "Update now": download the setup, close Folio as the close button would (asking
//! about unsaved changes), then start the setup.

use super::App;
use crate::settings::Change;
use crate::update::{Download, Found, Setup, Updater};
use eframe::egui;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SendError, TryRecvError, channel};

/// A newer release to tell the user about.
pub struct Notice {
    pub found: Found,
    /// "Folio 1.1.0 is available", made once.
    pub heading: String,
}

/// How a download attempt ended.
enum Outcome {
    Downloaded(Download),
    /// Another Folio window is open; nothing was downloaded.
    OtherWindows,
    Failed(String),
}

pub struct Updates {
    updater: Arc<dyn Updater>,
    /// The answer of the check, while it runs.
    checking: Option<Receiver<Option<Found>>>,
    pub(crate) notice: Option<Notice>,
    /// The setup being downloaded and checked.
    downloading: Option<Receiver<Outcome>>,
    /// A checked setup, started when the window closes for good.
    ready: Option<(Setup, Download)>,
    /// The setup is ready but Folio has not started to close yet: it waits until no question
    /// about a tab is open.
    close_pending: bool,
    /// The last "Update now" found another Folio window open.
    pub(crate) other_windows: bool,
}

impl Updates {
    pub fn new(updater: Arc<dyn Updater>) -> Self {
        Self {
            updater,
            checking: None,
            notice: None,
            downloading: None,
            ready: None,
            close_pending: false,
            other_windows: false,
        }
    }

    /// True while the setup is being downloaded and checked.
    pub fn downloading(&self) -> bool {
        self.downloading.is_some()
    }

    /// True once the setup is downloaded and checked, and Folio waits to close.
    pub fn is_ready(&self) -> bool {
        self.ready.is_some()
    }
}

/// The work of the download thread: refuse when another window is open, else download.
fn fetch(updater: &dyn Updater, setup: &Setup) -> Outcome {
    if updater.other_windows() {
        return Outcome::OtherWindows;
    }
    match updater.download(setup) {
        Ok(download) => Outcome::Downloaded(download),
        Err(error) => Outcome::Failed(error),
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
        self.poll_download();
        // As the close button: asks about unsaved changes, waits for saves. A question about
        // one tab that is open now is answered first, and not replaced.
        if self.updates.close_pending && self.closing.is_none() {
            self.updates.close_pending = false;
            self.quit(ctx, false);
        }
    }

    fn poll_download(&mut self) {
        match take_answer(&mut self.updates.downloading) {
            Some(Outcome::Downloaded(download)) => {
                let setup = self.updates.notice.as_ref().and_then(|n| n.found.setup.clone());
                match setup {
                    Some(setup) => {
                        self.updates.ready = Some((setup, download));
                        self.updates.close_pending = true;
                    }
                    None => self.updates.updater.discard(&download.path),
                }
            }
            Some(Outcome::OtherWindows) => self.updates.other_windows = true,
            Some(Outcome::Failed(error)) => self.tell(format!("Could not download the update. {error}"), true),
            None => {}
        }
    }

    pub(super) fn update_now(&mut self) {
        let Some(setup) = self.updates.notice.as_ref().and_then(|n| n.found.setup.clone()) else {
            return;
        };
        if self.updates.downloading() || self.updates.is_ready() {
            return;
        }
        self.updates.other_windows = false;
        let (answer, receiver) = channel();
        let updater = Arc::clone(&self.updates.updater);
        let ctx = self.egui_ctx.clone();
        let started = std::thread::Builder::new()
            .name("update-download".into())
            .spawn(move || {
                // After "Cancel" nobody listens any more: the file is deleted.
                if let Err(SendError(Outcome::Downloaded(late))) = answer.send(fetch(updater.as_ref(), &setup)) {
                    updater.discard(&late.path);
                }
                ctx.request_repaint();
            });
        match started {
            Ok(_) => self.updates.downloading = Some(receiver),
            Err(error) => self.tell(format!("Could not download the update. {error}"), true),
        }
    }

    /// The "Cancel" button of the notice: stops waiting for the download (it ends on its own,
    /// and its file is deleted), or drops a setup that is ready.
    pub(super) fn stop_update(&mut self) {
        self.updates.downloading = None;
        self.cancel_update();
    }

    pub(super) fn open_release_page(&self) {
        if let Some(notice) = &self.updates.notice {
            self.updates.updater.open_page(&notice.found.page);
        }
    }

    /// Called just before the window closes for good: starts a downloaded setup. False when
    /// it could not start; the window then stays open and says why.
    pub(super) fn start_setup(&mut self) -> bool {
        let Some((setup, download)) = self.updates.ready.take() else {
            return true;
        };
        // A window opened during the download or the save question would be closed by the
        // setup, unsaved changes and all, so it is checked again now.
        if self.updates.updater.other_windows() {
            self.updates.updater.discard(&download.path);
            self.updates.other_windows = true;
            return false;
        }
        match self.updates.updater.install(&setup, &download) {
            Ok(()) => true,
            Err(error) => {
                self.updates.updater.discard(&download.path);
                self.tell(format!("Could not start the update. {error}"), true);
                false
            }
        }
    }

    /// Closing for an update was cancelled, or a save failed: the downloaded setup is deleted
    /// and the notice offers the update again.
    pub(crate) fn cancel_update(&mut self) {
        self.updates.close_pending = false;
        if let Some((_, download)) = self.updates.ready.take() {
            self.updates.updater.discard(&download.path);
        }
    }
}
