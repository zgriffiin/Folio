//! Small custom-painted widgets used across the UI.

use crate::theme::{self, Palette};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Layout, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
    WidgetInfo, vec2,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Secondary,
}

/// A text button. `label` is also its accessible name.
pub fn button(ui: &mut Ui, label: &str, kind: Kind) -> Response {
    let p = theme::palette(ui);
    let font = if kind == Kind::Secondary {
        FontId::proportional(14.0)
    } else {
        theme::bold(14.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 32.0, 34.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    if ui.is_rect_visible(rect) {
        let hot = resp.hovered() || resp.is_pointer_button_down_on();
        let (fill, stroke, fg) = match kind {
            Kind::Primary => (
                if hot { p.accent_hover } else { p.accent },
                Stroke::NONE,
                Color32::WHITE,
            ),
            Kind::Secondary => (
                if hot { p.surface_hover } else { p.surface },
                Stroke::new(1.0, p.border),
                p.text,
            ),
        };
        ui.painter()
            .rect(rect, CornerRadius::same(7), fill, stroke, StrokeKind::Inside);
        focus_ring(ui, &resp, rect, &p);
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
    }
    resp
}

/// A text button that looks pressed while `on`. `label` is also its accessible name.
pub fn toggle_button(ui: &mut Ui, label: &str, on: bool) -> Response {
    let p = theme::palette(ui);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(14.0), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 32.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, label));
    if ui.is_rect_visible(rect) {
        let hot = resp.hovered() || resp.is_pointer_button_down_on();
        let (fill, fg) = match (on, hot) {
            (true, _) => (p.accent_soft, p.accent),
            (false, true) => (p.surface_hover, p.text),
            (false, false) => (Color32::TRANSPARENT, p.text),
        };
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        focus_ring(ui, &resp, rect, &p);
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
    }
    resp
}

/// A square icon button. `label` is its tooltip and accessible name.
pub fn icon_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> Response {
    icon_widget(ui, icon, label, enabled, None)
}

/// A square icon button that looks pressed while `on`, as `toggle_button` does.
pub fn icon_toggle(ui: &mut Ui, icon: &str, label: &str, on: bool) -> Response {
    icon_widget(ui, icon, label, true, Some(on))
}

/// The row of a tool bar, which wraps, with a button at the right end that closes the bar. True
/// when that button, named `close`, was clicked.
pub fn closable_row(ui: &mut Ui, close: &str, content: impl FnOnce(&mut Ui)) -> bool {
    ui.horizontal_top(|ui| {
        let size = vec2(ui.available_width() - 40.0, ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center).with_main_wrap(true), content);
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            icon_button(ui, theme::icon::CLOSE, close, true).clicked()
        })
        .inner
    })
    .inner
}

/// An icon button; `on` is `Some` for one that stays pressed.
fn icon_widget(ui: &mut Ui, icon: &str, label: &str, enabled: bool, on: Option<bool>) -> Response {
    let p = theme::palette(ui);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), sense);
    resp.widget_info(|| match on {
        Some(on) => WidgetInfo::selected(egui::Role::Button, enabled, on, label),
        None => WidgetInfo::labeled(egui::Role::Button, enabled, label),
    });
    if ui.is_rect_visible(rect) {
        let hot = enabled && (resp.hovered() || resp.is_pointer_button_down_on());
        let pressed = on == Some(true);
        if pressed || hot {
            let fill = if pressed { p.accent_soft } else { p.surface_hover };
            ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
        }
        focus_ring(ui, &resp, rect, &p);
        let color = match (enabled, pressed) {
            (_, true) => p.accent,
            (true, false) => p.text,
            (false, false) => p.text_weak.gamma_multiply(0.5),
        };
        paint_icon(ui, icon, rect.center(), color);
    }
    resp.on_hover_text(label)
}

fn paint_icon(ui: &Ui, icon: &str, center: egui::Pos2, color: Color32) {
    match icon {
        theme::icon::ROTATE_LEFT => rotate_icon(ui, center, color, false),
        theme::icon::ROTATE_RIGHT => rotate_icon(ui, center, color, true),
        theme::icon::BLANK_PAGE => blank_page_icon(ui, center, color),
        theme::icon::FIT_PAGE => fit_page_icon(ui, center, color),
        _ => {
            ui.painter()
                .text(center, egui::Align2::CENTER_CENTER, icon, theme::icons(16.0), color);
        }
    }
}

/// An open circle with an arrowhead, drawn because the icon fonts have no clear
/// rotate-left and rotate-right pair.
fn rotate_icon(ui: &Ui, center: egui::Pos2, color: Color32, clockwise: bool) {
    let radius = 6.5;
    let flip = |v: egui::Vec2| if clockwise { v } else { vec2(-v.x, v.y) };
    let (start, end) = (-50f32.to_radians(), 220f32.to_radians());
    let points: Vec<egui::Pos2> = (0..=24)
        .map(|i| start + (end - start) * i as f32 / 24.0)
        .map(|a| center + flip(vec2(a.cos(), a.sin()) * radius))
        .collect();
    ui.painter().add(Shape::line(points, Stroke::new(1.5, color)));
    // The arrowhead points along the arc at its end, in the turning direction.
    let tip = center + flip(vec2(end.cos(), end.sin()) * radius);
    let along = flip(vec2(-end.sin(), end.cos()));
    let out = flip(vec2(end.cos(), end.sin()));
    let head = vec![
        tip + along * 3.5,
        tip + out * 3.2 - along * 0.8,
        tip - out * 3.2 - along * 0.8,
    ];
    ui.painter().add(Shape::convex_polygon(head, color, Stroke::NONE));
}

/// A page outline with a plus inside.
fn blank_page_icon(ui: &Ui, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let page = Rect::from_center_size(center, vec2(12.0, 16.0));
    ui.painter()
        .rect_stroke(page, CornerRadius::same(1), stroke, StrokeKind::Inside);
    ui.painter().hline(center.x - 3.0..=center.x + 3.0, center.y, stroke);
    ui.painter().vline(center.x, center.y - 3.0..=center.y + 3.0, stroke);
}

/// A page inside four corner marks: the whole page fits the view.
fn fit_page_icon(ui: &Ui, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let painter = ui.painter();
    let page = Rect::from_center_size(center, vec2(8.0, 11.0));
    painter.rect_stroke(page, CornerRadius::ZERO, stroke, StrokeKind::Inside);
    let (half, arm) = (vec2(8.0, 9.5), 4.0);
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let corner = center + vec2(half.x * sx, half.y * sy);
        painter.hline(
            corner.x.min(corner.x - arm * sx)..=corner.x.max(corner.x - arm * sx),
            corner.y,
            stroke,
        );
        painter.vline(
            corner.x,
            corner.y.min(corner.y - arm * sy)..=corner.y.max(corner.y - arm * sy),
            stroke,
        );
    }
}

fn focus_ring(ui: &Ui, resp: &Response, rect: Rect, p: &Palette) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(2.0, p.accent),
            StrokeKind::Outside,
        );
    }
}

/// A soft drop shadow under a page.
pub fn page_shadow(ui: &Ui, rect: Rect, dark: bool) {
    let shadow = egui::epaint::Shadow {
        offset: [0, 2],
        blur: 10,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 120 } else { 40 }),
    };
    ui.painter()
        .add(Shape::from(shadow.as_shape(rect, CornerRadius::same(2))));
}

/// One line of text, shortened with an ellipsis to fit `max_width`.
pub fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, max_width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping {
        max_width,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}

/// A thin line between toolbar groups, across the direction of `ui`'s layout.
pub fn separator(ui: &mut Ui, p: &Palette) {
    let stroke = Stroke::new(1.0, p.border);
    if ui.layout().main_dir().is_horizontal() {
        let (rect, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
        ui.painter().vline(rect.center().x, rect.y_range(), stroke);
    } else {
        let (rect, _) = ui.allocate_exact_size(vec2(20.0, 9.0), Sense::hover());
        ui.painter().hline(rect.x_range(), rect.center().y, stroke);
    }
}
