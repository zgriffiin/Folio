//! Form fields in the page view: a widget over each field a user can fill in, the tint that
//! shows where the fields are, and what a click or a key does to each kind of field. The text
//! editor, the list of choices and the Tab key are in `ui_form_edit`.
//!
//! The layer is added after the text layer, so a click on a field goes to the field.

use crate::app::{App, PlaceKey};
use crate::doc::PageRef;
use crate::engine::{Field, FieldKind, FillValue, SpotKind};
use crate::text::turn::{turn_rect, turned_size};
use crate::theme::Palette;
use crate::ui_form_edit;
use eframe::egui::{
    Align, CursorIcon, EventFilter, Id, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

/// The tint and the border of a field, as shares of the accent color.
const TINT: f32 = 0.15;
const BORDER: f32 = 0.4;
/// A field scrolls into view when it is closer than this to the edge of the view.
const EDGE: f32 = 48.0;

/// A page on screen, to place its fields.
struct OnScreen {
    /// The page's position in the tab.
    position: usize,
    page: PageRef,
    /// The page before extra turns, in points.
    size: Vec2,
    /// The page on screen.
    rect: Rect,
    /// Screen points per point.
    scale: Vec2,
}

impl OnScreen {
    fn new(app: &App, position: usize, page: PageRef, rect: Rect) -> Self {
        let upright = app.page_size(PageRef { turns: 0, ..page });
        let size = Vec2::new(upright.width, upright.height);
        Self {
            position,
            page,
            size,
            rect,
            scale: rect.size() / turned_size(size, page.turns),
        }
    }

    /// Where a field's rectangle is on screen.
    fn to_screen(&self, r: Rect) -> Rect {
        let r = turn_rect(r, self.size, self.page.turns);
        Rect::from_min_max(
            self.rect.min + r.min.to_vec2() * self.scale,
            self.rect.min + r.max.to_vec2() * self.scale,
        )
    }
}

/// A field on screen.
struct Slot<'a> {
    on: &'a OnScreen,
    field: &'a Field,
    label: String,
    rect: Rect,
    id: Id,
}

/// The form layer over the pages in view. `rects` are the pages in content coordinates.
pub fn form_layer(app: &mut App, ui: &mut Ui, rects: &[Rect], origin: Vec2, viewport: Rect, p: &Palette) {
    let Some(tab) = app.tab() else { return };
    let (tab_id, pages) = (tab.id, tab.doc.pages().to_vec());
    app.form_for_tab(tab_id);
    let visible: Vec<usize> = (0..rects.len()).filter(|&i| rects[i].intersects(viewport)).collect();
    app.form.in_view = visible.first().copied().unwrap_or(0)..visible.last().map_or(0, |&last| last + 1);
    app.form.focus = None;
    app.resume_field_move();
    ui_form_edit::close_hidden(app);
    let view = viewport.translate(origin);
    for &i in &visible {
        let on = OnScreen::new(app, i, pages[i], rects[i].translate(origin));
        page_fields(app, ui, &on, view, p);
    }
    ui_form_edit::tab_key(app, ui);
}

fn page_fields(app: &mut App, ui: &mut Ui, on: &OnScreen, view: Rect, p: &Palette) {
    let Some(fields) = app.fields(on.page) else {
        return;
    };
    for (k, field) in fields.iter().enumerate().filter(|(_, f)| !f.read_only) {
        let rect = on.to_screen(field.rect);
        let id = ui.scope_id().with(("form-field", on.position, field.annot));
        let slot = Slot {
            on,
            field,
            label: label(&fields, k),
            rect,
            id,
        };
        let revealed = reveal(app, ui, &slot, view);
        if app
            .form
            .editing
            .as_ref()
            .is_some_and(|e| (e.position, e.annot) == (on.position, field.annot))
        {
            ui_form_edit::editor(app, ui, (id, rect), on.scale.x);
        } else if revealed || rect.intersects(view) {
            plain_field(app, ui, &slot, p);
        }
    }
}

/// "Field <name>", and for a radio button its number among the field's buttons on the page.
fn label(fields: &[Field], k: usize) -> String {
    let field = &fields[k];
    if field.kind != FieldKind::Radio {
        return format!("Field {}", field.name);
    }
    let number = fields[..=k]
        .iter()
        .filter(|f| f.kind == FieldKind::Radio && f.name == field.name)
        .count();
    format!("Field {} {number}", field.name)
}

/// Scrolls to the field and gives it the keyboard when a move to this field asks for it.
/// Returns true when it did.
fn reveal(app: &mut App, ui: &Ui, slot: &Slot, view: Rect) -> bool {
    let Some(reveal) = app
        .form
        .reveal
        .take_if(|r| (r.position, r.annot) == (slot.on.position, slot.field.annot))
    else {
        return false;
    };
    if !view.shrink(EDGE).contains_rect(slot.rect) {
        ui.scroll_to_rect(slot.rect, Some(Align::Center));
    }
    if reveal.focus {
        ui.memory_mut(|m| m.request_focus(slot.id));
    }
    true
}

fn plain_field(app: &mut App, ui: &mut Ui, slot: &Slot, p: &Palette) {
    let field = slot.field;
    if app.highlight_fields && field.kind != FieldKind::Signature {
        tint(ui, slot.rect, p);
    }
    let resp = ui.interact(slot.rect, slot.id, Sense::click());
    resp.widget_info(|| info(field, &slot.label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(cursor(&field.kind));
    }
    if resp.has_focus() {
        app.form.focus = Some((slot.on.position, field.annot));
        // Tab moves between fields here, not between the widgets of the window.
        let filter = EventFilter {
            tab: true,
            ..EventFilter::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(slot.id, filter));
        ui.painter()
            .rect_stroke(slot.rect, 0, Stroke::new(2.0, p.accent), StrokeKind::Outside);
    }
    if resp.clicked() {
        click(app, slot, &resp);
    }
    ui_form_edit::choices(app, ui, slot.on.position, field, slot.rect);
}

fn tint(ui: &Ui, rect: Rect, p: &Palette) {
    let painter = ui.painter();
    painter.rect_filled(rect, 0, p.accent.gamma_multiply(TINT));
    painter.rect_stroke(
        rect,
        0,
        Stroke::new(1.0, p.accent.gamma_multiply(BORDER)),
        StrokeKind::Inside,
    );
}

fn cursor(kind: &FieldKind) -> CursorIcon {
    match kind {
        FieldKind::Text { .. } => CursorIcon::Text,
        _ => CursorIcon::PointingHand,
    }
}

fn info(field: &Field, label: &str) -> WidgetInfo {
    let labeled = |role| WidgetInfo::labeled(role, true, label);
    let valued = |role| WidgetInfo {
        current_text_value: Some(field.value.clone()),
        ..labeled(role)
    };
    match field.kind {
        FieldKind::Check => WidgetInfo::selected(Role::CheckBox, true, field.on, label),
        FieldKind::Radio => WidgetInfo::selected(Role::RadioButton, true, field.on, label),
        FieldKind::Text { password: true, .. } => labeled(Role::TextInput),
        FieldKind::Text { .. } => valued(Role::TextInput),
        FieldKind::Choice { .. } => valued(Role::ComboBox),
        FieldKind::Signature => labeled(Role::Button),
    }
}

/// A click, or Space or Enter on a field that has the keyboard.
fn click(app: &mut App, slot: &Slot, resp: &Response) {
    let (position, field) = (slot.on.position, slot.field);
    match &field.kind {
        FieldKind::Text { .. } => app.start_editing(position, field),
        FieldKind::Check => app.fill_field(position, field.annot, FillValue::On(!field.on)),
        FieldKind::Radio if !field.on => app.fill_field(position, field.annot, FillValue::On(true)),
        FieldKind::Choice { .. } => app.toggle_choices(position, field.annot, resp.has_focus()),
        FieldKind::Signature => {
            let rect = turn_rect(field.rect, slot.on.size, slot.on.page.turns);
            let key = PlaceKey::new(slot.on.page.index, field.rect);
            app.start_placing_at(position, SpotKind::Signature, (rect, false), key);
        }
        FieldKind::Radio => {}
    }
}
