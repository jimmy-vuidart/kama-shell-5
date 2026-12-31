//! The state of the dock, shared by its surfaces (the side bars, their
//! menus, the launchers, the popovers, the notifications), and everything
//! that changes it. `handle` passes each message to the module of its
//! part: `lifecycle`, `bars`, `sound`, `session`, `notices`, `popovers`,
//! `launchers` and `cards`, which also hold the helpers they use.

mod bars;
mod cards;
mod launchers;
mod lifecycle;
mod notices;
mod popovers;
mod session;
mod sound;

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
    events::{self, EventsError},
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
    CalendarEvent, CalendarStatus, DailyTask, DailyTasksStatus, GameNotes, ProjectTask,
    ProjectTasksStatus, StartedGame, WidgetsState,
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
    /// A mouse button was pressed on one of the dock's surfaces (`true` when
    /// already handled by a widget inside it).
    SurfacePressed(window::Id, bool),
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
    /// The pointer entered a slider (its key) or left every one of them.
    SliderHover(Option<String>),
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
    /// The wheel or the touchpad scrolled over the grid.
    ScrollPages(Option<OutputRole>, launcher::Scroll),
    /// Show a page of the « Jeux » or « Agenda » card of the launcher.
    CardPage(crate::ui::cards::CardKind, usize),
    /// Start or bring an application from the grid onto a screen.
    LaunchApp(OutputRole, String),
    /// The menu of an application of the grid.
    AppMenu(window::Id, OutputRole, String),
    /// Guard timeout clearing a stuck popup from `closing_popups` if `Closed` is lost.
    PopupCloseTimeout(window::Id),
    /// Outputs that just appeared are now named on the Wayland side too.
    OutputsSettled,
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
    /// Refresh calendar events from Kama-Home.
    RefreshCalendarEvents,
    /// Result of fetching calendar events for a date range.
    CalendarEventsLoaded(
        u64,
        NaiveDate,
        NaiveDate,
        Result<Vec<CalendarEvent>, EventsError>,
    ),
    /// Result of fetching calendar events for a month outside the baseline range.
    CalendarMonthLoaded(u64, NaiveDate, Result<Vec<CalendarEvent>, EventsError>),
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
    /// Outputs the compositor announced over IPC whose `wl_output` name the
    /// layer-shell client may not know yet: a surface asked for by that name
    /// would land on the pointer's screen instead.
    settling_outputs: Vec<String>,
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
    /// Which slider the pointer is on, if any: that one shows its value.
    pub slider_hover: Option<String>,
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
    /// What the wheel scrolled over the grid of applications.
    wheel: launcher::Wheel,
    /// Current page of the « Agenda » card.
    pub calendar_page: usize,
    pub popover: Option<Popover>,
    pub homes: Vec<Home>,
    pub tasks_fetching: bool,
    tasks_fetch_seq: u64,
    last_tasks_fetch: Option<Instant>,
    pub events_fetching: bool,
    events_fetch_seq: u64,
    last_events_fetch: Option<Instant>,
    calendar_fetched_range: Option<(NaiveDate, NaiveDate)>,
    calendar_extra_month: Option<(NaiveDate, Vec<CalendarEvent>)>,
    calendar_extra_fetch_seq: u64,
    calendar_extra_fetching: Option<NaiveDate>,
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
        let now = Local::now();
        let mut widgets = WidgetsState::mock_default(GameNotes::default(), now.date_naive());
        if real_compositor {
            widgets.daily_tasks.clear();
            widgets.daily_tasks_status = if legacy_tokens.tasks.is_some() {
                DailyTasksStatus::Loading
            } else {
                DailyTasksStatus::MissingToken
            };
            widgets.calendar_events.clear();
            widgets.calendar_status = if legacy_tokens.tasks.is_some() {
                CalendarStatus::Loading
            } else {
                CalendarStatus::MissingToken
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
            settling_outputs: Vec::new(),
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
            now,
            user: user_name(),
            drag: None,
            menu: None,
            launcher: None,
            toasts: None,
            osd: None,
            osd_surface: None,
            audio_changed_at: None,
            slider_hover: None,
            levels: HashMap::new(),
            volumes,
            do_not_disturb: false,
            night_light: false,
            notify: NotifyState::new(),
            playtimes,
            widgets,
            editing_game: None,
            games_page: 0,
            wheel: launcher::Wheel::default(),
            calendar_page: 0,
            popover: None,
            homes: Vec::new(),
            tasks_fetching: false,
            tasks_fetch_seq: 0,
            last_tasks_fetch: None,
            events_fetching: false,
            events_fetch_seq: 0,
            last_events_fetch: None,
            calendar_fetched_range: None,
            calendar_extra_month: None,
            calendar_extra_fetch_seq: 0,
            calendar_extra_fetching: None,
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

    /// Whether launcher widgets should show synthetic placeholder data (`--mock` only).
    pub fn use_mock_widgets(&self) -> bool {
        !self.options.is_real(Backend::Compositor)
    }

    /// Calendar events available for displaying the 42-day grid of `month`.
    pub fn events_for_month(&self, month: NaiveDate) -> &[CalendarEvent] {
        let month = crate::model::calendar::month_start(month);
        let wanted = crate::model::calendar::month_grid_bounds(month);
        if self
            .calendar_fetched_range
            .is_some_and(|range| crate::model::calendar::range_covers(range, wanted))
        {
            &self.widgets.calendar_events
        } else if let Some((cached, items)) = &self.calendar_extra_month
            && *cached == month
        {
            items.as_slice()
        } else {
            &self.widgets.calendar_events
        }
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
            .find(|screen| screen.role == role && !self.settling_outputs.contains(&screen.name))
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
            | Command::Suspend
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

    fn anchored_roles(&self) -> Vec<OutputRole> {
        self.snapshot
            .screens
            .iter()
            .filter(|screen| screen.anchored)
            .map(|screen| screen.role)
            .collect()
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
            message @ (Message::Tick
            | Message::Compositor { .. }
            | Message::Backend { .. }
            | Message::StartupLoaded { .. }
            | Message::Installed { .. }
            | Message::IconsLoaded { .. }
            | Message::Window { .. }
            | Message::Closed { .. }
            | Message::OutputsSettled
            | Message::SurfacePressed { .. }) => self.handle_lifecycle(message),
            message @ (Message::EntryHover { .. }
            | Message::EntryPress { .. }
            | Message::EntryRelease { .. }
            | Message::EntryMiddle { .. }
            | Message::EntryMenu { .. }
            | Message::TrayHover { .. }
            | Message::TrayClick { .. }
            | Message::TrayMiddle { .. }
            | Message::TrayMenu { .. }
            | Message::TrayMenuItemClick { .. }
            | Message::Launcher { .. }
            | Message::Menu { .. }) => self.handle_bars(message),
            message @ (Message::ToggleMixer
            | Message::Toggle { .. }
            | Message::Volume { .. }
            | Message::VolumeMute
            | Message::SliderHover { .. }
            | Message::SelectOutput { .. }
            | Message::Brightness { .. }
            | Message::StreamVolume { .. }
            | Message::StreamMute { .. }) => self.handle_sound(message),
            message @ (Message::LockSession
            | Message::Session { .. }
            | Message::Confirm { .. }
            | Message::SessionRefused { .. }
            | Message::ScreenshotMenu
            | Message::CancelScreenshot
            | Message::Screenshot { .. }
            | Message::Settings) => self.handle_session(message),
            message @ (Message::NoticeDismiss { .. }
            | Message::NoticeOpen { .. }
            | Message::NoticeAction { .. }
            | Message::ExpireOsd
            | Message::ExpireToasts
            | Message::ClearNotices) => self.handle_notices(message),
            message @ (Message::PopoverToggle { .. }
            | Message::ClosePopover
            | Message::CalendarMonth { .. }
            | Message::ToggleQwerty) => self.handle_popovers(message),
            message @ (Message::Query { .. }
            | Message::Page { .. }
            | Message::CardPage { .. }
            | Message::TurnPage { .. }
            | Message::ScrollPages { .. }
            | Message::Submit { .. }
            | Message::LaunchApp { .. }
            | Message::AppMenu { .. }
            | Message::PopupCloseTimeout { .. }) => self.handle_launchers(message),
            message @ (Message::DailyTaskToggle { .. }
            | Message::GameNoteEdit { .. }
            | Message::GameNoteDraft { .. }
            | Message::GameNoteSave
            | Message::GameNoteCancel
            | Message::LaunchGame { .. }
            | Message::RefreshDailyTasks
            | Message::DailyTasksLoaded { .. }
            | Message::RefreshCalendarEvents
            | Message::CalendarEventsLoaded { .. }
            | Message::CalendarMonthLoaded { .. }
            | Message::RefreshProjectTasks
            | Message::ProjectTasksLoaded { .. }
            | Message::TokensLoaded { .. }
            | Message::OpenProjectTask { .. }
            | Message::OpenExternalUrl { .. }
            | Message::OpenSyncthing
            | Message::OpenGdrive) => self.handle_cards(message),
            Message::Key(event) => self.key(event),
            Message::CloseLauncher => match self.launcher.take() {
                Some(open) => {
                    self.forget_launcher_pointer(open.screen);
                    if self
                        .editing_game
                        .as_ref()
                        .is_some_and(|(target, ..)| target.is_none())
                    {
                        self.editing_game = None;
                    }
                    // Close only menus belonging to the closing launcher (or
                    // the bar it covered), never a menu opened on another screen.
                    let menu_here = self.menu.as_ref().is_some_and(|(_, parent, ..)| {
                        *parent == open.id
                            || self
                                .bar(*parent)
                                .is_some_and(|bar| bar.screen == open.screen)
                    });
                    let tray_here = self.tray_menu.as_ref().is_some_and(|(_, bar, _)| {
                        self.bar(*bar).is_some_and(|bar| bar.screen == open.screen)
                    });
                    let close_menu = if menu_here {
                        self.close_menu()
                    } else {
                        Task::none()
                    };
                    let close_tray = if tray_here {
                        self.close_tray_menu()
                    } else {
                        Task::none()
                    };
                    close_menu
                        .chain(close_tray)
                        .chain(window::close(open.id))
                        .chain(self.sync_toasts())
                }
                None => Task::none(),
            },
            // The messages added for the layer shell are handled by it.
            #[cfg(target_os = "linux")]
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
        if self.launcher.is_some()
            || self.popover.is_some()
            || self.menu.is_some()
            || self.tray_menu.is_some()
        {
            subscriptions.push(iced::event::listen_with(|event, status, id| match event {
                iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_)) => Some(
                    Message::SurfacePressed(id, status == iced::event::Status::Captured),
                ),
                _ => None,
            }));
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

    fn test_dock() -> Dock {
        let options = Options {
            real: Vec::new(),
            output: None,
            config: PathBuf::from("/nonexistent/coquille-test-config.toml"),
            state_dir: PathBuf::from("/nonexistent/coquille-test-state"),
            launcher: false,
            mixer: false,
        };
        let (mut dock, _) = Dock::new(options);
        dock.snapshot.screens = vec![
            coquille_ipc::Screen {
                name: "DP-1".into(),
                role: OutputRole::Left,
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                anchored: false,
                scale: coquille_model::Scale::ONE,
                pixel_width: 1920,
                pixel_height: 1080,
            },
            coquille_ipc::Screen {
                name: "DP-2".into(),
                role: OutputRole::Center,
                x: 1920,
                y: 0,
                width: 3440,
                height: 1440,
                anchored: false,
                scale: coquille_model::Scale::ONE,
                pixel_width: 3440,
                pixel_height: 1440,
            },
        ];
        dock.snapshot.windows = vec![
            coquille_ipc::Window {
                id: 1,
                app: "firefox".into(),
                title: "Firefox".into(),
                screen: OutputRole::Left,
                active: false,
                minimized: false,
            },
            coquille_ipc::Window {
                id: 2,
                app: "kitty".into(),
                title: "Kitty".into(),
                screen: OutputRole::Center,
                active: true,
                minimized: false,
            },
        ];
        dock.bars = vec![
            BarState {
                id: window::Id::unique(),
                screen: OutputRole::Left,
                output_name: Some("DP-1".into()),
                side: Side::Left,
                entries: dock.entries(),
                size: (288, 1080),
                hover_entry: None,
                hover_tray: None,
            },
            BarState {
                id: window::Id::unique(),
                screen: OutputRole::Center,
                output_name: Some("DP-2".into()),
                side: Side::Left,
                entries: dock.entries(),
                size: (288, 1440),
                hover_entry: None,
                hover_tray: None,
            },
        ];
        dock
    }

    #[test]
    fn dismiss_panels_event_closes_popover_and_overlay_launcher() {
        let mut dock = test_dock();
        let _ = dock.update(Message::PopoverToggle(
            OutputRole::Center,
            PopoverKind::Controls,
        ));
        assert!(dock.popover.is_some());

        let _ = dock.update(Message::Compositor(compositor::Update::Event(
            Event::DismissPanels,
        )));
        assert!(dock.popover.is_none());

        let _ = dock.update(Message::Launcher(Some(OutputRole::Center)));
        assert_eq!(
            dock.launcher.as_ref().map(|l| l.screen),
            Some(OutputRole::Center)
        );

        let _ = dock.update(Message::Compositor(compositor::Update::Event(
            Event::DismissPanels,
        )));
        assert!(dock.launcher.is_none());
    }

    #[test]
    fn clicking_another_screens_home_or_bar_dismisses_overlays() {
        let mut dock = test_dock();
        let home_left = window::Id::unique();
        dock.homes.push(Home {
            id: home_left,
            screen: OutputRole::Left,
            output_name: Some("DP-1".into()),
            query: String::new(),
            page: 0,
            surface: None,
        });
        let _ = dock.update(Message::Launcher(Some(OutputRole::Center)));
        assert!(dock.launcher.is_some());

        // Clicking an uncaptured area on Left's home closes Center's launcher.
        let _ = dock.update(Message::SurfacePressed(home_left, false));
        assert!(dock.launcher.is_none());

        // Clicking empty space on Left's sidebar closes Center's popover.
        let _ = dock.update(Message::PopoverToggle(
            OutputRole::Center,
            PopoverKind::Calendar,
        ));
        let left_bar = dock.bars[0].id;
        let _ = dock.update(Message::SurfacePressed(left_bar, false));
        assert!(dock.popover.is_none());
    }

    #[test]
    fn opening_popover_on_another_screen_closes_launcher_and_vice_versa() {
        let mut dock = test_dock();
        let _ = dock.update(Message::Launcher(Some(OutputRole::Center)));
        assert_eq!(
            dock.launcher.as_ref().map(|l| l.screen),
            Some(OutputRole::Center)
        );

        let _ = dock.update(Message::PopoverToggle(
            OutputRole::Left,
            PopoverKind::Notifications,
        ));
        assert!(dock.launcher.is_none());
        assert_eq!(
            dock.popover.as_ref().map(|p| (p.screen, p.kind)),
            Some((OutputRole::Left, PopoverKind::Notifications))
        );

        // Clicking the launcher button on Center closes Left's popover and opens Center's launcher.
        let _ = dock.update(Message::Launcher(Some(OutputRole::Center)));
        assert!(dock.popover.is_none());
        assert_eq!(
            dock.launcher.as_ref().map(|l| l.screen),
            Some(OutputRole::Center)
        );
    }

    #[test]
    fn bar_actions_on_another_screen_close_open_launcher_and_popover() {
        let mut dock = test_dock();
        let left_bar = dock.bars[0].id;

        // Clicking a taskbar entry on Left closes Center's launcher.
        let _ = dock.update(Message::Launcher(Some(OutputRole::Center)));
        assert!(dock.launcher.is_some());
        let _ = dock.update(Message::EntryRelease(left_bar, 0));
        assert!(dock.launcher.is_none());

        // Clicking the keyboard layout button closes both popover and launcher.
        let _ = dock.update(Message::PopoverToggle(
            OutputRole::Center,
            PopoverKind::Controls,
        ));
        let _ = dock.update(Message::ToggleQwerty);
        assert!(dock.popover.is_none());

        // Bar launcher button switches screen; Super key always closes an open launcher.
        let _ = dock.update(Message::Launcher(Some(OutputRole::Center)));
        let _ = dock.update(Message::Launcher(Some(OutputRole::Left)));
        assert_eq!(
            dock.launcher.as_ref().map(|l| l.screen),
            Some(OutputRole::Left)
        );
        let _ = dock.update(Message::Compositor(compositor::Update::Event(
            Event::ToggleLauncher {
                screen: Some(OutputRole::Center),
            },
        )));
        assert!(dock.launcher.is_none());
    }

    #[test]
    fn closing_launcher_keeps_menu_opened_on_another_screen() {
        let mut dock = test_dock();
        let _ = dock.update(Message::Launcher(Some(OutputRole::Center)));
        let left_bar = dock.bars[0].id;
        let menu_id = window::Id::unique();
        dock.menu = Some((menu_id, left_bar, "firefox".into(), None));

        let _ = dock.update(Message::CloseLauncher);
        assert!(dock.launcher.is_none());
        assert_eq!(dock.menu.as_ref().map(|(id, ..)| *id), Some(menu_id));
    }

    fn sample_event(id: &str, date: NaiveDate) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            start_date: date,
            end_date: date,
            start_timestamp: None,
            end_timestamp: None,
            all_day: true,
            time: "Journée".into(),
            title: id.into(),
            accent_hex: String::new(),
        }
    }

    #[test]
    fn calendar_events_loaded_handles_ok_auth_and_transient_errors() {
        let mut dock = test_dock();
        let from = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let to = NaiveDate::from_ymd_opt(2027, 2, 7).unwrap();
        let ev = sample_event("ev1", NaiveDate::from_ymd_opt(2026, 12, 24).unwrap());

        dock.events_fetch_seq = 2;
        dock.events_fetching = true;
        // Stale sequence is ignored.
        let _ = dock.update(Message::CalendarEventsLoaded(
            1,
            from,
            to,
            Ok(vec![sample_event("stale", from)]),
        ));
        assert!(dock.events_fetching);

        let _ = dock.update(Message::CalendarEventsLoaded(
            2,
            from,
            to,
            Ok(vec![ev.clone()]),
        ));
        assert!(!dock.events_fetching);
        assert_eq!(dock.widgets.calendar_events, vec![ev.clone()]);
        assert_eq!(dock.widgets.calendar_status, CalendarStatus::Ready);
        assert_eq!(dock.calendar_fetched_range, Some((from, to)));

        // Transient failure keeps cached events and range.
        dock.events_fetch_seq = 3;
        let _ = dock.update(Message::CalendarEventsLoaded(
            3,
            from,
            to,
            Err(EventsError::Failed("HTTP 500".into())),
        ));
        assert_eq!(dock.widgets.calendar_events, vec![ev.clone()]);
        assert_eq!(dock.calendar_fetched_range, Some((from, to)));
        assert!(matches!(
            dock.widgets.calendar_status,
            CalendarStatus::Error(_)
        ));

        // 403 Forbidden clears cached events, baseline range, and extra month cache.
        let march = NaiveDate::from_ymd_opt(2027, 3, 1).unwrap();
        dock.calendar_extra_month = Some((march, vec![sample_event("m", march)]));
        dock.events_fetch_seq = 4;
        let _ = dock.update(Message::CalendarEventsLoaded(
            4,
            from,
            to,
            Err(EventsError::Forbidden),
        ));
        assert!(dock.widgets.calendar_events.is_empty());
        assert_eq!(dock.calendar_fetched_range, None);
        assert_eq!(dock.calendar_extra_month, None);
        assert_eq!(
            dock.widgets.calendar_status,
            CalendarStatus::Error(EventsError::Forbidden.user_message().to_owned())
        );

        // 401 Unauthorized also clears cached events and caches.
        dock.widgets.calendar_events = vec![ev];
        dock.calendar_fetched_range = Some((from, to));
        dock.calendar_extra_month = Some((march, vec![sample_event("m", march)]));
        dock.events_fetch_seq = 5;
        let _ = dock.update(Message::CalendarEventsLoaded(
            5,
            from,
            to,
            Err(EventsError::Unauthorized),
        ));
        assert!(dock.widgets.calendar_events.is_empty());
        assert_eq!(dock.calendar_fetched_range, None);
        assert_eq!(dock.calendar_extra_month, None);
        assert_eq!(
            dock.widgets.calendar_status,
            CalendarStatus::Error(EventsError::Unauthorized.user_message().to_owned())
        );
    }

    #[test]
    fn events_for_month_uses_baseline_or_extra_month_cache() {
        let mut dock = test_dock();
        let dec = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let march = NaiveDate::from_ymd_opt(2027, 3, 1).unwrap();
        let (from, to) = crate::model::calendar::baseline_fetch_range(dec);
        let base_ev = sample_event("base", NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
        let march_ev = sample_event("march", NaiveDate::from_ymd_opt(2027, 3, 15).unwrap());

        dock.widgets.calendar_events = vec![base_ev.clone()];
        dock.calendar_fetched_range = Some((from, to));
        dock.calendar_extra_month = Some((march, vec![march_ev.clone()]));

        assert_eq!(dock.events_for_month(dec), std::slice::from_ref(&base_ev));
        assert_eq!(dock.events_for_month(march), &[march_ev]);
    }

    #[test]
    fn calendar_month_loaded_ignores_stale_sequence() {
        let mut dock = test_dock();
        let march = NaiveDate::from_ymd_opt(2027, 3, 1).unwrap();
        let fresh = sample_event("fresh", march);

        dock.calendar_extra_fetch_seq = 2;
        dock.calendar_extra_fetching = Some(march);

        let _ = dock.update(Message::CalendarMonthLoaded(
            1,
            march,
            Ok(vec![sample_event("stale", march)]),
        ));
        assert_eq!(dock.calendar_extra_fetching, Some(march));
        assert_eq!(dock.calendar_extra_month, None);

        let _ = dock.update(Message::CalendarMonthLoaded(
            2,
            march,
            Ok(vec![fresh.clone()]),
        ));
        assert_eq!(dock.calendar_extra_fetching, None);
        assert_eq!(dock.calendar_extra_month, Some((march, vec![fresh])));
    }
}
