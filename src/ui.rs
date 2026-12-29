//! The window layout and the eframe entry point.

use crate::app::{Action, App};
use crate::settings::TabsAt;
use crate::theme::{self, Palette, icon};
use crate::widgets::{self, Kind};
use crate::{
    ui_dialogs, ui_goto, ui_header, ui_keys, ui_markup_bar, ui_messages, ui_recent, ui_settings, ui_sign_bar,
    ui_signers, ui_tabs, ui_thumbs, ui_update, ui_viewer,
};
use eframe::egui::{self, Frame, RichText, Ui, ViewportCommand};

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
        self.sync_markup();
        self.marking.menu_open = egui::Popup::is_any_open(&ctx);
        ui_header::header(self, ui, &p);
        ui_header::left_strip(self, ui, &p);
        ui_sign_bar::bar(self, ui, &p);
        ui_markup_bar::bar(self, ui, &p);
        if self.tabs.is_empty() {
            ui_messages::message_bar(self, ui, &p);
            welcome(self, ui, &p);
        } else {
            if self.settings.tabs_at == TabsAt::Right {
                ui_tabs::tab_panel(self, ui, &p);
            }
            ui_thumbs::sidebar(self, ui, &p);
            ui_messages::message_bar(self, ui, &p);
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

fn welcome(app: &mut App, ui: &mut Ui, p: &Palette) {
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::canvas(p)))
        .show(ui, |ui| {
            // Scrolls when the recent files do not fit, so no button is cut off.
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.vertical_centered(|ui| welcome_content(app, ui, p));
            });
            ui_messages::note(app, ui.ctx(), ui.max_rect(), p);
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
