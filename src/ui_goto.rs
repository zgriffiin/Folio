//! The "Page N of M" indicator in the status bar, and the box for typing a page number.

use crate::app::{Action, App};
use crate::theme::{self, Palette};
use crate::widgets::{Kind, button};
use eframe::egui::{
    self, Align, Frame, Id, Key, Layout, Margin, Modal, RichText, Role, Sense, TextEdit, Ui, WidgetInfo,
};

/// "Page N of M". Clicking it opens the box for typing a page number.
pub fn page_indicator(app: &mut App, ui: &mut Ui, p: &Palette, text: &str) {
    let label = egui::Label::new(RichText::new(text).size(12.0).color(p.text_weak)).sense(Sense::click());
    let resp = ui.add(label);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Go to a page (Ctrl+G)")
        .clicked()
    {
        app.actions.push(Action::OpenGoTo);
    }
}

pub fn goto_dialog(app: &mut App, ctx: &egui::Context, p: &Palette) {
    let Some(count) = app.tab().map(|t| t.doc.len()) else {
        app.goto = None;
        return;
    };
    let Some(goto) = app.goto.as_mut() else { return };
    let (mut submit, mut cancel) = (false, ctx.input(|i| i.key_pressed(Key::Escape)));
    Modal::new(Id::unique("goto-dialog"))
        .frame(
            Frame::new()
                .fill(p.surface)
                .corner_radius(12)
                .stroke(egui::Stroke::new(1.0, p.border))
                .inner_margin(Margin::same(24)),
        )
        .show(ctx, |ui| {
            ui.set_width(300.0);
            ui.label(RichText::new("Go to page").font(theme::bold(17.0)).color(p.text));
            ui.add_space(8.0);
            let hint = format!("1 to {count}");
            let edit = TextEdit::singleline(&mut goto.text)
                .hint_text(hint)
                .desired_width(f32::INFINITY);
            let resp = ui.add(edit);
            resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Page number"));
            if std::mem::take(&mut goto.fresh) {
                resp.request_focus();
            }
            // Enter in the box looks like losing focus.
            submit |= resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if let Some(error) = &goto.error {
                ui.add_space(6.0);
                ui.label(RichText::new(error).color(p.danger));
            }
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                submit |= button(ui, "Go", Kind::Primary).clicked();
                cancel |= button(ui, "Cancel", Kind::Secondary).clicked();
            });
        });
    if cancel {
        app.goto = None;
    } else if submit {
        app.submit_goto();
    }
}
