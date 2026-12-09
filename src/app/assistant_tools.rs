//! Running the assistant's tool calls on the conversation's tab, which need not be the active one.
//!
//! Edits go through `Document::apply` like the toolbar's, one undo step each. Text comes from
//! the text cache, and renders from the worker at a lower priority than the pages in view.

use super::assistant::{Entry, Pending, Work};
use super::blank::fingerprint;
use super::tabs::apply_edit;
use super::{App, plural};
use crate::assistant::describe::{describe, past};
use crate::assistant::{Mode, ToolAnswer, ToolCall, fit_width};
use crate::engine::Bitmap;
use crate::text::{PageSlice, copy_text};
use crate::worker::{Command, Placement};
use eframe::egui;
use std::fmt::Write;

/// The most characters of page text one tool result holds.
const MAX_TEXT: usize = 100_000;
const STALE: &str = "Not done: the pages changed since you last looked. Call get_document or read the pages again.";
const NOT_SAVED: &str = "Not saved yet: Ctrl+S saves, Ctrl+Z undoes.";

impl App {
    fn tab_index(&self, tab: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == tab)
    }

    /// Answers a tool call of `tab`'s conversation.
    pub(super) fn answer(&self, tab: u64, id: String, answer: ToolAnswer) {
        if let Some(chat) = self.assistant.chats.get(&tab) {
            chat.answer(id, answer);
        }
    }

    /// Claude is shown the document as it was at `revision`. Only this, Claude's own edits
    /// and the first message change what Claude has seen; errors, refusals, Skip, GoTo and
    /// Copy show it nothing.
    fn saw(&mut self, tab: u64, revision: u64) {
        if let Some(chat) = self.assistant.chats.get_mut(&tab) {
            chat.seen = Some(revision);
        }
    }

    /// Claude's own edit changed the document from `before`: when Claude had seen `before`, it
    /// knows the result too. A user change in between (while a blank page was being made)
    /// stays unseen.
    fn saw_own_edit(&mut self, tab: u64, before: u64) {
        let now = self.revision(tab);
        if let Some(chat) = self.assistant.chats.get_mut(&tab)
            && chat.seen == Some(before)
        {
            chat.seen = now;
        }
    }

    fn set_pending(&mut self, tab: u64, id: String, work: Work) {
        let started = self.revision(tab).unwrap_or_default();
        if let Some(chat) = self.assistant.chats.get_mut(&tab) {
            chat.pending = Some(Pending { id, work, started });
        }
    }

    /// True when the document changed since Claude last saw it: its page numbers may point at
    /// other pages now.
    fn stale(&self, tab: u64, index: usize) -> bool {
        let seen = self.assistant.chats.get(&tab).and_then(|c| c.seen);
        seen.is_some_and(|seen| seen != self.tabs[index].doc.revision())
    }

    pub(super) fn start_tool(&mut self, ctx: &egui::Context, tab: u64, id: String, call: ToolCall) {
        let Some(index) = self.tab_index(tab) else { return };
        let len = self.tabs[index].doc.len();
        if let Err(error) = call.check(len) {
            return self.answer(tab, id, ToolAnswer::Error(error));
        }
        if call.changes_document() && self.stale(tab, index) {
            return self.answer(tab, id, ToolAnswer::Error(STALE.into()));
        }
        match call {
            ToolCall::GetDocument => {
                let summary = self.document_summary(index);
                self.saw(tab, self.tabs[index].doc.revision());
                self.answer(tab, id, ToolAnswer::Text(summary));
            }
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
            // In "Ask first", the clipboard waits for the user too: text from a document could
            // try to put a command there.
            call if self.assistant.mode == Mode::AskFirst => {
                let text = describe(&call, len);
                self.set_pending(tab, id, Work::Confirm { call, text });
            }
            call => self.run_change(ctx, tab, index, id, &call),
        }
    }

    /// Applies (`true`) or skips the change on the tab's card.
    pub(super) fn decide(&mut self, ctx: &egui::Context, tab: u64, apply: bool) {
        let Some(index) = self.tab_index(tab) else { return };
        let Some(Pending {
            id,
            work: Work::Confirm { call, text },
            ..
        }) = self
            .assistant
            .chats
            .get_mut(&tab)
            .and_then(|c| c.pending.take_if(|p| matches!(p.work, Work::Confirm { .. })))
        else {
            return;
        };
        if !apply {
            self.chat_log(tab, Entry::Note(format!("Skipped: {text}.")));
            let declined = format!("The user declined this change: {text}. Do not make it unless they ask again.");
            return self.answer(tab, id, ToolAnswer::Text(declined));
        }
        if call.changes_document() && self.stale(tab, index) {
            let problem = format!("Not applied: the pages changed after Claude last looked. {text}.");
            self.chat_log(tab, Entry::Problem(problem));
            return self.answer(tab, id, ToolAnswer::Error(STALE.into()));
        }
        self.run_change(ctx, tab, index, id, &call);
        ctx.request_repaint();
    }

    /// Copies text, or changes the document.
    fn run_change(&mut self, ctx: &egui::Context, tab: u64, index: usize, id: String, call: &ToolCall) {
        let text = describe(call, self.tabs[index].doc.len());
        if let ToolCall::Copy(copied) = call {
            ctx.copy_text(copied.clone());
            self.chat_log(tab, Entry::Note(format!("{}.", past(&text))));
            return self.answer(tab, id, ToolAnswer::Text("Copied to the clipboard.".into()));
        }
        if let ToolCall::InsertBlank { page, after } = *call {
            let pages = self.tabs[index].doc.pages();
            let place = Placement {
                source: pages[page - 1].source,
                index: pages[page - 1].index,
                position: page - 1,
                list: fingerprint(pages),
                after,
            };
            let page = pages[page - 1];
            let size = self.page_size(page);
            let ticket = self.ticket();
            self.blanking += 1;
            self.worker.send(Command::Blank {
                tab,
                place,
                size,
                ticket: Some(ticket),
            });
            return self.set_pending(tab, id, Work::Blank { ticket, text });
        }
        let Some(edit) = call.edit() else { return };
        let before = self.tabs[index].doc.revision();
        let answer = match apply_edit(&mut self.tabs[index], &edit) {
            Ok(()) if self.tabs[index].doc.revision() == before => {
                let nothing = format!("Nothing changed: {text} leaves the pages as they are.");
                self.chat_log(tab, Entry::Note(nothing.clone()));
                ToolAnswer::Text(nothing)
            }
            Ok(()) => self.edit_done(tab, index, &text, before),
            Err(error) => ToolAnswer::Error(error.to_string()),
        };
        self.answer(tab, id, answer);
    }

    fn ticket(&mut self) -> u64 {
        self.assistant.next_ticket += 1;
        self.assistant.next_ticket
    }

    /// Notes Claude's edit, which changed the document from revision `before`, and returns its
    /// result for Claude.
    fn edit_done(&mut self, tab: u64, index: usize, text: &str, before: u64) -> ToolAnswer {
        self.saw_own_edit(tab, before);
        self.chat_log(tab, Entry::Note(format!("{}. {NOT_SAVED}", past(text))));
        let len = self.tabs[index].doc.len();
        ToolAnswer::Text(format!("Done: {text}. The document now has {len} page{}.", plural(len)))
    }

    /// True while a conversation waits for the blank page with `ticket`. After Stop, it does
    /// not, and the page is not inserted.
    pub(super) fn blank_wanted(&self, ticket: u64) -> bool {
        self.assistant
            .chats
            .values()
            .any(|c| matches!(c.pending.as_ref().map(|p| &p.work), Some(Work::Blank { ticket: t, .. }) if *t == ticket))
    }

    /// The worker finished a blank page that a tool call asked for, or could not add it.
    /// `before` is the document's revision just before the insert.
    pub(super) fn blank_answered(&mut self, tab: u64, (ticket, before): (u64, u64), outcome: &Result<(), String>) {
        let Some(Pending {
            id,
            work: Work::Blank { text, .. },
            ..
        }) = self.assistant.chats.get_mut(&tab).and_then(|c| {
            c.pending
                .take_if(|p| matches!(p.work, Work::Blank { ticket: t, .. } if t == ticket))
        })
        else {
            return;
        };
        let answer = match (outcome, self.tab_index(tab)) {
            (Ok(()), Some(index)) => self.edit_done(tab, index, &text, before),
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
            let range = 0..text.chars.len();
            let copied = copy_text(&[PageSlice { text, range }], true);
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
        if let Some(Pending { id, started, .. }) = self.assistant.chats.get_mut(&tab).and_then(|c| c.pending.take()) {
            self.saw(tab, started);
            self.answer(tab, id, ToolAnswer::Text(out));
        }
    }

    /// Asks the worker for page images that fit the box the API reads without scaling.
    fn view_pages(&mut self, tab: u64, index: usize, id: String, numbers: &[usize]) {
        let mut tickets = Vec::new();
        for &number in numbers {
            let page = self.tabs[index].doc.pages()[number - 1];
            let width = fit_width(self.page_size(page));
            let ticket = self.ticket();
            self.worker.send(Command::Snapshot { ticket, page, width });
            tickets.push((ticket, number));
        }
        let done = Vec::new();
        self.set_pending(tab, id, Work::View { tickets, done });
    }

    /// A render for `view_pages` is ready. The answer goes once all its pages are.
    pub(super) fn snapshot_ready(&mut self, ticket: u64, result: Result<Bitmap, String>) {
        let waits =
            |work: &Work| matches!(work, Work::View { tickets, .. } if tickets.iter().any(|(t, _)| *t == ticket));
        let Some((&tab, chat)) = self
            .assistant
            .chats
            .iter_mut()
            .find(|(_, c)| c.pending.as_ref().is_some_and(|p| waits(&p.work)))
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
            started,
        }) = chat.pending.take()
        {
            done.sort_by_key(|(number, _)| *number);
            self.saw(tab, started);
            self.answer(tab, id, ToolAnswer::Pages(done));
        }
    }
}
