//! The unsaved-changes dialog and the overlay shown while files are dragged over the window.

use crate::app::{App, Closing, plural};
use crate::theme::{self, Palette};
use crate::widgets::{Kind, button};
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Id, Key, LayerId, Layout, Margin, Modal, Order, RichText, Stroke,
};

enum Choice {
    Save,
    Discard,
    Cancel,
}

pub(crate) fn dialog_frame(p: &Palette) -> Frame {
    Frame::new()
        .fill(p.surface)
        .corner_radius(CornerRadius::same(12))
        .stroke(Stroke::new(1.0, p.border))
        .inner_margin(Margin::same(24))
}

/// Shown while the window waits for saves and the print before it closes. It blocks editing, so no change
/// made after the close choice can be lost.
pub fn quit_wait_dialog(app: &mut App, ctx: &egui::Context, p: &Palette) {
    if !app.waiting_to_quit() {
        return;
    }
    let text = app.quit_wait_text();
    let stop_print = app.printing.as_ref().is_some_and(|p| !p.cancelling);
    let mut cancel = ctx.input(|i| i.key_pressed(Key::Escape));
    Modal::new(Id::unique("quit-wait-dialog"))
        .frame(dialog_frame(p))
        .show(ctx, |ui| {
            ui.set_width(360.0);
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0));
                ui.label(RichText::new(text).font(theme::bold(15.0)).color(p.text));
            });
            ui.add_space(20.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Keep Folio open", Kind::Secondary).clicked() {
                    cancel = true;
                }
                // The dialog blocks the print progress above the pages, so it offers the way to stop the print.
                if stop_print && button(ui, "Cancel printing", Kind::Secondary).clicked() {
                    app.cancel_print();
                }
            });
        });
    if cancel {
        app.cancel_quit();
    }
}

pub fn close_dialog(app: &mut App, ctx: &egui::Context, p: &Palette) {
    // The window is closing anyway; a tab's question waits until that is cancelled.
    if app.waiting_to_quit() {
        return;
    }
    let Some(closing) = &app.closing else { return };
    let (title, body, save_label) = match closing {
        Closing::Tab(id) => {
            let Some(tab) = app.tabs.iter().find(|t| t.id == *id) else {
                app.closing = None;
                return;
            };
            (
                format!("Save changes to {}?", tab.name),
                "If you don't save, your changes will be lost.".to_string(),
                "Save",
            )
        }
        Closing::App => {
            let n = app.tabs.iter().filter(|t| app.unsaved(t)).count();
            let title = if app.updates.is_ready() {
                "Save changes before Folio updates?"
            } else {
                "Save changes before closing?"
            };
            (
                title.to_string(),
                format!(
                    "{n} document{} {} unsaved changes.",
                    plural(n),
                    if n == 1 { "has" } else { "have" }
                ),
                "Save all",
            )
        }
    };
    let mut choice = ctx.input(|i| i.key_pressed(Key::Escape)).then_some(Choice::Cancel);
    Modal::new(Id::unique("close-dialog"))
        .frame(dialog_frame(p))
        .show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(title).font(theme::bold(17.0)).color(p.text));
            ui.add_space(6.0);
            ui.label(RichText::new(body).color(p.text_weak));
            ui.add_space(20.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, save_label, Kind::Primary).clicked() {
                    choice = Some(Choice::Save);
                }
                if button(ui, "Don't save", Kind::Secondary).clicked() {
                    choice = Some(Choice::Discard);
                }
                if button(ui, "Cancel", Kind::Secondary).clicked() {
                    choice = Some(Choice::Cancel);
                }
            });
        });
    if let Some(choice) = choice {
        decide(app, ctx, choice);
    }
}

fn decide(app: &mut App, ctx: &egui::Context, choice: Choice) {
    let Some(closing) = app.closing.take() else { return };
    match (closing, choice) {
        (Closing::Tab(_), Choice::Cancel) => {}
        (Closing::App, Choice::Cancel) => app.cancel_update(),
        (Closing::Tab(id), Choice::Save) => app.save_and_close_tab(id),
        (Closing::Tab(id), Choice::Discard) => app.close_tab_now(id),
        (Closing::App, Choice::Save) => app.save_all_and_quit(ctx),
        (Closing::App, Choice::Discard) => app.quit(ctx, true),
    }
}

/// Dims the window while PDF files are dragged over it from Explorer.
pub fn file_hover_overlay(ctx: &egui::Context, p: &Palette) {
    if ctx.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("file-hover")));
    let rect = ctx.content_rect();
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(120));
    painter.rect_stroke(
        rect.shrink(12.0),
        CornerRadius::same(12),
        Stroke::new(3.0, p.accent),
        egui::StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "Drop PDFs to open them",
        theme::bold(22.0),
        Color32::WHITE,
    );
}
