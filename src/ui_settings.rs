//! The Settings window: where the tabs and the toolbar go, the zoom new tabs start at, and the
//! update check.

use crate::app::{Action, App};
use crate::settings::{OpenZoom, TabsAt, ToolbarAt};
use crate::theme::{self, Palette};
use crate::widgets::{Kind, button};
use eframe::egui::{self, Align, Align2, Layout, RichText, Ui};

pub fn settings_window(app: &mut App, ctx: &egui::Context, p: &Palette) {
    if !app.settings_window.open {
        return;
    }
    let mut actions = Vec::new();
    egui::Window::new("Settings")
        .collapsible(false)
        .resizable(false)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(380.0);
            tab_position(ui, p, app.settings.tabs_at, &mut actions);
            ui.add_space(12.0);
            toolbar_position(ui, p, app.settings.toolbar_at, &mut actions);
            ui.add_space(12.0);
            open_zoom(ui, p, app.settings.open_zoom, &mut actions);
            ui.add_space(12.0);
            updates(ui, p, app.settings.update_check, &mut actions);
            ui.add_space(8.0);
            // Top-aligned, so the row takes only the button's height, not the window's.
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if button(ui, "Close", Kind::Secondary).clicked() {
                    actions.push(Action::CloseSettings);
                }
            });
        });
    app.actions.extend(actions);
}

fn tab_position(ui: &mut Ui, p: &Palette, current: TabsAt, actions: &mut Vec<Action>) {
    ui.label(RichText::new("Tab position").font(theme::bold(15.0)).color(p.text));
    for (label, value) in [("Tabs on top", TabsAt::Top), ("Tabs on the right", TabsAt::Right)] {
        if ui.radio(current == value, label).clicked() {
            actions.push(Action::SetTabsAt(value));
        }
    }
}

fn toolbar_position(ui: &mut Ui, p: &Palette, current: ToolbarAt, actions: &mut Vec<Action>) {
    ui.label(RichText::new("Toolbar position").font(theme::bold(15.0)).color(p.text));
    let choices = [
        ("Toolbar on top", ToolbarAt::Top),
        ("Toolbar on the left", ToolbarAt::Left),
    ];
    for (label, value) in choices {
        if ui.radio(current == value, label).clicked() {
            actions.push(Action::SetToolbarAt(value));
        }
    }
    ui.label(
        RichText::new("On the left, the pages use the full height of the window, and the page number and zoom float in the bottom-right corner.")
            .size(12.0)
            .color(p.text_weak),
    );
}

fn open_zoom(ui: &mut Ui, p: &Palette, current: OpenZoom, actions: &mut Vec<Action>) {
    ui.label(RichText::new("Default zoom").font(theme::bold(15.0)).color(p.text));
    for (label, value) in [("Fit page", OpenZoom::FitPage), ("Fit width", OpenZoom::FitWidth)] {
        if ui.radio(current == value, label).clicked() {
            actions.push(Action::SetOpenZoom(value));
        }
    }
    ui.label(
        RichText::new("Files you open, and other new tabs, start at this zoom. Tabs already open keep theirs.")
            .size(12.0)
            .color(p.text_weak),
    );
}

fn updates(ui: &mut Ui, p: &Palette, on: bool, actions: &mut Vec<Action>) {
    ui.label(RichText::new("Updates").font(theme::bold(15.0)).color(p.text));
    let mut checked = on;
    if ui
        .checkbox(&mut checked, "Check for updates when Folio starts")
        .changed()
    {
        actions.push(Action::SetUpdateCheck(checked));
    }
    ui.label(
        RichText::new("Folio connects to GitHub only for this check, and to download an update you ask for.")
            .size(12.0)
            .color(p.text_weak),
    );
}
