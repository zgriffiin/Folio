//! PDFium's false line breaks. PDFium reports a line break where a line switches to a
//! fallback font (an emoji, a math letter), though the text goes on along the same line.

use super::TextChar;
use super::lines::{is_break, same_line};
use eframe::egui::Rect;

/// The widest gap, as a share of the line height, that still continues the line after a
/// break. A space is about a quarter of the height; a gap between columns is wider.
const MAX_GAP: f32 = 0.5;
/// A gap wider than this, as a share of the line height, is a space.
const SPACE: f32 = 0.15;

/// Removes each line break after which the text goes on along the same line: the next
/// character sits on the line of the one before the break, just to its right. Where the gap
/// between them is a space wide and no space is left, a space takes the break's place.
pub(super) fn drop_false_breaks(chars: Vec<TextChar>) -> Vec<TextChar> {
    let mut out = Vec::with_capacity(chars.len());
    let mut before: Option<Rect> = None;
    // The characters without a box since `before`.
    let mut run: Vec<TextChar> = Vec::new();
    for c in chars {
        if !c.has_box() {
            run.push(c);
            continue;
        }
        if let Some(gap) = before.and_then(|b| gap_on_line(b, c.rect)) {
            mend(&mut run, gap);
        }
        out.append(&mut run);
        before = Some(c.rect);
        out.push(c);
    }
    out.append(&mut run);
    out
}

/// When `next` goes on along the line of `prev`, the gap between them as a share of the
/// line height.
fn gap_on_line(prev: Rect, next: Rect) -> Option<f32> {
    let height = prev.height().min(next.height());
    let gap = (next.left() - prev.right()) / height;
    let ahead = next.center().x > prev.center().x;
    (same_line(prev, next) && ahead && gap <= MAX_GAP).then_some(gap)
}

/// Takes the line breaks out of a run between two characters of one line.
fn mend(run: &mut Vec<TextChar>, gap: f32) {
    if !run.iter().any(|c| is_break(c.ch)) {
        return;
    }
    run.retain(|c| !is_break(c.ch));
    if gap > SPACE && !run.iter().any(|c| c.ch.is_whitespace()) {
        run.push(TextChar {
            ch: ' ',
            rect: Rect::NOTHING,
            hyphen: false,
        });
    }
}
