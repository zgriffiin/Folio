//! Recent files: the menu beside the open button, and the list on the empty start screen.

use crate::app::{Action, App, file_name};
use crate::theme::{self, Palette, icon};
use eframe::egui::{self, Align2, CornerRadius, RichText, Role, Sense, Ui, WidgetInfo, vec2};
use std::path::{Path, PathBuf};

/// Width of the menu button; it sits right of the open button, which is as tall as a tab.
pub const BUTTON_WIDTH: f32 = 20.0;

/// How a recent file is named in lists. A missing file cannot be opened.
fn item_text(path: &Path, missing: bool) -> String {
    let name = file_name(path);
    if missing { format!("{name} (missing)") } else { name }
}

/// A small arrow beside the open button; it opens the list of recent files.
pub fn menu_button(app: &mut App, ui: &mut Ui, p: &Palette, height: f32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(BUTTON_WIDTH, height), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Recent files"));
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), p.surface_hover);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon::CHEVRON_DOWN,
        theme::icons(9.0),
        p.text_weak,
    );
    let resp = resp.on_hover_text("Recent files");
    if resp.clicked() {
        app.check_recent(ui.ctx());
    }
    let chosen = egui::Popup::menu(&resp).show(|ui| menu_items(app, ui));
    app.actions.extend(chosen.and_then(|c| c.inner).map(Action::OpenRecent));
}

fn menu_items(app: &App, ui: &mut Ui) -> Option<PathBuf> {
    ui.label(RichText::new("Recent files").size(12.0).weak());
    if app.settings.recent.is_empty() {
        ui.add_enabled(false, egui::Button::new("No recent files"));
        return None;
    }
    let mut chosen = None;
    for path in &app.settings.recent {
        let missing = app.recent.is_missing(path);
        let item = ui.add_enabled(!missing, egui::Button::new(item_text(path, missing)));
        let shown = path.display().to_string();
        if item.on_hover_text(&shown).on_disabled_hover_text(shown).clicked() {
            chosen = Some(path.clone());
        }
    }
    chosen
}

/// The recent files as a list of links, for the start screen. Draws nothing when there are none.
pub fn start_list(app: &mut App, ui: &mut Ui, p: &Palette) {
    if app.settings.recent.is_empty() {
        return;
    }
    app.check_recent(ui.ctx());
    ui.add_space(24.0);
    ui.label(
        egui::RichText::new("Recent files")
            .font(theme::bold(14.0))
            .color(p.text),
    );
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut chosen = None;
    for path in &app.settings.recent {
        let missing = app.recent.is_missing(path);
        let color = if missing { p.text_weak } else { p.accent };
        let link = egui::Button::new(egui::RichText::new(item_text(path, missing)).color(color)).frame(false);
        let shown = path.display().to_string();
        if ui
            .add_enabled(!missing, link)
            .on_hover_text(&shown)
            .on_disabled_hover_text(shown)
            .clicked()
        {
            chosen = Some(path.clone());
        }
    }
    app.actions.extend(chosen.map(Action::OpenRecent));
}
