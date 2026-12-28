//! What the buttons, menus and keys ask for.

use super::{MarkupTool, Zoom};
use crate::doc::Edit;
use crate::settings::{OpenZoom, TabsAt, ToolbarAt};
use std::path::PathBuf;

pub enum Action {
    OpenDialog,
    Open(Vec<PathBuf>),
    Save,
    SaveAs,
    CloseTab(u64),
    Activate(usize),
    CycleTab(isize),
    Edit(Edit),
    Undo,
    Redo,
    Drop {
        from: u64,
        pages: Vec<usize>,
        to: u64,
        at: usize,
    },
    CopyToNewTab,
    /// Insert a blank page after (`true`) or before the selected pages.
    InsertBlank(bool),
    /// Open the box for typing a page number.
    OpenGoTo,
    SetZoom(Zoom),
    ZoomBy(f32),
    SetTabsAt(TabsAt),
    SetToolbarAt(ToolbarAt),
    SetOpenZoom(OpenZoom),
    OpenSettings,
    CloseSettings,
    /// Copy the selected text; `true` joins lines that wrapped inside a paragraph.
    CopyText(bool),
    SelectAllText,
    ClearTextSelection,
    OpenSearch,
    CloseSearch,
    /// Go to the next (`true`) or the previous match.
    SearchGo(bool),
    /// Open the print dialog for the active tab.
    Print,
    CancelPrint,
    SetUpdateCheck(bool),
    /// Download the update, then close Folio and run the setup.
    UpdateNow,
    /// Stop the download that "Update now" started.
    CancelUpdate,
    DismissUpdate,
    /// Open the page of the newer release in the browser.
    OpenReleasePage,
    /// Go to the next (`true`) or the previous form field.
    NextField(bool),
    /// Open the Signatures window, to manage the signers kept on this PC.
    OpenSigners,
    /// Show or hide the Fill & Sign bar.
    ToggleFillSign,
    /// Put the signature or initials being placed on its page.
    PlaceMark,
    CancelPlacing,
    /// Show or hide the Mark up bar.
    ToggleMarkup,
    /// Highlight the selected text.
    HighlightText,
    /// Choose a tool of the Mark up bar, or put the chosen one away.
    ChooseMarkupTool(Option<MarkupTool>),
}
