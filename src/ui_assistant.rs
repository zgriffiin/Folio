//! The assistant panel on the right: the conversation of the active tab, the card that asks
//! before a change, and the box to write in. Nothing is drawn while the panel is closed.

use crate::app::{Act, Action, App, Chat, Entry, Offer, Work};
use crate::assistant::Mode;
use crate::theme::{self, Palette, icon};
use crate::widgets::{Kind, button, icon_button};
use eframe::egui::{
    self, Align, Frame, Id, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText, Role, Stroke, TextEdit, Ui,
    WidgetInfo,
};

/// The accessible name of the message box.
pub const MESSAGE_BOX: &str = "Message to Claude";

fn input_id() -> Id {
    Id::unique("assistant-message")
}

/// True when the message box has the keyboard and is empty, so Ctrl+Z can undo a change to the
/// document instead of typing.
pub fn input_idle(app: &App, ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(input_id()))
        && app
            .tab()
            .and_then(|t| app.assistant.chats.get(&t.id))
            .is_none_or(|c| c.input.is_empty())
}

pub fn panel(app: &mut App, ui: &mut Ui, p: &Palette) {
    if !app.assistant.open {
        return;
    }
    let Some(tab) = app.tab().map(|t| t.id) else { return };
    let mode = app.assistant.mode;
    let focus = std::mem::take(&mut app.assistant.focus_input);
    let chat = app.assistant.chats.entry(tab).or_default();
    let mut actions = Vec::new();
    egui::Panel::right("assistant")
        .resizable(true)
        .default_size(340.0)
        .size_range(260.0..=560.0)
        .frame(
            Frame::new()
                .fill(p.surface)
                .inner_margin(Margin::same(10))
                .stroke(Stroke::new(1.0, p.border)),
        )
        .show(ui, |ui| {
            title(ui, p, &mut actions);
            egui::Panel::bottom("assistant-composer")
                .frame(Frame::new().inner_margin(Margin::symmetric(0, 6)))
                .show_separator_line(false)
                .show(ui, |ui| composer(ui, p, chat, (mode, focus), &mut actions));
            egui::ScrollArea::vertical()
                .id_salt("assistant-log")
                .stick_to_bottom(true)
                .auto_shrink(false)
                .show(ui, |ui| conversation(ui, p, chat, &mut actions));
        });
    app.actions.extend(actions);
}

fn title(ui: &mut Ui, p: &Palette, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Assistant").font(theme::bold(15.0)).color(p.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, icon::CLOSE, "Close the assistant (Ctrl+Shift+A)", true).clicked() {
                actions.push(Action::Assistant(Act::Toggle));
            }
        });
    });
}

const EMPTY: &str = "Ask Claude to change the pages of this document, for example \u{201c}Delete the blank \
    pages\u{201d} or \u{201c}Move the appendix to the end\u{201d}. Claude reads the pages to find them. \
    Nothing is sent until you send a message.";

fn conversation(ui: &mut Ui, p: &Palette, chat: &Chat, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 10.0;
    if chat.log.is_empty() && !chat.running {
        ui.label(RichText::new(EMPTY).color(p.text_weak));
    }
    for entry in &chat.log {
        match entry {
            Entry::User(text) => {
                Frame::new()
                    .fill(p.accent_soft)
                    .corner_radius(8)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(text).color(p.text));
                    });
            }
            Entry::Claude(text) => {
                ui.label(RichText::new(text).color(p.text));
            }
            Entry::Note(text) => {
                ui.label(RichText::new(text).size(12.0).color(p.text_weak));
            }
            Entry::Problem(text) => {
                ui.label(RichText::new(text).color(p.danger));
            }
        }
    }
    status(ui, p, chat, actions);
}

/// The card that waits for Apply or Skip, what is running, or the button that helps after a
/// problem.
fn status(ui: &mut Ui, p: &Palette, chat: &Chat, actions: &mut Vec<Action>) {
    if let Some(Work::Confirm { text, .. }) = chat.pending.as_ref().map(|p| &p.work) {
        card(ui, p, text, actions);
    } else if chat.running {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(14.0));
            ui.label(RichText::new("Claude is working\u{2026}").color(p.text_weak));
        });
    }
    let offer = match chat.offer {
        Offer::None => None,
        Offer::Retry => Some(("Retry", Action::Assistant(Act::Retry))),
        Offer::Settings => Some(("Go to Settings", Action::OpenSettings)),
    };
    if let Some((label, action)) = offer
        && button(ui, label, Kind::Secondary).clicked()
    {
        actions.push(action);
    }
}

fn card(ui: &mut Ui, p: &Palette, text: &str, actions: &mut Vec<Action>) {
    Frame::new()
        .fill(p.bg)
        .stroke(Stroke::new(1.0, p.accent))
        .corner_radius(8)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Claude wants to make this change:")
                    .size(12.0)
                    .color(p.text_weak),
            );
            ui.label(RichText::new(text).font(theme::bold(14.0)).color(p.text));
            ui.horizontal(|ui| {
                if button(ui, "Apply", Kind::Primary).clicked() {
                    actions.push(Action::Assistant(Act::Decide(true)));
                }
                if button(ui, "Skip", Kind::Secondary).clicked() {
                    actions.push(Action::Assistant(Act::Decide(false)));
                }
            });
        });
}

/// The choice between asking first and applying at once, the message box, and Send or Stop.
fn composer(ui: &mut Ui, p: &Palette, chat: &mut Chat, (mode, focus): (Mode, bool), actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Changes:").size(12.0).color(p.text_weak));
        for (label, value) in [("Ask first", Mode::AskFirst), ("Apply straight away", Mode::ApplyNow)] {
            if ui.selectable_label(mode == value, label).clicked() {
                actions.push(Action::Assistant(Act::SetMode(value)));
            }
        }
    });
    let edit = TextEdit::multiline(&mut chat.input)
        .id(input_id())
        .hint_text("Ask Claude to change the pages\u{2026}")
        .desired_rows(3)
        .desired_width(f32::INFINITY)
        .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter));
    let resp = ui.add(edit);
    resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, MESSAGE_BOX));
    if focus {
        resp.request_focus();
    }
    let enter = resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Enter sends, Shift+Enter adds a line")
                .size(12.0)
                .color(p.text_weak),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if chat.running {
                if button(ui, "Stop", Kind::Secondary).clicked() {
                    actions.push(Action::Assistant(Act::Stop));
                }
            } else {
                let ready = !chat.input.trim().is_empty();
                let send = ui.add_enabled_ui(ready, |ui| button(ui, "Send", Kind::Primary)).inner;
                if send.clicked() || (enter && ready) {
                    actions.push(Action::Assistant(Act::Send));
                }
            }
        });
    });
}
