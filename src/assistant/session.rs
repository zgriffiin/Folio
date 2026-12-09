//! A conversation's history, and the thread that runs one request: it sends the conversation,
//! runs the tool loop, and adds Claude's answers to the history.
//!
//! Each request runs on a thread of its own. Stop does not wait for it: it ends the request's
//! turn, and the thread, when its HTTP call returns, sees that and drops what it got, so the next
//! message goes at once. The history is append-only, and every `tool_use` block gets a
//! `tool_result`: the window's answer when the tool ran, or one that says why it did not. So the
//! next request is always valid, and Claude knows what happened to the document.

use super::api::{self, Answer, ApiError, Stop};
use super::http::Transport;
use super::image;
use super::{Event, Finish, ToolAnswer, ToolCall};
use crate::api_key::ApiKey;
use crate::engine::Bitmap;
use serde_json::{Value, json};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// The most requests one message may lead to, so a tool loop always ends.
const MAX_STEPS: usize = 30;
const STOPPED: &str = "Not done: the user stopped the request.";
const NOT_RUN: &str = "Not run: the answer ended before the tool could run.";
/// The most bytes of page images, as base64, that one conversation holds. Every request sends
/// them all again, and the API refuses requests over 32 MB.
const IMAGE_LIMIT: usize = 16 * 1024 * 1024;
const IMAGES_FULL: &str = "Not done: this conversation already holds as many page images as a \
    request can carry. Work with the pages you have seen and with page text. If you must see \
    more pages, ask the user to start a New conversation.";
/// The largest request sent. The API refuses more than 32 MB.
const MAX_BODY: usize = 30 * 1024 * 1024;
const TOO_LARGE: &str = "The conversation is too large to send.";

type Renders = Vec<(usize, Result<Bitmap, String>)>;
type Calls = Vec<(String, Result<ToolCall, String>)>;

#[derive(Default)]
struct State {
    history: Vec<Value>,
    /// The turn that may add to the history; 0 while none runs.
    live: u64,
    /// The results given so far for the tool calls of the last answer.
    results: Vec<Value>,
    /// Page renders the window gave for a tool call, for the turn's thread to make images of.
    renders: Option<(String, Renders)>,
    /// The bytes of page images in the history.
    image_bytes: usize,
}

impl State {
    fn is_live(&self, turn: u64) -> bool {
        turn != 0 && self.live == turn
    }

    /// Gives every tool call of the last answer its result: the one given, or else `why`.
    fn answer_calls(&mut self, why: &str) {
        let given = std::mem::take(&mut self.results);
        let Some(last) = self.history.last().filter(|m| m["role"] == "assistant") else {
            return;
        };
        let content = last["content"].as_array().map_or(&[][..], Vec::as_slice);
        let results: Vec<Value> = api::tool_uses(content)
            .map(|(id, _, _)| {
                given
                    .iter()
                    .find(|b| b["tool_use_id"] == id)
                    .cloned()
                    .unwrap_or_else(|| result_block(id, ToolAnswer::Error(why.into())))
            })
            .collect();
        if !results.is_empty() {
            api::push_user_blocks(&mut self.history, results);
        }
    }

    /// Adds a `view_pages` result, unless its images would take the conversation past `limit`.
    fn add_images(&mut self, id: &str, blocks: Vec<Value>, bytes: usize, limit: usize) {
        let block = if self.image_bytes + bytes > limit {
            result_block(id, ToolAnswer::Error(IMAGES_FULL.into()))
        } else {
            self.image_bytes += bytes;
            json!({"type": "tool_result", "tool_use_id": id, "content": blocks})
        };
        self.results.push(block);
    }
}

/// The history, shared by the window's handle and the threads of the conversation's requests.
#[derive(Default)]
pub(super) struct Shared {
    state: Mutex<State>,
    /// Signalled when a tool call gets its answer, or the turn ends.
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts `turn`, with the user's new text if there is some. False when there is nothing to
    /// send, because the history does not end with a message from the user.
    pub(super) fn begin(&self, turn: u64, text: Option<&str>) -> bool {
        let mut state = self.lock();
        state.answer_calls(STOPPED);
        if let Some(text) = text {
            api::push_user_text(&mut state.history, text);
        }
        let ready = state.history.last().is_some_and(|m| m["role"] == "user");
        state.live = if ready { turn } else { 0 };
        ready
    }

    /// Ends the running turn: its thread adds nothing more, and tool calls that got no answer
    /// tell Claude the user stopped them. When the user `stopped` it, a note tells Claude so,
    /// because the stopped request goes again with the next message.
    pub(super) fn end(&self, stopped: bool) {
        let mut state = self.lock();
        state.live = 0;
        state.renders = None;
        state.answer_calls(STOPPED);
        if stopped && state.history.last().is_some_and(|m| m["role"] == "user") {
            api::push_user_text(&mut state.history, STOPPED);
        }
        drop(state);
        self.changed.notify_all();
    }

    /// The window's answer to tool call `id` of `turn`.
    pub(super) fn answer(&self, turn: u64, id: String, answer: ToolAnswer) {
        let mut state = self.lock();
        if !state.is_live(turn) {
            return;
        }
        match answer {
            ToolAnswer::Pages(pages) => state.renders = Some((id, pages)),
            answer => {
                let block = result_block(&id, answer);
                state.results.push(block);
            }
        }
        drop(state);
        self.changed.notify_all();
    }

    fn request(&self, turn: u64, key: &ApiKey) -> Option<super::HttpRequest> {
        // Only the copy is made under the lock: building and serializing a request with page
        // images takes long, and Stop waits for this lock on the window's thread.
        let history = {
            let state = self.lock();
            state.is_live(turn).then(|| state.history.clone())?
        };
        Some(api::request(&history, key))
    }

    /// Adds Claude's answer, and returns the tool calls to run: none when it ended otherwise.
    fn keep(&self, turn: u64, answer: &Answer) -> Option<Calls> {
        let mut state = self.lock();
        if !state.is_live(turn) {
            return None;
        }
        // An empty answer (a refusal can be one) is not kept: the API refuses empty messages.
        if !answer.content.is_empty() {
            state
                .history
                .push(json!({"role": "assistant", "content": answer.content}));
        }
        if answer.stop != Stop::ToolUse {
            state.answer_calls(NOT_RUN);
            return Some(Vec::new());
        }
        let calls = api::tool_uses(&answer.content)
            .map(|(id, name, input)| (id.to_string(), ToolCall::parse(name, input)))
            .collect();
        Some(calls)
    }

    /// Waits for the answer to tool call `id`: `Some(Some(renders))` when it is page renders.
    fn wait(&self, turn: u64, id: &str) -> Option<Option<Renders>> {
        let mut state = self.lock();
        loop {
            if !state.is_live(turn) {
                return None;
            }
            if state.results.iter().any(|b| b["tool_use_id"] == id) {
                return Some(None);
            }
            if state.renders.as_ref().is_some_and(|(r, _)| r == id) {
                return Some(state.renders.take().map(|(_, pages)| pages));
            }
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn images_full(&self) -> bool {
        self.lock().image_bytes >= IMAGE_LIMIT
    }

    fn add_images(&self, turn: u64, id: &str, blocks: Vec<Value>) -> Option<()> {
        let bytes = blocks
            .iter()
            .filter_map(|b| b["source"]["data"].as_str())
            .map(str::len)
            .sum();
        let mut state = self.lock();
        state
            .is_live(turn)
            .then(|| state.add_images(id, blocks, bytes, IMAGE_LIMIT))
    }

    /// Adds the results of the last answer's tool calls to the history.
    fn close_batch(&self, turn: u64) -> Option<()> {
        let mut state = self.lock();
        state.is_live(turn).then(|| state.answer_calls(STOPPED))
    }

    /// Ends `turn` when it is still the running one.
    fn finish(&self, turn: u64) -> bool {
        let mut state = self.lock();
        let live = state.is_live(turn);
        if live {
            state.live = 0;
        }
        live
    }
}

/// One request: the user's message or a retry, and the tool loop that follows.
pub(super) struct Turn {
    pub(super) shared: Arc<Shared>,
    pub(super) turn: u64,
    pub(super) key: ApiKey,
    pub(super) transport: Arc<dyn Transport>,
    pub(super) events: Sender<(u64, Event)>,
    pub(super) notify: Arc<dyn Fn() + Send + Sync>,
}

impl Turn {
    pub(super) fn run(self) {
        if let Some(finish) = self.steps()
            && self.shared.finish(self.turn)
        {
            self.emit(Event::Finished(finish));
        }
    }

    fn emit(&self, event: Event) {
        if self.events.send((self.turn, event)).is_ok() {
            (self.notify)();
        }
    }

    /// Sends the conversation and runs tools until Claude stops calling them. `None` when the
    /// user stopped the turn.
    fn steps(&self) -> Option<Finish> {
        for _ in 0..MAX_STEPS {
            let request = self.shared.request(self.turn, &self.key)?;
            if request.body.len() > MAX_BODY {
                return Some(Finish::Rejected(TOO_LARGE.into()));
            }
            let answer = self
                .transport
                .post(&request)
                .map_err(|error| ApiError::Retryable(format!("Could not reach Claude. {error}")))
                .and_then(|response| api::parse(&response));
            drop(request);
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) => return Some(failure(error)),
            };
            let calls = self.shared.keep(self.turn, &answer)?;
            for text in api::texts(&answer.content) {
                self.emit(Event::Said(text.to_string()));
            }
            // A tool_use stop with no tool call ends the answer like end_turn.
            if calls.is_empty() {
                return Some(finish(answer.stop));
            }
            for (id, call) in calls {
                self.run_tool(id, call)?;
            }
            self.shared.close_batch(self.turn)?;
        }
        Some(Finish::TooManySteps)
    }

    /// Asks the window to run a tool call and waits for its answer.
    fn run_tool(&self, id: String, call: Result<ToolCall, String>) -> Option<()> {
        let call = match call {
            Ok(ToolCall::ViewPages(_)) if self.shared.images_full() => Err(IMAGES_FULL.to_string()),
            call => call,
        };
        let call = match call {
            Ok(call) => call,
            Err(error) => {
                self.shared.answer(self.turn, id, ToolAnswer::Error(error));
                return Some(());
            }
        };
        self.emit(Event::Tool { id: id.clone(), call });
        if let Some(pages) = self.shared.wait(self.turn, &id)? {
            let blocks = pages.into_iter().flat_map(page_blocks).collect();
            self.shared.add_images(self.turn, &id, blocks)?;
        }
        Some(())
    }
}

fn failure(error: ApiError) -> Finish {
    match error {
        ApiError::BadKey(message) => Finish::BadKey(message),
        ApiError::Retryable(message) => Finish::Retry(message),
        ApiError::Rejected(message) => Finish::Rejected(message),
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
fn result_block(id: &str, answer: ToolAnswer) -> Value {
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

fn page_blocks((page, render): (usize, Result<Bitmap, String>)) -> Vec<Value> {
    match render.and_then(|bitmap| image::png(&bitmap)) {
        Ok(png) => vec![text_block(&format!("Page {page}:")), image::block(&png)],
        Err(error) => vec![text_block(&format!("Page {page} could not be shown: {error}"))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(ids: &[&str]) -> State {
        let calls: Vec<Value> = ids
            .iter()
            .map(|id| json!({"type": "tool_use", "id": id, "name": "get_document", "input": {}}))
            .collect();
        State {
            history: vec![
                json!({"role": "user", "content": [{"type": "text", "text": "hi"}]}),
                json!({"role": "assistant", "content": calls}),
            ],
            ..State::default()
        }
    }

    #[test]
    fn a_stopped_batch_keeps_the_results_given_and_stops_the_rest() {
        let mut state = asked(&["t1", "t2"]);
        state
            .results
            .push(result_block("t1", ToolAnswer::Text("Done: Delete page 1.".into())));
        state.answer_calls(STOPPED);
        let results = &state.history[2]["content"];
        assert_eq!(results[0]["content"][0]["text"], "Done: Delete page 1.");
        assert_eq!(results[1]["tool_use_id"], "t2");
        assert_eq!(results[1]["content"][0]["text"], STOPPED);
        // Answering again changes nothing: the last message is the user's now.
        state.answer_calls(STOPPED);
        assert_eq!(state.history.len(), 3);
    }

    #[test]
    fn page_images_stop_at_the_limit_and_the_tool_call_gets_an_error() {
        let mut state = asked(&["t1", "t2"]);
        let image = || vec![json!({"type": "image"})];
        state.add_images("t1", image(), 600, 1000);
        state.add_images("t2", image(), 600, 1000);
        assert_eq!(state.image_bytes, 600);
        assert_eq!(state.results[0]["content"][0]["type"], "image");
        assert_eq!(state.results[1]["is_error"], json!(true));
        assert_eq!(state.results[1]["content"][0]["text"], IMAGES_FULL);
    }
}
