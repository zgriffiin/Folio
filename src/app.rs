//! App state and the actions the UI asks for. Drawing lives in the `ui_*` modules.

mod files;
mod text;

use crate::doc::{Document, Edit, PageRef, SourceId};
use crate::engine::PageSize;
use crate::settings::{self, Settings, TabsAt};
use crate::text::{PageText, TextSelection};
use crate::textures::Textures;
use crate::theme;
use crate::worker::{Command, Reply, Worker};
use eframe::egui;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    FitWidth,
    /// 1.0 shows a page at its printed size.
    Scale(f32),
}

pub struct Tab {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub name: String,
    pub doc: Document,
    pub selection: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub zoom: Zoom,
    /// The scale that fit-width produced last frame, so zooming starts from what is on screen.
    pub shown_scale: f32,
    pub scroll_to: Option<usize>,
    pub current: usize,
    /// Selected text in the page view. Page edits clear it.
    pub text_selection: Option<TextSelection>,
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
    SetZoom(Zoom),
    ZoomBy(f32),
    ToggleTabsAt,
    /// Copy the selected text; `true` joins lines that wrapped inside a paragraph.
    CopyText(bool),
    SelectAllText,
    ClearTextSelection,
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
    pub(crate) settings: Settings,
    /// Where settings are saved; `None` keeps them for this run only.
    settings_path: Option<PathBuf>,
    /// Page text by source page; `None` while the worker reads it.
    texts: HashMap<(SourceId, u32), Option<Arc<PageText>>>,
    /// A copy waiting for page text: the tab, and whether to join wrapped lines.
    pending_copy: Option<(u64, bool)>,
    /// The last press in the page view, to count double and triple clicks.
    pub(crate) last_press: Option<(f64, egui::Pos2, u8)>,
    /// True while the pointer drags out a text selection.
    pub(crate) selecting_text: bool,
}

const LETTER: PageSize = PageSize {
    width: 612.0,
    height: 792.0,
};

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>) -> Result<Self, String> {
        Self::with_settings(cc, files, settings::default_path())
    }

    /// Like `new`, with settings read from and saved to `settings_path` instead of the user's
    /// own file.
    pub fn with_settings(
        cc: &eframe::CreationContext<'_>,
        files: Vec<PathBuf>,
        settings_path: Option<PathBuf>,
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
            settings: settings_path.as_deref().map(Settings::load).unwrap_or_default(),
            settings_path,
            texts: HashMap::new(),
            pending_copy: None,
            last_press: None,
            selecting_text: false,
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

    pub fn is_busy(&self) -> bool {
        !self.opening.is_empty() || !self.saving.is_empty() || self.pending_copy.is_some()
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

    // ------------------------------------------------------------ worker replies

    pub(crate) fn poll(&mut self, ctx: &egui::Context) {
        let replies: Vec<Reply> = self.worker.replies().collect();
        for reply in replies {
            match reply {
                Reply::Opened { path, result } => self.opened(path, result),
                Reply::Saved { tab, path, result } => self.saved(ctx, tab, path, result),
                Reply::Text { source, index, result } => self.text_read(ctx, source, index, result),
            }
        }
        let wanted = self.textures.take_wanted();
        let max_side = ctx.input(|i| i.max_texture_side);
        for (key, result) in self.worker.exchange(wanted) {
            // The GPU painter ends the app on a texture over its limit, so refuse it here.
            let result = result.and_then(|image| {
                if image.width().max(image.height()) > max_side {
                    Err("The page is too thin or too wide to draw.".to_string())
                } else {
                    Ok(image)
                }
            });
            match result {
                Ok(image) => self.textures.insert(ctx, key, image),
                Err(error) => {
                    self.textures.mark_failed(key);
                    // A render can fail because its tab was just closed; that is not an error.
                    if self.sizes.contains_key(&key.page.source) {
                        self.tell(format!("A page could not be shown. {error}"), true);
                    }
                }
            }
        }
    }

    fn opened(&mut self, path: PathBuf, result: Result<crate::engine::Opened, String>) {
        self.opening.retain(|p| p != &path);
        match result {
            Ok(opened) => {
                let pages = (0..opened.sizes.len() as u32)
                    .map(|i| PageRef::new(opened.id, i))
                    .collect();
                self.sizes.insert(opened.id, opened.sizes);
                let name = file_name(&path);
                self.add_tab(Some(path), name, Document::from_file(pages));
            }
            Err(error) => self.tell(format!("Could not open {}. {error}", file_name(&path)), true),
        }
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
            Action::SetZoom(zoom) => self.set_zoom(zoom),
            Action::ZoomBy(factor) => self.zoom_by(factor),
            Action::ToggleTabsAt => self.toggle_tabs_at(),
            Action::CopyText(reflow) => self.copy_selection(ctx, reflow),
            Action::SelectAllText => self.select_all_text(),
            Action::ClearTextSelection => {
                if let Some(tab) = self.tab_mut() {
                    tab.text_selection = None;
                }
            }
        }
        ctx.request_repaint();
    }

    fn toggle_tabs_at(&mut self) {
        self.settings.tabs_at = match self.settings.tabs_at {
            TabsAt::Top => TabsAt::Right,
            TabsAt::Right => TabsAt::Top,
        };
        if let Some(path) = &self.settings_path
            && let Err(error) = self.settings.save(path)
        {
            self.tell(format!("Could not save your settings. {error}"), true);
        }
    }

    fn open_dialog(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter("PDF documents", &["pdf"])
            .pick_files()
        {
            self.open(paths);
        }
    }

    /// Opens files in new tabs, or switches to a tab that already shows the file.
    pub fn open(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if let Some(index) = self
                .tabs
                .iter()
                .position(|t| t.path.as_deref().is_some_and(|p| same_file(p, &path)))
            {
                self.active = index;
                continue;
            }
            if self.opening.iter().any(|p| same_file(p, &path)) {
                continue;
            }
            self.opening.push(path.clone());
            self.worker.send(Command::Open(path));
        }
    }

    fn add_tab(&mut self, path: Option<PathBuf>, name: String, doc: Document) {
        self.tabs.push(Tab {
            id: self.next_tab,
            path,
            name,
            doc,
            selection: BTreeSet::new(),
            anchor: None,
            zoom: Zoom::FitWidth,
            shown_scale: 1.0,
            scroll_to: None,
            current: 0,
            text_selection: None,
        });
        self.next_tab += 1;
        self.active = self.tabs.len() - 1;
    }

    fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    fn cycle_tab(&mut self, step: isize) {
        if !self.tabs.is_empty() {
            let len = self.tabs.len() as isize;
            self.active = (self.active as isize + step).rem_euclid(len) as usize;
        }
    }

    /// Applies an edit to the active tab. Returns false and shows why when it is rejected.
    fn edit(&mut self, edit: &Edit) -> bool {
        let Some(tab) = self.tab_mut() else { return false };
        match tab.doc.apply(edit) {
            Ok(affected) => {
                select_after_edit(tab, affected);
                tab.text_selection = None;
                true
            }
            Err(error) => {
                self.tell(error.to_string(), true);
                false
            }
        }
    }

    fn history(&mut self, step: fn(&mut Document) -> bool) {
        if let Some(tab) = self.tab_mut()
            && step(&mut tab.doc)
        {
            tab.selection.clear();
            tab.text_selection = None;
            tab.anchor = None;
        }
    }

    /// Drops dragged pages: a move within one tab, a copy into another.
    fn drop_pages(&mut self, from: u64, pages: &[usize], to: u64, at: usize) {
        let Some(target) = self.tabs.iter().position(|t| t.id == to) else {
            return;
        };
        self.active = target;
        if from == to {
            self.edit(&Edit::Move {
                pages: pages.to_vec(),
                to: at,
            });
            return;
        }
        let Some(source) = self.tabs.iter().find(|t| t.id == from) else {
            return;
        };
        let copied: Vec<PageRef> = pages
            .iter()
            .filter_map(|&i| source.doc.pages().get(i).copied())
            .collect();
        let count = copied.len();
        if !self.edit(&Edit::Insert { pages: copied, at }) {
            return;
        }
        let name = self.tabs[target].name.clone();
        self.tell(
            format!(
                "Copied {count} page{} into {name}. Save {name} to keep them.",
                plural(count)
            ),
            false,
        );
    }

    fn copy_to_new_tab(&mut self) {
        let Some(tab) = self.tab() else { return };
        let pages: Vec<PageRef> = tab
            .selection
            .iter()
            .filter_map(|&i| tab.doc.pages().get(i).copied())
            .collect();
        if pages.is_empty() {
            self.tell("Select the pages to copy first.", true);
            return;
        }
        let name = format!("Untitled {}", self.next_tab);
        self.add_tab(None, name, Document::unsaved(pages));
    }

    fn set_zoom(&mut self, zoom: Zoom) {
        if let Some(tab) = self.tab_mut() {
            tab.zoom = zoom;
            tab.scroll_to = Some(tab.current);
        }
    }

    fn zoom_by(&mut self, factor: f32) {
        if let Some(tab) = self.tab_mut() {
            let base = match tab.zoom {
                Zoom::FitWidth => tab.shown_scale,
                Zoom::Scale(s) => s,
            };
            tab.zoom = Zoom::Scale((base * factor).clamp(0.1, 8.0));
        }
    }
}

fn select_after_edit(tab: &mut Tab, affected: Vec<usize>) {
    tab.anchor = affected.first().copied();
    if let Some(&first) = affected.first() {
        tab.scroll_to = Some(first);
    }
    tab.selection = affected.into_iter().collect();
    let len = tab.doc.len();
    tab.current = tab.current.min(len.saturating_sub(1));
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

pub fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
