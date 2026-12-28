//! The Mark up bar under the header: the tools, and what to do with the chosen one.

use crate::app::{Action, App, MarkupTool};
use crate::theme::{Palette, icon};
use crate::widgets::{icon_button, toggle_button};
use eframe::egui::{self, Frame, Margin, RichText, Stroke, Ui};

pub fn bar(app: &mut App, ui: &mut Ui, p: &Palette) {
    if !app.marking.open || app.tab().is_none() {
        return;
    }
    let chosen = app.marking.tool;
    let mut action = None;
    egui::Panel::top("markup")
        .frame(
            Frame::new()
                .fill(p.surface)
                .inner_margin(Margin::symmetric(8, 3))
                .stroke(Stroke::new(1.0, p.border)),
        )
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let tools = [
                    ("Highlight", MarkupTool::Highlight),
                    ("Note", MarkupTool::Note),
                    ("Draw", MarkupTool::Draw),
                ];
                for (label, tool) in tools {
                    let on = chosen == Some(tool);
                    if toggle_button(ui, label, on).clicked() {
                        action = Some(Action::ChooseMarkupTool((!on).then_some(tool)));
                    }
                }
                ui.add_space(8.0);
                ui.label(RichText::new(hint(chosen)).color(p.text_weak));
                if icon_button(ui, icon::CLOSE, "Close Mark up", true).clicked() {
                    action = Some(Action::ToggleMarkup);
                }
            });
        });
    app.actions.extend(action);
}

fn hint(tool: Option<MarkupTool>) -> &'static str {
    match tool {
        Some(MarkupTool::Highlight) => "Drag over the text to highlight.",
        Some(MarkupTool::Note) => "Click where the note goes.",
        Some(MarkupTool::Draw) => "Draw on the page. Undo (Ctrl+Z) takes back the last line.",
        None => "Click a highlight, note or drawing on the page to comment on it or delete it.",
    }
}
