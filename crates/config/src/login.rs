//! The copy of the configuration that the login screen reads.
//!
//! The login screen runs as the `greeter` user, who cannot read the home
//! directory. The session therefore leaves, in a directory of the system,
//! the few settings the login screen shares with it: theme, accent, font,
//! screens, keyboard and pointer. Nothing private goes there (no token, no
//! command, no path in the home directory): only the keys listed in
//! [`SHARED`] are kept.

use std::path::{Path, PathBuf};

use toml_edit::DocumentMut;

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

/// The appearance of `user`, as the login screen reads it.
pub fn appearance_file(root: &Path, user: &str) -> PathBuf {
    appearance_dir(root).join(format!("{user}.toml"))
}

/// The shared part of a configuration file: the keys of [`SHARED`], with
/// their comments, everything else dropped. `None` when the text is not
/// valid TOML.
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
    document.decor_mut().clear();
    let mut text = String::from(
        "# Copie de l'apparence de la session, lue par l'écran de connexion.\n\
         # Réécrite par coquille à chaque changement : ne pas la modifier.\n",
    );
    // The header comment of the file would speak of what is no longer there.
    let body = document.to_string();
    let body = body
        .lines()
        .skip_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    text.push_str(&body);
    text.push('\n');
    Some(text)
}

/// Writes the appearance of `user` from the configuration text, when the
/// directory of the login screen is there and writable. Returns whether a
/// file was written; a missing directory (no login screen of coquille) is
/// not an error.
pub fn write_appearance(root: &Path, user: &str, config: &str) -> std::io::Result<bool> {
    let directory = appearance_dir(root);
    if !directory.is_dir() {
        return Ok(false);
    }
    let Some(text) = appearance(config) else {
        return Err(std::io::Error::other("the configuration is not valid TOML"));
    };
    let path = appearance_file(root, user);
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    // Written next to the file, then moved over it: never half a file.
    let temporary = path.with_extension("toml.tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, &path)?;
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
        assert!(text.contains("# l'ultra-large"), "comments stay:\n{text}");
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
