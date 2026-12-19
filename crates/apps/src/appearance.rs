//! Light or dark for the applications: what GTK, libadwaita, Qt and the
//! portals read, written where they read it. GNOME settings carry the color
//! scheme (relayed by the gtk portal to libadwaita, Firefox and Electron) and
//! the GTK theme (read by GTK and by Qt's gtk3 platform theme); the
//! `settings.ini` of GTK serve X11 applications, and must not hold a dark
//! preference left by another desktop.

use std::path::{Path, PathBuf};

use coquille_theme::{
    Color, Gtk4Options, ThemeKind, effective_accent, nearest_gnome_accent_name, render_gtk3_css,
    render_gtk4_css,
};

use crate::catalog::data_directories;

const SCHEMA: &str = "org.gnome.desktop.interface";
/// The GTK themes that look like libadwaita, used when the theme of the user
/// has no variant for the other brightness.
const ADW_GTK3: &str = "adw-gtk3";
/// Built into GTK 3, in both brightnesses: always there.
const ADWAITA: &str = "Adwaita";
/// The GTK 3 theme of the gold theme, written by the session from its
/// tokens (`render_gtk3_css`) under `$XDG_DATA_HOME/themes/`.
pub const GOLD_GTK_THEME: &str = "Coquille-Gold";
/// GTK's own dark Adwaita, imported by the gold theme without adw-gtk3.
const ADWAITA_DARK_RESOURCE: &str =
    "resource:///org/gtk/libgtk/theme/Adwaita/gtk-contained-dark.css";

/// What a Flatpak application must read of the host to wear the GTK4 theme:
/// the `gtk.css` that imports it (Flatpak links it into the configuration
/// directory of each application) and the stylesheet itself.
const FLATPAK_GRANTS: [&str; 2] = ["xdg-config/gtk-4.0", "xdg-data/coquille/gtk-4.0"];

const MARKER_START: &str = "/* coquille:start */";
const MARKER_END: &str = "/* coquille:end */";

/// Tells the applications the theme of the shell. Blocking (it runs
/// `gsettings` and writes files): to call off the compositor's thread.
pub fn tell_applications(kind: ThemeKind, accent: Option<Color>, glass_blur: bool) {
    let dark = kind.is_dark();
    let scheme = if dark { "prefer-dark" } else { "prefer-light" };
    set_setting("color-scheme", scheme);

    let effective_accent = effective_accent(kind, accent);
    set_setting("accent-color", nearest_gnome_accent_name(effective_accent));

    // Our own gold theme is not a choice of the user's to keep.
    let current = get_setting("gtk-theme").filter(|name| name != GOLD_GTK_THEME);
    let gtk_theme = if kind == ThemeKind::Gold {
        match install_gold_gtk3_theme() {
            Ok(()) => GOLD_GTK_THEME.to_owned(),
            Err(error) => {
                tracing::warn!(%error, "cannot write the gold GTK 3 theme");
                gtk_theme_for(current.as_deref(), dark, &|name| gtk_installed(name))
            }
        }
    } else {
        gtk_theme_for(current.as_deref(), dark, &|name| gtk_installed(name))
    };
    set_setting("gtk-theme", &gtk_theme);

    // An icon theme in two brightnesses follows the theme; any other one is
    // left as the user chose it.
    let icon_theme = get_setting("icon-theme")
        .and_then(|current| variant(&current, dark, &|name| icons_installed(name)));
    if let Some(icon_theme) = &icon_theme {
        set_setting("icon-theme", icon_theme);
    }

    let mut values = vec![
        // The theme carries the brightness: a preference here would keep
        // running GTK 3 applications dark, as they read this file only once.
        ("gtk-application-prefer-dark-theme", "false"),
        ("gtk-theme-name", gtk_theme.as_str()),
    ];
    if let Some(icon_theme) = &icon_theme {
        values.push(("gtk-icon-theme-name", icon_theme));
    }
    for version in ["gtk-3.0", "gtk-4.0"] {
        if let Some(path) = config_home().map(|home| home.join(version).join("settings.ini"))
            && let Err(error) = write_settings_ini(&path, &values)
        {
            tracing::warn!(path = %path.display(), %error, "cannot tell GTK the theme");
        }
    }

    if let Err(error) = sync_gtk4_theme(kind, accent, glass_blur, true) {
        tracing::warn!(%error, "cannot write GTK4 theme");
    }
    open_gtk4_theme_to_flatpak();

    tracing::info!(
        ?kind,
        accent = effective_accent.hex(),
        glass_blur,
        gtk_theme,
        ?icon_theme,
        "theme given to the applications"
    );
}

/// Writes coquille's generated GTK4 / libadwaita CSS into
/// `$XDG_DATA_HOME/coquille/gtk-4.0/coquille.css`. When `activate` is `true`,
/// also ensures `~/.config/gtk-4.0/gtk.css` imports it inside
/// `/* coquille:start */ ... /* coquille:end */` markers (at the top of the
/// file, as CSS requires for `@import`, preserving any user rules below).
/// Its dark block is drawn in the colors of `kind` when it is a dark theme
/// (gold: obsidian and gold), else in those of the dark theme.
pub fn sync_gtk4_theme(
    kind: ThemeKind,
    accent: Option<Color>,
    glass_blur: bool,
    activate: bool,
) -> std::io::Result<PathBuf> {
    let css_path = gtk4_theme_path().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "HOME / XDG_DATA_HOME not set")
    })?;
    let content = render_gtk4_css(Gtk4Options {
        accent,
        translucent: glass_blur,
        dark: if kind.is_dark() {
            kind
        } else {
            ThemeKind::Dark
        },
    });
    write_atomic(&css_path, &content)?;

    if activate {
        let user_css = gtk4_user_css_path().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "HOME / XDG_CONFIG_HOME not set",
            )
        })?;
        activate_import(&user_css, &css_path)?;
    }
    Ok(css_path)
}

/// Lets the sandbox of every Flatpak application read the GTK4 theme, through
/// the user's global overrides. They may stay outside a coquille session: only
/// the import block in `gtk.css` activates the theme. Blocking (`flatpak`);
/// does nothing without Flatpak.
pub fn open_gtk4_theme_to_flatpak() {
    let output = match std::process::Command::new("flatpak")
        .args(["override", "--user", "--show"])
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(%error, "cannot run flatpak");
            return;
        }
    };
    if !output.status.success() {
        tracing::warn!(status = %output.status, "cannot read the Flatpak overrides");
        return;
    }
    let missing = missing_flatpak_grants(&String::from_utf8_lossy(&output.stdout));
    if missing.is_empty() {
        return;
    }
    let status = std::process::Command::new("flatpak")
        .args(["override", "--user"])
        .args(
            missing
                .iter()
                .map(|grant| format!("--filesystem={grant}:ro")),
        )
        .status();
    match status {
        Ok(status) if status.success() => {
            tracing::info!(?missing, "GTK4 theme opened to Flatpak applications");
        }
        Ok(status) => tracing::warn!(%status, "cannot open the GTK4 theme to Flatpak"),
        Err(error) => tracing::warn!(%error, "cannot run flatpak"),
    }
}

/// The grants that `overrides` (a Flatpak keyfile) does not mention. One the
/// user set otherwise, refused (`!path`) or writable, is theirs to keep.
fn missing_flatpak_grants(overrides: &str) -> Vec<&'static str> {
    let mentioned: Vec<&str> = overrides
        .lines()
        .filter_map(|line| line.trim().strip_prefix("filesystems="))
        .flat_map(|paths| paths.split(';'))
        .map(|path| {
            let path = path.trim_start_matches('!');
            path.split_once(':').map_or(path, |(path, _mode)| path)
        })
        .collect();
    FLATPAK_GRANTS
        .into_iter()
        .filter(|grant| !mentioned.contains(grant))
        .collect()
}

/// Removes coquille's marked `@import` block from `~/.config/gtk-4.0/gtk.css`
/// so GNOME or Plasma sessions never inherit coquille's GTK4 stylesheet.
/// Any personal CSS outside the markers is preserved; an emptied file is
/// deleted.
pub fn deactivate_gtk4_theme() -> std::io::Result<()> {
    let Some(user_css) = gtk4_user_css_path() else {
        return Ok(());
    };
    deactivate_import(&user_css)
}

/// Writes the GTK 3 theme of the gold theme, `Coquille-Gold`, over
/// adw-gtk3-dark when it is installed (its colors bear libadwaita's names),
/// else over GTK's own dark Adwaita.
pub fn install_gold_gtk3_theme() -> std::io::Result<()> {
    let directory = data_home()
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "HOME / XDG_DATA_HOME not set")
        })?
        .join("themes")
        .join(GOLD_GTK_THEME);
    let adw_gtk3 = theme_directories("themes", ".themes")
        .into_iter()
        .map(|themes| themes.join("adw-gtk3-dark/gtk-3.0/gtk.css"))
        .find(|css| css.is_file());
    let css = match &adw_gtk3 {
        Some(base) => render_gtk3_css(ThemeKind::Gold, &file_uri(base), true),
        None => render_gtk3_css(ThemeKind::Gold, ADWAITA_DARK_RESOURCE, false),
    };
    write_atomic(&directory.join("gtk-3.0/gtk.css"), &css)?;
    write_atomic(&directory.join("index.theme"), GOLD_INDEX_THEME)
}

const GOLD_INDEX_THEME: &str = "[Desktop Entry]\n\
Type=X-GNOME-Metatheme\n\
Name=Coquille-Gold\n\
Comment=Or métallique, généré par coquille\n\
Encoding=UTF-8\n\
\n\
[X-GNOME-Metatheme]\n\
GtkTheme=Coquille-Gold\n";

/// Outside a coquille session (run by the autostart guard): the gold GTK 3
/// theme would leak into GNOME or Plasma; a dark theme of the user's takes
/// its place. Blocking (`gsettings`).
pub fn forget_gold_gtk_theme() {
    if get_setting("gtk-theme").as_deref() != Some(GOLD_GTK_THEME) {
        return;
    }
    let replacement = gtk_theme_for(None, true, &|name| gtk_installed(name));
    set_setting("gtk-theme", &replacement);
    for version in ["gtk-3.0", "gtk-4.0"] {
        if let Some(path) = config_home().map(|home| home.join(version).join("settings.ini")) {
            let named_gold = std::fs::read_to_string(&path).is_ok_and(|text| names_gold(&text));
            if named_gold
                && let Err(error) =
                    write_settings_ini(&path, &[("gtk-theme-name", replacement.as_str())])
            {
                tracing::warn!(path = %path.display(), %error, "cannot tell GTK the theme");
            }
        }
    }
}

/// Whether a GTK `settings.ini` names the gold theme.
fn names_gold(text: &str) -> bool {
    text.lines().any(|line| {
        line.split_once('=').is_some_and(|(key, value)| {
            key.trim() == "gtk-theme-name" && value.trim() == GOLD_GTK_THEME
        })
    })
}

/// Whether the current environment belongs to a coquille desktop session.
pub fn running_in_coquille() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|value| {
        value
            .split(':')
            .any(|part| part.trim().eq_ignore_ascii_case("coquille"))
    })
}

fn gtk4_theme_path() -> Option<PathBuf> {
    Some(data_home()?.join("coquille/gtk-4.0/coquille.css"))
}

fn gtk4_user_css_path() -> Option<PathBuf> {
    Some(config_home()?.join("gtk-4.0/gtk.css"))
}

fn data_home() -> Option<PathBuf> {
    coquille_config::paths::xdg_data_home()
}

/// Writes `content` unless the file already holds it, through the shared
/// atomic writer (unique sibling temporary, `fsync`, rename).
fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Ok(existing) = std::fs::read_to_string(path)
        && existing == content
    {
        return Ok(());
    }
    coquille_config::write_atomic(path, content.as_bytes(), 0o644, false)
}

fn activate_import(user_css: &Path, target: &Path) -> std::io::Result<()> {
    let existing = match std::fs::read_to_string(user_css) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let updated = with_import_block(&existing, &file_uri(target));
    if updated == existing {
        return Ok(());
    }
    write_atomic(user_css, &updated)
}

fn deactivate_import(user_css: &Path) -> std::io::Result<()> {
    let existing = match std::fs::read_to_string(user_css) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let cleaned = without_import_block(&existing);
    if cleaned == existing {
        return Ok(());
    }
    if cleaned.trim().is_empty() {
        match std::fs::remove_file(user_css) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    } else {
        write_atomic(user_css, &cleaned)
    }
}

fn file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut encoded = String::with_capacity(raw.len() + 16);
    encoded.push_str("file://");
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(char::from(byte));
            }
            other => {
                use std::fmt::Write;
                let _ = write!(encoded, "%{other:02X}");
            }
        }
    }
    encoded
}

/// Inserts or replaces the `coquille:start .. coquille:end` `@import` block at
/// the very top of `text` (CSS requires `@import` to precede regular rules).
fn with_import_block(text: &str, uri: &str) -> String {
    let rest = without_import_block(text);
    let block = format!("{MARKER_START}\n@import url(\"{uri}\");\n{MARKER_END}\n");
    if rest.trim().is_empty() {
        block
    } else {
        let trimmed = rest.trim_start_matches('\n');
        format!("{block}\n{trimmed}")
    }
}

/// Removes any `coquille:start .. coquille:end` block from `text`, keeping all
/// user rules intact.
fn without_import_block(text: &str) -> String {
    let Some(start) = text.find(MARKER_START) else {
        return text.to_owned();
    };
    let after_start = &text[start..];
    let Some(end_rel) = after_start.find(MARKER_END) else {
        return text.to_owned();
    };
    let mut end = start + end_rel + MARKER_END.len();
    if text[end..].starts_with("\r\n") {
        end += 2;
    } else if text[end..].starts_with('\n') {
        end += 1;
    }

    let before = &text[..start];
    let after = &text[end..];
    // Collapse the separator blank line we inserted after the block.
    let after = if before.is_empty() {
        after.trim_start_matches('\n')
    } else {
        after
    };
    let mut combined = String::with_capacity(before.len() + after.len());
    combined.push_str(before);
    combined.push_str(after);
    combined
}

/// The GTK theme for a brightness: the variant of the user's own theme,
/// else adw-gtk3, else Adwaita.
fn gtk_theme_for(current: Option<&str>, dark: bool, installed: &dyn Fn(&str) -> bool) -> String {
    current
        .and_then(|name| variant(name, dark, installed))
        .or_else(|| variant(ADW_GTK3, dark, installed))
        .unwrap_or_else(|| {
            let builtin = |name: &str| name == ADWAITA || name == "Adwaita-dark";
            variant(ADWAITA, dark, &builtin).unwrap_or_else(|| ADWAITA.to_owned())
        })
}

/// The theme of the same family in the wanted brightness, when installed:
/// `Breeze` and `Breeze-Dark`, `Reversal-purple` and `Reversal-purple-dark`.
fn variant(name: &str, dark: bool, installed: &dyn Fn(&str) -> bool) -> Option<String> {
    let base = strip_dark(name);
    let candidates = if dark {
        vec![format!("{base}-dark"), format!("{base}-Dark")]
    } else {
        vec![base.to_owned()]
    };
    candidates
        .into_iter()
        .find(|candidate| installed(candidate))
}

fn strip_dark(name: &str) -> &str {
    let cut = name.len().saturating_sub("-dark".len());
    match name.get(cut..) {
        Some(suffix) if suffix.eq_ignore_ascii_case("-dark") => &name[..cut],
        _ => name,
    }
}

/// A GTK theme with styles for GTK 3, in one of the directories GTK reads.
fn gtk_installed(name: &str) -> bool {
    theme_directories("themes", ".themes")
        .iter()
        .any(|directory| directory.join(name).join("gtk-3.0").is_dir())
}

fn icons_installed(name: &str) -> bool {
    theme_directories("icons", ".icons")
        .iter()
        .any(|directory| directory.join(name).join("index.theme").is_file())
}

fn theme_directories(kind: &str, legacy: &str) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(legacy));
    let data = data_directories().into_iter().map(|data| data.join(kind));
    home.into_iter().chain(data).collect()
}

fn config_home() -> Option<PathBuf> {
    coquille_config::paths::xdg_config_home()
}

fn get_setting(key: &str) -> Option<String> {
    let output = std::process::Command::new("gsettings")
        .args(["get", SCHEMA, key])
        .output()
        .ok()?;
    let answer = String::from_utf8(output.stdout).ok()?;
    let name = answer.trim().trim_matches('\'');
    (output.status.success() && !name.is_empty()).then(|| name.to_owned())
}

fn set_setting(key: &str, value: &str) {
    let status = std::process::Command::new("gsettings")
        .args(["set", SCHEMA, key, value])
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => tracing::warn!(key, value, %status, "cannot change a GNOME setting"),
        Err(error) => tracing::warn!(key, value, %error, "cannot run gsettings"),
    }
}

/// Gives `values` to the `[Settings]` group of a GTK `settings.ini`, which
/// is created if needed; everything else in it stays.
fn write_settings_ini(path: &Path, values: &[(&str, &str)]) -> std::io::Result<()> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let changed = with_settings(&text, values);
    if changed == text {
        return Ok(());
    }
    // Written beside, then moved: an application starting meanwhile reads
    // the old file or the new one, never half of one.
    write_atomic(path, &changed)
}

/// `text` with each key of `values` set in its `[Settings]` group: replaced
/// where it is, added at the end of the group otherwise.
fn with_settings(text: &str, values: &[(&str, &str)]) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let group = lines.iter().position(|line| line.trim() == "[Settings]");
    let start = match group {
        Some(index) => index + 1,
        None => {
            if lines.last().is_some_and(|line| !line.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[Settings]".to_owned());
            lines.len()
        }
    };
    let mut end = lines[start..]
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .map_or(lines.len(), |offset| start + offset);
    for (key, value) in values {
        let line = format!("{key}={value}");
        let found = lines[start..end]
            .iter()
            .position(|existing| existing.split('=').next().map(str::trim) == Some(key));
        match found {
            Some(offset) => lines[start + offset] = line,
            None => {
                // After the last setting, before the blank lines that end
                // the group.
                let mut at = end;
                while at > start && lines[at - 1].trim().is_empty() {
                    at -= 1;
                }
                lines.insert(at, line);
                end += 1;
            }
        }
    }
    let mut changed = lines.join("\n");
    changed.push('\n');
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn among<'a>(names: &'a [&'a str]) -> impl Fn(&str) -> bool + 'a {
        move |name| names.contains(&name)
    }

    #[test]
    fn a_theme_finds_its_other_brightness() {
        let installed = among(&[
            "Breeze",
            "Breeze-Dark",
            "Reversal-purple",
            "Reversal-purple-dark",
        ]);

        assert_eq!(
            variant("Breeze", true, &installed).as_deref(),
            Some("Breeze-Dark")
        );
        assert_eq!(
            variant("Breeze-Dark", false, &installed).as_deref(),
            Some("Breeze")
        );
        assert_eq!(
            variant("Reversal-purple-dark", false, &installed).as_deref(),
            Some("Reversal-purple")
        );
        assert_eq!(
            variant("Reversal-purple", true, &installed).as_deref(),
            Some("Reversal-purple-dark")
        );
        assert_eq!(
            variant("Breeze-Dark", true, &installed).as_deref(),
            Some("Breeze-Dark")
        );
    }

    #[test]
    fn a_theme_in_one_brightness_has_no_variant() {
        let installed = among(&["Adwaita", "deepin-dark"]);

        assert_eq!(variant("Adwaita", true, &installed), None);
        assert_eq!(variant("deepin-dark", false, &installed), None);
    }

    #[test]
    fn the_gtk_theme_falls_back_on_adw_gtk3_then_adwaita() {
        let with_adw = among(&["adw-gtk3", "adw-gtk3-dark", "deepin-dark"]);
        assert_eq!(
            gtk_theme_for(Some("deepin-dark"), false, &with_adw),
            "adw-gtk3"
        );
        assert_eq!(gtk_theme_for(None, true, &with_adw), "adw-gtk3-dark");

        let nothing = among(&[]);
        assert_eq!(
            gtk_theme_for(Some("deepin-dark"), true, &nothing),
            "Adwaita-dark"
        );
        assert_eq!(gtk_theme_for(None, false, &nothing), "Adwaita");
    }

    #[test]
    fn settings_are_replaced_where_they_are() {
        let text = "[Settings]\ngtk-application-prefer-dark-theme=true\ngtk-modules=appmenu\n\
                    gtk-theme-name = deepin-dark\n";

        let changed = with_settings(
            text,
            &[
                ("gtk-application-prefer-dark-theme", "false"),
                ("gtk-theme-name", "adw-gtk3"),
            ],
        );

        assert_eq!(
            changed,
            "[Settings]\ngtk-application-prefer-dark-theme=false\ngtk-modules=appmenu\n\
             gtk-theme-name=adw-gtk3\n"
        );
    }

    #[test]
    fn missing_settings_end_their_group() {
        let text = "[Settings]\ngtk-modules=appmenu\n\n[Other]\ngtk-theme-name=kept\n";

        let changed = with_settings(text, &[("gtk-theme-name", "adw-gtk3")]);

        assert_eq!(
            changed,
            "[Settings]\ngtk-modules=appmenu\ngtk-theme-name=adw-gtk3\n\n[Other]\n\
             gtk-theme-name=kept\n"
        );
    }

    #[test]
    fn a_file_without_the_group_receives_it() {
        assert_eq!(
            with_settings("", &[("gtk-theme-name", "Adwaita")]),
            "[Settings]\ngtk-theme-name=Adwaita\n"
        );
        assert_eq!(
            with_settings("# kept\n", &[("gtk-theme-name", "Adwaita")]),
            "# kept\n\n[Settings]\ngtk-theme-name=Adwaita\n"
        );
    }

    #[test]
    fn a_file_already_right_is_left_as_it_is() {
        let text = "[Settings]\ngtk-theme-name=adw-gtk3\n";

        assert_eq!(with_settings(text, &[("gtk-theme-name", "adw-gtk3")]), text);
    }

    #[test]
    fn gtk4_import_block_is_prepended_and_removed_cleanly() {
        let uri = "file:///home/jimmy/.local/share/coquille/gtk-4.0/coquille.css";
        let fresh = with_import_block("", uri);
        assert_eq!(
            fresh,
            "/* coquille:start */\n@import url(\"file:///home/jimmy/.local/share/coquille/gtk-4.0/coquille.css\");\n/* coquille:end */\n"
        );
        assert_eq!(without_import_block(&fresh), "");

        let user_css = "/* my rule */\nwindow { color: red; }\n";
        let combined = with_import_block(user_css, uri);
        assert!(combined.starts_with("/* coquille:start */\n"));
        assert!(combined.ends_with(user_css));
        // Idempotent when called twice.
        assert_eq!(with_import_block(&combined, uri), combined);
        // Removing restores exact user content.
        assert_eq!(without_import_block(&combined), user_css);
    }

    #[test]
    fn the_gold_theme_is_found_in_settings_ini() {
        assert!(names_gold("[Settings]\ngtk-theme-name = Coquille-Gold\n"));
        assert!(names_gold("[Settings]\ngtk-theme-name=Coquille-Gold"));
        assert!(!names_gold("[Settings]\ngtk-theme-name=adw-gtk3-dark\n"));
    }

    #[test]
    fn flatpak_grants_are_asked_once_and_respect_the_user() {
        assert_eq!(missing_flatpak_grants(""), FLATPAK_GRANTS);
        assert_eq!(
            missing_flatpak_grants("[Context]\nfilesystems=xdg-config/gtk-4.0:ro;~/Games;\n"),
            ["xdg-data/coquille/gtk-4.0"]
        );
        assert!(
            missing_flatpak_grants(
                "[Context]\nfilesystems=!xdg-config/gtk-4.0;xdg-data/coquille/gtk-4.0:ro;\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn file_uri_encodes_spaces() {
        assert_eq!(
            file_uri(Path::new("/home/my user/coquille.css")),
            "file:///home/my%20user/coquille.css"
        );
    }
}
