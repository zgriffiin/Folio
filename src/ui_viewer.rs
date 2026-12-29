//! The page viewer: a continuous, zoomable column of pages.

use crate::app::{Action, App, LastView, Pin, Tab, Zoom};
use crate::textures::{Priority, widest_render};
use crate::theme::{self, Palette};
use crate::widgets;
use eframe::egui::{self, Color32, CornerRadius, Frame, Pos2, Rect, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};

const MARGIN: f32 = 24.0;
const GAP: f32 = 16.0;
/// Screen points per PDF point at 100% zoom (96 DPI screen, 72 points per inch).
const POINTS_PER_PDF_POINT: f32 = 96.0 / 72.0;
/// Renders are sized in steps, so small size changes reuse the same render.
const RENDER_STEP: u32 = 64;
/// The widest render; larger zooms scale this image up.
const MAX_RENDER_WIDTH: u32 = 3200;

pub fn viewer(app: &mut App, ui: &mut Ui, p: &Palette) {
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::canvas(p)))
        .show(ui, |ui| {
            pages(app, ui, p);
            crate::ui_search::search_box(app, ui, p);
            crate::ui_messages::note(app, ui.ctx(), ui.max_rect(), p);
        });
}

/// Page rectangles in content coordinates, and the content size.
fn layout(app: &App, scale: f32, view_width: f32) -> (Vec<Rect>, egui::Vec2) {
    let Some(tab) = app.tab() else {
        return (Vec::new(), egui::Vec2::ZERO);
    };
    let sizes: Vec<_> = tab.doc.pages().iter().map(|&page| app.page_size(page)).collect();
    let widest = sizes.iter().map(|s| s.width * scale).fold(0.0, f32::max);
    let content_width = (widest + 2.0 * MARGIN).max(view_width);
    let mut y = MARGIN;
    let rects = sizes
        .iter()
        .map(|s| {
            let (w, h) = (s.width * scale, s.height * scale);
            let rect = Rect::from_min_size(pos2((content_width - w) / 2.0, y), vec2(w, h));
            y += h + GAP;
            rect
        })
        .collect();
    (rects, vec2(content_width, y - GAP + MARGIN))
}

/// The scale at which the pages fill the view's width, or, for `whole_page`, at which the
/// largest page also fits the view's height. It depends on every page, not the current one, so
/// scrolling past a page of another size never changes the zoom.
fn fit_scale(app: &App, view: egui::Vec2, whole_page: bool) -> f32 {
    let Some(tab) = app.tab() else { return 1.0 };
    let (mut widest, mut tallest) = (1.0f32, 1.0f32);
    for &page in tab.doc.pages() {
        let size = app.page_size(page);
        widest = widest.max(size.width);
        tallest = tallest.max(size.height);
    }
    let by_width = (view.x - 2.0 * MARGIN) / widest;
    let fitted = if whole_page {
        by_width.min((view.y - 2.0 * MARGIN) / tallest)
    } else {
        by_width
    };
    // Low enough that the tallest PDF page (14,400 points) fits the smallest window; the floor
    // only keeps the scale positive when the view is narrower than its margins.
    fitted.max(0.01)
}

fn pages(app: &mut App, ui: &mut Ui, p: &Palette) {
    let view = ui.available_size();
    let view_width = view.x;
    let Some(tab) = app.tab() else { return };
    let (tab_id, zoom) = (tab.id, tab.zoom);
    let scale = match zoom {
        Zoom::FitWidth => fit_scale(app, view, false),
        Zoom::FitPage => fit_scale(app, view, true),
        Zoom::Scale(s) => s * POINTS_PER_PDF_POINT,
    };
    let jumped = tab.scroll_to.filter(|&i| i < tab.doc.len());
    let fitted = matches!(zoom, Zoom::FitWidth | Zoom::FitPage);
    let (rects, content) = layout(app, scale, view_width);
    let mut area = egui::ScrollArea::both().id_salt(("viewer", tab_id)).auto_shrink(false);
    let kept = kept_offset(app, &rects, scale, view, fitted);
    // Offsets inside the content, so no frame is drawn past its end.
    let max = (content - view).max(Vec2::ZERO);
    if let Some(index) = jumped {
        area = area.vertical_scroll_offset((rects[index].top() - MARGIN).clamp(0.0, max.y));
    } else if let Some((offset, _)) = kept {
        area = area.scroll_offset(offset.clamp(Vec2::ZERO, max));
    }
    // No springing back past the ends: egui measures the overscroll against last frame's
    // content, so after a zoom or a jump to the end the spring would carry the view to other
    // pages. An offset past the end is cut back at once instead.
    ui.spacing_mut().scroll.kinetic.rubber_band = false;
    let pin = jumped.or(kept.and_then(|(_, page)| page));
    let ppp = ui.ctx().pixels_per_point();
    let output = area.show_viewport(ui, |ui, viewport| {
        ui.set_min_size(content);
        let origin = ui.min_rect().min.to_vec2();
        draw_pages(app, ui, &rects, viewport, origin, ppp);
        crate::ui_text::text_layer(app, ui, &rects, origin, viewport, p);
        crate::ui_markup::markup_layer(app, ui, &rects, origin, viewport, p);
        crate::ui_form::form_layer(app, ui, &rects, origin, viewport, p);
        crate::ui_sign::sign_layer(app, ui, &rects, origin, viewport, p);
        crate::ui_markup::tool_layer(app, ui, &rects, origin, viewport, p);
        current_page(&rects, viewport, content.y)
    });
    // Where the view is: an offset past the end of the content is pulled back to it.
    let offset = output.state.clamped_offset();
    if let Some(tab) = app.tab_mut() {
        tab.scroll_to = None;
        let now = (offset.y, scale, content.y);
        tab.current = shown_page(&mut tab.pinned, pin, now, output.inner);
        tab.shown_scale = scale / POINTS_PER_PDF_POINT;
        tab.last_view = Some(LastView {
            offset,
            scale,
            width: view_width,
        });
    }
    zoom_with_wheel(app, ui, output.inner_rect);
}

/// Whether the pages are shown at another scale than last frame.
fn scale_changed(tab: &Tab, scale: f32) -> bool {
    tab.last_view.is_some_and(|last| (last.scale - scale).abs() > 1e-4)
}

/// After a change of scale: the scroll offset that keeps a spot of a page at the same place in
/// the view (#47), and the page to keep as the current one.
/// - A zoom with the mouse wheel keeps the spot under the pointer.
/// - A resize at a fit zoom (`fitted`) keeps what is at the top of the view, so a page shown from
///   its top still is, and a reader halfway down a page stays there. While the view is still
///   where it was sent to a page ("Go to page", choosing the zoom), it puts that page where it
///   was sent to instead, so the page stays in view and current.
/// - A zoom with the keys or buttons keeps a spot on the current page, as near as it gets to a
///   third of the way down the view, where `current_page` looks; that page stays current even
///   where `current_page` would now find another, such as at the end of the document.
fn kept_offset(app: &mut App, rects: &[Rect], scale: f32, view: Vec2, fitted: bool) -> Option<(Vec2, Option<usize>)> {
    let tab = app.tab_mut()?;
    let (pointer, current, sent) = (tab.zoom_focus.take(), tab.current, tab.pinned.is_some());
    let last = tab.last_view.filter(|_| scale_changed(tab, scale))?;
    let (before, _) = layout(app, last.scale, last.width);
    let top = fitted && !sent;
    let focus = pointer.unwrap_or(vec2(view.x / 2.0, if top { 0.0 } else { view.y / 3.0 }));
    let mut spot = last.offset + focus;
    let (index, keep) = if pointer.is_some() || top {
        (page_at(&before, spot.y)?, None)
    } else {
        let page = before.get(current)?;
        spot.y = spot.y.clamp(page.top(), page.bottom());
        (current, Some(current))
    };
    let (from, to) = (before[index], *rects.get(index)?);
    if from.width() <= 0.0 || from.height() <= 0.0 {
        return None;
    }
    let fraction = (spot - from.min.to_vec2()) / from.size();
    let mut offset = to.min.to_vec2() + fraction * to.size() - (spot - last.offset);
    if fitted && keep.is_some() {
        // Where "Go to page" puts the page: its top at the margin, or as near as the end allows.
        offset.y = to.top() - MARGIN;
    }
    Some((offset, keep))
}

/// The page at height `y` of the content, or the last page below them all.
fn page_at(rects: &[Rect], y: f32) -> Option<usize> {
    rects
        .iter()
        .position(|r| r.bottom() + GAP >= y)
        .or(rects.len().checked_sub(1))
}

fn draw_pages(app: &mut App, ui: &Ui, rects: &[Rect], viewport: Rect, origin: egui::Vec2, ppp: f32) {
    let Some(pages) = app.tab().map(|t| t.doc.pages().to_vec()) else {
        return;
    };
    let dark = ui.visuals().dark_mode;
    let max_side = ui.input(|i| i.max_texture_side);
    let visible: Vec<usize> = (0..rects.len()).filter(|&i| rects[i].intersects(viewport)).collect();
    for &i in &visible {
        let rect = rects[i].translate(origin);
        let node = ui.interact(rect, ui.scope_id().with(("shown-page", i)), Sense::hover());
        node.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, format!("Viewer page {}", i + 1)));
        widgets::page_shadow(ui, rect, dark);
        let px = render_width(rect.size(), ppp, max_side);
        let painter = ui.painter();
        match app.textures.get(pages[i], px, Priority::Viewer) {
            Some(texture) => {
                let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                painter.image(texture.id(), rect, uv, Color32::WHITE);
            }
            None => {
                painter.rect_filled(rect, CornerRadius::ZERO, Color32::WHITE);
            }
        }
    }
    // Render the pages just outside the view next, so scrolling shows them at once.
    let around = visible
        .first()
        .and_then(|f| f.checked_sub(1))
        .into_iter()
        .chain(visible.last().map(|l| l + 1));
    for i in around.filter(|&i| i < rects.len()) {
        app.textures
            .prefetch(pages[i], render_width(rects[i].size(), ppp, max_side));
    }
}

/// The pixel width to render a page shown at `size`. Both sides of the render must fit in one
/// GPU texture (`max_side`), so very large zooms scale up a smaller render.
fn render_width(size: egui::Vec2, ppp: f32, max_side: usize) -> u32 {
    let limit = MAX_RENDER_WIDTH.min(widest_render(size, RENDER_STEP, max_side));
    // `limit` wins over the minimum width: a thin page must still fit.
    (((size.x * ppp) as u32).div_ceil(RENDER_STEP) * RENDER_STEP)
        .max(RENDER_STEP)
        .min(limit)
}

/// The current page: the one the view was sent to, while the view is still where it was sent
/// (same offset, scale and content height), else the page that `current_page` finds.
fn shown_page(pinned: &mut Option<Pin>, jumped: Option<usize>, now: (f32, f32, f32), found: usize) -> usize {
    let (offset, scale, content_height) = now;
    if let Some(page) = jumped {
        *pinned = Some(Pin {
            page,
            offset,
            scale,
            content_height,
        });
    }
    match *pinned {
        Some(pin)
            if (pin.offset - offset).abs() < 1.0
                && (pin.scale - scale).abs() < 1e-4
                && (pin.content_height - content_height).abs() < 1.0 =>
        {
            pin.page
        }
        _ => {
            *pinned = None;
            found
        }
    }
}

/// The page that covers the upper third of the view, or the last page when the view is
/// scrolled to the very end.
fn current_page(rects: &[Rect], viewport: Rect, content_height: f32) -> usize {
    if viewport.top() > 0.0 && viewport.bottom() >= content_height - 1.0 {
        return rects.len().saturating_sub(1);
    }
    let probe = viewport.top() + viewport.height() / 3.0;
    rects.iter().position(|r| r.bottom() + GAP >= probe).unwrap_or(0)
}

fn zoom_with_wheel(app: &mut App, ui: &Ui, area: Rect) {
    let hovered = ui.ctx().pointer_hover_pos().is_some_and(|p| area.contains(p));
    let factor = ui.input(|i| i.zoom_delta());
    if hovered && (factor - 1.0).abs() > f32::EPSILON {
        app.actions.push(Action::ZoomBy(factor));
        if let (Some(tab), Some(pointer)) = (app.tab_mut(), ui.ctx().pointer_hover_pos()) {
            tab.zoom_focus = Some(pointer - area.min);
        }
    }
}
