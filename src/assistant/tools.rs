//! The tools Claude can call, and the checks on what it sends.
//!
//! Page numbers are 1-based for Claude. A call is checked twice: its shape when it arrives
//! ([`ToolCall::parse`]), and its page numbers against the document when it runs
//! ([`ToolCall::check`]), because only the window knows the document.

use crate::doc::Edit;
use serde_json::{Value, json};

/// The most pages one `view_pages` call may show.
pub const MAX_VIEW: usize = 8;
/// The most pages one `read_page_text` call may read.
pub const MAX_READ: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub enum ToolCall {
    GetDocument,
    ReadText(Vec<usize>),
    ViewPages(Vec<usize>),
    /// Moves the pages so they come before page `before`; one past the last page is the end.
    Move {
        pages: Vec<usize>,
        before: usize,
    },
    Delete(Vec<usize>),
    /// Clockwise degrees: 90, 180 or 270.
    Rotate {
        pages: Vec<usize>,
        degrees: u32,
    },
    InsertBlank {
        page: usize,
        after: bool,
    },
    GoTo(usize),
    Copy(String),
}

fn tool(name: &str, description: &str, properties: Value) -> Value {
    let required: Vec<&String> = properties.as_object().map(|p| p.keys().collect()).unwrap_or_default();
    json!({
        "name": name,
        "description": description,
        "strict": true,
        "input_schema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        },
    })
}

fn pages(description: &str) -> Value {
    json!({"type": "array", "items": {"type": "integer"}, "description": description})
}

/// The tool definitions. The same bytes every time, so the API can cache them.
pub fn definitions() -> Value {
    Value::Array(read_tools().into_iter().chain(edit_tools()).collect())
}

fn read_tools() -> [Value; 5] {
    [
        tool(
            "get_document",
            "The file name, the page count, the size and rotation of the pages, the page in view and the selected pages.",
            json!({}),
        ),
        tool(
            "read_page_text",
            "Reads the text of pages (at most 50). A page without text is probably a scan; look at it with view_pages.",
            json!({"pages": pages("1-based page numbers.")}),
        ),
        tool(
            "view_pages",
            "Shows pages as images (at most 8), to look at scans, pictures or layout.",
            json!({"pages": pages("1-based page numbers.")}),
        ),
        tool(
            "go_to_page",
            "Shows a page to the user.",
            json!({"page": {"type": "integer", "description": "1-based page number."}}),
        ),
        tool(
            "copy_to_clipboard",
            "Puts text on the user's clipboard, for example text you read from a page.",
            json!({"text": {"type": "string"}}),
        ),
    ]
}

fn edit_tools() -> [Value; 4] {
    [
        tool(
            "move_pages",
            "Moves pages, in their current order, so they come before another page.",
            json!({
                "pages": pages("1-based page numbers to move."),
                "before": {"type": "integer", "description": "The page they go before, numbered as now. One more than the page count moves them to the end."},
            }),
        ),
        tool(
            "delete_pages",
            "Deletes pages. At least one page must stay.",
            json!({"pages": pages("1-based page numbers to delete.")}),
        ),
        tool(
            "rotate_pages",
            "Rotates pages clockwise by 90, 180 or 270 degrees (270 turns them left).",
            json!({
                "pages": pages("1-based page numbers to rotate."),
                "degrees": {"type": "integer", "enum": [90, 180, 270]},
            }),
        ),
        tool(
            "insert_blank_page",
            "Inserts one blank page, the size of the page it goes next to.",
            json!({
                "page": {"type": "integer", "description": "The 1-based page it goes next to."},
                "side": {"type": "string", "enum": ["before", "after"]},
            }),
        ),
    ]
}

fn page_list(input: &Value) -> Result<Vec<usize>, String> {
    let list = input["pages"]
        .as_array()
        .ok_or("`pages` must be a list of page numbers.")?;
    if list.is_empty() {
        return Err("`pages` is empty: name at least one page.".into());
    }
    let mut pages = list
        .iter()
        .map(|n| n.as_u64().and_then(|n| usize::try_from(n).ok()))
        .collect::<Option<Vec<usize>>>()
        .ok_or("Page numbers must be whole numbers from 1.")?;
    pages.sort_unstable();
    pages.dedup();
    Ok(pages)
}

fn number(input: &Value, field: &str) -> Result<usize, String> {
    input[field]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| format!("`{field}` must be a whole number from 1."))
}

impl ToolCall {
    /// Reads a tool call. `Err` says what is wrong, for an error result.
    pub fn parse(name: &str, input: &Value) -> Result<Self, String> {
        Ok(match name {
            "get_document" => Self::GetDocument,
            "read_page_text" => Self::ReadText(page_list(input)?),
            "view_pages" => Self::ViewPages(page_list(input)?),
            "move_pages" => Self::Move {
                pages: page_list(input)?,
                before: number(input, "before")?,
            },
            "delete_pages" => Self::Delete(page_list(input)?),
            "rotate_pages" => Self::Rotate {
                pages: page_list(input)?,
                degrees: match input["degrees"].as_u64() {
                    Some(d @ (90 | 180 | 270)) => d as u32,
                    _ => return Err("`degrees` must be 90, 180 or 270.".into()),
                },
            },
            "insert_blank_page" => Self::InsertBlank {
                page: number(input, "page")?,
                after: match input["side"].as_str() {
                    Some("after") => true,
                    Some("before") => false,
                    _ => return Err("`side` must be \"before\" or \"after\".".into()),
                },
            },
            "go_to_page" => Self::GoTo(number(input, "page")?),
            "copy_to_clipboard" => match input["text"].as_str() {
                Some(text) if !text.is_empty() => Self::Copy(text.to_string()),
                _ => return Err("`text` must be some text to copy.".into()),
            },
            other => return Err(format!("There is no tool named {other}.")),
        })
    }

    /// Checks the page numbers against a document of `len` pages.
    pub fn check(&self, len: usize) -> Result<(), String> {
        let in_range = |pages: &[usize]| match pages.iter().find(|&&p| p == 0 || p > len) {
            Some(p) => Err(no_page(*p, len)),
            None => Ok(()),
        };
        match self {
            Self::ReadText(pages) if pages.len() > MAX_READ => Err(format!("Read at most {MAX_READ} pages at a time.")),
            Self::ViewPages(pages) if pages.len() > MAX_VIEW => {
                Err(format!("View at most {MAX_VIEW} pages at a time."))
            }
            Self::Delete(pages) if pages.len() >= len && pages.iter().all(|&p| p <= len) => {
                Err("A document must keep at least one page.".into())
            }
            Self::Move { before, .. } if *before == 0 || *before > len + 1 => Err(format!(
                "`before` must be from 1 to {}; {} moves the pages to the end.",
                len + 1,
                len + 1
            )),
            Self::ReadText(pages) | Self::ViewPages(pages) | Self::Delete(pages) => in_range(pages),
            Self::Move { pages, .. } | Self::Rotate { pages, .. } => in_range(pages),
            Self::InsertBlank { page, .. } | Self::GoTo(page) => in_range(&[*page]),
            Self::GetDocument | Self::Copy(_) => Ok(()),
        }
    }

    /// The edit this call makes, with 0-based positions. Only for checked calls; an insert
    /// needs a blank page first, so it has none.
    pub fn edit(&self) -> Option<Edit> {
        let zero = |pages: &[usize]| pages.iter().map(|p| p - 1).collect();
        match self {
            Self::Move { pages, before } => Some(Edit::Move {
                pages: zero(pages),
                to: before - 1,
            }),
            Self::Delete(pages) => Some(Edit::Delete { pages: zero(pages) }),
            Self::Rotate { pages, degrees } => Some(Edit::Rotate {
                pages: zero(pages),
                turns: (degrees / 90) as i32,
            }),
            _ => None,
        }
    }

    /// True for calls that change the document, which "Ask first" shows to the user first.
    pub fn changes_document(&self) -> bool {
        matches!(
            self,
            Self::Move { .. } | Self::Delete(_) | Self::Rotate { .. } | Self::InsertBlank { .. }
        )
    }
}

fn no_page(page: usize, len: usize) -> String {
    let pages = if len == 1 {
        "1 page".into()
    } else {
        format!("{len} pages")
    };
    format!("There is no page {page}: the document has {pages}, numbered from 1.")
}

#[cfg(test)]
mod tests;
