//! Running the assistant's tool calls on the conversation's tab, which need not be the active one.
//!
//! Edits go through `Document::apply` like the toolbar's, one undo step each. Text comes from
//! the text cache, and renders from the worker at a lower priority than the pages in view.

use super::assistant::{Entry, Pending, Work};
use super::tabs::apply_edit;
use super::{App, plural};
use crate::assistant::describe::{describe, pages};
use crate::assistant::{Mode, ToolAnswer, ToolCall};
use crate::doc::PageRef;
use crate::engine::Bitmap;
use crate::text::{PageSlice, copy_text};
use crate::worker::{Command, Placement};
use eframe::egui;
use std::fmt::Write;

/// The width of the page images Claude looks at, in pixels.
const VIEW_WIDTH: u32 = 1000;
/// The most characters of page text one tool result holds.
const MAX_TEXT: usize = 100_000;

impl App {
    fn tab_index(&self, tab: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == tab)
    }

    fn answer(&self, tab: u64, id: String, answer: ToolAnswer) {
        if let Some(chat) = self.assistant.chats.get(&tab) {
            chat.answer(id, answer);
        }
    }

    fn set_pending(&mut self, tab: u64, id: String, work: Work) {
        if let Some(chat) = self.assistant.chats.get_mut(&tab) {
            chat.pending = Some(Pending { id, work });
        }
    }

    pub(super) fn start_tool(&mut self, ctx: &egui::Context, tab: u64, id: String, call: ToolCall) {
        let Some(index) = self.tab_index(tab) else { return };
        let len = self.tabs[index].doc.len();
        if let Err(error) = call.check(len) {
            return self.answer(tab, id, ToolAnswer::Error(error));
        }
        match call {
            ToolCall::GetDocument => self.answer(tab, id, ToolAnswer::Text(self.document_summary(index))),
            ToolCall::ReadText(numbers) => {
                let pages = self.tabs[index].doc.pages();
                let read = numbers.iter().map(|&n| (n, pages[n - 1])).collect();
                self.set_pending(tab, id, Work::Read(read));
                self.finish_read(tab);
            }
            ToolCall::ViewPages(numbers) => self.view_pages(tab, index, id, &numbers),
            ToolCall::GoTo(page) => {
                let shown = &mut self.tabs[index];
                shown.scroll_to = Some(page - 1);
                shown.current = page - 1;
                self.answer(tab, id, ToolAnswer::Text(format!("Page {page} is in view.")));
            }
            ToolCall::Copy(text) => {
                ctx.copy_text(text);
                self.chat_log(tab, Entry::Note("Copied text to the clipboard.".into()));
                self.answer(tab, id, ToolAnswer::Text("Copied to the clipboard.".into()));
            }
            call if self.assistant.mode == Mode::AskFirst => {
                let text = describe(&call, len);
                let revision = self.tabs[index].doc.revision();
                self.set_pending(tab, id, Work::Confirm { call, text, revision });
            }
            call => self.run_edit(tab, index, id, &call),
        }
    }

    /// Applies (`true`) or skips the change on the active tab's card.
    pub(super) fn decide(&mut self, ctx: &egui::Context, tab: u64, apply: bool) {
        let Some(index) = self.tab_index(tab) else { return };
        let Some(chat) = self.assistant.chats.get_mut(&tab) else {
            return;
        };
        let Some(Pending {
            id,
            work: Work::Confirm { call, text, revision },
        }) = chat.pending.take_if(|p| matches!(p.work, Work::Confirm { .. }))
        else {
            return;
        };
        if !apply {
            chat.log.push(Entry::Note(format!("Skipped: {text}.")));
            let declined = format!("The user declined this change: {text}. Do not make it unless they ask again.");
            return chat.answer(id, ToolAnswer::Text(declined));
        }
        if self.tabs[index].doc.revision() != revision {
            chat.log.push(Entry::Problem(format!(
                "Not applied: the pages changed after this was proposed. {text}."
            )));
            let error = "The pages changed before the user applied this, so it was not made. Read the document again.";
            return chat.answer(id, ToolAnswer::Error(error.into()));
        }
        self.run_edit(tab, index, id, &call);
        ctx.request_repaint();
    }

    fn run_edit(&mut self, tab: u64, index: usize, id: String, call: &ToolCall) {
        let len = self.tabs[index].doc.len();
        let text = describe(call, len);
        if let ToolCall::InsertBlank { page, after } = *call {
            let page = self.tabs[index].doc.pages()[page - 1];
            let place = Placement {
                source: page.source,
                index: page.index,
                after,
            };
            let size = self.page_size(page);
            self.blanking += 1;
            self.worker.send(Command::Blank { tab, place, size });
            return self.set_pending(tab, id, Work::Blank { place, text });
        }
        let Some(edit) = call.edit() else { return };
        let answer = match apply_edit(&mut self.tabs[index], &edit) {
            Ok(()) => self.edit_done(tab, index, &text),
            Err(error) => ToolAnswer::Error(error.to_string()),
        };
        self.answer(tab, id, answer);
    }

    /// Notes an edit in the conversation and returns its result for Claude.
    fn edit_done(&mut self, tab: u64, index: usize, text: &str) -> ToolAnswer {
        self.chat_log(tab, Entry::Note(format!("{text}: done. Ctrl+Z undoes it.")));
        let len = self.tabs[index].doc.len();
        ToolAnswer::Text(format!("Done: {text}. The document now has {len} page{}.", plural(len)))
    }

    /// The worker finished a blank page that a tool call asked for, or could not add it.
    pub(super) fn blank_answered(&mut self, tab: u64, place: Placement, outcome: &Result<(), String>) {
        let Some(chat) = self.assistant.chats.get_mut(&tab) else {
            return;
        };
        let Some(Pending {
            id,
            work: Work::Blank { text, .. },
        }) = chat
            .pending
            .take_if(|p| matches!(p.work, Work::Blank { place: p, .. } if p == place))
        else {
            return;
        };
        let answer = match (outcome, self.tab_index(tab)) {
            (Ok(()), Some(index)) => self.edit_done(tab, index, &text),
            (Err(error), _) => ToolAnswer::Error(error.clone()),
            (Ok(()), None) => return,
        };
        self.answer(tab, id, answer);
    }

    /// Answers a text read once every page's text is ready.
    pub(super) fn finish_read(&mut self, tab: u64) {
        let Some(Work::Read(pages)) = self
            .assistant
            .chats
            .get(&tab)
            .and_then(|c| c.pending.as_ref())
            .map(|p| &p.work)
        else {
            return;
        };
        let pages = pages.clone();
        let texts: Vec<_> = pages.iter().map(|&(_, page)| self.page_text(page)).collect();
        if texts.iter().any(Option::is_none) {
            return;
        }
        let mut out = String::new();
        for ((number, _), text) in pages.iter().zip(texts.iter().flatten()) {
            let copied = copy_text(
                &[PageSlice {
                    text,
                    range: 0..text.chars.len(),
                }],
                true,
            );
            if copied.trim().is_empty() {
                let _ = writeln!(
                    out,
                    "Page {number} has no text. It may be a scan: look at it with view_pages.\n"
                );
            } else {
                let _ = writeln!(out, "Page {number}:\n{}\n", copied.trim_end());
            }
        }
        if out.len() > MAX_TEXT {
            let cut = (0..=MAX_TEXT).rev().find(|&i| out.is_char_boundary(i)).unwrap_or(0);
            out.truncate(cut);
            out.push_str("\n[The text was cut here. Read fewer pages at a time.]");
        }
        if let Some(Pending { id, .. }) = self.assistant.chats.get_mut(&tab).and_then(|c| c.pending.take()) {
            self.answer(tab, id, ToolAnswer::Text(out));
        }
    }

    fn view_pages(&mut self, tab: u64, index: usize, id: String, numbers: &[usize]) {
        let mut tickets = Vec::new();
        for &number in numbers {
            let page: PageRef = self.tabs[index].doc.pages()[number - 1];
            let ticket = self.assistant.next_ticket;
            self.assistant.next_ticket += 1;
            self.worker.send(Command::Snapshot {
                ticket,
                page,
                width: VIEW_WIDTH,
            });
            tickets.push((ticket, number));
        }
        let done = Vec::new();
        self.set_pending(tab, id, Work::View { tickets, done });
    }

    /// A render for `view_pages` is ready. The answer goes once all its pages are.
    pub(super) fn snapshot_ready(&mut self, ticket: u64, result: Result<Bitmap, String>) {
        let waits =
            |work: &Work| matches!(work, Work::View { tickets, .. } if tickets.iter().any(|(t, _)| *t == ticket));
        let Some(chat) = self
            .assistant
            .chats
            .values_mut()
            .find(|c| c.pending.as_ref().is_some_and(|p| waits(&p.work)))
        else {
            // Its conversation was stopped or closed.
            return;
        };
        let Some(Pending {
            work: Work::View { tickets, done },
            ..
        }) = chat.pending.as_mut()
        else {
            return;
        };
        if let Some(at) = tickets.iter().position(|(t, _)| *t == ticket) {
            done.push((tickets.remove(at).1, result));
        }
        if !tickets.is_empty() {
            return;
        }
        if let Some(Pending {
            id,
            work: Work::View { mut done, .. },
        }) = chat.pending.take()
        {
            done.sort_by_key(|(number, _)| *number);
            chat.answer(id, ToolAnswer::Pages(done));
        }
    }

    /// The tab's name, its pages' sizes and turns, the page in view, and the selection.
    fn document_summary(&self, index: usize) -> String {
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
