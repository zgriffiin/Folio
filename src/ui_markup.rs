//! Mark up in the page view: opening a highlight, note or drawing with a click, drawing with the
//! pointer, placing a note, and what was just added until the page is drawn with it. The bar is
//! in `ui_markup_bar`, the comment box in `ui_comment`.

use crate::app::{App, MarkupTool, NO_TEXT};
use crate::doc::PageRef;
use crate::engine::markup::{HIGHLIGHT, INK, INK_WIDTH, NOTE, NOTE_SIDE};
use crate::engine::{Markup, MarkupKind, Shape};
use crate::text::turn::{turn, turn_rect, turned_size, unturn};
use crate::theme::Palette;
use crate::{ui_comment, ui_signers, ui_text};
use eframe::egui::{
    Color32, CornerRadius, CursorIcon, Event, Painter, PointerButton, Pos2, Rect, Response, Role, Sense, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo, vec2,
};

/// A click this close to a line or a box, in screen points, counts as on it.
const SLACK: f32 = 4.0;

/// A page on screen, to place markups, which are kept as on the page before extra turns.
pub struct Shown {
    pub position: usize,
    pub page: PageRef,
    /// The page on screen.
    pub rect: Rect,
    /// The page before extra turns, in points.
    size: Vec2,
    /// Screen points per point.
    scale: f32,
}

impl Shown {
    fn new(app: &App, position: usize, page: PageRef, rect: Rect) -> Self {
        let size = app.page_size(PageRef { turns: 0, ..page });
        let size = vec2(size.width, size.height);
        Self {
            position,
            page,
            rect,
            size,
            scale: rect.width() / turned_size(size, page.turns).x.max(1.0),
        }
    }

    fn point(&self, p: Pos2) -> Pos2 {
        self.rect.min + turn(p, self.size, self.page.turns).to_vec2() * self.scale
    }

    pub fn to_screen(&self, r: Rect) -> Rect {
        let r = turn_rect(r, self.size, self.page.turns);
        Rect::from_min_max(
            self.rect.min + r.min.to_vec2() * self.scale,
            self.rect.min + r.max.to_vec2() * self.scale,
        )
    }

    fn to_page(&self, p: Pos2) -> Pos2 {
        let p = p.clamp(self.rect.min, self.rect.max);
        unturn(((p - self.rect.min) / self.scale).to_pos2(), self.size, self.page.turns)
    }
}

/// The pages in view. `rects` are the pages in content coordinates.
fn in_view(app: &App, rects: &[Rect], origin: Vec2, viewport: Rect) -> Vec<Shown> {
    let Some(tab) = app.tab() else { return Vec::new() };
    let visible = rects.iter().enumerate().filter(|(_, r)| r.intersects(viewport));
    visible
        .map(|(i, r)| Shown::new(app, i, tab.doc.pages()[i], r.translate(origin)))
        .collect()
}

/// The markups on the pages in view. Under the form fields, so a click on a field is for it.
pub fn markup_layer(app: &mut App, ui: &mut Ui, rects: &[Rect], origin: Vec2, viewport: Rect, p: &Palette) {
    let view = viewport.translate(origin);
    for on in in_view(app, rects, origin, viewport) {
        for shape in app.unseen_markups(on.page) {
            paint(ui.painter(), &on, &shape);
        }
        paint_ink(ui.painter(), &on, app.drawn_lines(on.page));
        let Some(markups) = app.markups(on.page) else { continue };
        // A page can have thousands, and the keyboard should not go to one that is not in view.
        for markup in markups.iter().filter(|m| on.to_screen(m.rect).intersects(view)) {
            let Some(resp) = existing(ui, &on, markup, p) else {
                continue;
            };
            if app.marking.refocus == Some((on.position, markup.annot)) {
                app.marking.refocus = None;
                // The user may have gone on to another box, such as Search, since.
                if ui.memory(|m| m.focused().is_none()) {
                    resp.request_focus();
                }
            }
            // The markup lies over the text, whose menu this is.
            ui_text::menu(app, &resp);
            if resp.clicked() {
                let by_keys = !ui.input(|i| i.pointer.any_released());
                app.open_markup(on.position, on.page, markup, by_keys);
            }
        }
    }
}

/// A markup of the PDF, which the page's picture shows. `None` when the pointer is for what is
/// under it.
fn existing(ui: &Ui, on: &Shown, markup: &Markup, p: &Palette) -> Option<Response> {
    let rect = on.to_screen(markup.rect).expand(SLACK / 2.0);
    // Inside a drawn circle, but not on its line, the pointer is for what is under it.
    let beside = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|at| rect.contains(at) && !markup.hit(on.to_page(at), SLACK / on.scale));
    let sense = if beside { Sense::hover() } else { Sense::click() };
    let id = ui.scope_id().with(("markup", on.position, markup.annot));
    let resp = ui.interact(rect, id, sense);
    let name = kind_name(markup.kind);
    // Made only when something reads it: a page can have thousands of markups.
    let label = || match markup.text.as_str() {
        "" => format!("{name} on page {}", on.position + 1),
        text => format!("{name} on page {}: {text}", on.position + 1),
    };
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label()));
    if beside {
        // The pointer can be in the menu of the markup, which stays.
        return resp.context_menu_opened().then_some(resp);
    }
    let focused = resp.has_focus();
    if focused || resp.hovered() {
        let stroke = Stroke::new(if focused { 2.0 } else { 1.0 }, p.accent);
        ui.painter()
            .rect_stroke(rect, CornerRadius::same(3), stroke, StrokeKind::Outside);
    }
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    Some(if markup.text.is_empty() {
        resp
    } else {
        resp.on_hover_text(&markup.text)
    })
}

/// What the user calls a markup.
pub fn kind_name(kind: MarkupKind) -> &'static str {
    match kind {
        MarkupKind::Highlight => "Highlight",
        MarkupKind::Note => "Note",
        MarkupKind::Ink => "Drawing",
    }
}

/// The chosen tool over the pages in view, above everything else on them, and the comment box.
pub fn tool_layer(app: &mut App, ui: &mut Ui, rects: &[Rect], origin: Vec2, viewport: Rect, p: &Palette) {
    let view = viewport.translate(origin);
    let shown = in_view(app, rects, origin, viewport);
    // A drawing that scrolled out of view is finished, as an open form field is.
    if app.drawing_on().is_some_and(|d| {
        !shown
            .iter()
            .any(|s| (s.page.source, s.page.index) == (d.source, d.index))
    }) {
        app.finish_markup();
    }
    if ui.input(|i| i.pointer.any_pressed()) {
        app.marking.refocus = None;
    }
    let selecting = std::mem::replace(&mut app.marking.selecting, app.selecting_text);
    match app.marking.tool {
        Some(MarkupTool::Highlight) if selecting && !app.selecting_text => highlight(app),
        Some(MarkupTool::Highlight) | None => {}
        Some(tool) => point(app, ui, &shown, view, tool),
    }
    ui_comment::comment_box(app, ui, &shown, view, p);
}

/// The pointer let go of a text selection while Highlight is chosen.
fn highlight(app: &mut App) {
    let Some(tab) = app.tab() else { return };
    // A press on a page that is still being read selects its text later.
    let Some(selection) = tab.text_selection.as_ref() else {
        return;
    };
    let page = tab.doc.pages().get(selection.start.page).copied();
    if !selection.is_empty() || !tab.waiting.is_empty() {
        app.highlight_selection();
    } else if page
        .and_then(|page| app.page_text(page))
        .is_some_and(|text| text.chars.is_empty())
    {
        app.tell(NO_TEXT, false);
    }
}

/// Draw and Note take the pointer over the whole view, so nothing under it acts on a click.
fn point(app: &mut App, ui: &Ui, shown: &[Shown], view: Rect, tool: MarkupTool) {
    let resp = ui.interact(view, ui.scope_id().with("markup-tool"), Sense::click_and_drag());
    let label = if tool == MarkupTool::Draw {
        "Draw here"
    } else {
        "Click where the note goes"
    };
    resp.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, label));
    let on = |at: Pos2| shown.iter().find(|s| s.rect.contains(at));
    if resp.hover_pos().is_some_and(|at| on(at).is_some()) {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
    }
    if tool == MarkupTool::Note {
        if resp.clicked()
            && let Some(at) = resp.interact_pointer_pos()
            && let Some(page) = on(at)
        {
            app.start_note(page.position, page.page, page.to_page(at));
        }
        return;
    }
    // Every move since the last frame, so a quick stroke stays round.
    let events = ui.input(|i| i.events.clone());
    for event in events {
        match event {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                ..
            } => {
                app.marking.pen_down = pressed && resp.contains_pointer() && on(pos).is_some();
                if app.marking.pen_down
                    && let Some(page) = on(pos)
                {
                    app.start_line(page.page, page.to_page(pos));
                }
            }
            Event::PointerMoved(pos) if app.marking.pen_down => {
                let page = app.drawing_on().and_then(|d| {
                    shown
                        .iter()
                        .find(|s| (s.page.source, s.page.index) == (d.source, d.index))
                });
                if let Some(page) = page {
                    app.extend_line(page.to_page(pos));
                }
            }
            _ => {}
        }
    }
}

/// A markup as the page will show it.
fn paint(painter: &Painter, on: &Shown, shape: &Shape) {
    match shape {
        Shape::Highlight(boxes) => {
            for b in boxes {
                painter.rect_filled(on.to_screen(*b), 0, rgb(HIGHLIGHT).gamma_multiply(0.45));
            }
        }
        Shape::Ink(lines) => paint_ink(painter, on, lines),
        Shape::Note { at, .. } => {
            let icon = Rect::from_center_size(on.point(*at), Vec2::splat(NOTE_SIDE * on.scale));
            painter.rect_filled(icon.shrink(on.scale), 0, rgb(NOTE));
        }
    }
}

fn paint_ink(painter: &Painter, on: &Shown, lines: &[Vec<Pos2>]) {
    for line in lines {
        let points: Vec<Pos2> = line.iter().map(|&p| on.point(p)).collect();
        ui_signers::paint_line(painter, &points, INK_WIDTH * on.scale, rgb(INK));
    }
}

fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}
