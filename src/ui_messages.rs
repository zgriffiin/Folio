//! Messages: the bar above the pages, with problems and the print progress, and the note that
//! floats over the foot of the pages for a few seconds.
//!
//! The bar moves the pages down instead of covering them (#48), and goes when it is empty.

use crate::app::messages::NOTE_TIME;
use crate::app::{Action, App};
use crate::theme::{Palette, icon};
use crate::widgets::icon_button;
use eframe::egui::{self, Align, Align2, CornerRadius, Frame, Id, Layout, Margin, Order, Rect, RichText, Stroke, Ui};
use std::time::{Duration, Instant};

/// Space between the note and the foot of the page area.
const GAP: f32 = 12.0;
/// The widest the note gets before its text wraps.
const NOTE_WIDTH: f32 = 560.0;

/// The bar above the page area (or the start screen), while there is a problem or a print job.
pub fn message_bar(app: &mut App, ui: &mut Ui, p: &Palette) {
    if app.printing.is_none() && app.messages.problems().is_empty() {
        return;
    }
    egui::Panel::top("message-bar")
        .resizable(false)
        .frame(Frame::new().fill(p.surface).inner_margin(Margin::symmetric(12, 4)))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            print_progress(app, ui, p);
            problems(app, ui, p);
        });
}

/// The problems, oldest first. Each has a button that dismisses it.
fn problems(app: &mut App, ui: &mut Ui, p: &Palette) {
    let mut dismissed = None;
    for (i, problem) in app.messages.problems().iter().enumerate() {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, icon::CLOSE, "Dismiss message", true).clicked() {
                dismissed = Some(i);
            }
            let text = RichText::new(&problem.text).color(p.danger);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(text).wrap());
            });
        });
    }
    if let Some(index) = dismissed {
        app.messages.dismiss(index);
    }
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
}

/// The note, centred over the foot of `area`. It lets clicks through to the page under it, and
/// goes by itself.
pub fn note(app: &mut App, ctx: &egui::Context, area: Rect, p: &Palette) {
    app.messages.expire(Instant::now());
    let Some(note) = app.messages.note() else { return };
    egui::Area::new(Id::unique("note"))
        .order(Order::Foreground)
        .interactable(false)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(area.center_bottom() - egui::vec2(0.0, GAP))
        .show(ctx, |ui| {
            ui.set_max_width(NOTE_WIDTH.min(area.width() - 4.0 * GAP).max(120.0));
            floating_frame(p).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&note.text).color(p.text)).wrap());
            });
        });
    ctx.request_repaint_after(Duration::from_secs(1).min(NOTE_TIME));
}

fn floating_frame(p: &Palette) -> Frame {
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 6))
        .shadow(egui::epaint::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: egui::Color32::from_black_alpha(40),
        })
}
