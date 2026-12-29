//! The page number in the toolbar, and the box for typing a page number.

use crate::app::App;
use crate::theme::{self, Palette};
use crate::widgets::{Kind, button};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Id, Key, Layout, Modal, RichText, Role, Sense, Stroke, StrokeKind,
    TextEdit, Ui, WidgetInfo, text::LayoutJob, vec2,
};

/// Space beside the page number in the toolbar on the left.
const NARROW_PAD: f32 = 2.0;

/// The number of the current page and how many pages there are, drawn as a button. `narrow` is
/// for the toolbar on the left: "3 / 12", or on two lines when one is too wide for the strip.
/// It is as wide as the longest text it can show, so it keeps its width while the page number
/// changes. True when clicked: that opens the box for typing a page number.
pub fn page_indicator(ui: &mut Ui, p: &Palette, (page, count): (usize, usize), narrow: bool) -> bool {
    let layout = |text: String| {
        let mut job = LayoutJob::simple(
            text,
            FontId::proportional(if narrow { 11.0 } else { 12.0 }),
            p.text,
            f32::INFINITY,
        );
        job.halign = Align::Center;
        ui.painter().layout_job(job)
    };
    let full = |page: usize| format!("Page {page} of {count}");
    let (galley, widest, pad) = if narrow {
        let line = layout(format!("{count} / {count}"));
        let one_line = line.size().x + 2.0 * NARROW_PAD <= ui.available_width();
        let gap = if one_line { " " } else { "\n" };
        let text = |page: usize| format!("{page}{gap}/ {count}");
        (layout(text(page)), layout(text(count)), NARROW_PAD)
    } else {
        (layout(full(page)), layout(full(count)), 8.0)
    };
    let size = vec2(widest.size().x.max(galley.size().x), galley.size().y);
    let (rect, resp) = ui.allocate_exact_size(size + vec2(2.0 * pad, 6.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, full(page)));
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
    painter.galley(rect.center_top() + vec2(0.0, 3.0), galley, p.text);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Go to page (Ctrl+G)")
        .clicked()
}

pub fn goto_dialog(app: &mut App, ctx: &egui::Context, p: &Palette) {
    let Some(count) = app.tab().map(|t| t.doc.len()) else {
        app.goto = None;
        return;
    };
    let Some(goto) = app.goto.as_mut() else { return };
    let (mut submit, mut cancel) = (false, ctx.input(|i| i.key_pressed(Key::Escape)));
    Modal::new(Id::unique("goto-dialog"))
        .frame(crate::ui_dialogs::dialog_frame(p))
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
