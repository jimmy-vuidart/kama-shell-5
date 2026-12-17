//! The automatic login, as the settings screen shows and changes it: read
//! from the configuration of greetd, which anyone may read, and changed
//! through `coquille-login-config`, started by `pkexec` (polkit asks for
//! the password of an administrator).

use std::path::Path;

use coquille_login_core::autologin::{self, Autologin, GREETD_CONFIG};
use coquille_login_core::sessions::{self, Session};

/// Where `scripts/install.sh --greeter` puts the helper.
pub const HELPER: &str = "/usr/local/bin/coquille-login-config";

/// What the page knows of the login screen.
#[derive(Debug, Clone, Default)]
pub struct LoginScreen {
    /// greetd is set up, and the helper is there to change it.
    pub installed: bool,
    pub autologin: Option<Autologin>,
    pub sessions: Vec<Session>,
}

impl LoginScreen {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(GREETD_CONFIG).ok();
        Self {
            installed: text.is_some() && Path::new(HELPER).is_file(),
            autologin: text.as_deref().and_then(autologin::read),
            sessions: sessions::installed("fr"),
        }
    }

    /// The account of this session is the one logged in automatically.
    pub fn on_for(&self, user: &str) -> bool {
        self.autologin.as_ref().is_some_and(|a| a.user == user)
    }

    /// The session the automatic login opens, by its id: the one of the
    /// file, else coquille.
    pub fn session(&self) -> Option<&Session> {
        let of_file = self
            .autologin
            .as_ref()
            .and_then(|a| autologin::session_of(a, &self.sessions));
        of_file.or_else(|| {
            self.sessions
                .iter()
                .find(|session| session.id == sessions::COQUILLE)
        })
    }
}

/// The account of this session.
pub fn user() -> String {
    std::env::var("USER").unwrap_or_default()
}

/// Turns the automatic login on (for this account, in `session`) or off,
/// through polkit. Blocks until the password is given or refused.
pub fn set(session: Option<&str>) -> Result<(), String> {
    let mut command = std::process::Command::new("pkexec");
    command.arg(HELPER);
    match session {
        Some(session) => {
            command.args(["on", "--user", &user(), "--session", session]);
        }
        None => {
            command.arg("off");
        }
    }
    let output = command.output().map_err(|error| error.to_string())?;
    match output.status.code() {
        Some(0) => Ok(()),
        // pkexec: the password was refused, or the dialog closed.
        Some(126 | 127) => Err("Autorisation refusée".to_owned()),
        _ => {
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.trim();
            Err(if said.is_empty() {
                "Le réglage n'a pas pu être changé".to_owned()
            } else {
                said.to_owned()
            })
        }
    }
}
