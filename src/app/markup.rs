//! Mark up: highlights, notes and drawings on the pages. The bar, what is on the pages and the
//! comment box are drawn by `ui_markup_bar`, `ui_markup` and `ui_comment`.
//!
//! What is being made, a drawing or a comment, belongs to one tab and names its page by source,
//! so page edits leave it where it is. It is put into the PDF as one change when the user goes on
//! to something else: another tool, another tab, a page edit, a save, a print or a close.

use super::App;
use super::markup_cache::MarkupCache;
use crate::doc::{Document, PageRef, SourceId};
use crate::engine::{Change, Markup, MarkupChange, MarkupKind, NewMarkup, Shape};
use eframe::egui::{Pos2, Rect};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkupTool {
    Highlight,
    Note,
    Draw,
}

/// What a comment box is about.
#[derive(Clone, Debug, PartialEq)]
pub enum About {
    /// A note to add, with its middle here.
    New { at: Pos2, turns: u8 },
    /// A markup on the page.
    Existing { annot: u32, kind: MarkupKind },
}

/// The open comment box.
pub struct Comment {
    /// The position of the page in the tab.
    pub position: usize,
    page: PageRef,
    pub about: About,
    /// The markup on its page, before extra turns.
    pub rect: Rect,
    pub text: String,
    original: String,
    /// Opened with the keyboard, which goes back to the markup when the box closes.
    by_keys: bool,
    /// The box has not been drawn yet.
    pub fresh: bool,
}

impl Comment {
    /// The markup that gets the keyboard back: the position of its page, and its place in the
    /// page's list.
    pub fn gives_back(&self) -> Option<(usize, u32)> {
        match self.about {
            About::Existing { annot, .. } if self.by_keys => Some((self.position, annot)),
            _ => None,
        }
    }
}

/// Lines drawn on a page and not in the PDF yet.
struct Drawing {
    page: PageRef,
    lines: Vec<Vec<Pos2>>,
}

#[derive(Default)]
pub struct Marking {
    /// The Mark up bar is shown.
    pub open: bool,
    pub tool: Option<MarkupTool>,
    /// The tab the comment box and the drawing belong to.
    tab: Option<u64>,
    pub comment: Option<Comment>,
    /// The markup to give the keyboard: its page's position, and its place in the page's list. Its
    /// comment box was closed with the keyboard.
    pub refocus: Option<(usize, u32)>,
    drawing: Option<Drawing>,
    /// The tabs whose selected text is highlighted once its pages are read.
    pub(super) highlights: BTreeSet<u64>,
    /// The pointer was selecting text in the last frame.
    pub selecting: bool,
    /// The pointer is drawing a line.
    pub pen_down: bool,
    /// A menu was open when this frame began. The key that closes it is not for the comment box.
    pub menu_open: bool,
    pub(super) cache: MarkupCache,
}

impl Marking {
    /// Whether the text of `tab` is still needed for a highlight.
    pub fn waits_on(&self, tab: u64) -> bool {
        self.highlights.contains(&tab)
    }

    pub fn is_waiting(&self) -> bool {
        !self.highlights.is_empty()
    }

    /// Whether lines are drawn that undo takes back one by one.
    pub fn has_lines(&self) -> bool {
        self.drawing.is_some()
    }

    /// Tab `tab` was closed: what was being made in it goes.
    pub(super) fn close_tab(&mut self, tab: u64) {
        if self.tab == Some(tab) {
            self.comment = None;
            self.drawing = None;
        }
        self.highlights.remove(&tab);
    }

    /// The pages of `from` in tab `tab` are now those of `to`, its changed copy.
    pub(super) fn swapped(&mut self, tab: u64, from: SourceId, to: SourceId) {
        if self.tab != Some(tab) {
            return;
        }
        let comment = self.comment.as_mut().map(|c| &mut c.page);
        let drawing = self.drawing.as_mut().map(|d| &mut d.page);
        for page in comment.into_iter().chain(drawing) {
            if page.source == from {
                page.source = to;
            }
        }
    }
}

/// `page` without its extra turns: markups are kept as on the page before them.
fn upright(page: PageRef) -> PageRef {
    PageRef { turns: 0, ..page }
}

impl App {
    /// Called every frame, before the window is drawn: puts what was being made in another tab
    /// into its PDF, and makes a highlight that waited for text.
    pub(crate) fn sync_markup(&mut self) {
        let tab = self.tab().map(|t| t.id);
        if tab != self.marking.tab {
            self.finish_markup();
            self.marking.tab = tab;
            self.marking.selecting = false;
            self.marking.refocus = None;
            self.marking.pen_down = false;
        }
        self.resume_highlights();
    }

    pub(crate) fn toggle_markup(&mut self) {
        self.finish_markup();
        self.marking.tool = None;
        self.marking.open = !self.marking.open;
        // One bar at a time, so the pages keep their room.
        if self.marking.open && self.signing.open {
            self.toggle_fill_sign();
        }
    }

    /// Chooses a tool, or puts the chosen one away. With text selected, choosing Highlight
    /// highlights that text.
    pub(crate) fn choose_markup_tool(&mut self, tool: Option<MarkupTool>) {
        self.finish_markup();
        let selected = self.tab().and_then(|t| t.text_selection.as_ref());
        if tool == Some(MarkupTool::Highlight) && selected.is_some_and(|s| !s.is_empty()) {
            self.highlight_selection();
            return;
        }
        self.marking.tool = tool;
        if tool.is_some() {
            self.cancel_placing();
        }
    }

    pub fn comment_open(&self) -> bool {
        self.marking.comment.is_some()
    }

    /// Adds `found` to the PDFs they are on, with one change for each PDF.
    pub(super) fn add_markups(&mut self, tab: u64, mut found: Vec<(SourceId, NewMarkup)>) {
        while let Some(source) = found.first().map(|(s, _)| *s) {
            let (here, rest): (Vec<_>, Vec<_>) = found.into_iter().partition(|(s, _)| *s == source);
            let list = here.into_iter().map(|(_, new)| new).collect();
            self.change_tab_page(
                tab,
                PageRef::new(source, 0),
                Change::Markup(MarkupChange::Add(list)),
                None,
            );
            found = rest;
        }
    }

    /// Starts a line at `at` on `page`. Lines on one page make one drawing.
    pub(crate) fn start_line(&mut self, page: PageRef, at: Pos2) {
        let page = upright(page);
        if self.marking.drawing.as_ref().is_some_and(|d| d.page != page) {
            self.finish_markup();
        }
        let drawing = self.marking.drawing.get_or_insert_with(|| Drawing {
            page,
            lines: Vec::new(),
        });
        drawing.lines.push(vec![at]);
    }

    /// Goes on with the line being drawn. Points closer than a line can show are left out.
    pub(crate) fn extend_line(&mut self, to: Pos2) {
        const STEP: f32 = 0.5;
        let line = self.marking.drawing.as_mut().and_then(|d| d.lines.last_mut());
        if let Some(line) = line
            && line.last().is_none_or(|p| p.distance(to) >= STEP)
        {
            line.push(to);
        }
    }

    /// The page being drawn on, before extra turns.
    pub(crate) fn drawing_on(&self) -> Option<PageRef> {
        self.marking.drawing.as_ref().map(|d| d.page)
    }

    /// The lines drawn on `page` that are not in the PDF yet.
    pub(crate) fn drawn_lines(&self, page: PageRef) -> &[Vec<Pos2>] {
        let drawing = self.marking.drawing.as_ref().filter(|d| d.page == upright(page));
        drawing.map_or(&[], |d| &d.lines)
    }

    /// Undo takes back the last line of a drawing that is being made. Right after a markup it
    /// waits until the markup is in the PDF, so it takes back that one and not an earlier change.
    pub(super) fn undo(&mut self) {
        // A highlight that still waits for the text of its pages is not made at all.
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        if self.undo_line() || self.drop_highlight(tab) {
            return;
        }
        self.finish_markup();
        if !self.changes.undo_later(tab) {
            self.history(Document::undo);
        }
    }

    /// Takes back the last line of the drawing being made. False when there is none.
    fn undo_line(&mut self) -> bool {
        let Some(drawing) = self.marking.drawing.as_mut() else {
            return false;
        };
        drawing.lines.pop();
        if drawing.lines.is_empty() {
            self.marking.drawing = None;
        }
        true
    }

    /// Opens the box for a new note at `at` on the page at `position`.
    pub(crate) fn start_note(&mut self, position: usize, page: PageRef, at: Pos2) {
        self.finish_markup();
        self.marking.tool = None;
        self.open_comment(Comment {
            position,
            page: upright(page),
            about: About::New { at, turns: page.turns },
            rect: Rect::from_center_size(at, eframe::egui::Vec2::splat(crate::engine::markup::NOTE_SIDE)),
            text: String::new(),
            original: String::new(),
            by_keys: false,
            fresh: true,
        });
    }

    /// Opens the box with the comment of a markup on the page at `position`. `by_keys` tells
    /// whether that was asked for with the keyboard.
    pub(crate) fn open_markup(&mut self, position: usize, page: PageRef, markup: &Markup, by_keys: bool) {
        self.finish_markup();
        self.open_comment(Comment {
            position,
            page: upright(page),
            about: About::Existing {
                annot: markup.annot,
                kind: markup.kind,
            },
            rect: markup.rect,
            text: markup.text.clone(),
            original: markup.text.clone(),
            by_keys,
            fresh: true,
        });
    }

    fn open_comment(&mut self, comment: Comment) {
        self.finish_editing(true);
        self.form.choosing = None;
        self.marking.comment = Some(comment);
    }

    /// Puts what is being made into the PDF: the drawing, and the comment in the open box.
    pub(crate) fn finish_markup(&mut self) {
        let Some(tab) = self.marking.tab else { return };
        if let Some(drawing) = self.marking.drawing.take() {
            let shape = Shape::Ink(drawing.lines);
            self.add_markups(
                tab,
                vec![(drawing.page.source, new(drawing.page, shape, String::new()))],
            );
        }
        let Some(comment) = self.marking.comment.take() else {
            return;
        };
        let text = comment.text.trim().to_string();
        match comment.about {
            // A note without text is not added.
            About::New { .. } if text.is_empty() => {}
            About::New { at, turns } => {
                let shape = Shape::Note { at, turns };
                self.add_markups(tab, vec![(comment.page.source, new(comment.page, shape, text))]);
            }
            About::Existing { .. } if text == comment.original.trim() => {}
            About::Existing { annot, .. } => {
                let index = comment.page.index;
                let change = Change::Markup(MarkupChange::SetText { index, annot, text });
                self.change_tab_page(tab, comment.page, change, None);
            }
        }
    }

    /// Closes the comment box without its change.
    pub(crate) fn cancel_comment(&mut self) {
        self.marking.comment = None;
    }

    /// Deletes the markup whose comment box is open.
    pub(crate) fn delete_markup(&mut self) {
        let Some(comment) = self.marking.comment.take() else {
            return;
        };
        if let (Some(tab), About::Existing { annot, .. }) = (self.marking.tab, comment.about) {
            let index = comment.page.index;
            let change = Change::Markup(MarkupChange::Delete { index, annot });
            self.change_tab_page(tab, comment.page, change, None);
        }
    }

    /// A changed copy `to` of `from`, made by `made`, is shown in tab `tab`.
    pub(super) fn markups_swapped(&mut self, tab: u64, (from, to): (SourceId, SourceId), made: Option<&Change>) {
        self.marking.swapped(tab, from, to);
        let added = match made {
            Some(Change::Markup(MarkupChange::Add(list))) => list.as_slice(),
            _ => &[],
        };
        self.marking.cache.swapped(from, to, added);
    }
}

pub(super) fn new(page: PageRef, shape: Shape, text: String) -> NewMarkup {
    NewMarkup {
        index: page.index,
        shape,
        text,
    }
}
