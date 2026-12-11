//! What floats over the bottom of the page area: messages and print progress in the middle and,
//! with the toolbar on the left, the page number and zoom in the bottom-right corner.

use crate::app::messages::{Message, NOTE_TIME};
use crate::app::{Action, App, plural};
use crate::settings::ToolbarAt;
use crate::theme::{Palette, icon};
use crate::ui_header::{draw, page_items, zoom_items};
use crate::widgets::{icon_button, separator};
use eframe::egui::{self, Align2, CornerRadius, Frame, Id, Margin, Order, Rect, RichText, Stroke, Ui};
use std::time::{Duration, Instant};

/// Space between a floating box and the edges of the page area. The right one leaves room for
/// the scroll bar.
const GAP: f32 = 12.0;
const RIGHT_GAP: f32 = 24.0;
/// The widest a message gets before its text wraps.
const MESSAGE_WIDTH: f32 = 560.0;

/// Draws the floating boxes over `area`, the page area (or the start screen). The messages go
/// above the boxes in the corners, so a narrow window never puts one over another.
pub fn overlays(app: &mut App, ctx: &egui::Context, area: Rect, p: &Palette) {
    let corner = if app.settings.toolbar_at == ToolbarAt::Left {
        view_box(app, ctx, area, p)
    } else {
        0.0
    };
    let corners = corner.max(selection_count(app, ctx, area, p));
    let lift = if corners > 0.0 { corners + GAP } else { 0.0 };
    messages(app, ctx, area, lift, p);
}

/// How many pages are selected, in the bottom-left corner, while any are. Returns its height.
fn selection_count(app: &App, ctx: &egui::Context, area: Rect, p: &Palette) -> f32 {
    let count = app.tab().map_or(0, |t| t.selection.len());
    if count == 0 {
        return 0.0;
    }
    let text = format!("{count} page{} selected", plural(count));
    let shown = egui::Area::new(Id::unique("selection-count"))
        .order(Order::Foreground)
        .interactable(false)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(area.left_bottom() + egui::vec2(GAP, -GAP))
        .show(ctx, |ui| {
            floating_frame(p, p.border)
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| ui.label(RichText::new(text).size(12.0).color(p.text)));
        });
    shown.response.rect.height()
}

fn floating_frame(p: &Palette, border: egui::Color32) -> Frame {
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 4))
        .shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: egui::Color32::from_black_alpha(40),
        })
}

/// The page number and zoom, in the bottom-right corner. Returns its height.
fn view_box(app: &mut App, ctx: &egui::Context, area: Rect, p: &Palette) -> f32 {
    let Some(tab) = app.tab() else { return 0.0 };
    let (pages, zoom) = (page_items(app, tab), zoom_items(tab));
    let mut actions = Vec::new();
    let shown = egui::Area::new(Id::unique("view-box"))
        .order(Order::Foreground)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(area.right_bottom() - egui::vec2(RIGHT_GAP, GAP))
        .show(ctx, |ui| {
            floating_frame(p, p.border).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    draw(ui, p, pages.into_iter(), &mut actions);
                    separator(ui, p);
                    draw(ui, p, zoom.into_iter(), &mut actions);
                });
            });
        });
    app.actions.extend(actions);
    shown.response.rect.height()
}

/// The print progress and the messages, centred `lift` above the foot of `area`.
fn messages(app: &mut App, ctx: &egui::Context, area: Rect, lift: f32, p: &Palette) {
    let now = Instant::now();
    app.messages.expire(now);
    let shown = app.messages.shown();
    let printing = app.printing.is_some();
    if shown.is_empty() && !printing {
        return;
    }
    let width = MESSAGE_WIDTH.min(area.width() - 2.0 * RIGHT_GAP).max(120.0);
    let mut dismissed = None;
    // Only a box with a button takes clicks; others let them through to the page under them.
    let has_buttons = printing || shown.iter().any(|m| m.error);
    egui::Area::new(Id::unique("messages"))
        .order(Order::Foreground)
        .interactable(has_buttons)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(area.center_bottom() - egui::vec2(0.0, GAP + lift))
        .show(ctx, |ui| {
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            print_progress(app, ui, p);
            for message in &shown {
                if message_box(ui, p, message) {
                    dismissed = Some(message.text.clone());
                }
            }
        });
    if let Some(text) = dismissed {
        app.messages.dismiss(&text);
    }
    // A message that is not a problem goes when its time is up.
    if shown.iter().any(|m| !m.error) {
        ctx.request_repaint_after(Duration::from_secs(1).min(NOTE_TIME));
    }
}

/// One message, as wide as its text needs. A problem has a button that dismisses it; other
/// messages go by themselves. True when the button was clicked.
fn message_box(ui: &mut Ui, p: &Palette, message: &Message) -> bool {
    let (border, color) = if message.error {
        (p.danger, p.danger)
    } else {
        (p.border, p.text)
    };
    let mut dismiss = false;
    floating_frame(p, border).show(ui, |ui| {
        ui.horizontal(|ui| {
            let button_room = if message.error { 40.0 } else { 0.0 };
            ui.scope(|ui| {
                ui.set_max_width(ui.available_width() - button_room);
                ui.add(egui::Label::new(RichText::new(&message.text).color(color)).wrap());
            });
            if message.error {
                dismiss = icon_button(ui, icon::CLOSE, "Dismiss message", true).clicked();
            }
        });
    });
    dismiss
}

/// While a print job runs: its progress, and its Cancel button unless the dialog that waits to
/// close has one.
fn print_progress(app: &mut App, ui: &mut Ui, p: &Palette) {
    let Some(printing) = app.printing.as_ref() else { return };
    let (text, cancel) = if printing.cancelling {
        ("Cancelling printing…".to_string(), false)
    } else {
        let text = format!("Printing page {} of {}", printing.page, printing.of);
        (text, !app.waiting_to_quit())
    };
    floating_frame(p, p.border).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(text).color(p.text));
            if cancel {
                let button = ui.add(egui::Button::new("Cancel"));
                // The visible word is short; the accessible name says what it cancels.
                button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Cancel printing"));
                if button.clicked() {
                    app.actions.push(Action::CancelPrint);
                }
            }
        });
    });
}
