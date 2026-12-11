//! Typing into a form field, picking from its list of choices, and moving between fields with
//! Tab. `ui_form` places the fields.

use crate::app::{Action, App, Editing};
use crate::engine::{Field, FieldKind, FillValue};
use eframe::egui::{
    Align2, Area, Color32, EventFilter, FontId, Frame, Id, Key, Margin, Modifiers, Order, Rect, Response, Role,
    ScrollArea, Sense, TextEdit, Ui, WidgetInfo,
};

/// The tallest list of choices, before it scrolls.
const LIST_HEIGHT: f32 = 240.0;
/// The text of a one-line field is this share of its height.
const TEXT_SHARE: f32 = 0.7;
/// The size of the text of a many-line field, in points of the PDF.
const MULTILINE_POINTS: f32 = 12.0;

/// Closes the editor and the list when their page is out of view: the editor fills its field
/// in first.
pub fn close_hidden(app: &mut App) {
    let in_view = app.form.in_view.clone();
    if app
        .form
        .editing
        .as_ref()
        .is_some_and(|e| !e.fresh && !in_view.contains(&e.position))
    {
        app.finish_editing(true);
    }
    if app
        .form
        .choosing
        .as_ref()
        .is_some_and(|c| !in_view.contains(&c.position))
    {
        app.form.choosing = None;
    }
}

/// The editor over a text field. `place` is the id to give it and the field on screen; `scale`
/// is screen points per point of the PDF. It fills the field in when it loses the keyboard,
/// unless Escape took the keyboard.
pub fn editor(app: &mut App, ui: &mut Ui, place: (Id, Rect), scale: f32) {
    let (id, rect) = place;
    let Some(editing) = app.form.editing.as_mut() else {
        return;
    };
    // Space and Enter that opened the editor are not for the text, so the editor waits a frame.
    if std::mem::take(&mut editing.fresh) {
        ui.memory_mut(|m| m.request_focus(id));
        ui.ctx().request_repaint();
        return;
    }
    let at = (editing.position, editing.annot);
    let name = editing.name.clone();
    let resp = draw(ui, editing, id, rect, scale);
    resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, format!("Editing field {name}")));
    if resp.has_focus() {
        app.form.focus = Some(at);
        // Tab moves to the next field here, and does not type a tab.
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            ..EventFilter::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
    }
    if resp.lost_focus() {
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        app.finish_editing(!escape);
    }
}

fn draw(ui: &mut Ui, editing: &mut Editing, id: Id, rect: Rect, scale: f32) -> Response {
    let (multiline, password) = (editing.multiline, editing.password);
    let size = if multiline {
        MULTILINE_POINTS * scale
    } else {
        (rect.height() * TEXT_SHARE).clamp(8.0, 40.0)
    };
    let text = &mut editing.text;
    let edit = if multiline {
        TextEdit::multiline(text)
    } else {
        TextEdit::singleline(text)
    };
    let edit = edit
        .id(id)
        .font(FontId::proportional(size))
        .password(password)
        .text_color(Color32::BLACK)
        .background_color(Color32::WHITE)
        .margin(Margin::symmetric(2, 1))
        .desired_width(rect.width())
        .min_size(rect.size())
        .align(if multiline {
            Align2::LEFT_TOP
        } else {
            Align2::LEFT_CENTER
        });
    ui.put(rect, edit)
}

/// The list of choices under a choice field, when it is open.
pub fn choices(app: &mut App, ui: &Ui, position: usize, field: &Field, rect: Rect) {
    let FieldKind::Choice { options, .. } = &field.kind else {
        return;
    };
    let Some(choosing) = app
        .form
        .choosing
        .as_mut()
        .filter(|c| (c.position, c.annot) == (position, field.annot))
    else {
        return;
    };
    let (keyboard, fresh) = (choosing.keyboard, std::mem::take(&mut choosing.fresh));
    let id = ui.scope_id().with(("form-choices", position, field.annot));
    let mut picked = None;
    let mut has_keyboard = false;
    let area = Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(rect.left_bottom())
        .show(ui.ctx(), |ui| {
            let frame = Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(rect.width());
                ScrollArea::vertical().max_height(LIST_HEIGHT).show(ui, |ui| {
                    for option in options {
                        let chosen = *option == field.value;
                        let resp = ui.selectable_label(chosen, option);
                        if keyboard && fresh && chosen {
                            resp.request_focus();
                        }
                        has_keyboard |= resp.has_focus();
                        if resp.clicked() {
                            picked = Some(option.clone());
                        }
                    }
                });
            });
            let list = ui.interact(frame.response.rect, id.with("list"), Sense::hover());
            list.widget_info(|| WidgetInfo::labeled(Role::ListBox, true, format!("Choices for {}", field.name)));
        });
    let list = area.response.rect;
    let (escape, outside) = ui.input(|i| {
        let outside = i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|pos| !list.contains(pos) && !rect.contains(pos));
        (i.key_pressed(Key::Escape), outside)
    });
    if let Some(label) = picked {
        if label != field.value {
            app.fill_field(position, field.annot, FillValue::Choice(label));
        }
        app.close_choices(has_keyboard);
    } else if escape || outside {
        app.close_choices(has_keyboard);
    }
}

/// Tab and Shift+Tab move to the next and the previous field while a field or its editor has
/// the keyboard.
pub fn tab_key(app: &mut App, ui: &Ui) {
    if app.form.focus.is_none() {
        return;
    }
    let forward = ui.input_mut(|i| {
        if i.consume_key(Modifiers::SHIFT, Key::Tab) {
            Some(false)
        } else {
            i.consume_key(Modifiers::NONE, Key::Tab).then_some(true)
        }
    });
    if let Some(forward) = forward {
        app.actions.push(Action::NextField(forward));
    }
}
