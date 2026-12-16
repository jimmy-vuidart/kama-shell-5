//! Default applications discovery and `~/.config/mimeapps.list` management.
//!
//! Pure FreeDesktop implementation (no GTK/GLib/KDE dependency): scans XDG
//! `.desktop` directories, matches declared `MimeType`s against desktop
//! categories, disambiguates duplicate names (such as `coquille-files` and
//! `org.gnome.Nautilus` both titled « Fichiers »), and updates
//! `[Default Applications]` in `~/.config/mimeapps.list` in place.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::model::Choice;

/// A user-facing default application category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DefaultCategory {
    Files,
    Browser,
    Mail,
    TextEditor,
    Images,
    Video,
    Audio,
    Pdf,
    Archives,
}

impl DefaultCategory {
    pub const DESKTOP: [Self; 3] = [Self::Files, Self::Browser, Self::Mail];

    pub const MEDIA: [Self; 6] = [
        Self::TextEditor,
        Self::Images,
        Self::Video,
        Self::Audio,
        Self::Pdf,
        Self::Archives,
    ];

    pub const ALL: [Self; 9] = [
        Self::Files,
        Self::Browser,
        Self::Mail,
        Self::TextEditor,
        Self::Images,
        Self::Video,
        Self::Audio,
        Self::Pdf,
        Self::Archives,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Files => "Gestionnaire de fichiers",
            Self::Browser => "Navigateur web",
            Self::Mail => "Messagerie",
            Self::TextEditor => "Éditeur de texte",
            Self::Images => "Visionneuse d'images",
            Self::Video => "Lecteur vidéo",
            Self::Audio => "Lecteur audio",
            Self::Pdf => "Lecteur PDF",
            Self::Archives => "Gestionnaire d'archives",
        }
    }

    pub const fn detail(self) -> &'static str {
        match self {
            Self::Files => "Ouvre les dossiers depuis les applications et le navigateur.",
            Self::Browser => "Ouvre les liens HTTP/HTTPS et les pages HTML.",
            Self::Mail => "Ouvre les liens d'adresses e-mail (mailto:).",
            Self::TextEditor => "Fichiers texte brut, notes et journaux.",
            Self::Images => "PNG, JPEG, WebP, GIF et SVG.",
            Self::Video => "MP4, MKV, WebM et MOV.",
            Self::Audio => "MP3, FLAC, OGG et WAV.",
            Self::Pdf => "Documents PDF.",
            Self::Archives => "ZIP, TAR, ZST et 7Z.",
        }
    }

    /// MIME types updated together when the user picks an app for this category.
    pub const fn mimes(self) -> &'static [&'static str] {
        match self {
            Self::Files => &["inode/directory"],
            Self::Browser => &[
                "x-scheme-handler/http",
                "x-scheme-handler/https",
                "text/html",
                "application/xhtml+xml",
            ],
            Self::Mail => &["x-scheme-handler/mailto"],
            Self::TextEditor => &["text/plain"],
            Self::Images => &[
                "image/png",
                "image/jpeg",
                "image/webp",
                "image/gif",
                "image/svg+xml",
            ],
            Self::Video => &[
                "video/mp4",
                "video/x-matroska",
                "video/webm",
                "video/quicktime",
            ],
            Self::Audio => &[
                "audio/mpeg",
                "audio/flac",
                "audio/ogg",
                "audio/wav",
                "audio/x-wav",
            ],
            Self::Pdf => &["application/pdf"],
            Self::Archives => &[
                "application/zip",
                "application/x-tar",
                "application/x-compressed-tar",
                "application/x-zstd-compressed-tar",
                "application/x-7z-compressed",
            ],
        }
    }
}

/// A desktop application capable of handling one or more MIME types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopApp {
    /// Desktop entry file name (e.g. `coquille-files.desktop`).
    pub id: String,
    /// Localized display name (`Name[fr]` or `Name`).
    pub name: String,
    pub mimes: Vec<String>,
    pub no_display: bool,
}

/// Snapshot of installed apps per category and current defaults.
#[derive(Debug, Clone, Default)]
pub struct DefaultApps {
    pub mimeapps_path: PathBuf,
    /// Current desktop ID for each category (e.g. `coquille-files.desktop`).
    pub current: HashMap<DefaultCategory, String>,
    /// Candidate choices for each category.
    pub candidates: HashMap<DefaultCategory, Vec<Choice>>,
}

impl DefaultApps {
    /// Loads desktop entries and current defaults from `~/.config/mimeapps.list`.
    pub fn load() -> Self {
        let mimeapps_path = default_mimeapps_path();
        let apps = scan_desktop_apps(&desktop_dirs());
        let file_text = std::fs::read_to_string(&mimeapps_path).unwrap_or_default();
        let defaults_map = parse_mimeapps_defaults(&file_text);

        let mut current = HashMap::new();
        for cat in DefaultCategory::ALL {
            let cur = uniform_default(cat.mimes(), |mime| {
                defaults_map
                    .get(mime)
                    .cloned()
                    .or_else(|| query_xdg_mime_default(mime))
            });
            if let Some(id) = cur {
                current.insert(cat, id);
            }
        }

        let candidates = build_category_choices(&apps, &current);
        Self {
            mimeapps_path,
            current,
            candidates,
        }
    }

    /// Choices list for `category`.
    pub fn choices(&self, category: DefaultCategory) -> Vec<Choice> {
        self.candidates.get(&category).cloned().unwrap_or_default()
    }

    /// Currently selected `Choice` for `category`, if any.
    pub fn selected(&self, category: DefaultCategory) -> Option<Choice> {
        let id = self.current.get(&category)?;
        let list = self.candidates.get(&category)?;
        list.iter()
            .find(|c| c.value.as_deref() == Some(id.as_str()))
            .cloned()
    }

    /// Persists `desktop_id` as default for every MIME of `category` in
    /// `~/.config/mimeapps.list` and updates in-memory state.
    pub fn set(&mut self, category: DefaultCategory, desktop_id: &str) -> Result<(), String> {
        let existing = std::fs::read_to_string(&self.mimeapps_path).unwrap_or_default();
        let updated = update_mimeapps(&existing, category.mimes(), desktop_id);
        if let Some(parent) = self.mimeapps_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.mimeapps_path, updated).map_err(|e| e.to_string())?;
        self.current.insert(category, desktop_id.to_owned());
        Ok(())
    }
}

/// The application that opens every MIME type of a category, or `None` when
/// they disagree (e.g. PNG in an image viewer but JPEG in a browser): showing
/// the first type's app would claim a default that only half applies.
pub fn uniform_default(
    mimes: &[&str],
    mut lookup: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    let mut ids = mimes.iter().map(|mime| lookup(mime));
    let first = ids.next()??;
    ids.all(|id| id.as_deref() == Some(first.as_str()))
        .then_some(first)
}

/// Default path of the user's `mimeapps.list` (`~/.config/mimeapps.list`).
pub fn default_mimeapps_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("mimeapps.list")
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(data_home).join("applications"));
    } else if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        dirs.push(h.join(".local/share/applications"));
        dirs.push(h.join(".local/share/flatpak/exports/share/applications"));
    }
    dirs.push(PathBuf::from("/usr/local/share/applications"));
    dirs.push(PathBuf::from("/usr/share/applications"));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs
}

fn scan_desktop_apps(dirs: &[PathBuf]) -> Vec<DesktopApp> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for item in entries.flatten() {
            let path = item.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Ok(content) = std::fs::read_to_string(&path)
                && let Some(app) = parse_desktop_entry(&id, &content)
            {
                apps.push(app);
            }
        }
    }
    apps
}

/// Parses a single `.desktop` file's `[Desktop Entry]` section.
pub fn parse_desktop_entry(id: &str, content: &str) -> Option<DesktopApp> {
    let mut in_entry = false;
    let mut is_app = false;
    let mut hidden = false;
    let mut no_display = false;
    let mut name: Option<String> = None;
    let mut name_fr: Option<String> = None;
    let mut mimes = Vec::new();

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => is_app = val == "Application",
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Name" => name = Some(val.to_owned()),
            "Name[fr]" | "Name[fr_FR]" => name_fr = Some(val.to_owned()),
            "MimeType" => {
                for m in val.split(';').map(str::trim).filter(|m| !m.is_empty()) {
                    mimes.push(m.to_ascii_lowercase());
                }
            }
            _ => {}
        }
    }

    if !is_app || hidden {
        return None;
    }
    let display = name_fr.or(name)?;
    Some(DesktopApp {
        id: id.to_owned(),
        name: display,
        mimes,
        no_display,
    })
}

/// Builds disambiguated `Choice` lists for every category.
pub fn build_category_choices(
    apps: &[DesktopApp],
    current: &HashMap<DefaultCategory, String>,
) -> HashMap<DefaultCategory, Vec<Choice>> {
    let by_id: HashMap<&str, &DesktopApp> = apps.iter().map(|a| (a.id.as_str(), a)).collect();
    let mut result = HashMap::new();

    for cat in DefaultCategory::ALL {
        let cur_id = current.get(&cat).map(String::as_str);
        let mut matched: Vec<(&str, &str)> = apps
            .iter()
            .filter(|app| {
                let is_cur = cur_id == Some(app.id.as_str());
                if app.no_display && !is_cur {
                    return false;
                }
                if is_cur {
                    return true;
                }
                cat.mimes()
                    .iter()
                    .any(|m| app.mimes.iter().any(|am| am == m))
            })
            .map(|app| (app.id.as_str(), app.name.as_str()))
            .collect();

        // Keep an unknown configured desktop ID visible so the user sees what is set.
        if let Some(id) = cur_id
            && !matched.iter().any(|(mid, _)| *mid == id)
        {
            let fallback_name = by_id
                .get(id)
                .map(|a| a.name.as_str())
                .unwrap_or_else(|| id.strip_suffix(".desktop").unwrap_or(id));
            matched.push((id, fallback_name));
        }

        // Count duplicate display names (e.g. two apps named "Fichiers").
        let mut name_counts: HashMap<String, usize> = HashMap::new();
        for (_, name) in &matched {
            *name_counts.entry(name.to_lowercase()).or_default() += 1;
        }

        let mut choices: Vec<Choice> = matched
            .into_iter()
            .map(|(id, name)| {
                let label = if name_counts.get(&name.to_lowercase()).copied().unwrap_or(0) > 1 {
                    format!("{name} ({})", short_app_tag(id))
                } else {
                    name.to_owned()
                };
                Choice::new(id, label)
            })
            .collect();

        choices.sort_by_key(|c| c.label.to_lowercase());
        result.insert(cat, choices);
    }

    result
}

/// Short readable tag used when two desktop entries share the same `Name`.
fn short_app_tag(desktop_id: &str) -> &str {
    let stem = desktop_id.strip_suffix(".desktop").unwrap_or(desktop_id);
    if stem.starts_with("coquille-") {
        return "coquille";
    }
    stem.rsplit('.').next().unwrap_or(stem)
}

/// Parses the `[Default Applications]` section of `mimeapps.list`.
pub fn parse_mimeapps_defaults(content: &str) -> BTreeMap<String, String> {
    let mut in_defaults = false;
    let mut map = BTreeMap::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_defaults = line == "[Default Applications]";
            continue;
        }
        if !in_defaults {
            continue;
        }
        if let Some((mime, rhs)) = line.split_once('=')
            && let Some(first) = rhs.split(';').map(str::trim).find(|s| !s.is_empty())
        {
            map.insert(mime.trim().to_ascii_lowercase(), first.to_owned());
        }
    }
    map
}

/// Updates `[Default Applications]` in `content` for every MIME in `mimes`,
/// preserving all unrelated entries, comments, and other sections.
pub fn update_mimeapps(content: &str, mimes: &[&str], desktop_id: &str) -> String {
    let target_set: HashSet<&str> = mimes.iter().copied().collect();
    let mut written: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let mut in_defaults = false;
    let mut saw_defaults_section = false;

    for raw in content.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with('[') {
            if in_defaults {
                // Flush any missing MIME keys at the end of [Default Applications].
                for mime in mimes {
                    if !written.contains(*mime) {
                        out.push(format!("{mime}={desktop_id}"));
                        written.insert((*mime).to_owned());
                    }
                }
            }
            in_defaults = trimmed == "[Default Applications]";
            if in_defaults {
                saw_defaults_section = true;
            }
            out.push(raw.to_owned());
            continue;
        }

        if in_defaults
            && !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && let Some((key, _)) = trimmed.split_once('=')
        {
            let k = key.trim();
            if target_set.contains(k) {
                if written.insert(k.to_owned()) {
                    out.push(format!("{k}={desktop_id}"));
                }
                continue;
            }
        }
        out.push(raw.to_owned());
    }

    if in_defaults {
        for mime in mimes {
            if !written.contains(*mime) {
                out.push(format!("{mime}={desktop_id}"));
                written.insert((*mime).to_owned());
            }
        }
    } else if !saw_defaults_section {
        if !out.is_empty() && !out.last().is_some_and(String::is_empty) {
            out.push(String::new());
        }
        out.push("[Default Applications]".to_owned());
        for mime in mimes {
            out.push(format!("{mime}={desktop_id}"));
        }
    }

    let mut joined = out.join("\n");
    if !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn query_xdg_mime_default(mime: &str) -> Option<String> {
    let out = Command::new("xdg-mime")
        .args(["query", "default", mime])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!val.is_empty()).then_some(val)
}

/// Shortens `path` with `~/` for display in the page footer.
pub fn short_mimeapps_path(path: &Path) -> String {
    crate::model::short_path(path, std::env::var_os("HOME").as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_default_requires_every_mime_to_agree() {
        let mimes = ["image/png", "image/jpeg"];
        let mixed = |m: &str| {
            Some(
                if m == "image/png" {
                    "loupe.desktop"
                } else {
                    "opera.desktop"
                }
                .to_owned(),
            )
        };
        assert_eq!(uniform_default(&mimes, mixed), None);
        let same = |_: &str| Some("loupe.desktop".to_owned());
        assert_eq!(
            uniform_default(&mimes, same).as_deref(),
            Some("loupe.desktop")
        );
        let missing = |m: &str| (m == "image/png").then(|| "loupe.desktop".to_owned());
        assert_eq!(uniform_default(&mimes, missing), None);
    }

    #[test]
    fn disambiguates_duplicate_app_names_such_as_files() {
        let apps = vec![
            parse_desktop_entry(
                "coquille-files.desktop",
                "[Desktop Entry]\nType=Application\nName=Fichiers\nMimeType=inode/directory;\n",
            )
            .unwrap(),
            parse_desktop_entry(
                "org.gnome.Nautilus.desktop",
                "[Desktop Entry]\nType=Application\nName=Files\nName[fr]=Fichiers\nMimeType=inode/directory;\n",
            )
            .unwrap(),
            parse_desktop_entry(
                "org.kde.dolphin.desktop",
                "[Desktop Entry]\nType=Application\nName=Dolphin\nMimeType=inode/directory;\n",
            )
            .unwrap(),
        ];
        let current = HashMap::from([(
            DefaultCategory::Files,
            "org.gnome.Nautilus.desktop".to_owned(),
        )]);
        let map = build_category_choices(&apps, &current);
        let labels: Vec<&str> = map[&DefaultCategory::Files]
            .iter()
            .map(|c| c.label.as_str())
            .collect();
        assert_eq!(
            labels,
            vec!["Dolphin", "Fichiers (coquille)", "Fichiers (Nautilus)"]
        );
    }

    #[test]
    fn update_mimeapps_preserves_other_sections_and_replaces_existing_keys() {
        let before = "\
[Default Applications]
x-scheme-handler/http=firefox.desktop
inode/directory=org.gnome.Nautilus.desktop

[Added Associations]
text/plain=org.gnome.TextEditor.desktop;
";
        let after = update_mimeapps(
            before,
            DefaultCategory::Files.mimes(),
            "coquille-files.desktop",
        );
        let parsed = parse_mimeapps_defaults(&after);
        assert_eq!(
            parsed.get("inode/directory").map(String::as_str),
            Some("coquille-files.desktop")
        );
        assert_eq!(
            parsed.get("x-scheme-handler/http").map(String::as_str),
            Some("firefox.desktop")
        );
        assert!(after.contains("[Added Associations]\ntext/plain=org.gnome.TextEditor.desktop;"));
    }

    #[test]
    fn update_mimeapps_creates_section_when_empty() {
        let after = update_mimeapps("", DefaultCategory::Files.mimes(), "coquille-files.desktop");
        assert_eq!(
            after,
            "[Default Applications]\ninode/directory=coquille-files.desktop\n"
        );
    }
}
