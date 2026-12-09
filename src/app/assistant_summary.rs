//! The answer to `get_document`: the tab's name, its pages' sizes and turns, the page in view,
//! and the selection.

use super::App;
use crate::assistant::describe::pages;
use crate::doc::PageRef;
use std::fmt::Write;

impl App {
    pub(super) fn document_summary(&self, index: usize) -> String {
        let tab = &self.tabs[index];
        let mut out = format!("File: {}\nPages: {}\n", tab.name, tab.doc.len());
        self.size_lines(tab.doc.pages(), &mut out);
        let _ = writeln!(out, "The user is looking at page {}.", tab.current + 1);
        let selected: Vec<usize> = tab.selection.iter().map(|i| i + 1).collect();
        if selected.is_empty() {
            out.push_str("No pages are selected.");
        } else {
            let _ = write!(out, "Selected: {}.", pages(&selected));
        }
        out
    }

    /// One line per run of pages of the same size and turns: "Pages 1 to 3: 612 × 792 points,
    /// portrait".
    fn size_lines(&self, list: &[PageRef], out: &mut String) {
        let mut start = 0;
        for i in 1..=list.len() {
            let (first, size) = (list[start], self.page_size(list[start]));
            if list
                .get(i)
                .is_some_and(|p| p.turns == first.turns && self.page_size(*p) == size)
            {
                continue;
            }
            let numbers: Vec<usize> = (start + 1..=i).collect();
            let shape = if size.width > size.height {
                "landscape"
            } else {
                "portrait"
            };
            let turned = match first.turns {
                0 => String::new(),
                t => format!(", turned {}° clockwise in Folio", u32::from(t) * 90),
            };
            let run = capital(&pages(&numbers));
            let _ = writeln!(
                out,
                "{run}: {:.0} × {:.0} points, {shape}{turned}",
                size.width, size.height
            );
            start = i;
        }
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}
