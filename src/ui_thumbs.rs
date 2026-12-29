//! The thumbnail list: selecting pages, dragging them to reorder, and dropping pages from
//! other tabs.

use crate::app::{Action, App, PageDrag, Tab, plural};
use crate::doc::Edit;
use crate::textures::{Priority, widest_render};
use crate::theme::{self, Palette};
use crate::widgets;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Frame, Id, LayerId, Margin, Order, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use egui::DragAndDrop;

const PAD: f32 = 16.0;
const LABEL: f32 = 22.0;
const GAP: f32 = 10.0;
/// Thumbnails are rendered at this many pixels per point, for sharp images on high-DPI screens.
const RENDER_STEP: u32 = 32;

/// Where a page's thumbnail sits in the list, in list coordinates.
struct Slot {
    image: Rect,
    whole: Rect,
}

pub fn sidebar(app: &mut App, ui: &mut Ui, p: &Palette) {
    egui::Panel::left("thumbnails")
        .resizable(true)
        .default_size(210.0)
        .size_range(150.0..=380.0)
        .frame(Frame::new().fill(theme::canvas(p)))
        .show(ui, |ui| {
            selection_count(app, ui, p);
            thumbnails(app, ui, p);
        });
}

/// How many pages are selected, at the foot of the list, while any are.
fn selection_count(app: &App, ui: &mut Ui, p: &Palette) {
    let count = app.tab().map_or(0, |t| t.selection.len());
    if count == 0 {
        return;
    }
    egui::Panel::bottom("selection-count")
        .resizable(false)
        .frame(Frame::new().fill(p.surface).inner_margin(Margin::symmetric(12, 6)))
        .show(ui, |ui| {
            let text = format!("{count} page{} selected", plural(count));
            ui.vertical_centered(|ui| ui.label(RichText::new(text).size(12.0).color(p.text)));
        });
}

fn layout(app: &App, tab: &Tab, width: f32) -> Vec<Slot> {
    let max_w = (width - 2.0 * PAD).max(40.0);
    let max_h = max_w * 1.3;
    let mut y = PAD;
    tab.doc
        .pages()
        .iter()
        .map(|&page| {
            let size = app.page_size(page);
            let scale = (max_w / size.width).min(max_h / size.height);
            let (w, h) = (size.width * scale, size.height * scale);
            let image = Rect::from_min_size(pos2((width - w) / 2.0, y), vec2(w, h));
            let whole = Rect::from_min_max(
                pos2(PAD / 2.0, y - GAP / 2.0),
                pos2(width - PAD / 2.0, y + h + LABEL + GAP / 2.0),
            );
            y += h + LABEL + GAP;
            Slot { image, whole }
        })
        .collect()
}

fn thumbnails(app: &mut App, ui: &mut Ui, p: &Palette) {
    let Some(tab) = app.tab() else { return };
    let tab_id = tab.id;
    // Leave room for the scroll bar, or the content would widen the panel every frame.
    let width = ui.available_width() - ui.spacing().scroll.bar_width - ui.spacing().scroll.bar_outer_margin;
    let slots = layout(app, tab, width);
    let total = slots.last().map_or(0.0, |s| s.whole.bottom() + PAD);
    let ppp = ui.ctx().pixels_per_point();
    let mut events = Vec::new();
    let output = egui::ScrollArea::vertical()
        .id_salt(("thumbs", tab_id))
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            ui.set_min_size(vec2(width, total));
            let origin = ui.min_rect().min.to_vec2();
            for (i, slot) in slots.iter().enumerate().filter(|(_, s)| s.whole.intersects(viewport)) {
                let event = thumbnail(
                    app,
                    ui,
                    p,
                    i,
                    slot.image.translate(origin),
                    slot.whole.translate(origin),
                    ppp,
                );
                events.extend(event);
            }
            // Inside the scroll area, so the scroll goes to this list and not the viewer.
            autoscroll_while_dragging(ui, ui.clip_rect());
            drop_target(app, ui, p, &slots, origin)
        });
    if let Some((drag, at)) = output.inner {
        events.push(Event::Drop(drag, at));
    }
    for event in events {
        handle(app, tab_id, event);
    }
}

enum Event {
    Click { index: usize, modifiers: egui::Modifiers },
    DragStart(usize),
    Menu(Action),
    Drop(std::sync::Arc<PageDrag>, usize),
}

fn thumbnail(app: &mut App, ui: &mut Ui, p: &Palette, i: usize, image: Rect, whole: Rect, ppp: f32) -> Vec<Event> {
    let Some(tab) = app.tab() else { return Vec::new() };
    let (tab_id, page) = (tab.id, tab.doc.pages()[i]);
    let selected = tab.selection.contains(&i);
    // Dragging a page outside the selection drags only that page.
    let drag_pages = if selected { tab.selected() } else { vec![i] };
    let resp = ui.interact(whole, Id::unique(("thumb", tab_id, i)), Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, selected, format!("Page {}", i + 1)));
    let painter = ui.painter();
    if selected {
        painter.rect_filled(whole, CornerRadius::same(8), p.accent_soft);
    } else if resp.hovered() {
        painter.rect_filled(whole, CornerRadius::same(8), p.surface_hover.gamma_multiply(0.6));
    }
    widgets::page_shadow(ui, image, ui.visuals().dark_mode);
    let max_side = ui.input(|i| i.max_texture_side);
    let px = (((image.width() * ppp) as u32).div_ceil(RENDER_STEP) * RENDER_STEP).min(widest_render(
        image.size(),
        RENDER_STEP,
        max_side,
    ));
    match app.textures.get(page, px, Priority::Thumbnail) {
        Some(texture) => {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            painter.image(texture.id(), image, uv, Color32::WHITE);
        }
        None => {
            painter.rect_filled(image, CornerRadius::ZERO, Color32::WHITE);
        }
    }
    if selected {
        painter.rect_stroke(
            image.expand(2.0),
            CornerRadius::same(3),
            Stroke::new(2.0, p.accent),
            StrokeKind::Outside,
        );
    }
    let label_color = if selected { p.accent } else { p.text_weak };
    painter.text(
        pos2(whole.center().x, image.bottom() + LABEL / 2.0 + 2.0),
        Align2::CENTER_CENTER,
        (i + 1).to_string(),
        FontId::proportional(12.0),
        label_color,
    );

    let mut events = Vec::new();
    if resp.drag_started() {
        resp.dnd_set_drag_payload(PageDrag {
            tab: tab_id,
            pages: drag_pages,
        });
        events.push(Event::DragStart(i));
    } else if resp.clicked() || resp.secondary_clicked() && !selected {
        events.push(Event::Click {
            index: i,
            modifiers: ui.input(|inp| inp.modifiers),
        });
    }
    resp.context_menu(|ui| {
        if let Some(action) = page_menu(ui, app.tab()) {
            events.push(Event::Menu(action));
            ui.close();
        }
    });
    events
}

fn page_menu(ui: &mut Ui, tab: Option<&Tab>) -> Option<Action> {
    let pages = tab?.selected();
    let n = pages.len();
    let mut action = None;
    let mut item = |ui: &mut Ui, text: &str, shortcut: &str, a: Action| {
        if ui.add(egui::Button::new(text).shortcut_text(shortcut)).clicked() {
            action = Some(a);
        }
    };
    item(
        ui,
        "Rotate right",
        "Ctrl+R",
        Action::Edit(Edit::Rotate {
            pages: pages.clone(),
            turns: 1,
        }),
    );
    item(
        ui,
        "Rotate left",
        "Ctrl+Shift+R",
        Action::Edit(Edit::Rotate {
            pages: pages.clone(),
            turns: -1,
        }),
    );
    item(ui, "Copy to a new document", "Ctrl+N", Action::CopyToNewTab);
    item(
        ui,
        "Insert blank page before",
        "Ctrl+Shift+B",
        Action::InsertBlank(false),
    );
    item(ui, "Insert blank page after", "Ctrl+B", Action::InsertBlank(true));
    ui.separator();
    item(
        ui,
        &format!("Delete {n} page{}", plural(n)),
        "Delete",
        Action::Edit(Edit::Delete { pages }),
    );
    action
}

/// While pages are dragged over the list, shows where they will land. Returns the dragged
/// pages and the insertion position when they are dropped here.
fn drop_target(
    app: &App,
    ui: &mut Ui,
    p: &Palette,
    slots: &[Slot],
    origin: egui::Vec2,
) -> Option<(std::sync::Arc<PageDrag>, usize)> {
    let drag = DragAndDrop::payload::<PageDrag>(ui.ctx())?;
    let pointer = ui.ctx().pointer_latest_pos()?;
    if !ui.clip_rect().contains(pointer) {
        return None;
    }
    let y = pointer.y - origin.y;
    let at = slots.iter().position(|s| y < s.whole.center().y).unwrap_or(slots.len());
    let line_y = match slots.get(at) {
        Some(slot) => slot.whole.top(),
        None => slots.last().map_or(PAD, |s| s.whole.bottom()),
    } + origin.y;
    let x = ui.clip_rect().x_range();
    let color = if app.tab().is_some_and(|t| t.id == drag.tab) {
        p.accent
    } else {
        p.success
    };
    ui.painter()
        .hline(x.min + 8.0..=x.max - 8.0, line_y, Stroke::new(3.0, color));
    if !ui.input(|i| i.pointer.any_released()) {
        return None;
    }
    DragAndDrop::take_payload::<PageDrag>(ui.ctx()).map(|drag| (drag, at))
}

/// Scrolls the list while dragged pages are held near its top or bottom edge.
fn autoscroll_while_dragging(ui: &mut Ui, area: Rect) {
    if !DragAndDrop::has_payload_of_type::<PageDrag>(ui.ctx()) {
        return;
    }
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    if !area.x_range().contains(pointer.x) {
        return;
    }
    let edge = 48.0;
    let speed = if pointer.y < area.top() + edge {
        12.0
    } else if pointer.y > area.bottom() - edge {
        -12.0
    } else {
        return;
    };
    ui.scroll_with_delta(vec2(0.0, speed));
    ui.ctx().request_repaint();
}

fn handle(app: &mut App, tab_id: u64, event: Event) {
    match event {
        Event::Menu(action) => app.actions.push(action),
        Event::Drop(drag, at) => app.actions.push(Action::Drop {
            from: drag.tab,
            pages: drag.pages.clone(),
            to: tab_id,
            at,
        }),
        Event::DragStart(index) => start_drag(app, index),
        Event::Click { index, modifiers } => click(app, index, modifiers),
    }
}

fn start_drag(app: &mut App, index: usize) {
    let Some(tab) = app.tab_mut() else { return };
    if !tab.selection.contains(&index) {
        tab.selection = [index].into();
        tab.anchor = Some(index);
    }
}

fn click(app: &mut App, index: usize, modifiers: egui::Modifiers) {
    let Some(tab) = app.tab_mut() else { return };
    if modifiers.shift {
        let anchor = tab.anchor.unwrap_or(index);
        let range = anchor.min(index)..=anchor.max(index);
        if !modifiers.command {
            tab.selection.clear();
        }
        tab.selection.extend(range);
    } else if modifiers.command {
        if !tab.selection.remove(&index) {
            tab.selection.insert(index);
        }
        tab.anchor = Some(index);
    } else {
        tab.selection = [index].into();
        tab.anchor = Some(index);
    }
    tab.scroll_to = Some(index);
}

/// A small label that follows the pointer while pages are dragged.
pub fn drag_badge(ctx: &egui::Context, p: &Palette) {
    let Some(drag) = DragAndDrop::payload::<PageDrag>(ctx) else {
        return;
    };
    let Some(pointer) = ctx.pointer_latest_pos() else {
        return;
    };
    let n = drag.pages.len();
    let text = if n == 1 {
        format!("Page {}", drag.pages[0] + 1)
    } else {
        format!("{n} pages")
    };
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("drag-badge")));
    let galley = painter.layout_no_wrap(text, theme::bold(12.0), Color32::WHITE);
    let rect = Rect::from_min_size(pointer + vec2(14.0, 10.0), galley.size() + vec2(16.0, 8.0));
    painter.rect_filled(rect, CornerRadius::same(6), p.accent);
    painter.galley(rect.min + vec2(8.0, 4.0), galley, Color32::WHITE);
}
