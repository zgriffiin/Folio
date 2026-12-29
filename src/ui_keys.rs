//! Keyboard shortcuts.

use crate::app::{Action, App, Zoom};
use crate::doc::Edit;
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};

type Binding = (KeyboardShortcut, Option<Action>);

const fn ctrl(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::COMMAND, key)
}

const fn ctrl_shift(key: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), key)
}

pub fn shortcuts(app: &mut App, ctx: &egui::Context) {
    if ctx.memory(|m| m.focused().is_some()) && ctx.egui_wants_keyboard_input() {
        return;
    }
    // A dialog is open: no key may change a document behind it.
    if app.dialog_open() {
        return;
    }
    // A signature or initials is being placed: Enter places it, Escape drops it, and no other
    // key acts on the pages meanwhile.
    if app.placing_open() {
        placing_keys(app, ctx);
        return;
    }
    // The comment box is open and one of its buttons has the keyboard: Delete is not for pages.
    if app.comment_open() {
        return;
    }
    let selected = app.tab().map(crate::app::Tab::selected).unwrap_or_default();
    // The window reports Ctrl+C and Ctrl+Insert as a copy event, not as keys.
    if ctx.input(|i| i.events.contains(&egui::Event::Copy)) {
        app.actions.push(Action::CopyText(true));
    }
    // Shortcuts with Shift come first, so Ctrl+Shift+S is not taken as Ctrl+S.
    let bindings = with_shift(&selected)
        .into_iter()
        .chain(without_shift(app, ctx, selected));
    // A shortcut with nothing to do leaves its key for the rest of the window.
    for (shortcut, action) in bindings {
        if let Some(action) = action
            && ctx.input_mut(|i| i.consume_shortcut(&shortcut))
        {
            app.actions.push(action);
        }
    }
}

fn placing_keys(app: &mut App, ctx: &egui::Context) {
    for (key, action) in [(Key::Enter, Action::PlaceMark), (Key::Escape, Action::CancelPlacing)] {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
            app.actions.push(action);
        }
    }
}

fn with_shift(selected: &[usize]) -> [Binding; 5] {
    [
        (ctrl_shift(Key::S), Some(Action::SaveAs)),
        (ctrl_shift(Key::Z), Some(Action::Redo)),
        (ctrl_shift(Key::Tab), Some(Action::CycleTab(-1))),
        (ctrl_shift(Key::B), Some(Action::InsertBlank(false))),
        (
            ctrl_shift(Key::R),
            Some(Action::Edit(Edit::Rotate {
                pages: selected.to_vec(),
                turns: -1,
            })),
        ),
    ]
}

fn without_shift(app: &App, ctx: &egui::Context, selected: Vec<usize>) -> [Binding; 20] {
    // Escape puts a markup tool away first, then closes the search box, and then clears the
    // selected text.
    let escape = if app.marking.tool.is_some() {
        Action::ChooseMarkupTool(None)
    } else if app.tab().is_some_and(|t| t.search.is_some()) {
        Action::CloseSearch
    } else {
        Action::ClearTextSelection
    };
    let rotate = Action::Edit(Edit::Rotate {
        pages: selected.clone(),
        turns: 1,
    });
    [
        (ctrl(Key::O), Some(Action::OpenDialog)),
        (ctrl(Key::S), Some(Action::Save)),
        (ctrl(Key::P), app.can_print().then_some(Action::Print)),
        (ctrl(Key::W), app.tab().map(|t| Action::CloseTab(t.id))),
        (ctrl(Key::Z), Some(Action::Undo)),
        (ctrl(Key::Y), Some(Action::Redo)),
        (ctrl(Key::Tab), Some(Action::CycleTab(1))),
        (ctrl(Key::B), Some(Action::InsertBlank(true))),
        (ctrl(Key::R), Some(rotate)),
        (ctrl(Key::Plus), Some(Action::ZoomBy(1.25))),
        (ctrl(Key::Equals), Some(Action::ZoomBy(1.25))),
        (ctrl(Key::Minus), Some(Action::ZoomBy(0.8))),
        (ctrl(Key::Num0), Some(Action::SetZoom(Zoom::FitWidth))),
        (ctrl(Key::Num9), Some(Action::SetZoom(Zoom::FitPage))),
        (ctrl(Key::G), Some(Action::OpenGoTo)),
        (ctrl(Key::N), Some(Action::CopyToNewTab)),
        (ctrl(Key::A), Some(Action::SelectAllText)),
        (ctrl(Key::F), Some(Action::OpenSearch)),
        // Escape closes an open menu first; egui's menus need to see the key for that. The editor
        // and the list of choices of a form field need it too, to cancel.
        (
            KeyboardShortcut::new(Modifiers::NONE, Key::Escape),
            (!egui::Popup::is_any_open(ctx) && !app.form_open()).then_some(escape),
        ),
        (
            KeyboardShortcut::new(Modifiers::NONE, Key::Delete),
            Some(Action::Edit(Edit::Delete { pages: selected })),
        ),
    ]
}
