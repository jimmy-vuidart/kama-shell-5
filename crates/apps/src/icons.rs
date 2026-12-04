//! Where the icon of an application is, in the icon theme of the system.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// The icon theme of the user as last read, see [`icon_theme`].
static SYSTEM_THEME: Mutex<Option<String>> = Mutex::new(None);

/// The icon theme of the user, as GNOME settings name it; Adwaita when
/// they do not say. Read once (it runs `gsettings`, which may wait for
/// D-Bus), then remembered: [`reread_icon_theme`] reads it again, away from
/// any interface.
pub fn icon_theme() -> String {
    let known = SYSTEM_THEME.lock().ok().and_then(|theme| theme.clone());
    known.unwrap_or_else(reread_icon_theme)
}

/// Reads the icon theme of the user again, and remembers it. Blocking:
/// for a thread of its own, or a moment where waiting does not matter.
pub fn reread_icon_theme() -> String {
    #[cfg(target_os = "linux")]
    let answer = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_default();
    #[cfg(not(target_os = "linux"))]
    let answer = String::new();
    let theme = theme_name(&answer).unwrap_or_else(|| "Adwaita".to_owned());
    if let Ok(mut known) = SYSTEM_THEME.lock() {
        *known = Some(theme.clone());
    }
    theme
}

/// The name in an answer of `gsettings get` (`'Adwaita'`, with its quotes).
fn theme_name(answer: &str) -> Option<String> {
    let name = answer.trim().trim_matches('\'');
    (!name.is_empty()).then(|| name.to_owned())
}

/// Icons already looked for, by name and theme, found or not.
/// `freedesktop-icons` 0.4 keeps what it found but forgets what it did not
/// (its `CacheEntry::NotFound` is never read back): an icon missing from
/// every theme was looked for again, through hundreds of directories, each
/// time a program drew it.
type Found = HashMap<(String, String), Option<PathBuf>>;

static FOUND: LazyLock<Mutex<Found>> = LazyLock::new(Mutex::default);

/// More names than this, and those looked for are forgotten.
const REMEMBERED: usize = 4096;

/// The file of an icon, as a desktop entry names it: a path as it is, a
/// name through `theme`, then through the theme every other one falls back
/// on (`hicolor`, which `freedesktop-icons` looks in by itself). The answer
/// is remembered, an icon not found included: what is installed while the
/// programs run is seen once [`forget_icons`] is called.
pub fn find_icon(name: &str, theme: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let as_path = Path::new(name);
    if as_path.is_absolute() {
        return as_path.is_file().then(|| as_path.to_owned());
    }
    let key = (name.to_owned(), theme.to_owned());
    if let Some(known) = FOUND.lock().ok().and_then(|found| found.get(&key).cloned()) {
        return known;
    }
    // Looked for without holding the lock: it reads directories.
    #[cfg(target_os = "linux")]
    let path = freedesktop_icons::lookup(name)
        .with_theme(theme)
        .with_size(48)
        .with_cache()
        .find();
    #[cfg(windows)]
    let path = crate::windows_apps::extract_icon_png(name);
    #[cfg(all(not(target_os = "linux"), not(windows)))]
    let path: Option<PathBuf> = None;
    if let Ok(mut found) = FOUND.lock() {
        if found.len() >= REMEMBERED {
            found.clear();
        }
        found.insert(key, path.clone());
    }
    path
}

/// Forgets the icons looked for: applications were installed or removed.
pub fn forget_icons() {
    if let Ok(mut found) = FOUND.lock() {
        found.clear();
    }
}

/// Whether `name` in `theme` was looked for already (tests).
#[cfg(test)]
fn remembered(name: &str, theme: &str) -> Option<Option<PathBuf>> {
    let found = FOUND.lock().ok()?;
    found.get(&(name.to_owned(), theme.to_owned())).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_the_theme_is_read_without_its_quotes() {
        assert_eq!(
            theme_name("'Papirus-Dark'\n").as_deref(),
            Some("Papirus-Dark")
        );
        assert_eq!(theme_name("Adwaita").as_deref(), Some("Adwaita"));
        assert_eq!(theme_name("''\n"), None);
        assert_eq!(theme_name(""), None);
    }

    #[test]
    fn an_icon_given_as_a_path_is_that_file_when_it_exists() {
        let file = std::env::temp_dir().join(format!("coquille-icon-{}.png", std::process::id()));
        std::fs::write(&file, b"png").unwrap();
        let path = file.to_string_lossy().into_owned();

        assert_eq!(find_icon(&path, "Adwaita"), Some(file.clone()));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(find_icon(&path, "Adwaita"), None);
    }

    #[test]
    fn an_icon_not_found_is_remembered_as_such() {
        let name = format!("coquille-no-such-icon-{}", std::process::id());
        assert_eq!(remembered(&name, "hicolor"), None);
        assert_eq!(find_icon(&name, "hicolor"), None);
        // Asked again, it is not looked for: the answer is known.
        assert_eq!(remembered(&name, "hicolor"), Some(None));
        assert_eq!(find_icon(&name, "hicolor"), None);
        // Another theme is another question.
        assert_eq!(remembered(&name, "Adwaita"), None);
        forget_icons();
        assert_eq!(remembered(&name, "hicolor"), None);
    }

    #[test]
    fn no_name_gives_no_icon() {
        assert_eq!(find_icon("", "Adwaita"), None);
    }
}
