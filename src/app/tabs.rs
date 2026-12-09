//! Tab handling: adding and switching tabs, applying edits to the active tab, and zoom.

use super::{App, Tab, Zoom, plural};
use crate::doc::{Document, Edit, EditError, PageRef};
use crate::text::Waiting;
use std::collections::BTreeSet;
use std::path::PathBuf;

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
            zoom: Zoom::FitWidth,
            shown_scale: 1.0,
            scroll_to: None,
            current: 0,
            pinned: None,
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
        let Some(tab) = self.tabs.get_mut(index) else {
            return false;
        };
        match apply_edit(tab, edit) {
            Ok(()) => true,
            Err(error) => {
                self.tell(error.to_string(), true);
                false
            }
        }
    }

    pub(super) fn history(&mut self, step: fn(&mut Document) -> bool) {
        if let Some(tab) = self.tab_mut()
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
            self.tell("Select the pages to copy first.", true);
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

/// Applies an edit to a tab's document as one undo step, and selects the pages it affected.
pub(super) fn apply_edit(tab: &mut Tab, edit: &Edit) -> Result<(), EditError> {
    let affected = tab.doc.apply(edit)?;
    select_after_edit(tab, affected);
    tab.text_selection = None;
    Ok(())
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
