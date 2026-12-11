//! The tabs, one per open document: a strip in the header row, or a list in a panel on the right.

use crate::app::{Action, App, PageDrag, Tab};
use crate::settings::TabsAt;
use crate::theme::{self, Palette, icon};
use crate::ui_recent;
use crate::widgets::one_line;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Frame, Id, Margin, Rect, RichText, Sense, Stroke, Ui, Vec2,
    WidgetInfo, pos2, vec2,
};
use egui::DragAndDrop;
use egui::scroll_area::ScrollBarVisibility;
use std::time::{Duration, Instant};

const TAB_HEIGHT: f32 = 30.0;
/// Tabs in the header shrink from the widest to the narrowest size as more files open.
const WIDEST_TAB: f32 = 200.0;
const NARROWEST_TAB: f32 = 110.0;
const SPACING: f32 = 2.0;
/// How long dragged pages must hover a tab before it opens.
const HOVER_TO_OPEN: Duration = Duration::from_millis(500);

/// Tabs in the header row. They share the width the toolbar leaves, and scroll sideways when
/// even the narrowest tabs do not fit.
pub fn tab_strip(app: &mut App, ui: &mut Ui, p: &Palette) {
    ui.spacing_mut().item_spacing.x = SPACING;
    let count = app.tabs.len().max(1) as f32;
    // The open button stays in view after the strip, however far the tabs scroll.
    let room = ui.available_width() - TAB_HEIGHT - ui_recent::BUTTON_WIDTH - 2.0 * SPACING;
    let width = (room / count - SPACING).clamp(NARROWEST_TAB, WIDEST_TAB);
    // One scroll position wherever the header puts the strip: in a row shared with the tools,
    // or, in a narrow window, in a row of its own.
    let strip = egui::UiBuilder::new().scope_id(Id::unique("tab-strip"));
    ui.scope_builder(strip, |ui| {
        egui::ScrollArea::horizontal()
            .max_width(room)
            .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| tab_list(app, ui, p, vec2(width, TAB_HEIGHT)));
            });
    });
    open_buttons(app, ui, p);
}

/// Tabs as a list in a resizable panel on the right.
pub fn tab_panel(app: &mut App, ui: &mut Ui, p: &Palette) {
    egui::Panel::right("tab-list")
        .resizable(true)
        .default_size(200.0)
        .size_range(140.0..=360.0)
        .frame(
            Frame::new()
                .fill(p.surface)
                .inner_margin(Margin::same(6))
                .stroke(Stroke::new(1.0, p.border)),
        )
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new("Open files").size(12.0).color(p.text_weak));
            });
            ui.add_space(2.0);
            egui::ScrollArea::vertical().id_salt("tab-list").show(ui, |ui| {
                let width = ui.available_width();
                ui.vertical(|ui| {
                    tab_list(app, ui, p, vec2(width, TAB_HEIGHT));
                    ui.horizontal(|ui| open_buttons(app, ui, p));
                });
            });
        });
}

/// Draws every tab at `size`.
fn tab_list(app: &mut App, ui: &mut Ui, p: &Palette, size: Vec2) {
    ui.spacing_mut().item_spacing = vec2(SPACING, SPACING);
    let mut actions = Vec::new();
    let mut hovered_by_drag = None;
    // The width of the strip on top in view: a narrower strip can hide the active tab. Not the
    // panel on the right, whose width the reader drags: that would undo their scrolling.
    let on_top = app.settings.tabs_at == TabsAt::Top;
    let shown = if on_top {
        ui.clip_rect().width().round() as i32
    } else {
        0
    };
    let reveal_active = active_tab_changed(ui, app.tab().map(|t| (t.id, app.settings.tabs_at, shown)));
    for (index, tab) in app.tabs.iter().enumerate() {
        let active = index == app.active;
        let outcome = tab_widget(ui, p, tab, active, size);
        if active && reveal_active {
            ui.scroll_to_rect(outcome.rect, None);
        }
        if outcome.drag_hovered {
            hovered_by_drag = Some(tab.id);
        }
        actions.extend(outcome.action(index, tab));
    }
    if hovered_by_drag.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    open_tab_under_drag(app, hovered_by_drag);
    app.actions.extend(actions);
}

/// True on the first frame a different tab is active, or the tabs moved, or the strip on top
/// shows a different width of them, so the tab list can scroll to the active tab.
fn active_tab_changed(ui: &Ui, active: Option<(u64, TabsAt, i32)>) -> bool {
    let key = Id::unique("folio-shown-active-tab");
    ui.data_mut(|d| {
        let changed = d.get_temp::<Option<(u64, TabsAt, i32)>>(key) != Some(active);
        d.insert_temp(key, active);
        changed
    })
}

/// The open button, with the list of recent files beside it.
fn open_buttons(app: &mut App, ui: &mut Ui, p: &Palette) {
    open_button(app, ui, p);
    ui_recent::menu_button(app, ui, p, TAB_HEIGHT);
}

fn open_button(app: &mut App, ui: &mut Ui, p: &Palette) {
    let (rect, resp) = ui.allocate_exact_size(vec2(TAB_HEIGHT, TAB_HEIGHT), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, "Open a PDF"));
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), p.surface_hover);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon::ADD,
        theme::icons(14.0),
        p.text_weak,
    );
    if resp.on_hover_text("Open (Ctrl+O)").clicked() {
        app.actions.push(Action::OpenDialog);
    }
}

struct TabOutcome {
    rect: Rect,
    clicked: bool,
    close: bool,
    drag_hovered: bool,
    dropped: Option<std::sync::Arc<PageDrag>>,
}

impl TabOutcome {
    fn action(self, index: usize, tab: &Tab) -> Option<Action> {
        if let Some(drag) = self.dropped {
            let at = tab.doc.len();
            return Some(Action::Drop {
                from: drag.tab,
                pages: drag.pages.clone(),
                to: tab.id,
                at,
            });
        }
        if self.close {
            return Some(Action::CloseTab(tab.id));
        }
        self.clicked.then_some(Action::Activate(index))
    }
}

fn tab_widget(ui: &mut Ui, p: &Palette, tab: &Tab, active: bool, size: Vec2) -> TabOutcome {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let modified = tab.doc.is_modified();
    let label = if modified {
        format!("{} (unsaved changes)", tab.name)
    } else {
        tab.name.clone()
    };
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, active, &label));
    let dragging_pages = DragAndDrop::has_payload_of_type::<PageDrag>(ui.ctx());
    let drag_hovered = dragging_pages && resp.contains_pointer();
    let fill = match (active, resp.hovered() || drag_hovered) {
        (true, _) => p.accent_soft,
        (false, true) => p.surface_hover,
        (false, false) => Color32::TRANSPARENT,
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    if drag_hovered {
        painter.rect_stroke(
            rect.shrink(1.0),
            CornerRadius::same(6),
            Stroke::new(2.0, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    let close_rect = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(22.0, 22.0));
    let text_rect = Rect::from_min_max(
        pos2(rect.left() + 10.0, rect.top()),
        pos2(close_rect.left() - 4.0, rect.bottom()),
    );
    let color = if active { p.text } else { p.text_weak };
    let name = one_line(
        ui,
        &tab.name,
        FontId::proportional(13.0),
        color,
        text_rect.width() - 14.0,
    );
    painter.galley(
        pos2(text_rect.left(), rect.center().y - name.size().y / 2.0),
        name,
        color,
    );
    if modified {
        painter.circle_filled(pos2(text_rect.right() - 4.0, rect.center().y), 3.5, p.accent);
    }
    let close = close_button(ui, p, close_rect, tab);
    let middle_click = resp.clicked_by(egui::PointerButton::Middle);
    let dropped = resp.dnd_release_payload::<PageDrag>().filter(|d| d.tab != tab.id);
    let full_name = tab
        .path
        .as_deref()
        .map_or_else(|| format!("{} (not saved yet)", tab.name), |p| p.display().to_string());
    let resp = resp.on_hover_text(full_name);
    TabOutcome {
        rect,
        clicked: resp.clicked(),
        close: close || middle_click,
        drag_hovered,
        dropped,
    }
}

fn close_button(ui: &mut Ui, p: &Palette, rect: Rect, tab: &Tab) -> bool {
    let resp = ui.interact(rect, ui.scope_id().with(("close", tab.id)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, format!("Close {}", tab.name)));
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), p.surface_hover);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon::CLOSE,
        theme::icons(10.0),
        p.text_weak,
    );
    resp.on_hover_text("Close (Ctrl+W)").clicked()
}

/// While pages are dragged over another tab, opens that tab after a short pause so the pages
/// can be dropped at an exact position in its thumbnail list.
fn open_tab_under_drag(app: &mut App, hovered: Option<u64>) {
    let Some(id) = hovered else {
        app.drag_hover = None;
        return;
    };
    match app.drag_hover {
        Some((hover_id, since)) if hover_id == id => {
            if since.elapsed() >= HOVER_TO_OPEN
                && let Some(index) = app.tabs.iter().position(|t| t.id == id)
            {
                app.active = index;
            }
        }
        _ => app.drag_hover = Some((id, Instant::now())),
    }
}
