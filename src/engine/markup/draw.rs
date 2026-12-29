//! How a new markup looks: the drawing that goes into the PDF with it, so every program shows it
//! the same way.

use super::super::objects::NewAnnotation;
use super::super::text::ToShown;
use super::{HIGHLIGHT, INK, INK_WIDTH, NOTE, NOTE_SIDE, NewMarkup, Shape};
use crate::text::turn::{turn, unturn};
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use lopdf::{Dictionary, Object, dictionary};
use std::fmt::Write;

/// The annotation for `new` on a page of `size`, in the page's own space.
pub(super) fn annotation(new: &NewMarkup, to_shown: &ToShown, size: Vec2) -> NewAnnotation {
    let to_page = |p: Pos2| {
        let (x, y) = to_shown.to_page(p);
        pos2(x, y)
    };
    let mut made = match &new.shape {
        Shape::Highlight(boxes) => highlight(boxes, to_page),
        Shape::Note { at, turns } => {
            let middle = turn(*at, size, *turns);
            note(|x, y| to_page(unturn(middle + vec2(x - 0.5, y - 0.5) * NOTE_SIDE, size, *turns)))
        }
        Shape::Ink(lines) => ink(lines, to_page),
    };
    made.page = new.index;
    made.text.clone_from(&new.text);
    made
}

/// A number of a PDF, to a hundredth of a point.
fn number(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

fn numbers(points: impl IntoIterator<Item = Pos2>) -> Object {
    let values = points.into_iter().flat_map(|p| [p.x, p.y]);
    Object::Array(values.map(|v| Object::Real(number(v))).collect())
}

fn color(rgb: [u8; 3]) -> [f64; 3] {
    rgb.map(|v| number(f32::from(v) / 255.0))
}

/// Sets the color of lines (`RG`) or of areas (`rg`).
fn set_color(content: &mut String, rgb: [u8; 3], operator: &str) {
    let [r, g, b] = color(rgb);
    let _ = writeln!(content, "{r} {g} {b} {operator}");
}

/// Adds the line through `points` to the path.
fn path(content: &mut String, points: impl IntoIterator<Item = Pos2>) {
    for (i, p) in points.into_iter().enumerate() {
        let _ = writeln!(
            content,
            "{} {} {}",
            number(p.x),
            number(p.y),
            if i == 0 { "m" } else { "l" }
        );
    }
}

fn made(subtype: &str, rgb: [u8; 3], rect: Rect, content: String) -> NewAnnotation {
    let color = color(rgb).map(Object::Real).to_vec();
    NewAnnotation {
        page: 0,
        rect,
        entries: dictionary! { "Subtype" => subtype, "C" => color },
        resources: Dictionary::new(),
        content,
        text: String::new(),
    }
}

/// Color over the text that multiplies with it, as a marker pen does, so the text stays dark.
fn highlight(boxes: &[Rect], to_page: impl Fn(Pos2) -> Pos2) -> NewAnnotation {
    let mut content = String::from("/Marker gs\n");
    set_color(&mut content, HIGHLIGHT, "rg");
    let mut quads = Vec::new();
    for b in boxes {
        let [top_left, top_right, bottom_left, bottom_right] =
            [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].map(&to_page);
        path(&mut content, [top_left, top_right, bottom_right, bottom_left]);
        content.push_str("h f\n");
        // The order other programs write and expect, which is not the one in the PDF standard.
        quads.extend([top_left, top_right, bottom_left, bottom_right]);
    }
    let mut annotation = made("Highlight", HIGHLIGHT, Rect::from_points(&quads), content);
    annotation.entries.set("QuadPoints", numbers(quads));
    let marker = dictionary! { "Type" => "ExtGState", "BM" => "Multiply" };
    annotation
        .resources
        .set("ExtGState", dictionary! { "Marker" => marker });
    annotation
}

fn ink(lines: &[Vec<Pos2>], to_page: impl Fn(Pos2) -> Pos2) -> NewAnnotation {
    let lines: Vec<Vec<Pos2>> = lines
        .iter()
        .filter(|line| !line.is_empty())
        .map(|line| line.iter().copied().map(&to_page).collect())
        .collect();
    let mut content = format!("{INK_WIDTH} w 1 J 1 j\n");
    set_color(&mut content, INK, "RG");
    for line in &lines {
        path(&mut content, line.iter().copied());
        // A single dot is a line to the same place, so its round end shows.
        path_dot(&mut content, line);
        content.push_str("S\n");
    }
    let all: Vec<Pos2> = lines.iter().flatten().copied().collect();
    let mut annotation = made("Ink", INK, Rect::from_points(&all).expand(INK_WIDTH), content);
    annotation
        .entries
        .set("InkList", Object::Array(lines.into_iter().map(numbers).collect()));
    annotation
        .entries
        .set("BS", dictionary! { "W" => INK_WIDTH, "S" => "S" });
    annotation
}

fn path_dot(content: &mut String, line: &[Pos2]) {
    if let [only] = line {
        let _ = writeln!(content, "{} {} l", number(only.x), number(only.y));
    }
}

/// The dark lines of a note's icon.
const NOTE_LINES: [u8; 3] = [64, 52, 0];

/// A small sheet with three lines of writing. `at` maps the icon's own square, 0 to 1 across and
/// down, to the page.
fn note(at: impl Fn(f32, f32) -> Pos2) -> NewAnnotation {
    let mut content = String::from("1 w 1 J 1 j\n");
    set_color(&mut content, NOTE, "rg");
    set_color(&mut content, NOTE_LINES, "RG");
    let sheet = [(0.05, 0.05), (0.95, 0.05), (0.95, 0.95), (0.05, 0.95)];
    path(&mut content, sheet.map(|(x, y)| at(x, y)));
    content.push_str("b\n");
    for (y, end) in [(0.3, 0.8), (0.5, 0.8), (0.7, 0.55)] {
        path(&mut content, [at(0.2, y), at(end, y)]);
        content.push_str("S\n");
    }
    let rect = Rect::from_two_pos(at(0.0, 0.0), at(1.0, 1.0));
    let mut annotation = made("Text", NOTE, rect, content);
    annotation.entries.set("Name", "Note");
    annotation
}
