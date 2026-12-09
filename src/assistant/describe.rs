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
        ToolCall::Copy(_) => "Copy text to the clipboard".into(),
    }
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
}
