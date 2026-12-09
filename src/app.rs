//! App state and the actions the UI asks for. Drawing lives in the `ui_*` modules.

mod assistant;
mod assistant_events;
mod assistant_summary;
mod assistant_tools;
mod blank;
mod files;
mod goto;
mod prefs;
mod recent;
mod replies;
mod search;
mod settings_writer;
mod tabs;
mod text;
mod text_cache;

use crate::api_key;
use crate::doc::{Document, Edit, PageRef, SourceId};
use crate::engine::PageSize;
use crate::fsutil::same_path;
use crate::settings::{self, Settings, TabsAt};
use crate::text::{TextSelection, Waiting};
use crate::textures::Textures;
use crate::theme;
use crate::worker::{Command, Worker};
pub use assistant::{Act, Assistant, Chat, Entry, Offer, Work};
use eframe::egui;
pub use goto::GoTo;
pub use prefs::{KeyState, SettingsWindow};
pub use search::{PAGES_PER_FRAME, Search};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    FitWidth,
    /// The largest scale that shows every page whole.
    FitPage,
    /// 1.0 shows a page at its printed size.
    Scale(f32),
}

impl Zoom {
    /// The scale on screen; `fitted` is what the fit modes produced last frame.
    pub fn scale(self, fitted: f32) -> f32 {
        match self {
            Self::Scale(s) => s,
            Self::FitWidth | Self::FitPage => fitted,
        }
    }
}

pub struct Tab {
    pub id: u64,
    pub path: Option<PathBuf>,
    /// The file's canonical path, found by the worker, to tell whether a tab shows a file.
    pub canonical: Option<PathBuf>,
    pub name: String,
    pub doc: Document,
    pub selection: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub zoom: Zoom,
    /// The scale that fit-width produced last frame, so zooming starts from what is on screen.
    pub shown_scale: f32,
    pub scroll_to: Option<usize>,
    pub current: usize,
    /// A page the view was sent to, so that page stays the current one while the view stays
    /// there, even when the view cannot scroll to put it on top.
    pub pinned: Option<Pin>,
    /// Selected text in the page view. Page edits clear it.
    pub text_selection: Option<TextSelection>,
    /// The parts of the selection that wait for the text of a page to be read.
    pub waiting: Waiting,
    /// The open search box and what it found.
    pub search: Option<Search>,
}

/// Where the view was when it was sent to a page. A zoom or a resize changes the scale or the
/// height of the content, and the pin no longer holds then.
#[derive(Clone, Copy)]
pub struct Pin {
    pub page: usize,
    pub offset: f32,
    pub scale: f32,
    pub content_height: f32,
}

impl Tab {
    pub fn selected(&self) -> Vec<usize> {
        self.selection.iter().copied().collect()
    }
}

/// Pages being dragged from a tab's thumbnail list.
pub struct PageDrag {
    pub tab: u64,
    pub pages: Vec<usize>,
}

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
    /// Open a file from the recent files list.
    OpenRecent(PathBuf),
    SetZoom(Zoom),
    ZoomBy(f32),
    SetTabsAt(TabsAt),
    OpenSettings,
    CloseSettings,
    SaveApiKey,
    RemoveApiKey,
    /// Copy the selected text; `true` joins lines that wrapped inside a paragraph.
    CopyText(bool),
    SelectAllText,
    ClearTextSelection,
    OpenSearch,
    CloseSearch,
    /// Go to the next (`true`) or the previous match.
    SearchGo(bool),
    /// A control of the assistant panel.
    Assistant(Act),
}

pub enum Closing {
    Tab(u64),
    App,
}

pub struct Status {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

pub struct App {
    pub(crate) worker: Worker,
    pub(crate) sizes: HashMap<SourceId, Vec<PageSize>>,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: usize,
    pub(crate) textures: Textures,
    pub(crate) status: Option<Status>,
    pub(crate) closing: Option<Closing>,
    pub(crate) actions: Vec<Action>,
    /// When a dragged page first hovered a tab, to switch to it after a moment.
    pub(crate) drag_hover: Option<(u64, Instant)>,
    next_tab: u64,
    /// Page lists being written, by tab, oldest first. The worker saves in order, so each
    /// reply belongs to the front of its tab's queue.
    saving: HashMap<u64, VecDeque<Vec<PageRef>>>,
    close_after_save: HashSet<u64>,
    /// Close the window once all saves finish. `Some(true)` discards unsaved changes.
    quit_after_saves: Option<bool>,
    quit_ready: bool,
    /// Files being opened, so a second request for the same file is ignored.
    opening: Vec<PathBuf>,
    /// Blank pages the worker is still making.
    blanking: usize,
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
    /// Where the encrypted API key is kept; `None` keeps no key.
    key_path: Option<PathBuf>,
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
    pub(crate) assistant: Assistant,
}

const LETTER: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>) -> Result<Self, String> {
        let mut app = Self::with_paths(cc, files, settings::default_path(), api_key::default_path())?;
        app.assistant.real_api = true;
        Ok(app)
    }

    /// Like `new`, with settings read from and saved to `settings_path` instead of the user's
    /// own file, and no place to keep the API key.
    pub fn with_settings(
        cc: &eframe::CreationContext<'_>,
        files: Vec<PathBuf>,
        settings_path: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::with_paths(cc, files, settings_path, None)
    }

    /// Like `with_settings`, with the API key kept in `key_path`. With `None` for a path, that
    /// part is kept for this run only (settings) or cannot be saved (the key).
    pub fn with_paths(
        cc: &eframe::CreationContext<'_>,
        files: Vec<PathBuf>,
        settings_path: Option<PathBuf>,
        key_path: Option<PathBuf>,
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
            status: None,
            closing: None,
            actions: Vec::new(),
            drag_hover: None,
            next_tab: 1,
            saving: HashMap::new(),
            close_after_save: HashSet::new(),
            quit_after_saves: None,
            quit_ready: false,
            opening: Vec::new(),
            blanking: 0,
            goto: None,
            recent: recent::Recent::default(),
            settings: settings_path.as_deref().map(Settings::load).unwrap_or_default(),
            settings_path,
            settings_writer: None,
            egui_ctx: cc.egui_ctx.clone(),
            key_path,
            settings_window: prefs::SettingsWindow::default(),
            texts: text_cache::TextCache::new(text_cache::LIMIT),
            frame: 0,
            pending_copy: None,
            last_press: None,
            selecting_text: false,
            assistant: Assistant::default(),
        };
        app.open(files);
        Ok(app)
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    /// True while a dialog is open: no key may change a document behind it.
    pub fn dialog_open(&self) -> bool {
        self.closing.is_some() || self.waiting_to_quit() || self.goto.is_some()
    }

    pub fn is_busy(&self) -> bool {
        !self.opening.is_empty()
            || self.blanking > 0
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

    pub fn tell(&mut self, text: impl Into<String>, error: bool) {
        self.status = Some(Status {
            text: text.into(),
            error,
            at: Instant::now(),
        });
    }

    // ------------------------------------------------------------ actions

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
            Action::OpenRecent(path) => self.open(vec![path]),
            Action::SetZoom(zoom) => self.set_zoom(zoom),
            Action::ZoomBy(factor) => self.zoom_by(factor),
            Action::SetTabsAt(tabs_at) => self.set_tabs_at(tabs_at),
            Action::OpenSettings => self.open_settings(),
            Action::CloseSettings => self.close_settings(),
            Action::SaveApiKey => self.save_api_key(),
            Action::RemoveApiKey => self.remove_api_key(),
            Action::CopyText(reflow) => self.copy_selection(ctx, reflow),
            Action::SelectAllText => self.select_all_text(),
            Action::OpenSearch => self.open_search(),
            Action::CloseSearch => self.close_search(),
            Action::SearchGo(forward) => self.search_go(forward),
            Action::Assistant(act) => self.assistant_act(ctx, act),
            Action::ClearTextSelection => {
                if let Some(tab) = self.tab_mut() {
                    tab.text_selection = None;
                }
            }
        }
        ctx.request_repaint();
    }

    fn open_dialog(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("PDF documents", &["pdf"])
            .pick_files()
        {
            self.open(paths);
        }
    }

    /// Opens files in new tabs, or switches to a tab that shows the file already. Paths are
    /// compared as text here; the worker finds the canonical path, and a tab that shows the
    /// same file under another spelling is found when the file has loaded.
    pub fn open(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let shown = self
                .tabs
                .iter()
                .position(|t| t.path.as_deref().is_some_and(|p| same_path(p, &path)));
            if let Some(index) = shown {
                self.active = index;
                continue;
            }
            if self.opening.iter().any(|p| same_path(p, &path)) {
                continue;
            }
            self.opening.push(path.clone());
            self.worker.send(Command::Open(path));
        }
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

pub fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
