//! The assistant panel on the right: the conversation of the active tab, the card that asks
//! before a change, and the box to write in. Nothing is drawn while the panel is closed.

use crate::app::{Act, Action, App, Chat, Entry, KeyState, Offer, Work};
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

pub fn input_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(input_id()))
}

/// True when the message box has the keyboard and is empty, so Ctrl+Z can undo a change to the
/// document instead of typing.
pub fn input_idle(app: &App, ctx: &egui::Context) -> bool {
    input_focused(ctx)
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
    let key_saved = matches!(app.settings_window.key, KeyState::Saved(_));
    let chat = app.assistant.chats.entry(tab).or_default();
    let started = !chat.log.is_empty();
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
            title(ui, p, started, &mut actions);
            egui::Panel::bottom("assistant-composer")
                .frame(Frame::new().inner_margin(Margin::symmetric(0, 6)))
                .show_separator_line(false)
                .show(ui, |ui| composer(ui, p, chat, (mode, focus), &mut actions));
            egui::ScrollArea::vertical()
                .id_salt("assistant-log")
                .stick_to_bottom(true)
                .auto_shrink(false)
                .show(ui, |ui| conversation(ui, p, chat, key_saved, &mut actions));
        });
    app.actions.extend(actions);
}

/// The panel's name, "New conversation" once there is one, and the close button.
fn title(ui: &mut Ui, p: &Palette, started: bool, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Assistant").font(theme::bold(15.0)).color(p.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, icon::CLOSE, "Close the assistant (Ctrl+Shift+A)", true).clicked() {
                actions.push(Action::Assistant(Act::Toggle));
            }
            if started && button(ui, "New conversation", Kind::Secondary).clicked() {
                actions.push(Action::Assistant(Act::NewConversation));
            }
        });
    });
}

const EMPTY: &str = "Ask Claude to change the pages of this document, for example \u{201c}Delete the blank \
    pages\u{201d} or \u{201c}Move the appendix to the end\u{201d}. Claude reads the pages to find them. \
    When you send a message, Folio sends the page text and page images Claude needs to Anthropic. \
    Nothing is sent before that.";

fn conversation(ui: &mut Ui, p: &Palette, chat: &Chat, key_saved: bool, actions: &mut Vec<Action>) {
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
    status(ui, p, chat, key_saved, actions);
}

/// The card that waits for Apply or Skip, what is running, or the button that helps after a
/// problem.
fn status(ui: &mut Ui, p: &Palette, chat: &Chat, key_saved: bool, actions: &mut Vec<Action>) {
    if let Some(Work::Confirm { text, .. }) = chat.pending.as_ref().map(|p| &p.work) {
        card(ui, p, text, actions);
    } else if chat.running {
        // Static text: a spinner would draw a frame every frame for as long as Claude works.
        ui.label(RichText::new("Claude is working\u{2026}").color(p.text_weak));
    }
    let offer = match chat.offer {
        Offer::None => None,
        Offer::Retry => Some(("Retry", Action::Assistant(Act::Retry))),
        // Once a key is saved, the message that waited for it can go.
        Offer::Settings if key_saved && chat.unsent.is_some() => {
            Some(("Send again", Action::Assistant(Act::SendAgain)))
        }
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
    modes(ui, p, mode, actions);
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
    // While a card waits, Apply and Skip answer it, so Stop is not shown.
    let card = matches!(chat.pending.as_ref().map(|p| &p.work), Some(Work::Confirm { .. }));
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Enter sends, Shift+Enter adds a line")
                .size(12.0)
                .color(p.text_weak),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if chat.running && !card {
                if button(ui, "Stop", Kind::Secondary).clicked() {
                    actions.push(Action::Assistant(Act::Stop));
                }
            } else {
                let ready = !chat.running && !chat.input.trim().is_empty();
                let send = ui.add_enabled_ui(ready, |ui| button(ui, "Send", Kind::Primary)).inner;
                if send.clicked() || (enter && ready) {
                    actions.push(Action::Assistant(Act::Send));
                }
            }
        });
    });
}

fn modes(ui: &mut Ui, p: &Palette, mode: Mode, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Changes:").size(12.0).color(p.text_weak));
        let modes = [
            (
                "Ask first",
                Mode::AskFirst,
                "Claude shows each change and waits for you to apply it.",
            ),
            (
                "Apply straight away",
                Mode::ApplyNow,
                "Claude makes changes at once; Ctrl+Z undoes them.",
            ),
        ];
        for (label, value, tip) in modes {
            if ui.selectable_label(mode == value, label).on_hover_text(tip).clicked() {
                actions.push(Action::Assistant(Act::SetMode(value)));
            }
        }
    });
}
