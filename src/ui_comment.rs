//! The comment box: the text of a note, or the comment on a highlight or a drawing.
//!
//! Like the editor of a form field, it keeps its text when the user goes on to something else,
//! and Escape closes it without the change.

use crate::app::{About, App, Comment};
use crate::engine::MarkupKind;
use crate::theme::{self, Palette};
use crate::ui_dialogs::dialog_frame;
use crate::ui_markup::{Shown, kind_name};
use crate::widgets::{Kind, button};
use eframe::egui::{
    Align, Area, CornerRadius, Id, Key, Layout, Margin, Order, Popup, Pos2, Rect, RectAlign, RichText, Role,
    ScrollArea, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, vec2,
};

const WIDTH: f32 = 280.0;
/// The tallest the text gets before it scrolls.
const TEXT_HEIGHT: f32 = 160.0;

/// Between the markup and the box.
const GAP: f32 = 8.0;

/// What the user did in the box.
enum Did {
    Finish,
    Cancel,
    Delete,
}

/// The box beside its markup, inside `view`, while one is open. It closes, keeping its text, when
/// its page leaves the view.
pub fn comment_box(app: &mut App, ui: &Ui, shown: &[Shown], view: Rect, p: &Palette) {
    let Some(comment) = app.marking.comment.as_mut() else {
        return;
    };
    let Some(on) = shown.iter().find(|s| s.position == comment.position) else {
        app.finish_markup();
        return;
    };
    let kind = match comment.about {
        About::New { .. } => None,
        About::Existing { kind, .. } => Some(kind),
    };
    let fresh = std::mem::take(&mut comment.fresh);
    let mark = on.to_screen(comment.rect).expand(3.0);
    ui.painter().rect_stroke(
        mark,
        CornerRadius::same(3),
        Stroke::new(2.0, p.accent),
        StrokeKind::Outside,
    );
    // It may lie over the lists beside the pages: in a narrow window the pages are narrower.
    let room = ui.ctx().content_rect().shrink(8.0);
    let on_view = mark.intersect(view);
    let mark = if on_view.is_positive() { on_view } else { mark };
    let mut did = None;
    let id = Id::unique("comment-box");
    let area = Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(beside(ui, id, mark, room))
        .constrain_to(room)
        .show(ui.ctx(), |ui| {
            dialog_frame(p).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(WIDTH);
                did = content(ui, &mut comment.text, kind, fresh, p);
            });
        });
    let outside = ui.input(|i| {
        let press = i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten();
        press.is_some_and(|at| !area.response.rect.contains(at))
    });
    if outside && !fresh {
        did = Some(Did::Finish);
    }
    // Escape can also be for a dialog, a menu or the settings that are open over the box.
    let covered =
        app.dialog_open() || app.settings_window.open || app.marking.menu_open || Popup::is_any_open(ui.ctx());
    if !covered && ui.input(|i| i.key_pressed(Key::Escape)) {
        did = Some(Did::Cancel);
    }
    if matches!(did, Some(Did::Finish | Did::Cancel))
        && ui.input(|i| !i.pointer.any_pressed() && !i.pointer.any_released())
    {
        // The box had the keyboard, and no other part of the window gets it.
        ui.memory_mut(eframe::egui::Memory::stop_text_input);
        app.marking.refocus = app.marking.comment.as_ref().and_then(Comment::gives_back);
    }
    match did {
        Some(Did::Finish) => app.finish_markup(),
        Some(Did::Cancel) => app.cancel_comment(),
        Some(Did::Delete) => app.delete_markup(),
        None => {}
    }
}

/// Where the box goes: under the markup, so the marked text stays readable, or on another side
/// when there is no room for it there.
fn beside(ui: &Ui, id: Id, mark: Rect, room: Rect) -> Pos2 {
    let size = ui
        .ctx()
        .memory(|m| m.area_rect(id))
        .map_or(vec2(WIDTH + 26.0, 200.0), |r| r.size());
    let sides = [
        RectAlign::BOTTOM_START,
        RectAlign::BOTTOM_END,
        RectAlign::TOP_START,
        RectAlign::TOP_END,
        RectAlign::RIGHT_START,
        RectAlign::LEFT_START,
    ];
    let side = RectAlign::find_best_align(sides.into_iter(), room, mark, GAP, size).unwrap_or_default();
    side.align_rect(&mark, size, GAP).min
}

/// `kind` is `None` for a new note.
fn content(ui: &mut Ui, text: &mut String, kind: Option<MarkupKind>, fresh: bool, p: &Palette) -> Option<Did> {
    let is_note = matches!(kind, None | Some(MarkupKind::Note));
    let title = kind.map_or("New note", kind_name);
    ui.label(RichText::new(title).font(theme::bold(15.0)).color(p.text));
    ui.add_space(4.0);
    let (name, hint) = if is_note {
        ("Note text", "Type your note")
    } else {
        ("Comment", "Add a comment")
    };
    ScrollArea::vertical().max_height(TEXT_HEIGHT).show(ui, |ui| {
        let edit = TextEdit::multiline(text)
            .hint_text(hint)
            .desired_rows(4)
            .desired_width(f32::INFINITY);
        let resp = ui.add(edit);
        resp.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, name));
        if fresh {
            resp.request_focus();
        }
    });
    ui.add_space(8.0);
    let mut did = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let finish = if kind.is_none() { "Add note" } else { "Done" };
        if button(ui, finish, Kind::Primary).clicked() {
            did = Some(Did::Finish);
        }
        let (other, what) = match kind {
            None => ("Cancel".to_string(), Did::Cancel),
            Some(kind) => (format!("Delete {}", kind_name(kind).to_lowercase()), Did::Delete),
        };
        if button(ui, &other, Kind::Secondary).clicked() {
            did = Some(what);
        }
    });
    did
}
