//! The window layout, keyboard shortcuts, and the eframe entry point.

use crate::app::{Action, App, Zoom, plural};
use crate::doc::Edit;
use crate::settings::TabsAt;
use crate::theme::{self, Palette, icon};
use crate::widgets::{self, Kind};
use crate::{ui_dialogs, ui_header, ui_tabs, ui_thumbs, ui_viewer};
use eframe::egui::{
    self, Align, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText, Ui, ViewportCommand,
};
use std::time::Duration;

impl eframe::App for App {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.textures.begin_frame();
        self.guard_close(ctx);
        let dropped: Vec<_> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.actions.push(Action::Open(dropped));
        }
        shortcuts(self, ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let p = theme::palette(ui);
        let ctx = ui.ctx().clone();
        ui_header::header(self, ui, &p);
        status_bar(self, ui, &p);
        if self.tabs.is_empty() {
            welcome(self, ui, &p);
        } else {
            if self.settings.tabs_at == TabsAt::Right {
                ui_tabs::tab_panel(self, ui, &p);
            }
            ui_thumbs::sidebar(self, ui, &p);
            ui_viewer::viewer(self, ui, &p);
        }
        ui_thumbs::drag_badge(&ctx, &p);
        ui_dialogs::close_dialog(self, &ctx, &p);
        ui_dialogs::quit_wait_dialog(self, &ctx, &p);
        ui_dialogs::file_hover_overlay(&ctx, &p);
        self.apply_actions(&ctx);
        self.poll(&ctx);
        let title = match self.tab() {
            Some(tab) => format!("{} – Folio", tab.name),
            None => "Folio".into(),
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title));
    }
}

const fn ctrl(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::COMMAND, key)
}

const fn ctrl_shift(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), key)
}

fn shortcuts(app: &mut App, ctx: &egui::Context) {
    if ctx.memory(|m| m.focused().is_some()) && ctx.egui_wants_keyboard_input() {
        return;
    }
    // A dialog is open: no key may change a document behind it.
    if app.closing.is_some() || app.waiting_to_quit() {
        return;
    }
    let selected = app.tab().map(crate::app::Tab::selected).unwrap_or_default();
    // Shortcuts with Shift come first, so Ctrl+Shift+S is not taken as Ctrl+S.
    // The window reports Ctrl+C and Ctrl+Insert as a copy event, not as keys.
    if ctx.input(|i| i.events.contains(&egui::Event::Copy)) {
        app.actions.push(Action::CopyText(true));
    }
    let bindings: [(KeyboardShortcut, Option<Action>); 19] = [
        (ctrl_shift(Key::S), Some(Action::SaveAs)),
        (ctrl_shift(Key::Z), Some(Action::Redo)),
        (ctrl_shift(Key::Tab), Some(Action::CycleTab(-1))),
        (
            ctrl_shift(Key::R),
            Some(Action::Edit(Edit::Rotate {
                pages: selected.clone(),
                turns: -1,
            })),
        ),
        (ctrl(Key::O), Some(Action::OpenDialog)),
        (ctrl(Key::S), Some(Action::Save)),
        (ctrl(Key::W), app.tab().map(|t| Action::CloseTab(t.id))),
        (ctrl(Key::Z), Some(Action::Undo)),
        (ctrl(Key::Y), Some(Action::Redo)),
        (ctrl(Key::Tab), Some(Action::CycleTab(1))),
        (
            ctrl(Key::R),
            Some(Action::Edit(Edit::Rotate {
                pages: selected.clone(),
                turns: 1,
            })),
        ),
        (ctrl(Key::Plus), Some(Action::ZoomBy(1.25))),
        (ctrl(Key::Equals), Some(Action::ZoomBy(1.25))),
        (ctrl(Key::Minus), Some(Action::ZoomBy(0.8))),
        (ctrl(Key::Num0), Some(Action::SetZoom(Zoom::FitWidth))),
        (ctrl(Key::N), Some(Action::CopyToNewTab)),
        (ctrl(Key::A), Some(Action::SelectAllText)),
        // Escape closes an open menu first; egui's menus need to see the key for that.
        (
            KeyboardShortcut::new(Modifiers::NONE, Key::Escape),
            (!egui::Popup::is_any_open(ctx)).then_some(Action::ClearTextSelection),
        ),
        (
            KeyboardShortcut::new(Modifiers::NONE, Key::Delete),
            Some(Action::Edit(Edit::Delete { pages: selected })),
        ),
    ];
    // A shortcut with nothing to do leaves its key for the rest of the window.
    for (shortcut, action) in bindings {
        if let Some(action) = action
            && ctx.input_mut(|i| i.consume_shortcut(&shortcut))
        {
            app.actions.push(action);
        }
    }
}

/// Shown in the status bar while no pages are selected.
const HINT: &str = "Click a thumbnail to select a page; Ctrl+click or Shift+click to select more. \
    Drag thumbnails to reorder pages, or onto another tab to copy them there.";

fn status_bar(app: &mut App, ui: &mut Ui, p: &Palette) {
    if app
        .status
        .as_ref()
        .is_some_and(|s| !s.error && s.at.elapsed() > Duration::from_secs(6))
    {
        app.status = None;
    }
    egui::Panel::bottom("status")
        .frame(
            Frame::new()
                .fill(p.surface)
                .inner_margin(Margin::symmetric(14, 5))
                .stroke(egui::Stroke::new(1.0, p.border)),
        )
        .show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(tab) = app.tab() {
                    let n = tab.doc.len();
                    let mut text = format!("Page {} of {n}", (tab.current + 1).min(n));
                    let s = tab.selection.len();
                    if s > 0 {
                        text += &format!("  ·  {s} page{} selected", plural(s));
                    }
                    ui.label(RichText::new(text).size(12.0).color(p.text_weak));
                }
                if app.is_busy() {
                    ui.add(egui::Spinner::new().size(12.0));
                }
                let (text, color) = match (&app.status, app.tab()) {
                    (Some(s), _) => (s.text.as_str(), if s.error { p.danger } else { p.text }),
                    (None, Some(tab)) if tab.selection.is_empty() => (HINT, p.text_weak),
                    _ => ("", p.text),
                };
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).truncate());
                });
            });
        });
    if app.status.is_some() {
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }
}

fn welcome(app: &mut App, ui: &mut Ui, p: &Palette) {
    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::canvas(p)))
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.3).max(24.0));
                ui.label(
                    RichText::new(icon::DOCUMENT)
                        .font(theme::icons(48.0))
                        .color(p.text_weak),
                );
                ui.add_space(12.0);
                ui.label(
                    RichText::new("Open a PDF to get started")
                        .font(theme::bold(20.0))
                        .color(p.text),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "View PDFs and reorganize their pages: reorder, rotate, delete, and copy pages between files.",
                    )
                    .color(p.text_weak),
                );
                ui.label(
                    RichText::new("Each file opens in its own tab. You can also drag PDF files onto this window.")
                        .color(p.text_weak),
                );
                ui.add_space(16.0);
                if widgets::button(ui, "Open PDF…", Kind::Primary)
                    .on_hover_text("Ctrl+O")
                    .clicked()
                {
                    app.actions.push(Action::OpenDialog);
                }
            });
        });
}
