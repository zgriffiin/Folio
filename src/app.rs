//! App state and the actions the UI asks for. Drawing lives in the `ui_*` modules.

mod blank;
mod files;
mod form_edit;
mod forms;
mod goto;
pub(crate) mod mark_box;
pub(crate) mod messages;
mod opening;
mod park;
mod prefs;
mod print;
mod recent;
mod replies;
mod search;
mod settings_writer;
mod signed;
pub(crate) mod signers;
mod signers_io;
mod signing;
mod spots;
mod tabs;
mod text;
mod text_cache;
mod updates;

use crate::doc::{Document, Edit, PageRef, SourceId};
use crate::engine::PageSize;
use crate::settings::{self, OpenZoom, Settings, TabsAt, ToolbarAt};
use crate::textures::Textures;
use crate::theme;
use crate::update::{GitHub, Offline, Updater};
use crate::worker::Worker;
use eframe::egui;
pub use form_edit::Editing;
pub use goto::GoTo;
pub use print::Printing;
pub use search::{PAGES_PER_FRAME, Search};
pub use signed::PlaceKey;
pub use signing::Placing;
pub use spots::Place;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
pub use tabs::{LastView, PageDrag, Pin, Tab, Zoom};
pub use updates::Notice;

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
}

pub enum Closing {
    Tab(u64),
    App,
}

pub struct App {
    pub(crate) worker: Worker,
    pub(crate) sizes: HashMap<SourceId, Vec<PageSize>>,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: usize,
    pub(crate) textures: Textures,
    pub(crate) messages: messages::Messages,
    pub(crate) closing: Option<Closing>,
    pub(crate) actions: Vec<Action>,
    /// When a dragged page first hovered a tab, to switch to it after a moment.
    pub(crate) drag_hover: Option<(u64, Instant)>,
    next_tab: u64,
    /// Page lists being written, by tab, oldest first. The worker saves in order, so each
    /// reply belongs to the front of its tab's queue.
    saving: HashMap<u64, VecDeque<Vec<PageRef>>>,
    close_after_save: HashSet<u64>,
    /// The tab to print once its changes are made.
    print_after_changes: Option<u64>,
    /// Close the window once all saves finish. `Some(true)` discards unsaved changes.
    quit_after_saves: Option<bool>,
    quit_ready: bool,
    /// Files being opened, so a second request for the same file is ignored.
    opening: Vec<PathBuf>,
    /// Files that other Folios started from Windows Explorer send to this window.
    inbox: Option<crate::instance::Inbox>,
    /// Blank pages the worker is still making.
    blanking: usize,
    /// Form fields of pages, read by the worker.
    pub(crate) fields: forms::FieldCache,
    /// Changed copies of source PDFs the worker is making.
    changes: forms::Changes,
    /// The Fill & Sign bar, the signer chosen, and the mark being placed.
    pub(crate) signing: signing::Signing,
    /// The open editor and list of choices of a form field, and where Tab goes next.
    pub(crate) form: form_edit::FormUi,
    /// Tints the form fields a user can fill in. Not saved.
    pub(crate) highlight_fields: bool,
    /// The open "Go to page" box.
    pub(crate) goto: Option<GoTo>,
    pub(crate) recent: recent::Recent,
    pub(crate) settings: Settings,
    /// Where settings are saved; `None` keeps them for this run only.
    settings_path: Option<PathBuf>,
    /// Writes settings changes in the background; started with the first change.
    settings_writer: Option<settings_writer::SettingsWriter>,
    /// Lets background threads wake the window.
    egui_ctx: egui::Context,
    pub(crate) settings_window: prefs::SettingsWindow,
    /// Page text by source page; `None` while the worker reads it.
    texts: text_cache::TextCache,
    /// Counts frames, to tell which page text was used lately.
    frame: u64,
    /// A copy waiting for page text: the tab, and whether to join wrapped lines.
    pending_copy: Option<(u64, bool)>,
    /// The last press in the page view, to count double and triple clicks.
    pub(crate) last_press: Option<(f64, egui::Pos2, u8)>,
    /// True while the pointer drags out a text selection.
    pub(crate) selecting_text: bool,
    /// Shows the print dialog; tests replace it with a fake.
    print_dialog: Box<dyn crate::print::Dialog>,
    /// Folio's own window (an `HWND`), the owner of the print dialog; 0 when it is not known.
    owner_window: isize,
    /// The print job that runs now, if any.
    pub(crate) printing: Option<Printing>,
    parking: park::Parking,
    /// The update check, its notice, and a downloaded update.
    pub(crate) updates: updates::Updates,
    /// Asks where to save a tab; `None` when the user cancels. Tests replace the dialog.
    save_dialog: fn(&Tab) -> Option<PathBuf>,
    /// The signers and the Signatures window.
    pub(crate) signers: signers::SignerBook,
    /// Asks for a picture of a signature; `None` when the user cancels. Tests replace the dialog.
    picture_dialog: fn() -> Option<PathBuf>,
}

const LETTER: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>) -> Result<Self, String> {
        Self::with_updater(cc, files, settings::default_path(), Arc::new(GitHub))
    }

    /// Like `new`, with settings read from and saved to `settings_path` instead of the user's
    /// own file. With `None`, settings are kept for this run only. It never connects to the
    /// internet, whatever the settings say.
    pub fn with_settings(
        cc: &eframe::CreationContext<'_>,
        files: Vec<PathBuf>,
        settings_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::with_updater(cc, files, settings_path, Arc::new(Offline))
    }

    /// Like `with_settings`, with `updater` for the update check.
    pub fn with_updater(
        cc: &eframe::CreationContext<'_>,
        files: Vec<PathBuf>,
        settings_path: Option<PathBuf>,
        updater: Arc<dyn Updater>,
    ) -> Result<Self, String> {
        theme::setup(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let worker = Worker::start(move || ctx.request_repaint())?;
        let mut app = Self {
            worker,
            sizes: HashMap::new(),
            tabs: Vec::new(),
            active: 0,
            textures: Textures::default(),
            messages: messages::Messages::default(),
            closing: None,
            actions: Vec::new(),
            drag_hover: None,
            next_tab: 1,
            saving: HashMap::new(),
            close_after_save: HashSet::new(),
            print_after_changes: None,
            quit_after_saves: None,
            quit_ready: false,
            opening: Vec::new(),
            inbox: None,
            blanking: 0,
            fields: forms::FieldCache::default(),
            changes: forms::Changes::default(),
            signing: signing::Signing::default(),
            form: form_edit::FormUi::default(),
            highlight_fields: true,
            goto: None,
            recent: recent::Recent::default(),
            settings: settings_path.as_deref().map(Settings::load).unwrap_or_default(),
            settings_path: settings_path.clone(),
            settings_writer: None,
            egui_ctx: cc.egui_ctx.clone(),
            settings_window: prefs::SettingsWindow::default(),
            texts: text_cache::TextCache::new(text_cache::LIMIT),
            frame: 0,
            pending_copy: None,
            last_press: None,
            selecting_text: false,
            print_dialog: Box::new(crate::print::WindowsDialog),
            owner_window: print::owner_window(cc),
            printing: None,
            parking: park::Parking::default(),
            updates: updates::Updates::new(updater),
            save_dialog: files::save_dialog,
            signers: signers::SignerBook::start(settings_path.as_deref(), &cc.egui_ctx),
            picture_dialog: signers::picture_dialog,
        };
        // The only network use, and only when the user turned it on.
        if app.settings.update_check {
            app.start_update_check();
        }
        app.open(files);
        Ok(app)
    }

    /// Uses `dialog` instead of the Save As window, so a test can choose or cancel.
    #[must_use]
    pub fn with_save_dialog(mut self, dialog: fn(&Tab) -> Option<PathBuf>) -> Self {
        self.save_dialog = dialog;
        self
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    /// True while a dialog is open: no key may change a document behind it.
    pub fn dialog_open(&self) -> bool {
        self.closing.is_some() || self.waiting_to_quit() || self.goto.is_some() || self.signers.open
    }

    /// Asks for `action` as a button would; it is done in the next frame.
    pub fn push_action(&mut self, action: Action) {
        self.actions.push(action);
    }

    pub fn is_busy(&self) -> bool {
        !self.opening.is_empty()
            || self.blanking > 0
            || !self.changes.is_empty()
            || !self.saving.is_empty()
            || self.pending_copy.is_some()
            || self.tab().and_then(|t| t.search.as_ref()).is_some_and(Search::busy)
    }

    /// The page's size in points as shown, including extra rotation.
    pub fn page_size(&self, page: PageRef) -> PageSize {
        self.sizes
            .get(&page.source)
            .and_then(|s| s.get(page.index as usize))
            .copied()
            .unwrap_or(LETTER)
            .turned(page.turns)
    }

    /// Shows a message over the pages; a problem (`error`) stays until the user dismisses it.
    pub fn tell(&mut self, text: impl Into<String>, error: bool) {
        self.messages.tell(text.into(), error, Instant::now());
    }

    pub(crate) fn apply_actions(&mut self, ctx: &egui::Context) {
        for action in std::mem::take(&mut self.actions) {
            self.apply(ctx, action);
        }
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::OpenDialog => self.open_dialog(),
            Action::Open(paths) => self.open(paths),
            Action::Save => self.save_active(false),
            Action::SaveAs => self.save_active(true),
            Action::CloseTab(id) => self.request_close_tab(id),
            Action::Activate(index) => self.activate(index),
            Action::CycleTab(step) => self.cycle_tab(step),
            Action::Edit(edit) => {
                self.edit(&edit);
            }
            Action::Undo => self.history(Document::undo),
            Action::Redo => self.history(Document::redo),
            Action::Drop { from, pages, to, at } => self.drop_pages(from, &pages, to, at),
            Action::CopyToNewTab => self.copy_to_new_tab(),
            Action::InsertBlank(after) => self.insert_blank(after),
            Action::OpenGoTo => self.open_goto(),
            Action::SetZoom(zoom) => self.set_zoom(zoom),
            Action::ZoomBy(factor) => self.zoom_by(factor),
            Action::SetTabsAt(tabs_at) => self.set_tabs_at(tabs_at),
            Action::SetToolbarAt(toolbar_at) => self.set_toolbar_at(toolbar_at),
            Action::SetOpenZoom(zoom) => self.set_open_zoom(zoom),
            Action::OpenSettings => self.open_settings(),
            Action::CloseSettings => self.close_settings(),
            Action::CopyText(reflow) => self.copy_selection(ctx, reflow),
            Action::SelectAllText => self.select_all_text(),
            Action::OpenSearch => self.open_search(),
            Action::CloseSearch => self.close_search(),
            Action::SearchGo(forward) => self.search_go(forward),
            Action::Print => self.print(),
            Action::CancelPrint => self.cancel_print(),
            Action::SetUpdateCheck(on) => self.set_update_check(on),
            Action::UpdateNow => self.update_now(),
            Action::CancelUpdate => self.stop_update(),
            Action::DismissUpdate => self.updates.notice = None,
            Action::OpenReleasePage => self.open_release_page(),
            Action::NextField(forward) => self.next_field(forward),
            Action::OpenSigners => self.open_signers(),
            Action::ToggleFillSign => self.toggle_fill_sign(),
            Action::PlaceMark => self.place_mark(),
            Action::CancelPlacing => self.cancel_placing(),
            Action::ClearTextSelection => {
                if let Some(tab) = self.tab_mut() {
                    tab.text_selection = None;
                }
            }
        }
        ctx.request_repaint();
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

pub fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
