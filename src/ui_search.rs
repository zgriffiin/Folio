//! Search in the page view: the box over the pages, the highlights of matches, scrolling to a
//! match, and the count of matches beside the field.

use crate::app::{Action, App, Search};
use crate::doc::PageRef;
use crate::theme::{self, Palette};
use crate::ui_text::Placed;
use crate::widgets::icon_button;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Id, Key, Label, Margin, Order, Rect, RichText, Role, Stroke,
    TextEdit, Ui, WidgetInfo, vec2,
};

/// A match that is not the current one, and the current one.
const MATCH: Color32 = Color32::from_rgba_premultiplied(110, 85, 0, 110);
const CURRENT: Color32 = Color32::from_rgba_premultiplied(170, 76, 0, 170);
/// The current match scrolls into view when it is closer than this to the edge of the view.
const EDGE: f32 = 48.0;
/// The width of the count of matches in the box, enough for "10,000 of 10,000+ matches".
const COUNT_WIDTH: f32 = 160.0;

/// The search box, at the top right of the page view.
pub fn search_box(app: &mut App, ui: &Ui, p: &Palette) {
    let Some(search) = app.tab_mut().and_then(|t| t.search.as_mut()) else {
        return;
    };
    let at = ui.max_rect().right_top() + vec2(-28.0, 10.0);
    let border = if search.found_nothing() { p.danger } else { p.border };
    let mut action = None;
    egui::Area::new(Id::unique("search-box"))
        .order(Order::Foreground)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(at)
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, border))
                .corner_radius(8)
                .shadow(ui.visuals().popup_shadow)
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| action = row(ui, search, p));
                });
        });
    app.actions.extend(action);
}

fn row(ui: &mut Ui, search: &mut Search, p: &Palette) -> Option<Action> {
    let edit = TextEdit::singleline(&mut search.text)
        .hint_text("Find in document")
        .desired_width(220.0);
    let resp = ui.add(edit);
    resp.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Search"));
    if std::mem::take(&mut search.fresh) {
        resp.request_focus();
    }
    if resp.changed() {
        search.typed();
    }
    // Enter and Escape make a text box lose the keyboard.
    let (enter, escape, shift) =
        ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.modifiers.shift));
    let mut action = None;
    if resp.lost_focus() && enter {
        resp.request_focus();
        action = Some(Action::SearchGo(!shift));
    } else if (resp.lost_focus() || resp.has_focus()) && escape {
        action = Some(Action::CloseSearch);
    }
    // The count has a fixed width, so the box does not change size while pages are read.
    let count = RichText::new(search.summary().unwrap_or_default()).size(12.0);
    let color = if search.found_nothing() { p.danger } else { p.text_weak };
    ui.add_sized(vec2(COUNT_WIDTH, 20.0), Label::new(count.color(color)));
    let has_matches = search.has_matches();
    if icon_button(ui, theme::icon::CHEVRON_UP, "Previous match (Shift+Enter)", has_matches).clicked() {
        action = Some(Action::SearchGo(false));
    }
    if icon_button(ui, theme::icon::CHEVRON_DOWN, "Next match (Enter)", has_matches).clicked() {
        action = Some(Action::SearchGo(true));
    }
    if icon_button(ui, theme::icon::CLOSE, "Close search (Esc)", true).clicked() {
        action = Some(Action::CloseSearch);
    }
    action
}

/// Highlights the matches on the pages in view; `placed` are those pages, with their text.
pub fn highlights(app: &App, ui: &Ui, placed: &[(usize, Placed)], pages: &[PageRef]) {
    let Some(search) = app.tab().and_then(|t| t.search.as_ref()) else {
        return;
    };
    let current = search.current();
    let visible = ui.clip_rect();
    for (position, placed) in placed {
        for (k, range) in search.matches_on(pages[*position]).iter().enumerate() {
            let color = if current == Some((*position, k)) {
                CURRENT
            } else {
                MATCH
            };
            for band in placed.text.band_iter(range) {
                let rect = placed.to_screen(band);
                if rect.intersects(visible) {
                    ui.painter().rect_filled(rect, CornerRadius::same(2), color);
                }
            }
        }
    }
}

/// Scrolls to the current match when the search asks for it, unless it is in view already.
/// `screen` are the pages on screen and `area` is the part of the view that shows them.
pub fn reveal(app: &mut App, ui: &Ui, pages: &[PageRef], screen: &[Rect], area: Rect) {
    let Some(search) = app.tab().and_then(|t| t.search.as_ref()).filter(|s| s.reveal) else {
        return;
    };
    let Some((position, k)) = search.current() else {
        return;
    };
    let Some(&page) = pages.get(position) else {
        return;
    };
    let (Some(&rect), Some(range)) = (screen.get(position), search.matches_on(page).get(k).cloned()) else {
        return;
    };
    // The page was read to find the match, but the text cache may have let it go since; then
    // this asks for it again, and the match is revealed once it is back.
    let Some(text) = app.page_text(page) else {
        return;
    };
    let placed = Placed::new(text, page, rect);
    if let Some(band) = placed.text.band_iter(&range).next() {
        let rect = placed.to_screen(band);
        if !area.shrink(EDGE).contains_rect(rect) {
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
    }
    if let Some(search) = app.tab_mut().and_then(|t| t.search.as_mut()) {
        search.reveal = false;
    }
}
