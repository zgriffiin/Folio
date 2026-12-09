//! The AI assistant: a conversation with Claude that reads the pages of one tab and changes them.
//!
//! Each request runs on its own thread, which sends the conversation and runs the tool loop.
//! The thread never touches a document or PDFium: for each tool call it asks the window
//! ([`Event::Tool`]), and the window answers from the tab, the text cache and the worker
//! ([`Handle::answer`]). Edits go through `doc::Edit` like any other change.

mod api;
pub mod describe;
mod http;
mod image;
mod session;
pub mod tools;

pub use api::{API_VERSION, BETA, MODEL};
pub use http::{HttpRequest, HttpResponse, Transport, Ureq};
pub use image::fit_width;
pub use tools::ToolCall;

use crate::api_key::ApiKey;
use crate::engine::Bitmap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Whether changes wait for the user's Apply or happen at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    AskFirst,
    ApplyNow,
}

/// What the assistant's thread tells the window.
#[derive(Debug)]
pub enum Event {
    /// Text from Claude.
    Said(String),
    /// A tool to run on the conversation's tab. The thread waits for the answer with this id.
    Tool {
        id: String,
        call: ToolCall,
    },
    Finished(Finish),
}

/// How a request ended.
#[derive(Debug, PartialEq)]
pub enum Finish {
    Done,
    /// The answer reached the token limit.
    CutOff,
    /// Claude declined; the category, when the API gives one.
    Refused(Option<String>),
    /// A stop reason Folio does not know.
    Unexpected(String),
    /// The API did not accept the key.
    BadKey(String),
    /// Busy, overloaded or unreachable: the user may try again.
    Retry(String),
    /// The API refused the request, for example as too large: a new conversation can help.
    Rejected(String),
    Failed(String),
    /// The tool loop ran too many rounds.
    TooManySteps,
}

/// The window's answer to a tool call.
pub enum ToolAnswer {
    Text(String),
    Error(String),
    /// Renders of pages, by 1-based page number; the thread makes PNG images of them.
    Pages(Vec<(usize, Result<Bitmap, String>)>),
}

/// The window's side of one conversation. Dropping it stops the running request.
pub struct Handle {
    shared: Arc<session::Shared>,
    transport: Arc<dyn Transport>,
    notify: Arc<dyn Fn() + Send + Sync>,
    sender: Sender<(u64, Event)>,
    events: Receiver<(u64, Event)>,
    /// The number of the latest request.
    turn: u64,
    /// The user stopped the latest request.
    stopped: bool,
}

impl Handle {
    /// A new conversation. `transport` replaces the HTTP client in tests; without it, the
    /// conversation makes one. `notify` is called whenever an event is ready.
    pub fn new(transport: Option<Arc<dyn Transport>>, notify: impl Fn() + Send + Sync + 'static) -> Self {
        let transport = transport.unwrap_or_else(|| Arc::new(Ureq::for_url(&http::api_url())));
        let (sender, events) = channel();
        Self {
            shared: Arc::default(),
            transport,
            notify: Arc::new(notify),
            sender,
            events,
            turn: 0,
            stopped: false,
        }
    }

    /// Sends the user's message; the answer comes as events.
    pub fn send(&mut self, text: &str, key: ApiKey) -> Result<(), String> {
        self.start_turn(Some(text), key)
    }

    /// Sends the conversation again after a request failed.
    pub fn retry(&mut self, key: ApiKey) -> Result<(), String> {
        self.start_turn(None, key)
    }

    fn start_turn(&mut self, text: Option<&str>, key: ApiKey) -> Result<(), String> {
        self.turn += 1;
        self.stopped = false;
        if !self.shared.begin(self.turn, text) {
            // Only a conversation that waits for Claude's answer can be sent again.
            let _ = self.sender.send((self.turn, Event::Finished(Finish::Done)));
            (self.notify)();
            return Ok(());
        }
        let turn = session::Turn {
            shared: self.shared.clone(),
            turn: self.turn,
            key,
            transport: self.transport.clone(),
            events: self.sender.clone(),
            notify: self.notify.clone(),
        };
        let spawned = std::thread::Builder::new()
            .name("assistant".into())
            .spawn(move || turn.run());
        spawned.map(drop).map_err(|error| {
            self.shared.end(false);
            error.to_string()
        })
    }

    /// Stops the running request at once, without waiting for its HTTP call. Its later events
    /// are dropped, and tool calls that did not run tell Claude the user stopped them.
    pub fn stop(&mut self) {
        self.stopped = true;
        self.shared.end(true);
    }

    /// The answer to a tool call of the running request.
    pub fn answer(&self, id: String, answer: ToolAnswer) {
        self.shared.answer(self.turn, id, answer);
    }

    /// The events of the running request, oldest first.
    pub fn events(&self) -> Vec<Event> {
        self.events
            .try_iter()
            .filter(|(turn, _)| !self.stopped && *turn == self.turn)
            .map(|(_, event)| event)
            .collect()
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.shared.end(false);
    }
}
