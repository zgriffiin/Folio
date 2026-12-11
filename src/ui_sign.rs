//! Fill & Sign in the page view: a tag at each place to sign, and the signature or initials being
//! placed, with its resize handle and its Place and Cancel buttons. The bar is in `ui_sign_bar`.
//!
//! The layer is added after the form layer, so a click or a drag on the mark goes to the mark.

use crate::app::App;
use crate::app::mark_box::{moved, resized};
use crate::app::{Place, Placing};
use crate::doc::PageRef;
use crate::engine::SpotKind;
use crate::signers::Mark;
use crate::theme::{self, Palette};
use crate::ui_signers::{load, paint_strokes};
use crate::widgets::{Kind, button};
use eframe::egui::{
    Align, Area, Color32, CornerRadius, CursorIcon, Frame, Id, Order, Pos2, Rect, Role, Sense, Stroke, StrokeKind, Ui,
    Vec2, WidgetInfo, pos2, vec2,
};

/// The ink of a drawn mark, as the saved page will show it.
const INK: Color32 = Color32::from_rgb(20, 30, 90);
/// The mark scrolls into view when it is closer than this to the edge of the view.
const EDGE: f32 = 48.0;
/// The radius of the round handle at the corner of the mark.
const HANDLE: f32 = 7.0;
/// The space the Place and Cancel buttons take, and the gap between them and the mark.
const ROW: Vec2 = vec2(200.0, 52.0);
const GAP: f32 = 6.0;

/// A page on screen, to place marks on it.
struct Shown {
    rect: Rect,
    /// The page's size as shown, in points.
    size: Vec2,
    /// Screen points per point of the page.
    scale: f32,
}

impl Shown {
    fn new(app: &App, page: PageRef, rect: Rect) -> Self {
        let size = app.page_size(page);
        let size = vec2(size.width, size.height);
        Self {
            rect,
            size,
            scale: rect.width() / size.x.max(1.0),
        }
    }

    fn to_screen(&self, r: Rect) -> Rect {
        Rect::from_min_max(
            self.rect.min + r.min.to_vec2() * self.scale,
            self.rect.min + r.max.to_vec2() * self.scale,
        )
    }

    /// The centre of the part of the page that is in `view`, in points.
    fn centre_in(&self, view: Rect) -> Option<Pos2> {
        let part = self.rect.intersect(view);
        part.is_positive()
            .then(|| ((part.center() - self.rect.min) / self.scale).to_pos2())
    }
}

/// What the user chose with the buttons under the mark.
enum Done {
    Place,
    Cancel,
}

/// The layer over the pages in view. `rects` are the pages in content coordinates.
pub fn sign_layer(app: &mut App, ui: &mut Ui, rects: &[Rect], origin: Vec2, viewport: Rect, p: &Palette) {
    if !app.signing.open && app.signing.placing.is_none() {
        return;
    }
    let Some(tab) = app.tab() else { return };
    let (current, pages) = (tab.current, tab.doc.pages().to_vec());
    let view = viewport.translate(origin);
    let on: Vec<(usize, Shown)> = (0..rects.len())
        .filter(|&i| rects[i].intersects(viewport))
        .map(|i| (i, Shown::new(app, pages[i], rects[i].translate(origin))))
        .collect();
    if app.signing.open {
        // The mark that "Sign" and "Initials" start goes in the middle of what is in view.
        let page = on.iter().find(|(i, _)| *i == current).or(on.first());
        app.signing.view = page.and_then(|(i, s)| Some((*i, s.centre_in(view)?)));
        // While a mark is being placed, the tags would cover it.
        if app.signing.placing.is_none()
            && let Some(i) = tags(ui, &app.signing.places.list, &on, p)
        {
            app.visit_place(i);
        }
    }
    let Some(position) = app.signing.placing.as_ref().map(|p| p.position) else {
        return;
    };
    let Some((_, shown)) = on.iter().find(|(i, _)| *i == position) else {
        return;
    };
    reveal(app, ui, shown, view);
    match placing_box(app, ui, shown, view, p) {
        Some(Done::Place) => app.place_mark(),
        Some(Done::Cancel) => app.cancel_placing(),
        None => {}
    }
}

/// A small tag at the left end of each place to sign on the pages in view. Returns the place
/// whose tag was clicked.
fn tags(ui: &mut Ui, places: &[Place], on: &[(usize, Shown)], p: &Palette) -> Option<usize> {
    let mut clicked = None;
    for (i, place) in places.iter().enumerate().filter(|(_, p)| !p.signed) {
        let Some((_, shown)) = on.iter().find(|(position, _)| *position == place.position) else {
            continue;
        };
        let (word, here) = match place.kind {
            SpotKind::Signature => ("Sign", "Sign here"),
            SpotKind::Initials => ("Initial", "Initial here"),
        };
        let galley = ui
            .painter()
            .layout_no_wrap(word.into(), theme::bold(11.0), Color32::WHITE);
        let rect = Rect::from_min_size(shown.to_screen(place.rect).left_top(), galley.size() + vec2(10.0, 4.0));
        let resp = ui.interact(rect, ui.scope_id().with(("sign-tag", i)), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{here}: {}", place.label)));
        let fill = if resp.hovered() { p.accent_hover } else { p.accent };
        ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
        ui.painter()
            .galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// Scrolls to the mark when a move to the next place to sign asks for it.
fn reveal(app: &mut App, ui: &Ui, shown: &Shown, view: Rect) {
    if !std::mem::take(&mut app.signing.reveal) {
        return;
    }
    if let Some(placing) = &app.signing.placing {
        let rect = shown.to_screen(placing.rect);
        if !view.shrink(EDGE).contains_rect(rect) {
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
    }
}

/// The mark with its border and handle; dragging moves or resizes it. The buttons under it are
/// added last, and what the user chose with them is returned.
fn placing_box(app: &mut App, ui: &mut Ui, shown: &Shown, view: Rect, p: &Palette) -> Option<Done> {
    let placing = app.signing.placing.as_mut()?;
    if let (Mark::Picture(picture), None) = (&*placing.mark, &placing.texture) {
        placing.texture = Some(load(ui.ctx(), picture));
    }
    let (name, resize) = match placing.kind {
        SpotKind::Signature => ("Signature being placed", "Resize signature"),
        SpotKind::Initials => ("Initials being placed", "Resize initials"),
    };
    let id = ui.scope_id().with("placing");
    let screen = shown.to_screen(placing.rect);
    let body = ui.interact(screen, id.with("body"), Sense::click_and_drag());
    let corner = Rect::from_center_size(screen.right_bottom(), Vec2::splat(2.0 * HANDLE + 8.0));
    let handle = ui.interact(corner, id.with("handle"), Sense::drag());
    body.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, name));
    handle.widget_info(|| WidgetInfo::labeled(Role::Button, true, resize));
    if handle.dragged() {
        let to = placing.rect.max + handle.drag_delta() / shown.scale;
        placing.rect = resized(placing.rect, placing.mark.aspect(), to, shown.size);
    } else if body.dragged() {
        placing.rect = moved(placing.rect, body.drag_delta() / shown.scale, shown.size);
    }
    body.clone().on_hover_text("Drag to move");
    handle.clone().on_hover_text("Drag to resize");
    if handle.hovered() || handle.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
    } else if body.hovered() || body.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Move);
    }
    let screen = shown.to_screen(placing.rect);
    draw(ui, placing, screen, p);
    buttons(ui, id, screen, view)
}

fn draw(ui: &Ui, placing: &Placing, screen: Rect, p: &Palette) {
    let painter = ui.painter();
    painter.rect_filled(screen, 0, p.accent.gamma_multiply(0.08));
    match (&*placing.mark, &placing.texture) {
        (Mark::Strokes(strokes), _) => paint_strokes(painter, screen, strokes, INK),
        (Mark::Picture(_), Some(texture)) => {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            painter.image(texture.id(), screen, uv, Color32::WHITE);
        }
        (Mark::Picture(_), None) => {}
    }
    painter.rect_stroke(screen, 0, Stroke::new(1.5, p.accent), StrokeKind::Outside);
    painter.circle(
        screen.right_bottom(),
        HANDLE,
        p.accent,
        Stroke::new(2.0, Color32::WHITE),
    );
}

/// "Place" and "Cancel" in a small floating row under the mark, or above it when there is no
/// room below. Nothing shows while the mark is out of view.
fn buttons(ui: &Ui, id: Id, screen: Rect, view: Rect) -> Option<Done> {
    if !screen.intersects(view) {
        return None;
    }
    let y = if screen.bottom() + GAP + ROW.y <= view.bottom() || screen.top() - GAP - ROW.y < view.top() {
        (screen.bottom() + GAP).min(view.bottom() - ROW.y)
    } else {
        screen.top() - GAP - ROW.y
    };
    let x = screen
        .left()
        .clamp(view.left(), (view.right() - ROW.x).max(view.left()));
    let mut done = None;
    Area::new(id.with("buttons"))
        .order(Order::Foreground)
        .fixed_pos(pos2(x, y))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if button(ui, "Place", Kind::Primary).clicked() {
                        done = Some(Done::Place);
                    }
                    if button(ui, "Cancel", Kind::Secondary).clicked() {
                        done = Some(Done::Cancel);
                    }
                });
            });
        });
    done
}
