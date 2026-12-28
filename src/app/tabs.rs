//! Tabs: what a tab holds, adding and switching tabs, applying edits to the active tab, and zoom.

use super::{App, Search, plural};
use crate::doc::{Document, Edit, PageRef};
use crate::settings::OpenZoom;
use crate::text::{TextSelection, Waiting};
use eframe::egui::Vec2;
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    FitWidth,
    /// The largest scale that shows every page whole.
    FitPage,
    /// 1.0 shows a page at its printed size.
    Scale(f32),
}

impl Zoom {
    /// The scale on screen; `fitted` is what the fit modes produced last frame.
    pub fn scale(self, fitted: f32) -> f32 {
        match self {
            Self::Scale(s) => s,
            Self::FitWidth | Self::FitPage => fitted,
        }
    }
}

pub struct Tab {
    pub id: u64,
    pub path: Option<PathBuf>,
    /// The file's canonical path, found by the worker, to tell whether a tab shows a file.
    pub canonical: Option<PathBuf>,
    pub name: String,
    pub doc: Document,
    pub selection: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub zoom: Zoom,
    /// The scale that fit-width produced last frame, so zooming starts from what is on screen.
    pub shown_scale: f32,
    pub scroll_to: Option<usize>,
    pub current: usize,
    /// A page the view was sent to, so that page stays the current one while the view stays
    /// there, even when the view cannot scroll to put it on top.
    pub pinned: Option<Pin>,
    /// Where the view was last frame, so a change of scale keeps the same spot in view (#47).
    pub last_view: Option<LastView>,
    /// Where a zoom with the mouse wheel happened, from the top-left corner of the view.
    pub zoom_focus: Option<Vec2>,
    /// Selected text in the page view. Page edits clear it.
    pub text_selection: Option<TextSelection>,
    /// The parts of the selection that wait for the text of a page to be read.
    pub waiting: Waiting,
    /// The open search box and what it found.
    pub search: Option<Search>,
}

/// Where the view was when it was sent to a page. A zoom or a resize changes the scale or the
/// height of the content, and the pin no longer holds then.
#[derive(Clone, Copy)]
pub struct Pin {
    pub page: usize,
    pub offset: f32,
    pub scale: f32,
    pub content_height: f32,
}

/// The view's scroll offset, the scale of the pages, and the view's width, in one frame.
#[derive(Clone, Copy)]
pub struct LastView {
    pub offset: Vec2,
    pub scale: f32,
    pub width: f32,
}

impl Tab {
    pub fn selected(&self) -> Vec<usize> {
        self.selection.iter().copied().collect()
    }
}

/// Pages being dragged from a tab's thumbnail list.
pub struct PageDrag {
    pub tab: u64,
    pub pages: Vec<usize>,
}

impl App {
    pub(super) fn add_tab(&mut self, path: Option<PathBuf>, name: String, doc: Document) {
        self.tabs.push(Tab {
            id: self.next_tab,
            path,
            canonical: None,
            name,
            doc,
            selection: BTreeSet::new(),
            anchor: None,
            zoom: match self.settings.open_zoom {
                OpenZoom::FitPage => Zoom::FitPage,
                OpenZoom::FitWidth => Zoom::FitWidth,
            },
            shown_scale: 1.0,
            scroll_to: None,
            current: 0,
            pinned: None,
            last_view: None,
            zoom_focus: None,
            text_selection: None,
            waiting: Waiting::default(),
            search: None,
        });
        self.next_tab += 1;
        self.active = self.tabs.len() - 1;
    }

    pub(super) fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    pub(super) fn cycle_tab(&mut self, step: isize) {
        if !self.tabs.is_empty() {
            let len = self.tabs.len() as isize;
            self.active = (self.active as isize + step).rem_euclid(len) as usize;
        }
    }

    /// Applies an edit to the active tab. Returns false and shows why when it is rejected.
    pub(super) fn edit(&mut self, edit: &Edit) -> bool {
        self.edit_tab(self.active, edit)
    }

    /// Applies an edit to the tab at `index`. Returns false and shows why when it is rejected.
    pub(super) fn edit_tab(&mut self, index: usize, edit: &Edit) -> bool {
        self.finish_markup();
        let Some(tab) = self.tabs.get_mut(index) else {
            return false;
        };
        match tab.doc.apply(edit) {
            Ok(affected) => {
                self.form.reset();
                self.signing.stop();
                select_after_edit(tab, affected);
                tab.text_selection = None;
                true
            }
            Err(error) => {
                self.tell(error.to_string(), false);
                false
            }
        }
    }

    pub(super) fn history(&mut self, step: fn(&mut Document) -> bool) {
        if let Some(tab) = self.tab().map(|t| t.id) {
            self.history_of(tab, step);
        }
    }

    /// `history` for the tab `tab`, which need not be the active one.
    pub(super) fn history_of(&mut self, tab: u64, step: fn(&mut Document) -> bool) {
        self.finish_markup();
        self.form.reset();
        self.signing.stop();
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab)
            && step(&mut tab.doc)
        {
            tab.selection.clear();
            tab.text_selection = None;
            tab.anchor = None;
        }
    }

    /// Drops dragged pages: a move within one tab, a copy into another.
    pub(super) fn drop_pages(&mut self, from: u64, pages: &[usize], to: u64, at: usize) {
        let Some(target) = self.tabs.iter().position(|t| t.id == to) else {
            return;
        };
        self.active = target;
        if from == to {
            self.edit(&Edit::Move {
                pages: pages.to_vec(),
                to: at,
            });
            return;
        }
        let Some(source) = self.tabs.iter().find(|t| t.id == from) else {
            return;
        };
        let copied: Vec<PageRef> = pages
            .iter()
            .filter_map(|&i| source.doc.pages().get(i).copied())
            .collect();
        let count = copied.len();
        if !self.edit(&Edit::Insert { pages: copied, at }) {
            return;
        }
        let name = self.tabs[target].name.clone();
        self.tell(
            format!(
                "Copied {count} page{} into {name}. Save {name} to keep them.",
                plural(count)
            ),
            false,
        );
    }

    pub(super) fn copy_to_new_tab(&mut self) {
        let Some(tab) = self.tab() else { return };
        let pages: Vec<PageRef> = tab
            .selection
            .iter()
            .filter_map(|&i| tab.doc.pages().get(i).copied())
            .collect();
        if pages.is_empty() {
            self.tell("Select the pages to copy first.", false);
            return;
        }
        let name = format!("Untitled {}", self.next_tab);
        self.add_tab(None, name, Document::unsaved(pages));
    }

    pub(super) fn set_zoom(&mut self, zoom: Zoom) {
        if let Some(tab) = self.tab_mut() {
            tab.zoom = zoom;
            tab.scroll_to = Some(tab.current);
        }
    }

    pub(super) fn zoom_by(&mut self, factor: f32) {
        if let Some(tab) = self.tab_mut() {
            let base = tab.zoom.scale(tab.shown_scale);
            tab.zoom = Zoom::Scale((base * factor).clamp(0.1, 8.0));
        }
    }
}

fn select_after_edit(tab: &mut Tab, affected: Vec<usize>) {
    tab.anchor = affected.first().copied();
    if let Some(&first) = affected.first() {
        tab.scroll_to = Some(first);
    }
    tab.selection = affected.into_iter().collect();
    let len = tab.doc.len();
    tab.current = tab.current.min(len.saturating_sub(1));
}
