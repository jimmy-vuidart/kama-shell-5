//! The copy of the configuration that the login screen reads.
//!
//! The login screen runs as the `greeter` user, who cannot read the home
//! directory. The session therefore leaves, in a directory of the system,
//! the few settings the login screen shares with it: theme, accent, font,
//! screens, keyboard and pointer. Nothing private goes there (no token, no
//! command, no path in the home directory): only the keys listed in
//! [`SHARED`] are kept.

use std::io;
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, Table, Value};

/// Where the login screen keeps its files, set up by
/// `scripts/install.sh --greeter`.
pub const LOGIN_DIR: &str = "/var/lib/coquille-login";

/// The settings the login screen takes from the session, top-level keys
/// and tables of `config.toml`.
pub const SHARED: [&str; 10] = [
    "theme",
    "accent",
    "font",
    "outputs",
    "scale",
    "keyboard",
    "mouse",
    "touchpad",
    "glass",
    "animations",
];

/// The directory where the session leaves its appearance: writable by the
/// user of the session, readable by the login screen.
pub fn appearance_dir(root: &Path) -> PathBuf {
    root.join("appearance")
}

/// Returns whether `user` is a safe single-segment Unix account name (no path
/// separators, traversal, null bytes, or leading `.` / `-`).
pub fn is_valid_user(user: &str) -> bool {
    let Some(first) = user.bytes().next() else {
        return false;
    };
    if matches!(first, b'.' | b'-') || user.len() > 64 {
        return false;
    }
    user.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The appearance of `user`, as the login screen reads it.
pub fn appearance_file(root: &Path, user: &str) -> PathBuf {
    appearance_dir(root).join(format!("{user}.toml"))
}

/// Clears all comments and whitespace decor from a TOML value recursively.
fn strip_value_decor(value: &mut Value) {
    value.decor_mut().clear();
    match value {
        Value::Array(array) => {
            array.set_trailing("");
            for item in array.iter_mut() {
                strip_value_decor(item);
            }
        }
        Value::InlineTable(table) => {
            table.decor_mut().clear();
            table.fmt();
            for (mut key, item) in table.iter_mut() {
                key.leaf_decor_mut().clear();
                key.dotted_decor_mut().clear();
                strip_value_decor(item);
            }
        }
        _ => {}
    }
}

/// Clears all comments and whitespace decor from a TOML table recursively.
fn strip_table_decor(table: &mut Table) {
    table.decor_mut().clear();
    let keys: Vec<String> = table.iter().map(|(k, _)| k.to_owned()).collect();
    for key in keys {
        if let Some(mut key_mut) = table.key_mut(&key) {
            key_mut.leaf_decor_mut().clear();
            key_mut.dotted_decor_mut().clear();
        }
        if let Some(item) = table.get_mut(&key) {
            match item {
                Item::Value(value) => strip_value_decor(value),
                Item::Table(sub) => strip_table_decor(sub),
                Item::ArrayOfTables(list) => {
                    for sub in list.iter_mut() {
                        strip_table_decor(sub);
                    }
                }
                Item::None => {}
            }
        }
    }
}

/// The shared part of a configuration file: the keys of [`SHARED`] (with only
/// `blur` and `strength` retained under `[glass]`), with all comments stripped
/// so nothing commented out (such as an old token) can leak to a world-readable
/// copy. `None` when the text is not valid TOML.
pub fn appearance(config: &str) -> Option<String> {
    let mut document: DocumentMut = config.parse().ok()?;
    let table = document.as_table_mut();
    let dropped: Vec<String> = table
        .iter()
        .map(|(key, _)| key.to_owned())
        .filter(|key| !SHARED.contains(&key.as_str()))
        .collect();
    for key in dropped {
        table.remove(&key);
    }
    if let Some(glass) = table.get_mut("glass").and_then(Item::as_table_mut) {
        let extra: Vec<String> = glass
            .iter()
            .map(|(key, _)| key.to_owned())
            .filter(|key| !matches!(key.as_str(), "blur" | "strength"))
            .collect();
        for key in extra {
            glass.remove(&key);
        }
    }
    strip_table_decor(document.as_table_mut());
    document.set_trailing("");
    let mut text = String::from(
        "# Copie de l'apparence de la session, lue par l'écran de connexion.\n\
         # Réécrite par coquille à chaque changement : ne pas la modifier.\n",
    );
    let body = document.to_string();
    let body = body.trim();
    if !body.is_empty() {
        text.push_str(body);
        text.push('\n');
    }
    Some(text)
}

/// Writes the appearance of `user` from the configuration text, when the
/// directory of the login screen is there and writable. Returns whether a
/// file was written; a missing directory (no login screen of coquille) is
/// not an error.
pub fn write_appearance(root: &Path, user: &str, config: &str) -> io::Result<bool> {
    if !is_valid_user(user) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid user name for appearance file",
        ));
    }
    let directory = appearance_dir(root);
    if !directory.is_dir() {
        return Ok(false);
    }
    let Some(text) = appearance(config) else {
        return Err(io::Error::other("the configuration is not valid TOML"));
    };
    let path = appearance_file(root, user);
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    crate::write_atomic(&path, text.as_bytes(), 0o644, false)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r##"# Ma configuration.
theme = "gold"
accent = "#f08a24"
terminal = "ptyxis"
lock_command = "hyprlock"
font = "adwaita"

[outputs]
left = "HDMI-A-2"
center = "DP-3"   # l'ultra-large

[keyboard]
layout = "fr"

[dock]
favorites = ["zen"]

[spatial]
tasks_token = "secret"

[wallpaper]
path = "/home/jimmy/Images/fond.png"
"##;

    #[test]
    fn only_the_shared_settings_are_kept() {
        let text = appearance(FILE).unwrap();
        for kept in [
            "theme = \"gold\"",
            "accent",
            "font",
            "[outputs]",
            "[keyboard]",
        ] {
            assert!(text.contains(kept), "{kept} missing in:\n{text}");
        }
        for dropped in [
            "terminal",
            "lock_command",
            "[dock]",
            "secret",
            "spatial",
            "/home",
            "Ma configuration",
        ] {
            assert!(!text.contains(dropped), "{dropped} kept in:\n{text}");
        }
        assert!(
            !text.contains("l'ultra-large"),
            "comments stripped:\n{text}"
        );
        // Must still parse back as valid TOML.
        let parsed: DocumentMut = text.parse().unwrap();
        assert_eq!(parsed["outputs"]["center"].as_str(), Some("DP-3"));
    }

    #[test]
    fn trailing_comments_and_glass_apps_are_stripped() {
        let input = "\
theme = \"dark\"
[glass]
blur = true
strength = 0.8
apps = [\"secret-app\"]
# tasks_token = \"kama_leaked\"
";
        let text = appearance(input).unwrap();
        assert!(text.contains("blur = true"));
        assert!(text.contains("strength = 0.8"));
        assert!(!text.contains("secret-app"));
        assert!(!text.contains("kama_leaked"));
    }

    #[test]
    fn invalid_user_names_are_rejected() {
        assert!(is_valid_user("jimmy"));
        assert!(is_valid_user("j_vuidart-1.0"));
        for bad in [
            "", ".", "..", "../root", "a/b", "a\\b", "-foo", ".hidden", "a b", "a\0b",
        ] {
            assert!(!is_valid_user(bad), "{bad:?} should be rejected");
        }
        let root = std::env::temp_dir().join(format!("coquille-login-bad-{}", std::process::id()));
        assert!(write_appearance(&root, "../escape", "theme = \"dark\"\n").is_err());
    }

    #[test]
    fn an_invalid_file_gives_nothing() {
        assert_eq!(appearance("theme = "), None);
    }

    #[test]
    fn nothing_is_written_without_the_directory_of_the_login_screen() {
        let root = std::env::temp_dir().join(format!("coquille-login-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(!write_appearance(&root, "jimmy", FILE).unwrap());

        std::fs::create_dir_all(appearance_dir(&root)).unwrap();
        assert!(write_appearance(&root, "jimmy", FILE).unwrap());
        // Unchanged: not written again.
        assert!(!write_appearance(&root, "jimmy", FILE).unwrap());
        let written = std::fs::read_to_string(appearance_file(&root, "jimmy")).unwrap();
        assert_eq!(written, appearance(FILE).unwrap());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
