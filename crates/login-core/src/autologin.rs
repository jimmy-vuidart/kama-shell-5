//! The automatic login, as greetd keeps it: the `[initial_session]` table
//! of `/etc/greetd/config.toml`, run once at boot without a password.
//!
//! The settings screen reads it as anyone can; only the helper
//! `coquille-login-config`, started through polkit, rewrites it. The rest
//! of the file (the login screen, comments) is left as it was.

use toml_edit::{DocumentMut, Item, Table, value};

use crate::sessions::Session;

/// The configuration of greetd.
pub const GREETD_CONFIG: &str = "/etc/greetd/config.toml";

/// The automatic login as the file says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Autologin {
    pub user: String,
    pub command: String,
}

/// The automatic login of the file, if any.
pub fn read(text: &str) -> Option<Autologin> {
    let document: DocumentMut = text.parse().ok()?;
    let table = document.get("initial_session")?.as_table()?;
    Some(Autologin {
        user: table.get("user")?.as_str()?.to_owned(),
        command: table.get("command")?.as_str()?.to_owned(),
    })
}

/// The session an automatic login starts, among `sessions`: the one whose
/// command matches the one in the file (also matching the legacy format
/// written before `--` was inserted after `env` / `/usr/bin/env`).
pub fn session_of<'a>(autologin: &Autologin, sessions: &'a [Session]) -> Option<&'a Session> {
    sessions.iter().find(|session| {
        command(session) == autologin.command || legacy_command(session) == autologin.command
    })
}

/// The text of the file with the automatic login set (`Some`) or removed.
/// `None` when the file is not valid TOML.
pub fn write(text: &str, autologin: Option<&Autologin>) -> Option<String> {
    let mut document: DocumentMut = text.parse().ok()?;
    match autologin {
        Some(autologin) => {
            let table = document
                .entry("initial_session")
                .or_insert(Item::Table(Table::new()))
                .as_table_mut()?;
            table["command"] = value(autologin.command.as_str());
            table["user"] = value(autologin.user.as_str());
        }
        None => {
            document.remove("initial_session");
        }
    }
    Some(document.to_string())
}

/// The line greetd runs for a session: its variables, then `--` and its command,
/// quoted for the shell.
pub fn command(session: &Session) -> String {
    let (cmd, env) = session.start();
    let mut words = Vec::new();
    if !env.is_empty() {
        words.push("env".to_owned());
        words.extend(env.iter().map(|word| quoted(word)));
        words.push("--".to_owned());
    }
    words.extend(cmd.iter().map(|word| quoted(word)));
    words.join(" ")
}

fn legacy_command(session: &Session) -> String {
    let (mut cmd, env) = session.start();
    if cmd.len() >= 3 && cmd[0] == "startx" && cmd[1] == "/usr/bin/env" && cmd[2] == "--" {
        cmd.remove(2);
    }
    let mut words = Vec::new();
    if !env.is_empty() {
        words.push("env".to_owned());
        words.extend(env.iter().map(|word| quoted(word)));
    }
    words.extend(cmd.iter().map(|word| quoted(word)));
    words.join(" ")
}

fn quoted(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::Kind;

    const FILE: &str = r#"[terminal]
vt = 1

# L'écran de connexion de coquille.
[default_session]
command = "coquille-greeter"
user = "greeter"
"#;

    fn coquille() -> Session {
        Session {
            id: "coquille".into(),
            name: "coquille".into(),
            exec: vec!["/home/jimmy/.local/bin/coquille-session".into()],
            kind: Kind::Wayland,
            desktops: Some("coquille".into()),
        }
    }

    #[test]
    fn the_automatic_login_is_set_and_removed_leaving_the_rest() {
        assert_eq!(read(FILE), None);
        let on = Autologin {
            user: "jimmy".into(),
            command: command(&coquille()),
        };
        let written = write(FILE, Some(&on)).unwrap();
        assert!(written.starts_with(FILE), "{written}");
        assert_eq!(read(&written), Some(on.clone()));
        assert_eq!(session_of(&on, &[coquille()]), Some(&coquille()));

        let off = write(&written, None).unwrap();
        assert_eq!(read(&off), None);
        assert!(off.contains("# L'écran de connexion de coquille."));
        assert!(off.contains("coquille-greeter"));
    }

    #[test]
    fn the_command_sets_the_variables_of_the_session() {
        assert_eq!(
            command(&coquille()),
            "env XDG_SESSION_TYPE=wayland XDG_SESSION_DESKTOP=coquille \
             DESKTOP_SESSION=coquille XDG_CURRENT_DESKTOP=coquille \
             -- /home/jimmy/.local/bin/coquille-session"
        );
        let legacy = Autologin {
            user: "jimmy".into(),
            command: "env XDG_SESSION_TYPE=wayland XDG_SESSION_DESKTOP=coquille \
                      DESKTOP_SESSION=coquille XDG_CURRENT_DESKTOP=coquille \
                      /home/jimmy/.local/bin/coquille-session"
                .into(),
        };
        assert_eq!(session_of(&legacy, &[coquille()]), Some(&coquille()));
        assert_eq!(quoted("a b"), "'a b'");
        assert_eq!(quoted("it's"), r"'it'\''s'");
    }

    #[test]
    fn a_broken_file_is_not_rewritten() {
        assert_eq!(write("[initial_session", None), None);
    }
}
