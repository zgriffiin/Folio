//! The toolbar. On top (the default), it shares one row with the tabs when they are on top. On
//! the left, the editing tools stack in a narrow strip, the tabs on top get the row to
//! themselves, and the page number and zoom float over the pages (`ui_float::view_box`).

use crate::app::{Action, App, Tab, Zoom};
use crate::doc::Edit;
use crate::settings::{TabsAt, ToolbarAt};
use crate::theme::{Palette, icon};
use crate::widgets::{icon_button, icon_toggle, separator, toggle_button};
use crate::{ui_goto, ui_tabs};
use eframe::egui::{self, Align, Frame, Layout, Margin, RichText, Ui};

pub(crate) enum Item {
    Tool {
        icon: &'static str,
        label: String,
        enabled: bool,
        action: Action,
    },
    Text(String),
    Separator,
    /// The button that opens the "insert a blank page" menu.
    BlankPage {
        enabled: bool,
    },
    /// The button that shows the Fill & Sign bar; `open` while it is shown.
    FillSign {
        open: bool,
    },
    /// "Page N of M", which opens the box for typing a page number, and the longest such text
    /// for the document, which sets its width.
    Page(String, String),
    /// A spinner while Folio is opening, saving or changing something. Its place stays when it
    /// is not shown, so the tabs beside the toolbar never move.
    Busy(bool),
}

fn tool(icon: &'static str, label: impl Into<String>, enabled: bool, action: Action) -> Item {
    Item::Tool {
        icon,
        label: label.into(),
        enabled,
        action,
    }
}

/// Save, print, undo, redo, the tools that act on selected pages, and the Fill & Sign button.
/// `can_print` is false while a print job runs; `fill_sign` is true while the bar is open.
fn edit_tools(tab: &Tab, can_print: bool, fill_sign: bool) -> Vec<Item> {
    let selected = tab.selected();
    let has_selection = !selected.is_empty();
    // Buttons that act on selected pages say why they are unavailable.
    let page_tool = |icon, label: &str, action| {
        let label = if has_selection {
            label.to_string()
        } else {
            format!("{label}: select pages first")
        };
        tool(icon, label, has_selection, action)
    };
    let rotate = |turns| {
        Action::Edit(Edit::Rotate {
            pages: selected.clone(),
            turns,
        })
    };
    vec![
        tool(icon::SAVE, "Save (Ctrl+S). Save as: Ctrl+Shift+S", true, Action::Save),
        tool(icon::PRINT, "Print (Ctrl+P)", can_print, Action::Print),
        Item::Separator,
        tool(icon::UNDO, "Undo (Ctrl+Z)", tab.doc.can_undo(), Action::Undo),
        tool(icon::REDO, "Redo (Ctrl+Y)", tab.doc.can_redo(), Action::Redo),
        Item::Separator,
        page_tool(icon::ROTATE_LEFT, "Rotate left 90° (Ctrl+Shift+R)", rotate(-1)),
        page_tool(icon::ROTATE_RIGHT, "Rotate right 90° (Ctrl+R)", rotate(1)),
        page_tool(
            icon::DELETE,
            "Delete pages (Delete)",
            Action::Edit(Edit::Delete { pages: selected }),
        ),
        page_tool(
            icon::COPY,
            "Copy pages to a new document (Ctrl+N)",
            Action::CopyToNewTab,
        ),
        Item::BlankPage { enabled: has_selection },
        Item::Separator,
        Item::FillSign { open: fill_sign },
    ]
}

/// The spinner while busy, and "Page N of M".
pub(crate) fn page_items(app: &App, tab: &Tab) -> Vec<Item> {
    let n = tab.doc.len();
    vec![
        Item::Busy(app.is_busy()),
        Item::Page(
            format!("Page {} of {n}", (tab.current + 1).min(n)),
            format!("Page {n} of {n}"),
        ),
    ]
}

/// Zoom out, the zoom, zoom in, fit width and fit page.
pub(crate) fn zoom_items(tab: &Tab) -> Vec<Item> {
    let scale = tab.zoom.scale(tab.shown_scale);
    vec![
        tool(icon::ZOOM_OUT, "Zoom out (Ctrl+Minus)", true, Action::ZoomBy(0.8)),
        Item::Text(format!("{:.0}%", scale * 100.0)),
        tool(icon::ZOOM_IN, "Zoom in (Ctrl+Plus)", true, Action::ZoomBy(1.25)),
        tool(
            icon::FIT_WIDTH,
            "Fit width (Ctrl+0)",
            true,
            Action::SetZoom(Zoom::FitWidth),
        ),
        tool(
            icon::FIT_PAGE,
            "Fit page (Ctrl+9)",
            true,
            Action::SetZoom(Zoom::FitPage),
        ),
    ]
}

fn settings_tool() -> Item {
    tool(icon::SETTINGS, "Open settings", true, Action::OpenSettings)
}

/// The tools on the right of the toolbar on top.
fn view_tools(app: &App, tab: &Tab) -> Vec<Item> {
    let mut items = page_items(app, tab);
    items.push(Item::Separator);
    items.extend(zoom_items(tab));
    items.extend([Item::Separator, settings_tool()]);
    items
}

/// Draws `items` in the direction of `ui`'s layout.
pub(crate) fn draw(ui: &mut Ui, p: &Palette, items: impl Iterator<Item = Item>, actions: &mut Vec<Action>) {
    let vertical = !ui.layout().main_dir().is_horizontal();
    for item in items {
        match item {
            Item::Tool {
                icon,
                label,
                enabled,
                action,
            } => {
                if icon_button(ui, icon, &label, enabled).clicked() {
                    actions.push(action);
                }
            }
            Item::Text(text) => {
                ui.add_sized([48.0, 32.0], egui::Label::new(RichText::new(text).color(p.text_weak)));
            }
            Item::Separator => separator(ui, p),
            Item::BlankPage { enabled } => blank_page_menu(ui, enabled, actions),
            Item::FillSign { open } => {
                let clicked = if vertical {
                    icon_toggle(ui, icon::FILL_SIGN, "Fill & Sign", open).clicked()
                } else {
                    toggle_button(ui, "Fill & Sign", open).clicked()
                };
                if clicked {
                    actions.push(Action::ToggleFillSign);
                }
            }
            Item::Page(text, widest) => {
                if ui_goto::page_indicator(ui, p, &text, &widest) {
                    actions.push(Action::OpenGoTo);
                }
            }
            Item::Busy(busy) => {
                let size = egui::vec2(16.0, 16.0);
                if busy {
                    ui.add_sized(size, egui::Spinner::new().size(12.0));
                } else {
                    ui.allocate_space(size);
                }
            }
        }
    }
}

/// A button with a menu: insert a blank page before or after the selected page.
fn blank_page_menu(ui: &mut Ui, enabled: bool, actions: &mut Vec<Action>) {
    let label = if enabled {
        "Insert a blank page (Ctrl+B after, Ctrl+Shift+B before)"
    } else {
        "Insert a blank page: select a page first"
    };
    let button = icon_button(ui, icon::BLANK_PAGE, label, enabled);
    egui::Popup::menu(&button).show(|ui| {
        for (text, shortcut, after) in [
            ("Insert blank page before", "Ctrl+Shift+B", false),
            ("Insert blank page after", "Ctrl+B", true),
        ] {
            if ui.add(egui::Button::new(text).shortcut_text(shortcut)).clicked() {
                actions.push(Action::InsertBlank(after));
            }
        }
    });
}

fn bar_frame(p: &Palette) -> Frame {
    Frame::new()
        .fill(p.surface)
        .inner_margin(Margin::symmetric(8, 4))
        .stroke(egui::Stroke::new(1.0, p.border))
}

/// The row at the top of the window: the toolbar on top, the tabs on top, or both. None when
/// the toolbar is on the left and the tabs on the right.
pub fn header(app: &mut App, ui: &mut Ui, p: &Palette) {
    let Some(tab) = app.tab() else { return };
    let (tabs_at, toolbar_at) = (app.settings.tabs_at, app.settings.toolbar_at);
    if toolbar_at == ToolbarAt::Left {
        if tabs_at == TabsAt::Top {
            egui::Panel::top("header")
                .frame(bar_frame(p))
                .show(ui, |ui| ui.horizontal(|ui| ui_tabs::tab_strip(app, ui, p)));
        }
        return;
    }
    let (edit, view) = (edit_tools(tab, app.can_print(), app.signing.open), view_tools(app, tab));
    let mut actions = Vec::new();
    egui::Panel::top("header").frame(bar_frame(p)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        match tabs_at {
            // Tools on the right; the tabs share what is left.
            TabsAt::Top => {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    draw(ui, p, view.into_iter().rev(), &mut actions);
                    separator(ui, p);
                    draw(ui, p, edit.into_iter().rev(), &mut actions);
                    separator(ui, p);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui_tabs::tab_strip(app, ui, p);
                    });
                });
            }
            TabsAt::Right => {
                ui.horizontal(|ui| {
                    draw(ui, p, edit.into_iter(), &mut actions);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        draw(ui, p, view.into_iter().rev(), &mut actions);
                    });
                });
            }
        }
    });
    app.actions.extend(actions);
}

/// The toolbar on the left: the editing tools, then the settings. It scrolls in a window too
/// short for all of them.
pub fn left_strip(app: &mut App, ui: &mut Ui, p: &Palette) {
    let Some(tab) = app.tab() else { return };
    if app.settings.toolbar_at != ToolbarAt::Left {
        return;
    }
    let mut tools = edit_tools(tab, app.can_print(), app.signing.open);
    tools.extend([Item::Separator, settings_tool()]);
    let mut actions = Vec::new();
    egui::Panel::left("toolbar")
        .resizable(false)
        .exact_size(48.0)
        .frame(bar_frame(p).inner_margin(Margin::symmetric(8, 6)))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.with_layout(Layout::top_down(Align::Center), |ui| {
                        draw(ui, p, tools.into_iter(), &mut actions);
                    });
                });
        });
    app.actions.extend(actions);
}
