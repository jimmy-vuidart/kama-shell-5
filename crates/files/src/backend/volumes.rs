//! Sidebar places and volumes backend: reads user dirs, GTK-compatible
//! bookmarks, `/etc/fstab` (`x-gvfs-show`), `/proc/self/mountinfo`, and
//! local/removable partitions from `org.freedesktop.UDisks2` over D-Bus (`zbus`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use tokio::process::Command;
use tokio::sync::Mutex;
use tracing::debug;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::backend::fs::home_dir;
use crate::model::places::{
    Bookmark, PlaceIcon, Volume, add_bookmark_line, format_bookmarks, merge_places,
    parse_bookmarks, parse_fstab_volumes, parse_mountinfo, parse_user_dirs, remove_bookmark_line,
};

/// Snapshot of the sidebar sections loaded asynchronously.
#[derive(Debug, Clone, Default)]
pub struct SidebarData {
    pub bookmarks: Vec<Bookmark>,
    pub volumes: Vec<Volume>,
}

/// Loads bookmarks and all volumes (`fstab` + `UDisks2`) asynchronously.
pub async fn load_sidebar() -> SidebarData {
    let bookmarks = tokio::task::spawn_blocking(load_bookmarks_sync)
        .await
        .unwrap_or_default();

    let (mut fstab_vols, mounted_targets) = tokio::task::spawn_blocking(load_fstab_sync)
        .await
        .unwrap_or_default();

    // Append local/removable partitions discovered via UDisks2 that are not already in fstab.
    if let Ok(udisks_vols) = query_udisks_volumes(&fstab_vols, &mounted_targets).await {
        fstab_vols.extend(udisks_vols);
    }

    SidebarData {
        bookmarks,
        volumes: fstab_vols,
    }
}

fn config_home() -> Option<PathBuf> {
    coquille_config::paths::xdg_config_home()
}

fn bookmarks_path() -> Option<PathBuf> {
    config_home().map(|c| c.join("gtk-3.0/bookmarks"))
}

fn load_bookmarks_sync() -> Vec<Bookmark> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let user_dirs_content = config_home()
        .and_then(|c| std::fs::read_to_string(c.join("user-dirs.dirs")).ok())
        .unwrap_or_default();
    let user_dirs = parse_user_dirs(&user_dirs_content, &home);

    let bookmarks_content = bookmarks_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let bookmarks = parse_bookmarks(&bookmarks_content);

    merge_places(user_dirs, bookmarks)
}

/// Adds a folder to `~/.config/gtk-3.0/bookmarks` (plain text, zero GTK dependency),
/// preserving any non-`file://` entries verbatim.
pub async fn add_bookmark(path: PathBuf) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let Some(file) = bookmarks_path() else {
            return Err("Dossier de configuration introuvable.".to_owned());
        };
        let label = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Dossier")
            .to_owned();
        let existing = std::fs::read_to_string(&file).ok();
        let base = existing.unwrap_or_else(|| format_bookmarks(&load_bookmarks_sync()));
        let updated = add_bookmark_line(&base, &path, &label);
        if updated == base && file.exists() {
            return Ok(());
        }
        coquille_config::write_atomic(&file, updated.as_bytes(), 0o644, true)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Removes a folder from `~/.config/gtk-3.0/bookmarks`, preserving non-`file://` lines.
pub async fn remove_bookmark(path: PathBuf) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let Some(file) = bookmarks_path() else {
            return Ok(());
        };
        let Ok(content) = std::fs::read_to_string(&file) else {
            return Ok(());
        };
        let updated = remove_bookmark_line(&content, &path);
        coquille_config::write_atomic(&file, updated.as_bytes(), 0o644, true)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn load_fstab_sync() -> (Vec<Volume>, HashSet<PathBuf>) {
    let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mounted = parse_mountinfo(&mountinfo);
    let fstab = std::fs::read_to_string("/etc/fstab").unwrap_or_default();
    let vols = parse_fstab_volumes(&fstab, &mounted);
    (vols, mounted)
}

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

static SYSTEM_BUS: Mutex<Option<zbus::Connection>> = Mutex::const_new(None);

async fn system_bus() -> zbus::Result<zbus::Connection> {
    let mut slot = SYSTEM_BUS.lock().await;
    if let Some(conn) = slot.as_ref() {
        return Ok(conn.clone());
    }
    let conn = zbus::Connection::system().await?;
    *slot = Some(conn.clone());
    Ok(conn)
}

async fn reset_system_bus() {
    *SYSTEM_BUS.lock().await = None;
}

/// Queries `org.freedesktop.UDisks2` for user-relevant block filesystems
/// (USB sticks, external drives, unmounted Windows/NTFS/ext4 partitions).
async fn query_udisks_volumes(
    existing_fstab: &[Volume],
    _mounted: &HashSet<PathBuf>,
) -> Result<Vec<Volume>, String> {
    let conn = system_bus().await.map_err(|e| e.to_string())?;
    let proxy = zbus::Proxy::new(
        &conn,
        "org.freedesktop.UDisks2",
        "/org/freedesktop/UDisks2",
        "org.freedesktop.DBus.ObjectManager",
    )
    .await
    .map_err(|e| e.to_string())?;

    let objects: ManagedObjects = match proxy.call("GetManagedObjects", &()).await {
        Ok(objects) => objects,
        Err(err) => {
            reset_system_bus().await;
            return Err(err.to_string());
        }
    };

    let existing_targets: HashSet<PathBuf> = existing_fstab
        .iter()
        .filter_map(|v| v.mount_point.clone())
        .collect();
    let existing_uuids: HashSet<String> = existing_fstab
        .iter()
        .filter_map(|v| v.device.strip_prefix("UUID=").map(str::to_ascii_lowercase))
        .collect();

    let mut result = Vec::new();
    for (obj_path, ifaces) in &objects {
        let Some(block) = ifaces.get("org.freedesktop.UDisks2.Block") else {
            continue;
        };
        let Some(fs) = ifaces.get("org.freedesktop.UDisks2.Filesystem") else {
            continue;
        };

        let hint_ignore = prop_bool(block, "HintIgnore").unwrap_or(false);
        if hint_ignore {
            continue;
        }
        let id_usage = prop_str(block, "IdUsage").unwrap_or_default();
        if id_usage != "filesystem" {
            continue;
        }
        let uuid = prop_str(block, "IdUUID").unwrap_or_default();
        if !uuid.is_empty() && existing_uuids.contains(&uuid.to_ascii_lowercase()) {
            continue;
        }

        let mount_points = prop_byte_string_array(fs, "MountPoints");
        let mount_point = mount_points.into_iter().next().map(PathBuf::from);

        // Skip root / boot / system mounts already managed by the OS or fstab.
        if let Some(ref mp) = mount_point
            && (is_system_mount(mp) || existing_targets.contains(mp))
        {
            continue;
        }

        let label = prop_str(block, "IdLabel")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                mount_point
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| {
                let sz = prop_u64(block, "Size").unwrap_or(0);
                if sz > 0 {
                    format!("Volume {}", crate::model::entry::format_bytes(sz))
                } else {
                    "Disque".to_owned()
                }
            });

        let fstype = prop_str(block, "IdType").unwrap_or_default();
        if fstype == "vfat" && label.eq_ignore_ascii_case("efi") {
            continue;
        }
        let device = prop_cstr(block, "Device").unwrap_or_else(|| obj_path.to_string());
        let mounted = mount_point.is_some();

        result.push(Volume {
            label,
            mount_point,
            device,
            fstype,
            mounted,
            from_fstab: false,
            udisks_object: Some(obj_path.to_string()),
            icon: PlaceIcon::Drive,
        });
    }

    result.sort_by_key(|a| a.label.to_lowercase());
    debug!(count = result.len(), "discovered UDisks2 volumes");
    Ok(result)
}

fn is_system_mount(p: &Path) -> bool {
    p == Path::new("/")
        || p == Path::new("/home")
        || p == Path::new("/boot")
        || p == Path::new("/boot/efi")
        || p == Path::new("/root")
        || p == Path::new("/srv")
        || p.starts_with("/var")
        || p.starts_with("/usr")
        || p.starts_with("/etc")
}

/// Mounts a volume (`fstab` via `mount <target>`, or `UDisks2` over D-Bus) and
/// returns its mount point path.
pub async fn mount_volume(volume: Volume) -> Result<PathBuf, String> {
    if volume.from_fstab {
        let target = volume
            .mount_point
            .ok_or_else(|| "Point de montage inconnu.".to_owned())?;
        let out = Command::new("mount")
            .arg(&target)
            .output()
            .await
            .map_err(|e| format!("Impossible de lancer mount : {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "Impossible de monter {} : {}",
                volume.label,
                err.trim()
            ));
        }
        return Ok(target);
    }

    let obj = volume
        .udisks_object
        .ok_or_else(|| "Volume non montable.".to_owned())?;
    let conn = system_bus()
        .await
        .map_err(|e| format!("Bus système inaccessible : {e}"))?;
    let proxy = zbus::Proxy::new(
        &conn,
        "org.freedesktop.UDisks2",
        obj.as_str(),
        "org.freedesktop.UDisks2.Filesystem",
    )
    .await
    .map_err(|e| e.to_string())?;
    let opts: HashMap<&str, Value<'_>> = HashMap::new();
    let mount_path: String = proxy
        .call("Mount", &(opts,))
        .await
        .map_err(|e| format!("Impossible de monter {} : {e}", volume.label))?;
    Ok(PathBuf::from(mount_path))
}

/// Unmounts / ejects a volume.
pub async fn unmount_volume(volume: Volume) -> Result<(), String> {
    if volume.from_fstab {
        let target = volume
            .mount_point
            .ok_or_else(|| "Point de montage inconnu.".to_owned())?;
        let out = Command::new("umount")
            .arg(&target)
            .output()
            .await
            .map_err(|e| format!("Impossible de lancer umount : {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "Impossible d'éjecter {} : {}",
                volume.label,
                err.trim()
            ));
        }
        return Ok(());
    }

    let obj = volume
        .udisks_object
        .ok_or_else(|| "Volume non démontable.".to_owned())?;
    let conn = system_bus()
        .await
        .map_err(|e| format!("Bus système inaccessible : {e}"))?;
    let proxy = zbus::Proxy::new(
        &conn,
        "org.freedesktop.UDisks2",
        obj.as_str(),
        "org.freedesktop.UDisks2.Filesystem",
    )
    .await
    .map_err(|e| e.to_string())?;
    let opts: HashMap<&str, Value<'_>> = HashMap::new();
    let _: () = proxy
        .call("Unmount", &(opts,))
        .await
        .map_err(|e| format!("Impossible d'éjecter {} : {e}", volume.label))?;
    Ok(())
}

fn prop_str(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let val = map.get(key)?;
    String::try_from(val.clone()).ok()
}

fn prop_bool(map: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    let val = map.get(key)?;
    bool::try_from(val.clone()).ok()
}

fn prop_u64(map: &HashMap<String, OwnedValue>, key: &str) -> Option<u64> {
    let val = map.get(key)?;
    u64::try_from(val.clone()).ok()
}

fn prop_cstr(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let val = map.get(key)?;
    let bytes: Vec<u8> = Vec::try_from(val.clone()).ok()?;
    let trimmed = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
    Some(String::from_utf8_lossy(trimmed).into_owned())
}

fn prop_byte_string_array(map: &HashMap<String, OwnedValue>, key: &str) -> Vec<String> {
    let Some(val) = map.get(key) else {
        return Vec::new();
    };
    let Ok(list) = Vec::<Vec<u8>>::try_from(val.clone()) else {
        return Vec::new();
    };
    list.into_iter()
        .map(|bytes| {
            let trimmed = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
            String::from_utf8_lossy(trimmed).into_owned()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_mounts_are_not_volumes() {
        for system in [
            "/",
            "/home",
            "/boot",
            "/boot/efi",
            "/root",
            "/srv",
            "/var/log",
            "/usr/local",
            "/etc",
        ] {
            assert!(is_system_mount(Path::new(system)), "{system}");
        }
        for volume in [
            "/mnt/data",
            "/media/jimmy/USB",
            "/run/media/jimmy/Disque",
            "/home/jimmy/gdrive",
            "/variable",
        ] {
            assert!(!is_system_mount(Path::new(volume)), "{volume}");
        }
    }
}
