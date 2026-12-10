//! "Go to page": the box where the user types a page number.

use super::App;

/// The open "Go to page" box.
#[derive(Default)]
pub struct GoTo {
    pub text: String,
    /// Why the last number was refused.
    pub error: Option<String>,
    /// True until the box has taken keyboard focus once.
    pub fresh: bool,
}

/// The zero-based page index for what the user typed, or a message that says what to type.
pub fn parse_page(text: &str, count: usize) -> Result<usize, String> {
    let help = format!("Type a page number from 1 to {count}.");
    let number: usize = text.trim().parse().map_err(|_| help.clone())?;
    if (1..=count).contains(&number) {
        Ok(number - 1)
    } else {
        let pages = if count == 1 {
            "1 page".to_string()
        } else {
            format!("{count} pages")
        };
        Err(format!("This document has {pages}. {help}"))
    }
}

impl App {
    pub(super) fn open_goto(&mut self) {
        if !self.tabs.is_empty() {
            self.goto = Some(GoTo {
                fresh: true,
                ..GoTo::default()
            });
        }
    }

    /// Jumps to the typed page and closes the box, or keeps it open and says what is wrong.
    pub fn submit_goto(&mut self) {
        let Some(goto) = self.goto.take() else { return };
        let Some(tab) = self.tab_mut() else { return };
        match parse_page(&goto.text, tab.doc.len()) {
            Ok(index) => {
                tab.scroll_to = Some(index);
                tab.current = index;
            }
            Err(error) => {
                self.goto = Some(GoTo {
                    error: Some(error),
                    // Enter took the keyboard from the box; give it back to correct the number.
                    fresh: true,
                    ..goto
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_numbers_are_checked_against_the_page_count() {
        let cases: [(&str, usize, Option<usize>); 9] = [
            ("1", 5, Some(0)),
            ("5", 5, Some(4)),
            (" 3 \n", 5, Some(2)),
            ("0", 5, None),
            ("6", 5, None),
            ("-2", 5, None),
            ("two", 5, None),
            ("", 5, None),
            ("2", 1, None),
        ];
        for (text, count, expected) in cases {
            assert_eq!(parse_page(text, count).ok(), expected, "{text:?} of {count}");
        }
        assert!(parse_page("9", 5).unwrap_err().contains("from 1 to 5"));
    }
}
