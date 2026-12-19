//! Directory reading, Trash/Recent/Starred loading, recursive search, and free
//! disk space lookup.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use chrono::{DateTime, Local};
use tracing::debug;

use crate::model::entry::{FileEntry, MimeDb, classify, display_extension};
use crate::model::places::decode_file_uri;
use crate::model::tab::Location;
use crate::model::trash::parse_trashinfo;

static MIME_DB: OnceLock<MimeDb> = OnceLock::new();

/// Shared MIME glob database loaded once from `/usr/share/mime/globs2`.
pub fn mime_db() -> &'static MimeDb {
    MIME_DB.get_or_init(|| {
        let content = std::fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default();
        MimeDb::parse_globs2(&content)
    })
}

/// Returns the user's home directory, if set.
pub fn home_dir() -> Option<PathBuf> {
    coquille_config::paths::home_dir()
}

/// Returns the XDG user Trash directory (`~/.local/share/Trash`).
pub fn trash_dir() -> PathBuf {
    let data = coquille_config::paths::xdg_data_home().unwrap_or_else(|| PathBuf::from("/tmp"));
    data.join("Trash")
}

/// Loads all entries for a `Location` on a blocking worker thread.
pub async fn load_location(
    location: Location,
    starred: BTreeSet<PathBuf>,
) -> Result<Vec<FileEntry>, String> {
    tokio::task::spawn_blocking(move || match location {
        Location::Directory(path) => read_directory(&path),
        Location::Trash => read_trash(),
        Location::Starred => Ok(read_starred(&starred)),
        Location::Recent => Ok(read_recent()),
    })
    .await
    .map_err(|e| format!("Erreur interne de lecture : {e}"))?
}

fn read_directory(dir: &Path) -> Result<Vec<FileEntry>, String> {
    let reader = std::fs::read_dir(dir)
        .map_err(|e| format!("Impossible d'ouvrir {} : {e}", dir.display()))?;
    let db = mime_db();
    let mut entries = Vec::new();
    for item in reader.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().into_owned();
        if let Some(entry) = build_entry(path, name, db, false) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

fn build_entry(
    path: PathBuf,
    name: String,
    db: &MimeDb,
    count_children: bool,
) -> Option<FileEntry> {
    let symlink_meta = std::fs::symlink_metadata(&path).ok()?;
    let is_symlink = symlink_meta.file_type().is_symlink();
    let meta = if is_symlink {
        std::fs::metadata(&path).unwrap_or(symlink_meta)
    } else {
        symlink_meta
    };
    let is_dir = meta.is_dir();
    let is_hidden = name.starts_with('.');
    let size = if is_dir { 0 } else { meta.len() };
    let child_count = if is_dir && count_children {
        // Quick bounded count so huge directories never stall listing.
        std::fs::read_dir(&path)
            .ok()
            .map(|rd| rd.take(1000).count())
    } else {
        None
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|st| st.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| DateTime::from_timestamp(d.as_secs() as i64, d.subsec_nanos()))
        .map(|utc| utc.with_timezone(&Local));

    let ext = display_extension(&name, is_dir);
    let mime = db.guess(&name, is_dir);
    let category = classify(&mime, &ext, is_dir);

    Some(FileEntry {
        path,
        name,
        is_dir,
        is_symlink,
        is_hidden,
        size,
        child_count,
        modified,
        mime,
        category,
        extension: ext,
        trash_origin: None,
        trash_id: None,
    })
}

fn read_trash() -> Result<Vec<FileEntry>, String> {
    let base = trash_dir();
    let files_dir = base.join("files");
    let info_dir = base.join("info");
    if !files_dir.exists() {
        return Ok(Vec::new());
    }
    let db = mime_db();
    let reader = std::fs::read_dir(&files_dir)
        .map_err(|e| format!("Impossible de lire la corbeille : {e}"))?;
    let mut entries = Vec::new();
    for item in reader.flatten() {
        let path = item.path();
        let stem = item.file_name().to_string_lossy().into_owned();
        let info_path = info_dir.join(format!("{stem}.trashinfo"));
        let info = std::fs::read_to_string(&info_path)
            .ok()
            .and_then(|s| parse_trashinfo(&s));
        let display_name = info
            .as_ref()
            .and_then(|i| i.original_path.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| stem.clone());

        if let Some(mut entry) = build_entry(path, display_name, db, false) {
            if let Some(info) = info {
                if info.deletion_date.is_some() {
                    entry.modified = info.deletion_date;
                }
                entry.trash_origin = Some(info.original_path);
            }
            entry.trash_id = Some(stem);
            entries.push(entry);
        }
    }
    Ok(entries)
}

fn read_starred(starred: &BTreeSet<PathBuf>) -> Vec<FileEntry> {
    let db = mime_db();
    starred
        .iter()
        .filter(|p| p.exists())
        .filter_map(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string());
            build_entry(p.clone(), name, db, false)
        })
        .collect()
}

/// Reads recently used files from FreeDesktop `~/.local/share/recently-used.xbel`.
fn read_recent() -> Vec<FileEntry> {
    let data = coquille_config::paths::xdg_data_home();
    let Some(xbel) = data.map(|d| d.join("recently-used.xbel")) else {
        return Vec::new();
    };
    let Ok(content) = std::fs::read_to_string(&xbel) else {
        return Vec::new();
    };
    let db = mime_db();
    let mut seen = BTreeSet::new();
    let mut paths = Vec::new();
    for part in content.split("href=\"").skip(1) {
        if let Some(uri) = part.split('"').next()
            && let Some(path) = decode_file_uri(uri)
            && path.exists()
            && seen.insert(path.clone())
        {
            paths.push(path);
        }
    }
    // Keep the most recent 80 entries (XBEL typically appends newer bookmarks at the end).
    paths.reverse();
    paths.truncate(80);
    paths
        .into_iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            build_entry(p, name, db, false)
        })
        .collect()
}

/// Recursive case-insensitive search under `root`, bounded to stay responsive.
pub async fn search_recursive(
    root: PathBuf,
    query: String,
    include_hidden: bool,
) -> Result<Vec<FileEntry>, String> {
    tokio::task::spawn_blocking(move || {
        let q = query.to_lowercase();
        let db = mime_db();
        let mut results = Vec::new();
        let mut stack = vec![(root, 0usize)];
        let max_results = 300usize;
        let max_depth = 6usize;

        while let Some((dir, depth)) = stack.pop() {
            if results.len() >= max_results || depth > max_depth {
                continue;
            }
            let Ok(reader) = std::fs::read_dir(&dir) else {
                continue;
            };
            for item in reader.flatten() {
                let name = item.file_name().to_string_lossy().into_owned();
                if !include_hidden && name.starts_with('.') {
                    continue;
                }
                let path = item.path();
                let is_dir = item.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
                if name.to_lowercase().contains(&q)
                    && let Some(entry) = build_entry(path.clone(), name, db, false)
                {
                    results.push(entry);
                    if results.len() >= max_results {
                        break;
                    }
                }
                if is_dir && depth < max_depth {
                    stack.push((path, depth + 1));
                }
            }
        }
        Ok(results)
    })
    .await
    .map_err(|e| format!("Erreur de recherche : {e}"))?
}

/// Maximum number of child directories counted per folder listing so huge
/// directories (or slow FUSE mounts) never monopolize blocking workers.
const MAX_COUNTED_DIRS: usize = 200;

/// Deferred bounded child-count lookup for subdirectories listed in a view.
pub async fn count_children(dirs: Vec<PathBuf>) -> Vec<(PathBuf, usize)> {
    if dirs.is_empty() {
        return Vec::new();
    }
    tokio::task::spawn_blocking(move || {
        dirs.into_iter()
            .take(MAX_COUNTED_DIRS)
            .filter_map(|dir| {
                let count = std::fs::read_dir(&dir).ok()?.take(1000).count();
                Some((dir, count))
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Parent directory holding `recently-used.xbel` (for `inotify` watching).
pub fn recent_dir() -> Option<PathBuf> {
    coquille_config::paths::xdg_data_home()
}

/// Disk usage (allocated blocks) of `dir` and everything below it, like `du -s`:
/// symlinks are not followed, other filesystems are skipped, hard links count once.
/// Returns `None` if `cancel` stops matching `seq` (the result is no longer wanted).
pub async fn disk_usage(
    dir: PathBuf,
    seq: u64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicU64>,
) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::Ordering;
    tokio::task::spawn_blocking(move || {
        let root = std::fs::symlink_metadata(&dir).ok()?;
        let dev = root.dev();
        let mut seen = std::collections::HashSet::new();
        let mut total = root.blocks() * 512;
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            if cancel.load(Ordering::Relaxed) != seq {
                return None;
            }
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let Ok(m) = e.metadata() else { continue };
                if m.dev() != dev {
                    continue;
                }
                if m.nlink() > 1 && !m.is_dir() && !seen.insert(m.ino()) {
                    continue;
                }
                total += m.blocks() * 512;
                if m.is_dir() {
                    stack.push(e.path());
                }
            }
        }
        Some(total)
    })
    .await
    .ok()
    .flatten()
}

/// Computes free space in bytes for `dir` via `libc::statvfs` (no subprocess).
pub async fn free_space(dir: PathBuf) -> Option<u64> {
    tokio::task::spawn_blocking(move || {
        let c_path = CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut stat: libc::statvfs = {
            // SAFETY: `libc::statvfs` is a plain C struct initialized before passing to `statvfs`.
            #[allow(unsafe_code)]
            unsafe {
                std::mem::zeroed()
            }
        };
        // SAFETY: `c_path` is NUL-terminated and `stat` is a valid writable `libc::statvfs`.
        #[allow(unsafe_code)]
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &raw mut stat) };
        if rc != 0 {
            return None;
        }
        let block = if stat.f_frsize > 0 {
            stat.f_frsize
        } else {
            stat.f_bsize
        };
        let bytes = stat.f_bavail.saturating_mul(block);
        debug!(dir = %dir.display(), bytes, "read free space");
        Some(bytes)
    })
    .await
    .ok()?
}

/// Computes total recursive size and file/folder counts for the Properties modal.
#[derive(Debug, Clone, Default)]
pub struct PropertiesInfo {
    pub total_bytes: u64,
    pub files: usize,
    pub dirs: usize,
    pub permissions: String,
    pub executable: bool,
}

pub async fn compute_properties(path: PathBuf) -> Result<PropertiesInfo, String> {
    tokio::task::spawn_blocking(move || {
        use std::os::unix::fs::PermissionsExt;

        let meta = std::fs::metadata(&path)
            .map_err(|e| format!("Impossible de lire les propriétés : {e}"))?;
        let mode = meta.permissions().mode();
        let permissions = format_unix_mode(mode);
        let executable = (mode & 0o111) != 0;

        if !meta.is_dir() {
            return Ok(PropertiesInfo {
                total_bytes: meta.len(),
                files: 1,
                dirs: 0,
                permissions,
                executable,
            });
        }

        let mut total_bytes = 0u64;
        let mut files = 0usize;
        let mut dirs = 0usize;
        let mut stack = vec![path];
        let mut visited = 0usize;

        while let Some(cur) = stack.pop() {
            if visited >= 25_000 {
                break;
            }
            let Ok(rd) = std::fs::read_dir(&cur) else {
                continue;
            };
            for item in rd.flatten() {
                visited += 1;
                let Ok(ft) = item.file_type() else {
                    continue;
                };
                if ft.is_dir() {
                    dirs += 1;
                    stack.push(item.path());
                } else if ft.is_file() {
                    files += 1;
                    if let Ok(m) = item.metadata() {
                        total_bytes = total_bytes.saturating_add(m.len());
                    }
                }
            }
        }

        Ok(PropertiesInfo {
            total_bytes,
            files,
            dirs,
            permissions,
            executable,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn format_unix_mode(mode: u32) -> String {
    let bits = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    let sym: String = bits
        .iter()
        .map(|(mask, ch)| if (mode & mask) != 0 { *ch } else { '-' })
        .collect();
    format!("{sym} ({:o})", mode & 0o777)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn free_space_reads_root_via_statvfs() {
        assert!(free_space(PathBuf::from("/")).await.is_some());
    }

    #[test]
    fn unix_modes_are_shown_as_ls_does_with_their_octal_value() {
        assert_eq!(format_unix_mode(0o644), "rw-r--r-- (644)");
        assert_eq!(format_unix_mode(0o755), "rwxr-xr-x (755)");
        assert_eq!(format_unix_mode(0o000), "--------- (0)");
        // File type and special bits are left out.
        assert_eq!(format_unix_mode(0o100_600), "rw------- (600)");
        assert_eq!(format_unix_mode(0o4755), "rwxr-xr-x (755)");
    }
}
