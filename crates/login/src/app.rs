//! The login screen: a layer-shell surface over the screen of the pointer
//! (the central one: the compositor puts the pointer there at start), which
//! takes the keyboard. The compositor draws the background of the theme
//! around it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{Local, Timelike};
use coquille_config::Settings;
use coquille_login::account::{self, Account};
use coquille_login::flow::{Effect, Flow, Phase};
use coquille_login::greetd::Request;
use coquille_login::sessions::{self, Session};
use coquille_ui::style::ThemeKind;
use coquille_ui::style::{Palette, parse_color};
use iced::widget::operation;
use iced::{Color, Element, Subscription, Task, keyboard, window};
use iced_layershell::reexport::{
    Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption,
};
use iced_layershell::to_layer_message;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{info, warn};
use zeroize::Zeroizing;

use crate::service::{self, Mode, Update};
use crate::view;

/// What the compositor knows the screen by.
const NAMESPACE: &str = "coquille-login";
/// The password field.
pub const FIELD: &str = "password";
/// How long a first click on « Redémarrer » or « Éteindre » waits for the
/// second.
const CONFIRM: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Options {
    pub mode: Mode,
    /// The directory of the login screen (`coquille_config::login`).
    pub root: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    Restart,
    PowerOff,
}

#[to_layer_message(multi)]
#[derive(Clone)]
pub enum Message {
    Service(Update),
    Window(window::Id, window::Event),
    Key(keyboard::Event),
    Tick,
    Typed(String),
    Submit,
    ToggleSessions,
    Choose(usize),
    Power(Power),
}

impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Service(update) => f.debug_tuple("Service").field(update).finish(),
            Self::Window(id, event) => f.debug_tuple("Window").field(id).field(event).finish(),
            Self::Key(_) => f.write_str("Key(\"[redacted]\")"),
            Self::Tick => f.write_str("Tick"),
            Self::Typed(_) => f.write_str("Typed(\"[redacted]\")"),
            Self::Submit => f.write_str("Submit"),
            Self::ToggleSessions => f.write_str("ToggleSessions"),
            Self::Choose(index) => f.debug_tuple("Choose").field(index).finish(),
            Self::Power(power) => f.debug_tuple("Power").field(power).finish(),
            _ => f.write_str("LayerShell(..)"),
        }
    }
}

pub struct Login {
    options: Options,
    pub theme: ThemeKind,
    pub accent: Option<String>,
    pub layout: String,
    pub account: Option<Account>,
    pub sessions: Vec<Session>,
    pub chosen: usize,
    pub sessions_open: bool,
    flow: Flow,
    password: Zeroizing<String>,
    requests: Option<UnboundedSender<Request>>,
    /// The first click on a power button, waiting for the second.
    confirming: Option<(Power, Instant)>,
    pub now: chrono::DateTime<Local>,
    surface: Option<window::Id>,
}

/// Reads the chosen default account and its shared appearance settings.
pub fn load_initial_appearance(root: &Path) -> (Option<Account>, Option<Settings>) {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let account = account::choose(account::people(&passwd), &account::shared(root));
    let appearance = account.as_ref().map(|account| {
        let path = coquille_config::login::appearance_file(root, &account.user);
        Settings::parse(&std::fs::read_to_string(path).unwrap_or_default())
    });
    (account, appearance)
}

impl Login {
    pub fn new(options: Options) -> (Self, Task<Message>) {
        let (account, appearance) = load_initial_appearance(&options.root);
        let sessions = sessions::installed("fr");
        let last = account
            .as_ref()
            .and_then(|account| account::last_session(&options.root, &account.user));
        let chosen = last
            .and_then(|id| sessions.iter().position(|session| session.id == id))
            .unwrap_or(0);
        if let Some(appearance) = &appearance {
            coquille_ui::style::set_font(appearance.font());
        }
        coquille_ui::shine::set_motion(appearance.as_ref().is_none_or(Settings::animations));
        let layout = coquille_login::words::layout(
            appearance
                .as_ref()
                .and_then(|a| a.keyboard_layout.as_deref()),
            appearance
                .as_ref()
                .and_then(|a| a.keyboard_variant.as_deref()),
        );
        info!(
            account = account.as_ref().map(|a| a.user.as_str()),
            sessions = sessions.len(),
            "login screen ready"
        );
        let mut login = Self {
            theme: appearance.as_ref().map_or(ThemeKind::Dark, Settings::theme),
            accent: appearance.and_then(|appearance| appearance.accent),
            layout,
            flow: Flow::new(account.as_ref().map(|a| a.user.clone()).unwrap_or_default()),
            account,
            sessions,
            chosen,
            sessions_open: false,
            password: Zeroizing::new(String::new()),
            requests: None,
            confirming: None,
            now: Local::now(),
            surface: None,
            options,
        };
        let task = login.open();
        (login, task)
    }

    pub fn palette(&self) -> Palette {
        let accent = self.accent.as_deref().and_then(parse_color);
        Palette::new(self.theme, accent)
    }

    pub fn password(&self) -> &str {
        &self.password
    }

    pub fn phase(&self) -> Phase {
        self.flow.phase()
    }

    pub fn flow(&self) -> &Flow {
        &self.flow
    }

    pub fn confirming(&self) -> Option<Power> {
        self.confirming
            .filter(|(_, at)| at.elapsed() < CONFIRM)
            .map(|(power, _)| power)
    }

    pub fn session(&self) -> Option<&Session> {
        self.sessions.get(self.chosen)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Service(Update::Ready(requests)) => {
                self.requests = Some(requests);
                Task::none()
            }
            Message::Service(Update::Answer(response)) => {
                let effects = self.flow.answered(response);
                let task = self.carry_out(effects);
                if self.flow.phase() == Phase::Idle {
                    // The field was off while greetd checked.
                    return Task::batch([task, operation::focus(FIELD)]);
                }
                task
            }
            Message::Service(Update::Lost) => {
                self.requests = None;
                self.flow.lost();
                Task::none()
            }
            Message::Service(Update::Shutdown) => {
                self.requests = None;
                iced::exit()
            }
            Message::Window(id, window::Event::Opened { .. }) if Some(id) == self.surface => {
                operation::focus(FIELD)
            }
            Message::Window(..) => Task::none(),
            Message::Key(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => {
                self.sessions_open = false;
                self.confirming = None;
                Task::none()
            }
            Message::Key(_) => Task::none(),
            Message::Tick => {
                self.now = Local::now();
                if self.confirming.is_some() && self.confirming().is_none() {
                    self.confirming = None;
                }
                Task::none()
            }
            Message::Typed(text) => {
                if self.flow.phase() == Phase::Idle {
                    self.password = Zeroizing::new(text);
                }
                Task::none()
            }
            Message::Submit => self.submit(),
            Message::ToggleSessions => {
                self.sessions_open = !self.sessions_open;
                Task::none()
            }
            Message::Choose(index) => {
                if index < self.sessions.len() {
                    self.chosen = index;
                }
                self.sessions_open = false;
                operation::focus(FIELD)
            }
            Message::Power(power) => {
                if self.confirming() == Some(power) {
                    self.confirming = None;
                    if self.options.mode == Mode::Demo {
                        info!(?power, "demo: ignoring power action");
                    } else {
                        run_power(power);
                    }
                } else {
                    self.confirming = Some((power, Instant::now()));
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn submit(&mut self) -> Task<Message> {
        if self.password.is_empty() || self.flow.phase() != Phase::Idle || self.requests.is_none() {
            return Task::none();
        }
        let Some(session) = self.session() else {
            warn!("no session installed: nothing to start");
            return Task::none();
        };
        let start = session.start();
        info!(session = %session.id, "logging in");
        self.sessions_open = false;
        let password = std::mem::replace(&mut self.password, Zeroizing::new(String::new()));
        let effects = self.flow.submit(password, start);
        self.carry_out(effects)
    }

    fn carry_out(&mut self, effects: Vec<Effect>) -> Task<Message> {
        for effect in effects {
            match effect {
                Effect::Send(request) => {
                    let sent = self
                        .requests
                        .as_ref()
                        .is_some_and(|requests| requests.send(request).is_ok());
                    if !sent {
                        self.requests = None;
                        self.flow.lost();
                        return Task::none();
                    }
                }
                Effect::Finish => {
                    self.remember();
                    info!("the session starts: the login screen leaves");
                    return iced::exit();
                }
            }
        }
        Task::none()
    }

    /// The session just started is offered first next time.
    fn remember(&self) {
        if self.options.mode == Mode::Demo {
            return;
        }
        let (Some(account), Some(session)) = (&self.account, self.session()) else {
            return;
        };
        if let Err(error) =
            account::remember_session(&self.options.root, &account.user, &session.id)
        {
            warn!(%error, "cannot remember the session chosen");
        }
    }

    fn open(&mut self) -> Task<Message> {
        let (id, task) = Message::layershell_open(NewLayerShellSettings {
            size: None,
            layer: Layer::Overlay,
            anchor: Anchor::Left | Anchor::Right | Anchor::Top | Anchor::Bottom,
            exclusive_zone: Some(-1),
            margin: None,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            output_option: OutputOption::Active,
            events_transparent: false,
            namespace: Some(NAMESPACE.to_owned()),
        });
        self.surface = Some(id);
        task
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let seconds = 60 - u64::from(self.now.second());
        Subscription::batch([
            service::subscription(self.options.mode.clone()).map(Message::Service),
            window::events().map(|(id, event)| Message::Window(id, event)),
            iced::event::listen_with(|event, _, _| match event {
                iced::Event::Keyboard(event) => Some(Message::Key(event)),
                _ => None,
            }),
            // The clock turns at the minute; the confirmation of a power
            // button fades within the second.
            iced::time::every(Duration::from_secs(if self.confirming.is_some() {
                1
            } else {
                seconds.max(1)
            }))
            .map(|_| Message::Tick),
        ])
    }

    pub fn view(&self, _id: window::Id) -> Element<'_, Message> {
        view::screen(self)
    }

    pub fn style(&self, _theme: &iced::Theme) -> iced::theme::Style {
        iced::theme::Style {
            background_color: Color::TRANSPARENT,
            text_color: self.palette().text,
        }
    }
}

fn run_power(power: Power) {
    let verb = match power {
        Power::Restart => "reboot",
        Power::PowerOff => "poweroff",
    };
    info!(verb, "power button");
    match std::process::Command::new("systemctl").arg(verb).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(error) => warn!(%error, verb, "cannot run systemctl"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_power_button_waits_for_a_second_click() {
        let options = Options {
            mode: Mode::Demo,
            root: std::env::temp_dir().join("coquille-login-none"),
        };
        let (mut login, _) = Login::new(options);
        assert_eq!(login.confirming(), None);
        login.confirming = Some((Power::PowerOff, Instant::now()));
        assert_eq!(login.confirming(), Some(Power::PowerOff));
        login.confirming = Some((Power::PowerOff, Instant::now() - CONFIRM));
        assert_eq!(login.confirming(), None);

        // In demo mode, confirming a power action clears state without invoking systemctl.
        let _ = login.update(Message::Power(Power::Restart));
        assert_eq!(login.confirming(), Some(Power::Restart));
        let _ = login.update(Message::Power(Power::Restart));
        assert_eq!(login.confirming(), None);
    }
}
