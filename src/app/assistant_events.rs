//! What the conversations' requests send back: Claude's text, tool calls, and how a request
//! ended.

use super::App;
use super::assistant::{Entry, Offer, Work};
use crate::assistant::{Event, Finish};
use eframe::egui;
use std::sync::atomic::Ordering;

impl App {
    /// Handles what the requests' threads sent. Called every frame; it does nothing unless a
    /// thread has news.
    pub(super) fn poll_assistant(&mut self, ctx: &egui::Context) {
        if !self.assistant.wake.swap(false, Ordering::AcqRel) {
            return;
        }
        let news: Vec<(u64, Vec<Event>)> = self
            .assistant
            .chats
            .iter()
            .filter(|(_, c)| c.running)
            .map(|(id, c)| (*id, c.events()))
            .collect();
        for (tab, events) in news {
            for event in events {
                self.assistant_event(ctx, tab, event);
            }
        }
    }

    /// Page text arrived: answers the text reads that waited for it.
    pub(super) fn assistant_text_arrived(&mut self) {
        let reading: Vec<u64> = self
            .assistant
            .chats
            .iter()
            .filter(|(_, c)| matches!(c.pending.as_ref().map(|p| &p.work), Some(Work::Read(_))))
            .map(|(id, _)| *id)
            .collect();
        for tab in reading {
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
        Finish::Rejected(message) => problem(
            format!(
                "The request was refused. {message} Page images make a conversation large: \
                 start a New conversation to go on."
            ),
            Offer::None,
        ),
        Finish::Failed(message) => problem(format!("The request failed. {message}"), Offer::None),
        Finish::TooManySteps => problem(
            "The assistant stopped after many steps. Send a message to continue.".into(),
            Offer::None,
        ),
    }
}
