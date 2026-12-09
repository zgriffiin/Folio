//! The assistant panel's state: one conversation per tab, and what the panel's buttons do.
//!
//! Nothing here runs until the user sends a message: the HTTP client and the key are made or
//! read then. While no request runs, the per-frame cost is one look at a flag.

use super::App;
use crate::api_key::ApiKey;
use crate::assistant::{Handle, Mode, ToolAnswer, ToolCall, Transport};
use crate::doc::PageRef;
use crate::engine::Bitmap;
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const NO_KEY: &str = "Add your Claude API key in Settings to use the assistant. Get a key at \
    console.anthropic.com.";
const NOT_HERE: &str = "The assistant is not available in this run.";

/// A line in the conversation.
pub enum Entry {
    User(String),
    Claude(String),
    /// What the assistant did, such as an edit.
    Note(String),
    Problem(String),
}

/// A button under the conversation that helps after a problem.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Offer {
    #[default]
    None,
    Retry,
    Settings,
}

/// A tool call the window is working on.
pub struct Pending {
    pub id: String,
    pub work: Work,
    /// The document's revision when the call started. A read or a render shows Claude the
    /// pages as they were then, even when the user changes them before it is ready.
    pub(super) started: u64,
}

pub enum Work {
    /// "Ask first": a card waits for Apply or Skip.
    Confirm { call: ToolCall, text: String },
    /// Page text being read: page numbers and pages.
    Read(Vec<(usize, PageRef)>),
    /// Renders being made: tickets with page numbers, and the finished renders.
    View {
        tickets: Vec<(u64, usize)>,
        done: Vec<(usize, Result<Bitmap, String>)>,
    },
    /// A blank page the worker is making, by ticket. Without this entry, the page is not
    /// inserted when it comes.
    Blank { ticket: u64, text: String },
}

#[derive(Default)]
pub struct Chat {
    pub input: String,
    pub log: Vec<Entry>,
    pub running: bool,
    pub pending: Option<Pending>,
    pub offer: Offer,
    /// A message that was not sent for want of a key, for "Send again".
    pub unsent: Option<String>,
    /// The document's revision as Claude last saw it: through get_document, a read or a
    /// render (as of when it started), its own edit, or else when the conversation began.
    /// After a change since then, Claude's page numbers may be wrong.
    pub(super) seen: Option<u64>,
    handle: Option<Handle>,
}

impl Chat {
    /// Answers a tool call of the running request.
    pub(super) fn answer(&self, id: String, answer: ToolAnswer) {
        if let Some(handle) = &self.handle {
            handle.answer(id, answer);
        }
    }

    pub(super) fn events(&self) -> Vec<crate::assistant::Event> {
        self.handle.as_ref().map(Handle::events).unwrap_or_default()
    }
}

/// What the panel's controls ask for.
pub enum Act {
    Toggle,
    Send,
    /// Sends the message that waited for a key.
    SendAgain,
    Stop,
    Retry,
    /// Apply (`true`) or skip the change on the card.
    Decide(bool),
    SetMode(Mode),
    /// Ends the tab's conversation and starts an empty one.
    NewConversation,
}

#[derive(Default)]
pub struct Assistant {
    pub open: bool,
    pub mode: Mode,
    /// Conversations by tab.
    pub chats: HashMap<u64, Chat>,
    /// Put the keyboard in the message box on the next frame.
    pub focus_input: bool,
    pub(super) next_ticket: u64,
    /// Set by a request's thread when it has news, so frames without news skip the chats.
    pub(super) wake: Arc<AtomicBool>,
    /// Only `App::new` may use the real API and `ANTHROPIC_API_KEY`, so a test that forgot its
    /// fake never sends anything.
    pub(super) real_api: bool,
    /// For tests: replaces the HTTP client.
    transport: Option<Arc<dyn Transport>>,
    /// For tests: a key that replaces the key file.
    test_key: Option<ApiKey>,
}

impl App {
    /// For tests: sends the assistant's requests to `transport`, with `key` when given, or else
    /// the key saved in Settings. The environment is never read.
    pub fn use_assistant_backend(&mut self, transport: Arc<dyn Transport>, key: Option<ApiKey>) {
        self.assistant.transport = Some(transport);
        self.assistant.test_key = key;
    }

    /// The key for a request: the one saved in Settings, or else `ANTHROPIC_API_KEY`.
    fn assistant_key(&self) -> Result<ApiKey, String> {
        if let Some(key) = &self.assistant.test_key {
            return Ok(key.clone());
        }
        match self.load_api_key() {
            Ok(Some(key)) => Ok(key),
            Ok(None) => std::env::var("ANTHROPIC_API_KEY")
                .ok()
                .filter(|_| self.assistant.real_api)
                .and_then(|text| ApiKey::new(&text).ok())
                .ok_or_else(|| NO_KEY.to_string()),
            Err(error) => Err(format!(
                "The saved API key cannot be used. {error} Check it in Settings."
            )),
        }
    }

    pub(super) fn revision(&self, tab: u64) -> Option<u64> {
        self.tabs.iter().find(|t| t.id == tab).map(|t| t.doc.revision())
    }

    pub(super) fn assistant_act(&mut self, ctx: &egui::Context, act: Act) {
        let tab = self.tab().map_or(0, |t| t.id);
        match act {
            Act::Toggle => {
                self.assistant.open = !self.assistant.open;
                self.assistant.focus_input = self.assistant.open;
            }
            Act::SetMode(mode) => self.assistant.mode = mode,
            _ if tab == 0 => {}
            Act::Send => self.assistant_send(ctx, tab),
            Act::SendAgain => {
                if let Some(text) = self.assistant.chats.get_mut(&tab).and_then(|c| c.unsent.take()) {
                    self.start_request(ctx, tab, Some(text));
                }
            }
            Act::Retry => self.start_request(ctx, tab, None),
            Act::Stop => {
                if let Some(chat) = self.assistant.chats.get_mut(&tab).filter(|c| c.running) {
                    if let Some(handle) = chat.handle.as_mut() {
                        handle.stop();
                    }
                    chat.running = false;
                    chat.pending = None;
                    chat.log.push(Entry::Note("Stopped.".into()));
                }
            }
            Act::Decide(apply) => self.decide(ctx, tab, apply),
            Act::NewConversation => {
                // Dropping the conversation stops its request; a blank page it waits for is
                // not inserted.
                self.assistant.chats.insert(tab, Chat::default());
                self.assistant.focus_input = true;
            }
        }
    }

    fn assistant_send(&mut self, ctx: &egui::Context, tab: u64) {
        let chat = self.assistant.chats.entry(tab).or_default();
        let text = chat.input.trim().to_string();
        if text.is_empty() || chat.running {
            return;
        }
        chat.input.clear();
        chat.log.push(Entry::User(text.clone()));
        self.start_request(ctx, tab, Some(text));
    }

    /// Sends `text`, or the conversation again when `text` is `None`.
    fn start_request(&mut self, ctx: &egui::Context, tab: u64, text: Option<String>) {
        let key = match (&self.assistant.transport, self.assistant.real_api) {
            (None, false) => Err((NOT_HERE.to_string(), Offer::None)),
            _ => self.assistant_key().map_err(|problem| (problem, Offer::Settings)),
        };
        let revision = self.revision(tab);
        let transport = self.assistant.transport.clone();
        let notify = self.notify(ctx);
        let Some(chat) = self.assistant.chats.get_mut(&tab).filter(|c| !c.running) else {
            return;
        };
        chat.offer = Offer::None;
        let key = match key {
            Ok(key) => key,
            Err((problem, offer)) => {
                chat.log.push(Entry::Problem(problem));
                chat.offer = offer;
                chat.unsent = text;
                return;
            }
        };
        let handle = chat.handle.get_or_insert_with(|| Handle::new(transport, notify));
        let sent = match &text {
            Some(text) => handle.send(text, key),
            None => handle.retry(key),
        };
        match sent {
            Ok(()) => {
                chat.running = true;
                chat.seen = chat.seen.or(revision);
            }
            Err(error) => chat
                .log
                .push(Entry::Problem(format!("The assistant could not start. {error}"))),
        }
    }

    /// What a request's thread calls when it has news: it marks the news and asks for a frame.
    fn notify(&self, ctx: &egui::Context) -> impl Fn() + Send + Sync + 'static {
        let (repaint, wake) = (ctx.clone(), self.assistant.wake.clone());
        move || {
            wake.store(true, Ordering::Release);
            repaint.request_repaint();
        }
    }

    pub(super) fn chat_log(&mut self, tab: u64, entry: Entry) {
        if let Some(chat) = self.assistant.chats.get_mut(&tab) {
            chat.log.push(entry);
        }
    }

    /// The conversations' pages whose text is being read, so the text cache keeps them.
    pub(super) fn assistant_reading(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.assistant
            .chats
            .values()
            .filter_map(|c| match c.pending.as_ref().map(|p| &p.work) {
                Some(Work::Read(pages)) => Some(pages),
                _ => None,
            })
            .flatten()
            .map(|(_, page)| (page.source, page.index))
    }
}
