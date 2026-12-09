//! The Settings window: tab position and the Claude API key.

use crate::app::{Action, App, KeyState};
use crate::settings::TabsAt;
use crate::theme::{self, Palette};
use crate::widgets::{Kind, button};
use eframe::egui::{self, Align, Align2, Key, Layout, RichText, Role, TextEdit, Ui, WidgetInfo};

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
            ui.separator();
            ui.add_space(8.0);
            api_key(ui, p, app, &mut actions);
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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

fn api_key(ui: &mut Ui, p: &Palette, app: &mut App, actions: &mut Vec<Action>) {
    heading(ui, p, "Claude API key");
    ui.label(
        RichText::new(concat!(
            "For the AI assistant, coming in a later version. Get a key from the Claude Console at ",
            "console.anthropic.com. Folio stores it encrypted for your Windows account.",
        ))
        .color(p.text_weak),
    );
    let remove = |ui: &mut Ui, actions: &mut Vec<Action>| {
        if button(ui, "Remove", Kind::Secondary).clicked() {
            actions.push(Action::RemoveApiKey);
        }
    };
    match &app.settings_window.key {
        KeyState::Saved(ending) => {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Key saved, ending in {ending}")).color(p.text));
                remove(ui, actions);
            });
        }
        KeyState::Unusable(why) => {
            ui.label(RichText::new(format!("The saved key cannot be used. {why}")).color(p.danger));
            remove(ui, actions);
            key_box(ui, app, actions);
        }
        KeyState::Missing | KeyState::Unread => key_box(ui, app, actions),
    }
    if let Some(problem) = &app.settings_window.problem {
        ui.label(RichText::new(problem).color(p.danger));
    }
}

/// The box to paste a key in, with its Save button.
fn key_box(ui: &mut Ui, app: &mut App, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let edit = TextEdit::singleline(&mut app.settings_window.key_input)
            .password(true)
            .hint_text("Paste your API key")
            .desired_width(240.0);
        let resp = ui.add(edit);
        resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "API key"));
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if button(ui, "Save key", Kind::Primary).clicked() || enter {
            actions.push(Action::SaveApiKey);
        }
    });
}
