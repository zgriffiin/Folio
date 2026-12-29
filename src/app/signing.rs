//! Fill & Sign: the bar, the signer chosen, and placing a signature or initials on a page. The
//! bar and the mark being placed are drawn by `ui_sign_bar` and `ui_sign`.
//!
//! The mark being placed belongs to the active tab and to the page list as it is: a page edit,
//! undo, redo or a switch to another tab stops placing, and nothing is added. Placing the mark
//! swaps the tab's source PDF for a changed copy, which keeps page positions, so it leaves the
//! state as it is.

use super::mark_box::{INITIALS_WIDTH, SIGNATURE_WIDTH, centred, clamp_into};
use super::signed::{PlaceKey, Signed};
use super::signers::Part;
use super::spots::{Place, Places, SpotCache, next_index};
use super::{App, plural};
use crate::engine::{Change, SpotKind, Stamp, fit};
use crate::signers::Mark;
use eframe::egui::{Pos2, Rect, TextureHandle, vec2};
use std::collections::HashSet;
use std::sync::Arc;

/// A signature or initials being put on a page.
pub struct Placing {
    /// The position of the page in the tab.
    pub position: usize,
    pub kind: SpotKind,
    pub mark: Arc<Mark>,
    /// Points from the top-left corner of the page as shown, with its extra turns.
    pub rect: Rect,
    /// A picture mark on screen, made when it is first drawn.
    pub texture: Option<TextureHandle>,
    /// The place to sign it goes in, when it was started from one.
    pub key: Option<PlaceKey>,
}

#[derive(Default)]
pub struct Signing {
    /// The Fill & Sign bar is shown.
    pub open: bool,
    /// The tab this state belongs to.
    tab: Option<u64>,
    /// The tabs in which the bar opened by itself or was opened or closed by the user, so it
    /// opens by itself at most once for each.
    seen: HashSet<u64>,
    /// The signer chosen in the bar; the default signer until then. Not saved.
    pub chosen: Option<usize>,
    pub placing: Option<Placing>,
    /// The places to sign on the pages read, by source page; only read while the bar is open.
    pub(super) spots: SpotCache,
    /// The places that hold a mark, so they are not offered again.
    pub(super) signed: Signed,
    /// The places to sign in the active tab.
    pub places: Places,
    /// The place that "Next place to sign" went to last, as an index into `places`.
    last: Option<usize>,
    /// "Next place to sign" waits for every page to be read.
    go: bool,
    /// The view scrolls to the mark being placed once its page is on screen.
    pub reveal: bool,
    /// The page the view shows and the centre of the part of it that is in view, in points.
    pub view: Option<(usize, Pos2)>,
}

impl Signing {
    /// Stops placing, and forgets the place that was visited last.
    pub(super) fn stop(&mut self) {
        self.placing = None;
        self.last = None;
        self.go = false;
        self.reveal = false;
    }
}

fn part_of(kind: SpotKind) -> Part {
    match kind {
        SpotKind::Signature => Part::Signature,
        SpotKind::Initials => Part::Initials,
    }
}

impl App {
    /// Called every frame, before the window is drawn: follows the active tab, opens the bar for
    /// a PDF with form fields, and while the bar is open keeps the places to sign up to date.
    pub(crate) fn sync_signing(&mut self) {
        let tab = self.tab().map(|t| t.id);
        let switched = tab != self.signing.tab;
        if switched {
            self.signing.tab = tab;
            self.signing.stop();
            self.signing.view = None;
        }
        // A PDF can have a form section with no fields in it (#44), so the bar waits for a page
        // read for the screen to show a field.
        // While pages are being marked up, that bar stays.
        if !self.marking.open
            && (switched || std::mem::take(&mut self.fields.found))
            && let Some(id) = tab
            && !self.signing.seen.contains(&id)
            && self.tab().is_some_and(|t| self.fields.any_read(t.doc.pages()))
        {
            self.signing.seen.insert(id);
            self.signing.open = true;
        }
        if self.signing.open {
            self.read_spots();
            self.signing.places = self.find_places();
            self.resume_next_place();
        }
    }

    pub(crate) fn toggle_fill_sign(&mut self) {
        self.signing.open = !self.signing.open;
        if self.signing.open && self.marking.open {
            self.toggle_markup();
        }
        // The user chose, so the bar no longer opens by itself in this tab.
        if let Some(id) = self.signing.tab {
            self.signing.seen.insert(id);
        }
        if !self.signing.open {
            self.signing.go = false;
            self.signing.view = None;
            self.signing.places = Places::default();
        }
    }

    /// True while a mark is being placed: the keys belong to it, not to the pages.
    pub fn placing_open(&self) -> bool {
        self.signing.placing.is_some()
    }

    /// The signer in the bar: the one chosen, or else the default.
    pub(crate) fn signer_choice(&self) -> Option<usize> {
        let list = self.signers()?;
        let last = list.list.len().checked_sub(1)?;
        Some(
            self.signing
                .chosen
                .filter(|&i| i <= last)
                .unwrap_or(list.default.min(last)),
        )
    }

    /// The chosen signer's signature or initials. Without them, opens the Signatures window and
    /// says what to add.
    fn mark_to_place(&mut self, kind: SpotKind) -> Option<Arc<Mark>> {
        let list = self.signers()?;
        let found = self
            .signer_choice()
            .map(|i| (list.list[i].name.clone(), part_of(kind).of(&list.list[i]).cloned()));
        let text = match found {
            Some((_, Some(mark))) => return Some(Arc::new(mark)),
            Some((name, None)) => {
                let name = if name.is_empty() { "this signer" } else { &name };
                let what = if kind == SpotKind::Signature {
                    "a signature"
                } else {
                    "initials"
                };
                format!("Add {what} for {name} first.")
            }
            None => "Add a signer, then draw their signature and initials.".to_string(),
        };
        self.open_signers();
        self.tell(text, false);
        None
    }

    /// Starts placing the chosen signer's signature or initials in the middle of the view.
    pub(crate) fn start_placing_here(&mut self, kind: SpotKind) {
        let Some((position, centre)) = self.signing.view else {
            return;
        };
        let Some(page) = self.tab().and_then(|t| t.doc.pages().get(position).copied()) else {
            return;
        };
        let Some(mark) = self.mark_to_place(kind) else { return };
        let size = self.page_size(page);
        let width = if kind == SpotKind::Signature {
            SIGNATURE_WIDTH
        } else {
            INITIALS_WIDTH
        };
        let rect = centred(centre, width, mark.aspect(), vec2(size.width, size.height));
        self.begin_placing(position, kind, mark, (rect, None));
    }

    /// Starts placing the chosen signer's mark in a place to sign (`spot`, as the page is shown),
    /// fitted to it. `key` names the place. Returns false when it cannot, for example when the mark
    /// is not drawn yet.
    pub(crate) fn start_placing_at(
        &mut self,
        position: usize,
        kind: SpotKind,
        spot: (Rect, bool),
        key: PlaceKey,
    ) -> bool {
        let (spot, line) = spot;
        let Some(page) = self.tab().and_then(|t| t.doc.pages().get(position).copied()) else {
            return false;
        };
        let Some(mark) = self.mark_to_place(kind) else {
            return false;
        };
        let size = self.page_size(page);
        let rect = clamp_into(fit(mark.aspect(), spot, line), vec2(size.width, size.height));
        self.begin_placing(position, kind, mark, (rect, Some(key)));
        true
    }

    fn begin_placing(&mut self, position: usize, kind: SpotKind, mark: Arc<Mark>, at: (Rect, Option<PlaceKey>)) {
        self.finish_editing(true);
        self.form.choosing = None;
        self.signing.placing = Some(Placing {
            position,
            kind,
            mark,
            rect: at.0,
            texture: None,
            key: at.1,
        });
    }

    /// Adds the mark being placed to its page, as a change that undo takes back.
    pub(crate) fn place_mark(&mut self) {
        let Some(placing) = self.signing.placing.take() else {
            return;
        };
        let Some(page) = self.tab().and_then(|t| t.doc.pages().get(placing.position).copied()) else {
            return;
        };
        let stamp = Stamp {
            index: page.index,
            rect: placing.rect,
            turns: page.turns,
            mark: placing.mark,
        };
        self.change_page(page, Change::Stamp(stamp), placing.key);
        self.tell("Signed. Save to keep it in the file (Ctrl+S).", false);
    }

    pub(crate) fn cancel_placing(&mut self) {
        self.signing.placing = None;
    }

    /// Chooses signer `i` in the bar. A mark being placed is the signer's before, so it goes.
    pub(crate) fn choose_signer(&mut self, i: usize) {
        if self.signer_choice() != Some(i) {
            self.cancel_placing();
        }
        self.signing.chosen = Some(i);
    }

    /// Goes to the place to sign after the last one visited, and starts placing there.
    pub(crate) fn next_place(&mut self) {
        self.signing.go = true;
        self.resume_next_place();
    }

    /// Finishes a move to the next place that waited for the places of every page.
    fn resume_next_place(&mut self) {
        if !self.signing.go || self.signing.places.pending {
            return;
        }
        self.signing.go = false;
        let Some(i) = next_index(&self.signing.places.list, self.signing.last) else {
            return;
        };
        if self.visit_place(i) {
            self.reveal_placing();
        }
    }

    /// Starts placing at place `i`; remembers it as the last one visited when that works.
    pub(crate) fn visit_place(&mut self, i: usize) -> bool {
        let Some(place) = self.signing.places.list.get(i).cloned() else {
            return false;
        };
        let started = self.start_placing_at(place.position, place.kind, (place.rect, place.line), place.key);
        if started {
            self.signing.last = Some(i);
        }
        started
    }

    /// Sends the view to the mark being placed, as a move to the next field does.
    fn reveal_placing(&mut self) {
        let Some(position) = self.signing.placing.as_ref().map(|p| p.position) else {
            return;
        };
        if !self.form.in_view.contains(&position)
            && let Some(tab) = self.tab_mut()
        {
            tab.scroll_to = Some(position);
        }
        self.signing.reveal = true;
    }

    /// What the bar says next to "Next place to sign".
    pub(crate) fn place_status(&self) -> String {
        let places = &self.signing.places;
        let count = places.list.len();
        let signed = places.list.iter().filter(|p| p.signed).count();
        let placing = self.signing.placing.as_ref().and_then(|placing| {
            let at = |p: &Place| p.position == placing.position && Some(p.key) == placing.key;
            places.list.iter().position(at)
        });
        match placing {
            _ if places.pending => "Looking for places to sign…".into(),
            _ if count == 0 => "No places to sign found".into(),
            Some(i) => format!("Signing {} of {count}: {}", i + 1, places.list[i].label),
            None if signed == count => format!("All {count} place{} signed", if count == 1 { " is" } else { "s are" }),
            None if signed > 0 => format!("{signed} of {count} signed"),
            None => format!("{count} place{} to sign", plural(count)),
        }
    }
}
