//! Plain words for what a tool call does, for the cards that ask the user and the notes that say
//! what was done.

use super::tools::ToolCall;

/// "page 3", "pages 3 and 5", "pages 1 to 4, 7 and 9". The numbers are sorted and distinct.
pub fn pages(numbers: &[usize]) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for &n in numbers {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == n => *last = n,
            _ => runs.push((n, n)),
        }
    }
    let parts: Vec<String> = runs
        .iter()
        .map(|&(first, last)| match last - first {
            0 => first.to_string(),
            1 => format!("{first}, {last}"),
            _ => format!("{first} to {last}"),
        })
        .collect();
    let word = if numbers.len() == 1 { "page" } else { "pages" };
    format!("{word} {}", and_list(&parts.join(", ")))
}

/// Puts "and" before the last item of a comma-separated list.
fn and_list(list: &str) -> String {
    match list.rfind(", ") {
        Some(at) => format!("{} and {}", &list[..at], &list[at + 2..]),
        None => list.to_string(),
    }
}

/// What a call does, as a sentence without a full stop: "Delete pages 3, 7 and 9".
/// `len` is the page count, to say "to the end".
pub fn describe(call: &ToolCall, len: usize) -> String {
    match call {
        ToolCall::Move { pages: moved, before } if *before > len => {
            format!("Move {} to the end", pages(moved))
        }
        ToolCall::Move { pages: moved, before } => {
            format!("Move {} before page {before}", pages(moved))
        }
        ToolCall::Delete(deleted) => format!("Delete {}", pages(deleted)),
        ToolCall::Rotate { pages: turned, degrees } => {
            let how = match degrees {
                90 => "right (90° clockwise)",
                180 => "by 180°",
                _ => "left (90° counterclockwise)",
            };
            format!("Rotate {} {how}", pages(turned))
        }
        ToolCall::InsertBlank { page, after } => {
            let side = if *after { "after" } else { "before" };
            format!("Insert a blank page {side} page {page}")
        }
        ToolCall::GetDocument => "Look at the document's pages".into(),
        ToolCall::ReadText(read) => format!("Read the text of {}", pages(read)),
        ToolCall::ViewPages(viewed) => format!("Look at {}", pages(viewed)),
        ToolCall::GoTo(page) => format!("Go to page {page}"),
        ToolCall::Copy(text) => format!("Copy this text to the clipboard: {}", preview(text)),
    }
}

/// The longest preview of copied text, in characters.
const PREVIEW: usize = 80;

/// The start of `text` on one line, in quotes. When it goes on or has line breaks, "…" and
/// the size of the whole text follow, so a long copy does not pass for a short one.
fn preview(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut = line.char_indices().nth(PREVIEW).map(|(at, _)| at);
    let shown = match cut {
        Some(at) => format!("\u{201c}{}\u{2026}\u{201d}", &line[..at]),
        None => format!("\u{201c}{line}\u{201d}"),
    };
    if cut.is_none() && !text.contains(['\n', '\r']) {
        return shown;
    }
    // A lone "\r" counts too: pasted into a console, it can act as Enter.
    let lines = text.replace("\r\n", "\n").split(['\n', '\r']).count();
    let s = if lines == 1 { "" } else { "s" };
    let chars = text.chars().count();
    format!("{shown} ({lines} line{s}, {chars} characters in all)")
}

/// The sentence for a change that was made: "Delete page 3" becomes "Deleted page 3".
pub fn past(text: &str) -> String {
    let (verb, rest) = text.split_once(' ').unwrap_or((text, ""));
    let done = match verb {
        "Delete" | "Move" | "Rotate" => format!("{verb}d"),
        "Insert" => "Inserted".into(),
        "Copy" => "Copied".into(),
        other => other.into(),
    };
    format!("{done} {rest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_lists_read_as_plain_words() {
        let cases: [(&[usize], &str); 7] = [
            (&[3], "page 3"),
            (&[3, 5], "pages 3 and 5"),
            (&[3, 4], "pages 3 and 4"),
            (&[3, 7, 9], "pages 3, 7 and 9"),
            (&[1, 2, 3, 4], "pages 1 to 4"),
            (&[1, 2, 3, 4, 7, 9], "pages 1 to 4, 7 and 9"),
            (&[2, 5, 6, 7], "pages 2 and 5 to 7"),
        ];
        for (numbers, expected) in cases {
            assert_eq!(pages(numbers), expected, "{numbers:?}");
        }
    }

    #[test]
    fn edits_read_as_plain_words() {
        let cases = [
            (ToolCall::Delete(vec![3, 7, 9]), "Delete pages 3, 7 and 9"),
            (ToolCall::Delete(vec![2]), "Delete page 2"),
            (
                ToolCall::Move {
                    pages: vec![4, 5, 6],
                    before: 1,
                },
                "Move pages 4 to 6 before page 1",
            ),
            (
                ToolCall::Move {
                    pages: vec![1],
                    before: 11,
                },
                "Move page 1 to the end",
            ),
            (
                ToolCall::Rotate {
                    pages: vec![2],
                    degrees: 90,
                },
                "Rotate page 2 right (90° clockwise)",
            ),
            (
                ToolCall::Rotate {
                    pages: vec![1, 3],
                    degrees: 270,
                },
                "Rotate pages 1 and 3 left (90° counterclockwise)",
            ),
            (
                ToolCall::Rotate {
                    pages: vec![5],
                    degrees: 180,
                },
                "Rotate page 5 by 180°",
            ),
            (
                ToolCall::InsertBlank { page: 3, after: true },
                "Insert a blank page after page 3",
            ),
        ];
        for (call, expected) in cases {
            assert_eq!(describe(&call, 10), expected, "{call:?}");
        }
    }

    #[test]
    fn a_copy_shows_the_start_of_its_text_on_one_line() {
        let short = ToolCall::Copy("Total: 42".into());
        assert_eq!(
            describe(&short, 3),
            "Copy this text to the clipboard: \u{201c}Total: 42\u{201d}"
        );
        let long = ToolCall::Copy(format!("a\nb {}", "x".repeat(200)));
        let shown = describe(&long, 3);
        assert!(shown.contains("\u{201c}a b xxx"), "{shown}");
        assert!(
            shown.ends_with("\u{2026}\u{201d} (2 lines, 204 characters in all)"),
            "{shown}"
        );
        assert!(shown.chars().count() < 160, "{shown}");
        // Short text with line breaks reads as one line, so its size shows too.
        let cases = [
            (
                format!("A{}B", "\n".repeat(100)),
                "\u{201c}A B\u{201d} (101 lines, 102 characters in all)",
            ),
            (
                "echo hi\rrm x".into(),
                "\u{201c}echo hi rm x\u{201d} (2 lines, 12 characters in all)",
            ),
            ("a\r\nb".into(), "\u{201c}a b\u{201d} (2 lines, 4 characters in all)"),
        ];
        for (text, expected) in cases {
            let shown = describe(&ToolCall::Copy(text), 3);
            assert_eq!(shown, format!("Copy this text to the clipboard: {expected}"));
        }
    }

    #[test]
    fn a_change_that_was_made_reads_in_the_past() {
        let cases = [
            ("Delete page 3", "Deleted page 3"),
            ("Move page 1 to the end", "Moved page 1 to the end"),
            ("Rotate page 2 by 180°", "Rotated page 2 by 180°"),
            ("Insert a blank page after page 1", "Inserted a blank page after page 1"),
            (
                "Copy this text to the clipboard: x",
                "Copied this text to the clipboard: x",
            ),
        ];
        for (text, expected) in cases {
            assert_eq!(past(text), expected);
        }
    }
}
