//! The state of the settings screen and everything that changes it. Each
//! change is written to the configuration file at once, then the compositor
//! is asked to read the file again.

use std::collections::HashMap;
use std::path::PathBuf;

use coquille_config::{Change, Settings, apply, assign};
use coquille_ipc::{Command, Event, Snapshot, ThemeName};
use coquille_model::OutputRole;
use coquille_ui::compositor;
use coquille_ui::style::{Palette, parse_color};
use iced::{Element, Subscription, Task};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{info, warn};

use crate::defaults::{DefaultApps, DefaultCategory};
use crate::login::{self, LoginScreen};
use crate::model::{self, Choice, Layouts, Page};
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

#[derive(Debug, Clone)]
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
    /// The automatic login of the login screen, on or off.
    Autologin(bool),
    /// The session the automatic login opens.
    AutologinSession(Choice),
    /// The helper is done: the configuration of greetd is read again.
    AutologinSet(Result<(), String>),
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
        let app = Self {
            page: options.page,
            accent_text: file.accent.clone().unwrap_or_default(),
            mouse_speed: model::speed_to_slider(file.mouse_accel_speed()),
            touchpad_speed: model::speed_to_slider(file.touchpad_accel_speed()),
            dock_icon_size: model::dock_icon_size_on_slider(file.dock_icon_size()),
            audio_sinks: Vec::new(),
            pactl_sinks: model::PactlSinks::default(),
            audio_nick_inputs: HashMap::new(),
            tasks_token_input: file.tasks_token.clone().unwrap_or_default(),
            tasks_token_visible: false,
            foundry_token_input: file.foundry_token.clone().unwrap_or_default(),
            foundry_token_visible: false,
            login: LoginScreen::load(),
            login_busy: false,
            login_error: None,
            file,
            error: None,
            snapshot: None,
            link: None,
            layouts: Layouts::load(),
            terminals: model::installed_terminals(),
            default_apps: DefaultApps::load(),
            options,
        };
        (app, load_audio_sinks())
    }

    /// The theme in use: the one of the compositor, which the dock can
    /// change too, else the one of the file.
    pub fn theme(&self) -> ThemeName {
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
        if file.tasks_token != self.file.tasks_token {
            self.tasks_token_input = file.tasks_token.clone().unwrap_or_default();
        }
        if file.foundry_token != self.file.foundry_token {
            self.foundry_token_input = file.foundry_token.clone().unwrap_or_default();
        }
        self.file = file;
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
            Message::Compositor(update) => self.compositor(update),
            Message::Page(page) => {
                let reload = page == Page::Audio && self.page != Page::Audio;
                self.page = page;
                if reload {
                    return load_audio_sinks();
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
            Message::AudioSinksLoaded(sinks) => {
                self.pactl_sinks = sinks;
                let file = self.file.clone();
                self.match_audio_sinks(&file);
            }
            Message::TasksTokenChanged(text) => {
                self.tasks_token_input = text;
            }
            Message::TasksTokenSubmit => {
                let trimmed = self.tasks_token_input.trim();
                let token = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                self.change(Change::TasksToken(token));
            }
            Message::TasksTokenToggleVisible => {
                self.tasks_token_visible = !self.tasks_token_visible;
            }
            Message::FoundryTokenChanged(text) => {
                self.foundry_token_input = text;
            }
            Message::FoundryTokenSubmit => {
                let trimmed = self.foundry_token_input.trim();
                let token = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                self.change(Change::FoundryToken(token));
            }
            Message::FoundryTokenToggleVisible => {
                self.foundry_token_visible = !self.foundry_token_visible;
            }
        }
        Task::none()
    }

    fn compositor(&mut self, update: compositor::Update) {
        match update {
            compositor::Update::Connected(link) => self.link = Some(link),
            compositor::Update::Disconnected => {
                self.link = None;
                self.snapshot = None;
            }
            compositor::Update::Event(Event::State(snapshot)) => {
                // The theme may have been changed from the dock, which
                // writes it to the file as well.
                self.snapshot = Some(snapshot);
                self.read_file();
            }
            compositor::Update::Event(Event::ConfigChanged) => self.read_file(),
            // For the dock.
            compositor::Update::Event(Event::Brightness { .. } | Event::Media { .. }) => {}
            compositor::Update::Event(Event::ToggleLauncher { .. }) => {}
        }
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
