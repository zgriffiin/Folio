//! The conversation's thread: sends requests, runs the tool loop, and keeps the history.
//!
//! The history is append-only. Every `tool_use` block gets a `tool_result`, also when the user
//! stopped the request or the answer was cut off, so the next request is always valid.

use super::api::{self, ApiError, Stop};
use super::http::{Transport, Ureq};
use super::image;
use super::{Event, Finish, Input, ToolAnswer, ToolCall};
use crate::api_key::ApiKey;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// The most requests one message may lead to, so a tool loop always ends.
const MAX_STEPS: usize = 30;
/// How often a wait for the window checks whether the user stopped the request.
const CHECK_STOP: Duration = Duration::from_millis(100);
const STOPPED: &str = "Not done: the user stopped the request.";
const NOT_RUN: &str = "Not run: the answer ended before the tool could run.";

pub(super) struct Session {
    history: Vec<Value>,
    inputs: Receiver<Input>,
    /// Inputs that came while a tool call waited for its answer.
    backlog: VecDeque<Input>,
    events: Sender<(u64, Event)>,
    stopped: Arc<AtomicU64>,
    notify: Box<dyn Fn() + Send>,
}

impl Session {
    pub(super) fn new(
        inputs: Receiver<Input>,
        events: Sender<(u64, Event)>,
        stopped: Arc<AtomicU64>,
        notify: Box<dyn Fn() + Send>,
    ) -> Self {
        Self {
            history: Vec::new(),
            inputs,
            backlog: VecDeque::new(),
            events,
            stopped,
            notify,
        }
    }

    /// Handles messages until the window drops its handle.
    pub(super) fn run(mut self, transport: Option<Arc<dyn Transport>>) {
        let transport = transport.unwrap_or_else(|| Arc::new(Ureq::default()));
        while let Some(input) = self.backlog.pop_front().or_else(|| self.inputs.recv().ok()) {
            match input {
                Input::Send { turn, text, key } if !self.is_stopped(turn) => {
                    api::push_user_text(&mut self.history, &text);
                    self.turn(turn, &key, transport.as_ref());
                }
                // Only a conversation that waits for Claude's answer can be sent again.
                Input::Retry { turn, key } if self.history.last().is_some_and(|m| m["role"] == "user") => {
                    self.turn(turn, &key, transport.as_ref());
                }
                Input::Retry { turn, .. } => self.emit(turn, Event::Finished(Finish::Done)),
                // A stopped message, or an answer to a tool call that was stopped.
                Input::Send { .. } | Input::Answer { .. } => {}
            }
        }
    }

    fn is_stopped(&self, turn: u64) -> bool {
        self.stopped.load(Ordering::SeqCst) >= turn
    }

    fn emit(&self, turn: u64, event: Event) {
        if self.events.send((turn, event)).is_ok() {
            (self.notify)();
        }
    }

    /// Sends the conversation and runs tools until Claude stops calling them.
    fn turn(&mut self, turn: u64, key: &ApiKey, transport: &dyn Transport) {
        for _ in 0..MAX_STEPS {
            let answer = transport
                .post(&api::request(&self.history, key))
                .map_err(|error| ApiError::Retryable(format!("Could not reach Claude. {error}")))
                .and_then(|response| api::parse(&response));
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) => return self.emit(turn, Event::Finished(failure(error))),
            };
            // An empty answer (a refusal can be one) is not kept: the API refuses empty messages.
            if !answer.content.is_empty() {
                self.history
                    .push(json!({"role": "assistant", "content": answer.content}));
            }
            if self.is_stopped(turn) {
                return self.answer_unrun(&answer.content, STOPPED);
            }
            for text in api::texts(&answer.content) {
                self.emit(turn, Event::Said(text.to_string()));
            }
            if answer.stop != Stop::ToolUse {
                self.answer_unrun(&answer.content, NOT_RUN);
                return self.emit(turn, Event::Finished(finish(answer.stop)));
            }
            let results = self.run_tools(turn, &answer.content);
            api::push_user_blocks(&mut self.history, results);
            if self.is_stopped(turn) {
                return;
            }
        }
        self.emit(turn, Event::Finished(Finish::TooManySteps));
    }

    /// Gives every tool call in `content` an error result that says why it did not run.
    fn answer_unrun(&mut self, content: &[Value], why: &str) {
        let results: Vec<Value> = api::tool_uses(content)
            .map(|(id, _, _)| result_block(id, ToolAnswer::Error(why.into())))
            .collect();
        if !results.is_empty() {
            api::push_user_blocks(&mut self.history, results);
        }
    }

    fn run_tools(&mut self, turn: u64, content: &[Value]) -> Vec<Value> {
        let calls: Vec<(String, Result<ToolCall, String>)> = api::tool_uses(content)
            .map(|(id, name, input)| (id.to_string(), ToolCall::parse(name, input)))
            .collect();
        calls
            .into_iter()
            .map(|(id, call)| {
                let answer = match call {
                    _ if self.is_stopped(turn) => ToolAnswer::Error(STOPPED.into()),
                    Ok(call) => self.ask_window(turn, &id, call),
                    Err(error) => ToolAnswer::Error(error),
                };
                result_block(&id, answer)
            })
            .collect()
    }

    /// Asks the window to run a tool call, and waits for its answer.
    fn ask_window(&mut self, turn: u64, id: &str, call: ToolCall) -> ToolAnswer {
        self.emit(
            turn,
            Event::Tool {
                id: id.to_string(),
                call,
            },
        );
        loop {
            if self.is_stopped(turn) {
                return ToolAnswer::Error(STOPPED.into());
            }
            match self.inputs.recv_timeout(CHECK_STOP) {
                Ok(Input::Answer { id: answered, answer }) if answered == id => return answer,
                Ok(Input::Answer { .. }) | Err(RecvTimeoutError::Timeout) => {}
                Ok(other) => self.backlog.push_back(other),
                Err(RecvTimeoutError::Disconnected) => return ToolAnswer::Error(STOPPED.into()),
            }
        }
    }
}

fn failure(error: ApiError) -> Finish {
    match error {
        ApiError::BadKey(message) => Finish::BadKey(message),
        ApiError::Retryable(message) => Finish::Retry(message),
        ApiError::Failed(message) => Finish::Failed(message),
    }
}

fn finish(stop: Stop) -> Finish {
    match stop {
        Stop::EndTurn | Stop::ToolUse => Finish::Done,
        Stop::MaxTokens => Finish::CutOff,
        Stop::Refusal(category) => Finish::Refused(category),
        Stop::Other(reason) => Finish::Unexpected(reason),
    }
}

fn text_block(text: &str) -> Value {
    // The API refuses an empty text block.
    let text = if text.is_empty() { "(empty)" } else { text };
    json!({"type": "text", "text": text})
}

/// A `tool_result` block. Page renders become PNG images, each after a line naming its page.
pub(super) fn result_block(id: &str, answer: ToolAnswer) -> Value {
    let (content, is_error) = match answer {
        ToolAnswer::Text(text) => (vec![text_block(&text)], false),
        ToolAnswer::Error(text) => (vec![text_block(&text)], true),
        ToolAnswer::Pages(pages) => (pages.into_iter().flat_map(page_blocks).collect(), false),
    };
    let mut block = json!({"type": "tool_result", "tool_use_id": id, "content": content});
    if is_error {
        block["is_error"] = json!(true);
    }
    block
}

fn page_blocks((page, render): (usize, Result<crate::engine::Bitmap, String>)) -> Vec<Value> {
    match render.and_then(|bitmap| image::png(&bitmap)) {
        Ok(png) => vec![text_block(&format!("Page {page}:")), image::block(&png)],
        Err(error) => vec![text_block(&format!("Page {page} could not be shown: {error}"))],
    }
}
