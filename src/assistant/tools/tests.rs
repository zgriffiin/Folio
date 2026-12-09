use super::*;
use serde_json::json;

fn moved(pages: &[usize], before: usize) -> ToolCall {
    ToolCall::Move {
        pages: pages.to_vec(),
        before,
    }
}

fn rotated(pages: &[usize], degrees: u32) -> ToolCall {
    ToolCall::Rotate {
        pages: pages.to_vec(),
        degrees,
    }
}

#[test]
fn tool_inputs_are_read() {
    let cases = [
        ("get_document", json!({}), ToolCall::GetDocument),
        (
            "delete_pages",
            json!({"pages": [3, 1, 3]}),
            ToolCall::Delete(vec![1, 3]),
        ),
        ("read_page_text", json!({"pages": [2]}), ToolCall::ReadText(vec![2])),
        ("view_pages", json!({"pages": [1, 2]}), ToolCall::ViewPages(vec![1, 2])),
        ("move_pages", json!({"pages": [4], "before": 1}), moved(&[4], 1)),
        (
            "rotate_pages",
            json!({"pages": [1], "degrees": 270}),
            rotated(&[1], 270),
        ),
        (
            "insert_blank_page",
            json!({"page": 2, "side": "after"}),
            ToolCall::InsertBlank { page: 2, after: true },
        ),
        ("go_to_page", json!({"page": 5}), ToolCall::GoTo(5)),
        ("copy_to_clipboard", json!({"text": "Hi"}), ToolCall::Copy("Hi".into())),
    ];
    for (name, input, expected) in cases {
        assert_eq!(ToolCall::parse(name, &input), Ok(expected), "{name} {input}");
    }
}

#[test]
fn bad_tool_inputs_are_refused_with_a_reason() {
    let cases = [
        ("delete_pages", json!({"pages": []}), "empty"),
        ("delete_pages", json!({"pages": [-1]}), "whole numbers"),
        ("delete_pages", json!({"pages": [1.5]}), "whole numbers"),
        ("delete_pages", json!({}), "list of page numbers"),
        ("rotate_pages", json!({"pages": [1], "degrees": 45}), "90, 180 or 270"),
        ("insert_blank_page", json!({"page": 1, "side": "on"}), "before"),
        ("go_to_page", json!({"page": "two"}), "whole number"),
        ("copy_to_clipboard", json!({"text": ""}), "some text"),
        ("format_disk", json!({}), "no tool named format_disk"),
    ];
    for (name, input, part) in cases {
        let error = ToolCall::parse(name, &input).unwrap_err();
        assert!(error.contains(part), "{name} {input}: {error}");
    }
}

#[test]
fn page_numbers_in_the_document_pass() {
    let cases = [
        ToolCall::Delete(vec![1, 2]),
        moved(&[1], 4),
        rotated(&[3], 90),
        ToolCall::GoTo(3),
        ToolCall::ReadText(vec![1, 2, 3]),
        ToolCall::ViewPages(vec![1, 2, 3]),
        ToolCall::InsertBlank { page: 3, after: true },
        ToolCall::Copy("x".into()),
    ];
    for call in cases {
        assert_eq!(call.check(3), Ok(()), "{call:?}");
    }
}

#[test]
fn page_numbers_outside_the_document_are_refused() {
    let cases = [
        (ToolCall::Delete(vec![0]), "no page 0"),
        (ToolCall::Delete(vec![4]), "no page 4: the document has 3 pages"),
        (ToolCall::Delete(vec![1, 2, 3]), "at least one page"),
        (moved(&[1], 5), "from 1 to 4"),
        (moved(&[9], 1), "no page 9"),
        (ToolCall::InsertBlank { page: 4, after: true }, "no page 4"),
        (ToolCall::GoTo(0), "no page 0"),
        (ToolCall::ViewPages((1..=9).collect()), "at most 8"),
        (ToolCall::ReadText((1..=51).collect()), "at most 50"),
    ];
    for (call, part) in cases {
        let error = call.check(3).unwrap_err();
        assert!(error.contains(part), "{call:?}: {error}");
    }
}

#[test]
fn checked_calls_become_zero_based_edits() {
    let cases = [
        (ToolCall::Delete(vec![2, 3]), Some(Edit::Delete { pages: vec![1, 2] })),
        (moved(&[3], 1), Some(Edit::Move { pages: vec![2], to: 0 })),
        (
            rotated(&[1], 270),
            Some(Edit::Rotate {
                pages: vec![0],
                turns: 3,
            }),
        ),
        (ToolCall::GoTo(1), None),
    ];
    for (call, edit) in cases {
        assert_eq!(call.edit(), edit, "{call:?}");
    }
}
