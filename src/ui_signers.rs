//! The Signatures window: the signers kept on this PC, each with a name, a signature and
//! initials, and the pad for drawing them.

use crate::app::App;
use crate::app::signers::{PEN, Pad, Part, SignerAction as Do, SignerBook};
use crate::signers::{Mark, Picture, Signer, Strokes};
use crate::theme::{self, Palette};
use crate::widgets::{Kind, button};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Key, Layout, Margin, Painter, Pos2, Rect, RichText, Role, Sense,
    Shape, Stroke, StrokeKind, TextEdit, Ui, Vec2, WidgetInfo, vec2,
};
use std::collections::HashMap;

const WIDTH: f32 = 620.0;
const PREVIEW: Vec2 = vec2(288.0, 72.0);
const PAD: Vec2 = vec2(480.0, 160.0);
/// Ink on the white previews and pad, in light and dark mode alike.
const INK: Color32 = Color32::from_rgb(25, 30, 45);

pub fn signers_window(app: &mut App, ctx: &egui::Context, p: &Palette) {
    if !app.signers.open {
        return;
    }
    let mut todo = Vec::new();
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        todo.push(if app.signers.pad.is_some() {
            Do::CancelPad
        } else {
            Do::Close
        });
    }
    egui::Window::new("Signatures")
        .collapsible(false)
        .resizable(false)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            contents(&mut app.signers, ui, p, &mut todo);
        });
    for action in todo {
        app.signer_action(action);
    }
}

fn contents(book: &mut SignerBook, ui: &mut Ui, p: &Palette, todo: &mut Vec<Do>) {
    let signer = book
        .pad
        .as_ref()
        .and_then(|pad| book.list.as_ref()?.list.get(pad.signer));
    let name = signer.map(|s| s.name.clone()).unwrap_or_default();
    if let Some(pad) = &mut book.pad {
        pad_view(ui, p, (pad, &name), todo);
        return;
    }
    let Some(signers) = &book.list else {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(14.0));
            ui.label(RichText::new("Loading signatures…").color(p.text));
        });
        return;
    };
    let empty = signers.list.is_empty();
    if empty {
        ui.label(RichText::new("No signers yet").font(theme::bold(15.0)).color(p.text));
        ui.label(RichText::new("Add a signer, then draw or upload their signature and initials.").color(p.text_weak));
    } else {
        egui::ScrollArea::vertical()
            .max_height(440.0)
            .auto_shrink([false, true])
            .show(ui, |ui| list(book, ui, p, todo));
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let kind = if empty { Kind::Primary } else { Kind::Secondary };
        if button(ui, "Add signer", kind).clicked() {
            todo.push(Do::Add);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, "Close", Kind::Secondary).clicked() {
                todo.push(Do::Close);
            }
        });
    });
}

fn list(book: &mut SignerBook, ui: &mut Ui, p: &Palette, todo: &mut Vec<Do>) {
    let SignerBook {
        list: Some(signers),
        textures,
        uploads,
        focus_new,
        asking,
        ..
    } = book
    else {
        return;
    };
    let (count, default) = (signers.list.len(), signers.default);
    for (i, signer) in signers.list.iter_mut().enumerate() {
        let focus = *focus_new && i + 1 == count;
        Frame::new()
            .fill(p.bg)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if *asking == Some(i) {
                    confirm_row(ui, &signer.name, i, todo);
                } else {
                    name_row(ui, signer, (i, i == default, focus), todo);
                }
                ui.add_space(8.0);
                ui.horizontal_top(|ui| {
                    for part in [Part::Signature, Part::Initials] {
                        let busy = uploads.iter().any(|u| (u.signer, u.part) == (i, part));
                        let texture = picture_texture(ui.ctx(), textures, signer, i, part);
                        mark_column(ui, p, (signer, i, part), (texture, busy), todo);
                    }
                });
            });
        ui.add_space(8.0);
    }
    *focus_new = false;
}

/// The question that comes before a signer is deleted, with its two answers.
fn confirm_row(ui: &mut Ui, name: &str, i: usize, todo: &mut Vec<Do>) {
    let who = if name.is_empty() { "this signer" } else { name };
    ui.horizontal(|ui| {
        ui.label(format!("Delete {who}? Their signature and initials will be gone."));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, "Delete", Kind::Primary).clicked() {
                todo.push(Do::Delete(i));
            }
            if button(ui, "Keep", Kind::Secondary).clicked() {
                todo.push(Do::Keep);
            }
        });
    });
}

/// The name box, the default choice and the delete button. `(index, is default, focus)`.
fn name_row(ui: &mut Ui, signer: &mut Signer, (i, default, focus): (usize, bool, bool), todo: &mut Vec<Do>) {
    ui.horizontal(|ui| {
        let name = ui.add(
            TextEdit::singleline(&mut signer.name)
                .hint_text("Name")
                .desired_width(260.0),
        );
        name.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Signer name"));
        if focus {
            name.request_focus();
        }
        if name.changed() {
            todo.push(Do::Renamed);
        }
        let radio = ui.radio(default, "Default");
        radio.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, default, "Default signer"));
        radio.clone().on_hover_text("Folio picks this signer first");
        if radio.clicked() && !default {
            todo.push(Do::SetDefault(i));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, "Delete signer", Kind::Secondary).clicked() {
                todo.push(Do::AskDelete(i));
            }
        });
    });
}

/// The texture of a signer's picture, made the first time it is shown.
fn picture_texture(
    ctx: &egui::Context,
    textures: &mut HashMap<(usize, Part), egui::TextureHandle>,
    signer: &Signer,
    i: usize,
    part: Part,
) -> Option<egui::TextureHandle> {
    let Some(Mark::Picture(picture)) = part.of(signer) else {
        return None;
    };
    let texture = textures.entry((i, part)).or_insert_with(|| load(ctx, picture));
    Some(texture.clone())
}

/// A texture of a picture mark, to draw it on screen.
pub(crate) fn load(ctx: &egui::Context, picture: &Picture) -> egui::TextureHandle {
    let size = [picture.width as usize, picture.height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &picture.rgba);
    ctx.load_texture("signer-picture", image, egui::TextureOptions::LINEAR)
}

/// A heading, the preview, and Draw, Upload picture and Remove for one part of a signer.
fn mark_column(
    ui: &mut Ui,
    p: &Palette,
    (signer, i, part): (&Signer, usize, Part),
    (texture, busy): (Option<egui::TextureHandle>, bool),
    todo: &mut Vec<Do>,
) {
    let mark = part.of(signer);
    let word = part.word();
    ui.vertical(|ui| {
        ui.set_width(PREVIEW.x);
        let heading = if part == Part::Signature {
            "Signature"
        } else {
            "Initials"
        };
        ui.label(RichText::new(heading).font(theme::bold(13.0)).color(p.text));
        let (rect, _) = ui.allocate_exact_size(PREVIEW, Sense::hover());
        preview(ui, p, rect, mark, texture.as_ref(), busy);
        ui.horizontal(|ui| {
            let named = |ui: &mut Ui, text: &str, name: String, enabled: bool| {
                let resp = ui.add_enabled_ui(enabled, |ui| button(ui, text, Kind::Secondary)).inner;
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &name));
                resp.clicked()
            };
            if named(ui, "Draw", format!("Draw {word}"), true) {
                todo.push(Do::Draw(i, part));
            }
            if named(ui, "Upload picture", format!("Upload {word} picture"), true) {
                todo.push(Do::Upload(i, part));
            }
            if named(ui, "Remove", format!("Remove {word}"), mark.is_some()) {
                todo.push(Do::Remove(i, part));
            }
        });
    });
}

/// A white card with the signature fitted in it, or a word saying there is none.
fn preview(
    ui: &mut Ui,
    p: &Palette,
    rect: Rect,
    mark: Option<&Mark>,
    texture: Option<&egui::TextureHandle>,
    busy: bool,
) {
    let painter = ui.painter().clone();
    painter.rect(
        rect,
        CornerRadius::same(6),
        Color32::WHITE,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    let inner = rect.shrink(8.0);
    match (mark, texture) {
        _ if busy => {
            let spinner = Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
            ui.put(spinner, egui::Spinner::new().size(16.0).color(INK));
        }
        (Some(Mark::Strokes(strokes)), _) => paint_strokes(&painter, fit(inner, strokes.aspect), strokes, INK),
        (Some(mark @ Mark::Picture(_)), Some(texture)) => {
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            painter.image(texture.id(), fit(inner, mark.aspect()), uv, Color32::WHITE);
        }
        _ => {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "None yet",
                egui::FontId::proportional(13.0),
                Color32::GRAY,
            );
        }
    }
}

/// The largest rectangle of `aspect` (width / height) centred in `space`.
fn fit(space: Rect, aspect: f32) -> Rect {
    let aspect = aspect.max(0.01);
    let size = if space.width() / space.height() > aspect {
        vec2(space.height() * aspect, space.height())
    } else {
        vec2(space.width(), space.width() / aspect)
    };
    Rect::from_center_size(space.center(), size)
}

/// The lines of a drawn mark, fitted to `rect`, in the color `ink`.
pub(crate) fn paint_strokes(painter: &Painter, rect: Rect, strokes: &Strokes, ink: Color32) {
    let width = (strokes.width * rect.height()).max(1.0);
    for line in &strokes.lines {
        let points: Vec<Pos2> = line
            .iter()
            .map(|p| rect.min + vec2(p[0] * rect.width(), p[1] * rect.height()))
            .collect();
        paint_line(painter, &points, width, ink);
    }
}

/// A line with a round pen: round ends and joins come from a dot at every point.
pub(crate) fn paint_line(painter: &Painter, points: &[Pos2], width: f32, ink: Color32) {
    if points.len() > 1 {
        painter.add(Shape::line(points.to_vec(), Stroke::new(width, ink)));
    }
    for &point in points {
        painter.circle_filled(point, width / 2.0, ink);
    }
}

fn pad_view(ui: &mut Ui, p: &Palette, (pad, name): (&mut Pad, &str), todo: &mut Vec<Do>) {
    let title = pad.title(name);
    ui.label(RichText::new(title).font(theme::bold(15.0)).color(p.text));
    ui.label(RichText::new("Use your mouse, trackpad or pen.").color(p.text_weak));
    ui.add_space(8.0);
    let (rect, resp) = ui.allocate_exact_size(PAD, Sense::drag());
    resp.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "Signature pad"));
    record(&resp, rect, pad);
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        CornerRadius::same(6),
        Color32::WHITE,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    let baseline = rect.top() + rect.height() * 0.72;
    let faint = Stroke::new(1.0, Color32::from_gray(215));
    painter.hline(rect.left() + 24.0..=rect.right() - 24.0, baseline, faint);
    for line in &pad.lines {
        let points: Vec<Pos2> = line.iter().map(|q| rect.min + vec2(q[0], q[1])).collect();
        paint_line(&painter, &points, PEN, INK);
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if button(ui, "Clear", Kind::Secondary).clicked() {
            pad.lines.clear();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ink = !pad.lines.is_empty();
            if ui
                .add_enabled_ui(ink, |ui| button(ui, "Use this", Kind::Primary))
                .inner
                .clicked()
            {
                todo.push(Do::UsePad);
            }
            if button(ui, "Cancel", Kind::Secondary).clicked() {
                todo.push(Do::CancelPad);
            }
        });
    });
}

/// Adds the pointer's path to the pad while it is pressed there: a press starts a new line.
fn record(resp: &egui::Response, rect: Rect, pad: &mut Pad) {
    let down = resp.is_pointer_button_down_on();
    let Some(pos) = resp.interact_pointer_pos().filter(|_| down) else {
        pad.drawing = false;
        return;
    };
    let pos = pos.clamp(rect.min, rect.max) - rect.min;
    let point = [pos.x, pos.y];
    if !pad.drawing {
        pad.drawing = true;
        pad.lines.push(vec![point]);
        return;
    }
    if let Some(line) = pad.lines.last_mut()
        && line
            .last()
            .is_none_or(|last| (last[0] - point[0]).hypot(last[1] - point[1]) >= 0.5)
    {
        line.push(point);
    }
}
