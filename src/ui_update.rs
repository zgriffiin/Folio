//! The notice that a newer Folio is available, in the bottom-right corner above the status bar.

use crate::app::{Action, App};
use crate::theme::{self, Palette};
use crate::ui_dialogs::dialog_frame;
use crate::widgets::{Kind, button};
use eframe::egui::{self, Align, Align2, Layout, Margin, RichText, vec2};

pub fn update_notice(app: &mut App, ctx: &egui::Context, p: &Palette) {
    let Some(notice) = &app.updates.notice else { return };
    let busy = app.updates.busy();
    let mut action = None;
    egui::Window::new("Update available")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -44.0))
        .frame(dialog_frame(p).inner_margin(Margin::same(16)))
        .show(ctx, |ui| {
            ui.set_width(300.0);
            ui.label(
                RichText::new(notice.heading.as_str())
                    .font(theme::bold(15.0))
                    .color(p.text),
            );
            ui.add_space(4.0);
            let can_install = notice.found.setup.is_some();
            let link = if can_install {
                "What's new"
            } else {
                "Download it from the release page"
            };
            if ui.link(link).clicked() {
                action = Some(Action::OpenReleasePage);
            }
            if can_install && !busy {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Update now closes Folio, installs the update, and opens Folio again.")
                        .color(p.text_weak),
                );
            }
            ui.add_space(12.0);
            if busy {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(RichText::new("Downloading the update…").color(p.text_weak));
                });
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if notice.found.setup.is_some() && button(ui, "Update now", Kind::Primary).clicked() {
                    action = Some(Action::UpdateNow);
                }
                if button(ui, "Not now", Kind::Secondary).clicked() {
                    action = Some(Action::DismissUpdate);
                }
            });
        });
    app.actions.extend(action);
}
