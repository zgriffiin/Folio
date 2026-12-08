//! Selecting text in the page view: pressing and dragging, double and triple clicks, the
//! highlight, the text cursor, and the right-click menu.

use crate::app::{Action, App};
use crate::doc::PageRef;
use crate::text::turn::{turn_rect, turned_size, unturn};
use crate::text::{PageText, TextPos, TextSelection, Unit};
use crate::theme::Palette;
use eframe::egui::{self, CornerRadius, CursorIcon, Pos2, Rect, Response, Sense, Ui, Vec2, WidgetInfo, vec2};
use std::sync::Arc;

/// Presses this close together in time and place make a double or triple click.
const MULTI_CLICK_SECONDS: f64 = 0.5;
const MULTI_CLICK_DISTANCE: f32 = 6.0;
/// Dragging this close to the top or bottom of the view scrolls it.
const SCROLL_EDGE: f32 = 32.0;

/// Where the text of a page is on screen.
struct Placed {
    text: Arc<PageText>,
    /// The page on screen.
    rect: Rect,
    /// Quarter turns from the upright text to the page as shown.
    turns: u8,
}

impl Placed {
    fn new(text: Arc<PageText>, page: PageRef, rect: Rect) -> Self {
        let turns = (text.turns + page.turns) % 4;
        Self { text, rect, turns }
    }

    /// Screen points per text point.
    fn scale(&self) -> Vec2 {
        self.rect.size() / turned_size(self.text.size, self.turns)
    }

    fn to_text(&self, p: Pos2) -> Pos2 {
        unturn(
            ((p - self.rect.min) / self.scale()).to_pos2(),
            self.text.size,
            self.turns,
        )
    }

    fn to_screen(&self, r: Rect) -> Rect {
        let r = turn_rect(r, self.text.size, self.turns);
        let scale = self.scale();
        Rect::from_min_max(
            self.rect.min + r.min.to_vec2() * scale,
            self.rect.min + r.max.to_vec2() * scale,
        )
    }
}

/// A pointer position resolved to a page.
struct Hit {
    page: usize,
    placed: Option<Placed>,
    /// Below the middle of the page; used while its text is still being read.
    low: bool,
}

impl Hit {
    /// The caret range a press selects for `unit`: a caret, word, or paragraph.
    fn unit(&self, pos: Pos2, unit: Unit) -> (TextPos, TextPos) {
        let range = match &self.placed {
            Some(placed) => placed.text.unit_at(placed.to_text(pos), unit),
            None if self.low => usize::MAX..usize::MAX,
            None => 0..0,
        };
        let at = |caret| TextPos { page: self.page, caret };
        (at(range.start), at(range.end))
    }
}

/// The text layer over the pages in view. `rects` are the pages in content coordinates.
pub fn text_layer(app: &mut App, ui: &mut Ui, rects: &[Rect], origin: Vec2, viewport: Rect, p: &Palette) {
    let Some(pages) = app.tab().map(|t| t.doc.pages().to_vec()) else {
        return;
    };
    let screen: Vec<Rect> = rects.iter().map(|r| r.translate(origin)).collect();
    let area = viewport.translate(origin);
    let resp = ui.interact(area, ui.scope_id().with("text-layer"), Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Document, true, "Page text"));
    // Pages in view have their text read ahead, so a press finds it ready. The worker reads
    // text only when no page is waiting to be drawn.
    let placed: Vec<(usize, Placed)> = (0..rects.len())
        .filter(|&i| rects[i].intersects(viewport))
        .filter_map(|i| Some((i, Placed::new(app.page_text(pages[i])?, pages[i], screen[i]))))
        .collect();
    pointer(app, ui, &resp, &pages, &screen, area);
    paint(app, ui, &placed, p);
    let over_text = resp.hover_pos().is_some_and(|pos| {
        placed
            .iter()
            .any(|(_, pl)| pl.rect.contains(pos) && pl.text.is_over_text(pl.to_text(pos)))
    });
    if over_text || app.selecting_text {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
    }
    menu(app, &resp);
}

fn pointer(app: &mut App, ui: &Ui, resp: &Response, pages: &[PageRef], screen: &[Rect], area: Rect) {
    let (pressed, down, origin, latest, time, shift) = ui.input(|i| {
        let p = &i.pointer;
        (
            p.primary_pressed(),
            p.primary_down(),
            p.press_origin(),
            p.latest_pos(),
            i.time,
            i.modifiers.shift,
        )
    });
    if pressed
        && resp.hovered()
        && let Some(pos) = origin
    {
        press(app, pages, screen, pos, time, shift);
    } else if app.selecting_text
        && down
        && let Some(pos) = latest
    {
        extend(app, pages, screen, pos);
        autoscroll(ui, area, pos);
    }
    if !down {
        app.selecting_text = false;
    }
}

/// Counts presses in the same place in quick succession: 1, 2, 3, then 1 again.
fn click_count(app: &mut App, pos: Pos2, time: f64) -> u8 {
    let count = match app.last_press {
        Some((at, place, n)) if time - at < MULTI_CLICK_SECONDS && place.distance(pos) < MULTI_CLICK_DISTANCE => {
            n % 3 + 1
        }
        _ => 1,
    };
    app.last_press = Some((time, pos, count));
    count
}

fn press(app: &mut App, pages: &[PageRef], screen: &[Rect], pos: Pos2, time: f64, shift: bool) {
    let count = click_count(app, pos, time);
    let Some(hit) = hit(app, pages, screen, pos) else {
        return;
    };
    let Some(tab) = app.tab_mut() else { return };
    match tab.text_selection.as_mut() {
        Some(selection) if shift => selection.extend_to(hit.unit(pos, selection.unit)),
        _ => {
            let unit = match count {
                1 => Unit::Char,
                2 => Unit::Word,
                _ => Unit::Paragraph,
            };
            tab.text_selection = Some(TextSelection::new(unit, hit.unit(pos, unit)));
        }
    }
    app.selecting_text = true;
}

fn extend(app: &mut App, pages: &[PageRef], screen: &[Rect], pos: Pos2) {
    let Some(hit) = hit(app, pages, screen, pos) else {
        return;
    };
    if let Some(selection) = app.tab_mut().and_then(|t| t.text_selection.as_mut()) {
        selection.extend_to(hit.unit(pos, selection.unit));
    }
}

/// The page nearest to `pos`: the one level with it, or else the closest above or below.
fn hit(app: &mut App, pages: &[PageRef], screen: &[Rect], pos: Pos2) -> Option<Hit> {
    let distance = |r: &Rect| (r.top() - pos.y).max(pos.y - r.bottom()).max(0.0);
    let page = (0..screen.len()).min_by(|&a, &b| distance(&screen[a]).total_cmp(&distance(&screen[b])))?;
    let rect = screen[page];
    let placed = app
        .page_text(pages[page])
        .map(|text| Placed::new(text, pages[page], rect));
    Some(Hit {
        page,
        placed,
        low: pos.y > rect.center().y,
    })
}

/// Scrolls while the pointer drags near the top or bottom edge of the view.
fn autoscroll(ui: &Ui, area: Rect, pos: Pos2) {
    let speed = if pos.y < area.top() + SCROLL_EDGE {
        14.0
    } else if pos.y > area.bottom() - SCROLL_EDGE {
        -14.0
    } else {
        return;
    };
    ui.scroll_with_delta(vec2(0.0, speed));
    ui.ctx().request_repaint();
}

fn paint(app: &App, ui: &Ui, placed: &[(usize, Placed)], p: &Palette) {
    let Some(selection) = app.tab().and_then(|t| t.text_selection.as_ref()) else {
        return;
    };
    let color = p.accent.gamma_multiply(0.32);
    for (page, placed) in placed {
        let Some(range) = selection.on_page(*page, placed.text.chars.len()) else {
            continue;
        };
        for band in placed.text.bands(&range) {
            ui.painter()
                .rect_filled(placed.to_screen(band), CornerRadius::same(2), color);
        }
    }
}

fn menu(app: &mut App, resp: &Response) {
    let has_text = app
        .tab()
        .and_then(|t| t.text_selection.as_ref())
        .is_some_and(|s| !s.is_empty());
    let mut chosen = None;
    resp.context_menu(|ui| {
        let items = [
            ("Copy (Ctrl+C)", has_text, Action::CopyText(true)),
            ("Copy with original line breaks", has_text, Action::CopyText(false)),
            ("Select all text (Ctrl+A)", true, Action::SelectAllText),
        ];
        for (label, enabled, action) in items {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                chosen = Some(action);
                ui.close();
            }
        }
    });
    app.actions.extend(chosen);
}
