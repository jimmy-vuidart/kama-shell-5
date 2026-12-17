//! Pure parsers for sidebar places: XDG user dirs, GTK-compatible bookmarks,
//! `/etc/fstab` (`x-gvfs-show` / `x-gvfs-name`), and `/proc/self/mountinfo`.
//!
//! Zero GTK or GVfs runtime dependency: reads standard Linux / FreeDesktop
//! text files directly.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

/// Kind of icon to display for a sidebar place or volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceIcon {
    Home,
    Recent,
    Starred,
    Trash,
    Documents,
    Music,
    Pictures,
    Videos,
    Downloads,
    Folder,
    Server,
    Drive,
    Cloud,
}

/// A user directory or bookmark shown in the middle section of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub label: String,
    pub path: PathBuf,
    pub icon: PlaceIcon,
    /// Bookmarks saved by the user (can be removed from the sidebar).
    pub user_bookmark: bool,
}

/// A mountable or mounted volume shown in the bottom section of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub label: String,
    pub mount_point: Option<PathBuf>,
    pub device: String,
    pub fstype: String,
    pub mounted: bool,
    /// `true` if declared in `/etc/fstab` (mount/umount via `mount <target>`).
    pub from_fstab: bool,
    /// Optional UDisks2 object path (`/org/freedesktop/UDisks2/block_devices/...`).
    pub udisks_object: Option<String>,
    pub icon: PlaceIcon,
}

/// Parses `~/.config/user-dirs.dirs` into standard user directories.
pub fn parse_user_dirs(content: &str, home: &Path) -> Vec<Bookmark> {
    let mut dirs = Vec::new();
    let order = [
        ("XDG_DOCUMENTS_DIR", "Documents", PlaceIcon::Documents),
        ("XDG_MUSIC_DIR", "Musique", PlaceIcon::Music),
        ("XDG_PICTURES_DIR", "Images", PlaceIcon::Pictures),
        ("XDG_VIDEOS_DIR", "Vidéos", PlaceIcon::Videos),
        ("XDG_PROJECTS_DIR", "Projets", PlaceIcon::Folder),
        ("XDG_DOWNLOAD_DIR", "Téléchargements", PlaceIcon::Downloads),
    ];

    let mut found = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let val = val.trim().trim_matches('"');
        let path = if let Some(rest) = val.strip_prefix("$HOME/") {
            home.join(rest)
        } else if val == "$HOME" {
            home.to_path_buf()
        } else {
            PathBuf::from(val)
        };
        found.push((key.trim().to_owned(), path));
    }

    for (key, default_label, icon) in order {
        if let Some((_, path)) = found.iter().find(|(k, _)| k == key) {
            if path == home {
                continue;
            }
            let label = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(default_label)
                .to_owned();
            dirs.push(Bookmark {
                label,
                path: path.clone(),
                icon,
                user_bookmark: false,
            });
        }
    }
    dirs
}

/// Parses `~/.config/gtk-3.0/bookmarks` (simple `file:///path [Label]` lines).
pub fn parse_bookmarks(content: &str) -> Vec<Bookmark> {
    let mut out = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let (uri, custom_label) = match line.split_once(' ') {
            Some((u, l)) => (u, Some(l.trim())),
            None => (line, None),
        };
        let Some(encoded_path) = uri.strip_prefix("file://") else {
            continue;
        };
        let decoded = percent_decode_str(encoded_path).decode_utf8_lossy();
        let path = PathBuf::from(decoded.as_ref());
        let label = custom_label
            .filter(|l| !l.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| path.display().to_string());
        let icon = icon_for_folder_name(&label);
        out.push(Bookmark {
            label,
            path,
            icon,
            user_bookmark: true,
        });
    }
    out
}

fn bookmark_line(path: &Path, label: &str) -> String {
    let encoded = encode_file_uri(path);
    let clean_label: String = label
        .chars()
        .map(|c| if matches!(c, '\r' | '\n') { ' ' } else { c })
        .collect();
    let trimmed = clean_label.trim();
    if trimmed.is_empty() {
        encoded
    } else {
        format!("{encoded} {trimmed}")
    }
}

fn line_file_path(raw: &str) -> Option<PathBuf> {
    let line = raw.trim();
    if line.is_empty() {
        return None;
    }
    let uri = line.split_once(' ').map_or(line, |(u, _)| u);
    let encoded_path = uri.strip_prefix("file://")?;
    let decoded = percent_decode_str(encoded_path).decode_utf8_lossy();
    Some(PathBuf::from(decoded.as_ref()))
}

/// Serializes bookmarks back to the standard `file://` format, stripping line breaks.
pub fn format_bookmarks(bookmarks: &[Bookmark]) -> String {
    let mut out = String::new();
    for b in bookmarks {
        out.push_str(&bookmark_line(&b.path, &b.label));
        out.push('\n');
    }
    out
}

/// Appends a `file://` bookmark to a GTK bookmarks file while preserving all
/// existing lines (including non-`file://` entries such as `sftp://` or `smb://`).
pub fn add_bookmark_line(content: &str, path: &Path, label: &str) -> String {
    if content
        .lines()
        .any(|raw| line_file_path(raw).as_deref() == Some(path))
    {
        return content.to_owned();
    }
    let mut out = content.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&bookmark_line(path, label));
    out.push('\n');
    out
}

/// Removes matching `file://` bookmark lines while keeping all other lines intact.
pub fn remove_bookmark_line(content: &str, path: &Path) -> String {
    let mut out = String::with_capacity(content.len());
    for raw in content.lines() {
        if line_file_path(raw).as_deref() == Some(path) {
            continue;
        }
        out.push_str(raw);
        out.push('\n');
    }
    out
}

/// Encodes a local filesystem path as a `file://` URI.
pub fn encode_file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    let raw = path.to_string_lossy();
    for segment in raw.split('/') {
        if !uri.ends_with('/') {
            uri.push('/');
        }
        if !segment.is_empty() {
            let enc = utf8_percent_encode(segment, URI_PATH_ENCODE_SET);
            uri.push_str(&enc.to_string());
        }
    }
    if raw == "/" {
        return "file:///".to_owned();
    }
    // `raw` starts with `/`, so split gives an initial empty segment -> `file:///...`.
    if !uri.starts_with("file:///") {
        uri = format!("file:///{}", uri.trim_start_matches("file://"));
    }
    uri
}

/// Decodes a `file://` URI into a local path.
pub fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    // Strip optional `localhost` hostname (`file://localhost/home/...`).
    let path_part = if let Some(after) = rest.strip_prefix("localhost/") {
        format!("/{after}")
    } else if rest.starts_with('/') {
        rest.to_owned()
    } else {
        return None;
    };
    let decoded = percent_decode_str(&path_part).decode_utf8_lossy();
    Some(PathBuf::from(decoded.as_ref()))
}

const URI_PATH_ENCODE_SET: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Merges XDG user dirs and user bookmarks without duplicates (preserving bookmarks order).
pub fn merge_places(user_dirs: Vec<Bookmark>, bookmarks: Vec<Bookmark>) -> Vec<Bookmark> {
    if !bookmarks.is_empty() {
        // When `~/.config/gtk-3.0/bookmarks` exists, it already reflects the user's
        // curated list (matching Nautilus); append any missing XDG dir only if empty.
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for b in bookmarks {
            if seen.insert(b.path.clone()) {
                result.push(b);
            }
        }
        return result;
    }
    user_dirs
}

fn icon_for_folder_name(label: &str) -> PlaceIcon {
    match label.to_lowercase().as_str() {
        "documents" => PlaceIcon::Documents,
        "musique" | "music" => PlaceIcon::Music,
        "images" | "pictures" => PlaceIcon::Pictures,
        "vidéos" | "videos" => PlaceIcon::Videos,
        "téléchargements" | "downloads" => PlaceIcon::Downloads,
        _ => PlaceIcon::Folder,
    }
}

/// Parses `/proc/self/mountinfo` and returns the set of active mount points.
pub fn parse_mountinfo(content: &str) -> HashSet<PathBuf> {
    let mut mounts = HashSet::new();
    for line in content.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 5 {
            let target = unescape_octal(fields[4]);
            mounts.insert(PathBuf::from(target));
        }
    }
    mounts
}

/// Parses `/etc/fstab` for user-visible volumes (`x-gvfs-show`, or `/mnt/*`, `/media/*`).
pub fn parse_fstab_volumes(content: &str, mounted_targets: &HashSet<PathBuf>) -> Vec<Volume> {
    let mut volumes = Vec::new();
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let device = unescape_octal(cols[0]);
        let target = PathBuf::from(unescape_octal(cols[1]));
        let fstype = cols[2].to_owned();
        let options: Vec<&str> = cols[3].split(',').collect();

        let has_gvfs_show = options.contains(&"x-gvfs-show");
        let has_gvfs_hide = options.contains(&"x-gvfs-hide");
        if has_gvfs_hide {
            continue;
        }
        let under_mnt_or_media = target.starts_with("/mnt") || target.starts_with("/media");
        if !has_gvfs_show && !under_mnt_or_media {
            continue;
        }

        let custom_name = options
            .iter()
            .find_map(|o| o.strip_prefix("x-gvfs-name="))
            .map(|n| percent_decode_str(n).decode_utf8_lossy().into_owned());

        let label = custom_name.unwrap_or_else(|| {
            target
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&device)
                .to_owned()
        });

        let icon = volume_icon(&fstype, &device);
        let mounted = mounted_targets.contains(&target);

        volumes.push(Volume {
            label,
            mount_point: Some(target),
            device,
            fstype,
            mounted,
            from_fstab: true,
            udisks_object: None,
            icon,
        });
    }
    volumes
}

/// Picks an appropriate sidebar icon based on filesystem type.
pub fn volume_icon(fstype: &str, device: &str) -> PlaceIcon {
    let fs = fstype.to_ascii_lowercase();
    if fs.contains("rclone") || device.to_ascii_lowercase().contains("drive") {
        PlaceIcon::Cloud
    } else if matches!(
        fs.as_str(),
        "nfs" | "nfs4" | "cifs" | "smb3" | "fuse.sshfs" | "sshfs"
    ) {
        PlaceIcon::Server
    } else {
        PlaceIcon::Drive
    }
}

/// Unescapes octal sequences (`\040` -> `' '`, `\011` -> `'\t'`) used in fstab/mountinfo.
pub fn unescape_octal(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            let d0 = bytes[i + 1];
            let d1 = bytes[i + 2];
            let d2 = bytes[i + 3];
            if (b'0'..=b'3').contains(&d0)
                && (b'0'..=b'7').contains(&d1)
                && (b'0'..=b'7').contains(&d2)
            {
                let val = ((d0 - b'0') << 6) | ((d1 - b'0') << 3) | (d2 - b'0');
                out.push(val);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_fstab_with_gvfs_names_and_octal_escapes() {
        let fstab = r#"
UUID=e214 / btrfs subvol=/@,defaults 0 0
UUID=82D2 /mnt/d ntfs3 uid=1000,x-gvfs-show,x-gvfs-name=Disque%20D 0 0
ubuntu@vps:/home/ubuntu /mnt/vps fuse.sshfs _netdev,noauto,user,x-gvfs-show,x-gvfs-name=VPS 0 0
nas:/ /mnt/nas nfs _netdev,noauto,user,x-gvfs-show,x-gvfs-name=NAS 0 0
//umbrel.local/Jimmy's\040Umbrel /mnt/umbral cifs _netdev,noauto,user,x-gvfs-show,x-gvfs-name=Umbrel 0 0
Google\040Drive: /mnt/google-drive rclone noauto,user,x-gvfs-show,x-gvfs-name=Google%20Drive 0 0
"#;
        let mounted = HashSet::from([PathBuf::from("/mnt/d"), PathBuf::from("/mnt/google-drive")]);
        let vols = parse_fstab_volumes(fstab, &mounted);

        assert_eq!(vols.len(), 5);
        assert_eq!(vols[0].label, "Disque D");
        assert!(vols[0].mounted);
        assert_eq!(vols[0].icon, PlaceIcon::Drive);

        assert_eq!(vols[1].label, "VPS");
        assert!(!vols[1].mounted);
        assert_eq!(vols[1].icon, PlaceIcon::Server);

        assert_eq!(vols[3].device, "//umbrel.local/Jimmy's Umbrel");
        assert_eq!(vols[3].label, "Umbrel");

        assert_eq!(vols[4].label, "Google Drive");
        assert_eq!(vols[4].icon, PlaceIcon::Cloud);
        assert!(vols[4].mounted);
    }

    #[test]
    fn bookmarks_roundtrip_with_unicode_and_spaces() {
        let raw =
            "file:///home/jimmy/Vid%C3%A9os Vidéos\nfile:///home/jimmy/Mon%20Dossier Mon Dossier\n";
        let list = parse_bookmarks(raw);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].path, PathBuf::from("/home/jimmy/Vidéos"));
        assert_eq!(list[0].icon, PlaceIcon::Videos);
        assert_eq!(list[1].path, PathBuf::from("/home/jimmy/Mon Dossier"));

        let encoded = format_bookmarks(&list);
        assert_eq!(parse_bookmarks(&encoded), list);
    }

    #[test]
    fn file_uri_encode_decode_roundtrip() {
        let p = PathBuf::from("/home/jimmy/Téléchargements/ma photo #1.png");
        let uri = encode_file_uri(&p);
        assert!(uri.starts_with("file:///home/jimmy/"));
        assert_eq!(decode_file_uri(&uri), Some(p));
    }

    #[test]
    fn mountinfo_extracts_mount_targets() {
        let mi = "32 1 0:27 /@home /home rw,relatime - btrfs /dev/nvme1p2 rw\n\
                  88 32 0:44 / /mnt/google\\040drive rw - fuse.rclone Google: rw\n";
        let targets = parse_mountinfo(mi);
        assert!(targets.contains(&PathBuf::from("/home")));
        assert!(targets.contains(&PathBuf::from("/mnt/google drive")));
        assert_eq!(unescape_octal(r"a\040b\400c"), r"a b\400c");
    }

    #[test]
    fn bookmarks_edit_preserves_remote_entries_and_strips_newlines() {
        let raw = "file:///home/jimmy/Docs Docs\nsftp://nas/share NAS\nsmb://srv/data\n";
        let added = add_bookmark_line(raw, Path::new("/home/jimmy/Projets"), "Mes\nProjets\r");
        assert!(added.contains("sftp://nas/share NAS\n"));
        assert!(added.contains("smb://srv/data\n"));
        assert!(added.contains("file:///home/jimmy/Projets Mes Projets\n"));
        // Duplicate path is a no-op.
        assert_eq!(
            add_bookmark_line(&added, Path::new("/home/jimmy/Projets"), "Autre"),
            added
        );
        let removed = remove_bookmark_line(&added, Path::new("/home/jimmy/Docs"));
        assert!(!removed.contains("file:///home/jimmy/Docs"));
        assert!(removed.contains("sftp://nas/share NAS\n"));
        assert!(removed.contains("smb://srv/data\n"));
        assert!(removed.contains("file:///home/jimmy/Projets Mes Projets\n"));
    }
}
