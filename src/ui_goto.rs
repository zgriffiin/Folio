//! The "Page N of M" indicator in the status bar, and the box for typing a page number.

use crate::app::{Action, App};
use crate::theme::{self, Palette};
use crate::widgets::{Kind, button};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Frame, Id, Key, Layout, Margin, Modal, RichText, Role, Sense, Stroke,
    StrokeKind, TextEdit, Ui, WidgetInfo, vec2,
};

/// "Page N of M", drawn as a button. Clicking it opens the box for typing a page number.
pub fn page_indicator(app: &mut App, ui: &mut Ui, p: &Palette, text: &str) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(12.0), p.text);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(16.0, 6.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let hot = resp.hovered() || resp.is_pointer_button_down_on();
    let fill = if hot { p.surface_hover } else { Color32::TRANSPARENT };
    let border = if resp.has_focus() { p.accent } else { p.border };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(5),
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    painter.galley(rect.center() - galley.size() / 2.0, galley, p.text);
    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Go to page (Ctrl+G)")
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
            let title = format!("Go to page (1–{count})");
            ui.label(RichText::new(title).font(theme::bold(17.0)).color(p.text));
            ui.add_space(8.0);
            let edit = TextEdit::singleline(&mut goto.text)
                .hint_text("Page number")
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
