//! The Settings window: where the tabs go.

use crate::app::{Action, App};
use crate::settings::TabsAt;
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

fn heading(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).font(theme::bold(15.0)).color(p.text));
}

fn tab_position(ui: &mut Ui, p: &Palette, current: TabsAt, actions: &mut Vec<Action>) {
    heading(ui, p, "Tab position");
    for (label, value) in [("Tabs on top", TabsAt::Top), ("Tabs on the right", TabsAt::Right)] {
        if ui.radio(current == value, label).clicked() {
            actions.push(Action::SetTabsAt(value));
        }
    }
}
