//! Pure Google Drive (rclone FUSE mount) status model: parses `/etc/fstab`,
//! `/proc/self/mountinfo`, rclone RC API snapshots (`vfs/stats`, `core/stats`,
//! `vfs/queue`), and VFS disk-cache metadata (`Dirty` flag) as fallback.

use std::path::{Path, PathBuf};

use coquille_ui::glyph::Glyph;
use serde::Deserialize;

/// Operational state of the rclone Google Drive FUSE mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GdriveState {
    /// Mounted, healthy, no pending uploads or errors.
    Idle,
    /// Actively uploading, downloading, flushing VFS cache, or mounting.
    Working,
    /// Configured in `/etc/fstab` but currently not mounted (clickable to mount).
    Unmounted,
    /// Mounted with upload/cache/transport errors, or mount attempt failed.
    Error,
    /// No rclone Google Drive entry found in `/etc/fstab` or `/proc/self/mountinfo`.
    #[default]
    Unavailable,
}

/// Snapshot held by the dock for the Google Drive indicator and control-center tile.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Gdrive {
    pub state: GdriveState,
    /// Mount point path (e.g. `/mnt/google-drive`), when configured or mounted.
    pub mount_point: Option<PathBuf>,
    /// Whether the mount point is currently active in `/proc/self/mountinfo`.
    pub mounted: bool,
    /// Optional concise French detail overriding the default label for `state`.
    pub detail: Option<String>,
}

impl Gdrive {
    pub fn unavailable() -> Self {
        Self::default()
    }

    /// Whether the control-center tile can be clicked (to open or mount).
    pub fn is_available(&self) -> bool {
        self.mount_point.is_some()
    }

    /// Whether the control-center tile should be highlighted with the accent color.
    pub fn is_active(&self) -> bool {
        matches!(self.state, GdriveState::Idle | GdriveState::Working)
    }

    /// Whether the indicator should be drawn in the danger color.
    pub fn is_error(&self) -> bool {
        self.state == GdriveState::Error
    }

    /// The symbolic icon for the current state.
    pub fn glyph(&self) -> Glyph {
        match self.state {
            GdriveState::Idle => Glyph::GdriveIdle,
            GdriveState::Working => Glyph::GdriveWorking,
            GdriveState::Error => Glyph::GdriveError,
            GdriveState::Unmounted | GdriveState::Unavailable => Glyph::GdriveDisconnected,
        }
    }

    /// Short French status line shown under « Google Drive » in the control center.
    pub fn detail_text(&self) -> &str {
        if let Some(detail) = self.detail.as_deref()
            && !detail.is_empty()
        {
            return detail;
        }
        match self.state {
            GdriveState::Idle => "À jour",
            GdriveState::Working => "Synchronisation…",
            GdriveState::Unmounted => "Non monté",
            GdriveState::Error => "Erreur",
            GdriveState::Unavailable => "Non configuré",
        }
    }
}

/// Google Drive rclone entry discovered in `/etc/fstab`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FstabGdrive {
    /// Remote name without trailing `:` (e.g. `"Google Drive"`).
    pub remote: String,
    /// Target mount point (e.g. `"/mnt/google-drive"`).
    pub mount_point: PathBuf,
    /// Optional VFS cache root from `cache_dir=` / `cache-dir=`.
    pub cache_dir: Option<PathBuf>,
    /// Loopback RC HTTP URL when `rc` / `rc_addr=` is present in fstab options.
    pub rc_url: Option<String>,
}

/// Active `fuse.rclone` mount parsed from `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountedRclone {
    pub target: PathBuf,
    pub source: String,
}

/// Combined metrics returned by rclone's local RC API (`vfs/stats`, `core/stats`, `vfs/queue`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RcSnapshot {
    /// Remote identifier reported by `vfs/stats` (`"fs"`), e.g. `"Google Drive:"`.
    pub fs: String,
    pub uploads_in_progress: u64,
    pub uploads_queued: u64,
    pub errored_files: u64,
    pub out_of_space: bool,
    /// Active transfers reported by `core/stats` (`transferring.len()`).
    pub active_transfers: u64,
    pub fatal_error: bool,
    /// Queued items not currently uploading whose previous attempt failed (`tries > 0`).
    pub retrying_files: u64,
}

/// Parses `/etc/fstab` and returns the first rclone entry corresponding to Google Drive.
pub fn parse_fstab_gdrive(content: &str) -> Option<FstabGdrive> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_ascii_whitespace();
        let (Some(raw_source), Some(raw_target), Some(fstype), Some(raw_options)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };

        if fstype != "rclone" && fstype != "fuse.rclone" {
            continue;
        }

        let source = unescape_octal(raw_source);
        let target = unescape_octal(raw_target);
        let options = unescape_octal(raw_options);

        let mut gvfs_name: Option<String> = None;
        let mut cache_dir: Option<PathBuf> = None;
        let mut rc_enabled = false;
        let mut rc_addr: Option<String> = None;

        for opt in options.split(',') {
            let opt = opt.trim();
            if opt.is_empty() {
                continue;
            }
            if let Some(val) = opt.strip_prefix("x-gvfs-name=") {
                gvfs_name = Some(percent_decode(val));
            } else if let Some(val) = opt
                .strip_prefix("cache_dir=")
                .or_else(|| opt.strip_prefix("cache-dir="))
            {
                if !val.is_empty() {
                    cache_dir = Some(PathBuf::from(val));
                }
            } else if opt == "rc" || opt.eq_ignore_ascii_case("rc=true") {
                rc_enabled = true;
            } else if let Some(val) = opt
                .strip_prefix("rc_addr=")
                .or_else(|| opt.strip_prefix("rc-addr="))
                && !val.is_empty()
            {
                rc_enabled = true;
                rc_addr = Some(val.to_owned());
            }
        }

        if !looks_like_google_drive(&source, &target, gvfs_name.as_deref()) {
            continue;
        }

        let remote = remote_name(&source);
        if remote.is_empty() {
            continue;
        }

        let rc_url = if rc_enabled {
            normalize_loopback_rc_url(rc_addr.as_deref().unwrap_or("127.0.0.1:5572"))
        } else {
            None
        };

        return Some(FstabGdrive {
            remote,
            mount_point: PathBuf::from(target),
            cache_dir,
            rc_url,
        });
    }
    None
}

/// Parses `/proc/self/mountinfo` and returns all active `fuse.rclone` mounts.
pub fn parse_mountinfo_rclone(content: &str) -> Vec<MountedRclone> {
    let mut mounts = Vec::new();
    for line in content.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let left_fields: Vec<&str> = left.split_ascii_whitespace().collect();
        let right_fields: Vec<&str> = right.split_ascii_whitespace().collect();
        let (Some(raw_target), Some(fstype), Some(raw_source)) = (
            left_fields.get(4),
            right_fields.first(),
            right_fields.get(1),
        ) else {
            continue;
        };
        if *fstype != "fuse.rclone" {
            continue;
        }
        mounts.push(MountedRclone {
            target: PathBuf::from(unescape_octal(raw_target)),
            source: unescape_octal(raw_source),
        });
    }
    mounts
}

/// Finds the active Google Drive mount among mounted `fuse.rclone` filesystems.
/// Prefers an exact match on `configured_target`, else falls back to a heuristic match
/// on source/target name (for manual `rclone mount` invocations outside `/etc/fstab`).
pub fn find_mounted_gdrive<'a>(
    mounts: &'a [MountedRclone],
    configured_target: Option<&Path>,
) -> Option<&'a MountedRclone> {
    if let Some(target) = configured_target
        && let Some(found) = mounts.iter().find(|m| m.target == target)
    {
        return Some(found);
    }
    mounts.iter().find(|m| {
        let target = m.target.to_string_lossy();
        looks_like_google_drive(&m.source, &target, None)
    })
}

/// Checks whether a `vfs/stats` `"fs"` string (e.g. `"Google Drive:"` or
/// `"Google Drive:Sub"`) belongs to the expected rclone remote.
pub fn fs_matches_remote(fs: &str, remote: &str) -> bool {
    let fs_remote = remote_name(fs);
    !fs_remote.is_empty() && fs_remote.eq_ignore_ascii_case(remote.trim())
}

/// Evaluates the operational state from a live rclone RC snapshot.
pub fn evaluate_rc(rc: &RcSnapshot) -> (GdriveState, Option<String>) {
    if rc.out_of_space {
        return (GdriveState::Error, Some("Cache plein".to_owned()));
    }
    if rc.errored_files > 0 {
        return (
            GdriveState::Error,
            Some(plural(
                rc.errored_files,
                "fichier en erreur",
                "fichiers en erreur",
            )),
        );
    }
    if rc.fatal_error {
        return (GdriveState::Error, Some("Erreur de synchro".to_owned()));
    }
    if rc.retrying_files > 0 {
        return (
            GdriveState::Error,
            Some(plural(
                rc.retrying_files,
                "envoi en échec",
                "envois en échec",
            )),
        );
    }
    let pending = rc.uploads_in_progress.saturating_add(rc.uploads_queued);
    if pending > 0 {
        return (GdriveState::Working, Some(format!("Envoi ({pending})…")));
    }
    if rc.active_transfers > 0 {
        return (GdriveState::Working, Some("Synchronisation…".to_owned()));
    }
    (GdriveState::Idle, None)
}

/// Evaluates the operational state when RC is unavailable, based on dirty files
/// found in rclone's `vfsMeta` disk cache.
pub fn evaluate_fallback(dirty_files: u64) -> (GdriveState, Option<String>) {
    if dirty_files > 0 {
        (
            GdriveState::Working,
            Some(format!("En attente ({dirty_files})…")),
        )
    } else {
        (GdriveState::Idle, None)
    }
}

/// Inspects a single JSON metadata file from `~/.cache/rclone/vfsMeta/<remote>/`
/// and returns `true` if `"Dirty": true`.
pub fn is_vfs_meta_dirty(json: &str) -> bool {
    #[derive(Deserialize)]
    struct VfsMeta {
        #[serde(rename = "Dirty", default)]
        dirty: bool,
    }
    serde_json::from_str::<VfsMeta>(json).is_ok_and(|meta| meta.dirty)
}

/// Extracts the remote name preceding the first `:` (trimmed).
pub fn remote_name(source: &str) -> String {
    source.split(':').next().unwrap_or("").trim().to_owned()
}

/// Returns whether `host_port` is strictly a loopback authority
/// (`127.0.0.1`, `localhost`, or `[::1]`) with an optional valid `u16` port,
/// rejecting userinfo (`@`), paths, queries, fragments, whitespace, and control bytes.
pub(crate) fn is_strict_loopback_authority(host_port: &str) -> bool {
    if host_port.is_empty()
        || host_port
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '@' | '/' | '?' | '#'))
    {
        return false;
    }
    let (host, port_part) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let Some((host, after)) = bracketed.split_once(']') else {
            return false;
        };
        if after.is_empty() {
            (host, None)
        } else if let Some(port) = after.strip_prefix(':') {
            (host, Some(port))
        } else {
            return false;
        }
    } else if let Some((host, port)) = host_port.split_once(':') {
        (host, Some(port))
    } else {
        (host_port, None)
    };
    if !matches!(host, "127.0.0.1" | "localhost" | "::1") {
        return false;
    }
    port_part.is_none_or(|port| !port.is_empty() && port.parse::<u16>().is_ok())
}

/// Normalizes an rclone `--rc-addr` value into an HTTP URL, accepting only
/// loopback hosts (`127.0.0.1`, `localhost`, `[::1]`).
pub fn normalize_loopback_rc_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let scheme = if trimmed.starts_with("https://") {
        "https"
    } else {
        "http"
    };
    let host_port = if let Some(port) = without_scheme.strip_prefix(':') {
        format!("127.0.0.1:{port}")
    } else {
        without_scheme.to_owned()
    };
    is_strict_loopback_authority(&host_port).then(|| format!("{scheme}://{host_port}"))
}

fn looks_like_google_drive(source: &str, target: &str, gvfs_name: Option<&str>) -> bool {
    let matches_hint = |s: &str| {
        let lower = s.to_ascii_lowercase();
        lower.contains("google") || lower.contains("gdrive")
    };
    matches_hint(source) || matches_hint(target) || gvfs_name.is_some_and(matches_hint)
}

fn plural(count: u64, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

/// Unescapes octal sequences (`\040` -> `' '`, `\011` -> `'\t'`, etc.) used in
/// `/etc/fstab` and `/proc/self/mountinfo`.
fn unescape_octal(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && (b'0'..=b'3').contains(&bytes[i + 1])
            && (b'0'..=b'7').contains(&bytes[i + 2])
            && (b'0'..=b'7').contains(&bytes[i + 3])
        {
            let val =
                ((bytes[i + 1] - b'0') << 6) | ((bytes[i + 2] - b'0') << 3) | (bytes[i + 3] - b'0');
            out.push(val);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_FSTAB: &str = "\
# System mounts
UUID=1234 / ext4 defaults 0 1
OneDrive: /mnt/onedrive rclone rw,noauto,user,cache_dir=/home/jimmy/.cache/rclone,vfs_cache_mode=full,x-gvfs-name=OneDrive 0 0
Google\\040Drive: /mnt/google-drive rclone rw,noauto,user,_netdev,args2env,config=/home/jimmy/.config/rclone/rclone.conf,cache_dir=/home/jimmy/.cache/rclone,vfs_cache_mode=full,rc,rc_addr=127.0.0.1:5572,rc_no_auth,x-gvfs-show,x-gvfs-name=Google%20Drive 0 0
";

    #[test]
    fn parses_google_drive_fstab_entry_and_ignores_onedrive() {
        let parsed = parse_fstab_gdrive(SAMPLE_FSTAB).unwrap();
        assert_eq!(parsed.remote, "Google Drive");
        assert_eq!(parsed.mount_point, PathBuf::from("/mnt/google-drive"));
        assert_eq!(
            parsed.cache_dir,
            Some(PathBuf::from("/home/jimmy/.cache/rclone"))
        );
        assert_eq!(parsed.rc_url.as_deref(), Some("http://127.0.0.1:5572"));
    }

    #[test]
    fn parses_fstab_without_rc_options() {
        let fstab =
            "Google\\040Drive: /mnt/google-drive rclone rw,noauto,user,vfs_cache_mode=full 0 0\n";
        let parsed = parse_fstab_gdrive(fstab).unwrap();
        assert_eq!(parsed.remote, "Google Drive");
        assert_eq!(parsed.rc_url, None);
        assert_eq!(parsed.cache_dir, None);
    }

    #[test]
    fn parses_fstab_with_bare_rc_flag() {
        let fstab = "gdrive: /mnt/gdrive rclone rw,noauto,rc 0 0\n";
        let parsed = parse_fstab_gdrive(fstab).unwrap();
        assert_eq!(parsed.remote, "gdrive");
        assert_eq!(parsed.rc_url.as_deref(), Some("http://127.0.0.1:5572"));
    }

    #[test]
    fn rejects_non_loopback_rc_addr() {
        assert_eq!(normalize_loopback_rc_url("0.0.0.0:5572"), None);
        assert_eq!(normalize_loopback_rc_url("192.168.1.2:5572"), None);
        assert_eq!(
            normalize_loopback_rc_url(":5572").as_deref(),
            Some("http://127.0.0.1:5572")
        );
        assert_eq!(
            normalize_loopback_rc_url("localhost:5573").as_deref(),
            Some("http://localhost:5573")
        );
        assert_eq!(
            normalize_loopback_rc_url("[::1]:5572").as_deref(),
            Some("http://[::1]:5572")
        );
    }

    #[test]
    fn parses_mountinfo_rclone_entries() {
        let mountinfo = "\
22 1 0:21 / /proc rw,nosuid - proc proc rw
33 42 0:75 / /mnt/google-drive rw,nosuid,nodev,relatime shared:480 - fuse.rclone Google\\040Drive: rw,user_id=1000,group_id=1000
34 42 0:76 / /mnt/onedrive rw - fuse.rclone OneDrive: rw
";
        let mounts = parse_mountinfo_rclone(mountinfo);
        assert_eq!(mounts.len(), 2);
        assert_eq!(mounts[0].target, PathBuf::from("/mnt/google-drive"));
        assert_eq!(mounts[0].source, "Google Drive:");

        let found = find_mounted_gdrive(&mounts, Some(Path::new("/mnt/google-drive"))).unwrap();
        assert_eq!(found.target, PathBuf::from("/mnt/google-drive"));

        let auto = find_mounted_gdrive(&mounts, None).unwrap();
        assert_eq!(auto.target, PathBuf::from("/mnt/google-drive"));
    }

    #[test]
    fn evaluates_rc_states() {
        let idle = RcSnapshot {
            fs: "Google Drive:".into(),
            ..Default::default()
        };
        assert_eq!(evaluate_rc(&idle), (GdriveState::Idle, None));

        let uploading = RcSnapshot {
            fs: "Google Drive:".into(),
            uploads_in_progress: 1,
            uploads_queued: 2,
            ..Default::default()
        };
        assert_eq!(
            evaluate_rc(&uploading),
            (GdriveState::Working, Some("Envoi (3)…".into()))
        );

        let downloading = RcSnapshot {
            fs: "Google Drive:".into(),
            active_transfers: 1,
            ..Default::default()
        };
        assert_eq!(
            evaluate_rc(&downloading),
            (GdriveState::Working, Some("Synchronisation…".into()))
        );

        let errored = RcSnapshot {
            fs: "Google Drive:".into(),
            errored_files: 2,
            uploads_queued: 2,
            ..Default::default()
        };
        assert_eq!(
            evaluate_rc(&errored),
            (GdriveState::Error, Some("2 fichiers en erreur".into()))
        );

        let retrying = RcSnapshot {
            fs: "Google Drive:".into(),
            retrying_files: 1,
            uploads_queued: 1,
            ..Default::default()
        };
        assert_eq!(
            evaluate_rc(&retrying),
            (GdriveState::Error, Some("1 envoi en échec".into()))
        );

        let full = RcSnapshot {
            fs: "Google Drive:".into(),
            out_of_space: true,
            ..Default::default()
        };
        assert_eq!(
            evaluate_rc(&full),
            (GdriveState::Error, Some("Cache plein".into()))
        );
    }

    #[test]
    fn evaluates_fallback_and_vfs_meta_dirty_flag() {
        assert!(!is_vfs_meta_dirty(r#"{"Size": 100, "Dirty": false}"#));
        assert!(is_vfs_meta_dirty(r#"{"Size": 100, "Dirty": true}"#));
        assert!(!is_vfs_meta_dirty("not json"));

        assert_eq!(evaluate_fallback(0), (GdriveState::Idle, None));
        assert_eq!(
            evaluate_fallback(3),
            (GdriveState::Working, Some("En attente (3)…".into()))
        );
    }

    #[test]
    fn matches_remote_names_case_insensitively() {
        assert!(fs_matches_remote("Google Drive:", "Google Drive"));
        assert!(fs_matches_remote("google drive:Docs", "Google Drive"));
        assert!(!fs_matches_remote("OneDrive:", "Google Drive"));
    }

    #[test]
    fn availability_glyphs_and_details_match_states() {
        let unavailable = Gdrive::unavailable();
        assert!(!unavailable.is_available());
        assert!(!unavailable.is_active());
        assert!(!unavailable.is_error());
        assert_eq!(unavailable.glyph(), Glyph::GdriveDisconnected);
        assert_eq!(unavailable.detail_text(), "Non configuré");

        let unmounted = Gdrive {
            state: GdriveState::Unmounted,
            mount_point: Some(PathBuf::from("/mnt/google-drive")),
            mounted: false,
            detail: None,
        };
        assert!(unmounted.is_available());
        assert!(!unmounted.is_active());
        assert_eq!(unmounted.glyph(), Glyph::GdriveDisconnected);
        assert_eq!(unmounted.detail_text(), "Non monté");

        let idle = Gdrive {
            state: GdriveState::Idle,
            mount_point: Some(PathBuf::from("/mnt/google-drive")),
            mounted: true,
            detail: None,
        };
        assert!(idle.is_available());
        assert!(idle.is_active());
        assert_eq!(idle.glyph(), Glyph::GdriveIdle);
        assert_eq!(idle.detail_text(), "À jour");

        let error = Gdrive {
            state: GdriveState::Error,
            mount_point: Some(PathBuf::from("/mnt/google-drive")),
            mounted: true,
            detail: Some("1 fichier en erreur".into()),
        };
        assert!(error.is_available());
        assert!(!error.is_active());
        assert!(error.is_error());
        assert_eq!(error.glyph(), Glyph::GdriveError);
        assert_eq!(error.detail_text(), "1 fichier en erreur");
    }
}
