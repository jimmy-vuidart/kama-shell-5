//! The state of the settings screen and everything that changes it. Each
//! change is written to the configuration file at once, then the compositor
//! is asked to read the file again.

use std::collections::HashMap;
use std::path::PathBuf;

use coquille_config::{Change, Settings, apply, assign};
use coquille_ipc::{Command, Event, Snapshot, ThemeKind};
use coquille_model::OutputRole;
use coquille_ui::compositor;
use coquille_ui::secrets::{self, Token, Tokens};
use coquille_ui::style::{Palette, parse_color};
use iced::{Element, Subscription, Task};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{info, warn};

use crate::defaults::{DefaultApps, DefaultCategory};
use crate::login::{self, LoginScreen};
use crate::model::{self, Choice, Layouts, Page};
use crate::startup::Startup;
use crate::view;

impl App {
    /// Has the helper turn the automatic login on in `session`, or off.
    fn set_autologin(&mut self, session: Option<String>) -> Task<Message> {
        if self.login_busy {
            return Task::none();
        }
        self.login_busy = true;
        self.login_error = None;
        info!(?session, "automatic login");
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || login::set(session.as_deref()))
                    .await
                    .unwrap_or_else(|error| Err(error.to_string()))
            },
            Message::AutologinSet,
        )
    }
}

/// Asks `pactl` for the audio outputs on a blocking thread.
fn load_audio_sinks() -> Task<Message> {
    Task::perform(
        async {
            tokio::task::spawn_blocking(model::query_audio_sinks)
                .await
                .unwrap_or_else(|error| {
                    warn!(%error, "cannot query the audio outputs");
                    model::PactlSinks::default()
                })
        },
        Message::AudioSinksLoaded,
    )
}

/// Loads default applications (desktop scan + `mimeapps.list`) off the UI thread.
fn load_default_apps() -> Task<Message> {
    Task::perform(
        async {
            tokio::task::spawn_blocking(DefaultApps::load)
                .await
                .unwrap_or_else(|error| {
                    warn!(%error, "cannot scan default applications");
                    DefaultApps::default()
                })
        },
        Message::DefaultAppsLoaded,
    )
}

/// Reads what starts by itself (files and `systemctl`) off the UI thread.
fn load_startup() -> Task<Message> {
    Task::perform(
        tokio::task::spawn_blocking(Startup::load),
        |result| match result {
            Ok(startup) => Message::StartupLoaded(Box::new(startup)),
            Err(error) => {
                warn!(%error, "cannot read what starts with the session");
                Message::StartupLoaded(Box::new(Startup::unreadable(&error.to_string())))
            }
        },
    )
}

/// Loads external-service tokens (and migrates legacy Linux entries) off the UI thread.
fn load_tokens(config: PathBuf, legacy: Tokens) -> Task<Message> {
    Task::perform(
        secrets::load_and_migrate(config, legacy),
        Message::TokensLoaded,
    )
}

fn ipc_endpoint() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        coquille_ipc::default_endpoint()
    }
    #[cfg(not(windows))]
    {
        coquille_ipc::socket_from_env()
    }
}

/// How the settings screen was started.
#[derive(Debug, Clone)]
pub struct Options {
    pub config: PathBuf,
    /// The page to open on.
    pub page: Page,
}

#[derive(Clone)]
pub enum Message {
    Compositor(compositor::Update),
    Page(Page),
    /// A setting changed: it is written, and applied where it can be.
    Change(Change),
    /// The accent, as it is being typed.
    AccentText(String),
    /// The mouse speed slider moves, then is let go.
    MouseSpeed(i32),
    MouseSpeedReleased,
    /// The touchpad speed slider moves, then is let go.
    TouchpadSpeed(i32),
    TouchpadSpeedReleased,
    /// The dock icon size slider moves, then is let go.
    DockIconSize(u32),
    DockIconSizeReleased,
    Connector(OutputRole, Choice),
    Layout(Choice),
    Variant(Choice),
    Terminal(Choice),
    IdleScreenOff(Choice),
    /// Default application changed for a MIME category.
    DefaultApp(DefaultCategory, Choice),
    /// Default applications loaded off the UI thread at startup.
    DefaultAppsLoaded(DefaultApps),
    /// What starts by itself, read off the UI thread.
    StartupLoaded(Box<Startup>),
    /// Audio settings.
    AudioVisibility(String, bool),
    AudioNickChanged(String, String),
    AudioNickSubmit(String),
    /// What `pactl` said about the audio outputs, queried off the UI thread.
    AudioSinksLoaded(model::PactlSinks),
    /// API token of the « Vie quotidienne » card of the launcher.
    TasksTokenChanged(String),
    TasksTokenSubmit,
    TasksTokenToggleVisible,
    /// Kama-Foundry API token.
    FoundryTokenChanged(String),
    FoundryTokenSubmit,
    FoundryTokenToggleVisible,
    /// Clears an external-service token from the platform secret store.
    ClearToken(Token),
    /// Tokens read (and migrated if needed) from the platform secret store.
    TokensLoaded(Tokens),
    /// Result of saving or clearing one token.
    TokenSaved(Token, Option<String>, Result<(), String>),
    /// The automatic login of the login screen, on or off.
    Autologin(bool),
    /// The session the automatic login opens.
    AutologinSession(Choice),
    /// The helper is done: the configuration of greetd is read again.
    AutologinSet(Result<(), String>),
}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TasksTokenChanged(_) => f.write_str("TasksTokenChanged(\"[redacted]\")"),
            Self::FoundryTokenChanged(_) => f.write_str("FoundryTokenChanged(\"[redacted]\")"),
            Self::TokenSaved(token, value, result) => f
                .debug_tuple("TokenSaved")
                .field(token)
                .field(&if value.is_some() {
                    "Some(\"[redacted]\")"
                } else {
                    "None"
                })
                .field(result)
                .finish(),
            Self::TokensLoaded(tokens) => f.debug_tuple("TokensLoaded").field(tokens).finish(),
            Self::ClearToken(token) => f.debug_tuple("ClearToken").field(token).finish(),
            Self::Page(page) => f.debug_tuple("Page").field(page).finish(),
            Self::Change(change) => f.debug_tuple("Change").field(change).finish(),
            _ => f.write_str("Message(..)"),
        }
    }
}

pub struct App {
    pub options: Options,
    pub page: Page,
    /// What the file says.
    pub file: Settings,
    /// Why the last change could not be written.
    pub error: Option<String>,
    /// The state of the compositor, when this runs inside coquille.
    pub snapshot: Option<Snapshot>,
    link: Option<UnboundedSender<Command>>,
    pub layouts: Layouts,
    /// The terminals found on the system.
    pub terminals: Vec<&'static str>,
    /// Default applications per MIME category (`~/.config/mimeapps.list`).
    pub default_apps: DefaultApps,
    /// What starts by itself, once its page has been opened.
    pub startup: Option<Startup>,
    /// The accent as typed, which may not be a color yet.
    pub accent_text: String,
    /// Where the mouse speed slider stands (-100..=100).
    pub mouse_speed: i32,
    /// Where the touchpad speed slider stands (-100..=100).
    pub touchpad_speed: i32,
    /// Where the dock icon size slider stands (16..=64).
    pub dock_icon_size: u32,
    /// The audio sinks known to the system.
    pub audio_sinks: Vec<model::AudioDeviceCard>,
    /// The last answer of `pactl`, matched again with the file when it changes.
    pactl_sinks: model::PactlSinks,
    /// The draft nickname for each audio sink by name.
    pub audio_nick_inputs: HashMap<String, String>,
    /// Saved API tokens from `coquille-keyring` (Linux) or `config.toml` (Windows).
    pub tokens: Tokens,
    /// Whether the first async token load has finished.
    tokens_loaded: bool,
    /// Draft API token of the « Vie quotidienne » card.
    pub tasks_token_input: String,
    /// Whether the API token field is shown in clear text.
    pub tasks_token_visible: bool,
    /// Draft API token of the « Tâches des projets » card (Kama-Foundry).
    pub foundry_token_input: String,
    /// Whether the Kama-Foundry API token field is shown in clear text.
    pub foundry_token_visible: bool,
    /// The login screen of coquille and its automatic login.
    pub login: LoginScreen,
    /// The helper is running (polkit is asking for the password).
    pub login_busy: bool,
    /// Why the automatic login could not change.
    pub login_error: Option<String>,
}

impl App {
    pub fn new(options: Options) -> (Self, Task<Message>) {
        let file = read(&options);
        let legacy_tokens = Tokens {
            tasks: file.tasks_token.clone(),
            foundry: file.foundry_token.clone(),
        };
        let initial_tokens = if cfg!(target_os = "linux") {
            Tokens::default()
        } else {
            legacy_tokens.clone()
        };
        let config_path = options.config.clone();
        let startup = if options.page == Page::Startup {
            load_startup()
        } else {
            Task::none()
        };
        let app = Self {
            page: options.page,
            accent_text: file.accent.clone().unwrap_or_default(),
            mouse_speed: model::speed_to_slider(file.mouse_accel_speed()),
            touchpad_speed: model::speed_to_slider(file.touchpad_accel_speed()),
            dock_icon_size: model::dock_icon_size_on_slider(file.dock_icon_size()),
            audio_sinks: Vec::new(),
            pactl_sinks: model::PactlSinks::default(),
            audio_nick_inputs: HashMap::new(),
            tasks_token_input: initial_tokens.tasks.clone().unwrap_or_default(),
            tasks_token_visible: false,
            foundry_token_input: initial_tokens.foundry.clone().unwrap_or_default(),
            foundry_token_visible: false,
            tokens: initial_tokens,
            tokens_loaded: !cfg!(target_os = "linux"),
            login: LoginScreen::load(),
            login_busy: false,
            login_error: None,
            file,
            error: None,
            snapshot: None,
            link: None,
            layouts: Layouts::load(),
            terminals: model::installed_terminals(),
            default_apps: DefaultApps::default(),
            startup: None,
            options,
        };
        (
            app,
            Task::batch([
                load_audio_sinks(),
                load_default_apps(),
                startup,
                load_tokens(config_path, legacy_tokens),
            ]),
        )
    }

    /// The theme in use: the one of the compositor, which the dock can
    /// change too, else the one of the file.
    pub fn theme(&self) -> ThemeKind {
        let live = self.snapshot.as_ref().map(|snapshot| snapshot.theme);
        live.unwrap_or(self.file.theme())
    }

    pub fn palette(&self) -> Palette {
        let live = self.snapshot.as_ref().map(|snapshot| &snapshot.accent);
        let accent = live.or(self.file.accent.as_ref());
        Palette::new(self.theme(), accent.and_then(|accent| parse_color(accent)))
    }

    /// Whether changes take effect at once: only inside coquille.
    pub fn connected(&self) -> bool {
        self.link.is_some()
    }

    /// Reads the file again: the dock writes to it too.
    fn read_file(&mut self) {
        let file = read(&self.options);
        coquille_ui::style::set_font(file.font());
        // What is being typed or dragged is only replaced by news.
        if file.accent != self.file.accent {
            self.accent_text = file.accent.clone().unwrap_or_default();
        }
        if file.mouse_accel_speed != self.file.mouse_accel_speed {
            self.mouse_speed = model::speed_to_slider(file.mouse_accel_speed());
        }
        if file.touchpad_accel_speed != self.file.touchpad_accel_speed {
            self.touchpad_speed = model::speed_to_slider(file.touchpad_accel_speed());
        }
        if file.dock_icon_size != self.file.dock_icon_size {
            self.dock_icon_size = model::dock_icon_size_on_slider(file.dock_icon_size());
        }
        // `pactl` is not asked again: only its last answer is matched.
        self.match_audio_sinks(&file);
        self.file = file;
    }

    fn save_token(&mut self, token: Token, value: Option<String>) -> Task<Message> {
        let cleaned = value
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        match token {
            Token::Tasks => self.tasks_token_visible = false,
            Token::Foundry => self.foundry_token_visible = false,
        }
        info!(
            service = token.service_name(),
            set = cleaned.is_some(),
            "saving external-service token"
        );
        let config_path = self.options.config.clone();
        let saved_copy = cleaned.clone();
        Task::perform(
            async move { secrets::set(config_path, token, cleaned).await },
            move |result| Message::TokenSaved(token, saved_copy, result),
        )
    }

    /// Matches the last answer of `pactl` with `file`, the file as it is
    /// now (`self.file` is still the previous one). A nickname being typed
    /// is only replaced when the file's one changed.
    fn match_audio_sinks(&mut self, file: &Settings) {
        let audio_sinks = self.pactl_sinks.cards(file);
        for sink in &audio_sinks {
            let file_nick = sink.nick.as_deref().unwrap_or("");
            let old_file_nick = self.file.audio_sink_nick(&sink.name).unwrap_or("");
            if file_nick != old_file_nick || !self.audio_nick_inputs.contains_key(&sink.name) {
                self.audio_nick_inputs
                    .insert(sink.name.clone(), file_nick.to_owned());
            }
        }
        self.audio_sinks = audio_sinks;
    }

    /// Writes a change to the file, then has the compositor read it.
    fn change(&mut self, change: Change) {
        info!(?change, "setting changed");
        let path = &self.options.config;
        if let Err(error) = coquille_config::update(path, |text| apply(text, &change)) {
            warn!(path = %path.display(), %error, "cannot write the configuration");
            let text = std::fs::read_to_string(path).unwrap_or_default();
            self.error = Some(if apply(&text, &change).is_none() {
                "Le fichier de configuration n'est pas du TOML valide : rien n'est enregistré \
                 tant qu'il n'est pas corrigé."
                    .to_owned()
            } else {
                format!("Réglage non enregistré : {error}")
            });
            return;
        }
        self.error = None;
        self.read_file();
        if let Some(link) = &self.link {
            let _ = link.send(Command::ReloadConfig);
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Compositor(update) => return self.compositor(update),
            Message::Page(page) => {
                let opened = page != self.page;
                if self.page == Page::ExternalServices && page != Page::ExternalServices {
                    self.tasks_token_visible = false;
                    self.foundry_token_visible = false;
                }
                self.page = page;
                match page {
                    Page::Audio if opened => return load_audio_sinks(),
                    Page::Startup if opened => return load_startup(),
                    _ => {}
                }
            }
            Message::Change(change) => self.change(change),
            Message::AccentText(text) => {
                let color = parse_color(&text).is_some();
                self.accent_text.clone_from(&text);
                if color {
                    self.change(Change::Accent(Some(text)));
                }
            }
            Message::MouseSpeed(speed) => self.mouse_speed = speed,
            Message::MouseSpeedReleased => {
                self.change(Change::MouseAccelSpeed(model::slider_to_speed(
                    self.mouse_speed,
                )));
            }
            Message::TouchpadSpeed(speed) => self.touchpad_speed = speed,
            Message::TouchpadSpeedReleased => {
                self.change(Change::TouchpadAccelSpeed(model::slider_to_speed(
                    self.touchpad_speed,
                )));
            }
            Message::DockIconSize(size) => self.dock_icon_size = size,
            Message::DockIconSizeReleased => {
                self.change(Change::DockIconSize(self.dock_icon_size));
            }
            Message::Connector(role, choice) => {
                let Some(connector) = choice.value else {
                    return Task::none();
                };
                let cards = model::screens(&self.file, self.snapshot.as_ref());
                let outputs = assign(&model::connectors(&cards), role, &connector);
                self.change(Change::Outputs(outputs));
            }
            Message::Layout(choice) => {
                // Another layout has other variants.
                let same = choice.value == self.file.keyboard_layout;
                let variant = self.file.keyboard_variant.clone().filter(|_| same);
                self.change(Change::Keyboard {
                    layout: choice.value,
                    variant,
                });
            }
            Message::Variant(choice) => self.change(Change::Keyboard {
                layout: self.file.keyboard_layout.clone(),
                variant: choice.value,
            }),
            Message::Terminal(choice) => self.change(Change::Terminal(choice.value)),
            Message::IdleScreenOff(choice) => {
                self.change(Change::IdleScreenOff(model::idle_screen_off_of(&choice)));
            }
            Message::DefaultApp(category, choice) => {
                if let Some(desktop_id) = choice.value {
                    info!(?category, %desktop_id, "default application changed");
                    match self.default_apps.set(category, &desktop_id) {
                        Ok(()) => self.error = None,
                        Err(err) => {
                            warn!(%err, "cannot write mimeapps.list");
                            self.error =
                                Some(format!("Application par défaut non enregistrée : {err}"));
                        }
                    }
                }
            }
            Message::AudioVisibility(device, visible) => {
                self.change(Change::AudioVisibility { device, visible });
            }
            Message::AudioNickChanged(device, text) => {
                self.audio_nick_inputs.insert(device, text);
            }
            Message::AudioNickSubmit(device) => {
                let text = self
                    .audio_nick_inputs
                    .get(&device)
                    .cloned()
                    .unwrap_or_default();
                let nick = if text.trim().is_empty() {
                    None
                } else {
                    Some(text.trim().to_owned())
                };
                self.change(Change::AudioNick { device, nick });
            }
            Message::Autologin(on) => {
                let session = self.login.session().map(|session| session.id.clone());
                return self.set_autologin(if on { session } else { None });
            }
            Message::AutologinSession(choice) => {
                return self.set_autologin(choice.value);
            }
            Message::AutologinSet(result) => {
                self.login_busy = false;
                self.login_error = result.err();
                self.login = LoginScreen::load();
            }
            Message::DefaultAppsLoaded(defaults) => {
                self.default_apps = defaults;
            }
            Message::StartupLoaded(startup) => self.startup = Some(*startup),
            Message::AudioSinksLoaded(sinks) => {
                self.pactl_sinks = sinks;
                let file = self.file.clone();
                self.match_audio_sinks(&file);
            }
            Message::TasksTokenChanged(text) => {
                self.tasks_token_input = text;
            }
            Message::TasksTokenSubmit => {
                let value = self.tasks_token_input.clone();
                return self.save_token(Token::Tasks, Some(value));
            }
            Message::TasksTokenToggleVisible => {
                self.tasks_token_visible = !self.tasks_token_visible;
            }
            Message::FoundryTokenChanged(text) => {
                self.foundry_token_input = text;
            }
            Message::FoundryTokenSubmit => {
                let value = self.foundry_token_input.clone();
                return self.save_token(Token::Foundry, Some(value));
            }
            Message::FoundryTokenToggleVisible => {
                self.foundry_token_visible = !self.foundry_token_visible;
            }
            Message::ClearToken(token) => {
                return self.save_token(token, None);
            }
            Message::TokensLoaded(tokens) => {
                let first = !self.tokens_loaded;
                self.tokens_loaded = true;
                if first
                    || (tokens.tasks != self.tokens.tasks
                        && self.tasks_token_input.trim()
                            == self.tokens.tasks.as_deref().unwrap_or(""))
                {
                    self.tasks_token_input = tokens.tasks.clone().unwrap_or_default();
                }
                if first
                    || (tokens.foundry != self.tokens.foundry
                        && self.foundry_token_input.trim()
                            == self.tokens.foundry.as_deref().unwrap_or(""))
                {
                    self.foundry_token_input = tokens.foundry.clone().unwrap_or_default();
                }
                self.tokens = tokens;
            }
            Message::TokenSaved(token, value, result) => match result {
                Ok(()) => {
                    self.error = None;
                    self.tokens.set_slot(token, value.clone());
                    let text = value.unwrap_or_default();
                    match token {
                        Token::Tasks => self.tasks_token_input = text,
                        Token::Foundry => self.foundry_token_input = text,
                    }
                    if let Some(link) = &self.link {
                        let _ = link.send(Command::ReloadConfig);
                    }
                }
                Err(error) => {
                    warn!(service = token.service_name(), %error, "cannot save external-service token");
                    self.error = Some(error);
                }
            },
        }
        Task::none()
    }

    fn compositor(&mut self, update: compositor::Update) -> Task<Message> {
        match update {
            compositor::Update::Connected(link) => self.link = Some(link),
            compositor::Update::Disconnected => {
                self.link = None;
                self.snapshot = None;
            }
            compositor::Update::Event(Event::State(snapshot)) => {
                // Only re-read `config.toml` when theme or accent changed (not
                // on every window title or focus snapshot from the compositor).
                let look_changed = self.snapshot.as_ref().is_none_or(|prev| {
                    prev.theme != snapshot.theme || prev.accent != snapshot.accent
                });
                self.snapshot = Some(snapshot);
                if look_changed {
                    self.read_file();
                }
            }
            compositor::Update::Event(Event::ConfigChanged) => {
                self.read_file();
                let legacy = Tokens {
                    tasks: self.file.tasks_token.clone(),
                    foundry: self.file.foundry_token.clone(),
                };
                return load_tokens(self.options.config.clone(), legacy);
            }
            // For the dock.
            compositor::Update::Event(
                Event::Brightness { .. }
                | Event::Media { .. }
                | Event::ToggleLauncher { .. }
                | Event::DismissPanels
                | Event::SessionError { .. },
            ) => {}
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        match ipc_endpoint() {
            Some(socket) => compositor::subscription(socket).map(Message::Compositor),
            None => Subscription::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        view::window(self)
    }

    pub fn style(&self, _theme: &iced::Theme) -> iced::theme::Style {
        let palette = self.palette();
        let translucent = !cfg!(windows) && (self.connected() || ipc_endpoint().is_some());
        iced::theme::Style {
            background_color: view::backdrop(palette, translucent),
            text_color: palette.text,
        }
    }

    /// The built-in look of what is not styled here (scroll bars).
    pub fn iced_theme(&self) -> iced::Theme {
        if self.theme().is_dark() {
            iced::Theme::Dark
        } else {
            iced::Theme::Light
        }
    }
}

fn read(options: &Options) -> Settings {
    let settings = Settings::parse(&std::fs::read_to_string(&options.config).unwrap_or_default());
    coquille_ui::shine::set_motion(settings.animations());
    settings
}
