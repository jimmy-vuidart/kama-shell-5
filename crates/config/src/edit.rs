//! Changing one setting of the file without touching the rest of it.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use toml_edit::{DocumentMut, Item, Key, Table, Value};

/// Where the configuration is, unless a path is given.
pub fn default_path() -> Option<PathBuf> {
    crate::paths::config_file()
}

/// The file with another value for a setting. `path` names it from the top:
/// `["theme"]`, `["game", "vrr"]`, `["dock", "screens", "left"]`. A section
/// the file does not have is added at its end.
///
/// A setting the file only suggests, in a comment (`# vrr = true`), is
/// switched on where it stands, under its explanation.
///
/// `None` when the file is not valid TOML: it is then left alone.
pub fn with_value(text: &str, path: &[&str], new: Value) -> Option<String> {
    let mut document = text.parse::<DocumentMut>().ok()?;
    let (key, sections) = path.split_last()?;
    let suggested = !has(&document, path);
    let mut table = document.as_table_mut();
    for section in sections {
        let inside = table.entry(section).or_insert_with(|| {
            // Without a line of its own while it only holds other sections.
            let mut section = Table::new();
            section.set_implicit(true);
            Item::Table(section)
        });
        table = inside.as_table_mut()?;
    }
    set(table, key, new.clone());
    let changed = document.to_string();
    if suggested {
        let tidier = switched_on(text, path, &new);
        if let Some(tidier) = tidier.filter(|tidier| means_the_same(tidier, &changed)) {
            return Some(tidier);
        }
    }
    Some(changed)
}

/// The file without a setting, which then takes its default value. `None`
/// when the file is not valid TOML.
pub fn without(text: &str, path: &[&str]) -> Option<String> {
    let mut document = text.parse::<DocumentMut>().ok()?;
    let (key, sections) = path.split_last()?;
    let mut table = Some(document.as_table_mut());
    for section in sections {
        table = table
            .and_then(|table| table.get_mut(section))
            .and_then(Item::as_table_mut);
    }
    match table.and_then(|table| table.remove(key)) {
        Some(_) => Some(document.to_string()),
        None => Some(text.to_owned()),
    }
}

fn has(document: &DocumentMut, path: &[&str]) -> bool {
    let mut item = Some(document.as_item());
    for name in path {
        item = item.and_then(|item| item.get(name));
    }
    item.is_some()
}

/// Gives a setting another value. The comments written above it and at the
/// end of its line stay where they are.
fn set(table: &mut Table, key: &str, mut new: Value) {
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            *new.decor_mut() = old.decor().clone();
            *old = new;
        }
        None => {
            table.insert(key, Item::Value(new));
        }
    }
}

/// The name of the section a line opens, when it is the title of one.
fn title(line: &str) -> Option<&str> {
    let name = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    (!name.is_empty() && name.chars().all(plain)).then_some(name)
}

/// What a comment suggests, without its `#`.
fn suggestion(line: &str) -> Option<&str> {
    let comment = line.trim_start().strip_prefix('#')?;
    Some(comment.strip_prefix(' ').unwrap_or(comment))
}

/// The file with the suggestion of a setting (`# name = value`, under its
/// section, itself suggested or not) turned into the setting. `None` when
/// the file suggests nothing of the kind.
fn switched_on(text: &str, path: &[&str], new: &Value) -> Option<String> {
    let (key, sections) = path.split_last()?;
    let wanted = sections.join(".");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    // The section each line is in, and the line of its title when that
    // title is only suggested.
    let mut section = String::new();
    let mut suggested_title = None;
    let mut found = None;
    for (index, line) in lines.iter().enumerate() {
        if let Some(name) = title(line) {
            section = name.to_owned();
            suggested_title = None;
        } else if let Some(name) = suggestion(line).and_then(title) {
            section = name.to_owned();
            suggested_title = Some(index);
        } else if section == wanted {
            let named = suggestion(line)
                .and_then(|setting| setting.strip_prefix(key))
                .is_some_and(|rest| rest.trim_start().starts_with('='));
            if named {
                found = Some((index, suggested_title));
                break;
            }
        }
    }
    let (index, suggested_title) = found?;
    let formatted_key = Key::new(*key);
    lines[index] = format!("{formatted_key} = {}", new.to_string().trim());
    if let Some(index) = suggested_title {
        lines[index] = suggestion(&lines[index])?.to_owned();
    }
    let mut changed = lines.join("\n");
    if text.ends_with('\n') {
        changed.push('\n');
    }
    Some(changed)
}

/// Whether two files say the same thing, whatever their comments and the
/// order of their lines.
fn means_the_same(one: &str, other: &str) -> bool {
    let meaning = |text: &str| {
        let document = text.parse::<DocumentMut>().ok()?;
        let mut settings = Vec::new();
        let mut path = Vec::new();
        flatten(document.as_item(), &mut path, &mut settings);
        settings.sort();
        Some(settings)
    };
    let (one, other) = (meaning(one), meaning(other));
    one.is_some() && one == other
}

/// Every setting under `item`, with its path segments and its value as written.
fn flatten(item: &Item, path: &mut Vec<String>, settings: &mut Vec<(Vec<String>, String)>) {
    match item {
        Item::Table(table) => {
            for (key, inside) in table.iter() {
                path.push(key.to_owned());
                flatten(inside, path, settings);
                path.pop();
            }
        }
        Item::ArrayOfTables(tables) => {
            for (index, table) in tables.iter().enumerate() {
                path.push(format!("#{index}"));
                for (key, inside) in table.iter() {
                    path.push(key.to_owned());
                    flatten(inside, path, settings);
                    path.pop();
                }
                path.pop();
            }
        }
        Item::Value(value) => {
            let mut value = value.clone();
            value.decor_mut().clear();
            settings.push((path.clone(), value.to_string()));
        }
        Item::None => {}
    }
}

/// Counter keeping sibling temporary file names unique across concurrent writes.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Resolves a symlink target when `follow_symlink` is true (including a broken
/// symlink), so dotfiles linked from another directory stay linked.
fn resolve_target(path: &Path, follow_symlink: bool) -> io::Result<PathBuf> {
    if !follow_symlink {
        return Ok(path.to_path_buf());
    }
    let mut current = path.to_path_buf();
    for _ in 0..16 {
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let link = std::fs::read_link(&current)?;
                current = if link.is_absolute() {
                    link
                } else {
                    current.parent().unwrap_or_else(|| Path::new("")).join(link)
                };
            }
            Ok(_) => return Ok(current),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(current),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "too many levels of symbolic links",
    ))
}

/// Creates a parent directory when `path` is not a bare file name.
fn ensure_parent(path: &Path) -> io::Result<&Path> {
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if parent != Path::new(".") {
        std::fs::create_dir_all(parent)?;
    }
    Ok(parent)
}

/// Opens and exclusively locks a sibling `.lock` file next to `target`.
fn lock_sibling(target: &Path, mode: u32) -> io::Result<File> {
    ensure_parent(target)?;
    let mut lock_name = target.as_os_str().to_owned();
    lock_name.push(".lock");
    let lock_path = PathBuf::from(lock_name);
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let file = options.open(&lock_path)?;
    file.lock()?;
    Ok(file)
}

/// Atomically writes `bytes` to `path` via a unique sibling temporary file,
/// applying Unix permissions `mode` before renaming and syncing file contents
/// and the parent directory.
pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32, follow_symlink: bool) -> io::Result<()> {
    let target = resolve_target(path, follow_symlink)?;
    let parent = ensure_parent(&target)?;
    let base_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let pid = std::process::id();

    let (temporary, mut file) = loop {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{base_name}.{pid}.{seq}.tmp"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(mode);
        }
        match options.open(&candidate) {
            Ok(file) => break (candidate, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };

    let write_result = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Apply explicitly so the process umask never widens or alters `mode`.
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&temporary, &target) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Rewrites the file through `change`, which gets its text and returns the
/// new one. A file that cannot be read or is not valid TOML is not touched.
pub fn update(path: &Path, change: impl Fn(&str) -> Option<String>) -> io::Result<()> {
    let target = resolve_target(path, true)?;
    let _guard = lock_sibling(&target, 0o600)?;
    let text = match std::fs::read_to_string(&target) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let Some(changed) = change(&text) else {
        return Err(io::Error::other("the configuration is not valid TOML"));
    };
    if changed == text {
        return Ok(());
    }
    write_atomic(&target, changed.as_bytes(), 0o600, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r##"# Ma configuration.
theme = "dark"          # sombre le soir

[outputs]
left = "HDMI-A-1"

[game]
# Affichage direct.
# direct_scanout = true

# Fréquence variable.
# vrr = true

[dock]
# Mes applis de tous les jours.
favorites = ["firefox", "discord"]
"##;

    fn value_of(text: &str, path: &[&str]) -> Option<String> {
        let document = text.parse::<DocumentMut>().ok()?;
        let mut item = Some(document.as_item());
        for name in path {
            item = item.and_then(|item| item.get(name));
        }
        let mut value = item?.as_value()?.clone();
        value.decor_mut().clear();
        Some(value.to_string())
    }

    #[test]
    fn a_value_is_replaced_where_it_stands_with_its_comment() {
        let changed = with_value(FILE, &["theme"], Value::from("light")).unwrap();

        assert!(
            changed.starts_with("# Ma configuration.\ntheme = \"light\"          # sombre le soir")
        );
        assert_eq!(changed.replace("light", "dark"), FILE);
    }

    #[test]
    fn a_setting_is_added_to_its_section() {
        let changed = with_value(FILE, &["outputs", "center"], Value::from("DP-2")).unwrap();

        assert_eq!(
            value_of(&changed, &["outputs", "center"]).unwrap(),
            "\"DP-2\""
        );
        assert_eq!(
            value_of(&changed, &["outputs", "left"]).unwrap(),
            "\"HDMI-A-1\""
        );
        assert!(changed.contains("# Mes applis de tous les jours."));
    }

    #[test]
    fn a_general_setting_is_added_before_the_sections() {
        let changed = with_value(
            "[outputs]\nleft = \"DP-1\"\n",
            &["accent"],
            "#ff8800".into(),
        );

        // Written after a section, it would belong to it.
        let changed = changed.unwrap();
        assert!(changed.find("accent").unwrap() < changed.find("[outputs]").unwrap());
        assert_eq!(value_of(&changed, &["accent"]).unwrap(), "\"#ff8800\"");
    }

    #[test]
    fn a_missing_section_is_added() {
        let changed = with_value("theme = \"dark\"\n", &["game", "vrr"], false.into()).unwrap();

        assert_eq!(changed, "theme = \"dark\"\n\n[game]\nvrr = false\n");
    }

    #[test]
    fn a_section_inside_another_gets_one_title() {
        let path = ["dock", "screens", "right"];

        let alone = with_value("", &path, "right".into()).unwrap();
        let beside = with_value(FILE, &path, "right".into()).unwrap();

        assert_eq!(alone, "[dock.screens]\nright = \"right\"\n");
        assert_eq!(value_of(&beside, &path).unwrap(), "\"right\"");
        assert_eq!(beside.matches("[dock]").count(), 1);
        assert!(beside.contains("favorites = [\"firefox\", \"discord\"]"));
    }

    #[test]
    fn a_suggested_setting_is_switched_on_under_its_explanation() {
        let changed = with_value(FILE, &["game", "direct_scanout"], false.into()).unwrap();

        assert!(changed.contains("# Affichage direct.\ndirect_scanout = false\n"));
        assert!(changed.contains("# vrr = true"));
        assert!(!changed.contains("# direct_scanout"));
    }

    #[test]
    fn a_suggestion_of_another_section_is_left_alone() {
        let file = "# vrr = true\n\n[game]\n# Rien ici.\n";

        let changed = with_value(file, &["game", "vrr"], false.into()).unwrap();

        assert!(changed.starts_with("# vrr = true\n"));
        assert_eq!(value_of(&changed, &["game", "vrr"]).unwrap(), "false");
        assert_eq!(value_of(&changed, &["vrr"]), None);
    }

    #[test]
    fn a_suggested_section_is_switched_on_with_its_setting() {
        let file = "# Disposition du clavier.\n# [keyboard]\n# layout = \"fr\"\n# variant = \"\"\n\n[game]\n";

        let changed = with_value(file, &["keyboard", "layout"], "de".into()).unwrap();

        assert_eq!(
            changed,
            "# Disposition du clavier.\n[keyboard]\nlayout = \"de\"\n# variant = \"\"\n\n[game]\n"
        );
    }

    #[test]
    fn a_suggested_section_that_would_swallow_settings_stays_a_comment() {
        // Switching the title on would move `left` into `[keyboard]`.
        let file = "[outputs]\n# [keyboard]\n# layout = \"fr\"\nleft = \"DP-1\"\n";

        let changed = with_value(file, &["keyboard", "layout"], "de".into()).unwrap();

        assert_eq!(
            value_of(&changed, &["outputs", "left"]).unwrap(),
            "\"DP-1\""
        );
        assert_eq!(
            value_of(&changed, &["keyboard", "layout"]).unwrap(),
            "\"de\""
        );
        assert!(changed.contains("# [keyboard]"));
    }

    #[test]
    fn a_setting_that_is_set_is_not_looked_for_among_the_comments() {
        let file = "# theme = \"light\"\ntheme = \"dark\"\n";

        let changed = with_value(file, &["theme"], "light".into()).unwrap();

        assert_eq!(changed, "# theme = \"light\"\ntheme = \"light\"\n");
    }

    #[test]
    fn a_setting_is_removed_and_the_rest_stays() {
        let changed = without(FILE, &["outputs", "left"]).unwrap();

        assert_eq!(value_of(&changed, &["outputs", "left"]), None);
        assert_eq!(value_of(&changed, &["theme"]).unwrap(), "\"dark\"");
        assert_eq!(without(FILE, &["accent"]).unwrap(), FILE);
        assert_eq!(without(FILE, &["keyboard", "layout"]).unwrap(), FILE);
    }

    #[test]
    fn a_broken_file_is_never_rewritten() {
        assert_eq!(
            with_value("theme = \n[dock", &["theme"], "dark".into()),
            None
        );
        assert_eq!(without("= 3", &["theme"]), None);
    }

    #[test]
    fn the_file_is_written_whole_or_not_at_all() {
        let directory =
            std::env::temp_dir().join(format!("coquille-config-{}", std::process::id()));
        let path = directory.join("nested/config.toml");

        update(&path, |text| with_value(text, &["theme"], "dark".into())).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "theme = \"dark\"\n"
        );

        std::fs::write(&path, "theme = \n").unwrap();
        assert!(update(&path, |text| with_value(text, &["theme"], "light".into())).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theme = \n");

        // Invalid UTF-8 (a non-NotFound read error) is never treated as empty.
        let raw = [0xff_u8, 0xfe, b'\n'];
        std::fs::write(&path, raw).unwrap();
        assert!(update(&path, |text| with_value(text, &["theme"], "light".into())).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), raw);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&path, "theme = \"dark\"\n").unwrap();
            let link = directory.join("linked.toml");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            update(&link, |text| with_value(text, &["theme"], "gold".into())).unwrap();
            assert!(
                std::fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                "theme = \"gold\"\n"
            );
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = std::fs::remove_dir_all(directory);
    }
}
