//! File entries, MIME classification, natural sorting, glob matching, and
//! French display formatting.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};

/// High-level semantic category used for grouping and fallback icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FileCategory {
    Folder,
    Image,
    Document,
    CodeAndText,
    Archive,
    Video,
    Audio,
    Application,
    Other,
}

impl FileCategory {
    /// Display label shown in group headers (French UI).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Folder => "Dossiers",
            Self::Image => "Images",
            Self::Document => "Documents",
            Self::CodeAndText => "Code et texte",
            Self::Archive => "Archives",
            Self::Video => "Vidéos",
            Self::Audio => "Audio",
            Self::Application => "Applications",
            Self::Other => "Autres",
        }
    }

    /// FreeDesktop icon name fallback for this category.
    pub const fn fallback_icon(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Image => "image-x-generic",
            Self::Document => "x-office-document",
            Self::CodeAndText => "text-x-generic",
            Self::Archive => "package-x-generic",
            Self::Video => "video-x-generic",
            Self::Audio => "audio-x-generic",
            Self::Application => "application-x-executable",
            Self::Other => "application-octet-stream",
        }
    }
}

/// Column by which entries are sorted within each group (or flat list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SortBy {
    #[default]
    Name,
    Size,
    Modified,
    Type,
}

impl SortBy {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Name => "Nom",
            Self::Size => "Taille",
            Self::Modified => "Dernière modification",
            Self::Type => "Type",
        }
    }
}

/// Layout mode for a folder view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ViewMode {
    #[default]
    List,
    Grid,
}

/// A single entry displayed in a folder, Recent, Starred, or Trash view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Absolute path on disk (for Trash entries, the path inside `Trash/files`).
    pub path: PathBuf,
    /// File or directory name shown to the user.
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
    /// Byte size for files, or optional direct item count for directories.
    pub size: u64,
    pub child_count: Option<usize>,
    /// Modification timestamp (or deletion timestamp in Trash).
    pub modified: Option<DateTime<Local>>,
    pub mime: String,
    pub category: FileCategory,
    /// Lowercase extension including dot (e.g. `.tar.zst`, `.rs`), empty for none.
    pub extension: String,
    /// Original path when displayed inside Trash (for restore and subtitle).
    pub trash_origin: Option<PathBuf>,
    /// Name of the `.trashinfo` stem when inside Trash.
    pub trash_id: Option<String>,
}

impl FileEntry {
    /// Whether this entry is an archive supported for one-click extraction.
    pub fn is_archive(&self) -> bool {
        !self.is_dir && self.category == FileCategory::Archive
    }

    /// Preferred FreeDesktop icon name derived from the MIME type.
    pub fn icon_name(&self) -> String {
        if self.is_dir {
            return "folder".to_owned();
        }
        if !self.mime.is_empty() && self.mime != "application/octet-stream" {
            return self.mime.replace('/', "-");
        }
        self.category.fallback_icon().to_owned()
    }
}

/// Lightweight MIME glob table parsed from `/usr/share/mime/globs2`.
#[derive(Debug, Clone, Default)]
pub struct MimeDb {
    exact: HashMap<String, (u32, String)>,
    multi_ext: HashMap<String, (u32, String)>,
    ext: HashMap<String, (u32, String)>,
}

impl MimeDb {
    /// Parses the content of a FreeDesktop `globs2` file (`weight:mime:pattern`).
    pub fn parse_globs2(content: &str) -> Self {
        let mut db = Self::default();
        for raw in content.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.splitn(3, ':');
            let Some(weight_str) = parts.next() else {
                continue;
            };
            let Some(mime) = parts.next() else {
                continue;
            };
            let Some(pattern) = parts.next() else {
                continue;
            };
            let Ok(weight) = weight_str.parse::<u32>() else {
                continue;
            };
            // Strip optional `:cs` case-sensitivity flag after the pattern.
            let pattern = pattern.split(':').next().unwrap_or(pattern);
            let lower = pattern.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("*.") {
                if !rest.contains('*') && !rest.contains('?') && !rest.contains('[') {
                    let target = if rest.contains('.') {
                        &mut db.multi_ext
                    } else {
                        &mut db.ext
                    };
                    let replace = target.get(rest).is_none_or(|(prev, _)| weight >= *prev);
                    if replace {
                        target.insert(rest.to_owned(), (weight, mime.to_owned()));
                    }
                }
            } else if !lower.contains('*') && !lower.contains('?') && !lower.contains('[') {
                let replace = db.exact.get(&lower).is_none_or(|(prev, _)| weight >= *prev);
                if replace {
                    db.exact.insert(lower, (weight, mime.to_owned()));
                }
            }
        }
        db
    }

    /// Guesses the MIME type for a filename.
    pub fn guess(&self, name: &str, is_dir: bool) -> String {
        if is_dir {
            return "inode/directory".to_owned();
        }
        let lower = name.to_ascii_lowercase();
        if let Some((_, mime)) = self.exact.get(&lower) {
            return mime.clone();
        }
        // Check double extensions first (`.tar.gz`, `.tar.zst`, `.tar.xz`, ...).
        if let Some((multi, single)) = split_extensions(&lower) {
            if let Some(m) = multi
                && let Some((_, mime)) = self.multi_ext.get(m)
            {
                return mime.clone();
            }
            if let Some((_, mime)) = self.ext.get(single) {
                return mime.clone();
            }
            if let Some(builtin) = builtin_mime(multi.unwrap_or(single), single) {
                return builtin.to_owned();
            }
        }
        "application/octet-stream".to_owned()
    }
}

/// Extracts `(optional_double_ext, single_ext)` without leading dots, in lowercase.
fn split_extensions(lower_name: &str) -> Option<(Option<&str>, &str)> {
    let trimmed = lower_name.trim_start_matches('.');
    let last_dot = trimmed.rfind('.')?;
    let single = &trimmed[last_dot + 1..];
    if single.is_empty() {
        return None;
    }
    let multi = trimmed[..last_dot]
        .rfind('.')
        .map(|prev| &trimmed[prev + 1..]);
    Some((multi, single))
}

/// Extracts a human-friendly extension with leading dot (handles `.tar.*`).
pub fn display_extension(name: &str, is_dir: bool) -> String {
    if is_dir {
        return String::new();
    }
    let lower = name.to_ascii_lowercase();
    let Some((multi, single)) = split_extensions(&lower) else {
        return String::new();
    };
    if let Some(m) = multi
        && m.starts_with("tar.")
    {
        return format!(".{m}");
    }
    format!(".{single}")
}

fn builtin_mime(multi: &str, single: &str) -> Option<&'static str> {
    match multi {
        "tar.gz" => return Some("application/x-compressed-tar"),
        "tar.zst" => return Some("application/x-zstd-compressed-tar"),
        "tar.xz" => return Some("application/x-xz-compressed-tar"),
        "tar.bz2" => return Some("application/x-bzip-compressed-tar"),
        _ => {}
    }
    match single {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        "pdf" => Some("application/pdf"),
        "md" | "markdown" => Some("text/markdown"),
        "html" | "htm" => Some("text/html"),
        "css" => Some("text/css"),
        "js" | "mjs" => Some("text/javascript"),
        "ts" | "tsx" => Some("text/typescript"),
        "rs" => Some("text/rust"),
        "toml" => Some("application/toml"),
        "json" => Some("application/json"),
        "yaml" | "yml" => Some("application/yaml"),
        "txt" | "log" | "csv" | "sh" | "py" | "c" | "h" | "cpp" | "frag" | "vert" => {
            Some("text/plain")
        }
        "zip" => Some("application/zip"),
        "tar" => Some("application/x-tar"),
        "7z" => Some("application/x-7z-compressed"),
        "rar" => Some("application/vnd.rar"),
        "zst" => Some("application/zstd"),
        "gz" => Some("application/gzip"),
        "mp4" | "mkv" | "webm" | "mov" | "avi" => Some("video/mp4"),
        "mp3" | "flac" | "ogg" | "opus" | "wav" => Some("audio/mpeg"),
        _ => None,
    }
}

/// Classifies a file into a semantic category from its MIME type and extension.
pub fn classify(mime: &str, ext: &str, is_dir: bool) -> FileCategory {
    if is_dir {
        return FileCategory::Folder;
    }
    if mime.starts_with("image/") {
        return FileCategory::Image;
    }
    if mime.starts_with("video/") {
        return FileCategory::Video;
    }
    if mime.starts_with("audio/") {
        return FileCategory::Audio;
    }
    if is_document_mime_or_ext(mime, ext) {
        return FileCategory::Document;
    }
    if is_archive_mime_or_ext(mime, ext) {
        return FileCategory::Archive;
    }
    if mime.starts_with("text/")
        || matches!(
            mime,
            "application/json"
                | "application/toml"
                | "application/xml"
                | "application/yaml"
                | "application/x-yaml"
                | "application/javascript"
                | "application/x-shellscript"
        )
        || matches!(
            ext,
            ".rs"
                | ".ts"
                | ".tsx"
                | ".js"
                | ".jsx"
                | ".py"
                | ".go"
                | ".c"
                | ".h"
                | ".cpp"
                | ".md"
                | ".toml"
                | ".json"
                | ".yaml"
                | ".yml"
                | ".sh"
                | ".html"
                | ".css"
                | ".xml"
                | ".csv"
                | ".frag"
                | ".vert"
        )
    {
        return FileCategory::CodeAndText;
    }
    if matches!(
        mime,
        "application/x-executable"
            | "application/x-sharedlib"
            | "application/x-pie-executable"
            | "application/vnd.appimage"
            | "application/x-desktop"
    ) || matches!(ext, ".appimage" | ".desktop")
    {
        return FileCategory::Application;
    }
    FileCategory::Other
}

fn is_archive_mime_or_ext(mime: &str, ext: &str) -> bool {
    matches!(
        ext,
        ".zip"
            | ".tar"
            | ".tar.gz"
            | ".tgz"
            | ".tar.zst"
            | ".tzst"
            | ".tar.xz"
            | ".txz"
            | ".tar.bz2"
            | ".tbz2"
            | ".7z"
            | ".rar"
            | ".gz"
            | ".xz"
            | ".zst"
            | ".bz2"
    ) || mime.contains("zip")
        || mime.contains("tar")
        || mime.contains("compressed")
        || mime.contains("archive")
        || matches!(
            mime,
            "application/gzip"
                | "application/zstd"
                | "application/x-xz"
                | "application/x-bzip2"
                | "application/vnd.rar"
        )
}

fn is_document_mime_or_ext(mime: &str, ext: &str) -> bool {
    matches!(
        ext,
        ".pdf"
            | ".doc"
            | ".docx"
            | ".odt"
            | ".ods"
            | ".odp"
            | ".xls"
            | ".xlsx"
            | ".ppt"
            | ".pptx"
            | ".epub"
            | ".rtf"
    ) || mime == "application/pdf"
        || mime.starts_with("application/vnd.oasis.opendocument")
        || mime.starts_with("application/vnd.openxmlformats-officedocument")
        || mime == "application/msword"
        || mime == "application/epub+zip"
}

/// Natural, case-insensitive comparison (`file2` comes before `file10`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(&ac), Some(&bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let mut an = String::new();
                while let Some(&c) = ai.peek() {
                    if c.is_ascii_digit() {
                        an.push(c);
                        ai.next();
                    } else {
                        break;
                    }
                }
                let mut bn = String::new();
                while let Some(&c) = bi.peek() {
                    if c.is_ascii_digit() {
                        bn.push(c);
                        bi.next();
                    } else {
                        break;
                    }
                }
                let at = an.trim_start_matches('0');
                let bt = bn.trim_start_matches('0');
                let cmp = at
                    .len()
                    .cmp(&bt.len())
                    .then_with(|| at.cmp(bt))
                    .then_with(|| an.len().cmp(&bn.len()));
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
            (Some(&ac), Some(&bc)) => {
                let al = ac.to_lowercase();
                let bl = bc.to_lowercase();
                let cmp = al.cmp(bl);
                if cmp != Ordering::Equal {
                    return cmp;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Sorts entries according to `sort_by`, direction, and `dirs_first`.
pub fn sort_entries(entries: &mut [FileEntry], sort_by: SortBy, ascending: bool, dirs_first: bool) {
    entries.sort_by(|a, b| {
        if dirs_first && a.is_dir != b.is_dir {
            return if a.is_dir {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let primary = match sort_by {
            SortBy::Name => natural_cmp(&a.name, &b.name),
            SortBy::Size => a
                .size
                .cmp(&b.size)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            SortBy::Modified => a
                .modified
                .cmp(&b.modified)
                .then_with(|| natural_cmp(&a.name, &b.name)),
            SortBy::Type => a
                .category
                .cmp(&b.category)
                .then_with(|| a.extension.cmp(&b.extension))
                .then_with(|| natural_cmp(&a.name, &b.name)),
        };
        if ascending {
            primary
        } else {
            primary.reverse()
        }
    });
}

/// Simple glob matching (`*` and `?`), case-insensitive on ASCII.
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Formats a byte size in French SI units (matching Nautilus: `92,3 Ko`, `1,45 Go`).
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1_000 {
        return format!("{bytes} o");
    }
    if bytes < 1_000_000 {
        return format!("{:.1} Ko", bytes as f64 / 1_000.0).replace('.', ",");
    }
    if bytes < 1_000_000_000 {
        return format!("{:.1} Mo", bytes as f64 / 1_000_000.0).replace('.', ",");
    }
    format!("{:.2} Go", bytes as f64 / 1_000_000_000.0).replace('.', ",")
}

/// Formats the size column for a file or directory.
pub fn format_entry_size(entry: &FileEntry) -> String {
    if entry.is_dir {
        match entry.child_count {
            Some(0) => "Vide".to_owned(),
            Some(1) => "1 élém.".to_owned(),
            Some(n) => format!("{n} élém."),
            None => "—".to_owned(),
        }
    } else {
        format_bytes(entry.size)
    }
}

/// Formats a modification timestamp relative to `today` in French.
pub fn format_date(dt: Option<DateTime<Local>>, today: NaiveDate) -> String {
    let Some(dt) = dt else {
        return "—".to_owned();
    };
    let date = dt.date_naive();
    let time = dt.format("%H:%M");
    let diff = today.signed_duration_since(date).num_days();
    if diff == 0 {
        return format!("Aujourd'hui, {time}");
    }
    if diff == 1 {
        return format!("Hier, {time}");
    }
    let month = FRENCH_MONTHS[(date.month() - 1) as usize];
    if date.year() == today.year() {
        format!("{} {month}, {time}", date.day())
    } else {
        format!("{} {month} {}", date.day(), date.year())
    }
}

const FRENCH_MONTHS: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
    "déc.",
];

/// Short display path replacing `$HOME` with `~`.
pub fn tilde_path(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home
        && let Ok(rel) = path.strip_prefix(home)
    {
        if rel.as_os_str().is_empty() {
            return "~".to_owned();
        }
        return format!("~/{}", rel.display());
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sorting_orders_numbers_numerically() {
        let mut names = [
            "file10.txt",
            "file2.txt",
            "File1.txt",
            "file20.txt",
            "file3.txt",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            [
                "File1.txt",
                "file2.txt",
                "file3.txt",
                "file10.txt",
                "file20.txt"
            ]
        );
    }

    #[test]
    fn globs2_handles_double_extensions_and_weights() {
        let sample = "\
# comment
50:application/gzip:*.gz
60:application/x-compressed-tar:*.tar.gz
50:text/markdown:*.md
80:text/x-readme:README
";
        let db = MimeDb::parse_globs2(sample);
        assert_eq!(
            db.guess("archive.tar.gz", false),
            "application/x-compressed-tar"
        );
        assert_eq!(db.guess("notes.MD", false), "text/markdown");
        assert_eq!(db.guess("README", false), "text/x-readme");
        assert_eq!(db.guess("folder", true), "inode/directory");
    }

    #[test]
    fn categories_classify_common_files() {
        assert_eq!(classify("inode/directory", "", true), FileCategory::Folder);
        assert_eq!(classify("image/png", ".png", false), FileCategory::Image);
        assert_eq!(
            classify("application/pdf", ".pdf", false),
            FileCategory::Document
        );
        assert_eq!(
            classify("application/epub+zip", ".epub", false),
            FileCategory::Document
        );
        assert_eq!(
            classify("application/x-zstd-compressed-tar", ".tar.zst", false),
            FileCategory::Archive
        );
        assert_eq!(
            classify("text/rust", ".rs", false),
            FileCategory::CodeAndText
        );
    }

    #[test]
    fn glob_matching_supports_wildcards() {
        assert!(glob_matches("*.md", "specification_design_coquille.MD"));
        assert!(glob_matches("*.tar.*", "backup.tar.zst"));
        assert!(!glob_matches("*.png", "photo.jpg"));
        assert!(glob_matches("doc-?.pdf", "doc-1.pdf"));
    }

    #[test]
    fn french_byte_formatting() {
        assert_eq!(format_bytes(512), "512 o");
        assert_eq!(format_bytes(92_300), "92,3 Ko");
        assert_eq!(format_bytes(12_600), "12,6 Ko");
        assert_eq!(format_bytes(1_450_000_000), "1,45 Go");
    }
}
