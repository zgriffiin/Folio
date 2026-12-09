//! The assistant panel's state: one conversation per tab, and what the panel's buttons do.
//!
//! Nothing here runs until the user sends a message: the thread, the HTTP client and the key are
//! made or read then. With no conversation, the per-frame cost is one look at an empty map.

use super::App;
use crate::api_key::ApiKey;
use crate::assistant::{Event, Finish, Handle, Mode, ToolAnswer, ToolCall, Transport};
use crate::doc::PageRef;
use crate::engine::Bitmap;
use crate::worker::Placement;
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;

const NO_KEY: &str = "Add your Claude API key in Settings to use the assistant.";

/// A line in the conversation.
pub enum Entry {
    User(String),
    Claude(String),
    /// What the assistant did, such as an edit.
    Note(String),
    Problem(String),
}

/// A button under the conversation that helps after a problem.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    None,
    Retry,
    Settings,
}

/// A tool call the window is working on.
pub struct Pending {
    pub id: String,
    pub work: Work,
}

pub enum Work {
    /// "Ask first": a card waits for Apply or Skip. `revision` is the document's when the card
    /// appeared; a change made since then makes the card's page numbers wrong.
    Confirm {
        call: ToolCall,
        text: String,
        revision: u64,
    },
    /// Page text being read: page numbers and pages.
    Read(Vec<(usize, PageRef)>),
    /// Renders being made: tickets with page numbers, and the finished renders.
    View {
        tickets: Vec<(u64, usize)>,
        done: Vec<(usize, Result<Bitmap, String>)>,
    },
    /// A blank page the worker is making.
    Blank { place: Placement, text: String },
}

pub struct Chat {
    pub input: String,
    pub log: Vec<Entry>,
    pub running: bool,
    pub pending: Option<Pending>,
    pub offer: Offer,
    handle: Option<Handle>,
}

impl Default for Chat {
    fn default() -> Self {
        Self {
            input: String::new(),
            log: Vec::new(),
            running: false,
            pending: None,
            offer: Offer::None,
            handle: None,
        }
    }
}

impl Chat {
    /// Answers the pending tool call, or any call when `pending` was already taken.
    pub(super) fn answer(&self, id: String, answer: ToolAnswer) {
        if let Some(handle) = &self.handle {
            handle.answer(id, answer);
        }
    }
}

/// What the panel's controls ask for.
pub enum Act {
    Toggle,
    Send,
    Stop,
    Retry,
    /// Apply (`true`) or skip the change on the card.
    Decide(bool),
    SetMode(Mode),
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
    /// For tests: replaces the HTTP client.
    transport: Option<Arc<dyn Transport>>,
    /// For tests: replaces the key file and `ANTHROPIC_API_KEY`.
    test_key: Option<Option<ApiKey>>,
}

impl App {
    /// For tests: sends the assistant's requests to `transport` with `key`, and never reads the
    /// key file or the environment.
    pub fn use_assistant_backend(&mut self, transport: Arc<dyn Transport>, key: Option<ApiKey>) {
        self.assistant.transport = Some(transport);
        self.assistant.test_key = Some(key);
    }

    /// The key for a request: the one saved in Settings, or else `ANTHROPIC_API_KEY`.
    fn assistant_key(&self) -> Result<ApiKey, String> {
        if let Some(key) = &self.assistant.test_key {
            return key.clone().ok_or_else(|| NO_KEY.to_string());
        }
        match self.load_api_key() {
            Ok(Some(key)) => Ok(key),
            Ok(None) => std::env::var("ANTHROPIC_API_KEY")
                .ok()
                .and_then(|text| ApiKey::new(&text).ok())
                .ok_or_else(|| NO_KEY.to_string()),
            Err(error) => Err(format!(
                "The saved API key cannot be used. {error} Check it in Settings."
            )),
        }
    }

    pub(super) fn assistant_act(&mut self, ctx: &egui::Context, act: Act) {
        let tab = self.tab().map(|t| t.id);
        match act {
            Act::Toggle => {
                self.assistant.open = !self.assistant.open;
                self.assistant.focus_input = self.assistant.open;
            }
            Act::SetMode(mode) => self.assistant.mode = mode,
            Act::Send => self.assistant_send(ctx),
            Act::Retry => self.assistant_retry(),
            Act::Stop => {
                let Some(chat) = tab.and_then(|id| self.assistant.chats.get_mut(&id)) else {
                    return;
                };
                if let Some(handle) = chat.handle.as_ref().filter(|_| chat.running) {
                    handle.stop();
                    chat.running = false;
                    chat.pending = None;
                    chat.log.push(Entry::Note("Stopped.".into()));
                }
            }
            Act::Decide(apply) => {
                if let Some(id) = tab {
                    self.decide(ctx, id, apply);
                }
            }
        }
    }

    fn assistant_send(&mut self, ctx: &egui::Context) {
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        let key = self.assistant_key();
        let transport = self.assistant.transport.clone();
        let chat = self.assistant.chats.entry(tab).or_default();
        let text = chat.input.trim().to_string();
        if text.is_empty() || chat.running {
            return;
        }
        chat.input.clear();
        chat.offer = Offer::None;
        chat.log.push(Entry::User(text.clone()));
        let key = match key {
            Ok(key) => key,
            Err(problem) => {
                chat.log.push(Entry::Problem(problem));
                chat.offer = Offer::Settings;
                return;
            }
        };
        if chat.handle.is_none() {
            let repaint = ctx.clone();
            match Handle::start(transport, move || repaint.request_repaint()) {
                Ok(handle) => chat.handle = Some(handle),
                Err(error) => {
                    chat.log
                        .push(Entry::Problem(format!("The assistant could not start. {error}")));
                    return;
                }
            }
        }
        if let Some(handle) = chat.handle.as_mut() {
            handle.send(text, key);
            chat.running = true;
        }
    }

    fn assistant_retry(&mut self) {
        let Some(tab) = self.tab().map(|t| t.id) else { return };
        let key = self.assistant_key();
        let Some(chat) = self.assistant.chats.get_mut(&tab) else {
            return;
        };
        let Some(handle) = chat.handle.as_mut().filter(|_| !chat.running) else {
            return;
        };
        chat.offer = Offer::None;
        match key {
            Ok(key) => {
                handle.retry(key);
                chat.running = true;
            }
            Err(problem) => {
                chat.log.push(Entry::Problem(problem));
                chat.offer = Offer::Settings;
            }
        }
    }

    /// Handles what the conversations' threads sent. Called every frame.
    pub(super) fn poll_assistant(&mut self, ctx: &egui::Context) {
        if self.assistant.chats.is_empty() {
            return;
        }
        let ids: Vec<u64> = self
            .assistant
            .chats
            .iter()
            .filter(|(_, c)| c.running)
            .map(|(id, _)| *id)
            .collect();
        for tab in ids {
            let events = self
                .assistant
                .chats
                .get(&tab)
                .and_then(|c| c.handle.as_ref())
                .map(Handle::events);
            for event in events.into_iter().flatten() {
                self.assistant_event(ctx, tab, event);
            }
            self.finish_read(tab);
        }
    }

    fn assistant_event(&mut self, ctx: &egui::Context, tab: u64, event: Event) {
        match event {
            Event::Said(text) => self.chat_log(tab, Entry::Claude(text)),
            Event::Tool { id, call } => self.start_tool(ctx, tab, id, call),
            Event::Finished(finish) => {
                let Some(chat) = self.assistant.chats.get_mut(&tab) else {
                    return;
                };
                chat.running = false;
                chat.pending = None;
                let (problem, offer) = finish_message(finish);
                chat.log.extend(problem.map(Entry::Problem));
                chat.offer = offer;
            }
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

/// What the panel says when a request ends, and the button it offers.
fn finish_message(finish: Finish) -> (Option<String>, Offer) {
    let problem = |text: String, offer| (Some(text), offer);
    match finish {
        Finish::Done => (None, Offer::None),
        Finish::CutOff => problem(
            "The answer was cut off because it got too long. Ask for less at a time.".into(),
            Offer::None,
        ),
        Finish::Refused(category) => {
            let reason = category.map(|c| format!(" Reason given: {c}.")).unwrap_or_default();
            problem(format!("Claude declined this request.{reason}"), Offer::None)
        }
        Finish::Unexpected(reason) => problem(
            format!("Claude stopped for a reason Folio does not know ({reason})."),
            Offer::None,
        ),
        Finish::BadKey(message) => problem(
            format!("Claude did not accept the API key. Check it in Settings. ({message})"),
            Offer::Settings,
        ),
        Finish::Retry(message) => problem(
            format!("Claude is busy or could not be reached. {message}"),
            Offer::Retry,
        ),
        Finish::Failed(message) => problem(format!("The request failed. {message}"), Offer::None),
        Finish::TooManySteps => problem(
            "The assistant stopped after many steps. Send a message to continue.".into(),
            Offer::None,
        ),
    }
}
