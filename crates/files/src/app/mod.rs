//! Elm application state, messages, keyboard/mouse shortcuts, and async task
//! orchestration for `coquille-files`. `update` hands each message to the
//! module of its part: `events`, `drag`, `navigation`, `listing`, `entries`
//! and `dialogs`; `keys` holds the shortcuts.

mod dialogs;
mod drag;
mod entries;
mod events;
pub mod jobs;
mod keys;
mod listing;
mod navigation;

pub use drag::{DragState, DropTarget};
use jobs::JobKind;
use listing::GroupsCacheKey;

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
    /// The window lost the keyboard focus (Alt+Tab to another window):
    /// an ongoing drag is handed to the compositor, as when the pointer
    /// leaves the window.
    WindowUnfocused,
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
    /// Measures the current directory, only when asked: the walk can be long.
    ComputeDiskUsage,
    DiskUsageLoaded(u64, Option<u64>),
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
    /// A job of the sidebar operations list ended: success or error message.
    JobFinished(u64, Result<String, String>),
    CancelJob(u64),
    DismissJob(u64),
    ClearFinishedJobs,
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
    /// Directory whose disk usage was asked for.
    pub disk_usage_dir: Option<PathBuf>,
    /// Space taken on disk by `disk_usage_dir` (recursive).
    pub disk_usage: Option<u64>,
    /// A disk-usage walk is running for `disk_usage_dir`.
    pub disk_usage_pending: bool,
    /// Number of the current disk-usage request; a walk with another one stops.
    pub disk_usage_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,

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
    /// File operations listed at the bottom of the sidebar.
    pub jobs: jobs::Jobs,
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
            disk_usage_dir: None,
            disk_usage: None,
            disk_usage_pending: false,
            disk_usage_seq: std::sync::Arc::default(),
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
            jobs: jobs::Jobs::default(),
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

    fn reload_settings(&mut self) {
        self.settings =
            Settings::parse(&std::fs::read_to_string(&self.config_path).unwrap_or_default());
        coquille_ui::style::set_font(self.settings.font());
        coquille_ui::shine::set_motion(self.settings.animations());
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            message @ (Message::Compositor { .. }
            | Message::WindowOpened { .. }
            | Message::WindowResized { .. }
            | Message::WindowDrag
            | Message::WindowToggleMaximize
            | Message::WindowMinimize
            | Message::WindowClose
            | Message::CursorMoved { .. }
            | Message::CursorLeft
            | Message::WindowUnfocused
            | Message::ModifiersChanged { .. }
            | Message::KeyPressed { .. }
            | Message::MouseBack
            | Message::MouseForward) => self.update_window(message),
            message @ (Message::DragEnter { .. }
            | Message::DragExit { .. }
            | Message::MouseLeftReleased
            | Message::DisplayFound { .. }
            | Message::ExternalDrop { .. }
            | Message::ExternalTarget { .. }) => self.update_drag(message),
            message @ (Message::Navigate { .. }
            | Message::Back
            | Message::Forward
            | Message::Refresh
            | Message::OpenTab { .. }
            | Message::SelectTab { .. }
            | Message::CloseTab { .. }
            | Message::TogglePathEdit
            | Message::PathInputChanged { .. }
            | Message::PathInputSubmit
            | Message::SidebarLoaded { .. }
            | Message::ClickVolume { .. }
            | Message::VolumeMounted { .. }
            | Message::EjectVolume { .. }
            | Message::VolumeUnmounted { .. }
            | Message::AddBookmark { .. }
            | Message::RemoveBookmark { .. }
            | Message::DirectoryLoaded { .. }
            | Message::ChildCountsLoaded { .. }
            | Message::ContentScrolled { .. }
            | Message::FreeSpaceLoaded { .. }
            | Message::ComputeDiskUsage
            | Message::DiskUsageLoaded { .. }) => self.update_navigation(message),
            message @ (Message::ToggleSearch
            | Message::SearchChanged { .. }
            | Message::SearchRecursiveSubmit
            | Message::SearchLoaded { .. }
            | Message::ToggleViewMode
            | Message::ToggleViewMenu
            | Message::CloseOverlays
            | Message::SetGroupBy { .. }
            | Message::SetSortBy { .. }
            | Message::ToggleDirsFirst
            | Message::ToggleShowHidden
            | Message::SaveViewAsDefault
            | Message::ToggleGroupCollapse { .. }
            | Message::SelectGroup { .. }
            | Message::ExpandAllGroups) => self.update_listing(message),
            message @ (Message::ClickEntry { .. }
            | Message::DoubleClickEntry { .. }
            | Message::MiddleClickEntry { .. }
            | Message::RightClickEntry { .. }
            | Message::RightClickBackground
            | Message::RightClickBookmark { .. }
            | Message::ToggleStar { .. }
            | Message::OpenEntry { .. }
            | Message::OpenTerminal { .. }
            | Message::CopyPath { .. }
            | Message::CopySelected
            | Message::CutSelected
            | Message::Paste
            | Message::ClipboardReadForPaste { .. }
            | Message::OpFinished { .. }
            | Message::JobFinished { .. }
            | Message::CancelJob { .. }
            | Message::DismissJob { .. }
            | Message::ClearFinishedJobs
            | Message::TrashSelected
            | Message::RestoreSelected
            | Message::AskEmptyTrash
            | Message::EmptyTrash
            | Message::AskDeletePermanent
            | Message::ConfirmDeletePermanent
            | Message::ExtractArchive { .. }
            | Message::CompressSelected { .. }) => self.update_entries(message),
            message @ (Message::OpenNewFolderDialog
            | Message::OpenRenameDialog { .. }
            | Message::DialogInputChanged { .. }
            | Message::DialogSubmit
            | Message::OpenProperties { .. }
            | Message::PropertiesLoaded { .. }
            | Message::ToggleExecutable { .. }
            | Message::CloseDialog
            | Message::PickerNameChanged { .. }
            | Message::PickerFilterSelected { .. }
            | Message::PickerAccept
            | Message::PickerCancel
            | Message::ToastTick
            | Message::ClearToast
            | Message::Noop
            | Message::Tick) => self.update_dialogs(message),
        }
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
            iced::Event::Window(window::Event::Unfocused) => Some(Message::WindowUnfocused),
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
        if self.jobs.running_count() > 0 {
            // Redraws the progress of the running operations.
            subs.push(iced::time::every(Duration::from_millis(200)).map(|_| Message::Noop));
        }
        if self.toast.is_some() {
            subs.push(iced::time::every(Duration::from_millis(300)).map(|_| Message::ToastTick));
        }
        if self.disk_usage_pending {
            // Redraws the status-bar spinner.
            subs.push(iced::time::every(Duration::from_millis(300)).map(|_| Message::Noop));
        }

        Subscription::batch(subs)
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
