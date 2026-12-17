//! What the compositor and the programs of the shell (the dock) say to each
//! other, over a Unix socket: one JSON message per line, in both directions.
//!
//! The compositor pushes [`Event`]s: the whole state each time it changes.
//! Programs send [`Command`]s. Nothing here knows about Wayland.

use std::path::{Path, PathBuf};

use coquille_model::{OutputRole, Scale};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The variable that tells the programs started by the compositor where its
/// socket is.
pub const SOCKET_ENV: &str = "COQUILLE_SOCKET";

/// A line longer than this is not a message: it is dropped.
const MAX_LINE: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeName {
    #[default]
    Light,
    Dark,
    /// « Or métallique ».
    Gold,
}

impl ThemeName {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::Gold];

    /// The name written in `config.toml` (`theme = "gold"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Gold => "gold",
        }
    }

    /// The theme a name of `config.toml` stands for.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.as_str() == name)
    }

    /// Whether applications, icons and wallpapers take their dark variant.
    pub fn is_dark(self) -> bool {
        coquille_theme::ThemeKind::from(self).is_dark()
    }
}

impl From<ThemeName> for coquille_theme::ThemeKind {
    fn from(name: ThemeName) -> Self {
        match name {
            ThemeName::Light => Self::Light,
            ThemeName::Dark => Self::Dark,
            ThemeName::Gold => Self::Gold,
        }
    }
}

impl From<coquille_theme::ThemeKind> for ThemeName {
    fn from(kind: coquille_theme::ThemeKind) -> Self {
        match kind {
            coquille_theme::ThemeKind::Light => Self::Light,
            coquille_theme::ThemeKind::Dark => Self::Dark,
            coquille_theme::ThemeKind::Gold => Self::Gold,
        }
    }
}

/// Everything the shell shows of the compositor's state.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub theme: ThemeName,
    /// The accent color, as `#rrggbb`.
    pub accent: String,
    /// The screens are made up (the compositor runs in a window): their
    /// names are not connectors.
    #[serde(default)]
    pub simulated: bool,
    pub screens: Vec<Screen>,
    /// The window focused last comes first.
    pub windows: Vec<Window>,
    /// X11 applications count in real pixels: a place on the desktop is
    /// this many times larger for them.
    #[serde(default)]
    pub x11_scale: Scale,
    /// A touchpad is plugged in (a laptop).
    #[serde(default)]
    pub touchpad: bool,
    /// The usual keyboard layout (`fr`, `de,us`…); empty when unknown.
    #[serde(default)]
    pub keyboard_layout: String,
    /// QWERTY is forced instead of the usual layout (for games).
    #[serde(default)]
    pub qwerty: bool,
}

impl Snapshot {
    /// The short name of the usual layout, as the side bar shows it
    /// (`FR`), when switching to QWERTY would change anything.
    pub fn layout_label(&self) -> Option<String> {
        let first = self.keyboard_layout.split(',').next()?.trim();
        (!first.is_empty() && first != "us").then(|| first.to_uppercase())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    /// The name clients know the output by (its connector).
    pub name: String,
    pub role: OutputRole,
    /// Where its top left corner is on the whole desktop, in logical
    /// pixels (X11 sees it `x11_scale` times further).
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    /// Its logical size.
    pub width: i32,
    pub height: i32,
    /// Held by a fullscreen window (game mode): it shows no panel.
    pub anchored: bool,
    #[serde(default)]
    pub scale: Scale,
    /// Its real size, in pixels; 0 when not told (as large as logical).
    #[serde(default)]
    pub pixel_width: i32,
    #[serde(default)]
    pub pixel_height: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub id: u64,
    /// `app_id`, or `WM_CLASS` for an X11 window.
    pub app: String,
    pub title: String,
    pub screen: OutputRole,
    /// It has the focus.
    pub active: bool,
    pub minimized: bool,
}

/// From the compositor to the programs of the shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The state, whole, sent on connection and after each change.
    State(Snapshot),
    /// The shortcut of the launcher was pressed, with the pointer on this
    /// screen.
    ToggleLauncher {
        #[serde(default)]
        screen: Option<OutputRole>,
    },
    /// The configuration file was read again: programs that read it too
    /// should do the same.
    ConfigChanged,
    /// A brightness key was pressed: the screen gets brighter (`up`) or
    /// dimmer.
    Brightness { up: bool },
    /// A multimedia key was pressed: the dock, which holds the sound and
    /// talks to the players, acts on it.
    Media { key: MediaKey },
}

/// A multimedia key of a keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKey {
    VolumeUp,
    VolumeDown,
    /// Toggles the mute of the output.
    Mute,
    /// Toggles the mute of the microphone.
    MicMute,
    PlayPause,
    Pause,
    Next,
    Previous,
    Stop,
}

impl MediaKey {
    /// Whether holding the key down repeats it.
    pub fn repeats(self) -> bool {
        matches!(self, Self::VolumeUp | Self::VolumeDown)
    }
}

/// From a program of the shell to the compositor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Shows a window and gives it the focus; restores it if it was hidden.
    Activate {
        window: u64,
    },
    Close {
        window: u64,
    },
    /// The next window of an application opens on this screen, once.
    /// `apps` holds every name its windows may bear (`app_id`, `WM_CLASS`).
    OpenOn {
        apps: Vec<String>,
        screen: OutputRole,
    },
    /// Opens or closes the launcher, as its shortcut does.
    ToggleLauncher,
    SetTheme {
        theme: ThemeName,
    },
    /// The configuration file changed: the compositor reads it again,
    /// applies what can change while it runs, and tells the other programs
    /// of the shell.
    ReloadConfig,
    /// Captures a screenshot of a region or of a whole screen.
    Screenshot {
        target: ScreenshotTarget,
    },
    /// Ends the session.
    Quit,
    /// Locks the session by launching the configured screen locker.
    Lock,
    /// The pieces of liquid glass of a panel of the shell: the panel named
    /// `namespace` on `screen`. The compositor bends and lights what is
    /// behind each of them; with none, it blurs behind the panel's opaque
    /// enough pixels.
    SetGlass {
        namespace: String,
        screen: OutputRole,
        shapes: Vec<GlassShape>,
    },
    /// Moves a window to another screen (teleportation).
    MoveToScreen {
        window: u64,
        screen: OutputRole,
    },
    /// Hides a window until it is restored or activated again.
    Minimize {
        window: u64,
    },
    /// Starts a Wayland drag-and-drop session offering local files to other
    /// applications (`text/uri-list`, `x-special/gnome-copied-files`, `text/plain`).
    StartFileDrag {
        paths: Vec<PathBuf>,
        #[serde(default)]
        copy: bool,
        #[serde(default)]
        is_dir: bool,
    },
    /// Forces US QWERTY on the keyboard (`on`), or gives the usual layout
    /// back. Not saved: a restart gives the usual layout.
    SetQwerty {
        on: bool,
    },
}

/// A rounded rectangle of liquid glass, in logical pixels, from the top-left
/// corner of its panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlassShape {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub radius: i32,
}

/// What should be captured in a screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenshotTarget {
    /// Interactive region selection.
    Region,
    /// Full screen.
    Screen,
}

#[derive(Debug, Error)]
#[error("not a message: {0}")]
pub struct DecodeError(#[from] serde_json::Error);

/// A message as it goes on the socket: one line of JSON.
pub fn encode<T: Serialize>(message: &T) -> String {
    // The messages of this crate hold nothing JSON cannot express.
    let mut line = serde_json::to_string(message).unwrap_or_default();
    line.push('\n');
    line
}

pub fn decode<T: DeserializeOwned>(line: &str) -> Result<T, DecodeError> {
    Ok(serde_json::from_str(line.trim())?)
}

/// Default Windows named pipe path used by `coquille-win`.
pub const WINDOWS_PIPE_NAME: &str = r"\\.\pipe\coquille";

/// Where a compositor listens, given its Wayland display.
pub fn socket_path(runtime_dir: &Path, wayland_display: &str) -> PathBuf {
    runtime_dir.join(format!("coquille-{wayland_display}.sock"))
}

/// The socket of the compositor this program runs in, if it is coquille.
pub fn socket_from_env() -> Option<PathBuf> {
    std::env::var_os(SOCKET_ENV).map(PathBuf::from)
}

/// Default IPC endpoint for the current platform: `$COQUILLE_SOCKET` if set,
/// otherwise the Windows named pipe on Windows or `$XDG_RUNTIME_DIR/coquille-$WAYLAND_DISPLAY.sock` on Unix.
pub fn default_endpoint() -> Option<PathBuf> {
    if let Some(path) = socket_from_env() {
        return Some(path);
    }
    #[cfg(windows)]
    {
        Some(PathBuf::from(WINDOWS_PIPE_NAME))
    }
    #[cfg(not(windows))]
    {
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        let display = std::env::var("WAYLAND_DISPLAY").ok()?;
        Some(socket_path(&runtime, &display))
    }
}

/// Turns what arrives on a socket, in pieces of any size, into lines.
#[derive(Debug, Default)]
pub struct LineBuffer {
    pending: Vec<u8>,
    /// True while discarding the tail of a line that exceeded [`MAX_LINE`].
    discarding: bool,
}

impl LineBuffer {
    /// Takes what was just read; returns the lines it completes, without
    /// their end. A line that is not text, or longer than [`MAX_LINE`], is skipped.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() {
            if self.discarding {
                match rest.iter().position(|byte| *byte == b'\n') {
                    Some(end) => {
                        self.discarding = false;
                        rest = &rest[end + 1..];
                    }
                    None => break,
                }
                continue;
            }
            if let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
                let chunk = &rest[..end];
                if self.pending.len().saturating_add(chunk.len()) <= MAX_LINE {
                    let mut raw = std::mem::take(&mut self.pending);
                    raw.extend_from_slice(chunk);
                    if let Ok(text) = std::str::from_utf8(&raw) {
                        let text = text.trim();
                        if !text.is_empty() {
                            lines.push(text.to_owned());
                        }
                    }
                    raw.clear();
                    self.pending = raw;
                } else {
                    self.pending.clear();
                }
                rest = &rest[end + 1..];
            } else {
                if self.pending.len().saturating_add(rest.len()) > MAX_LINE {
                    self.pending.clear();
                    self.discarding = true;
                } else {
                    self.pending.extend_from_slice(rest);
                }
                break;
            }
        }
        if self.pending.is_empty() && self.pending.capacity() > 8192 {
            self.pending.shrink_to(8192);
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            theme: ThemeName::Dark,
            accent: "#7aa7ff".into(),
            simulated: false,
            screens: vec![Screen {
                name: "HDMI-A-1".into(),
                role: OutputRole::Left,
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                anchored: false,
                scale: Scale::new(1.5),
                pixel_width: 2880,
                pixel_height: 1620,
            }],
            windows: vec![Window {
                id: 4,
                app: "discord".into(),
                title: "# raid-mardi".into(),
                screen: OutputRole::Left,
                active: true,
                minimized: false,
            }],
            x11_scale: Scale::new(1.5),
            touchpad: true,
            keyboard_layout: "fr".into(),
            qwerty: true,
        }
    }

    #[test]
    fn every_command_survives_the_trip() {
        let commands = [
            Command::Activate { window: 12 },
            Command::Close { window: 12 },
            Command::OpenOn {
                apps: vec!["firefox".into(), "Navigator".into()],
                screen: OutputRole::Center,
            },
            Command::ToggleLauncher,
            Command::SetTheme {
                theme: ThemeName::Dark,
            },
            Command::ReloadConfig,
            Command::Quit,
            Command::Lock,
            Command::SetGlass {
                namespace: "coquille-dock".into(),
                screen: OutputRole::Left,
                shapes: vec![GlassShape {
                    x: 110,
                    y: 58,
                    width: 477,
                    height: 46,
                    radius: 15,
                }],
            },
            Command::MoveToScreen {
                window: 12,
                screen: OutputRole::Center,
            },
            Command::Minimize { window: 12 },
            Command::StartFileDrag {
                paths: vec![PathBuf::from("/home/jimmy/notes.md")],
                copy: false,
                is_dir: false,
            },
            Command::SetQwerty { on: true },
        ];

        for command in commands {
            let line = encode(&command);
            assert_eq!(decode::<Command>(&line).unwrap(), command, "{line}");
        }
    }

    #[test]
    fn the_state_survives_the_trip() {
        let event = Event::State(snapshot());

        let line = encode(&event);

        assert_eq!(decode::<Event>(&line).unwrap(), event);
        let toggle = Event::ToggleLauncher {
            screen: Some(OutputRole::Right),
        };
        assert_eq!(decode::<Event>(&encode(&toggle)).unwrap(), toggle);
        let changed = Event::ConfigChanged;
        assert_eq!(decode::<Event>(&encode(&changed)).unwrap(), changed);
        // An older compositor does not say where the pointer is.
        assert_eq!(
            decode::<Event>(r#"{"event":"toggle_launcher"}"#).unwrap(),
            Event::ToggleLauncher { screen: None }
        );
    }

    #[test]
    fn a_state_from_an_older_compositor_has_real_screens() {
        let line =
            r##"{"event":"state","theme":"dark","accent":"#7aa7ff","screens":[],"windows":[]}"##;

        let Event::State(snapshot) = decode::<Event>(line).unwrap() else {
            panic!("not a state");
        };

        assert!(!snapshot.simulated);
    }

    #[test]
    fn a_message_is_one_line_of_readable_json() {
        let line = encode(&Command::OpenOn {
            apps: vec!["firefox".into()],
            screen: OutputRole::Center,
        });

        assert_eq!(
            line,
            "{\"command\":\"open_on\",\"apps\":[\"firefox\"],\"screen\":\"center\"}\n"
        );
    }

    #[test]
    fn media_keys_roundtrip() {
        let event = Event::Media {
            key: MediaKey::MicMute,
        };
        let line = encode(&event);
        assert_eq!(line, "{\"event\":\"media\",\"key\":\"mic_mute\"}\n");
        assert_eq!(decode::<Event>(&line).unwrap(), event);
        for key in [
            MediaKey::VolumeUp,
            MediaKey::VolumeDown,
            MediaKey::Mute,
            MediaKey::PlayPause,
            MediaKey::Pause,
            MediaKey::Next,
            MediaKey::Previous,
            MediaKey::Stop,
        ] {
            let event = Event::Media { key };
            assert_eq!(decode::<Event>(&encode(&event)).unwrap(), event);
        }
        assert!(decode::<Event>("{\"event\":\"media\",\"key\":\"eject\"}").is_err());
    }

    #[test]
    fn only_the_volume_keys_repeat() {
        assert!(MediaKey::VolumeUp.repeats());
        assert!(MediaKey::VolumeDown.repeats());
        assert!(!MediaKey::Mute.repeats());
        assert!(!MediaKey::PlayPause.repeats());
    }

    #[test]
    fn the_gold_theme_is_written_gold() {
        let command = Command::SetTheme {
            theme: ThemeName::Gold,
        };
        let line = encode(&command);
        assert!(line.contains("\"theme\":\"gold\""), "{line}");
        assert_eq!(decode::<Command>(&line).unwrap(), command);
        assert!(ThemeName::Gold.is_dark());
        assert!(!ThemeName::Light.is_dark());
    }

    #[test]
    fn screenshot_commands_roundtrip() {
        let command = Command::Screenshot {
            target: ScreenshotTarget::Region,
        };
        let line = encode(&command);
        assert_eq!(line, "{\"command\":\"screenshot\",\"target\":\"region\"}\n");
        assert_eq!(decode::<Command>(&line).unwrap(), command);

        let screen_cmd = Command::Screenshot {
            target: ScreenshotTarget::Screen,
        };
        let line = encode(&screen_cmd);
        assert_eq!(line, "{\"command\":\"screenshot\",\"target\":\"screen\"}\n");
        assert_eq!(decode::<Command>(&line).unwrap(), screen_cmd);
    }

    #[test]
    fn an_unknown_command_is_an_error_not_a_crash() {
        assert!(decode::<Command>(r#"{"command":"dance"}"#).is_err());
    }

    #[test]
    fn a_malformed_message_is_an_error() {
        assert!(decode::<Command>("{\"command\":").is_err());
        assert!(decode::<Command>("").is_err());
        assert!(decode::<Command>(r#"{"command":"close"}"#).is_err());
        assert!(decode::<Command>(r#"{"command":"close","window":"four"}"#).is_err());
    }

    #[test]
    fn fields_added_by_a_newer_version_are_ignored() {
        let command = decode::<Command>(r#"{"command":"close","window":3,"force":true}"#);

        assert_eq!(command.unwrap(), Command::Close { window: 3 });
    }

    #[test]
    fn the_socket_is_named_after_the_wayland_display() {
        let path = socket_path(Path::new("/run/user/1000"), "wayland-1");

        assert_eq!(path, Path::new("/run/user/1000/coquille-wayland-1.sock"));
    }

    #[test]
    fn a_line_arriving_in_pieces_is_put_back_together() {
        let mut buffer = LineBuffer::default();

        assert_eq!(buffer.push(b"{\"command\":"), Vec::<String>::new());
        assert_eq!(buffer.push(b"\"quit\"}\n"), ["{\"command\":\"quit\"}"]);
    }

    #[test]
    fn several_lines_arriving_together_are_told_apart() {
        let mut buffer = LineBuffer::default();

        let lines = buffer.push(b"one\ntwo\n\nthr");

        assert_eq!(lines, ["one", "two"]);
        assert_eq!(buffer.push(b"ee\n"), ["three"]);
    }

    #[test]
    fn a_line_that_never_ends_is_dropped() {
        let mut buffer = LineBuffer::default();

        assert!(buffer.push(&vec![b'x'; MAX_LINE + 1]).is_empty());
        // The tail of the oversized line (before `\n`) must also be discarded.
        assert_eq!(buffer.push(b"tail\nquit\n"), ["quit"]);
        // A single oversized chunk that includes `\n` is also dropped.
        let mut huge = vec![b'y'; MAX_LINE + 1];
        huge.extend_from_slice(b"\nok\n");
        assert_eq!(buffer.push(&huge), ["ok"]);
    }

    #[test]
    fn bytes_that_are_not_text_are_skipped() {
        let mut buffer = LineBuffer::default();

        assert_eq!(buffer.push(b"\xff\xfe\nquit\n"), ["quit"]);
    }

    #[test]
    fn only_a_layout_other_than_us_offers_qwerty() {
        let mut state = snapshot();
        assert_eq!(state.layout_label().as_deref(), Some("FR"));
        state.keyboard_layout = "de,us".into();
        assert_eq!(state.layout_label().as_deref(), Some("DE"));
        state.keyboard_layout = "us".into();
        assert_eq!(state.layout_label(), None);
        state.keyboard_layout = String::new();
        assert_eq!(state.layout_label(), None);
    }
}
