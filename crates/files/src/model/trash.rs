//! FreeDesktop Trash specification (`.trashinfo` parsing and generation).

use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};

/// Parsed metadata from a `Trash/info/<id>.trashinfo` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashInfo {
    pub original_path: PathBuf,
    pub deletion_date: Option<DateTime<Local>>,
}

/// Characters percent-encoded in `.trashinfo` `Path=` values (keep `/` intact).
const TRASH_PATH_SET: &AsciiSet = &CONTROLS.add(b' ').add(b'%').add(b'#').add(b'?').add(b'+');

/// Parses the contents of a `.trashinfo` file.
pub fn parse_trashinfo(content: &str) -> Option<TrashInfo> {
    let mut in_section = false;
    let mut path_raw = None;
    let mut date_raw = None;

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_section = line == "[Trash Info]";
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(p) = line.strip_prefix("Path=") {
            path_raw = Some(p.trim());
        } else if let Some(d) = line.strip_prefix("DeletionDate=") {
            date_raw = Some(d.trim());
        }
    }

    let decoded = percent_decode_str(path_raw?).decode_utf8_lossy();
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    let original_path = PathBuf::from(decoded.as_ref());
    if !original_path.is_absolute()
        || original_path == Path::new("/")
        || original_path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    let deletion_date = date_raw
        .and_then(|s| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").ok())
        .and_then(|ndt| Local.from_local_datetime(&ndt).earliest());

    Some(TrashInfo {
        original_path,
        deletion_date,
    })
}

/// Formats a `.trashinfo` file according to the FreeDesktop Trash specification.
pub fn format_trashinfo(original_path: &Path, deleted_at: DateTime<Local>) -> String {
    let raw = original_path.to_string_lossy();
    let encoded = utf8_percent_encode(&raw, TRASH_PATH_SET);
    let date = deleted_at.format("%Y-%m-%dT%H:%M:%S");
    format!("[Trash Info]\nPath={encoded}\nDeletionDate={date}\n")
}

/// Picks a non-colliding filename stem in `existing_names` (e.g. `notes.md` -> `notes.md.2`).
pub fn unique_trash_stem<F>(base_name: &str, mut exists: F) -> String
where
    F: FnMut(&str) -> bool,
{
    if !exists(base_name) {
        return base_name.to_owned();
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base_name}.{n}");
        if !exists(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trashinfo_roundtrips_paths_with_spaces_and_accents() {
        let orig = PathBuf::from("/home/jimmy/Téléchargements/ma maquette.png");
        let now = Local::now();
        let text = format_trashinfo(&orig, now);
        assert!(text.starts_with("[Trash Info]\nPath="));

        let parsed = parse_trashinfo(&text).expect("valid trashinfo");
        assert_eq!(parsed.original_path, orig);
        assert!(parsed.deletion_date.is_some());
    }

    #[test]
    fn trashinfo_rejects_unsafe_paths() {
        for bad in [
            "",
            "relative/file",
            "/",
            "/home/jimmy/../etc/passwd",
            "/home/jimmy/file%00.txt",
        ] {
            let content = format!("[Trash Info]\nPath={bad}\n");
            assert_eq!(
                parse_trashinfo(&content),
                None,
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn unique_trash_stem_avoids_collisions() {
        let taken = ["notes.md", "notes.md.2"];
        let stem = unique_trash_stem("notes.md", |cand| taken.contains(&cand));
        assert_eq!(stem, "notes.md.3");
    }
}
