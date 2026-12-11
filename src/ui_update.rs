//! The notice that a newer Folio is available, in the bottom-right corner.

use crate::app::{Action, App, Notice};
use crate::settings::ToolbarAt;
use crate::theme::{self, Palette};
use crate::ui_dialogs::dialog_frame;
use crate::widgets::{Kind, button};
use eframe::egui::{self, Align, Align2, Layout, Margin, RichText, Ui, vec2};

/// What "Update now" is doing, which decides what the notice shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    Idle,
    /// The last try found another Folio window open.
    OtherWindows,
    Downloading,
    /// The setup is ready; Folio waits to close, and starts the setup when it does.
    Waiting,
}

pub fn update_notice(app: &mut App, ctx: &egui::Context, p: &Palette) {
    let Some(notice) = &app.updates.notice else { return };
    let progress = if app.updates.is_ready() {
        Progress::Waiting
    } else if app.updates.downloading() {
        Progress::Downloading
    } else if app.updates.other_windows {
        Progress::OtherWindows
    } else {
        Progress::Idle
    };
    let mut action = None;
    // Above the page number and zoom, which float in that corner when the toolbar is on the left.
    let lift = if app.settings.toolbar_at == ToolbarAt::Left {
        76.0
    } else {
        16.0
    };
    egui::Window::new("Update available")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -lift))
        .frame(dialog_frame(p).inner_margin(Margin::same(16)))
        .show(ctx, |ui| {
            ui.set_width(300.0);
            action = notice_body(ui, notice, progress, p);
        });
    app.actions.extend(action);
}

fn notice_body(ui: &mut Ui, notice: &Notice, progress: Progress, p: &Palette) -> Option<Action> {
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
    let mut action = ui.link(link).clicked().then_some(Action::OpenReleasePage);
    ui.add_space(4.0);
    let hint = match progress {
        Progress::Idle if can_install => Some("Update now closes Folio, installs the update, and opens Folio again."),
        Progress::OtherWindows => Some("Close your other Folio windows, then click Update now."),
        _ => None,
    };
    if let Some(hint) = hint {
        ui.label(RichText::new(hint).color(p.text_weak));
    }
    ui.add_space(12.0);
    match progress {
        Progress::Idle | Progress::OtherWindows => action = buttons(ui, can_install).or(action),
        Progress::Downloading => {
            working(ui, "Downloading the update…", p);
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Cancel download", Kind::Secondary).clicked() {
                    action = Some(Action::CancelUpdate);
                }
            });
        }
        Progress::Waiting => working(ui, "Waiting for Folio to close…", p),
    }
    action
}

/// A spinner and what is being waited for.
fn working(ui: &mut Ui, text: &str, p: &Palette) {
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().size(14.0));
        ui.label(RichText::new(text).color(p.text_weak));
    });
}

/// "Update now" (when a setup can install it) and "Not now".
fn buttons(ui: &mut Ui, can_install: bool) -> Option<Action> {
    let mut action = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if can_install && button(ui, "Update now", Kind::Primary).clicked() {
            action = Some(Action::UpdateNow);
        }
        if button(ui, "Not now", Kind::Secondary).clicked() {
            action = Some(Action::DismissUpdate);
        }
    });
    action
}
