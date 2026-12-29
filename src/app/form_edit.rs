//! Filling in form fields in the page view: the text editor and the list of choices that are
//! open, and moving from field to field with Tab. Drawing lives in `ui_form` and
//! `ui_form_edit`.
//!
//! This state belongs to the active tab and to the page list as it is: a page edit, undo or redo
//! closes the editor and the list, and nothing is filled in then. A switch to another tab, or
//! closing a tab or the window, fills in the text of the open editor first.
//! A filled field swaps the tab's source PDF for a changed copy, which keeps page positions, so
//! it leaves the state as it is.

use super::App;
use crate::doc::PageRef;
use crate::engine::{Change, Field, FieldKind, Fill, FillValue};
use crate::text::turn::turn_rect;
use eframe::egui::{Rect, vec2};
use std::ops::Range;

/// A text field being edited.
pub struct Editing {
    /// The position of the field's page in the tab.
    pub position: usize,
    pub annot: u32,
    pub name: String,
    pub text: String,
    pub original: String,
    pub multiline: bool,
    pub password: bool,
    /// The editor has not been given the keyboard yet.
    pub fresh: bool,
}

/// The open list of the choices of a field.
pub struct Choosing {
    pub position: usize,
    pub annot: u32,
    /// The list was opened with the keyboard, so it takes the keyboard, and gives it back.
    pub keyboard: bool,
    /// The list has not been drawn yet.
    pub fresh: bool,
}

/// A field that the view scrolls to once its page is on screen.
pub struct Reveal {
    pub position: usize,
    pub annot: u32,
    /// Give the field's widget the keyboard.
    pub focus: bool,
}

/// A move to the next or previous field that waits for the fields of every page.
#[derive(Clone, Copy)]
struct Go {
    forward: bool,
    from: Option<(usize, u32)>,
}

#[derive(Default)]
pub struct FormUi {
    /// The tab this state belongs to.
    tab: u64,
    pub editing: Option<Editing>,
    pub choosing: Option<Choosing>,
    pub reveal: Option<Reveal>,
    /// The field whose widget or editor has the keyboard in this frame.
    pub focus: Option<(usize, u32)>,
    /// The positions of the pages on screen.
    pub in_view: Range<usize>,
    go: Option<Go>,
}

impl FormUi {
    /// Whether this state belongs to tab `tab`.
    pub(super) fn is_of(&self, tab: u64) -> bool {
        self.tab == tab
    }

    /// Closes the editor and the list, and forgets where Tab was going.
    pub fn reset(&mut self) {
        *self = Self {
            tab: self.tab,
            ..Self::default()
        };
    }
}

/// A field a user can fill in.
pub fn fillable(field: &Field) -> bool {
    !field.read_only && field.kind != FieldKind::Signature
}

impl App {
    /// True while a form field's editor or list of choices is open.
    pub fn form_open(&self) -> bool {
        self.form.editing.is_some() || self.form.choosing.is_some()
    }

    /// Drops the form state of another tab. Text in its open editor is filled in first.
    pub(crate) fn form_for_tab(&mut self, tab: u64) {
        if self.form.tab != tab {
            self.finish_editing(true);
            self.form.reset();
            self.form.tab = tab;
        }
    }

    /// Asks for a changed copy of the page at `position` with a field filled in.
    pub(crate) fn fill_field(&mut self, position: usize, annot: u32, value: FillValue) {
        let Some(page) = self.tab().and_then(|t| t.doc.pages().get(position).copied()) else {
            return;
        };
        let index = page.index;
        self.change_page(page, Change::Fill(Fill { index, annot, value }), None);
    }

    /// Opens the editor over a text field. The editor open before is finished first.
    pub(crate) fn start_editing(&mut self, position: usize, field: &Field) {
        let FieldKind::Text { multiline, password } = field.kind else {
            return;
        };
        self.finish_editing(true);
        self.form.choosing = None;
        self.form.editing = Some(Editing {
            position,
            annot: field.annot,
            name: field.name.clone(),
            text: field.value.clone(),
            original: field.value.clone(),
            multiline,
            password,
            fresh: true,
        });
    }

    /// Closes the editor, and fills the field in when `commit` and the text changed. A drawing or
    /// comment that is being made goes into the PDF. The field is in the editor's own tab, which may no longer be the active one.
    pub(crate) fn finish_editing(&mut self, commit: bool) {
        self.finish_markup();
        let Some(editing) = self.form.editing.take() else {
            return;
        };
        if !commit || editing.text == editing.original {
            return;
        }
        let tab = self.form.tab;
        let page = self
            .tabs
            .iter()
            .find(|t| t.id == tab)
            .and_then(|t| t.doc.pages().get(editing.position).copied());
        if let Some(page) = page {
            let fill = Fill {
                index: page.index,
                annot: editing.annot,
                value: FillValue::Text(editing.text),
            };
            self.change_tab_page(tab, page, Change::Fill(fill), None);
        }
    }

    /// Opens the list of choices of a field, or closes it when it is open.
    pub(crate) fn toggle_choices(&mut self, position: usize, annot: u32, keyboard: bool) {
        let open = self
            .form
            .choosing
            .as_ref()
            .is_some_and(|c| (c.position, c.annot) == (position, annot));
        self.finish_editing(true);
        self.form.choosing = (!open).then_some(Choosing {
            position,
            annot,
            keyboard,
            fresh: true,
        });
    }

    /// Closes the list of choices, and gives the field's widget the keyboard back when the
    /// list had it.
    pub(crate) fn close_choices(&mut self, refocus: bool) {
        if let Some(choosing) = self.form.choosing.take()
            && refocus
        {
            self.form.reveal = Some(Reveal {
                position: choosing.position,
                annot: choosing.annot,
                focus: true,
            });
        }
    }

    /// Goes to the next (`forward`) or the previous fillable field in document order: a text
    /// field opens its editor, any other field gets the keyboard. The open editor is finished
    /// first.
    pub(crate) fn next_field(&mut self, forward: bool) {
        let from = self
            .form
            .editing
            .as_ref()
            .map(|e| (e.position, e.annot))
            .or(self.form.focus);
        self.finish_editing(true);
        self.form.choosing = None;
        self.form.go = Some(Go { forward, from });
        self.resume_field_move();
    }

    /// Goes on with a move to another field that waited for the fields of pages to be read.
    pub(crate) fn resume_field_move(&mut self) {
        let Some(go) = self.form.go else { return };
        let Some(order) = self.fillable_fields() else {
            return;
        };
        self.form.go = None;
        if let Some(target) = neighbor(&order, go) {
            self.go_to(target);
        }
    }

    fn go_to(&mut self, (position, field): &(usize, Field)) {
        let text = matches!(field.kind, FieldKind::Text { .. });
        if text {
            self.start_editing(*position, field);
        }
        if !self.form.in_view.contains(position)
            && let Some(tab) = self.tab_mut()
        {
            tab.scroll_to = Some(*position);
        }
        self.form.reveal = Some(Reveal {
            position: *position,
            annot: field.annot,
            focus: !text,
        });
    }

    /// The fillable fields of the active tab in document order, each with the position of its
    /// page; `None` while a page of a PDF with a form has not been read.
    fn fillable_fields(&mut self) -> Option<Vec<(usize, Field)>> {
        let pages = self.tab()?.doc.pages().to_vec();
        let mut order = Vec::new();
        for (position, &page) in pages.iter().enumerate() {
            if !self.fields.has_form(page.source) {
                continue;
            }
            let fields = self.fields(page)?;
            let size = self.page_size(PageRef { turns: 0, ..page });
            let size = vec2(size.width, size.height);
            let mut here: Vec<_> = fields
                .iter()
                .filter(|f| fillable(f))
                .map(|f| (turn_rect(f.rect, size, page.turns), f))
                .collect();
            here.sort_by(|(a, _), (b, _)| reading_order(a, b));
            order.extend(here.into_iter().map(|(_, f)| (position, f.clone())));
        }
        Some(order)
    }
}

/// Top to bottom, then left to right. Tops within the same band of a few points count as one
/// row, so fields on one line whose tops differ slightly still go left to right.
fn reading_order(a: &Rect, b: &Rect) -> std::cmp::Ordering {
    const ROW: f32 = 6.0;
    let row = |r: &Rect| (r.top() / ROW).round();
    row(a).total_cmp(&row(b)).then(a.left().total_cmp(&b.left()))
}

/// The field after (or before) the field `go.from`, wrapping at the ends. Without a start, the
/// first (or last) field.
fn neighbor(order: &[(usize, Field)], go: Go) -> Option<&(usize, Field)> {
    let at = go
        .from
        .and_then(|(position, annot)| order.iter().position(|(p, f)| (*p, f.annot) == (position, annot)));
    let len = order.len();
    let next = match (at, go.forward) {
        (Some(i), true) => (i + 1) % len,
        (Some(i), false) => (i + len - 1) % len,
        (None, true) => 0,
        (None, false) => len.checked_sub(1)?,
    };
    order.get(next)
}
