//! The window layout and the eframe entry point.

use crate::app::{Action, App, plural};
use crate::settings::TabsAt;
use crate::theme::{self, Palette, icon};
use crate::widgets::{self, Kind};
use crate::{
    ui_dialogs, ui_goto, ui_header, ui_keys, ui_recent, ui_settings, ui_sign_bar, ui_signers, ui_tabs, ui_thumbs,
    ui_update, ui_viewer,
};
use eframe::egui::{self, Align, Frame, Layout, Margin, RichText, Ui, ViewportCommand};
use std::time::Duration;

impl eframe::App for App {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // eframe shows the window only after the first frame, so the limit is in place before then.
        if ctx.cumulative_frame_nr() == 0 {
            crate::window_limit::limit(frame, ctx.input(|i| i.max_texture_side));
        }
        self.textures.begin_frame();
        self.guard_close(ctx);
        self.open_received(ctx);
        let dropped: Vec<_> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.actions.push(Action::Open(dropped));
        }
        ui_keys::shortcuts(self, ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let p = theme::palette(ui);
        let ctx = ui.ctx().clone();
        self.sync_signing();
        ui_header::header(self, ui, &p);
        ui_sign_bar::bar(self, ui, &p);
        status_bar(self, ui, &p);
        if self.tabs.is_empty() {
            welcome(self, ui, &p);
        } else {
            if self.settings.tabs_at == TabsAt::Right {
                ui_tabs::tab_panel(self, ui, &p);
            }
            ui_thumbs::sidebar(self, ui, &p);
            ui_viewer::viewer(self, ui, &p);
        }
        ui_thumbs::drag_badge(&ctx, &p);
        ui_dialogs::close_dialog(self, &ctx, &p);
        ui_dialogs::quit_wait_dialog(self, &ctx, &p);
        ui_goto::goto_dialog(self, &ctx, &p);
        ui_settings::settings_window(self, &ctx, &p);
        ui_signers::signers_window(self, &ctx, &p);
        ui_update::update_notice(self, &ctx, &p);
        ui_dialogs::file_hover_overlay(&ctx, &p);
        self.apply_actions(&ctx);
        self.poll(&ctx);
        self.park_sources();
        let title = match self.tab() {
            Some(tab) => format!("{} – Folio", tab.name),
            None => "Folio".into(),
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title));
    }
}

/// Shown in the status bar while no pages are selected.
const HINT: &str = "Click a thumbnail to select a page; Ctrl+click or Shift+click to select more. \
    Drag thumbnails to reorder pages, or onto another tab to copy them there.";

fn status_bar(app: &mut App, ui: &mut Ui, p: &Palette) {
    if app
        .status
        .as_ref()
        .is_some_and(|s| !s.error && s.at.elapsed() > Duration::from_secs(6))
    {
        app.status = None;
    }
    egui::Panel::bottom("status")
        .frame(
            Frame::new()
                .fill(p.surface)
                .inner_margin(Margin::symmetric(14, 5))
                .stroke(egui::Stroke::new(1.0, p.border)),
        )
        .show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some((page, selected)) = page_text(app) {
                    // Added first, so it ends up to the right of the page indicator.
                    if selected > 0 {
                        let text = format!("·  {selected} page{} selected", plural(selected));
                        ui.label(RichText::new(text).size(12.0).color(p.text_weak));
                    }
                    ui_goto::page_indicator(app, ui, p, &page);
                }
                if app.is_busy() {
                    ui.add(egui::Spinner::new().size(12.0));
                }
                let printing = print_status(app, ui);
                let (text, color) = match (&printing, &app.status, app.tab()) {
                    (Some(progress), _, _) => (progress.as_str(), p.text),
                    (None, Some(s), _) => (s.text.as_str(), if s.error { p.danger } else { p.text }),
                    (None, None, Some(tab)) if tab.selection.is_empty() => (HINT, p.text_weak),
                    _ => ("", p.text),
                };
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).truncate());
                });
            });
        });
    if app.status.is_some() {
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
}

/// While a print job runs: adds its Cancel button and returns its progress text.
fn print_status(app: &mut App, ui: &mut Ui) -> Option<String> {
    let printing = app.printing.as_ref()?;
    if printing.cancelling {
        return Some("Cancelling printing…".into());
    }
    let text = format!("Printing page {} of {}", printing.page, printing.of);
    if app.waiting_to_quit() {
        // The dialog that waits to close has the Cancel button.
        return Some(text);
    }
    let cancel = ui.add(egui::Button::new(RichText::new("Cancel").size(12.0)).small());
    // The visible word is short; the accessible name says what it cancels.
    cancel.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Cancel printing"));
    if cancel.clicked() {
        app.actions.push(Action::CancelPrint);
    }
    Some(text)
}

/// "Page N of M" and the number of selected pages, for the active tab.
fn page_text(app: &App) -> Option<(String, usize)> {
    let tab = app.tab()?;
    let n = tab.doc.len();
    Some((format!("Page {} of {n}", (tab.current + 1).min(n)), tab.selection.len()))
}

fn welcome(app: &mut App, ui: &mut Ui, p: &Palette) {
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::canvas(p)))
        .show(ui, |ui| {
            // Scrolls when the recent files do not fit, so no button is cut off.
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.vertical_centered(|ui| welcome_content(app, ui, p));
            });
        });
}

fn welcome_content(app: &mut App, ui: &mut Ui, p: &Palette) {
    ui.add_space((ui.available_height() * 0.2).max(24.0));
    ui.label(
        RichText::new(icon::DOCUMENT)
            .font(theme::icons(48.0))
            .color(p.text_weak),
    );
    ui.add_space(12.0);
    ui.label(
        RichText::new("Open a PDF to get started")
            .font(theme::bold(20.0))
            .color(p.text),
    );
    ui.add_space(4.0);
    ui.label(
        RichText::new("View PDFs and reorganize their pages: reorder, rotate, delete, and copy pages between files.")
            .color(p.text_weak),
    );
    ui.label(
        RichText::new("Each file opens in its own tab. You can also drag PDF files onto this window.")
            .color(p.text_weak),
    );
    ui.add_space(16.0);
    if widgets::button(ui, "Open PDF…", Kind::Primary)
        .on_hover_text("Ctrl+O")
        .clicked()
    {
        app.actions.push(Action::OpenDialog);
    }
    ui_recent::start_list(app, ui, p);
    ui.add_space(24.0);
    if widgets::button(ui, "Open settings", Kind::Secondary).clicked() {
        app.actions.push(Action::OpenSettings);
    }
}
