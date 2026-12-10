//! Grouping a page's lines into paragraphs.

use super::{Line, TextChar};
use eframe::egui::Rect;

/// The usual space between consecutive lines of the page, so double-spaced text is not taken
/// as one paragraph per line. Sideways lines are left out.
fn usual_gap(lines: &[Line]) -> f32 {
    let mut gaps: Vec<f32> = lines
        .windows(2)
        .filter(|w| w[0].turns == 0 && w[1].turns == 0)
        .map(|w| w[1].rect.top() - w[0].rect.bottom())
        .filter(|gap| *gap > -1.0)
        .collect();
    if gaps.is_empty() {
        return 0.0;
    }
    gaps.sort_by(f32::total_cmp);
    gaps[(gaps.len() - 1) / 2].max(0.0)
}

pub(super) fn line_text(chars: &[TextChar], line: &Line) -> String {
    chars[line.chars.clone()].iter().map(|c| c.ch).collect()
}

/// A list item starts with a bullet, a dash, or a number or letter followed by "." or ")".
fn starts_list_item(text: &str) -> bool {
    let text = text.trim_start();
    let mut chars = text.chars();
    let Some(first) = chars.next() else { return false };
    if matches!(first, '•' | '◦' | '▪' | '‣' | '–' | '—' | '-' | '*' | '·') {
        return chars.next().is_some_and(char::is_whitespace);
    }
    let marker: String = text.chars().take_while(|c| c.is_alphanumeric()).collect();
    let after = text.chars().nth(marker.chars().count());
    (1..=3).contains(&marker.chars().count())
        && (marker.chars().all(|c| c.is_ascii_digit()) || marker.chars().count() == 1)
        && matches!(after, Some('.' | ')'))
}

pub(super) fn ends_sentence(text: &str) -> bool {
    text.trim_end().ends_with(['.', '!', '?', ':', '"', '”', ')', ';'])
}

/// The paragraph being built while lines are grouped.
struct Block {
    left: f32,
    right: f32,
    list_item: bool,
}

/// Groups lines into paragraphs by spacing, size, alignment, list markers, and short last
/// lines. Each sideways line and each table row is a paragraph of its own.
pub(super) fn assign_paragraphs(chars: &[TextChar], lines: &mut [Line]) {
    let gap = usual_gap(lines);
    let mut paragraph = 0;
    let Some(first) = lines.first() else { return };
    let mut block = Block {
        left: first.rect.left(),
        right: first.rect.right(),
        list_item: starts_list_item(&line_text(chars, first)),
    };
    for i in 1..lines.len() {
        let (prev, cur) = (&lines[i - 1], &lines[i]);
        let cur_text = line_text(chars, cur);
        if starts_paragraph(&block, prev, cur, &line_text(chars, prev), &cur_text, gap) {
            paragraph += 1;
            block = Block {
                left: cur.rect.left(),
                right: cur.rect.right(),
                list_item: starts_list_item(&cur_text),
            };
        } else {
            block.left = block.left.min(cur.rect.left());
            block.right = block.right.max(cur.rect.right());
        }
        lines[i].paragraph = paragraph;
    }
}

fn starts_paragraph(block: &Block, prev: &Line, cur: &Line, prev_text: &str, cur_text: &str, gap: f32) -> bool {
    let (p, c) = (prev.rect, cur.rect);
    let height = p.height().max(c.height());
    let spaced = c.top() - p.bottom() > gap + 0.35 * height;
    let moved_up = c.top() < p.top();
    let apart = c.left() > p.right() || c.right() < p.left();
    let resized = (p.height() - c.height()).abs() > 0.2 * height;
    let sideways = prev.turns != 0 || cur.turns != 0;
    let table_row = prev_text.contains('\t') || cur_text.contains('\t');
    spaced
        || moved_up
        || apart
        || resized
        || sideways
        || table_row
        || starts_list_item(cur_text)
        || ends_short(block, p, c, prev_text)
        || (c.left() > p.left() + height && !block.list_item)
}

/// True when the previous line stops well short of the paragraph's width, so it ended the
/// paragraph: it ends a sentence, or it is very short.
fn ends_short(block: &Block, prev: Rect, cur: Rect, prev_text: &str) -> bool {
    let right = block.right.max(cur.right());
    let width = right - block.left.min(cur.left());
    let short = prev.right() < right - 0.15 * width;
    short && (ends_sentence(prev_text) || prev.width() < 0.6 * width)
}

#[cfg(test)]
mod tests {
    use super::super::PageText;
    use super::super::tests::page;

    fn paragraphs(text: &PageText) -> Vec<usize> {
        text.lines.iter().map(|l| l.paragraph).collect()
    }

    const BODY: &str = "Lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod";

    /// A named page of lines, and the paragraph each line should be in.
    type Case = (&'static str, Vec<(f32, f32, f32, &'static str)>, Vec<usize>);

    #[test]
    fn groups_lines_into_paragraphs() {
        let cases: [Case; 8] = [
            (
                "lines close together are one paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, BODY),
                    (50.0, 124.0, 10.0, "end."),
                ],
                vec![0, 0, 0],
            ),
            (
                "a larger gap starts a paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, "end."),
                    (50.0, 136.0, 10.0, BODY),
                    (50.0, 148.0, 10.0, BODY),
                ],
                vec![0, 0, 1, 1],
            ),
            (
                "double-spaced lines stay one paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 124.0, 10.0, BODY),
                    (50.0, 148.0, 10.0, BODY),
                ],
                vec![0, 0, 0],
            ),
            (
                "a short line that ends a sentence ends the paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, "short end."),
                    (50.0, 124.0, 10.0, BODY),
                ],
                vec![0, 0, 1],
            ),
            (
                "an indented first line starts a paragraph",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, BODY),
                    (70.0, 124.0, 10.0, BODY),
                    (50.0, 136.0, 10.0, BODY),
                ],
                vec![0, 0, 1, 1],
            ),
            (
                "a heading in a larger size is its own paragraph",
                vec![
                    (50.0, 90.0, 16.0, "Introduction"),
                    (50.0, 112.0, 10.0, BODY),
                    (50.0, 124.0, 10.0, BODY),
                ],
                vec![0, 1, 1],
            ),
            (
                "list items with hanging indents",
                vec![
                    (50.0, 100.0, 10.0, "• First item that wraps onto"),
                    (70.0, 112.0, 10.0, "a second line"),
                    (50.0, 124.0, 10.0, "• Second item"),
                ],
                vec![0, 0, 1],
            ),
            (
                "text that moves up starts a new column",
                vec![
                    (50.0, 100.0, 10.0, BODY),
                    (50.0, 112.0, 10.0, BODY),
                    (450.0, 100.0, 10.0, BODY),
                ],
                vec![0, 0, 1],
            ),
        ];
        for (name, lines, expected) in cases {
            assert_eq!(paragraphs(&page(&lines)), expected, "{name}");
        }
    }
}
