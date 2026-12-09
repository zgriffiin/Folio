//! A stand-in for the Claude API: plays back scripted answers and records each request. No test
//! ever calls the real API.

use super::*;
use folio::api_key::ApiKey;
use folio::assistant::{HttpRequest, HttpResponse, Transport};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

enum Scripted {
    Answer(u16, Value),
    /// An answer sent only once the test opens the gate.
    Held(u16, Value, Receiver<()>),
}

#[derive(Default)]
struct State {
    script: VecDeque<Scripted>,
    requests: Vec<(Vec<(String, String)>, Value)>,
}

/// Shared with the app through an `Arc`, so a test can tell when the conversation's thread has
/// let go of it.
#[derive(Default)]
pub struct FakeClaude(Mutex<State>);

impl FakeClaude {
    pub fn new(answers: Vec<Value>) -> Arc<Self> {
        let fake = Self::empty();
        for answer in answers {
            fake.then(200, answer);
        }
        fake
    }

    pub fn empty() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn then(&self, status: u16, answer: Value) {
        self.0
            .lock()
            .unwrap()
            .script
            .push_back(Scripted::Answer(status, answer));
    }

    /// Adds an answer that waits; the request completes when the returned gate is sent to.
    pub fn then_held(&self, answer: Value) -> Sender<()> {
        let (gate, wait) = channel();
        self.0
            .lock()
            .unwrap()
            .script
            .push_back(Scripted::Held(200, answer, wait));
        gate
    }

    pub fn count(&self) -> usize {
        self.0.lock().unwrap().requests.len()
    }

    /// The body of request `n` (0-based).
    pub fn body(&self, n: usize) -> Value {
        self.0.lock().unwrap().requests[n].1.clone()
    }

    pub fn header(&self, n: usize, name: &str) -> Option<String> {
        let state = self.0.lock().unwrap();
        state.requests[n]
            .0
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    }

    /// The `tool_result` blocks of request `n`'s last message.
    pub fn tool_results(&self, n: usize) -> Vec<Value> {
        let body = self.body(n);
        let last = body["messages"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["role"], "user");
        let blocks = last["content"].as_array().unwrap().clone();
        blocks.into_iter().filter(|b| b["type"] == "tool_result").collect()
    }

    /// The text of the first `tool_result` in request `n`.
    pub fn result_text(&self, n: usize) -> String {
        let results = self.tool_results(n);
        let texts: Vec<&str> = results[0]["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect();
        texts.join("\n")
    }
}

impl Transport for FakeClaude {
    fn post(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let next = {
            let mut state = self.0.lock().unwrap();
            let headers = request
                .headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect();
            state
                .requests
                .push((headers, serde_json::from_slice(&request.body).unwrap()));
            state.script.pop_front()
        };
        let (status, answer) = match next {
            Some(Scripted::Answer(status, answer)) => (status, answer),
            Some(Scripted::Held(status, answer, gate)) => {
                let _ = gate.recv_timeout(Duration::from_secs(20));
                (status, answer)
            }
            None => return Err("the test scripted no more answers".into()),
        };
        Ok(HttpResponse {
            status,
            body: serde_json::to_vec(&answer).unwrap(),
        })
    }
}

/// An answer that ends with text.
pub fn says(text: &str) -> Value {
    json!({"content": [{"type": "text", "text": text}], "stop_reason": "end_turn"})
}

/// An answer that calls one tool, after a thinking block that must come back unchanged.
pub fn calls(id: &str, name: &str, input: Value) -> Value {
    json!({
        "content": [
            {"type": "thinking", "thinking": "", "signature": format!("sig-{id}")},
            {"type": "tool_use", "id": id, "name": name, "input": input},
        ],
        "stop_reason": "tool_use",
    })
}

pub const TEST_KEY: &str = "sk-ant-test-key-1234";

/// Starts Folio on `files` with the assistant talking to `fake`, with a key when `key` is set.
pub fn start_assistant(files: Vec<PathBuf>, fake: &Arc<FakeClaude>, key: bool) -> Harness<'static, App> {
    let names: Vec<String> = files.iter().map(|f| folio::app::file_name(f)).collect();
    let mut harness = start(files);
    for name in &names {
        wait_for(&mut harness, &format!("Close {name}"));
    }
    let key = key.then(|| ApiKey::new(TEST_KEY).unwrap());
    harness.state_mut().use_assistant_backend(fake.clone(), key);
    harness
}

pub const MESSAGE_BOX: &str = "Message to Claude";

/// Opens the panel if needed, types `text` and presses Enter.
pub fn ask(harness: &mut Harness<'_, App>, text: &str) {
    if harness.query_by_label(MESSAGE_BOX).is_none() {
        harness.get_by_label("AI assistant (Ctrl+Shift+A)").click();
        wait_for(harness, MESSAGE_BOX);
    }
    harness.get_by_label(MESSAGE_BOX).click();
    harness.run_steps(2);
    harness.get_by_label(MESSAGE_BOX).type_text(text);
    harness.run_steps(1);
    harness.key_press(Key::Enter);
    harness.run_steps(2);
}

/// Waits until the fake has had `n` requests.
pub fn wait_requests(harness: &mut Harness<'_, App>, fake: &FakeClaude, n: usize) {
    wait_until(harness, &format!("{n} requests"), |_| fake.count() >= n);
}
