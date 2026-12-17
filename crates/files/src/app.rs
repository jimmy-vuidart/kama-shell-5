//! Elm application state, messages, keyboard/mouse shortcuts, and async task
//! orchestration for `coquille-files`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate};
use coquille_config::Settings;
use coquille_ipc::{Command, Event, Snapshot, ThemeKind};
use coquille_ui::compositor;
use coquille_ui::style::{Palette, parse_color};
use iced::advanced::widget::Id as WidgetId;
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::widget::operation;
use iced::{Element, Point, Size, Subscription, Task, event, mouse, window};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, warn};

use crate::backend::clipboard::{self, FileClipboard};
use crate::backend::dnd;
use crate::backend::fs::{self, PropertiesInfo};
use crate::backend::open;
use crate::backend::ops::{self, ArchiveFormat};
use crate::backend::volumes::{self, SidebarData};
use crate::model::entry::{FileEntry, SortBy, ViewMode};
use crate::model::grouping::{FileGroup, GroupBy, GroupKey, build_groups};
use crate::model::picker::{PickerMode, PickerRequest, PickerResponse};
use crate::model::places::Volume;
use crate::model::state::{FilesState, FolderView};
use crate::model::tab::{Location, TabSet};
use crate::view;
use crate::view::{CONTENT_SCROLL, PATH_INPUT, SEARCH_INPUT};

/// Launch parameters from CLI.
#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub initial_path: Option<PathBuf>,
    pub config_path: PathBuf,
    pub picker: Option<(PickerRequest, PathBuf)>,
}

/// Active modal dialog, if any.
#[derive(Debug, Clone)]
pub enum Dialog {
    NewFolder {
        input: String,
    },
    Rename {
        path: PathBuf,
        input: String,
    },
    ConfirmDelete {
        paths: Vec<PathBuf>,
    },
    ConfirmEmptyTrash,
    Properties {
        entry: FileEntry,
        info: Option<PropertiesInfo>,
    },
}

/// Active right-click context menu.
#[derive(Debug, Clone)]
pub struct ContextMenu {
    pub position: Point,
    pub target: ContextTarget,
}

#[derive(Debug, Clone)]
pub enum ContextTarget {
    Entry(FileEntry),
    Background,
    Bookmark(PathBuf),
}

/// Valid internal drop targets while dragging files inside `coquille-files`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropTarget {
    Directory(PathBuf),
    Trash,
    Bookmark,
}

impl DropTarget {
    pub fn label(&self) -> String {
        match self {
            Self::Directory(p) => p
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| "/".to_owned()),
            Self::Trash => "la corbeille".to_owned(),
            Self::Bookmark => "les signets".to_owned(),
        }
    }
}

/// Latest pointer position seen inside the single `coquille-files` window,
/// packed as `(x_bits << 32) | y_bits`. Updated in `listen_with` without waking
/// `update()`/`view()` on every idle hover pixel.
static LAST_CURSOR: AtomicU64 = AtomicU64::new(0);

fn record_cursor(pos: Point) {
    let packed = (u64::from(pos.x.to_bits()) << 32) | u64::from(pos.y.to_bits());
    LAST_CURSOR.store(packed, Ordering::Relaxed);
}

fn last_cursor() -> Point {
    let packed = LAST_CURSOR.load(Ordering::Relaxed);
    Point::new(
        f32::from_bits((packed >> 32) as u32),
        f32::from_bits(packed as u32),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GroupsCacheKey {
    entries_rev: u64,
    show_hidden: bool,
    dirs_first: bool,
    group_by: GroupBy,
    sort_by: SortBy,
    sort_ascending: bool,
    search_query: String,
    is_recursive: bool,
    active_filter: Option<usize>,
    only_dirs: bool,
    today: NaiveDate,
}

/// Active pointer drag-and-drop state.
#[derive(Debug, Clone)]
pub struct DragState {
    pub paths: Vec<PathBuf>,
    /// True when at least one dragged path is a directory (computed once on press).
    pub has_dir: bool,
    pub pressed_path: PathBuf,
    pub was_multi_selected: bool,
    pub origin: Point,
    pub active: bool,
    pub hovered_target: Option<DropTarget>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Compositor(compositor::Update),
    WindowOpened(window::Id),
    WindowResized(Size),
    WindowDrag,
    WindowToggleMaximize,
    WindowMinimize,
    WindowClose,
    CursorMoved(Point),
    CursorLeft,
    ModifiersChanged(Modifiers),
    KeyPressed(Key, Modifiers),
    MouseBack,
    MouseForward,
    MouseLeftReleased,
    DragEnter(DropTarget),
    DragExit(DropTarget),
    /// The window's Wayland display, to receive drops from other applications.
    DisplayFound(Option<dnd::ForeignDisplay>),
    ExternalDrop(dnd::DropEvent),
    /// The target under a drag from another application.
    ExternalTarget(u64, Option<DropTarget>),

    // Navigation & tabs
    Navigate(Location),
    Back,
    Forward,
    Refresh,
    OpenTab(Location),
    SelectTab(u64),
    CloseTab(u64),
    TogglePathEdit,
    PathInputChanged(String),
    PathInputSubmit,

    // Sidebar & volumes
    SidebarLoaded(u64, SidebarData),
    ClickVolume(Volume),
    VolumeMounted(Result<PathBuf, String>),
    EjectVolume(Volume),
    VolumeUnmounted(String, Result<(), String>),
    AddBookmark(PathBuf),
    RemoveBookmark(PathBuf),

    // Directory content & search
    DirectoryLoaded(u64, Location, Result<Vec<FileEntry>, String>),
    ChildCountsLoaded(u64, Vec<(PathBuf, usize)>),
    ContentScrolled(f32, f32),
    FreeSpaceLoaded(u64, Option<u64>),
    ToggleSearch,
    SearchChanged(String),
    SearchRecursiveSubmit,
    SearchLoaded(u64, Result<Vec<FileEntry>, String>),

    // View, sorting & grouping
    ToggleViewMode,
    ToggleViewMenu,
    CloseOverlays,
    SetGroupBy(GroupBy),
    SetSortBy(SortBy),
    ToggleDirsFirst,
    ToggleShowHidden,
    SaveViewAsDefault,
    ToggleGroupCollapse(GroupKey),
    SelectGroup(GroupKey),
    ExpandAllGroups,

    // Entry interactions
    ClickEntry(PathBuf),
    DoubleClickEntry(FileEntry),
    MiddleClickEntry(FileEntry),
    RightClickEntry(FileEntry),
    RightClickBackground,
    RightClickBookmark(PathBuf),
    ToggleStar(PathBuf),

    // File operations
    OpenEntry(FileEntry),
    OpenTerminal(PathBuf),
    CopyPath(PathBuf),
    CopySelected,
    CutSelected,
    Paste,
    ClipboardReadForPaste(u64, PathBuf, Option<FileClipboard>),
    OpFinished(String, Result<(), String>),
    TrashSelected,
    RestoreSelected,
    AskEmptyTrash,
    EmptyTrash,
    AskDeletePermanent,
    ConfirmDeletePermanent,
    ExtractArchive(PathBuf, bool),
    CompressSelected(ArchiveFormat),

    // Dialogs
    OpenNewFolderDialog,
    OpenRenameDialog(FileEntry),
    DialogInputChanged(String),
    DialogSubmit,
    OpenProperties(FileEntry),
    PropertiesLoaded(u64, Result<PropertiesInfo, String>),
    ToggleExecutable(PathBuf, bool),
    CloseDialog,

    // Portal FileChooser
    PickerNameChanged(String),
    PickerFilterSelected(usize),
    PickerAccept,
    PickerCancel,

    // Feedback toast & periodic sync
    ToastTick,
    ClearToast,
    Noop,
    Tick,
}

pub struct App {
    pub config_path: PathBuf,
    pub settings: Settings,
    pub snapshot: Option<Snapshot>,
    pub link: Option<UnboundedSender<Command>>,
    pub connected: bool,
    pub home: Option<PathBuf>,
    pub icon_theme: String,

    pub window_id: Option<window::Id>,
    pub window_size: Size,
    pub cursor: Point,
    pub modifiers: Modifiers,

    pub state_path: PathBuf,
    pub prefs: FilesState,

    pub sidebar: SidebarData,
    sidebar_seq: u64,
    pub mounting_volume: Option<String>,
    pub tabs: TabSet,
    pub entries: Vec<FileEntry>,
    entries_rev: u64,
    groups_cache: RefCell<Option<(GroupsCacheKey, Arc<Vec<FileGroup>>)>>,
    pub scroll_y: f32,
    pub viewport_h: f32,
    pub loading: bool,
    pub load_error: Option<String>,
    pub load_seq: u64,
    pub free_space: Option<u64>,

    // Search
    pub search_open: bool,
    pub search_query: String,
    pub recursive_results: Option<Vec<FileEntry>>,
    pub search_seq: u64,

    // Path bar editing
    pub editing_path: bool,
    pub path_input: String,

    // Overlays & feedback
    pub view_menu_open: bool,
    pub context_menu: Option<ContextMenu>,
    pub dialog: Option<Dialog>,
    properties_seq: u64,
    paste_seq: u64,
    pub busy_task: Option<String>,
    /// Progress of the running copy or move, drawn in the status bar.
    pub transfer: Option<ops::ProgressHandle>,
    pub toast: Option<(String, Instant)>,
    pub cut_paths: HashSet<PathBuf>,
    pub drag: Option<DragState>,
    dnd_guard: Option<dnd::ListenerGuard>,
    pub external_drop_hover: bool,
    /// Where a drag from another application would drop (the open folder
    /// when `None`).
    pub external_target: Option<DropTarget>,
    external_target_seq: u64,
    /// The compositor chose to move what is dragged from another application.
    pub external_move: bool,
    /// Drop targets of the last view with stable ids (see `view::drop_zone`).
    pub drop_zones: RefCell<Vec<(WidgetId, DropTarget)>>,

    // Portal FileChooser mode
    pub picker: Option<PickerState>,
}

#[derive(Debug, Clone)]
pub struct PickerState {
    pub request: PickerRequest,
    pub response_path: PathBuf,
    pub filename: String,
    pub active_filter: Option<usize>,
}

impl App {
    pub fn new(options: LaunchOptions) -> (Self, Task<Message>) {
        let settings =
            Settings::parse(&std::fs::read_to_string(&options.config_path).unwrap_or_default());
        coquille_ui::shine::set_motion(settings.animations());
        let home = fs::home_dir();
        let state_path = FilesState::default_path();
        let prefs = FilesState::load(&state_path);
        let icon_theme = coquille_apps::icon_theme();

        let picker = options.picker.map(|(request, response_path)| {
            let filename = request.initial_name.clone().unwrap_or_default();
            let active_filter = request.active_filter;
            PickerState {
                request,
                response_path,
                filename,
                active_filter,
            }
        });

        let start_dir = picker
            .as_ref()
            .and_then(|p| p.request.initial_dir.clone())
            .filter(|p| p.is_dir())
            .or_else(|| options.initial_path.filter(|p| p.exists()))
            .map(|p| {
                if p.is_dir() {
                    p
                } else {
                    p.parent().map(Path::to_path_buf).unwrap_or(p)
                }
            })
            .or_else(|| home.clone())
            .unwrap_or_else(|| PathBuf::from("/"));

        let initial_loc = Location::Directory(start_dir);
        let tabs = TabSet::new(initial_loc.clone());

        let mut app = Self {
            config_path: options.config_path,
            settings,
            snapshot: None,
            link: None,
            connected: false,
            home,
            icon_theme,
            window_id: None,
            window_size: Size::new(1120.0, 700.0),
            cursor: Point::ORIGIN,
            modifiers: Modifiers::empty(),
            state_path,
            prefs,
            sidebar: SidebarData::default(),
            sidebar_seq: 0,
            mounting_volume: None,
            tabs,
            entries: Vec::new(),
            entries_rev: 0,
            groups_cache: RefCell::new(None),
            scroll_y: 0.0,
            viewport_h: 0.0,
            loading: true,
            load_error: None,
            load_seq: 1,
            free_space: None,
            search_open: false,
            search_query: String::new(),
            recursive_results: None,
            search_seq: 0,
            editing_path: false,
            path_input: String::new(),
            view_menu_open: false,
            context_menu: None,
            dialog: None,
            properties_seq: 0,
            paste_seq: 0,
            busy_task: None,
            transfer: None,
            toast: None,
            cut_paths: HashSet::new(),
            drag: None,
            dnd_guard: None,
            external_drop_hover: false,
            external_target: None,
            external_target_seq: 0,
            external_move: false,
            drop_zones: RefCell::new(Vec::new()),
            picker,
        };

        let load_dir = app.trigger_load();
        let load_sidebar = app.reload_sidebar();
        (app, Task::batch([load_dir, load_sidebar]))
    }

    pub fn window_title(&self, base: &str) -> String {
        if let Some(picker) = &self.picker {
            return picker.request.title.clone();
        }
        let loc_title = self.tabs.active().location.title(self.home.as_deref());
        format!("{base} — {loc_title}")
    }

    pub fn theme(&self) -> ThemeKind {
        if let Some(snapshot) = &self.snapshot {
            return snapshot.theme;
        }
        self.settings.theme.unwrap_or(ThemeKind::Dark)
    }

    pub fn palette(&self) -> Palette {
        let accent = self
            .snapshot
            .as_ref()
            .map(|s| s.accent.as_str())
            .filter(|s| !s.is_empty())
            .or(self.settings.accent.as_deref())
            .and_then(parse_color);
        Palette::new(self.theme(), accent)
    }

    pub fn current_folder_view(&self) -> FolderView {
        self.prefs.view_for(self.tabs.active().location.as_dir())
    }

    fn bump_entries_rev(&mut self) {
        self.entries_rev = self.entries_rev.wrapping_add(1);
    }

    /// Iterates entries matching the hidden flag, active search query, and picker filter.
    fn visible_entries_iter(&self) -> impl Iterator<Item = &FileEntry> {
        let source = self.recursive_results.as_deref().unwrap_or(&self.entries);
        let query = self.search_query.trim().to_lowercase();
        let active_filter = self
            .picker
            .as_ref()
            .and_then(|p| p.active_filter.and_then(|idx| p.request.filters.get(idx)));
        let only_dirs = self
            .picker
            .as_ref()
            .is_some_and(|p| p.request.mode == PickerMode::OpenDirectory);
        let show_hidden = self.prefs.show_hidden;
        let is_recursive = self.recursive_results.is_some();

        source
            .iter()
            .filter(move |e| show_hidden || !e.is_hidden)
            .filter(move |e| !only_dirs || e.is_dir)
            .filter(move |e| {
                is_recursive || query.is_empty() || e.name.to_lowercase().contains(&query)
            })
            .filter(move |e| active_filter.is_none_or(|f| f.matches(e)))
    }

    /// Counts visible entries without cloning them (used by the status bar).
    pub fn visible_entries_count(&self) -> usize {
        self.visible_entries_iter().count()
    }

    /// Returns entries filtered by hidden flag, active search query, and picker filter.
    pub fn visible_entries(&self) -> Vec<FileEntry> {
        self.visible_entries_iter().cloned().collect()
    }

    /// Computes ordered groups ready for List or Grid rendering, reusing the
    /// cached grouping/sort output in O(1) (`Arc`) while entries and view criteria stay unchanged.
    pub fn groups(&self) -> Arc<Vec<FileGroup>> {
        let fv = self.current_folder_view();
        let today = Local::now().date_naive();
        let key = GroupsCacheKey {
            entries_rev: self.entries_rev,
            show_hidden: self.prefs.show_hidden,
            dirs_first: self.prefs.dirs_first,
            group_by: fv.group_by,
            sort_by: fv.sort_by,
            sort_ascending: fv.sort_ascending,
            search_query: self.search_query.clone(),
            is_recursive: self.recursive_results.is_some(),
            active_filter: self.picker.as_ref().and_then(|p| p.active_filter),
            only_dirs: self
                .picker
                .as_ref()
                .is_some_and(|p| p.request.mode == PickerMode::OpenDirectory),
            today,
        };
        if let Some((cached_key, cached_groups)) = self.groups_cache.borrow().as_ref()
            && *cached_key == key
        {
            return Arc::clone(cached_groups);
        }
        let entries = self.visible_entries();
        let built = Arc::new(build_groups(
            &entries,
            fv.group_by,
            fv.sort_by,
            fv.sort_ascending,
            self.prefs.dirs_first,
            today,
        ));
        *self.groups_cache.borrow_mut() = Some((key, Arc::clone(&built)));
        built
    }

    fn reset_scroll(&mut self) -> Task<Message> {
        self.scroll_y = 0.0;
        operation::snap_to(CONTENT_SCROLL, operation::RelativeOffset::START)
    }

    fn save_prefs(&self) {
        if let Err(err) = self.prefs.save(&self.state_path) {
            warn!(%err, "failed to save files-state.json");
        }
    }

    fn update_current_folder_view(&mut self, mutate: impl FnOnce(&mut FolderView)) {
        let dir = self.tabs.active().location.as_dir().map(Path::to_path_buf);
        let mut fv = self.prefs.view_for(dir.as_deref());
        mutate(&mut fv);
        self.prefs.set_view_for(dir.as_deref(), fv);
        self.save_prefs();
    }

    fn reload_sidebar(&mut self) -> Task<Message> {
        self.sidebar_seq = self.sidebar_seq.wrapping_add(1);
        let seq = self.sidebar_seq;
        Task::perform(volumes::load_sidebar(), move |data| {
            Message::SidebarLoaded(seq, data)
        })
    }

    fn invalidate_navigation_tasks(&mut self) {
        self.search_seq = self.search_seq.wrapping_add(1);
        self.paste_seq = self.paste_seq.wrapping_add(1);
    }

    fn trigger_load(&mut self) -> Task<Message> {
        self.load_seq = self.load_seq.wrapping_add(1);
        let seq = self.load_seq;
        let loc = self.tabs.active().location.clone();
        let starred = self.prefs.starred.clone();
        self.loading = true;
        self.load_error = None;
        self.recursive_results = None;
        self.bump_entries_rev();

        let load_entries = Task::perform(fs::load_location(loc.clone(), starred), move |res| {
            Message::DirectoryLoaded(seq, loc, res)
        });

        let load_space = if let Some(dir) = self.tabs.active().location.as_dir() {
            Task::perform(fs::free_space(dir.to_path_buf()), move |bytes| {
                Message::FreeSpaceLoaded(seq, bytes)
            })
        } else {
            self.free_space = None;
            Task::none()
        };

        Task::batch([load_entries, load_space])
    }

    fn show_toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now() + Duration::from_millis(2800)));
    }

    fn with_window_id(
        &self,
        action: impl Fn(window::Id) -> Task<Message> + Send + 'static,
    ) -> Task<Message> {
        if let Some(id) = self.window_id {
            action(id)
        } else {
            window::latest().and_then(action)
        }
    }

    fn reload_settings(&mut self) {
        self.settings =
            Settings::parse(&std::fs::read_to_string(&self.config_path).unwrap_or_default());
        coquille_ui::style::set_font(self.settings.font());
        coquille_ui::shine::set_motion(self.settings.animations());
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Compositor(update) => {
                match update {
                    compositor::Update::Connected(sender) => {
                        self.link = Some(sender);
                        self.connected = true;
                    }
                    compositor::Update::Disconnected => {
                        self.link = None;
                        self.connected = false;
                        self.snapshot = None;
                    }
                    compositor::Update::Event(Event::State(snap)) => {
                        self.settings.theme = Some(snap.theme);
                        self.settings.accent = Some(snap.accent.clone());
                        self.snapshot = Some(snap);
                    }
                    compositor::Update::Event(Event::ConfigChanged) => self.reload_settings(),
                    compositor::Update::Event(Event::Brightness { .. } | Event::Media { .. })
                    | compositor::Update::Event(Event::ToggleLauncher { .. }) => {}
                }
                Task::none()
            }
            Message::WindowOpened(id) => {
                let first = self.window_id.is_none();
                self.window_id = Some(id);
                if !first {
                    return Task::none();
                }
                window::run(id, |window| {
                    use window::raw_window_handle::RawDisplayHandle;
                    match window.display_handle().map(|h| h.as_raw()) {
                        Ok(RawDisplayHandle::Wayland(handle)) => {
                            // SAFETY: `handle.display` is the live `wl_display` owned by
                            // the single application window. `exit_on_close_request` is
                            // `false` and `App` drops `dnd_guard` (stopping and joining
                            // all DnD threads) in `WindowClose`, `finish_picker`, and `Drop`
                            // before `window::close` / `iced::exit` destroys the display.
                            #[allow(unsafe_code)]
                            let foreign = unsafe { dnd::ForeignDisplay::new(handle.display) };
                            Some(foreign)
                        }
                        _ => None,
                    }
                })
                .map(Message::DisplayFound)
            }
            Message::WindowResized(size) => {
                self.window_size = size;
                Task::none()
            }
            Message::WindowDrag => self.with_window_id(window::drag),
            Message::WindowToggleMaximize => self.with_window_id(window::toggle_maximize),
            Message::WindowMinimize => self.with_window_id(|id| window::minimize(id, true)),
            Message::WindowClose => {
                self.dnd_guard = None;
                if self.picker.is_some() {
                    return self.finish_picker(false);
                }
                self.with_window_id(window::close)
            }
            Message::CursorMoved(pos) => {
                self.cursor = pos;
                let mut handoff = false;
                if let Some(drag) = &mut self.drag {
                    if !drag.active {
                        let dx = pos.x - drag.origin.x;
                        let dy = pos.y - drag.origin.y;
                        if (dx * dx + dy * dy).sqrt() >= 8.0 {
                            drag.active = true;
                            self.context_menu = None;
                            self.view_menu_open = false;
                        }
                    }
                    if drag.active {
                        let outside = pos.x <= 1.0
                            || pos.y <= 1.0
                            || pos.x >= self.window_size.width - 1.0
                            || pos.y >= self.window_size.height - 1.0;
                        if outside {
                            handoff = true;
                        }
                    }
                }
                if handoff {
                    self.handoff_external_drag();
                }
                Task::none()
            }
            Message::CursorLeft => {
                if self.active_drag().is_some() {
                    self.handoff_external_drag();
                }
                Task::none()
            }
            Message::ModifiersChanged(mods) => {
                self.modifiers = mods;
                Task::none()
            }
            Message::KeyPressed(key, mods) => self.handle_key(key, mods),
            Message::MouseBack => self.update(Message::Back),
            Message::MouseForward => self.update(Message::Forward),
            Message::DragEnter(target) => {
                if let Some(drag) = &mut self.drag
                    && drag.active
                {
                    let valid = match &target {
                        DropTarget::Directory(dir) => !drag.paths.iter().any(|p| p == dir),
                        DropTarget::Bookmark => drag.paths.iter().any(|p| p.is_dir()),
                        DropTarget::Trash => true,
                    };
                    if valid {
                        drag.hovered_target = Some(target);
                    }
                }
                Task::none()
            }
            Message::DragExit(target) => {
                if let Some(drag) = &mut self.drag
                    && drag.hovered_target.as_ref() == Some(&target)
                {
                    drag.hovered_target = None;
                }
                Task::none()
            }
            Message::MouseLeftReleased => {
                let Some(drag) = self.drag.take() else {
                    return Task::none();
                };
                if !drag.active {
                    if drag.was_multi_selected
                        && !self.modifiers.control()
                        && !self.modifiers.shift()
                    {
                        self.tabs.active_mut().select_single(drag.pressed_path);
                    }
                    return Task::none();
                }

                let Some(target) = drag.hovered_target else {
                    return Task::none();
                };
                let is_move = !self.modifiers.control();
                self.drop_on(target, drag.paths, is_move, None)
            }
            Message::DisplayFound(display) => {
                let Some(display) = display else {
                    return Task::none();
                };
                if self.dnd_guard.is_some() {
                    return Task::none();
                }
                // SAFETY: See `ForeignDisplay::new` in `WindowOpened`; `self.dnd_guard`
                // is dropped before closing the window or exiting.
                #[allow(unsafe_code)]
                let (stream, guard) = unsafe { dnd::listen(display.as_ptr()) };
                self.dnd_guard = Some(guard);
                Task::run(stream, Message::ExternalDrop)
            }
            Message::ExternalDrop(dnd::DropEvent::Hovered { x, y }) => {
                self.external_target_seq = self.external_target_seq.wrapping_add(1);
                if self.dialog.is_some() || self.context_menu.is_some() || self.view_menu_open {
                    self.external_drop_hover = false;
                    self.external_target = None;
                    return Task::none();
                }
                self.external_drop_hover = true;
                let seq = self.external_target_seq;
                view::drop_zone::find(self, Point::new(x, y))
                    .map(move |target| Message::ExternalTarget(seq, target))
            }
            Message::ExternalDrop(dnd::DropEvent::Action { is_move }) => {
                self.external_move = is_move;
                Task::none()
            }
            Message::ExternalTarget(seq, target) => {
                if self.external_drop_hover && seq == self.external_target_seq {
                    self.external_target = target;
                }
                Task::none()
            }
            Message::ExternalDrop(dnd::DropEvent::Left) => {
                self.external_target_seq = self.external_target_seq.wrapping_add(1);
                self.external_drop_hover = false;
                self.external_target = None;
                Task::none()
            }
            Message::ExternalDrop(dnd::DropEvent::Dropped {
                paths,
                is_move,
                completion,
            }) => {
                self.external_target_seq = self.external_target_seq.wrapping_add(1);
                self.external_drop_hover = false;
                if self.dialog.is_some() || self.context_menu.is_some() || self.view_menu_open {
                    self.external_target = None;
                    completion.finish(false);
                    return Task::none();
                }
                let target = self.external_target.take().or_else(|| {
                    let dir = self.tabs.active().location.as_dir()?;
                    Some(DropTarget::Directory(dir.to_path_buf()))
                });
                let Some(target) = target else {
                    completion.finish(false);
                    return Task::none();
                };
                debug!(
                    ?target,
                    count = paths.len(),
                    is_move,
                    "files dropped from another application"
                );
                self.drop_on(target, paths, is_move, Some(completion))
            }

            Message::Navigate(loc) => {
                self.context_menu = None;
                self.view_menu_open = false;
                self.editing_path = false;
                self.search_query.clear();
                self.recursive_results = None;
                self.invalidate_navigation_tasks();
                self.tabs.active_mut().navigate(loc);
                let scroll = self.reset_scroll();
                let load = self.trigger_load();
                Task::batch([scroll, load])
            }
            Message::Back => {
                self.context_menu = None;
                self.editing_path = false;
                if self.tabs.active_mut().go_back() {
                    self.invalidate_navigation_tasks();
                    let scroll = self.reset_scroll();
                    let load = self.trigger_load();
                    return Task::batch([scroll, load]);
                }
                Task::none()
            }
            Message::Forward => {
                self.context_menu = None;
                self.editing_path = false;
                if self.tabs.active_mut().go_forward() {
                    self.invalidate_navigation_tasks();
                    let scroll = self.reset_scroll();
                    let load = self.trigger_load();
                    return Task::batch([scroll, load]);
                }
                Task::none()
            }
            Message::Refresh => {
                self.context_menu = None;
                self.view_menu_open = false;
                let load_dir = self.trigger_load();
                let load_sb = self.reload_sidebar();
                Task::batch([load_dir, load_sb])
            }
            Message::OpenTab(loc) => {
                self.context_menu = None;
                self.invalidate_navigation_tasks();
                self.tabs.open_tab(loc);
                let scroll = self.reset_scroll();
                let load = self.trigger_load();
                Task::batch([scroll, load])
            }
            Message::SelectTab(id) => {
                self.context_menu = None;
                self.invalidate_navigation_tasks();
                self.tabs.active_id = id;
                let scroll = self.reset_scroll();
                let load = self.trigger_load();
                Task::batch([scroll, load])
            }
            Message::CloseTab(id) => {
                if self.tabs.close_tab(id) {
                    self.invalidate_navigation_tasks();
                    let scroll = self.reset_scroll();
                    let load = self.trigger_load();
                    return Task::batch([scroll, load]);
                }
                Task::none()
            }
            Message::TogglePathEdit => {
                self.editing_path = !self.editing_path;
                if self.editing_path {
                    self.path_input = self
                        .tabs
                        .active()
                        .location
                        .as_dir()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    return operation::focus(PATH_INPUT);
                }
                Task::none()
            }
            Message::PathInputChanged(val) => {
                self.path_input = val;
                Task::none()
            }
            Message::PathInputSubmit => {
                let raw = self.path_input.trim();
                let expanded = if let Some(rest) = raw.strip_prefix("~/") {
                    self.home
                        .as_ref()
                        .map(|h| h.join(rest))
                        .unwrap_or_else(|| PathBuf::from(raw))
                } else if raw == "~" {
                    self.home.clone().unwrap_or_else(|| PathBuf::from("/"))
                } else {
                    PathBuf::from(raw)
                };
                self.editing_path = false;
                if expanded.is_dir() {
                    self.update(Message::Navigate(Location::Directory(expanded)))
                } else {
                    self.show_toast(format!("Dossier introuvable : {}", expanded.display()));
                    Task::none()
                }
            }

            Message::SidebarLoaded(seq, data) => {
                if seq == self.sidebar_seq {
                    self.sidebar = data;
                }
                Task::none()
            }
            Message::ClickVolume(vol) => {
                if vol.mounted
                    && let Some(mp) = vol.mount_point
                {
                    return self.update(Message::Navigate(Location::Directory(mp)));
                }
                self.mounting_volume = Some(vol.label.clone());
                self.show_toast(format!("Montage de {}…", vol.label));
                Task::perform(volumes::mount_volume(vol), Message::VolumeMounted)
            }
            Message::VolumeMounted(res) => {
                self.mounting_volume = None;
                let reload_sb = self.reload_sidebar();
                match res {
                    Ok(mp) => {
                        self.show_toast("Volume monté");
                        let nav = self.update(Message::Navigate(Location::Directory(mp)));
                        Task::batch([reload_sb, nav])
                    }
                    Err(err) => {
                        self.show_toast(err);
                        reload_sb
                    }
                }
            }
            Message::EjectVolume(vol) => {
                let label = vol.label.clone();
                self.show_toast(format!("Éjection de {label}…"));
                Task::perform(volumes::unmount_volume(vol), move |res| {
                    Message::VolumeUnmounted(label, res)
                })
            }
            Message::VolumeUnmounted(label, res) => {
                let reload_sb = self.reload_sidebar();
                match res {
                    Ok(()) => {
                        self.show_toast(format!("{label} éjecté"));
                        if let Some(cur) = self.tabs.active().location.as_dir()
                            && !cur.exists()
                            && let Some(home) = self.home.clone()
                        {
                            let nav = self.update(Message::Navigate(Location::Directory(home)));
                            return Task::batch([reload_sb, nav]);
                        }
                    }
                    Err(err) => self.show_toast(err),
                }
                reload_sb
            }
            Message::AddBookmark(path) => {
                self.context_menu = None;
                Task::perform(volumes::add_bookmark(path), |res| {
                    Message::OpFinished("Signet ajouté".to_owned(), res)
                })
            }
            Message::RemoveBookmark(path) => {
                self.context_menu = None;
                Task::perform(volumes::remove_bookmark(path), |res| {
                    Message::OpFinished("Signet retiré".to_owned(), res)
                })
            }

            Message::DirectoryLoaded(seq, loc, res) => {
                if seq != self.load_seq || loc != self.tabs.active().location {
                    return Task::none();
                }
                self.loading = false;
                let mut count_task = Task::none();
                match res {
                    Ok(list) => {
                        if matches!(loc, Location::Directory(_)) {
                            let dirs: Vec<PathBuf> = list
                                .iter()
                                .filter(|e| e.is_dir && e.child_count.is_none())
                                .map(|e| e.path.clone())
                                .collect();
                            if !dirs.is_empty() {
                                count_task =
                                    Task::perform(fs::count_children(dirs), move |counts| {
                                        Message::ChildCountsLoaded(seq, counts)
                                    });
                            }
                        }
                        self.entries = list;
                        self.load_error = None;
                    }
                    Err(err) => {
                        self.entries.clear();
                        self.load_error = Some(err);
                    }
                }
                self.bump_entries_rev();
                count_task
            }
            Message::ChildCountsLoaded(seq, counts) => {
                if seq != self.load_seq || counts.is_empty() {
                    return Task::none();
                }
                let by_path: HashMap<PathBuf, usize> = counts.into_iter().collect();
                let mut changed = false;
                for entry in &mut self.entries {
                    if let Some(&count) = by_path.get(&entry.path)
                        && entry.child_count != Some(count)
                    {
                        entry.child_count = Some(count);
                        changed = true;
                    }
                }
                if changed {
                    self.bump_entries_rev();
                }
                Task::none()
            }
            Message::ContentScrolled(y, height) => {
                self.scroll_y = y.max(0.0);
                self.viewport_h = height.max(0.0);
                Task::none()
            }
            Message::FreeSpaceLoaded(seq, bytes) => {
                if seq == self.load_seq {
                    self.free_space = bytes;
                }
                Task::none()
            }

            Message::ToggleSearch => {
                self.search_open = !self.search_open;
                if !self.search_open {
                    self.search_seq = self.search_seq.wrapping_add(1);
                    self.search_query.clear();
                    self.recursive_results = None;
                    self.busy_task = None;
                    self.bump_entries_rev();
                    return Task::none();
                }
                operation::focus(SEARCH_INPUT)
            }
            Message::SearchChanged(q) => {
                self.search_query = q;
                if self.search_query.trim().is_empty() && self.recursive_results.take().is_some() {
                    self.bump_entries_rev();
                }
                Task::none()
            }
            Message::SearchRecursiveSubmit => {
                let q = self.search_query.trim().to_owned();
                if q.is_empty() {
                    if self.recursive_results.take().is_some() {
                        self.bump_entries_rev();
                    }
                    return Task::none();
                }
                let Some(root) = self.tabs.active().location.as_dir().map(Path::to_path_buf) else {
                    return Task::none();
                };
                self.search_seq = self.search_seq.wrapping_add(1);
                let seq = self.search_seq;
                self.busy_task = Some(format!("Recherche de « {q} »…"));
                let include_hidden = self.prefs.show_hidden;
                Task::perform(fs::search_recursive(root, q, include_hidden), move |res| {
                    Message::SearchLoaded(seq, res)
                })
            }
            Message::SearchLoaded(seq, res) => {
                if seq != self.search_seq {
                    return Task::none();
                }
                self.busy_task = None;
                match res {
                    Ok(list) => {
                        let n = list.len();
                        self.recursive_results = Some(list);
                        self.bump_entries_rev();
                        self.show_toast(format!("{n} résultat(s) trouvé(s)"));
                    }
                    Err(err) => self.show_toast(err),
                }
                Task::none()
            }

            Message::ToggleViewMode => {
                self.update_current_folder_view(|fv| {
                    fv.view = match fv.view {
                        ViewMode::List => ViewMode::Grid,
                        ViewMode::Grid => ViewMode::List,
                    };
                });
                self.reset_scroll()
            }
            Message::ToggleViewMenu => {
                self.view_menu_open = !self.view_menu_open;
                self.context_menu = None;
                Task::none()
            }
            Message::CloseOverlays => {
                self.view_menu_open = false;
                self.context_menu = None;
                Task::none()
            }
            Message::SetGroupBy(group_by) => {
                self.update_current_folder_view(|fv| fv.group_by = group_by);
                self.tabs.active_mut().collapsed_groups.clear();
                self.view_menu_open = false;
                self.reset_scroll()
            }
            Message::SetSortBy(sort_by) => {
                self.update_current_folder_view(|fv| {
                    if fv.sort_by == sort_by {
                        fv.sort_ascending = !fv.sort_ascending;
                    } else {
                        fv.sort_by = sort_by;
                        fv.sort_ascending = true;
                    }
                });
                self.reset_scroll()
            }
            Message::ToggleDirsFirst => {
                self.prefs.dirs_first = !self.prefs.dirs_first;
                self.save_prefs();
                Task::none()
            }
            Message::ToggleShowHidden => {
                self.prefs.show_hidden = !self.prefs.show_hidden;
                self.save_prefs();
                Task::none()
            }
            Message::SaveViewAsDefault => {
                let current = self.current_folder_view();
                self.prefs.defaults = current;
                self.save_prefs();
                self.view_menu_open = false;
                self.show_toast("Affichage enregistré par défaut");
                Task::none()
            }
            Message::ToggleGroupCollapse(key) => {
                self.tabs.active_mut().toggle_group(&key);
                Task::none()
            }
            Message::SelectGroup(key) => {
                let groups = self.groups();
                if let Some(group) = groups.iter().find(|g| g.key == key) {
                    let count = group.entries.len();
                    let label = group.label.as_deref().unwrap_or_default().to_owned();
                    let selected: HashSet<PathBuf> =
                        group.entries.iter().map(|e| e.path.clone()).collect();
                    drop(groups);
                    self.tabs.active_mut().selected = selected;
                    self.show_toast(format!(
                        "{count} élément(s) sélectionné(s) dans « {label} »"
                    ));
                }
                Task::none()
            }
            Message::ExpandAllGroups => {
                self.tabs.active_mut().collapsed_groups.clear();
                self.view_menu_open = false;
                Task::none()
            }

            Message::ClickEntry(path) => {
                self.context_menu = None;
                self.view_menu_open = false;
                let already_selected = self.tabs.active().selected.contains(&path);
                let was_multi = already_selected && self.tabs.active().selected.len() > 1;
                if self.modifiers.control() {
                    self.tabs.active_mut().toggle_select(path.clone());
                } else if self.modifiers.shift() {
                    let ordered: Vec<PathBuf> = self
                        .groups()
                        .iter()
                        .flat_map(|g| g.entries.iter())
                        .map(|e| e.path.clone())
                        .collect();
                    self.tabs.active_mut().select_range(&ordered, &path);
                } else if !was_multi {
                    self.tabs.active_mut().select_single(path.clone());
                }
                if self.tabs.active().location != Location::Trash {
                    let drag_paths: Vec<PathBuf> = if self.tabs.active().selected.contains(&path) {
                        self.tabs.active().selected.iter().cloned().collect()
                    } else {
                        vec![path.clone()]
                    };
                    let has_dir = drag_paths.iter().any(|p| p.is_dir());
                    self.cursor = last_cursor();
                    self.drag = Some(DragState {
                        paths: drag_paths,
                        has_dir,
                        pressed_path: path.clone(),
                        was_multi_selected: was_multi,
                        origin: self.cursor,
                        active: false,
                        hovered_target: None,
                    });
                }
                if let Some(picker) = &mut self.picker
                    && !path.is_dir()
                    && let Some(name) = path.file_name()
                {
                    picker.filename = name.to_string_lossy().into_owned();
                }
                Task::none()
            }
            Message::DoubleClickEntry(entry) => {
                self.drag = None;
                self.context_menu = None;
                if entry.is_dir {
                    return self.update(Message::Navigate(Location::Directory(entry.path)));
                }
                if self.picker.is_some() {
                    return self.update(Message::PickerAccept);
                }
                if let Err(err) = open::open_file(&entry.path) {
                    self.show_toast(err);
                }
                Task::none()
            }
            Message::MiddleClickEntry(entry) => {
                if entry.is_dir {
                    return self.update(Message::OpenTab(Location::Directory(entry.path)));
                }
                Task::none()
            }
            Message::RightClickEntry(entry) => {
                self.view_menu_open = false;
                if !self.tabs.active().selected.contains(&entry.path) {
                    self.tabs.active_mut().select_single(entry.path.clone());
                }
                self.cursor = last_cursor();
                self.context_menu = Some(ContextMenu {
                    position: self.cursor,
                    target: ContextTarget::Entry(entry),
                });
                Task::none()
            }
            Message::RightClickBackground => {
                self.view_menu_open = false;
                if self.tabs.active().location.as_dir().is_none() {
                    self.context_menu = None;
                    return Task::none();
                }
                self.cursor = last_cursor();
                self.context_menu = Some(ContextMenu {
                    position: self.cursor,
                    target: ContextTarget::Background,
                });
                Task::none()
            }
            Message::RightClickBookmark(path) => {
                self.view_menu_open = false;
                self.cursor = last_cursor();
                self.context_menu = Some(ContextMenu {
                    position: self.cursor,
                    target: ContextTarget::Bookmark(path),
                });
                Task::none()
            }
            Message::ToggleStar(path) => {
                let now_starred = self.prefs.toggle_star(&path);
                self.save_prefs();
                self.show_toast(if now_starred {
                    "Ajouté aux favoris"
                } else {
                    "Retiré des favoris"
                });
                if self.tabs.active().location == Location::Starred {
                    return self.trigger_load();
                }
                Task::none()
            }

            Message::OpenEntry(entry) => {
                self.context_menu = None;
                self.update(Message::DoubleClickEntry(entry))
            }
            Message::OpenTerminal(dir) => {
                self.context_menu = None;
                if let Err(err) = open::open_terminal(&dir) {
                    self.show_toast(err);
                }
                Task::none()
            }
            Message::CopyPath(path) => {
                self.context_menu = None;
                open::copy_path_text(path);
                self.show_toast("Chemin copié");
                Task::none()
            }
            Message::CopySelected => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                self.cut_paths.clear();
                let n = paths.len();
                self.show_toast(format!("{n} élément(s) copié(s)"));
                Task::perform(clipboard::write_files(paths, false), |res| {
                    if let Err(err) = res {
                        warn!(%err, "clipboard copy failed");
                    }
                    Message::Noop
                })
            }
            Message::CutSelected => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                self.cut_paths = paths.iter().cloned().collect();
                let n = paths.len();
                self.show_toast(format!("{n} élément(s) coupé(s)"));
                Task::perform(clipboard::write_files(paths, true), |res| {
                    if let Err(err) = res {
                        warn!(%err, "clipboard cut failed");
                    }
                    Message::Noop
                })
            }
            Message::Paste => {
                self.context_menu = None;
                let Some(dest) = self.tabs.active().location.as_dir().map(Path::to_path_buf) else {
                    return Task::none();
                };
                self.paste_seq = self.paste_seq.wrapping_add(1);
                let seq = self.paste_seq;
                Task::perform(clipboard::read_files(), move |clip| {
                    Message::ClipboardReadForPaste(seq, dest, clip)
                })
            }
            Message::ClipboardReadForPaste(seq, dest, clip) => {
                if seq != self.paste_seq
                    || self.tabs.active().location.as_dir() != Some(dest.as_path())
                {
                    return Task::none();
                }
                let Some(clip) = clip else {
                    self.show_toast("Aucun fichier dans le presse-papiers");
                    return Task::none();
                };
                let is_move = clip.is_cut;
                if is_move {
                    self.cut_paths.clear();
                }
                let label = if is_move {
                    "Déplacement en cours…"
                } else {
                    "Copie en cours…"
                };
                self.busy_task = Some(label.to_owned());
                let done_msg = if is_move {
                    "Déplacement terminé"
                } else {
                    "Copie terminée"
                };
                self.start_transfer(clip.paths, dest, is_move, done_msg.to_owned(), None)
            }
            Message::OpFinished(ok_msg, res) => {
                self.busy_task = None;
                self.transfer = None;
                match res {
                    Ok(()) => self.show_toast(ok_msg),
                    Err(err) => self.show_toast(err),
                }
                self.update(Message::Refresh)
            }
            Message::TrashSelected => {
                self.context_menu = None;
                if self.tabs.active().location == Location::Trash {
                    return self.update(Message::AskDeletePermanent);
                }
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                self.busy_task = Some("Déplacement vers la corbeille…".to_owned());
                Task::perform(ops::trash_entries(paths), |res| {
                    Message::OpFinished("Déplacé vers la corbeille".to_owned(), res.map(|_| ()))
                })
            }
            Message::RestoreSelected => {
                self.context_menu = None;
                let selected = &self.tabs.active().selected;
                let stems: Vec<String> = self
                    .entries
                    .iter()
                    .filter(|e| selected.contains(&e.path))
                    .filter_map(|e| e.trash_id.clone())
                    .collect();
                if stems.is_empty() {
                    return Task::none();
                }
                self.busy_task = Some("Restauration…".to_owned());
                Task::perform(ops::restore_from_trash(stems), |res| {
                    Message::OpFinished("Élément(s) restauré(s)".to_owned(), res.map(|_| ()))
                })
            }
            Message::AskEmptyTrash => {
                self.context_menu = None;
                self.dialog = Some(Dialog::ConfirmEmptyTrash);
                Task::none()
            }
            Message::EmptyTrash => {
                if !matches!(self.dialog.take(), Some(Dialog::ConfirmEmptyTrash)) {
                    return Task::none();
                }
                self.busy_task = Some("Vidage de la corbeille…".to_owned());
                Task::perform(ops::empty_trash(), |res| {
                    Message::OpFinished("Corbeille vidée".to_owned(), res)
                })
            }
            Message::AskDeletePermanent => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if !paths.is_empty() {
                    self.dialog = Some(Dialog::ConfirmDelete { paths });
                }
                Task::none()
            }
            Message::ConfirmDeletePermanent => {
                let Some(Dialog::ConfirmDelete { paths }) = self.dialog.take() else {
                    return Task::none();
                };
                self.busy_task = Some("Suppression définitive…".to_owned());
                Task::perform(ops::delete_permanently(paths), |res| {
                    Message::OpFinished("Supprimé définitivement".to_owned(), res.map(|_| ()))
                })
            }
            Message::ExtractArchive(archive, into_sub) => {
                self.context_menu = None;
                self.busy_task = Some("Extraction de l'archive…".to_owned());
                Task::perform(ops::extract_archive(archive, into_sub), |res| {
                    Message::OpFinished("Archive extraite".to_owned(), res.map(|_| ()))
                })
            }
            Message::CompressSelected(fmt) => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                self.busy_task = Some(format!("Compression ({})…", fmt.extension()));
                Task::perform(ops::compress_entries(paths, fmt), |res| {
                    Message::OpFinished("Archive créée".to_owned(), res.map(|_| ()))
                })
            }

            Message::OpenNewFolderDialog => {
                self.context_menu = None;
                if self.tabs.active().location.as_dir().is_some() {
                    self.dialog = Some(Dialog::NewFolder {
                        input: "Nouveau dossier".to_owned(),
                    });
                    return focus_dialog_input();
                }
                Task::none()
            }
            Message::OpenRenameDialog(entry) => {
                self.context_menu = None;
                self.dialog = Some(Dialog::Rename {
                    path: entry.path,
                    input: entry.name,
                });
                focus_dialog_input()
            }
            Message::DialogInputChanged(val) => {
                if let Some(Dialog::NewFolder { input } | Dialog::Rename { input, .. }) =
                    &mut self.dialog
                {
                    *input = val;
                }
                Task::none()
            }
            Message::DialogSubmit => {
                let Some(dialog) = self.dialog.take() else {
                    return Task::none();
                };
                match dialog {
                    Dialog::NewFolder { input } => {
                        let Some(parent) =
                            self.tabs.active().location.as_dir().map(Path::to_path_buf)
                        else {
                            return Task::none();
                        };
                        Task::perform(ops::create_folder(parent, input), |res| {
                            Message::OpFinished("Dossier créé".to_owned(), res.map(|_| ()))
                        })
                    }
                    Dialog::Rename { path, input } => {
                        Task::perform(ops::rename_entry(path, input), |res| {
                            Message::OpFinished("Élément renommé".to_owned(), res.map(|_| ()))
                        })
                    }
                    Dialog::ConfirmDelete { .. }
                    | Dialog::ConfirmEmptyTrash
                    | Dialog::Properties { .. } => Task::none(),
                }
            }
            Message::OpenProperties(entry) => {
                self.context_menu = None;
                let path = entry.path.clone();
                self.properties_seq = self.properties_seq.wrapping_add(1);
                let seq = self.properties_seq;
                self.dialog = Some(Dialog::Properties { entry, info: None });
                Task::perform(fs::compute_properties(path), move |res| {
                    Message::PropertiesLoaded(seq, res)
                })
            }
            Message::PropertiesLoaded(seq, res) => {
                if seq == self.properties_seq
                    && let Some(Dialog::Properties { info, .. }) = &mut self.dialog
                    && let Ok(loaded) = res
                {
                    *info = Some(loaded);
                }
                Task::none()
            }
            Message::ToggleExecutable(path, val) => {
                let p2 = path.clone();
                self.properties_seq = self.properties_seq.wrapping_add(1);
                let seq = self.properties_seq;
                Task::perform(
                    async move {
                        ops::set_executable(path, val).await?;
                        fs::compute_properties(p2).await
                    },
                    move |res| Message::PropertiesLoaded(seq, res),
                )
            }
            Message::CloseDialog => {
                self.properties_seq = self.properties_seq.wrapping_add(1);
                self.dialog = None;
                Task::none()
            }

            Message::PickerNameChanged(val) => {
                if let Some(p) = &mut self.picker {
                    p.filename = val;
                }
                Task::none()
            }
            Message::PickerFilterSelected(idx) => {
                if let Some(p) = &mut self.picker {
                    p.active_filter = Some(idx);
                }
                Task::none()
            }
            Message::PickerAccept => self.finish_picker(true),
            Message::PickerCancel => self.finish_picker(false),

            Message::ToastTick => {
                if let Some((_, expires)) = &self.toast
                    && Instant::now() >= *expires
                {
                    self.toast = None;
                }
                Task::none()
            }
            Message::ClearToast => {
                self.toast = None;
                Task::none()
            }
            Message::Noop => Task::none(),
            Message::Tick => {
                // Keep directory contents fresh without external watcher overhead.
                if self.dialog.is_none()
                    && self.context_menu.is_none()
                    && self.recursive_results.is_none()
                    && !self.loading
                {
                    debug!("periodic directory refresh");
                    return self.trigger_load();
                }
                Task::none()
            }
        }
    }

    fn finish_picker(&mut self, accepted: bool) -> Task<Message> {
        let Some(picker) = self.picker.clone() else {
            return Task::none();
        };
        let response = if !accepted {
            PickerResponse::cancelled()
        } else {
            let paths = match picker.request.mode {
                PickerMode::OpenDirectory => {
                    let selected_dirs: Vec<PathBuf> = self
                        .tabs
                        .active()
                        .selected
                        .iter()
                        .filter(|p| p.is_dir())
                        .cloned()
                        .collect();
                    if !selected_dirs.is_empty() {
                        selected_dirs
                    } else if let Some(cur) = self.tabs.active().location.as_dir() {
                        vec![cur.to_path_buf()]
                    } else {
                        Vec::new()
                    }
                }
                PickerMode::SaveFile => {
                    let name = picker.filename.trim();
                    if name.is_empty() {
                        self.show_toast("Veuillez saisir un nom de fichier.");
                        return Task::none();
                    }
                    if !crate::backend::portal::is_single_filename(name) {
                        self.show_toast("Nom de fichier invalide.");
                        return Task::none();
                    }
                    let Some(dir) = self.tabs.active().location.as_dir() else {
                        return Task::none();
                    };
                    vec![dir.join(name)]
                }
                PickerMode::SaveFiles => {
                    let Some(dir) = self.tabs.active().location.as_dir() else {
                        return Task::none();
                    };
                    let paths: Vec<PathBuf> = picker
                        .request
                        .save_files
                        .iter()
                        .filter(|n| crate::backend::portal::is_single_filename(n))
                        .map(|n| dir.join(n))
                        .collect();
                    if paths.is_empty() && !picker.request.save_files.is_empty() {
                        self.show_toast("Noms de fichiers invalides.");
                        return Task::none();
                    }
                    paths
                }
                PickerMode::OpenFile | PickerMode::OpenMultiple => {
                    let files: Vec<PathBuf> = self
                        .tabs
                        .active()
                        .selected
                        .iter()
                        .filter(|p| !p.is_dir())
                        .cloned()
                        .collect();
                    if files.is_empty() {
                        self.show_toast("Sélectionnez au moins un fichier.");
                        return Task::none();
                    }
                    if picker.request.mode == PickerMode::OpenFile {
                        vec![files[0].clone()]
                    } else {
                        files
                    }
                }
            };
            PickerResponse {
                code: 0,
                paths,
                selected_filter: picker.active_filter,
            }
        };

        self.dnd_guard = None;
        if let Ok(json) = serde_json::to_string(&response) {
            let _ = std::fs::write(&picker.response_path, json);
        }
        iced::exit()
    }

    fn handle_key(&mut self, key: Key, mods: Modifiers) -> Task<Message> {
        if key == Key::Named(Named::Escape) {
            if self.drag.is_some() {
                self.drag = None;
                return Task::none();
            }
            if self.dialog.is_some() {
                self.properties_seq = self.properties_seq.wrapping_add(1);
                self.dialog = None;
                return Task::none();
            }
            if self.context_menu.is_some() || self.view_menu_open {
                self.context_menu = None;
                self.view_menu_open = false;
                return Task::none();
            }
            if self.editing_path {
                self.editing_path = false;
                return Task::none();
            }
            if self.search_open {
                return self.update(Message::ToggleSearch);
            }
            if self.picker.is_some() {
                return self.update(Message::PickerCancel);
            }
            return Task::none();
        }

        // Do not hijack typing when an input modal or text field is active.
        if self.dialog.is_some() || self.editing_path || self.search_open {
            return Task::none();
        }

        if mods.control() {
            match &key {
                Key::Character(c) if c.eq_ignore_ascii_case("l") => {
                    return self.update(Message::TogglePathEdit);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("f") => {
                    return self.update(Message::ToggleSearch);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("h") => {
                    return self.update(Message::ToggleShowHidden);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("t") => {
                    let loc = self.tabs.active().location.clone();
                    return self.update(Message::OpenTab(loc));
                }
                Key::Character(c) if c.eq_ignore_ascii_case("w") => {
                    let id = self.tabs.active_id;
                    return self.update(Message::CloseTab(id));
                }
                Key::Character(c) if c.eq_ignore_ascii_case("r") => {
                    return self.update(Message::Refresh);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                    return self.update(Message::CopySelected);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("x") => {
                    return self.update(Message::CutSelected);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("v") => {
                    return self.update(Message::Paste);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("n") && mods.shift() => {
                    return self.update(Message::OpenNewFolderDialog);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("a") => {
                    let all: HashSet<PathBuf> =
                        self.visible_entries().into_iter().map(|e| e.path).collect();
                    self.tabs.active_mut().selected = all;
                    return Task::none();
                }
                Key::Named(Named::Tab) => {
                    self.tabs.cycle_next();
                    return self.trigger_load();
                }
                _ => {}
            }
        }

        if mods.alt() {
            match key {
                Key::Named(Named::ArrowLeft) => return self.update(Message::Back),
                Key::Named(Named::ArrowRight) => return self.update(Message::Forward),
                Key::Named(Named::ArrowUp) => {
                    if let Some(parent) = self
                        .tabs
                        .active()
                        .location
                        .as_dir()
                        .and_then(Path::parent)
                        .map(Path::to_path_buf)
                    {
                        return self.update(Message::Navigate(Location::Directory(parent)));
                    }
                }
                _ => {}
            }
        }

        match key {
            Key::Named(Named::F2) => {
                if let Some(path) = self.tabs.active().selected.iter().next().cloned()
                    && let Some(entry) = self.entries.iter().find(|e| e.path == path).cloned()
                {
                    return self.update(Message::OpenRenameDialog(entry));
                }
            }
            Key::Named(Named::F5) => return self.update(Message::Refresh),
            Key::Named(Named::Delete) => {
                if mods.shift() {
                    return self.update(Message::AskDeletePermanent);
                }
                return self.update(Message::TrashSelected);
            }
            Key::Named(Named::Enter) => {
                if let Some(path) = self.tabs.active().selected.iter().next().cloned()
                    && let Some(entry) = self.entries.iter().find(|e| e.path == path).cloned()
                {
                    return self.update(Message::DoubleClickEntry(entry));
                }
            }
            _ => {}
        }

        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = Vec::new();
        if let Some(socket) = coquille_ipc::socket_from_env() {
            subs.push(compositor::subscription(socket).map(Message::Compositor));
        }

        subs.push(iced::event::listen_with(|ev, status, id| match ev {
            iced::Event::Window(window::Event::Opened { .. }) => Some(Message::WindowOpened(id)),
            iced::Event::Window(window::Event::CloseRequested) => Some(Message::WindowClose),
            iced::Event::Window(window::Event::Resized(size)) => Some(Message::WindowResized(size)),
            iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
                record_cursor(position);
                None
            }
            iced::Event::Mouse(mouse::Event::CursorLeft) => Some(Message::CursorLeft),
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                Some(Message::MouseLeftReleased)
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => {
                Some(Message::MouseBack)
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Forward)) => {
                Some(Message::MouseForward)
            }
            iced::Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                Some(Message::ModifiersChanged(m))
            }
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if status == event::Status::Ignored || key == Key::Named(Named::Escape) =>
            {
                Some(Message::KeyPressed(key, modifiers))
            }
            _ => None,
        }));
        if self.drag.is_some() {
            subs.push(iced::event::listen_with(|event, _, _| match event {
                iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    record_cursor(position);
                    Some(Message::CursorMoved(position))
                }
                _ => None,
            }));
        }

        match &self.tabs.active().location {
            Location::Directory(dir) => {
                subs.push(
                    coquille_ui::watch::subscription(vec![dir.clone()], Duration::from_millis(200))
                        .map(|()| Message::Tick),
                );
            }
            Location::Trash => {
                subs.push(
                    coquille_ui::watch::subscription(
                        vec![fs::trash_dir().join("files")],
                        Duration::from_millis(200),
                    )
                    .map(|()| Message::Tick),
                );
            }
            Location::Recent => {
                if let Some(dir) = fs::recent_dir() {
                    subs.push(
                        coquille_ui::watch::subscription(vec![dir], Duration::from_millis(500))
                            .map(|()| Message::Tick),
                    );
                }
            }
            Location::Starred => {
                subs.push(iced::time::every(Duration::from_secs(30)).map(|_| Message::Tick));
            }
        }
        if self.transfer.is_some() {
            // Redraws the progress bar of the running transfer.
            subs.push(iced::time::every(Duration::from_millis(200)).map(|_| Message::Noop));
        }
        if self.toast.is_some() {
            subs.push(iced::time::every(Duration::from_millis(300)).map(|_| Message::ToastTick));
        }

        Subscription::batch(subs)
    }

    /// Hands an active internal drag off to the coquille compositor as a native
    /// Wayland `wl_data_device` drag-and-drop so any application can receive it.
    fn handoff_external_drag(&mut self) {
        let Some(link) = &self.link else {
            return;
        };
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.active || drag.paths.is_empty() {
            return;
        }
        let is_dir = drag.has_dir && drag.paths.len() == 1;
        let _ = link.send(Command::StartFileDrag {
            paths: drag.paths,
            copy: self.modifiers.control(),
            is_dir,
        });
    }

    /// Returns whether an internal drag operation is actively in flight.
    pub fn active_drag(&self) -> Option<&DragState> {
        self.drag.as_ref().filter(|d| d.active)
    }

    /// Returns whether `target` is currently highlighted as the active drop target.
    pub fn is_drop_hovered(&self, target: &DropTarget) -> bool {
        let internal = self.active_drag().and_then(|d| d.hovered_target.as_ref());
        let external = self
            .external_target
            .as_ref()
            .filter(|_| self.external_drop_hover);
        internal.or(external).is_some_and(|t| t == target)
    }

    /// Drops `paths` on `target`: into a folder (moved or copied), into
    /// the Trash, or among the bookmarks.
    /// Runs a copy or move whose progress the status bar follows.
    fn start_transfer(
        &mut self,
        paths: Vec<PathBuf>,
        dest: PathBuf,
        is_move: bool,
        done: String,
        completion: Option<dnd::DropCompletion>,
    ) -> Task<Message> {
        let progress = ops::ProgressHandle::default();
        self.transfer = Some(progress.clone());
        Task::perform(
            ops::transfer_entries(paths, dest, is_move, progress),
            move |r| {
                if let Some(completion) = completion {
                    completion.finish(r.is_ok());
                }
                Message::OpFinished(done, r.map(|_| ()))
            },
        )
    }

    fn drop_on(
        &mut self,
        target: DropTarget,
        paths: Vec<PathBuf>,
        is_move: bool,
        completion: Option<dnd::DropCompletion>,
    ) -> Task<Message> {
        match target {
            DropTarget::Directory(dest) => {
                // Already there, or into itself: nothing to do.
                let paths: Vec<PathBuf> = paths
                    .into_iter()
                    .filter(|p| p.parent() != Some(dest.as_path()) && !dest.starts_with(p))
                    .collect();
                if paths.is_empty() {
                    if let Some(completion) = completion {
                        completion.finish(false);
                    }
                    return Task::none();
                }
                let count = paths.len();
                let label = DropTarget::Directory(dest.clone()).label();
                self.busy_task = Some(if is_move {
                    format!("Déplacement de {count} élément(s) vers {label}…")
                } else {
                    format!("Copie de {count} élément(s) vers {label}…")
                });
                let done = if is_move {
                    format!("{count} élément(s) déplacé(s) dans {label}")
                } else {
                    format!("{count} élément(s) copié(s) dans {label}")
                };
                self.start_transfer(paths, dest, is_move, done, completion)
            }
            DropTarget::Trash => {
                let count = paths.len();
                self.busy_task = Some("Déplacement vers la corbeille…".to_owned());
                Task::perform(ops::trash_entries(paths), move |r| {
                    if let Some(completion) = completion {
                        completion.finish(r.is_ok());
                    }
                    Message::OpFinished(
                        format!("{count} élément(s) mis à la corbeille"),
                        r.map(|_| ()),
                    )
                })
            }
            DropTarget::Bookmark => {
                let dirs: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_dir()).collect();
                if dirs.is_empty() {
                    if let Some(completion) = completion {
                        completion.finish(false);
                    }
                    return Task::none();
                }
                Task::perform(
                    async move {
                        for d in dirs {
                            volumes::add_bookmark(d).await?;
                        }
                        Ok(())
                    },
                    move |r| {
                        if let Some(completion) = completion {
                            // Never confirm a Move onto bookmarks so the source keeps the folder.
                            completion.finish(r.is_ok() && !is_move);
                        }
                        Message::OpFinished("Signet ajouté".to_owned(), r)
                    },
                )
            }
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        view::window(self)
    }

    pub fn style(&self, _theme: &iced::Theme) -> iced::theme::Style {
        let palette = self.palette();
        let connected = self.connected || coquille_ipc::socket_from_env().is_some();
        iced::theme::Style {
            background_color: view::backdrop(palette, connected),
            text_color: palette.text,
        }
    }

    pub fn iced_theme(&self) -> iced::Theme {
        if self.theme().is_dark() {
            iced::Theme::Dark
        } else {
            iced::Theme::Light
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.dnd_guard = None;
    }
}

/// Focuses the text field of the open dialog and selects its text, so the
/// user can type the name right away.
fn focus_dialog_input<T: Send + 'static>() -> Task<T> {
    Task::batch([
        operation::focus(crate::view::DIALOG_INPUT),
        operation::select_all(crate::view::DIALOG_INPUT),
    ])
}
