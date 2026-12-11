//! The signers kept on this PC, and the Signatures window's state.
//!
//! The list is read in the background when Folio starts and written in the background a
//! moment after each change. A file that cannot be read is left as it is until the user changes
//! the signers; then it is renamed and kept, never replaced, as the problem may have been brief.

use super::App;
use super::signers_io::{self, Loaded, SignersWriter};
use crate::signers::{Mark, Picture, Signer, Signers, strokes_from_points};
use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How long after the last change the list is written, so typing a name writes it once.
const SAVE_DELAY: Duration = Duration::from_millis(400);
/// The pad's pen width, in points.
pub(crate) const PEN: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Signature,
    Initials,
}

impl Part {
    pub(crate) fn of(self, signer: &Signer) -> Option<&Mark> {
        match self {
            Self::Signature => signer.signature.as_ref(),
            Self::Initials => signer.initials.as_ref(),
        }
    }

    fn slot(self, signer: &mut Signer) -> &mut Option<Mark> {
        match self {
            Self::Signature => &mut signer.signature,
            Self::Initials => &mut signer.initials,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Signature => "signature",
            Self::Initials => "initials",
        }
    }
}

/// The drawing pad, open for one signer's signature or initials.
pub(crate) struct Pad {
    pub signer: usize,
    pub part: Part,
    /// The lines drawn, in points from the pad's top-left corner.
    pub lines: Vec<Vec<[f32; 2]>>,
    /// True while the pointer is pressed on the pad.
    pub drawing: bool,
}

impl Pad {
    /// "Draw Alex's signature"; without a name, "Draw the signature".
    pub fn title(&self, name: &str) -> String {
        let word = self.part.word();
        if name.is_empty() {
            format!("Draw the {word}")
        } else {
            format!("Draw {name}'s {word}")
        }
    }
}

/// A picture file being read for a signer.
pub(crate) struct Upload {
    pub signer: usize,
    pub part: Part,
    result: Receiver<Result<Picture, String>>,
}

/// What the user did in the Signatures window.
pub(crate) enum SignerAction {
    Add,
    /// Ask whether to delete the signer; nothing is deleted yet.
    AskDelete(usize),
    Delete(usize),
    /// Do not delete the signer that was asked about.
    Keep,
    SetDefault(usize),
    Renamed,
    Draw(usize, Part),
    Upload(usize, Part),
    Remove(usize, Part),
    UsePad,
    CancelPad,
    Close,
}

pub(crate) struct SignerBook {
    /// `None` while the file is read.
    pub list: Option<Signers>,
    loading: Option<Receiver<Loaded>>,
    /// The signers file; `None` keeps the list for this run only.
    path: Option<PathBuf>,
    writer: Option<SignersWriter>,
    /// The file could not be read, so the first write sets it aside.
    unreadable: bool,
    /// When the list last changed, while it is not yet sent to be written.
    unsaved_since: Option<Instant>,
    ctx: egui::Context,
    pub open: bool,
    pub pad: Option<Pad>,
    /// Pictures shown in the window, by signer and part.
    pub textures: HashMap<(usize, Part), egui::TextureHandle>,
    pub uploads: Vec<Upload>,
    /// Puts the cursor in the newest name box.
    pub focus_new: bool,
    /// The signer whose deletion is asked about.
    pub asking: Option<usize>,
}

impl SignerBook {
    /// Starts reading `signers.json` next to the settings file; with no settings file, starts
    /// with an empty list kept in memory.
    pub fn start(settings_path: Option<&Path>, ctx: &egui::Context) -> Self {
        let path = settings_path.and_then(Path::parent).map(|dir| dir.join("signers.json"));
        let loading = path.clone().map(|path| {
            let ctx = ctx.clone();
            signers_io::load(path, move || ctx.request_repaint())
        });
        Self {
            list: loading.is_none().then(Signers::default),
            loading,
            path,
            writer: None,
            unreadable: false,
            unsaved_since: None,
            ctx: ctx.clone(),
            open: false,
            pad: None,
            textures: HashMap::new(),
            uploads: Vec::new(),
            focus_new: false,
            asking: None,
        }
    }

    /// Sends the list to be written now.
    fn flush(&mut self) -> Result<(), String> {
        let (Some(path), Some(list)) = (&self.path, &self.list) else {
            return Ok(());
        };
        if self.unsaved_since.take().is_none() {
            return Ok(());
        }
        if self.writer.is_none() {
            let ctx = self.ctx.clone();
            let writer = SignersWriter::start(path.clone(), self.unreadable, move || ctx.request_repaint());
            self.writer = Some(writer.map_err(|e| format!("Couldn't save your signatures. {e}"))?);
        }
        if let Some(writer) = &self.writer {
            writer.send(list.clone());
        }
        Ok(())
    }

    /// Applies a change to the list; false when there is no list yet or nothing to change.
    fn edit(&mut self, action: SignerAction) -> bool {
        let Some(list) = self.list.as_mut() else { return false };
        match action {
            SignerAction::Add => {
                if list.list.is_empty() {
                    list.default = 0;
                }
                list.list.push(Signer::default());
                self.focus_new = true;
            }
            SignerAction::Delete(i) => {
                list.remove(i);
                self.uploads.retain(|u| u.signer != i);
                for upload in self.uploads.iter_mut().filter(|u| u.signer > i) {
                    upload.signer -= 1;
                }
            }
            SignerAction::SetDefault(i) if i < list.list.len() => list.default = i,
            SignerAction::Remove(i, part) if i < list.list.len() => *part.slot(&mut list.list[i]) = None,
            SignerAction::Renamed => {}
            _ => return false,
        }
        true
    }
}

impl Drop for SignerBook {
    /// Writes a change made just before the window closes.
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

impl App {
    /// The signers, once they are read from disk.
    pub fn signers(&self) -> Option<&Signers> {
        self.signers.list.as_ref()
    }

    /// Uses `dialog` instead of the window for choosing a picture, so a test can choose a file.
    #[must_use]
    pub fn with_picture_dialog(mut self, dialog: fn() -> Option<PathBuf>) -> Self {
        self.picture_dialog = dialog;
        self
    }

    /// Opens the signers' window. A mark being placed goes, as its signer may change there.
    pub(super) fn open_signers(&mut self) {
        self.cancel_placing();
        self.signers.open = true;
    }

    pub(crate) fn signer_action(&mut self, action: SignerAction) {
        match action {
            SignerAction::Draw(signer, part) => self.open_pad(signer, part),
            SignerAction::Upload(signer, part) => self.upload(signer, part),
            SignerAction::UsePad => self.use_pad(),
            SignerAction::CancelPad => self.signers.pad = None,
            SignerAction::Close => self.close_signers(),
            SignerAction::AskDelete(signer) => self.signers.asking = Some(signer),
            SignerAction::Keep => self.signers.asking = None,
            edit => {
                self.signers.asking = None;
                // A new name or default leaves the pictures where they are.
                let moved = !matches!(edit, SignerAction::Renamed | SignerAction::SetDefault(_));
                let deleted = match edit {
                    SignerAction::Delete(i) => Some(i),
                    _ => None,
                };
                if self.signers.edit(edit) {
                    if let Some(i) = deleted {
                        self.signing.chosen = after_delete(self.signing.chosen, i);
                    }
                    self.signers_changed(moved);
                }
            }
        }
    }

    /// Marks the list for writing. When pictures may have `moved`, drops those shown and stops placing a mark (#42).
    fn signers_changed(&mut self, moved: bool) {
        self.signers.unsaved_since = Some(Instant::now());
        if moved {
            self.signers.textures.clear();
            self.cancel_placing();
        }
        self.egui_ctx.request_repaint_after(SAVE_DELAY);
    }

    fn open_pad(&mut self, signer: usize, part: Part) {
        self.signers.pad = Some(Pad {
            signer,
            part,
            lines: Vec::new(),
            drawing: false,
        });
    }

    fn use_pad(&mut self) {
        let Some(pad) = self.signers.pad.take() else { return };
        let strokes = match strokes_from_points(&pad.lines, PEN) {
            Ok(strokes) => strokes,
            Err(error) => return self.tell(error, false),
        };
        let signer = self.signers.list.as_mut().and_then(|l| l.list.get_mut(pad.signer));
        if let Some(signer) = signer {
            *pad.part.slot(signer) = Some(Mark::Strokes(strokes));
            self.signers_changed(true);
        }
    }

    fn upload(&mut self, signer: usize, part: Part) {
        let Some(path) = (self.picture_dialog)() else { return };
        let ctx = self.egui_ctx.clone();
        let result = signers_io::read_picture(path, move || ctx.request_repaint());
        self.signers.uploads.retain(|u| (u.signer, u.part) != (signer, part));
        self.signers.uploads.push(Upload { signer, part, result });
    }

    fn close_signers(&mut self) {
        self.signers.open = false;
        self.signers.pad = None;
        self.signers.asking = None;
        self.signers.textures.clear();
        self.save_signers_now();
    }

    fn save_signers_now(&mut self) {
        if let Err(error) = self.signers.flush() {
            self.tell(error, true);
        }
    }

    /// Takes in the file read at start, pictures read, and problems writing; writes the list
    /// once it has not changed for a moment.
    pub(super) fn poll_signers(&mut self) {
        self.poll_signers_loaded();
        self.poll_uploads();
        let problems: Vec<String> = self.signers.writer.iter().flat_map(SignersWriter::problems).collect();
        for problem in problems {
            self.tell(problem, true);
        }
        if let Some(since) = self.signers.unsaved_since {
            match SAVE_DELAY.checked_sub(since.elapsed()) {
                Some(left) if !left.is_zero() => self.egui_ctx.request_repaint_after(left),
                _ => self.save_signers_now(),
            }
        }
    }

    fn poll_signers_loaded(&mut self) {
        let Some(loading) = &self.signers.loading else { return };
        let loaded = match loading.try_recv() {
            Ok(loaded) => loaded,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("It could not be read.".into()),
        };
        self.signers.loading = None;
        match loaded {
            Ok(list) => self.signers.list = Some(list.unwrap_or_default()),
            Err(error) => {
                self.signers.list = Some(Signers::default());
                self.signers.unreadable = true;
                self.tell(
                    format!(
                        "Couldn't read your saved signatures. {error} If you change your signers, Folio keeps the old file beside the new one, under a name that starts with \"signers-unreadable\"."
                    ),
                    true,
                );
            }
        }
    }

    fn poll_uploads(&mut self) {
        let mut done = Vec::new();
        self.signers.uploads.retain(|upload| match upload.result.try_recv() {
            Ok(result) => {
                done.push((upload.signer, upload.part, result));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        for (i, part, result) in done {
            match result {
                Ok(picture) => {
                    let signer = self.signers.list.as_mut().and_then(|l| l.list.get_mut(i));
                    if let Some(signer) = signer {
                        *part.slot(signer) = Some(Mark::Picture(picture));
                        self.signers_changed(true);
                    }
                }
                Err(error) => self.tell(format!("Couldn't use that picture. {error}"), true),
            }
        }
    }
}

/// The signer chosen in the bar after signer `deleted` is deleted: the same person, or, with that
/// person gone, none, so the bar shows the default.
fn after_delete(chosen: Option<usize>, deleted: usize) -> Option<usize> {
    let chosen = chosen.filter(|&c| c != deleted)?;
    Some(if chosen > deleted { chosen - 1 } else { chosen })
}

/// Asks for a picture of a signature. `None` means the user cancelled.
pub(super) fn picture_dialog() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Pictures", &["png", "jpg", "jpeg"])
        .pick_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pad_names_the_part_and_the_person() {
        let pad = |part| Pad {
            signer: 0,
            part,
            lines: Vec::new(),
            drawing: false,
        };
        let cases = [
            ("Alex Morgan", Part::Signature, "Draw Alex Morgan's signature"),
            ("Alex Morgan", Part::Initials, "Draw Alex Morgan's initials"),
            ("", Part::Signature, "Draw the signature"),
            ("", Part::Initials, "Draw the initials"),
        ];
        for (name, part, expected) in cases {
            assert_eq!(pad(part).title(name), expected);
        }
    }
}
