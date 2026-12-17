//! The state of the dock, shared by its surfaces (the side bars, their
//! menus, the launchers, the popovers, the notifications), and everything
//! that changes it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate};
use coquille_ipc::{Command, Event, GlassShape, MediaKey, ScreenshotTarget, Snapshot};
use coquille_model::OutputRole;
use iced::widget::operation;
use iced::{Color, Element, Size, Subscription, Task, keyboard, window};
#[cfg(target_os = "linux")]
use iced_layershell::to_layer_message;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, info, warn};

use crate::surfaces::{self, OutputTarget, PopupSpec, SurfaceRole, SurfaceSpec};

use crate::backend::{
    self, Audio, Backend, Request, SessionAction, Switch, compositor,
    foundry::{self, FoundryError},
    mock, services,
    tasks::{self, TasksError},
};
use crate::config::{self, Config};
use crate::model::bar::{self, Click, Entry, MenuAction};
use crate::model::battery::{self, Alert, Battery, Charge};
use crate::model::gdrive::{Gdrive, GdriveState};
use crate::model::launcher;
use crate::model::mixer::{self, Volumes};
use crate::model::notify::{
    CloseReason, Icon as NoticeIcon, MAX_VISIBLE, Notice, NotifyState, ToastGeometry,
    ToastSurfacePlan, toast_geometry, toast_surface_plan,
};
use crate::model::osd::{self, Osd, Reading};
use crate::model::syncthing::Syncthing;
use crate::model::tray::TrayItem;
use crate::model::widgets::{
    DailyTask, DailyTasksStatus, GameNotes, ProjectTask, ProjectTasksStatus, StartedGame,
    WidgetsState,
};
use crate::model::{Identity, Side, identify, identify_with_game, index_games, steam_app_id};
use crate::steam::{self, Game};
use crate::ui;
use crate::ui::icons::{self, IconStyle, Icons};
use crate::ui::style::{Palette, parse_color};
use coquille_apps::{App, Catalog};

/// How often the cards of the launcher are fetched again: checked at each
/// tick of the clock, once a minute, which may come a hair early.
const WIDGETS_REFRESH: Duration = Duration::from_secs(59);
/// Upper bound on cached window/favorite `Identity` lookups between reloads.
const MAX_IDENTITY_CACHE: usize = 512;

/// How the dock was started.
#[derive(Debug, Clone)]
pub struct Options {
    /// The backends that are the real ones; the others are simulated.
    pub real: Vec<Backend>,
    /// The output to show on when the compositor does not say.
    pub output: Option<String>,
    pub config: PathBuf,
    /// Where the volumes of applications are kept.
    pub state_dir: PathBuf,
    /// Open the launcher at once (to capture it without a click).
    pub launcher: bool,
    /// Open the control center and its mixer at once (to capture them
    /// without a click).
    pub mixer: bool,
}

impl Options {
    pub fn is_real(&self, backend: Backend) -> bool {
        self.real.contains(&backend)
    }
}

/// A favorite being dragged along the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drag {
    /// Where the favorite is now.
    pub at: usize,
    /// It left its place: the release is not a click.
    pub moved: bool,
}

/// The layer-shell names of the panels of the dock.
const BAR_NAMESPACE: &str = "coquille-dock";
const TOASTS_NAMESPACE: &str = "coquille-toasts";
const OSD_NAMESPACE: &str = "coquille-osd";
const HOME_NAMESPACE: &str = "coquille-home";
const LAUNCHER_NAMESPACE: &str = "coquille-launcher";
const CONTROLS_NAMESPACE: &str = "coquille-controls";

/// The side bar of a screen: every screen has one, on its left or its
/// right edge, from top to bottom.
pub struct BarState {
    pub id: window::Id,
    pub screen: OutputRole,
    pub output_name: Option<String>,
    pub side: Side,
    /// What it shows: the same applications on every bar, but "here" is
    /// its own screen.
    pub entries: Vec<Entry>,
    /// The size of its surface.
    size: (u32, u32),
    pub hover_entry: Option<usize>,
    pub hover_tray: Option<usize>,
}

impl BarState {
    /// How many of its entries are favorites; they come first.
    pub fn pinned(&self) -> usize {
        self.entries.iter().filter(|entry| entry.pinned).count()
    }
}

/// The launcher opened over the window of its screen, while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct Launcher {
    pub id: window::Id,
    /// The screen it is on.
    pub screen: OutputRole,
    pub query: String,
    /// The page of the grid of applications, from 0.
    pub page: usize,
    /// The size of the screen it is on, once the surface says.
    pub surface: Option<Size>,
}

/// Which popover is open beside the side bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopoverKind {
    Notifications,
    Controls,
    /// The month calendar, opened from the clock.
    Calendar,
}

/// The notifications or the control center, beside the side bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Popover {
    pub id: window::Id,
    pub screen: OutputRole,
    pub side: Side,
    pub kind: PopoverKind,
    pub mixer: bool,
    pub confirm: Option<SessionAction>,
    pub screenshot_prompt: bool,
    pub note: Option<String>,
    /// The first day of the month the calendar shows.
    pub month: NaiveDate,
}

/// The launcher always there (`Layer::Bottom`) on a screen without window.
#[derive(Debug, Clone, PartialEq)]
pub struct Home {
    pub id: window::Id,
    pub screen: OutputRole,
    pub output_name: Option<String>,
    pub query: String,
    pub page: usize,
    pub surface: Option<Size>,
}

/// Overlay of the toasts on screen, in the bottom corner on one bar's side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToastSurface {
    pub id: window::Id,
    pub screen: OutputRole,
    pub side: Side,
    pub geometry: ToastGeometry,
    /// How many capsules it shows: the newest that fit.
    pub shown: usize,
}

/// A switch of the control center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Network,
    Bluetooth,
    DoNotDisturb,
    NightLight,
}

/// Catalog, Steam library, playtimes, and persisted dock state read off the UI
/// thread during startup so bars and `coquille-home` open without waiting on disk.
#[derive(Debug, Clone)]
pub struct StartupData {
    installed: u64,
    catalog: Catalog,
    games: Vec<Game>,
    playtimes: HashMap<u64, u32>,
    game_notes: GameNotes,
    volumes: Volumes,
}

#[cfg_attr(target_os = "linux", to_layer_message(multi))]
#[derive(Debug, Clone)]
pub enum Message {
    /// Once a second: the clock.
    Tick,
    Compositor(compositor::Update),
    Backend(backend::Update),
    IconsLoaded(Icons),
    StartupLoaded(Box<StartupData>),
    /// The applications and the games read again, and the summary of what
    /// was installed they were read for.
    Installed(u64, Catalog, Vec<Game>),
    Window(window::Id, window::Event),
    Closed(window::Id),
    /// What happens on a bar says which bar.
    EntryHover(window::Id, Option<usize>),
    EntryPress(window::Id, usize),
    EntryRelease(window::Id, usize),
    EntryMiddle(window::Id, usize),
    EntryMenu(window::Id, usize),
    /// What happens on the system tray.
    TrayHover(window::Id, Option<usize>),
    TrayClick(String),
    TrayMiddle(String),
    TrayMenu(window::Id, usize),
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    TrayMenuItemClick {
        address: String,
        menu_path: String,
        id: i32,
    },
    /// Opens or closes the launcher, on this screen if it can be.
    Launcher(Option<OutputRole>),
    Menu(MenuAction),
    Key(keyboard::Event),
    CloseLauncher,
    ToggleMixer,
    Toggle(Toggle),
    Volume(f32),
    VolumeMute,
    SelectOutput(String),
    Brightness(f32),
    StreamVolume(String, f32),
    StreamMute(String),
    Session(SessionAction),
    /// Locks the session immediately without a destructive confirmation dialog.
    LockSession,
    Confirm(bool),
    /// A session action did not go through: why.
    SessionRefused(String),
    ScreenshotMenu,
    Screenshot(ScreenshotTarget),
    CancelScreenshot,
    Settings,
    /// The close button of a toast, or of a line of history.
    NoticeDismiss(u32),
    /// A click on a toast or a line of history: its default action, or
    /// its application's window.
    NoticeOpen(u32),
    /// One of the buttons of a toast.
    NoticeAction {
        id: u32,
        key: String,
    },
    /// Time to hide the toasts whose timeout has elapsed.
    ExpireToasts,
    /// Time to hide the indicator of the hardware keys, if its time is up.
    ExpireOsd,
    /// « Tout effacer » in the control center.
    ClearNotices,
    /// Opens or closes the notifications or the control center of a screen.
    PopoverToggle(OutputRole, PopoverKind),
    ClosePopover,
    /// Moves the calendar by some months; 0 comes back to this month.
    CalendarMonth(i32),
    /// The layout button of a side bar: forces QWERTY, or gives the usual
    /// layout back.
    ToggleQwerty,
    /// The search of a launcher changed (`None`: the one over a window,
    /// `Some`: the one always there on that screen).
    Query(Option<OutputRole>, String),
    /// Enter in the search of a launcher.
    Submit(Option<OutputRole>),
    /// Jump to a page of the grid of applications of a launcher.
    Page(Option<OutputRole>, usize),
    /// Turn the page of the grid forward (`true`) or backward (`false`).
    TurnPage(Option<OutputRole>, bool),
    /// Show a page of the « Jeux » or « Agenda » card of the launcher.
    CardPage(crate::ui::cards::CardKind, usize),
    /// Start or bring an application from the grid onto a screen.
    LaunchApp(OutputRole, String),
    /// The menu of an application of the grid.
    AppMenu(window::Id, OutputRole, String),
    /// Guard timeout clearing a stuck popup from `closing_popups` if `Closed` is lost.
    PopupCloseTimeout(window::Id),
    /// Toggle a « Vie quotidienne » task of the launcher.
    DailyTaskToggle(String),
    /// Start inline editing of a game's personal comment on `target` launcher.
    GameNoteEdit(Option<OutputRole>, String, String),
    /// Update draft text while editing a game's personal comment.
    GameNoteDraft(String),
    /// Commit and persist the edited game comment.
    GameNoteSave,
    /// Cancel inline editing of a game comment.
    GameNoteCancel,
    /// Launch a game from its card in the launcher.
    LaunchGame(String),
    /// Refresh daily tasks from the remote API.
    RefreshDailyTasks,
    /// Result of fetching daily tasks from the remote API.
    DailyTasksLoaded(u64, Result<Vec<DailyTask>, TasksError>),
    /// Refresh project tickets from Kama-Foundry.
    RefreshProjectTasks,
    /// Result of fetching project tickets from Kama-Foundry.
    ProjectTasksLoaded(u64, Result<Vec<ProjectTask>, FoundryError>),
    /// External-service API tokens loaded from the platform secret store.
    TokensLoaded(coquille_ui::secrets::Tokens),
    /// Open a Kama-Foundry ticket URL in the default browser.
    OpenProjectTask(String),
    /// Open an external URL in the default browser.
    OpenExternalUrl(String),
    /// Open the local Syncthing Web UI in the default browser.
    OpenSyncthing,
    /// Mount Google Drive if unmounted, or open its mount point in the file manager.
    OpenGdrive,
}

/// An audio output sink choice displayed in the launcher selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputChoice {
    pub name: String,
    pub label: String,
}

impl std::fmt::Display for OutputChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

enum PendingPopup {
    Entry {
        spec: PopupSpec,
        bar_id: window::Id,
        key: String,
    },
    Tray {
        spec: PopupSpec,
        bar_id: window::Id,
        address: String,
    },
    /// The menu of an application of the grid of a launcher.
    App {
        spec: PopupSpec,
        surface_id: window::Id,
        key: String,
        entry: Box<Entry>,
    },
}

pub struct Dock {
    pub options: Options,
    pub config: Config,
    pub catalog: Catalog,
    /// The applications of the launcher, from A to Z.
    pub apps: Vec<App>,
    /// Pre-folded search strings parallel to [`Self::apps`].
    apps_folded: Vec<String>,
    pub games: Vec<Game>,
    /// `steam_id -> index` in [`Self::games`].
    games_by_id: HashMap<u64, usize>,
    /// Memoized [`Self::identify`] lookups, cleared when installed apps or games change.
    identities: RefCell<HashMap<String, Identity>>,
    /// Cached « Jeux » card entries for the current UTC minute.
    started_games_cache: RefCell<Option<(i64, Rc<Vec<StartedGame>>)>>,
    /// What was installed when `catalog` and `games` were read, summed up.
    installed: u64,
    /// Whether the initial asynchronous [`StartupData`] load has completed.
    startup_loaded: bool,
    /// Fingerprint emitted by the watcher before [`Self::startup_loaded`].
    pending_installed: Option<u64>,
    pub icons: Icons,
    /// What the icons last asked for were chosen from.
    icon_style: IconStyle,
    pub snapshot: Snapshot,
    link: Option<UnboundedSender<Command>>,
    /// The liquid glass last told to the compositor, by panel and screen.
    glass_told: HashMap<(&'static str, OutputRole), Vec<GlassShape>>,
    links: HashMap<Backend, UnboundedSender<Request>>,
    /// The bars shown, one per screen that has a dock.
    pub bars: Vec<BarState>,
    pub unread: Vec<(String, u32)>,
    pub now: DateTime<Local>,
    pub user: String,

    pub drag: Option<Drag>,
    /// The menu, with the bar or launcher it opened from and the key of its
    /// application, plus the entry made up for an application of the grid.
    pub menu: Option<(window::Id, window::Id, String, Option<Entry>)>,
    pub tray: Vec<TrayItem>,
    pub tray_menu: Option<(window::Id, window::Id, String)>,
    /// Popups whose close was requested and whose `Closed` event has not arrived yet.
    closing_popups: Vec<(window::Id, Instant)>,
    /// Next popup to open once every closing popup has been destroyed.
    pending_popup: Option<PendingPopup>,
    pub launcher: Option<Launcher>,
    pub toasts: Option<ToastSurface>,
    /// The indicator of the hardware keys (volume, mute, brightness).
    pub osd: Option<Osd>,
    /// Its surface, and the screen it is on.
    osd_surface: Option<(window::Id, OutputRole)>,

    pub audio: Audio,
    /// When the user last moved a volume slider, to ignore stale snapshots in flight.
    audio_changed_at: Option<Instant>,
    pub levels: HashMap<u32, f32>,
    volumes: Volumes,
    pub network: Switch,
    pub bluetooth: Switch,
    pub brightness: Option<f32>,
    /// A laptop's battery; `None` on a desktop.
    pub battery: Option<Battery>,
    /// Local Syncthing status (indicator in the pill of the bar, card in the
    /// control center).
    pub syncthing: Syncthing,
    /// Google Drive rclone mount status (indicator in the pill of the bar,
    /// tile in the control center).
    pub gdrive: Gdrive,
    pub do_not_disturb: bool,
    pub night_light: bool,
    pub notify: NotifyState,
    pub playtimes: HashMap<u64, u32>,
    pub widgets: WidgetsState,
    /// Inline game note editor: `(game_key, draft_text)`.
    pub editing_game: Option<(Option<OutputRole>, String, String)>,
    /// Current page of the « Jeux » card.
    pub games_page: usize,
    /// Current page of the « Agenda » card.
    pub calendar_page: usize,
    pub popover: Option<Popover>,
    pub homes: Vec<Home>,
    pub tasks_fetching: bool,
    tasks_fetch_seq: u64,
    last_tasks_fetch: Option<Instant>,
    pub foundry_fetching: bool,
    foundry_fetch_seq: u64,
    last_foundry_fetch: Option<Instant>,
    ticks: u64,
}

impl Dock {
    pub fn new(options: Options) -> (Self, Task<Message>) {
        // Start with an empty catalog/library so layer surfaces open right away;
        // `.desktop` entries, Steam manifests, `localconfig.vdf`, notes, and
        // saved volumes are loaded asynchronously in `load_startup`.
        let catalog = Catalog::default();
        let games = Vec::new();
        let playtimes = HashMap::new();
        let mut config = read_config(&options.config, &catalog, &games);
        let real_compositor = options.is_real(Backend::Compositor);
        let legacy_tokens = coquille_ui::secrets::Tokens {
            tasks: config.tasks_token.take(),
            foundry: config.foundry_token.take(),
        };
        if !real_compositor {
            // Mock mode never hits remote endpoints or mutates the user's keyring/config.
            config.tasks_token = None;
            config.foundry_token = None;
        }
        let mut widgets = WidgetsState::mock_default(GameNotes::default());
        if real_compositor {
            widgets.daily_tasks.clear();
            widgets.daily_tasks_status = if legacy_tokens.tasks.is_some() {
                DailyTasksStatus::Loading
            } else {
                DailyTasksStatus::MissingToken
            };
            widgets.project_tasks.clear();
            widgets.project_tasks_status = if legacy_tokens.foundry.is_some() {
                ProjectTasksStatus::Loading
            } else {
                ProjectTasksStatus::MissingToken
            };
        }
        let apps = Vec::new();
        let apps_folded = Vec::new();
        let games_by_id = HashMap::new();
        let theme = config.theme.unwrap_or_default();
        let icon_style = icons::style(theme, config.accent.as_deref().unwrap_or_default());
        let simulated = |backend| !options.is_real(backend);
        let snapshot = if simulated(Backend::Compositor) {
            let mut snapshot = mock::snapshot(theme, &config.favorites);
            snapshot.accent = config.accent.clone().unwrap_or_default();
            snapshot
        } else {
            Snapshot::default()
        };
        let volumes = Volumes::default();
        let state_dir = options.state_dir.clone();

        let mut dock = Self {
            audio: if simulated(Backend::Audio) {
                mock::audio(&config.favorites)
            } else {
                Audio::default()
            },
            network: if simulated(Backend::Network) {
                mock::network()
            } else {
                Switch::default()
            },
            bluetooth: if simulated(Backend::Bluetooth) {
                mock::bluetooth()
            } else {
                Switch::default()
            },
            brightness: simulated(Backend::Brightness).then_some(0.7),
            battery: simulated(Backend::Battery).then_some(Battery {
                percent: 76,
                charge: Charge::Discharging,
                time: Some(Duration::from_secs(3 * 3600 + 12 * 60)),
            }),
            syncthing: if simulated(Backend::Syncthing) {
                mock::syncthing()
            } else {
                Syncthing::disconnected()
            },
            gdrive: if simulated(Backend::Gdrive) {
                mock::gdrive()
            } else {
                Gdrive::unavailable()
            },
            unread: if simulated(Backend::Compositor) {
                mock::unread(&config.favorites)
            } else {
                Vec::new()
            },
            tray: if simulated(Backend::Tray) {
                mock::tray()
            } else {
                Vec::new()
            },
            tray_menu: None,
            closing_popups: Vec::new(),
            pending_popup: None,
            options,
            config,
            catalog,
            apps,
            apps_folded,
            games,
            games_by_id,
            identities: RefCell::new(HashMap::new()),
            started_games_cache: RefCell::new(None),
            installed: 0,
            startup_loaded: false,
            pending_installed: None,
            icons: Icons::default(),
            icon_style,
            snapshot,
            link: None,
            glass_told: HashMap::new(),
            links: HashMap::new(),
            bars: Vec::new(),
            now: Local::now(),
            user: user_name(),
            drag: None,
            menu: None,
            launcher: None,
            toasts: None,
            osd: None,
            osd_surface: None,
            audio_changed_at: None,
            levels: HashMap::new(),
            volumes,
            do_not_disturb: false,
            night_light: false,
            notify: NotifyState::new(),
            playtimes,
            widgets,
            editing_game: None,
            games_page: 0,
            calendar_page: 0,
            popover: None,
            homes: Vec::new(),
            tasks_fetching: false,
            tasks_fetch_seq: 0,
            last_tasks_fetch: None,
            foundry_fetching: false,
            foundry_fetch_seq: 0,
            last_foundry_fetch: None,
            ticks: 0,
        };
        let startup = Task::perform(
            async move {
                tokio::task::spawn_blocking(move || load_startup(state_dir))
                    .await
                    .unwrap_or_else(|_| StartupData {
                        installed: 0,
                        catalog: Catalog::default(),
                        games: Vec::new(),
                        playtimes: HashMap::new(),
                        game_notes: GameNotes::default(),
                        volumes: Volumes::default(),
                    })
            },
            |data| Message::StartupLoaded(Box::new(data)),
        );
        let mut tasks = vec![dock.show_bars(), dock.sync_homes(), startup];
        if real_compositor {
            tasks.push(dock.load_tokens(legacy_tokens));
        }
        if dock.options.launcher {
            tasks.push(Task::done(Message::Launcher(None)));
        }
        if dock.options.mixer {
            let screen = dock.bars.first().map_or(OutputRole::Left, |bar| bar.screen);
            tasks.push(Task::done(Message::PopoverToggle(
                screen,
                PopoverKind::Controls,
            )));
            tasks.push(Task::done(Message::ToggleMixer));
        }
        (dock, Task::batch(tasks))
    }

    /// Looks the icons of the applications up again, in the icon theme that
    /// goes with `icon_style`. This reads many directories: off the
    /// interface.
    fn load_icons(&self) -> Task<Message> {
        let mut names: Vec<String> = self
            .catalog
            .apps()
            .iter()
            .filter_map(|app| app.icon.clone())
            .collect();
        let favorites = self.config.favorites.iter();
        names.extend(favorites.filter_map(|name| self.identify(name).icon));
        let style = self.icon_style;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || Icons::load(names, style))
                    .await
                    .unwrap_or_default()
            },
            Message::IconsLoaded,
        )
    }

    /// The theme or the accent changed: the icons follow.
    fn follow_icon_style(&mut self) -> Task<Message> {
        let style = icons::style(self.snapshot.theme, &self.snapshot.accent);
        if style == self.icon_style {
            return Task::none();
        }
        self.icon_style = style;
        self.load_icons()
    }

    pub fn palette(&self) -> Palette {
        let accent = parse_color(&self.snapshot.accent);
        Palette::new(self.snapshot.theme, accent)
    }

    /// The measures of the side bars, for the icon size of the configuration.
    pub fn metrics(&self) -> ui::sidebar::Metrics {
        ui::sidebar::Metrics::new(self.config.icon_size())
    }

    /// The measures of the notifications.
    pub fn toast_metrics(&self) -> ui::toasts::Metrics {
        ui::toasts::Metrics::new(self.config.icon_size())
    }

    fn set_installed(&mut self, catalog: Catalog, games: Vec<Game>) {
        self.catalog = catalog;
        self.games_by_id = index_games(&games);
        self.games = games;
        self.apps = launcher_apps(&self.catalog);
        self.apps_folded = launcher::fold_apps(&self.apps);
        self.identities.borrow_mut().clear();
        self.invalidate_started_games();
    }

    fn invalidate_started_games(&self) {
        *self.started_games_cache.borrow_mut() = None;
    }

    pub fn filtered_apps(&self, query: &str) -> Vec<&App> {
        launcher::filter_apps_indexed(&self.apps, &self.apps_folded, query)
    }

    pub fn started_games(&self) -> Rc<Vec<StartedGame>> {
        let now_secs = self.now.timestamp();
        let minute = now_secs.div_euclid(60);
        if let Some((cached_minute, games)) = self.started_games_cache.borrow().as_ref()
            && *cached_minute == minute
        {
            return Rc::clone(games);
        }
        let computed = Rc::new(self.widgets.started_games(
            &self.games,
            &self.playtimes,
            now_secs,
            self.use_mock_widgets(),
        ));
        *self.started_games_cache.borrow_mut() = Some((minute, Rc::clone(&computed)));
        computed
    }

    pub fn identify(&self, name: &str) -> Identity {
        if let Some(cached) = self.identities.borrow().get(name) {
            return cached.clone();
        }
        let game = steam_app_id(name)
            .and_then(|id| self.games_by_id.get(&id).copied())
            .and_then(|idx| self.games.get(idx));
        let identity = identify_with_game(&self.catalog, game, name);
        let mut cache = self.identities.borrow_mut();
        if cache.len() >= MAX_IDENTITY_CACHE {
            cache.clear();
        }
        cache.insert(name.to_owned(), identity.clone());
        identity
    }

    pub fn bar(&self, id: window::Id) -> Option<&BarState> {
        self.bars.iter().find(|bar| bar.id == id)
    }

    fn bar_mut(&mut self, id: window::Id) -> Option<&mut BarState> {
        self.bars.iter_mut().find(|bar| bar.id == id)
    }

    /// The bar of a screen, when it has one.
    pub fn bar_on(&self, screen: OutputRole) -> Option<&BarState> {
        self.bars.iter().find(|bar| bar.screen == screen)
    }

    /// Whether any screen is currently held by a fullscreen game.
    pub fn any_anchored(&self) -> bool {
        self.snapshot.screens.iter().any(|screen| screen.anchored)
    }

    /// Visible unread notification count for an application entry (0 when DND/game).
    pub fn unread_for(&self, entry: &Entry) -> usize {
        let count = self
            .notify
            .unread_for_app(&entry.identity.names, self.any_anchored());
        if count > 0 || self.notify.effective_dnd(self.any_anchored()) {
            return count;
        }
        // Fallback to simulated unread badges in `--mock` mode.
        self.unread
            .iter()
            .find(|(key, _)| key == &entry.identity.key)
            .map_or(0, |(_, n)| *n as usize)
    }

    /// Total visible unread notification count for the bottom pill badge.
    pub fn visible_unread(&self) -> usize {
        let count = self.notify.visible_unread_count(self.any_anchored());
        if count > 0 || self.notify.effective_dnd(self.any_anchored()) {
            return count;
        }
        self.unread.iter().map(|(_, n)| *n as usize).sum()
    }

    /// Whether a launcher shows on `screen`: the one opened over its
    /// window, or the one always there because no window covers it.
    pub fn launcher_visible_on(&self, screen: OutputRole) -> bool {
        let overlay = self
            .launcher
            .as_ref()
            .is_some_and(|launcher| launcher.screen == screen);
        overlay || !launcher::screen_has_visible_window(&self.snapshot.windows, screen)
    }

    /// Finds an entry for a context menu: on the bar it opened from, else
    /// made up for an application of the grid of a launcher.
    fn entry_for_menu(&self, parent: window::Id, key: &str) -> Option<Entry> {
        if let Some(bar) = self.bar(parent)
            && let Some(entry) = bar.entries.iter().find(|entry| entry.identity.key == key)
        {
            return Some(entry.clone());
        }
        let identity = self.identify(key);
        let windows: Vec<_> = self
            .snapshot
            .windows
            .iter()
            .filter(|window| self.identify(&window.app).key == identity.key)
            .cloned()
            .collect();
        let pinned = self
            .config
            .favorites
            .iter()
            .any(|fav| self.identify(fav).key == identity.key);
        Some(Entry {
            identity,
            pinned,
            windows,
        })
    }

    /// Whether the launcher is open on the screen of bar `id`.
    fn covered(&self, id: window::Id) -> bool {
        let screen = self.bar(id).map(|bar| bar.screen);
        self.launcher
            .as_ref()
            .is_some_and(|launcher| Some(launcher.screen) == screen)
    }

    /// What a menu of bar `id` hangs from, and next to what: `rect` is in
    /// the surface of the bar. While the launcher covers the bar, the menu
    /// hangs from the launcher, at the same place on the screen.
    fn menu_parent(
        &self,
        id: window::Id,
        rect: (i32, i32, i32, i32),
    ) -> (window::Id, (i32, i32, i32, i32)) {
        let launcher = self.launcher.as_ref().filter(|_| self.covered(id));
        let screen = self.launcher_screen_size();
        let (Some(launcher), Some(bar), Some(screen)) = (launcher, self.bar(id), screen) else {
            return (id, rect);
        };
        let (left, top) = crate::model::tray::surface_origin(
            bar.side,
            (screen.width as i32, screen.height as i32),
            (bar.size.0 as i32, bar.size.1 as i32),
        );
        let (x, y, width, height) = rect;
        (launcher.id, (left + x, top + y, width, height))
    }

    /// Closes the launcher when it covers bar `id`: what was clicked on the
    /// bar it shows is what the user went for.
    fn leave_launcher_of(&mut self, id: window::Id) -> Task<Message> {
        if self.covered(id) {
            self.update(Message::CloseLauncher)
        } else {
            Task::none()
        }
    }

    /// Likewise for a click on the tray item at `address`, from whichever
    /// bar it was made on.
    fn leave_launcher_for_tray(&mut self, address: &str) -> Task<Message> {
        let index = self.tray.iter().position(|item| item.address == address);
        let clicked = self
            .bars
            .iter()
            .find(|bar| index.is_some() && bar.hover_tray == index)
            .map(|bar| bar.id);
        match clicked {
            Some(id) => self.leave_launcher_of(id),
            None => Task::none(),
        }
    }

    /// The launcher of `screen` is gone without the pointer leaving the bar
    /// beside it: that bar shows no icon under the pointer any more.
    fn forget_launcher_pointer(&mut self, screen: OutputRole) {
        if let Some(bar) = self.bars.iter_mut().find(|bar| bar.screen == screen) {
            bar.hover_entry = None;
            bar.hover_tray = None;
        }
        if let Some(drag) = self.drag.take()
            && drag.moved
        {
            self.save_favorites();
        }
    }

    /// Whether launcher widgets should show synthetic placeholder data (`--mock` only).
    pub fn use_mock_widgets(&self) -> bool {
        !self.options.is_real(Backend::Compositor)
    }

    /// Where tray item `index` of bar `id` is on the whole desktop, as X11
    /// counts (in real pixels): where a program that draws its own menu
    /// (Wine) opens it.
    fn tray_point(&self, id: window::Id, index: usize) -> (i32, i32) {
        let Some(bar) = self.bar(id) else {
            return (0, 0);
        };
        let Some(screen) = self.screen(bar.screen) else {
            return (0, 0);
        };
        let (x, y, width, height) = self.metrics().tray_menu_rect(
            bar.side,
            bar.size.0,
            bar.size.1.max(1080),
            self.tray.len(),
            index,
            self.snapshot.layout_label().is_some(),
            self.battery.is_some(),
        );
        let surface = (bar.size.0 as i32, bar.size.1 as i32);
        let (left, top) =
            crate::model::tray::surface_origin(bar.side, (screen.width, screen.height), surface);
        let x11 =
            |logical: i32| (f64::from(logical) * self.snapshot.x11_scale.get()).round() as i32;
        (
            x11(screen.x + left + x + width / 2),
            x11(screen.y + top + y + height / 2),
        )
    }

    /// Where the tray item at `address` was clicked: on the bar the pointer
    /// is over, else on the bar its menu came from.
    fn tray_pointed(&self, address: &str) -> (i32, i32) {
        let Some(index) = self.tray.iter().position(|item| item.address == address) else {
            return (0, 0);
        };
        let hovered = self
            .bars
            .iter()
            .find(|bar| bar.hover_tray == Some(index))
            .map(|bar| bar.id);
        let from_menu = self.tray_menu.as_ref().map(|(_, bar, _)| *bar);
        hovered
            .or(from_menu)
            .map_or((0, 0), |id| self.tray_point(id, index))
    }

    /// A screen, as the compositor describes it.
    /// Games hold every screen (a laptop playing): the launcher may open
    /// over a game, having nowhere else to go.
    fn every_screen_held(&self) -> bool {
        let screens = &self.snapshot.screens;
        !screens.is_empty() && screens.iter().all(|screen| screen.anchored)
    }

    /// The screens the compositor has; none before it says.
    pub fn present_screens(&self) -> Vec<OutputRole> {
        self.snapshot
            .screens
            .iter()
            .map(|screen| screen.role)
            .collect()
    }

    /// The screens plugged in, each with the edge its side bar stands on.
    fn docks(&self) -> Vec<(OutputRole, Side)> {
        self.config.docks(&self.present_screens())
    }

    fn screen(&self, role: OutputRole) -> Option<&coquille_ipc::Screen> {
        self.snapshot
            .screens
            .iter()
            .find(|screen| screen.role == role)
    }

    /// What the bars show: the same applications on every screen.
    fn entries(&self) -> Vec<Entry> {
        let world = bar::World {
            favorites: &self.config.favorites,
            windows: &self.snapshot.windows,
        };
        bar::entries(&world, &|name| self.identify(name))
    }

    fn rebuild_entries(&mut self) {
        let entries = self.entries();
        for bar in &mut self.bars {
            bar.entries.clone_from(&entries);
        }
    }

    /// Opens the side bar of each screen, once the dock knows which output
    /// that screen is.
    fn show_bars(&mut self) -> Task<Message> {
        let simulated = !self.options.is_real(Backend::Compositor);
        let metrics = self.metrics();
        let mut tasks = Vec::new();
        for (index, (screen, side)) in self.docks().into_iter().enumerate() {
            if self.bar_on(screen).is_some() {
                continue;
            }
            // `--output` names the screen of the first bar; a made-up world
            // has no real output to put the others on.
            let named = self.options.output.clone().filter(|_| index == 0);
            let (output, output_name) = match (named, simulated) {
                (Some(name), _) => (OutputTarget::OutputName(name.clone()), Some(name)),
                (None, true) if index == 0 => (OutputTarget::Active, None),
                (None, true) => continue,
                (None, false) => match self.screen(screen) {
                    Some(known) => (
                        OutputTarget::OutputName(known.name.clone()),
                        Some(known.name.clone()),
                    ),
                    // Not known yet: the state of the compositor will tell.
                    None => continue,
                },
            };
            let height = self.screen(screen).map_or(1080, |s| s.height.max(1) as u32);
            let (id, task) = surfaces::open_surface(
                SurfaceSpec {
                    role: SurfaceRole::SideBar {
                        side,
                        width: metrics.surface_width,
                        exclusive: metrics.exclusive_zone,
                    },
                    output,
                    namespace: BAR_NAMESPACE.to_owned(),
                },
                self.snapshot.theme.is_dark(),
            );
            self.bars.push(BarState {
                id,
                screen,
                output_name,
                side,
                entries: self.entries(),
                size: (metrics.surface_width, height),
                hover_entry: None,
                hover_tray: None,
            });
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    /// Keeps the launcher always there (`Layer::Bottom`) on every screen
    /// that no window covers (or whose windows are all minimized). A screen
    /// covered by a window, or held by a game, has none: a full-screen wgpu
    /// surface nobody sees costs its swapchain in video memory.
    fn sync_homes(&mut self) -> Task<Message> {
        let simulated = !self.options.is_real(Backend::Compositor);
        let wanted: Vec<(OutputRole, Option<String>, OutputTarget)> = if simulated {
            // In `--mock`, a single active output exists.
            let screen = self.bars.first().map_or(OutputRole::Left, |bar| bar.screen);
            let output = self
                .options
                .output
                .clone()
                .map_or(OutputTarget::Active, OutputTarget::OutputName);
            vec![(screen, self.options.output.clone(), output)]
                .into_iter()
                .filter(|(role, ..)| launcher::shows_home(&self.snapshot, *role))
                .collect()
        } else {
            self.snapshot
                .screens
                .iter()
                .filter(|screen| launcher::shows_home(&self.snapshot, screen.role))
                .map(|screen| {
                    (
                        screen.role,
                        Some(screen.name.clone()),
                        OutputTarget::OutputName(screen.name.clone()),
                    )
                })
                .collect()
        };
        let (kept, gone): (Vec<Home>, Vec<Home>) = std::mem::take(&mut self.homes)
            .into_iter()
            .partition(|home| {
                wanted
                    .iter()
                    .any(|(role, name, _)| *role == home.screen && *name == home.output_name)
            });
        self.homes = kept;
        let mut tasks: Vec<Task<Message>> = gone
            .into_iter()
            .map(|home| window::close(home.id))
            .collect();
        for (role, output_name, output) in wanted {
            if self
                .homes
                .iter()
                .any(|home| home.screen == role && home.output_name == output_name)
            {
                continue;
            }
            let (id, task) = surfaces::open_surface(
                SurfaceSpec {
                    role: SurfaceRole::Home,
                    output,
                    namespace: HOME_NAMESPACE.to_owned(),
                },
                self.snapshot.theme.is_dark(),
            );
            self.homes.push(Home {
                id,
                screen: role,
                output_name,
                query: String::new(),
                page: 0,
                surface: None,
            });
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    /// How many applications a page of the grid of a launcher holds.
    fn page_size_on(&self, screen: OutputRole, surface: Option<Size>) -> usize {
        let fallback = self.snapshot.screens.iter().find(|s| s.role == screen);
        let width = surface
            .map(|size| size.width)
            .or_else(|| fallback.map(|s| s.width as f32))
            .unwrap_or(1920.0);
        let height = surface
            .map(|size| size.height)
            .or_else(|| fallback.map(|s| s.height as f32))
            .unwrap_or(1080.0);
        launcher::Layout::for_size(width, height).page_size()
    }

    fn close_popover(&mut self) -> Task<Message> {
        let Some(popover) = self.popover.take() else {
            return Task::none();
        };
        self.request(Request::Levels(false));
        window::close(popover.id).chain(self.sync_toasts())
    }

    fn toggle_popover(&mut self, screen: OutputRole, kind: PopoverKind) -> Task<Message> {
        let close_menus = self.close_menu().chain(self.close_tray_menu());
        if let Some(popover) = &mut self.popover
            && popover.screen == screen
        {
            if popover.kind == kind {
                return close_menus.chain(self.close_popover());
            }
            popover.kind = kind;
            popover.mixer = false;
            popover.confirm = None;
            popover.screenshot_prompt = false;
            popover.note = None;
            popover.month = crate::model::calendar::month_start(self.now.date_naive());
            self.request(Request::Levels(false));
            return close_menus.chain(self.sync_toasts());
        }
        let close_prev = self.close_popover();
        let side = self.bar_on(screen).map_or(Side::Left, |bar| bar.side);
        let output = self.output_for_bar(screen);
        let (id, open) = surfaces::open_surface(
            SurfaceSpec {
                role: SurfaceRole::Controls,
                output,
                namespace: CONTROLS_NAMESPACE.to_owned(),
            },
            self.snapshot.theme.is_dark(),
        );
        self.popover = Some(Popover {
            id,
            screen,
            side,
            kind,
            mixer: false,
            confirm: None,
            screenshot_prompt: false,
            note: None,
            month: crate::model::calendar::month_start(self.now.date_naive()),
        });
        close_menus
            .chain(close_prev)
            .chain(open)
            .chain(self.sync_toasts())
    }

    /// Gives each bar the width of the icon size of the configuration, the
    /// edge it keeps, and limits what takes the pointer to what shows.
    fn fit_bars(&mut self) -> Task<Message> {
        let metrics = self.metrics();
        let mut tasks = Vec::new();
        for index in 0..self.bars.len() {
            let id = self.bars[index].id;
            let resize = if self.bars[index].size.0 != metrics.surface_width {
                self.bars[index].size.0 = metrics.surface_width;
                surfaces::resize_surface(id, (metrics.surface_width, 0))
            } else {
                Task::none()
            };
            let exclusive = surfaces::set_exclusive_zone(id, metrics.exclusive_zone);
            tasks.push(resize.chain(exclusive).chain(self.input_region(id)));
        }
        Task::batch(tasks)
    }

    /// A bar takes the pointer where it shows only: the windows beside it
    /// stay clickable, and its tooltips let the clicks through.
    fn input_region(&self, id: window::Id) -> Task<Message> {
        let Some(bar) = self.bar(id) else {
            return Task::none();
        };
        let rect = self
            .metrics()
            .input_region(bar.side, bar.size.0, bar.size.1.max(1080));
        surfaces::set_input_region(id, rect)
    }

    /// Asks the compositor for something; simulated, the made-up world
    /// follows as well as it can.
    fn send(&mut self, command: Command) {
        if let Some(link) = &self.link {
            if link.send(command).is_err() {
                self.link = None;
            }
            return;
        }
        if self.options.is_real(Backend::Compositor) {
            warn!(?command, "the compositor is not there: command dropped");
            return;
        }
        debug!(?command, "simulated");
        let windows = &mut self.snapshot.windows;
        match command {
            Command::Activate { window } => {
                if let Some(index) = windows.iter().position(|known| known.id == window) {
                    let mut shown = windows.remove(index);
                    shown.minimized = false;
                    windows.insert(0, shown);
                    for (rank, known) in windows.iter_mut().enumerate() {
                        known.active = rank == 0;
                    }
                }
            }
            Command::Close { window } => windows.retain(|known| known.id != window),
            Command::MoveToScreen { window, screen } => {
                if let Some(index) = windows.iter().position(|known| known.id == window) {
                    let mut moved = windows.remove(index);
                    moved.screen = screen;
                    moved.minimized = false;
                    windows.insert(0, moved);
                    for (rank, known) in windows.iter_mut().enumerate() {
                        known.active = rank == 0;
                    }
                }
            }
            Command::Minimize { window } => {
                if let Some(known) = windows.iter_mut().find(|known| known.id == window) {
                    known.minimized = true;
                    known.active = false;
                }
            }
            Command::SetTheme { theme } => self.snapshot.theme = theme,
            Command::SetQwerty { on } => self.snapshot.qwerty = on,
            Command::OpenOn { .. }
            | Command::ToggleLauncher
            | Command::ReloadConfig
            | Command::Screenshot { .. }
            | Command::SetGlass { .. }
            | Command::StartFileDrag { .. }
            | Command::Lock
            | Command::Quit => {}
        }
        self.rebuild_entries();
    }

    /// Asks a service for something; simulated, it is done at once.
    fn request(&mut self, request: Request) {
        if let Some(link) = self.links.get(&request.backend()) {
            let _ = link.send(request.clone());
        }
        // The interface does not wait for the service to answer.
        let streams = &mut self.audio.streams;
        match request {
            Request::Volume(volume) => self.audio.volume = volume,
            Request::Mute(muted) => self.audio.muted = muted,
            Request::SelectOutput(ref name) => {
                self.audio.output_name = name.clone();
                if let Some(sink) = self.audio.sinks.iter().find(|s| &s.name == name) {
                    self.audio.output = sink.description.clone();
                }
            }
            Request::StreamVolume(ids, volume) => {
                for stream in streams.iter_mut().filter(|stream| ids.contains(&stream.id)) {
                    stream.volume = volume;
                }
            }
            Request::StreamMute(ids, muted) => {
                for stream in streams.iter_mut().filter(|stream| ids.contains(&stream.id)) {
                    stream.muted = muted;
                }
            }
            Request::MicMute(muted) => self.audio.mic_muted = muted,
            Request::Levels(_) | Request::Media(_) => {}
            Request::Network(on) => self.network.on = on,
            Request::Bluetooth(on) => self.bluetooth.on = on,
            Request::Brightness(level) => self.brightness = Some(level),
            Request::TrayActivate { .. }
            | Request::TraySecondary { .. }
            | Request::TrayContextMenu { .. }
            | Request::TrayMenuItem { .. }
            | Request::NotifyClose { .. }
            | Request::NotifyAction { .. } => {}
            Request::GdriveMount => {
                self.gdrive.state = GdriveState::Working;
                self.gdrive.detail = Some("Montage…".to_owned());
            }
        }
    }

    /// The lines of the mixer.
    pub fn mixer_lines(&self) -> Vec<mixer::Line> {
        mixer::lines(&self.audio.streams, &|name| self.identify(name))
    }

    /// The audio output choices visible in the launcher selector.
    pub fn visible_sinks(&self) -> Vec<OutputChoice> {
        let mut choices: Vec<OutputChoice> = self
            .audio
            .sinks
            .iter()
            .filter(|sink| self.config.is_audio_sink_visible(&sink.name))
            .map(|sink| {
                let label = self
                    .config
                    .audio_sink_nick(&sink.name)
                    .unwrap_or(&sink.description)
                    .to_owned();
                OutputChoice {
                    name: sink.name.clone(),
                    label,
                }
            })
            .collect();
        if choices.is_empty()
            && (!self.audio.output_name.is_empty() || !self.audio.output.is_empty())
        {
            let label = self
                .config
                .audio_sink_nick(&self.audio.output_name)
                .unwrap_or(&self.audio.output)
                .to_owned();
            choices.push(OutputChoice {
                name: self.audio.output_name.clone(),
                label,
            });
        }
        choices
    }

    /// The currently active output choice.
    pub fn current_output_choice(&self) -> Option<OutputChoice> {
        let visible = self.visible_sinks();
        if let Some(found) = visible.iter().find(|c| {
            (!self.audio.output_name.is_empty() && c.name == self.audio.output_name)
                || c.label == self.audio.output
        }) {
            return Some(found.clone());
        }
        visible.into_iter().next()
    }

    fn save_volumes(&self) {
        let path = self.options.state_dir.join("volumes.json");
        if let Err(error) = self.volumes.save(&path) {
            warn!(%error, "cannot save the volumes of applications");
        }
    }

    fn save_config(&self, change: impl Fn(&str) -> Option<String>) {
        if let Err(error) = config::update(&self.options.config, change) {
            warn!(%error, path = %self.options.config.display(), "cannot write the configuration");
        }
    }

    fn load_tokens(&self, legacy: coquille_ui::secrets::Tokens) -> Task<Message> {
        let config_path = self.options.config.clone();
        Task::perform(
            coquille_ui::secrets::load_and_migrate(config_path, legacy),
            Message::TokensLoaded,
        )
    }

    /// The configuration file changed (the settings screen wrote it): the
    /// bars follow what it now says of each screen.
    fn reload_config(&mut self) -> Task<Message> {
        self.apply_config(true)
    }

    fn apply_config(&mut self, refresh_tokens: bool) -> Task<Message> {
        let mut config = read_config(&self.options.config, &self.catalog, &self.games);
        let real_compositor = self.options.is_real(Backend::Compositor);
        let legacy = coquille_ui::secrets::Tokens {
            tasks: config.tasks_token.take(),
            foundry: config.foundry_token.take(),
        };
        // Keep the tokens already loaded from the keyring until the async
        // refresh returns so unrelated edits never flicker cards to MissingToken.
        config.tasks_token = self.config.tasks_token.clone();
        config.foundry_token = self.config.foundry_token.clone();
        let token_task = (refresh_tokens && real_compositor).then(|| self.load_tokens(legacy));
        if config == self.config {
            return token_task.unwrap_or_else(Task::none);
        }
        info!("configuration read again");
        ui::style::set_font(config.font);
        self.config = config;
        let mut tasks = vec![self.close_menu()];
        tasks.push(self.drop_stale_bars());
        tasks.push(self.show_bars());
        self.rebuild_entries();
        tasks.push(self.fit_bars());
        tasks.push(self.sync_toasts());
        if let Some(task) = token_task {
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    fn reset_daily_tasks_for_config(&mut self) -> Task<Message> {
        self.tasks_fetch_seq += 1;
        self.tasks_fetching = false;
        self.last_tasks_fetch = None;
        if !self.options.is_real(Backend::Compositor) && self.config.tasks_token.is_none() {
            return Task::none();
        }
        self.widgets.daily_tasks.clear();
        if self.config.tasks_token.is_some() {
            self.widgets.daily_tasks_status = DailyTasksStatus::Loading;
            if self.should_poll_widgets() {
                return self.fetch_daily_tasks();
            }
        } else {
            self.widgets.daily_tasks_status = DailyTasksStatus::MissingToken;
        }
        Task::none()
    }

    fn fetch_daily_tasks_if_due(&mut self, interval: Duration) -> Task<Message> {
        if self.config.tasks_token.is_none() || self.tasks_fetching {
            return Task::none();
        }
        let due = self
            .last_tasks_fetch
            .is_none_or(|last| last.elapsed() >= interval);
        if due {
            self.fetch_daily_tasks()
        } else {
            Task::none()
        }
    }

    fn fetch_daily_tasks(&mut self) -> Task<Message> {
        if !self.options.is_real(Backend::Compositor) {
            return Task::none();
        }
        let Some(token) = self.config.tasks_token.clone() else {
            self.widgets.daily_tasks_status = DailyTasksStatus::MissingToken;
            return Task::none();
        };
        self.tasks_fetch_seq += 1;
        let seq = self.tasks_fetch_seq;
        self.tasks_fetching = true;
        self.last_tasks_fetch = Some(Instant::now());
        if self.widgets.daily_tasks.is_empty() {
            self.widgets.daily_tasks_status = DailyTasksStatus::Loading;
        }
        Task::perform(
            async move {
                match tokio::task::spawn_blocking(move || tasks::fetch(&token)).await {
                    Ok(result) => result,
                    Err(error) => Err(TasksError::Failed(error.to_string())),
                }
            },
            move |result| Message::DailyTasksLoaded(seq, result),
        )
    }

    fn reset_project_tasks_for_config(&mut self) -> Task<Message> {
        self.foundry_fetch_seq += 1;
        self.foundry_fetching = false;
        self.last_foundry_fetch = None;
        if !self.options.is_real(Backend::Compositor) && self.config.foundry_token.is_none() {
            return Task::none();
        }
        self.widgets.project_tasks.clear();
        if self.config.foundry_token.is_some() {
            self.widgets.project_tasks_status = ProjectTasksStatus::Loading;
            if self.should_poll_widgets() {
                return self.fetch_project_tasks();
            }
        } else {
            self.widgets.project_tasks_status = ProjectTasksStatus::MissingToken;
        }
        Task::none()
    }

    fn fetch_project_tasks_if_due(&mut self, interval: Duration) -> Task<Message> {
        if self.config.foundry_token.is_none() || self.foundry_fetching {
            return Task::none();
        }
        let due = self
            .last_foundry_fetch
            .is_none_or(|last| last.elapsed() >= interval);
        if due {
            self.fetch_project_tasks()
        } else {
            Task::none()
        }
    }

    fn fetch_project_tasks(&mut self) -> Task<Message> {
        if !self.options.is_real(Backend::Compositor) {
            return Task::none();
        }
        let Some(token) = self.config.foundry_token.clone() else {
            self.widgets.project_tasks_status = ProjectTasksStatus::MissingToken;
            return Task::none();
        };
        self.foundry_fetch_seq += 1;
        let seq = self.foundry_fetch_seq;
        self.foundry_fetching = true;
        self.last_foundry_fetch = Some(Instant::now());
        if self.widgets.project_tasks.is_empty() {
            self.widgets.project_tasks_status = ProjectTasksStatus::Loading;
        }
        Task::perform(
            async move {
                match tokio::task::spawn_blocking(move || foundry::fetch(&token)).await {
                    Ok(result) => result,
                    Err(error) => Err(FoundryError::Failed(error.to_string())),
                }
            },
            move |result| Message::ProjectTasksLoaded(seq, result),
        )
    }

    /// Whether background HTTPS polling for launcher cards should run: a
    /// launcher (overlay or `coquille-home`) must be visible, and no screen
    /// may be anchored by a fullscreen game.
    fn should_poll_widgets(&self) -> bool {
        widgets_poll_allowed(
            &self.snapshot,
            self.launcher.is_some(),
            !self.homes.is_empty(),
        )
    }

    fn fetch_widgets_if_due(&mut self, interval: Duration) -> Task<Message> {
        if !self.should_poll_widgets() {
            return Task::none();
        }
        Task::batch([
            self.fetch_daily_tasks_if_due(interval),
            self.fetch_project_tasks_if_due(interval),
        ])
    }

    /// Something was installed or removed: the applications and the games
    /// are read again, off the interface.
    fn read_installed(&mut self, installed: u64) -> Task<Message> {
        if !self.startup_loaded {
            self.pending_installed = Some(installed);
            return Task::none();
        }
        if installed == self.installed {
            return Task::none();
        }
        self.installed = installed;
        Task::perform(
            tokio::task::spawn_blocking(|| {
                // New applications may bring the icons looked for in vain.
                coquille_apps::forget_icons();
                (Catalog::load(), steam::load())
            }),
            move |read| match read {
                Ok((catalog, games)) => Message::Installed(installed, catalog, games),
                Err(_) => Message::Installed(installed, Catalog::default(), Vec::new()),
            },
        )
    }

    /// Applies the initial asynchronous load of desktop entries, Steam library,
    /// playtimes, notes, and saved volumes.
    fn apply_startup(&mut self, data: StartupData) -> Task<Message> {
        self.startup_loaded = true;
        self.installed = data.installed;
        self.playtimes = data.playtimes;
        self.widgets.game_notes.merge_missing(data.game_notes);
        self.set_installed(data.catalog, data.games);
        let restored: Vec<_> = self
            .audio
            .streams
            .iter()
            .filter_map(|stream| {
                let key = self.identify(&stream.app).key;
                (!self.volumes.contains(&key))
                    .then(|| data.volumes.restore(&key, stream))
                    .flatten()
                    .map(|saved| (stream.id, saved))
            })
            .collect();
        self.volumes.merge_missing(data.volumes);
        for (id, saved) in restored {
            self.request(Request::StreamVolume(vec![id], saved.volume));
            self.request(Request::StreamMute(vec![id], saved.muted));
        }
        info!(
            applications = self.catalog.apps().len(),
            games = self.games.len(),
            "startup catalog and Steam library loaded"
        );
        self.clamp_launcher_pages();
        // Re-deduplicate favorites against the full catalog/Steam library without
        // hitting the keyring a second time.
        let mut tasks = vec![self.apply_config(false)];
        self.rebuild_entries();
        tasks.push(self.fit_bars());
        tasks.push(self.load_icons());
        if let Some(pending) = self.pending_installed.take() {
            tasks.push(self.read_installed(pending));
        }
        Task::batch(tasks)
    }

    fn clamp_launcher_pages(&mut self) {
        if let Some(open) = &self.launcher {
            let page = self.clamped_page(open.screen, &open.query, open.page, open.surface);
            if let Some(open) = &mut self.launcher {
                open.page = page;
            }
        }
        for index in 0..self.homes.len() {
            let home = &self.homes[index];
            let page = self.clamped_page(home.screen, &home.query, home.page, home.surface);
            self.homes[index].page = page;
        }
    }

    /// The applications and the games, as they are now: the launchers list
    /// them, the bars name and draw them so.
    fn installed_read(
        &mut self,
        installed: u64,
        catalog: Catalog,
        games: Vec<Game>,
    ) -> Task<Message> {
        // Read for something older than what is now installed: the newer
        // reading follows. Empty, the reading failed: the lists stay.
        if installed != self.installed || catalog.apps().is_empty() {
            return Task::none();
        }
        let before = (self.catalog.apps().len(), self.games.len());
        self.set_installed(catalog, games);
        info!(
            applications = self.catalog.apps().len(),
            games = self.games.len(),
            ?before,
            "installed applications read again"
        );
        // The grids lost or gained pages: none shows past its last one.
        self.clamp_launcher_pages();
        // The favorites are told apart by application: read them again.
        let mut tasks = vec![self.apply_config(false)];
        self.rebuild_entries();
        tasks.push(self.load_icons());
        Task::batch(tasks)
    }

    /// `page` of the grid of a launcher, or its last one when there are
    /// fewer.
    fn clamped_page(
        &self,
        screen: OutputRole,
        query: &str,
        page: usize,
        surface: Option<Size>,
    ) -> usize {
        let count = self.filtered_apps(query).len();
        let pages = launcher::page_count(count, self.page_size_on(screen, surface));
        page.min(pages - 1)
    }

    /// A bar whose screen is gone, or which changed sides, goes; `show_bars`
    /// opens the ones that are missing.
    fn drop_stale_bars(&mut self) -> Task<Message> {
        let simulated = !self.options.is_real(Backend::Compositor);
        let docks = self.docks();
        let (kept, gone): (Vec<BarState>, Vec<BarState>) =
            std::mem::take(&mut self.bars).into_iter().partition(|bar| {
                let same_output = simulated
                    || self.options.output.is_some()
                    || self
                        .screen(bar.screen)
                        .is_some_and(|s| bar.output_name.as_deref() == Some(s.name.as_str()));
                docks.contains(&(bar.screen, bar.side)) && same_output
            });
        self.bars = kept;
        if gone.is_empty() {
            return Task::none();
        }
        self.drag = None;
        let mut tasks = Vec::new();
        // The launcher goes with the bar of its screen.
        let orphan = |launcher: &Launcher| gone.iter().any(|bar| bar.screen == launcher.screen);
        if self.launcher.as_ref().is_some_and(orphan) {
            tasks.push(self.update(Message::CloseLauncher));
        }
        tasks.extend(gone.iter().map(|bar| window::close(bar.id)));
        Task::batch(tasks)
    }

    /// Tells that the battery runs low, as a notification of the dock
    /// itself. The last warning passes « Ne pas déranger ».
    fn warn_battery(&mut self, alert: Alert) -> Task<Message> {
        let Some(level) = self.battery else {
            return Task::none();
        };
        let received = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64);
        let notice = Notice {
            id: 0,
            app: "Batterie".to_owned(),
            summary: alert.summary(&level),
            body: alert.body().to_owned(),
            plain_body: String::new(),
            icon: Some(NoticeIcon::Named("battery-caution".to_owned())),
            actions: Vec::new(),
            expire_ms: match alert {
                Alert::Low => Some(8000),
                Alert::Critical => None,
            },
            image: None,
            received,
            desktop_entry: None,
            transient: false,
            resident: false,
            critical: alert == Alert::Critical,
        };
        self.notify.user_dnd = self.do_not_disturb;
        let bars = self.notify_bars();
        let anchored = self.anchored_roles();
        self.notify.ingest(notice, &bars, &anchored);
        self.sync_toasts()
    }

    fn save_favorites(&self) {
        let favorites = self.config.favorites.clone();
        self.save_config(move |text| config::with_favorites(text, &favorites));
    }

    /// Opens the launcher, or closes it. It opens over the window of the
    /// screen asked for when no game holds it, else on the first screen
    /// with a bar no game holds. On a screen without window, the launcher
    /// always there takes the keyboard instead.
    fn toggle_launcher(&mut self, asked: Option<OutputRole>) -> Task<Message> {
        if self.launcher.is_some() {
            return self.update(Message::CloseLauncher);
        }
        let close_popover = self.close_popover();
        let held = |role| self.screen(role).is_some_and(|screen| screen.anchored);
        let docks: Vec<(OutputRole, bool)> = self
            .bars
            .iter()
            .map(|bar| (bar.screen, held(bar.screen)))
            .collect();
        let every_screen = self.every_screen_held();
        let screen = asked
            .filter(|role| !held(*role) || every_screen)
            .or_else(|| bar::launcher_screen(&docks, asked, every_screen))
            .or_else(|| self.snapshot.screens.first().map(|s| s.role));
        let Some(screen) = screen else {
            return close_popover;
        };
        if !launcher::screen_has_visible_window(&self.snapshot.windows, screen) && !held(screen) {
            let focus = operation::focus(ui::launcher::search_id(Some(screen)));
            let refresh = self.fetch_widgets_if_due(Duration::from_secs(10));
            return Task::batch([close_popover, focus, refresh]);
        }
        let (id, task) = surfaces::open_surface(
            SurfaceSpec {
                role: SurfaceRole::Launcher,
                output: self.output_for_bar(screen),
                namespace: LAUNCHER_NAMESPACE.to_owned(),
            },
            self.snapshot.theme.is_dark(),
        );
        self.launcher = Some(Launcher {
            id,
            screen,
            query: String::new(),
            page: 0,
            surface: None,
        });
        // The control center shows the notices: no toast over it.
        let toasts = self.sync_toasts();
        let refresh = self.fetch_widgets_if_due(Duration::from_secs(10));
        close_popover
            .chain(self.close_menu())
            .chain(task)
            .chain(toasts)
            .chain(refresh)
    }

    /// The size of the screen of the launcher: what its surface says, and
    /// before that the compositor's word.
    fn launcher_screen_size(&self) -> Option<Size> {
        let launcher = self.launcher.as_ref()?;
        let told = || {
            let real = self.options.is_real(Backend::Compositor);
            let screen = self.screen(launcher.screen).filter(|_| real)?;
            Some(Size::new(screen.width as f32, screen.height as f32))
        };
        launcher.surface.or_else(told)
    }

    fn track_closing_popup(&mut self, id: window::Id) -> Task<Message> {
        self.closing_popups.push((id, Instant::now()));
        let timeout = Task::perform(tokio::time::sleep(Duration::from_millis(500)), move |()| {
            Message::PopupCloseTimeout(id)
        });
        Task::batch([window::close(id), timeout])
    }

    fn close_menu(&mut self) -> Task<Message> {
        self.pending_popup = None;
        match self.menu.take() {
            Some((id, ..)) => self.track_closing_popup(id),
            None => Task::none(),
        }
    }

    fn close_tray_menu(&mut self) -> Task<Message> {
        self.pending_popup = None;
        match self.tray_menu.take() {
            Some((id, ..)) => self.track_closing_popup(id),
            None => Task::none(),
        }
    }

    /// Opens a popup only once no previous popup is still tearing down, so the
    /// compositor never receives a second `xdg_popup.grab` while the first is alive.
    fn open_popup(&mut self, pending: PendingPopup) -> Task<Message> {
        self.closing_popups
            .retain(|(_, since)| since.elapsed() < Duration::from_millis(500));
        if !self.closing_popups.is_empty() {
            self.pending_popup = Some(pending);
            return Task::none();
        }
        let dark = self.snapshot.theme.is_dark();
        match pending {
            PendingPopup::Entry { spec, bar_id, key } => {
                let (popup, open) = surfaces::open_popup(spec, dark);
                self.menu = Some((popup, bar_id, key, None));
                open
            }
            PendingPopup::Tray {
                spec,
                bar_id,
                address,
            } => {
                let (popup, open) = surfaces::open_popup(spec, dark);
                self.tray_menu = Some((popup, bar_id, address));
                open
            }
            PendingPopup::App {
                spec,
                surface_id,
                key,
                entry,
            } => {
                let (popup, open) = surfaces::open_popup(spec, dark);
                self.menu = Some((popup, surface_id, key, Some(*entry)));
                open
            }
        }
    }

    fn notify_bars(&self) -> Vec<(OutputRole, Side)> {
        self.bars.iter().map(|bar| (bar.screen, bar.side)).collect()
    }

    fn anchored_roles(&self) -> Vec<OutputRole> {
        self.snapshot
            .screens
            .iter()
            .filter(|screen| screen.anchored)
            .map(|screen| screen.role)
            .collect()
    }

    /// Bar that should host toasts: none on an anchored screen, when DND
    /// is in effect, or while the launcher (and its control center, that
    /// lists the notices) is open.
    fn toast_target(&self) -> Option<(OutputRole, Side)> {
        let anchored = self.anchored_roles();
        if self.notify.effective_dnd(!anchored.is_empty())
            || self.launcher.is_some()
            || self.popover.is_some()
        {
            return None;
        }
        self.notify.toast_bar(&self.notify_bars(), &anchored)
    }

    /// A multimedia key, forwarded by the compositor: the keys of the sound
    /// change it here, so that the mixer follows at once; the others go to
    /// the players.
    fn media_key(&mut self, key: MediaKey) -> Task<Message> {
        match key {
            MediaKey::VolumeUp | MediaKey::VolumeDown => {
                let up = key == MediaKey::VolumeUp;
                let volume = mixer::volume_step(self.audio.volume, up);
                self.audio_changed_at = Some(Instant::now());
                self.request(Request::Volume(volume));
                if up && self.audio.muted {
                    self.request(Request::Mute(false));
                }
                self.show_osd(Reading::Volume {
                    level: volume,
                    muted: self.audio.muted,
                })
            }
            MediaKey::Mute => {
                self.request(Request::Mute(!self.audio.muted));
                self.show_osd(Reading::Volume {
                    level: self.audio.volume,
                    muted: self.audio.muted,
                })
            }
            MediaKey::MicMute => {
                self.request(Request::MicMute(!self.audio.mic_muted));
                self.show_osd(Reading::Microphone {
                    muted: self.audio.mic_muted,
                })
            }
            MediaKey::PlayPause
            | MediaKey::Pause
            | MediaKey::Next
            | MediaKey::Previous
            | MediaKey::Stop => {
                self.request(Request::Media(key));
                Task::none()
            }
        }
    }

    /// Shows the indicator of the hardware keys for a moment, on the dock's
    /// screen, never over a game.
    fn show_osd(&mut self, reading: Reading) -> Task<Message> {
        let preferred = self.docks().first().map(|(screen, _)| *screen);
        let screens: Vec<OutputRole> = self.snapshot.screens.iter().map(|s| s.role).collect();
        let screens = if screens.is_empty() {
            vec![OutputRole::Center]
        } else {
            screens
        };
        let Some(screen) = osd::screen_for(preferred, &screens, &self.anchored_roles()) else {
            self.osd = None;
            return self.close_osd();
        };
        self.osd = Some(Osd::new(reading, screen, Instant::now()));
        if self.osd_surface.is_some_and(|(_, on)| on == screen) {
            return Task::none();
        }
        let close = self.close_osd();
        let (id, open) = surfaces::open_surface(
            SurfaceSpec {
                role: SurfaceRole::Osd {
                    width: osd::WIDTH,
                    height: osd::HEIGHT,
                    margin_bottom: osd::MARGIN,
                },
                output: self.output_for_bar(screen),
                namespace: OSD_NAMESPACE.to_owned(),
            },
            self.snapshot.theme.is_dark(),
        );
        self.osd_surface = Some((id, screen));
        close.chain(open)
    }

    fn close_osd(&mut self) -> Task<Message> {
        match self.osd_surface.take() {
            Some((id, _)) => window::close(id),
            None => Task::none(),
        }
    }

    fn close_toasts(&mut self) -> Task<Message> {
        match self.toasts.take() {
            Some(surface) => window::close(surface.id),
            None => Task::none(),
        }
    }

    fn output_for_bar(&self, screen: OutputRole) -> OutputTarget {
        let first = self.docks().first().map(|(first, _)| *first) == Some(screen);
        let named = self.options.output.clone().filter(|_| first);
        match (named, self.screen(screen)) {
            (Some(name), _) => OutputTarget::OutputName(name),
            (None, Some(known)) if self.options.is_real(Backend::Compositor) => {
                OutputTarget::OutputName(known.name.clone())
            }
            _ => OutputTarget::Active,
        }
    }

    /// Where toasts go now: the bar's screen, its side, how many capsules
    /// show and the overlay that holds them. `None` when none is to show.
    fn toast_layout(&self) -> Option<(OutputRole, Side, usize, ToastGeometry)> {
        if self.notify.visible.is_empty() {
            return None;
        }
        let (screen, side) = self.toast_target()?;
        let thickness = self.toast_metrics().thickness.round() as u32;
        let shown = self.notify.visible.len().min(MAX_VISIBLE);
        let geometry = toast_geometry(side, shown, thickness);
        Some((screen, side, shown, geometry))
    }

    fn open_toasts(
        &mut self,
        screen: OutputRole,
        side: Side,
        shown: usize,
        geometry: ToastGeometry,
    ) -> Task<Message> {
        let (id, task) = surfaces::open_surface(
            SurfaceSpec {
                role: SurfaceRole::Toasts {
                    anchor: geometry.anchor,
                    width: geometry.width,
                    height: geometry.height,
                },
                output: self.output_for_bar(screen),
                namespace: TOASTS_NAMESPACE.to_owned(),
            },
            self.snapshot.theme.is_dark(),
        );
        self.toasts = Some(ToastSurface {
            id,
            screen,
            side,
            geometry,
            shown,
        });
        task.chain(self.toast_input_region())
    }

    /// The overlay takes the pointer on its capsules only: the shadow
    /// around them lets clicks through to the windows.
    fn toast_input_region(&self) -> Task<Message> {
        let Some(surface) = self.toasts else {
            return Task::none();
        };
        let (x, y, width, height) = surface.geometry.pile;
        surfaces::set_input_region(
            surface.id,
            (x as i32, y as i32, width as i32, height as i32),
        )
    }

    fn sync_toasts(&mut self) -> Task<Message> {
        self.notify.user_dnd = self.do_not_disturb;
        let anchored = self.anchored_roles();
        if !anchored.is_empty() {
            self.notify.hide_toasts();
        } else if self.notify.user_dnd {
            self.notify.hide_non_critical_toasts();
        }
        let layout = self.toast_layout();
        let open = self
            .toasts
            .map(|surface| (surface.screen, surface.geometry));
        let wanted = layout.map(|(screen, _, _, geometry)| (screen, geometry));
        match toast_surface_plan(open, wanted) {
            ToastSurfacePlan::Close => self.close_toasts(),
            ToastSurfacePlan::Open | ToastSurfacePlan::Relocate => {
                let (screen, side, shown, geometry) =
                    layout.expect("the plan opens a wanted overlay");
                let close = self.close_toasts();
                close.chain(self.open_toasts(screen, side, shown, geometry))
            }
            plan @ (ToastSurfacePlan::Keep | ToastSurfacePlan::Resize { .. }) => {
                let (Some(surface), Some((_, side, shown, geometry))) = (&mut self.toasts, layout)
                else {
                    return Task::none();
                };
                surface.side = side;
                surface.shown = shown;
                surface.geometry = geometry;
                let id = surface.id;
                match plan {
                    ToastSurfacePlan::Resize { size } => {
                        surfaces::resize_surface(id, size).chain(self.toast_input_region())
                    }
                    _ => Task::none(),
                }
            }
        }
    }

    /// The user closes a notice: its toast and its line in history go.
    fn dismiss_notice(&mut self, id: u32) -> Task<Message> {
        if self.notify.close(id) {
            self.request(Request::NotifyClose {
                id,
                reason: CloseReason::Dismissed.as_u32(),
            });
        }
        self.sync_toasts()
    }

    /// Tells the application which button was pressed. The notice is then
    /// done with, unless it asked to stay (`resident`).
    fn invoke_notice(&mut self, id: u32, key: String) -> Task<Message> {
        let Some(notice) = self.notify.notice(id) else {
            return Task::none();
        };
        let resident = notice.resident;
        self.request(Request::NotifyAction { id, key });
        if resident {
            self.notify.hide(id);
            return self.sync_toasts();
        }
        self.dismiss_notice(id)
    }

    /// A click on the notice: its default action when it has one (the
    /// application then shows what it was about), and its window comes to
    /// the front either way.
    fn open_notice(&mut self, id: u32) -> Task<Message> {
        let Some(notice) = self.notify.notice(id).cloned() else {
            return Task::none();
        };
        self.notify.mark_read(id);
        let default = notice.actions.iter().any(|(key, _)| key == "default");
        if let Some(window) = self.window_of_notice(&notice) {
            if let Some(popover) = &self.popover {
                self.send(Command::MoveToScreen {
                    window,
                    screen: popover.screen,
                });
            } else {
                self.send(Command::Activate { window });
            }
        }
        let close_pop = self.close_popover();
        let rest = if default {
            self.invoke_notice(id, "default".into())
        } else {
            self.dismiss_notice(id)
        };
        close_pop.chain(rest)
    }

    /// The window of the application that sent a notice: the one its
    /// desktop entry names, else the one of its name.
    fn window_of_notice(&self, notice: &Notice) -> Option<u64> {
        let names = notice.desktop_entry.iter().chain([&notice.app]);
        names.filter(|name| !name.is_empty()).find_map(|name| {
            let identity = self.identify(name);
            let owned = |app: &str| {
                app.eq_ignore_ascii_case(name)
                    || identity
                        .names
                        .iter()
                        .any(|own| own.eq_ignore_ascii_case(app))
            };
            let windows = self
                .snapshot
                .windows
                .iter()
                .filter(|window| owned(&window.app));
            // The one in sight rather than a minimized one.
            let mut windows: Vec<_> = windows.collect();
            windows.sort_by_key(|window| window.minimized);
            windows.first().map(|window| window.id)
        })
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        self.tell_glass();
        task
    }

    /// Where the liquid glass of each panel is now: the capsules of the
    /// notifications. The side bars are frosted glass, drawn from their
    /// pixels.
    fn glass(&self) -> HashMap<(&'static str, OutputRole), Vec<GlassShape>> {
        let mut glass = HashMap::new();
        if let Some(toasts) = &self.toasts {
            let metrics = self.toast_metrics();
            let (x, y, width, _) = toasts.geometry.pile;
            let step = metrics.thickness.round() as u32 + crate::model::notify::TOAST_GAP;
            let capsules = (0..toasts.shown as u32)
                .map(|index| GlassShape {
                    x: x as i32,
                    y: (y + index * step) as i32,
                    width: width as i32,
                    height: metrics.thickness.round() as i32,
                    radius: metrics.radius.round() as i32,
                })
                .collect();
            glass.insert((TOASTS_NAMESPACE, toasts.screen), capsules);
        }
        glass
    }

    /// Tells the compositor what changed in the liquid glass, and that the
    /// panels gone have none.
    fn tell_glass(&mut self) {
        if self.link.is_none() {
            return;
        }
        let glass = self.glass();
        if glass == self.glass_told {
            return;
        }
        let gone: Vec<_> = self
            .glass_told
            .keys()
            .filter(|key| !glass.contains_key(*key))
            .copied()
            .collect();
        for (namespace, screen) in gone {
            self.send(Command::SetGlass {
                namespace: namespace.to_owned(),
                screen,
                shapes: Vec::new(),
            });
        }
        for (&(namespace, screen), shapes) in &glass {
            if self.glass_told.get(&(namespace, screen)) != Some(shapes)
                && let Some(link) = &self.link
            {
                let _ = link.send(Command::SetGlass {
                    namespace: namespace.to_owned(),
                    screen,
                    shapes: shapes.clone(),
                });
            }
        }
        self.glass_told = glass;
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                self.now = Local::now();
                self.ticks += 1;
                if !self.options.is_real(Backend::Audio) {
                    self.levels = mock::levels(&self.audio, self.ticks).into_iter().collect();
                }
                // Ticks come once a minute: a little less than a minute
                // keeps the cards of the launcher fetched each minute.
                self.fetch_widgets_if_due(WIDGETS_REFRESH)
            }
            Message::Compositor(update) => self.compositor(update),
            Message::Backend(update) => self.backend(update),
            Message::StartupLoaded(data) => self.apply_startup(*data),
            Message::Installed(installed, catalog, games) => {
                self.installed_read(installed, catalog, games)
            }
            Message::IconsLoaded(icons) => {
                // Icons asked for before the theme changed again are stale.
                if icons.style() == Some(self.icon_style) {
                    self.icons = icons;
                }
                Task::none()
            }
            Message::Window(id, window::Event::Opened { size, .. }) => {
                if let Some(bar) = self.bar_mut(id) {
                    bar.size = (size.width.round() as u32, size.height.round() as u32);
                    return self.input_region(id);
                }
                if let Some(home) = self.homes.iter_mut().find(|home| home.id == id) {
                    home.surface = Some(size);
                    return Task::none();
                }
                if let Some(open) = self.launcher.as_mut().filter(|open| open.id == id) {
                    open.surface = Some(size);
                    return operation::focus(ui::launcher::search_id(None));
                }
                Task::none()
            }
            Message::Window(id, window::Event::Resized(size)) => {
                if let Some(bar) = self.bar_mut(id) {
                    bar.size = (size.width.round() as u32, size.height.round() as u32);
                    return self.input_region(id);
                }
                if let Some(home) = self.homes.iter_mut().find(|home| home.id == id) {
                    home.surface = Some(size);
                    return Task::none();
                }
                if let Some(open) = self.launcher.as_mut().filter(|open| open.id == id) {
                    open.surface = Some(size);
                }
                Task::none()
            }
            Message::Window(_, _) => Task::none(),
            Message::Closed(id) => {
                surfaces::on_surface_closed(id);
                self.closing_popups.retain(|(closing, _)| *closing != id);
                let pending_open = if self.closing_popups.is_empty() {
                    self.pending_popup
                        .take()
                        .map(|pending| self.open_popup(pending))
                        .unwrap_or_else(Task::none)
                } else {
                    Task::none()
                };
                // A click outside the menu closes it without telling more.
                if let Some((_, bar, ..)) = self.menu.take_if(|(menu, ..)| *menu == id) {
                    if let Some(bar) = self.bar_mut(bar) {
                        bar.hover_entry = None;
                    }
                    return self.input_region(bar).chain(pending_open);
                }
                if let Some((_, bar, _)) = self.tray_menu.take_if(|(menu, ..)| *menu == id) {
                    if let Some(bar) = self.bar_mut(bar) {
                        bar.hover_tray = None;
                    }
                    return self.input_region(bar).chain(pending_open);
                }
                let launcher = self.launcher.as_ref().is_some_and(|open| open.id == id);
                if launcher && let Some(open) = self.launcher.take() {
                    self.forget_launcher_pointer(open.screen);
                }
                let popover = self
                    .popover
                    .as_ref()
                    .is_some_and(|popover| popover.id == id);
                if popover {
                    self.popover = None;
                    self.request(Request::Levels(false));
                }
                self.homes.retain(|home| home.id != id);
                if self.toasts.as_ref().is_some_and(|surface| surface.id == id) {
                    self.toasts = None;
                }
                if self.osd_surface.is_some_and(|(osd, _)| osd == id) {
                    self.osd_surface = None;
                }
                self.bars.retain(|bar| bar.id != id);
                if launcher || popover {
                    return self.sync_toasts().chain(pending_open);
                }
                pending_open
            }
            Message::EntryHover(id, index) => {
                let Some(bar) = self.bar_mut(id) else {
                    return Task::none();
                };
                bar.hover_entry = index;
                let pinned = bar.pinned();
                if let (Some(drag), Some(to)) = (self.drag.as_mut(), index)
                    && to < pinned
                    && to != drag.at
                {
                    bar::reorder(&mut self.config.favorites, drag.at, to);
                    drag.at = to;
                    drag.moved = true;
                    self.rebuild_entries();
                }
                Task::none()
            }
            Message::EntryPress(id, index) => {
                let entry = self.bar(id).and_then(|bar| bar.entries.get(index));
                let pinned = entry.is_some_and(|entry| entry.pinned);
                self.drag = pinned.then_some(Drag {
                    at: index,
                    moved: false,
                });
                self.close_menu().chain(self.close_tray_menu())
            }
            Message::EntryRelease(id, index) => {
                if let Some(Drag { moved: true, .. }) = self.drag.take() {
                    self.save_favorites();
                    return Task::none();
                }
                let Some((screen, entry)) = self.bar(id).and_then(|bar| {
                    bar.entries
                        .get(index)
                        .map(|entry| (bar.screen, entry.clone()))
                }) else {
                    return Task::none();
                };
                let launcher_visible = self.launcher_visible_on(screen);
                self.notify.mark_app_read(&entry.identity.names);
                let close_pop = self.close_popover();
                match bar::left_click(&entry, screen, launcher_visible) {
                    Click::Launch => {
                        self.send(Command::OpenOn {
                            apps: entry.identity.names.clone(),
                            screen,
                        });
                        match &entry.identity.command {
                            Some(command) => spawn(command),
                            None => warn!(name = entry.identity.name, "no command to start this"),
                        }
                    }
                    Click::Activate(window) => self.send(Command::Activate { window }),
                    Click::Teleport(window) => self.send(Command::MoveToScreen { window, screen }),
                    Click::ToggleLauncher => {
                        return close_pop.chain(self.toggle_launcher(Some(screen)));
                    }
                }
                close_pop.chain(self.leave_launcher_of(id))
            }
            Message::EntryMiddle(id, index) => {
                let entry = self.bar(id).and_then(|bar| bar.entries.get(index)).cloned();
                if let Some(window) = entry.and_then(|entry| entry.windows.first().cloned()) {
                    self.send(Command::Close { window: window.id });
                }
                self.leave_launcher_of(id)
            }
            Message::EntryMenu(id, index) => {
                let Some(bar) = self.bar(id) else {
                    return Task::none();
                };
                let Some(entry) = bar.entries.get(index) else {
                    return Task::none();
                };
                let menu = bar::menu(entry, &self.present_screens());
                let size = (ui::menu::WIDTH, ui::menu::height(&menu));
                let rect =
                    self.metrics()
                        .entry_menu_rect(bar.side, bar.size.0, index, bar.pinned());
                let (parent, anchor) = self.menu_parent(id, rect);
                let spec = PopupSpec {
                    parent,
                    size,
                    anchor_rect: anchor,
                    side: Some(bar.side),
                };
                let key = entry.identity.key.clone();
                let close = self.close_menu().chain(self.close_tray_menu());
                let open = self.open_popup(PendingPopup::Entry {
                    spec,
                    bar_id: id,
                    key,
                });
                self.drag = None;
                close.chain(open)
            }
            Message::TrayHover(id, hover) => {
                let Some(bar) = self.bar_mut(id) else {
                    return Task::none();
                };
                bar.hover_tray = hover;
                Task::none()
            }
            Message::TrayClick(address) => {
                let (x, y) = self.tray_pointed(&address);
                let leave = self.leave_launcher_for_tray(&address);
                self.request(backend::Request::TrayActivate { address, x, y });
                leave
            }
            Message::TrayMiddle(address) => {
                let (x, y) = self.tray_pointed(&address);
                let leave = self.leave_launcher_for_tray(&address);
                self.request(backend::Request::TraySecondary { address, x, y });
                leave
            }
            Message::TrayMenu(id, index) => {
                let Some(bar) = self.bar(id) else {
                    return Task::none();
                };
                let Some(item) = self.tray.get(index) else {
                    return Task::none();
                };
                // No menu to show: the item draws its own (Wine and other
                // X11 tray icons do).
                if item.menu.is_none() || item.menu_path.is_none() {
                    let address = item.address.clone();
                    let (x, y) = self.tray_point(id, index);
                    self.request(backend::Request::TrayContextMenu { address, x, y });
                    // The item's own menu opens under the launcher.
                    let leave = self.leave_launcher_of(id);
                    return self.close_tray_menu().chain(self.close_menu()).chain(leave);
                }
                let height = ui::tray_menu::height(item);
                let size = (ui::tray_menu::WIDTH, height);
                let rect = self.metrics().tray_menu_rect(
                    bar.side,
                    bar.size.0,
                    bar.size.1.max(1080),
                    self.tray.len(),
                    index,
                    self.snapshot.layout_label().is_some(),
                    self.battery.is_some(),
                );
                let (parent, anchor) = self.menu_parent(id, rect);
                let spec = PopupSpec {
                    parent,
                    size,
                    anchor_rect: anchor,
                    side: Some(bar.side),
                };
                let address = item.address.clone();
                let close = self.close_tray_menu().chain(self.close_menu());
                let open = self.open_popup(PendingPopup::Tray {
                    spec,
                    bar_id: id,
                    address,
                });
                close.chain(open)
            }
            Message::TrayMenuItemClick {
                address,
                menu_path,
                id,
            } => {
                self.request(backend::Request::TrayMenuItem {
                    address,
                    menu_path,
                    id,
                });
                self.close_tray_menu()
            }
            Message::Launcher(asked) => self.toggle_launcher(asked),
            Message::Menu(action) => {
                let Some((_, parent, key, cached)) = self.menu.clone() else {
                    return Task::none();
                };
                let Some(entry) = cached.or_else(|| self.entry_for_menu(parent, &key)) else {
                    return self.close_menu();
                };
                // What starts or shows an application leaves the launcher.
                let leaves = matches!(
                    action,
                    MenuAction::OpenOn(_) | MenuAction::Run { .. } | MenuAction::NewWindow
                );
                match action {
                    // An open application comes to that screen; a closed
                    // one starts there.
                    MenuAction::OpenOn(screen) => match entry.windows.first() {
                        Some(window) => self.send(Command::MoveToScreen {
                            window: window.id,
                            screen,
                        }),
                        None => {
                            self.send(Command::OpenOn {
                                apps: entry.identity.names.clone(),
                                screen,
                            });
                            if let Some(command) = &entry.identity.command {
                                spawn(command);
                            }
                        }
                    },
                    MenuAction::Run { command, .. } => spawn(&command),
                    MenuAction::NewWindow => {
                        if let Some(command) = &entry.identity.command {
                            spawn(command);
                        }
                    }
                    MenuAction::Pin => {
                        bar::pin(&mut self.config.favorites, &entry);
                        self.save_favorites();
                    }
                    MenuAction::Unpin => {
                        let (catalog, games) = (&self.catalog, &self.games);
                        let identify = |name: &str| identify(catalog, games, name);
                        bar::unpin(&mut self.config.favorites, &entry, &identify);
                        self.save_favorites();
                    }
                    MenuAction::Close(window) => self.send(Command::Close { window }),
                }
                self.rebuild_entries();
                let leave = if !leaves {
                    Task::none()
                } else if self.launcher.is_some() {
                    self.update(Message::CloseLauncher)
                } else {
                    self.leave_launcher_of(parent)
                };
                Task::batch([self.close_menu(), leave])
            }
            Message::Key(event) => self.key(event),
            Message::CloseLauncher => match self.launcher.take() {
                Some(open) => {
                    self.forget_launcher_pointer(open.screen);
                    // Its menus go with it.
                    let menus = self.close_menu().chain(self.close_tray_menu());
                    menus
                        .chain(window::close(open.id))
                        .chain(self.sync_toasts())
                }
                None => Task::none(),
            },
            Message::ToggleMixer => {
                if let Some(popover) = &mut self.popover {
                    popover.mixer = !popover.mixer;
                    let shown = popover.mixer;
                    self.request(Request::Levels(shown));
                }
                Task::none()
            }
            Message::Toggle(toggle) => {
                match toggle {
                    Toggle::Network => self.request(Request::Network(!self.network.on)),
                    Toggle::Bluetooth => self.request(Request::Bluetooth(!self.bluetooth.on)),
                    Toggle::DoNotDisturb => {
                        self.do_not_disturb = !self.do_not_disturb;
                        return self.sync_toasts();
                    }
                    // Kept for when there is a night light: for now it only
                    // remembers its position.
                    Toggle::NightLight => self.night_light = !self.night_light,
                }
                // Simulated, the theme already changed.
                self.follow_icon_style()
            }
            Message::Volume(volume) => {
                self.audio_changed_at = Some(Instant::now());
                self.request(Request::Volume(mixer::clamp(volume)));
                if self.audio.muted && volume > 0.0 {
                    self.request(Request::Mute(false));
                }
                Task::none()
            }
            Message::VolumeMute => {
                self.request(Request::Mute(!self.audio.muted));
                Task::none()
            }
            Message::SelectOutput(name) => {
                self.request(Request::SelectOutput(name));
                Task::none()
            }
            Message::Brightness(level) => {
                self.request(Request::Brightness(
                    level.clamp(services::MIN_BRIGHTNESS, 1.0),
                ));
                Task::none()
            }
            Message::StreamVolume(key, volume) => {
                let volume = mixer::clamp(volume);
                let line = self
                    .mixer_lines()
                    .into_iter()
                    .find(|line| line.identity.key == key);
                if let Some(line) = line {
                    self.audio_changed_at = Some(Instant::now());
                    self.request(Request::StreamVolume(line.streams, volume));
                    if self.volumes.remember(&key, volume, line.muted) {
                        self.save_volumes();
                    }
                }
                Task::none()
            }
            Message::StreamMute(key) => {
                let line = self
                    .mixer_lines()
                    .into_iter()
                    .find(|line| line.identity.key == key);
                if let Some(line) = line {
                    self.request(Request::StreamMute(line.streams, !line.muted));
                    if self.volumes.remember(&key, line.volume, !line.muted) {
                        self.save_volumes();
                    }
                }
                Task::none()
            }
            Message::LockSession => {
                if let Some(popover) = &mut self.popover {
                    popover.confirm = None;
                    popover.screenshot_prompt = false;
                }
                if !self.options.is_real(Backend::Session) {
                    info!("session lock simulated: nothing was done");
                    if let Some(popover) = &mut self.popover {
                        popover.note =
                            Some("« Verrouiller » : simulé, rien n'a été fait.".to_owned());
                    }
                    return Task::none();
                }
                #[cfg(windows)]
                {
                    info!("locking Windows workstation");
                    if let Err(err) = backend::lock_workstation() {
                        return self
                            .update(Message::SessionRefused(format!("Verrouiller : {err}")));
                    }
                    let close_pop = self.close_popover();
                    close_pop.chain(self.update(Message::CloseLauncher))
                }
                #[cfg(not(windows))]
                {
                    if self.link.is_none() {
                        return self.update(Message::SessionRefused(
                            "Verrouiller : le compositeur ne répond pas.".to_owned(),
                        ));
                    }
                    info!("locking session");
                    self.send(Command::Lock);
                    let close_pop = self.close_popover();
                    close_pop.chain(self.update(Message::CloseLauncher))
                }
            }
            Message::Session(action) => {
                if let Some(popover) = &mut self.popover {
                    popover.confirm = Some(action);
                    popover.note = None;
                }
                Task::none()
            }
            Message::Confirm(confirmed) => {
                let action = self
                    .popover
                    .as_mut()
                    .and_then(|popover| popover.confirm.take());
                let Some(action) = action.filter(|_| confirmed) else {
                    return Task::none();
                };
                if !self.options.is_real(Backend::Session) {
                    info!(?action, "session action simulated: nothing was done");
                    if let Some(popover) = &mut self.popover {
                        popover.note = Some(format!(
                            "« {} » : simulé, rien n'a été fait.",
                            action.verb()
                        ));
                    }
                    return Task::none();
                }
                info!(?action, "session action");
                #[cfg(windows)]
                {
                    if action == SessionAction::Logout {
                        if self.link.is_none() {
                            let reason = "le gestionnaire de fenêtres ne répond pas.";
                            return self.update(Message::SessionRefused(action.failure(reason)));
                        }
                        self.send(Command::Quit);
                        return Task::none();
                    }
                    Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || action.execute_windows())
                                .await
                                .map_err(|e| e.to_string())
                                .and_then(|res| res)
                                .err()
                                .map(|err| action.failure(&err))
                        },
                        |refusal| refusal,
                    )
                    .and_then(|refusal| Task::done(Message::SessionRefused(refusal)))
                }
                #[cfg(not(windows))]
                {
                    let lock_before_suspend =
                        action == SessionAction::Suspend && self.link.is_some();
                    if lock_before_suspend {
                        // Best-effort non-blocking lock before suspending; if no
                        // locker binary is installed, the compositor logs a
                        // warning and suspend proceeds normally.
                        self.send(Command::Lock);
                    }
                    let Some(command) = action.command() else {
                        // Logging out: the compositor quits, and the session
                        // with it.
                        if self.link.is_none() {
                            let reason = "le compositeur ne répond pas.";
                            return self.update(Message::SessionRefused(action.failure(reason)));
                        }
                        self.send(Command::Quit);
                        return Task::none();
                    };
                    Task::perform(
                        async move {
                            if lock_before_suspend {
                                // Give the locker a brief moment to bind
                                // ext-session-lock-v1 before S3 freezes the GPU.
                                tokio::time::sleep(Duration::from_millis(200)).await;
                            }
                            let run = tokio::process::Command::new(command[0])
                                .args(&command[1..])
                                .output()
                                .await;
                            match run {
                                Ok(output) if output.status.success() => None,
                                Ok(output) => {
                                    let said = String::from_utf8_lossy(&output.stderr);
                                    Some(action.failure(&said))
                                }
                                Err(error) => Some(action.failure(&error.to_string())),
                            }
                        },
                        |refusal| refusal,
                    )
                    .and_then(|refusal| Task::done(Message::SessionRefused(refusal)))
                }
            }
            Message::SessionRefused(why) => {
                warn!(why, "session action refused");
                if let Some(popover) = &mut self.popover {
                    popover.note = Some(why);
                }
                Task::none()
            }
            Message::ScreenshotMenu => {
                if let Some(popover) = &mut self.popover {
                    popover.screenshot_prompt = !popover.screenshot_prompt;
                    popover.confirm = None;
                }
                Task::none()
            }
            Message::CancelScreenshot => {
                if let Some(popover) = &mut self.popover {
                    popover.screenshot_prompt = false;
                }
                Task::none()
            }
            Message::Screenshot(target) => {
                if let Some(popover) = &mut self.popover {
                    popover.screenshot_prompt = false;
                }
                self.send(Command::Screenshot { target });
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::Settings => {
                spawn(&settings_command(&self.options.config));
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::NoticeDismiss(id) => self.dismiss_notice(id),
            Message::NoticeOpen(id) => self.open_notice(id),
            Message::NoticeAction { id, key } => self.invoke_notice(id, key),
            Message::ExpireOsd => {
                if self.osd.is_some_and(|osd| osd.expired(Instant::now())) {
                    self.osd = None;
                    return self.close_osd();
                }
                Task::none()
            }
            Message::ExpireToasts => {
                for id in self.notify.expire(Instant::now()) {
                    self.request(Request::NotifyClose {
                        id,
                        reason: CloseReason::Expired.as_u32(),
                    });
                }
                self.sync_toasts()
            }
            Message::ClearNotices => {
                for id in self.notify.clear() {
                    self.request(Request::NotifyClose {
                        id,
                        reason: CloseReason::Dismissed.as_u32(),
                    });
                }
                self.sync_toasts()
            }
            Message::PopoverToggle(screen, kind) => self.toggle_popover(screen, kind),
            Message::ClosePopover => self.close_popover(),
            Message::CalendarMonth(delta) => {
                let this_month = crate::model::calendar::month_start(self.now.date_naive());
                if let Some(popover) = &mut self.popover {
                    popover.month = if delta == 0 {
                        this_month
                    } else {
                        crate::model::calendar::shift_month(popover.month, delta)
                    };
                }
                Task::none()
            }
            Message::ToggleQwerty => {
                let on = !self.snapshot.qwerty;
                self.send(Command::SetQwerty { on });
                Task::none()
            }
            Message::Query(target, query) => {
                if let Some((text, page)) = self.search_of(target) {
                    *text = query;
                    *page = 0;
                }
                Task::none()
            }
            Message::Page(target, page) => {
                let Some((screen, query, _, surface)) = self.grid_of(target) else {
                    return Task::none();
                };
                let page = self.clamped_page(screen, &query, page, surface);
                if let Some((_, shown)) = self.search_of(target) {
                    *shown = page;
                }
                Task::none()
            }
            Message::CardPage(card, page) => {
                match card {
                    crate::ui::cards::CardKind::Games => self.games_page = page,
                    crate::ui::cards::CardKind::Calendar => self.calendar_page = page,
                }
                self.editing_game = None;
                Task::none()
            }
            Message::TurnPage(target, forward) => {
                let Some((screen, query, current, surface)) = self.grid_of(target) else {
                    return Task::none();
                };
                let count = self.filtered_apps(&query).len();
                let size = self.page_size_on(screen, surface);
                let next = launcher::turn_page(current, count, size, forward);
                if let Some((_, shown)) = self.search_of(target) {
                    *shown = next;
                }
                Task::none()
            }
            Message::Submit(target) => {
                let Some((screen, query, ..)) = self.grid_of(target) else {
                    return Task::none();
                };
                let found = self.filtered_apps(&query);
                let Some(app_id) = found.first().map(|app| app.id.clone()) else {
                    return Task::none();
                };
                // The search is emptied once the application is started.
                if let Some((text, page)) = self.search_of(target) {
                    text.clear();
                    *page = 0;
                }
                self.update(Message::LaunchApp(screen, app_id))
            }
            Message::LaunchApp(screen, key) => {
                let identity = self.identify(&key);
                self.notify.mark_app_read(&identity.names);
                let existing = self.snapshot.windows.iter().find(|window| {
                    identity
                        .names
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&window.app))
                });
                if let Some(window) = existing {
                    if window.screen == screen {
                        self.send(Command::Activate { window: window.id });
                    } else {
                        self.send(Command::MoveToScreen {
                            window: window.id,
                            screen,
                        });
                    }
                } else {
                    self.send(Command::OpenOn {
                        apps: identity.names.clone(),
                        screen,
                    });
                    match &identity.command {
                        Some(command) => spawn(command),
                        None => warn!(name = identity.name, "no command known to start this"),
                    }
                }
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::AppMenu(surface_id, _screen, key) => {
                let Some(entry) = self.entry_for_menu(surface_id, &key) else {
                    return Task::none();
                };
                let menu = bar::menu(&entry, &self.present_screens());
                let size = (ui::menu::WIDTH, ui::menu::height(&menu));
                let anchor = (200, 320, 1, 1);
                let spec = PopupSpec {
                    parent: surface_id,
                    size,
                    anchor_rect: anchor,
                    side: None,
                };
                let close = self.close_menu().chain(self.close_tray_menu());
                let entry_key = entry.identity.key.clone();
                let open = self.open_popup(PendingPopup::App {
                    spec,
                    surface_id,
                    key: entry_key,
                    entry: Box::new(entry),
                });
                close.chain(open)
            }
            Message::PopupCloseTimeout(id) => {
                let before = self.closing_popups.len();
                self.closing_popups.retain(|(closing, _)| *closing != id);
                if self.closing_popups.len() != before {
                    debug!(?id, "popup close timed out; releasing pending popup queue");
                }
                if self.closing_popups.is_empty() {
                    self.pending_popup
                        .take()
                        .map(|pending| self.open_popup(pending))
                        .unwrap_or_else(Task::none)
                } else {
                    Task::none()
                }
            }
            Message::DailyTaskToggle(id) => {
                self.widgets.toggle_daily_task(&id);
                Task::none()
            }
            Message::GameNoteEdit(target, key, current) => {
                self.editing_game = Some((target, key, current));
                operation::focus(ui::cards::game_note_input_id(target))
            }
            Message::GameNoteDraft(text) => {
                if let Some((_, _, draft)) = &mut self.editing_game {
                    *draft = text;
                }
                Task::none()
            }
            Message::GameNoteSave => {
                if let Some((_, key, draft)) = self.editing_game.take() {
                    self.widgets.game_notes.set(key, draft);
                    self.invalidate_started_games();
                    if let Err(error) = self.widgets.game_notes.save(&self.options.state_dir) {
                        warn!(%error, "cannot save game notes");
                    }
                }
                Task::none()
            }
            Message::GameNoteCancel => {
                self.editing_game = None;
                Task::none()
            }
            Message::LaunchGame(key) => {
                let games = self.started_games();
                if let Some(game) = games.iter().find(|g| g.key == key) {
                    if let Some(id) = game.steam_id {
                        self.send(Command::OpenOn {
                            apps: vec![format!("steam_app_{id}")],
                            screen: OutputRole::Center,
                        });
                    }
                    if let Some(command) = &game.command {
                        spawn(command);
                    }
                }
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::RefreshDailyTasks => self.fetch_daily_tasks(),
            Message::DailyTasksLoaded(seq, result) => {
                if seq != self.tasks_fetch_seq {
                    return Task::none();
                }
                self.tasks_fetching = false;
                match result {
                    Ok(items) => {
                        self.widgets.daily_tasks = items;
                        self.widgets.daily_tasks_status = DailyTasksStatus::Ready;
                    }
                    Err(error) => {
                        warn!(?error, "failed to load daily tasks");
                        if matches!(error, TasksError::Unauthorized) {
                            self.widgets.daily_tasks.clear();
                        }
                        self.widgets.daily_tasks_status =
                            DailyTasksStatus::Error(error.user_message().to_owned());
                    }
                }
                Task::none()
            }
            Message::RefreshProjectTasks => self.fetch_project_tasks(),
            Message::ProjectTasksLoaded(seq, result) => {
                if seq != self.foundry_fetch_seq {
                    return Task::none();
                }
                self.foundry_fetching = false;
                match result {
                    Ok(items) => {
                        self.widgets.project_tasks = items;
                        self.widgets.project_tasks_status = ProjectTasksStatus::Ready;
                    }
                    Err(error) => {
                        warn!(?error, "failed to load Kama-Foundry tickets");
                        if matches!(error, FoundryError::Unauthorized) {
                            self.widgets.project_tasks.clear();
                        }
                        self.widgets.project_tasks_status =
                            ProjectTasksStatus::Error(error.user_message().to_owned());
                    }
                }
                Task::none()
            }
            Message::TokensLoaded(tokens) => {
                if !self.options.is_real(Backend::Compositor) {
                    return Task::none();
                }
                let tasks_changed = tokens.tasks != self.config.tasks_token;
                let foundry_changed = tokens.foundry != self.config.foundry_token;
                self.config.tasks_token = tokens.tasks.clone();
                self.config.foundry_token = tokens.foundry.clone();
                let mut tasks = Vec::new();
                if tasks_changed {
                    tasks.push(self.reset_daily_tasks_for_config());
                } else if self.config.tasks_token.is_none()
                    && matches!(self.widgets.daily_tasks_status, DailyTasksStatus::Loading)
                {
                    self.widgets.daily_tasks_status = DailyTasksStatus::MissingToken;
                }
                if foundry_changed {
                    tasks.push(self.reset_project_tasks_for_config());
                } else if self.config.foundry_token.is_none()
                    && matches!(
                        self.widgets.project_tasks_status,
                        ProjectTasksStatus::Loading
                    )
                {
                    self.widgets.project_tasks_status = ProjectTasksStatus::MissingToken;
                }
                Task::batch(tasks)
            }
            Message::OpenProjectTask(url) | Message::OpenExternalUrl(url) => {
                if let Err(error) = coquille_apps::open_url(&url) {
                    warn!(%url, %error, "failed to open URL");
                }
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::OpenSyncthing => {
                if let Some(url) = self.syncthing.web_url.clone() {
                    return self.update(Message::OpenExternalUrl(url));
                }
                Task::none()
            }
            Message::OpenGdrive => {
                if !self.options.is_real(Backend::Gdrive) {
                    if self.gdrive.mounted {
                        self.gdrive.mounted = false;
                        self.gdrive.state = GdriveState::Unmounted;
                        self.gdrive.detail = None;
                    } else {
                        self.gdrive.mounted = true;
                        self.gdrive.state = GdriveState::Idle;
                        self.gdrive.detail = None;
                    }
                    return Task::none();
                }
                if self.gdrive.mounted {
                    if let Some(path) = self.gdrive.mount_point.clone() {
                        spawn(&files_command(&path));
                        let close_pop = self.close_popover();
                        return close_pop.chain(self.update(Message::CloseLauncher));
                    }
                } else if self.gdrive.mount_point.is_some() {
                    self.request(Request::GdriveMount);
                }
                Task::none()
            }
            // The messages added for the layer shell are handled by it.
            #[cfg(target_os = "linux")]
            _ => Task::none(),
        }
    }

    /// The search and the page of a launcher: the one over a window
    /// (`None`), or the one always there on a screen.
    fn search_of(&mut self, target: Option<OutputRole>) -> Option<(&mut String, &mut usize)> {
        match target {
            None => self
                .launcher
                .as_mut()
                .map(|open| (&mut open.query, &mut open.page)),
            Some(screen) => self
                .homes
                .iter_mut()
                .find(|home| home.screen == screen)
                .map(|home| (&mut home.query, &mut home.page)),
        }
    }

    /// The screen, search, page and size of a launcher.
    fn grid_of(
        &self,
        target: Option<OutputRole>,
    ) -> Option<(OutputRole, String, usize, Option<Size>)> {
        match target {
            None => self
                .launcher
                .as_ref()
                .map(|open| (open.screen, open.query.clone(), open.page, open.surface)),
            Some(screen) => self
                .homes
                .iter()
                .find(|home| home.screen == screen)
                .map(|home| (screen, home.query.clone(), home.page, home.surface)),
        }
    }

    fn compositor(&mut self, update: compositor::Update) -> Task<Message> {
        match update {
            compositor::Update::Connected(link) => {
                self.link = Some(link);
                // A new compositor knows none of it.
                self.glass_told.clear();
                Task::none()
            }
            compositor::Update::Disconnected => {
                self.link = None;
                Task::none()
            }
            compositor::Update::Event(Event::ToggleLauncher { screen }) => {
                self.toggle_launcher(screen)
            }
            compositor::Update::Event(Event::ConfigChanged) => self.reload_config(),
            compositor::Update::Event(Event::Brightness { up }) => {
                let Some(level) = self.brightness else {
                    return Task::none();
                };
                let level = services::brightness_step(level, up);
                self.request(Request::Brightness(level));
                self.show_osd(Reading::Brightness { level })
            }
            compositor::Update::Event(Event::Media { key }) => self.media_key(key),
            compositor::Update::Event(Event::State(snapshot)) => {
                let could_poll = self.should_poll_widgets();
                let prev_focused = self
                    .snapshot
                    .windows
                    .iter()
                    .find(|w| w.active && !w.minimized)
                    .map(|w| w.id);
                self.snapshot = snapshot;
                // Mark notifications read when an app's window gains focus.
                if let Some(focused) = self
                    .snapshot
                    .windows
                    .iter()
                    .find(|w| w.active && !w.minimized)
                    && Some(focused.id) != prev_focused
                {
                    let names = self.identify(&focused.app).names;
                    self.notify.mark_app_read(&names);
                }
                // The screens are known: each gets its bar.
                let stale = self.drop_stale_bars();
                let show = Task::batch([stale, self.show_bars(), self.sync_homes()]);
                self.rebuild_entries();
                // A game took the screen of the launcher: the launcher goes.
                let screen = self.launcher.as_ref().map(|open| open.screen);
                let held = screen.and_then(|role| self.screen(role));
                let elsewhere = !self.every_screen_held();
                let close = if held.is_some_and(|screen| screen.anchored) && elsewhere {
                    self.update(Message::CloseLauncher)
                } else {
                    Task::none()
                };
                let pop_held = self
                    .popover
                    .as_ref()
                    .and_then(|p| self.screen(p.screen))
                    .is_some_and(|s| s.anchored);
                let close_pop = if pop_held && elsewhere {
                    self.close_popover()
                } else {
                    Task::none()
                };
                let icons = self.follow_icon_style();
                let toasts = self.sync_toasts();
                let widgets = if !could_poll && self.should_poll_widgets() {
                    self.fetch_widgets_if_due(WIDGETS_REFRESH)
                } else {
                    Task::none()
                };
                Task::batch([close, close_pop, show, icons, toasts, widgets])
            }
        }
    }

    fn backend(&mut self, update: backend::Update) -> Task<Message> {
        match update {
            backend::Update::Link(backend, link) => {
                self.links.insert(backend, link);
            }
            backend::Update::Audio(mut audio) => {
                // An application that starts playing gets back the volume
                // it had last time.
                let known: Vec<u32> = self.audio.streams.iter().map(|stream| stream.id).collect();
                let mut restored = Vec::new();
                for stream in audio
                    .streams
                    .iter()
                    .filter(|stream| !known.contains(&stream.id))
                {
                    let key = self.identify(&stream.app).key;
                    if let Some(saved) = self.volumes.restore(&key, stream) {
                        restored.push((stream.id, saved));
                    }
                }
                // While a volume slider is being dragged (or just released), keep
                // the optimistic values so snapshots already in flight cannot snap
                // the handle backwards.
                if self
                    .audio_changed_at
                    .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
                {
                    audio.volume = self.audio.volume;
                    audio.muted = self.audio.muted;
                    for stream in &mut audio.streams {
                        if let Some(prev) =
                            self.audio.streams.iter().find(|prev| prev.id == stream.id)
                        {
                            stream.volume = prev.volume;
                        }
                    }
                }
                self.audio = audio;
                for (id, saved) in restored {
                    self.request(Request::StreamVolume(vec![id], saved.volume));
                    self.request(Request::StreamMute(vec![id], saved.muted));
                }
            }
            backend::Update::Levels(levels) => self.levels = levels.into_iter().collect(),
            backend::Update::Network(switch) => self.network = switch,
            backend::Update::Bluetooth(switch) => self.bluetooth = switch,
            backend::Update::Brightness(level) => self.brightness = level,
            backend::Update::Battery(now) => {
                let before = std::mem::replace(&mut self.battery, now);
                if let Some(alert) = now.and_then(|now| battery::alert(before, now)) {
                    return self.warn_battery(alert);
                }
            }
            backend::Update::Syncthing(syncthing) => self.syncthing = syncthing,
            backend::Update::Gdrive(gdrive) => self.gdrive = gdrive,
            backend::Update::Installed(installed) => return self.read_installed(installed),
            backend::Update::Tray(items) => self.tray = items,
            backend::Update::Notify(notice) => {
                self.notify.user_dnd = self.do_not_disturb;
                let bars = self.notify_bars();
                let anchored = self.anchored_roles();
                self.notify.ingest(notice, &bars, &anchored);
                return self.sync_toasts();
            }
            backend::Update::NotifyClosed { id, reason } => {
                if self.notify.close(id) {
                    self.request(Request::NotifyClose { id, reason });
                }
                return self.sync_toasts();
            }
        }
        Task::none()
    }

    fn key(&mut self, event: keyboard::Event) -> Task<Message> {
        use keyboard::key::Named;
        let keyboard::Event::KeyPressed { key, .. } = event else {
            return Task::none();
        };
        let keyboard::Key::Named(named) = key else {
            return Task::none();
        };
        if named == Named::Escape {
            if self.editing_game.is_some() {
                return self.update(Message::GameNoteCancel);
            }
            if let Some(popover) = &self.popover {
                if popover.confirm.is_some() {
                    return self.update(Message::Confirm(false));
                }
                return self.update(Message::ClosePopover);
            }
        }
        if self.launcher.is_none() {
            return Task::none();
        }
        match named {
            Named::Escape => self.update(Message::CloseLauncher),
            Named::PageDown => self.update(Message::TurnPage(None, true)),
            Named::PageUp => self.update(Message::TurnPage(None, false)),
            _ => Task::none(),
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![iced::event::listen_with(|event, _, id| match event {
            iced::Event::Window(
                ev @ (window::Event::Opened { .. } | window::Event::Resized(_)),
            ) => Some(Message::Window(id, ev)),
            iced::Event::Window(window::Event::Closed) => Some(Message::Closed(id)),
            _ => None,
        })];
        // The clock; with the mixer open, the made-up levels move faster.
        let simulated_levels =
            !self.options.is_real(Backend::Audio) && self.popover.as_ref().is_some_and(|p| p.mixer);
        // Otherwise once a minute, when the minute shown changes: each tick
        // redraws every surface of the dock.
        if simulated_levels {
            let pace = Duration::from_millis(120);
            subscriptions.push(iced::time::every(pace).map(|_| Message::Tick));
        } else {
            subscriptions.push(crate::backend::clock::subscription().map(|()| Message::Tick));
        }
        // The indicator of the hardware keys and the timed toasts go when
        // their time is up: one wake-up at the deadline, none for sticky
        // toasts. A changing period restarts the timer, always aimed at the
        // same deadline; after a tick the next deadline is picked up.
        let now = Instant::now();
        if let Some(osd) = self.osd {
            subscriptions
                .push(iced::time::every(until(now, osd.until)).map(|_| Message::ExpireOsd));
        }
        if let Some(deadline) = self.notify.next_expiry() {
            subscriptions
                .push(iced::time::every(until(now, deadline)).map(|_| Message::ExpireToasts));
        }
        if self.launcher.is_some() || self.popover.is_some() || self.editing_game.is_some() {
            // Every key, the ones the search field used too: Escape closes
            // the launcher even while typing.
            subscriptions.push(iced::event::listen_with(|event, _, _| match event {
                iced::Event::Keyboard(
                    event @ keyboard::Event::KeyPressed {
                        key:
                            keyboard::Key::Named(
                                keyboard::key::Named::Escape
                                | keyboard::key::Named::PageDown
                                | keyboard::key::Named::PageUp,
                            ),
                        ..
                    },
                ) => Some(Message::Key(event)),
                _ => None,
            }));
        }
        if self.options.is_real(Backend::Compositor) {
            #[cfg(windows)]
            let endpoint = coquille_ipc::default_endpoint();
            #[cfg(not(windows))]
            let endpoint = coquille_ipc::socket_from_env();
            if let Some(socket) = endpoint {
                let link = compositor::subscription(socket).map(Message::Compositor);
                subscriptions.push(link);
            }
        }
        if self.options.is_real(Backend::Audio) {
            subscriptions.push(backend::audio::subscription().map(Message::Backend));
        }
        if self.options.is_real(Backend::Network) {
            subscriptions.push(services::network_subscription().map(Message::Backend));
        }
        if self.options.is_real(Backend::Bluetooth) {
            subscriptions.push(services::bluetooth_subscription().map(Message::Backend));
        }
        if self.options.is_real(Backend::Brightness) {
            subscriptions.push(services::brightness_subscription().map(Message::Backend));
        }
        #[cfg(target_os = "linux")]
        if self.options.is_real(Backend::Tray) {
            subscriptions.push(backend::tray::subscription().map(Message::Backend));
        }
        if self.options.is_real(Backend::Battery) {
            subscriptions.push(backend::battery::subscription().map(Message::Backend));
        }
        if self.options.is_real(Backend::Syncthing) {
            subscriptions.push(backend::syncthing::subscription().map(Message::Backend));
        }
        if self.options.is_real(Backend::Gdrive) {
            subscriptions.push(backend::gdrive::subscription().map(Message::Backend));
        }
        #[cfg(target_os = "linux")]
        if self.options.is_real(Backend::Notifications) {
            subscriptions.push(backend::notify::subscription().map(Message::Backend));
        }
        subscriptions.push(backend::installed::subscription().map(Message::Backend));
        Subscription::batch(subscriptions)
    }

    pub fn view(&self, id: window::Id) -> Element<'_, Message> {
        let palette = self.palette();
        if let Some(bar) = self.bar(id) {
            return ui::sidebar::view(self, bar, palette);
        }
        if let Some((_, parent, key, cached)) = self.menu.as_ref().filter(|(menu, ..)| *menu == id)
        {
            if let Some(entry) = cached.as_ref() {
                return ui::menu::view(self, entry);
            }
            let entries = self.bar(*parent).map(|bar| bar.entries.as_slice());
            let mut entries = entries.unwrap_or_default().iter();
            if let Some(entry) = entries.find(|entry| entry.identity.key == *key) {
                return ui::menu::view(self, entry);
            }
        }
        if let Some((_, _, address)) = self.tray_menu.as_ref().filter(|(menu, ..)| *menu == id)
            && let Some(item) = self.tray.iter().find(|item| item.address == *address)
        {
            return ui::tray_menu::view(self, item);
        }
        if let Some(popover) = self.popover.as_ref().filter(|popover| popover.id == id) {
            return ui::popover::view(self, popover, palette);
        }
        if let Some(home) = self.homes.iter().find(|home| home.id == id) {
            return ui::launcher::view(
                self,
                home.id,
                home.screen,
                &home.query,
                home.page,
                home.surface,
                ui::launcher::LauncherMode::Home,
                palette,
            );
        }
        if let Some(open) = self.launcher.as_ref().filter(|open| open.id == id) {
            return ui::launcher::view(
                self,
                open.id,
                open.screen,
                &open.query,
                open.page,
                open.surface,
                ui::launcher::LauncherMode::Overlay,
                palette,
            );
        }
        if let Some(surface) = self.toasts.as_ref().filter(|surface| surface.id == id) {
            return ui::toasts::view(self, surface);
        }
        if let Some(osd) = self
            .osd
            .filter(|_| self.osd_surface.is_some_and(|(s, _)| s == id))
        {
            return ui::osd::view(osd.reading, self.palette());
        }
        iced::widget::space().into()
    }

    pub fn style(&self, _theme: &iced::Theme) -> iced::theme::Style {
        iced::theme::Style {
            background_color: Color::TRANSPARENT,
            text_color: self.palette().text,
        }
    }
}

/// The applications of the launcher, from A to Z. Steam writes a desktop
/// file for each game: those are listed with the games, not here.
fn launcher_apps(catalog: &Catalog) -> Vec<App> {
    let mut apps = catalog.apps().to_vec();
    apps.retain(|app| steam::game_of_command(&app.command).is_none());
    launcher::sort_by_name(&mut apps, |app| &app.name);
    apps
}

/// Reads the configuration of the dock.
fn read_config(path: &Path, catalog: &Catalog, games: &[Game]) -> Config {
    let mut config = config::load(path);
    coquille_ui::shine::set_motion(config.animations);
    // A favorite written twice under two names would show once and break
    // the count: keep the first name of each application.
    let mut seen = Vec::new();
    config.favorites.retain(|name| {
        let key = identify(catalog, games, name).key;
        let new = !seen.contains(&key);
        seen.push(key);
        new
    });
    config
}

/// A text as one word of a shell command.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The command of the settings screen of the shell: the program installed
/// next to this one, else the one of the `PATH`, on the configuration file
/// this dock reads.
fn settings_command(config: &Path) -> String {
    #[cfg(windows)]
    const PROGRAM: &str = "coquille-settings.exe";
    #[cfg(not(windows))]
    const PROGRAM: &str = "coquille-settings";
    let beside = std::env::current_exe()
        .ok()
        .and_then(|dock| Some(dock.parent()?.join(PROGRAM)))
        .filter(|program| program.is_file());
    let program = beside.map_or_else(|| PROGRAM.to_owned(), |path| path.display().to_string());
    let config = config.display().to_string();
    format!("{} --config {}", quoted(&program), quoted(&config))
}

/// The command that opens `path` in `coquille-files` (installed next to this
/// binary, else on `PATH`).
fn files_command(path: &Path) -> String {
    #[cfg(windows)]
    const PROGRAM: &str = "coquille-files.exe";
    #[cfg(not(windows))]
    const PROGRAM: &str = "coquille-files";
    let beside = std::env::current_exe()
        .ok()
        .and_then(|dock| Some(dock.parent()?.join(PROGRAM)))
        .filter(|program| program.is_file());
    let program = beside.map_or_else(|| PROGRAM.to_owned(), |path| path.display().to_string());
    let target = path.display().to_string();
    format!("{} {}", quoted(&program), quoted(&target))
}

/// Starts a program of the user, detached from the dock.
pub fn spawn(command: &str) {
    info!(command, "starting");
    if let Err(error) = coquille_apps::launch_command(command) {
        warn!(command, %error, "cannot start");
    }
}

/// The name of the user, as the system has it: the full one, else the login.
fn user_name() -> String {
    #[cfg(windows)]
    {
        std::env::var("USERNAME").unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        let login = std::env::var("USER").unwrap_or_default();
        let accounts = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let full = accounts.lines().find_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            let full = fields.nth(3)?.split(',').next()?;
            (name == login && !full.is_empty()).then(|| full.to_owned())
        });
        full.unwrap_or(login)
    }
}

fn load_startup(state_dir: PathBuf) -> StartupData {
    // Taken first: what is installed meanwhile is read again later.
    let installed = backend::installed::fingerprint();
    let catalog = Catalog::load();
    let games = steam::load();
    let playtimes = steam::load_playtimes();
    let game_notes = GameNotes::load(&state_dir);
    let volumes = Volumes::load(&state_dir.join("volumes.json"));
    StartupData {
        installed,
        catalog,
        games,
        playtimes,
        game_notes,
        volumes,
    }
}

/// Pure rule for [`Dock::should_poll_widgets`]: pauses remote card polling
/// whenever every launcher is hidden or any screen is anchored by a game.
fn widgets_poll_allowed(snapshot: &Snapshot, overlay_open: bool, homes_open: bool) -> bool {
    if snapshot.screens.iter().any(|screen| screen.anchored) {
        return false;
    }
    overlay_open
        || homes_open
        || snapshot
            .screens
            .iter()
            .any(|screen| launcher::shows_home(snapshot, screen.role))
}

/// Time left until `deadline`, rounded up to the millisecond (so that the
/// timer is not restarted for nanoseconds) and at least 50 ms.
fn until(now: Instant, deadline: Instant) -> Duration {
    let left = deadline.saturating_duration_since(now);
    let ms = u64::try_from(left.as_nanos().div_ceil(1_000_000)).unwrap_or(u64::MAX);
    Duration::from_millis(ms.max(50))
}

/// Opening layer surfaces and popups from `surfaces`: the helpers made by
/// `to_layer_message` are private to this module.
#[cfg(target_os = "linux")]
impl Message {
    pub(crate) fn open_layer(
        settings: iced_layershell::reexport::NewLayerShellSettings,
    ) -> (window::Id, Task<Message>) {
        Self::layershell_open(settings)
    }

    pub(crate) fn open_popup(
        settings: iced_layershell::actions::IcedNewPopupSettings,
    ) -> (window::Id, Task<Message>) {
        Self::popup_open(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_with_spaces_or_quotes_stays_one_word_of_the_command() {
        assert_eq!(quoted("/home/a b/config.toml"), "'/home/a b/config.toml'");
        assert_eq!(quoted("l'essai"), "'l'\\''essai'");
    }

    #[test]
    fn the_settings_screen_opens_on_the_file_the_dock_reads() {
        let command = settings_command(Path::new("/tmp/essai/config.toml"));

        assert!(command.contains("coquille-settings"));
        assert!(command.ends_with(" --config '/tmp/essai/config.toml'"));
    }

    #[test]
    fn the_file_manager_opens_on_the_requested_directory() {
        let command = files_command(Path::new("/mnt/google-drive"));

        assert!(command.contains("coquille-files"));
        assert!(command.ends_with(" '/mnt/google-drive'"));
    }

    #[test]
    fn widgets_polling_requires_visible_launcher_and_no_anchored_game() {
        let mut snapshot = Snapshot::default();
        assert!(!widgets_poll_allowed(&snapshot, false, false));
        assert!(widgets_poll_allowed(&snapshot, true, false));
        assert!(widgets_poll_allowed(&snapshot, false, true));

        snapshot.screens.push(coquille_ipc::Screen {
            name: "DP-3".into(),
            role: OutputRole::Center,
            x: 0,
            y: 0,
            width: 3440,
            height: 1440,
            anchored: false,
            scale: coquille_model::Scale::ONE,
            pixel_width: 3440,
            pixel_height: 1440,
        });
        assert!(widgets_poll_allowed(&snapshot, false, false));

        snapshot.windows.push(coquille_ipc::Window {
            id: 1,
            app: "firefox".into(),
            title: String::new(),
            screen: OutputRole::Center,
            active: true,
            minimized: false,
        });
        assert!(!widgets_poll_allowed(&snapshot, false, false));
        assert!(widgets_poll_allowed(&snapshot, true, false));

        snapshot.screens[0].anchored = true;
        assert!(!widgets_poll_allowed(&snapshot, true, true));
    }
}
