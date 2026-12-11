//! The Fill & Sign bar under the header: who signs, the buttons that start placing a signature
//! or initials, and the buttons that go on to the next place to sign and the next field.

use crate::app::{Action, App};
use crate::engine::SpotKind;
use crate::theme::{Palette, icon};
use crate::widgets::icon_button;
use eframe::egui::{
    self, Button, Color32, ComboBox, FontId, Frame, Margin, RichText, Role, Sense, Stroke, Ui, WidgetInfo, vec2,
};

/// What the user did in the bar.
enum Do {
    Choose(usize),
    Manage,
    Start(SpotKind),
    NextPlace,
    NextField,
    Close,
}

pub fn bar(app: &mut App, ui: &mut Ui, p: &Palette) {
    if !app.signing.open || app.tab().is_none() {
        return;
    }
    // `None` while the signers are read from disk.
    let names: Option<Vec<String>> = app.signers().map(|s| s.list.iter().map(|n| shown(&n.name)).collect());
    let chosen = app.signer_choice().unwrap_or(0);
    let status = app.place_status();
    let mut todo = Vec::new();
    egui::Panel::top("fill-sign")
        .frame(
            Frame::new()
                .fill(p.surface)
                .inner_margin(Margin::symmetric(8, 3))
                .stroke(Stroke::new(1.0, p.border)),
        )
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some(names) = &names {
                    signer(ui, p, names, chosen, &mut todo);
                    ui.add_space(8.0);
                    sign_buttons(ui, p, &mut todo);
                }
                ui.add_space(8.0);
                place_buttons(ui, p, &status, &mut todo);
                ui.checkbox(&mut app.highlight_fields, "Highlight fields");
                if icon_button(ui, icon::CLOSE, "Close Fill & Sign", true).clicked() {
                    todo.push(Do::Close);
                }
            });
        });
    for action in todo {
        match action {
            Do::Choose(i) => app.signing.chosen = Some(i),
            Do::Manage => app.push_action(Action::OpenSigners),
            Do::Start(kind) => app.start_placing_here(kind),
            Do::NextPlace => app.next_place(),
            Do::NextField => app.push_action(Action::NextField(true)),
            Do::Close => app.push_action(Action::ToggleFillSign),
        }
    }
}

/// A signer's name, or a word for a signer who has none yet.
fn shown(name: &str) -> String {
    if name.is_empty() { "No name".into() } else { name.into() }
}

/// "Signing as" and the list of signers; with no signers, a button that sets one up.
fn signer(ui: &mut Ui, p: &Palette, names: &[String], chosen: usize, todo: &mut Vec<Do>) {
    if names.is_empty() {
        if ui.add(Button::new("Set up your signature")).clicked() {
            todo.push(Do::Manage);
        }
        return;
    }
    // Drawn, not a label, so the list is the only thing on screen named "Signing as".
    let galley = ui
        .painter()
        .layout_no_wrap("Signing as".into(), FontId::proportional(14.0), p.text_weak);
    let (rect, _) = ui.allocate_exact_size(vec2(galley.size().x, 30.0), Sense::hover());
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.text_weak);
    let list = ComboBox::from_id_salt("signing-as")
        .selected_text(&names[chosen])
        .show_ui(ui, |ui| {
            for (i, name) in names.iter().enumerate() {
                if ui.selectable_label(i == chosen, name).clicked() {
                    todo.push(Do::Choose(i));
                }
            }
            ui.separator();
            if ui.button("Manage signatures…").clicked() {
                todo.push(Do::Manage);
            }
        });
    list.response.widget_info(|| WidgetInfo {
        current_text_value: Some(names[chosen].clone()),
        ..WidgetInfo::labeled(Role::ComboBox, true, "Signing as")
    });
    list.response.on_hover_text("Whose signature and initials to use");
}

fn sign_buttons(ui: &mut Ui, p: &Palette, todo: &mut Vec<Do>) {
    for (text, kind) in [("Sign", SpotKind::Signature), ("Initials", SpotKind::Initials)] {
        let tip = format!(
            "Put your {} in the middle of the page; drag it where it goes",
            if kind == SpotKind::Signature {
                "signature"
            } else {
                "initials"
            }
        );
        if ui
            .add(Button::new(RichText::new(text).color(p.text)))
            .on_hover_text(tip)
            .clicked()
        {
            todo.push(Do::Start(kind));
        }
    }
}

/// "Next place to sign", what it found, and "Next field".
fn place_buttons(ui: &mut Ui, p: &Palette, status: &str, todo: &mut Vec<Do>) {
    let next = Button::new(RichText::new("Next place to sign").color(Color32::WHITE)).fill(p.accent);
    if ui
        .add(next)
        .on_hover_text("Go to the next line or box that needs a signature or initials")
        .clicked()
    {
        todo.push(Do::NextPlace);
    }
    ui.label(RichText::new(status).color(p.text_weak));
    ui.add_space(8.0);
    if ui
        .add(Button::new("Next field"))
        .on_hover_text("Go to the next box to type in or tick")
        .clicked()
    {
        todo.push(Do::NextField);
    }
}
