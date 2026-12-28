//! Short messages: what just happened, and problems.
//!
//! A note, which is a message that is not a problem, floats over the bottom of the page area. It
//! goes after a few seconds, and a newer one replaces it. A problem shows in the bar above the
//! pages (#48) and stays until the user dismisses it, so a later message such as "Saved" never hides it
//! (#41). Problems stack, so a second problem does not hide the first one either.

use std::time::{Duration, Instant};

/// How long a message that is not a problem stays.
pub const NOTE_TIME: Duration = Duration::from_secs(6);
/// At most this many problems are shown; a newer one then replaces the oldest.
const MAX_PROBLEMS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

#[derive(Default)]
pub struct Messages {
    /// Oldest first.
    problems: Vec<Message>,
    note: Option<Message>,
}

impl Messages {
    pub fn tell(&mut self, text: String, error: bool, now: Instant) {
        let message = Message { text, error, at: now };
        if !error {
            self.note = Some(message);
            return;
        }
        // The same problem again moves to the end instead of showing twice.
        self.problems.retain(|p| p.text != message.text);
        if self.problems.len() == MAX_PROBLEMS {
            self.problems.remove(0);
        }
        self.problems.push(message);
    }

    /// Drops the note once its time is up.
    pub fn expire(&mut self, now: Instant) {
        self.note.take_if(|n| now.duration_since(n.at) > NOTE_TIME);
    }

    /// The problems, oldest first.
    pub fn problems(&self) -> &[Message] {
        &self.problems
    }

    pub fn note(&self) -> Option<&Message> {
        self.note.as_ref()
    }

    /// Takes away the problem at `index`.
    pub fn dismiss(&mut self, index: usize) {
        if index < self.problems.len() {
            self.problems.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(messages: &Messages) -> Vec<String> {
        let shown = messages.problems().iter().chain(messages.note());
        shown.map(|n| n.text.clone()).collect()
    }

    #[test]
    fn problems_stay_and_stack_while_other_messages_come_and_go() {
        let start = Instant::now();
        let mut messages = Messages::default();
        messages.tell(
            "Could not change the page, so the file was not saved.".into(),
            true,
            start,
        );
        messages.tell("Saved A.pdf.".into(), false, start);
        messages.tell("Could not change the page.".into(), true, start);
        messages.tell("Copied the selected text.".into(), false, start);
        assert_eq!(
            texts(&messages),
            [
                "Could not change the page, so the file was not saved.",
                "Could not change the page.",
                "Copied the selected text.",
            ]
        );

        let later = start + NOTE_TIME + Duration::from_secs(1);
        messages.expire(later);
        assert_eq!(texts(&messages).len(), 2, "only the problems stay");

        messages.dismiss(1);
        assert_eq!(
            texts(&messages),
            ["Could not change the page, so the file was not saved."]
        );
        messages.dismiss(0);
        assert!(texts(&messages).is_empty());
    }

    #[test]
    fn a_repeated_problem_shows_once_and_the_oldest_makes_room() {
        let now = Instant::now();
        let mut messages = Messages::default();
        for text in ["a", "b", "a", "c", "d"] {
            messages.tell(text.into(), true, now);
        }
        assert_eq!(texts(&messages), ["a", "c", "d"]);
    }
}
