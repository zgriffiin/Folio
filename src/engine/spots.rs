//! Places to sign: signature fields, fields named for a signature or initials, and on pages
//! without such fields, a "Signature" or "Initials" label beside a line.

use super::text::ToShown;
use super::{FieldKind, Library, describe};
use crate::doc::SourceId;
use crate::text::{PageText, TextChar};
use eframe::egui::{Rect, pos2};
use pdfium_render::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpotKind {
    Signature,
    Initials,
}

/// A place to sign on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub kind: SpotKind,
    /// Points from the top-left corner of the page as shown, before extra turns. For a line,
    /// the space above it, with its bottom on the line.
    pub rect: Rect,
    /// A box to fill, or a line to sign on.
    pub line: bool,
    /// The words printed beside it, or the field's name, so the user can tell whose it is.
    pub label: String,
}

/// A line drawn or typed (as underscores) at most this thick, and at least this long, can be
/// a line to sign on.
const THIN: f32 = 2.5;
const LONG: f32 = 36.0;
/// At most this many lines, and labelled places, are looked at on a page, so a crafted page with
/// very many of them does not hold up the worker. A real form has far fewer.
const MAX_LINES: usize = 1000;
const MAX_LABELLED: usize = 200;
/// The space above a line that a signature may take, in points.
const SIGNATURE_HEIGHT: (f32, f32) = (22.0, 44.0);

impl Library {
    /// The places to sign on a page, top to bottom.
    pub fn spots(&self, source: SourceId, index: u32) -> Result<Vec<Spot>, String> {
        let mut spots: Vec<Spot> = self.fields(source, index)?.into_iter().filter_map(field_spot).collect();
        let text = self.text(source, index)?;
        let mut lines = underscores(&text);
        lines.extend(self.drawn_lines(source, index)?);
        lines.truncate(MAX_LINES);
        for spot in labelled_lines(&text, &lines) {
            if !spots.iter().any(|s| s.rect.intersects(spot.rect)) {
                spots.push(spot);
            }
        }
        spots.sort_by(|a, b| {
            (a.rect.min.y, a.rect.min.x)
                .partial_cmp(&(b.rect.min.y, b.rect.min.x))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(spots)
    }

    /// Thin, long, flat shapes on the page, in points from its top-left corner as shown.
    fn drawn_lines(&self, source: SourceId, index: u32) -> Result<Vec<Rect>, String> {
        let page_index = PdfPageIndex::try_from(index).map_err(|_| "Page index is too large.")?;
        let page = self.source(source)?.pages().get(page_index).map_err(|e| describe(&e))?;
        let to_shown = ToShown::of(&page)?;
        let lines = page
            .objects()
            .iter()
            .filter(|o| o.object_type() == PdfPageObjectType::Path)
            .filter_map(|o| o.bounds().ok())
            .map(|quad| to_shown.rect(quad.to_rect()))
            .filter(|r| r.height() <= THIN && r.width() >= LONG)
            .collect();
        Ok(lines)
    }
}

/// What a field's name says it is for. A field for the date of signing, such as "SignatureDate"
/// or "Date_Signed", is for neither.
fn kind_of_name(name: &str) -> Option<SpotKind> {
    if name_words(name).iter().any(|w| is_date_word(w)) {
        return None;
    }
    let name = name.to_lowercase();
    if name.contains("initial") {
        Some(SpotKind::Initials)
    } else if name.contains("signature") || words(&name).any(|w| w == "sign" || w == "signed") {
        Some(SpotKind::Signature)
    } else {
        None
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// The words of a field name, in lower case: split where a capital follows a small letter too,
/// as in "SignatureDate".
fn name_words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            prev_lower = false;
            out.push(String::new());
            continue;
        }
        if out.is_empty() || (prev_lower && c.is_uppercase()) {
            out.push(String::new());
        }
        prev_lower = c.is_lowercase();
        if let Some(word) = out.last_mut() {
            word.extend(c.to_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Whether a word of a label or field name is about a date: "date", "dated", or a name run
/// together, as in "signaturedate".
fn is_date_word(word: &str) -> bool {
    word == "date"
        || word == "dated"
        || ((word.contains("sig") || word.contains("initial")) && (word.starts_with("date") || word.ends_with("date")))
}

fn field_spot(field: super::Field) -> Option<Spot> {
    let kind = match field.kind {
        FieldKind::Signature => kind_of_name(&field.name).unwrap_or(SpotKind::Signature),
        FieldKind::Text { .. } if !field.read_only => kind_of_name(&field.name)?,
        _ => return None,
    };
    Some(Spot {
        kind,
        rect: field.rect,
        line: false,
        label: field.name,
    })
}

/// Runs of four or more underscores, as typed lines to sign on.
fn underscores(text: &PageText) -> Vec<Rect> {
    let mut found = Vec::new();
    let mut run: Option<(Rect, usize)> = None;
    let mut end = |run: Option<(Rect, usize)>| {
        if let Some((rect, n)) = run
            && n >= 4
        {
            found.push(Rect::from_min_max(pos2(rect.min.x, rect.max.y - 1.0), rect.max));
        }
    };
    for c in &text.chars {
        if c.ch == '_' && c.has_box() {
            let (rect, n) = run.unwrap_or((c.rect, 0));
            run = Some((rect.union(c.rect), n + 1));
        } else {
            end(run.take());
        }
    }
    end(run);
    found
}

/// Spots for "Signature" and "Initials" labels with a line beside them: the line after the label
/// on its row, or the line just above it.
fn labelled_lines(text: &PageText, lines: &[Rect]) -> Vec<Spot> {
    let mut used = vec![false; lines.len()];
    let mut spots = Vec::new();
    let labels = text
        .lines
        .iter()
        .flat_map(|line| row_labels(&text.chars[line.chars.clone()]));
    for chars in labels {
        if spots.len() == MAX_LABELLED {
            break;
        }
        let words: String = chars.iter().map(|c| c.ch).collect();
        let Some(kind) = label_kind(&words) else { continue };
        let Some(label) = label_rect(chars) else { continue };
        let Some(best) = nearest_line(label, lines, &used) else {
            continue;
        };
        used[best] = true;
        spots.push(spot_above(lines[best], label, kind, words));
    }
    spots
}

/// The labels on a row of text. A row can hold several, each with its own line, as in
/// "Signature ____ Date ____", so it is split at typed lines and at wide gaps, where a drawn line
/// may be. Typed spaces are part of the gap, whatever box they have.
fn row_labels(chars: &[TextChar]) -> Vec<&[TextChar]> {
    let mut labels = Vec::new();
    let (mut start, mut last) = (0, None::<Rect>);
    for (i, c) in chars.iter().enumerate() {
        let typed_line = c.ch == '_';
        let ink = c.has_box() && !c.ch.is_whitespace();
        let gap = ink && last.is_some_and(|l| c.rect.min.x - l.max.x > 2.0 * l.height());
        if typed_line || gap {
            labels.push(&chars[start..i]);
            start = i + usize::from(typed_line);
        }
        if typed_line {
            last = None;
        } else if ink {
            last = Some(c.rect);
        }
    }
    labels.push(&chars[start..]);
    labels.retain(|label| label.iter().any(|c| c.ch.is_alphanumeric()));
    labels
}

/// The box around the words of a label.
fn label_rect(chars: &[TextChar]) -> Option<Rect> {
    chars.iter().filter(|c| c.has_box()).map(|c| c.rect).reduce(Rect::union)
}

/// Whether a line of text labels a signature or initials.
fn label_kind(text: &str) -> Option<SpotKind> {
    // A line for the date of signing, such as "Date Signed", is not signed on, but a line to sign
    // and date, such as "Signature/Date", is. So each part of the label between "/", "&", "+", ","
    // or "and" is read on its own, and a part about a date is left out.
    let lower = text.to_lowercase().replace(['/', '&', '+', ','], " and ");
    let words: Vec<&str> = words(&lower).collect();
    words
        .split(|&w| w == "and")
        .filter(|part| !part.iter().any(|w| is_date_word(w)))
        .find_map(|part| {
            part.iter().find_map(|&w| match w {
                "initial" | "initials" => Some(SpotKind::Initials),
                "sign" | "signature" | "signed" | "signer" => Some(SpotKind::Signature),
                _ => None,
            })
        })
}

/// The unused line closest to a label: after it on the same row, or just above it.
fn nearest_line(label: Rect, lines: &[Rect], used: &[bool]) -> Option<usize> {
    let h = label.height().max(4.0);
    let score = |line: &Rect| -> Option<f32> {
        let y = line.max.y;
        let same_row = y >= label.min.y && y <= label.max.y + 0.6 * h && line.max.x > label.max.x - h;
        let above = y < label.min.y
            && label.min.y - y < 2.5 * h
            && line.min.x < label.max.x + 50.0
            && line.max.x > label.min.x - 50.0;
        match (same_row, above) {
            (true, _) => Some((line.min.x - label.max.x).max(0.0)),
            (false, true) => Some(label.min.y - y + h),
            _ => None,
        }
    };
    (0..lines.len())
        .filter(|&i| !used[i])
        .filter_map(|i| Some((i, score(&lines[i])?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

fn spot_above(line: Rect, label: Rect, kind: SpotKind, words: String) -> Spot {
    let (low, high) = SIGNATURE_HEIGHT;
    let height = (label.height() * 2.4).clamp(low, high);
    // A line on the label's own row may start under the label: the signature goes after it.
    let left = if line.max.y >= label.min.y {
        line.min.x.max(label.max.x)
    } else {
        line.min.x
    };
    Spot {
        kind,
        rect: Rect::from_min_max(pos2(left, line.max.y - height), pos2(line.max.x, line.max.y)),
        line: true,
        label: words
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(60)
            .collect(),
    }
}

/// Where a mark of `aspect` (width / height) goes in a spot: as large as fits, its shape kept,
/// at the left. On a line it sits on the line, a little over it, as a pen signature does; in a
/// box it is centred from top to bottom, inside a small margin.
pub fn fit(aspect: f32, spot: Rect, line: bool) -> Rect {
    let aspect = aspect.max(0.05);
    let inner = if line {
        spot
    } else {
        spot.shrink(0.08 * spot.width().min(spot.height()))
    };
    let mut size = eframe::egui::vec2(inner.height() * aspect, inner.height());
    if size.x > inner.width() {
        size = eframe::egui::vec2(inner.width(), inner.width() / aspect);
    }
    let top = if line {
        inner.max.y + 0.12 * size.y - size.y
    } else {
        inner.center().y - size.y / 2.0
    };
    Rect::from_min_size(pos2(inner.min.x, top), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_fits_its_place_and_keeps_its_shape() {
        let r = |x0, y0, x1, y1| Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
        // (aspect, place, line, where the mark goes)
        let cases = [
            // On a long line: as tall as the place, at its left, a little over the line.
            (4.0, r(100.0, 60.0, 500.0, 100.0), true, r(100.0, 64.8, 260.0, 104.8)),
            // On a short line: as wide as the line, shorter, still over the line.
            (4.0, r(100.0, 60.0, 180.0, 100.0), true, r(100.0, 82.4, 180.0, 102.4)),
            // In a box: inside its margin, at the left, centred from top to bottom.
            (2.0, r(0.0, 0.0, 300.0, 50.0), false, r(4.0, 4.0, 88.0, 46.0)),
            // In a narrow box: as wide as the margin lets it.
            (4.0, r(0.0, 0.0, 100.0, 100.0), false, r(8.0, 39.5, 92.0, 60.5)),
        ];
        for (aspect, place, line, expected) in cases {
            let got = fit(aspect, place, line);
            let close = (got.min - expected.min).length() < 0.01 && (got.max - expected.max).length() < 0.01;
            assert!(close, "{aspect} {place:?} {line}: {got:?}, expected {expected:?}");
        }
    }

    #[test]
    fn labels_and_field_names_tell_signatures_from_initials() {
        let cases = [
            ("Borrower Signature", Some(SpotKind::Signature)),
            ("Sign here", Some(SpotKind::Signature)),
            ("Initials:", Some(SpotKind::Initials)),
            ("Design notes", None),
            ("Assigned to", None),
            ("Signal strength", None),
            // Lines for the date alone.
            ("Date Signed", None),
            ("Signature Date:", None),
            ("Date of signature", None),
            // One line to sign and date.
            ("Signature/Date:", Some(SpotKind::Signature)),
            ("Signature & Date", Some(SpotKind::Signature)),
            ("Sign and date here", Some(SpotKind::Signature)),
            ("Signed and dated", Some(SpotKind::Signature)),
            ("Initials / Date", Some(SpotKind::Initials)),
        ];
        for (text, expected) in cases {
            assert_eq!(label_kind(text), expected, "{text}");
        }
        let names = [
            ("BorrowerSignature", Some(SpotKind::Signature)),
            ("Candidate_Signature", Some(SpotKind::Signature)),
            ("init_1", None),
            ("Initial_page2", Some(SpotKind::Initials)),
            ("SignatureDate", None),
            ("signaturedate", None),
            ("Date_Signed", None),
            ("dateSigned", None),
            ("InitialsDate", None),
        ];
        for (name, expected) in names {
            assert_eq!(kind_of_name(name), expected, "{name}");
        }
    }
}
