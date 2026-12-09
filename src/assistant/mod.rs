//! The AI assistant: a conversation with Claude that reads the pages of one tab and changes them.
//!
//! Each conversation runs on its own thread, which sends the requests and runs the tool loop.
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
pub use tools::ToolCall;

use crate::api_key::ApiKey;
use crate::engine::Bitmap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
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

enum Input {
    Send { turn: u64, text: String, key: ApiKey },
    Retry { turn: u64, key: ApiKey },
    Answer { id: String, answer: ToolAnswer },
}

/// The window's side of one conversation. Dropping it stops the conversation and its thread.
pub struct Handle {
    inbox: Sender<Input>,
    events: Receiver<(u64, Event)>,
    /// The last turn the user stopped.
    stopped: Arc<AtomicU64>,
    turn: u64,
}

impl Handle {
    /// Starts the conversation's thread. `transport` replaces the HTTP client in tests; without
    /// it, the thread makes one. `notify` is called whenever an event is ready.
    pub fn start(transport: Option<Arc<dyn Transport>>, notify: impl Fn() + Send + 'static) -> Result<Self, String> {
        let (inbox, inputs) = channel();
        let (events_tx, events) = channel();
        let stopped = Arc::new(AtomicU64::new(0));
        let session = session::Session::new(inputs, events_tx, stopped.clone(), Box::new(notify));
        std::thread::Builder::new()
            .name("assistant".into())
            .spawn(move || session.run(transport))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            inbox,
            events,
            stopped,
            turn: 0,
        })
    }

    /// Sends the user's message; the answer comes as events.
    pub fn send(&mut self, text: String, key: ApiKey) {
        self.turn += 1;
        let _ = self.inbox.send(Input::Send {
            turn: self.turn,
            text,
            key,
        });
    }

    /// Sends the conversation again after a request failed.
    pub fn retry(&mut self, key: ApiKey) {
        self.turn += 1;
        let _ = self.inbox.send(Input::Retry { turn: self.turn, key });
    }

    /// Stops the running request. Its later events are dropped; tool calls that did not run
    /// tell Claude the user stopped them.
    pub fn stop(&self) {
        self.stopped.store(self.turn, Ordering::SeqCst);
    }

    pub fn answer(&self, id: String, answer: ToolAnswer) {
        let _ = self.inbox.send(Input::Answer { id, answer });
    }

    /// The events of the running request, oldest first.
    pub fn events(&self) -> Vec<Event> {
        let stopped = self.stopped.load(Ordering::SeqCst);
        self.events
            .try_iter()
            .filter(|(turn, _)| *turn == self.turn && *turn > stopped)
            .map(|(_, event)| event)
            .collect()
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stopped.store(u64::MAX, Ordering::SeqCst);
    }
}
