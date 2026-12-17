//! Google Drive (rclone FUSE mount) status backend: discovers the mount from
//! `/etc/fstab` and `/proc/self/mountinfo`, queries rclone's local RC API
//! (`vfs/stats`, `core/stats`, `vfs/queue`) when reachable, and falls back to
//! mount health + VFS disk-cache metadata (`Dirty` flag) otherwise.

#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "linux")]
use std::time::Duration;

use iced::Subscription;
#[cfg(target_os = "linux")]
use iced::futures::channel::mpsc::Sender;
#[cfg(target_os = "linux")]
use iced::futures::{SinkExt, Stream};
#[cfg(target_os = "linux")]
use serde::Deserialize;
#[cfg(target_os = "linux")]
use tokio::sync::mpsc;
#[cfg(target_os = "linux")]
use tracing::{debug, info, warn};

use super::Update;
#[cfg(target_os = "linux")]
use super::{Backend, Request};
#[cfg(target_os = "linux")]
use crate::model::gdrive::{
    FstabGdrive, Gdrive, GdriveState, RcSnapshot, evaluate_fallback, evaluate_rc,
    find_mounted_gdrive, fs_matches_remote, is_vfs_meta_dirty, parse_fstab_gdrive,
    parse_mountinfo_rclone, remote_name,
};

#[cfg(target_os = "linux")]
const IDLE_POLL: Duration = Duration::from_secs(3);
#[cfg(target_os = "linux")]
const ACTIVE_POLL: Duration = Duration::from_secs(1);
#[cfg(target_os = "linux")]
const RC_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(target_os = "linux")]
const STAT_TIMEOUT: Duration = Duration::from_secs(3);
#[cfg(target_os = "linux")]
const MOUNT_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(target_os = "linux")]
pub fn subscription() -> Subscription<Update> {
    Subscription::run(service)
}

#[cfg(not(target_os = "linux"))]
pub fn subscription() -> Subscription<Update> {
    Subscription::none()
}

#[cfg(target_os = "linux")]
fn service() -> impl Stream<Item = Update> {
    iced::stream::channel(4, async move |mut output: Sender<Update>| {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let _ = output.send(Update::Link(Backend::Gdrive, tx)).await;

        let agent = build_agent();
        let stat_in_flight = Arc::new(AtomicBool::new(false));
        let mut last_sent: Option<Gdrive> = None;
        let mut sticky_mount_error: Option<String> = None;

        loop {
            let mut snapshot = probe(&agent, &stat_in_flight).await;

            // If the mount is now up (mounted externally or via click), clear any
            // previous mount failure message.
            if snapshot.mounted {
                sticky_mount_error = None;
            } else if snapshot.state == GdriveState::Unmounted
                && let Some(err) = &sticky_mount_error
            {
                snapshot.state = GdriveState::Error;
                snapshot.detail = Some(err.clone());
            }

            let delay = if snapshot.state == GdriveState::Working {
                ACTIVE_POLL
            } else {
                IDLE_POLL
            };
            send_if_changed(&mut output, &mut last_sent, snapshot).await;

            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                req = rx.recv() => {
                    match req {
                        Some(Request::GdriveMount) => {
                            handle_mount_request(&mut output, &mut last_sent, &mut sticky_mount_error).await;
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
            }
        }
    })
}

#[cfg(target_os = "linux")]
async fn handle_mount_request(
    output: &mut Sender<Update>,
    last_sent: &mut Option<Gdrive>,
    sticky_mount_error: &mut Option<String>,
) {
    let fstab = tokio::task::spawn_blocking(read_fstab).await.ok().flatten();
    let Some(entry) = fstab else {
        return;
    };
    let target = entry.mount_point;
    info!(mount = %target.display(), "mounting Google Drive via fstab");

    send_if_changed(
        output,
        last_sent,
        Gdrive {
            state: GdriveState::Working,
            mount_point: Some(target.clone()),
            mounted: false,
            detail: Some("Montage…".to_owned()),
        },
    )
    .await;

    let result = tokio::time::timeout(
        MOUNT_TIMEOUT,
        tokio::process::Command::new("mount")
            .arg("--")
            .arg(&target)
            .kill_on_drop(true)
            .output(),
    )
    .await;

    match result {
        Ok(Ok(out)) if out.status.success() => {
            *sticky_mount_error = None;
            info!(mount = %target.display(), "mounted Google Drive");
        }
        Ok(Ok(out)) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            warn!(mount = %target.display(), stderr = stderr.trim(), "mount failed");
            *sticky_mount_error = Some("Échec du montage".to_owned());
        }
        Ok(Err(error)) => {
            warn!(mount = %target.display(), %error, "cannot run mount");
            *sticky_mount_error = Some("Échec du montage".to_owned());
        }
        Err(_) => {
            warn!(mount = %target.display(), "mount timed out");
            *sticky_mount_error = Some("Montage expiré".to_owned());
        }
    }
}

#[cfg(target_os = "linux")]
async fn send_if_changed(output: &mut Sender<Update>, last_sent: &mut Option<Gdrive>, now: Gdrive) {
    if last_sent.as_ref() != Some(&now) {
        *last_sent = Some(now.clone());
        let _ = output.send(Update::Gdrive(now)).await;
    }
}

#[cfg(target_os = "linux")]
fn read_fstab() -> Option<FstabGdrive> {
    let content = std::fs::read_to_string("/etc/fstab").ok()?;
    parse_fstab_gdrive(&content)
}

#[cfg(target_os = "linux")]
async fn probe_mount_alive(mount_point: PathBuf, in_flight: &Arc<AtomicBool>) -> bool {
    // At most one probe thread at a time, kept off Tokio's `spawn_blocking`
    // pool so a FUSE mount stuck in uninterruptible sleep (`D`) cannot exhaust it.
    if in_flight
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let flag = Arc::clone(in_flight);
    let spawned = std::thread::Builder::new()
        .name("gdrive-stat".to_owned())
        .spawn(move || {
            struct Guard(Arc<AtomicBool>);
            impl Drop for Guard {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            let _guard = Guard(flag);
            let _ = tx.send(std::fs::metadata(&mount_point).is_ok());
        });
    if spawned.is_err() {
        in_flight.store(false, Ordering::Release);
        return false;
    }
    tokio::time::timeout(STAT_TIMEOUT, rx)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
async fn probe(agent: &ureq::Agent, stat_in_flight: &Arc<AtomicBool>) -> Gdrive {
    let discovered = tokio::task::spawn_blocking(|| {
        let fstab = read_fstab();
        let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        let mounts = parse_mountinfo_rclone(&mountinfo);
        let mounted =
            find_mounted_gdrive(&mounts, fstab.as_ref().map(|f| f.mount_point.as_path())).cloned();
        (fstab, mounted)
    })
    .await
    .ok();

    let Some((fstab, mounted)) = discovered else {
        return Gdrive::unavailable();
    };

    let Some(active_mount) = mounted else {
        return match fstab {
            Some(entry) => Gdrive {
                state: GdriveState::Unmounted,
                mount_point: Some(entry.mount_point),
                mounted: false,
                detail: None,
            },
            None => Gdrive::unavailable(),
        };
    };

    let mount_point = active_mount.target.clone();
    let remote = fstab
        .as_ref()
        .map(|f| f.remote.clone())
        .unwrap_or_else(|| remote_name(&active_mount.source));
    let cache_dir = fstab.as_ref().and_then(|f| f.cache_dir.clone());
    let rc_url = fstab.as_ref().and_then(|f| f.rc_url.clone());

    // Fast mount liveness check wrapped in a timeout so a hung FUSE mount never stalls.
    let stat_ok = probe_mount_alive(mount_point.clone(), stat_in_flight).await;

    if !stat_ok {
        return Gdrive {
            state: GdriveState::Error,
            mount_point: Some(mount_point),
            mounted: true,
            detail: Some("Montage inaccessible".to_owned()),
        };
    }

    // Prefer rclone's local RC API when configured (gives exact upload progress and errors).
    if let Some(url) = rc_url {
        let agent = agent.clone();
        let expected_remote = remote.clone();
        let rc = tokio::task::spawn_blocking(move || fetch_rc_snapshot(&agent, &url))
            .await
            .ok()
            .flatten();
        if let Some(rc) = rc {
            if fs_matches_remote(&rc.fs, &expected_remote) {
                let (state, detail) = evaluate_rc(&rc);
                return Gdrive {
                    state,
                    mount_point: Some(mount_point),
                    mounted: true,
                    detail,
                };
            }
            debug!(
                rc_fs = %rc.fs,
                expected = %expected_remote,
                "rclone RC belongs to a different remote, falling back to VFS metadata"
            );
        }
    }

    // Fallback: inspect rclone's VFS disk-cache metadata directory for dirty files.
    let dirty_files = tokio::task::spawn_blocking(move || count_dirty_vfs_meta(cache_dir, &remote))
        .await
        .unwrap_or(0);
    let (state, detail) = evaluate_fallback(dirty_files);
    Gdrive {
        state,
        mount_point: Some(mount_point),
        mounted: true,
        detail,
    }
}

#[cfg(target_os = "linux")]
fn build_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(RC_TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .build()
        .into()
}

#[cfg(target_os = "linux")]
fn post_json(agent: &ureq::Agent, url: &str) -> Option<String> {
    let mut response = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send("{}")
        .ok()?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return None;
    }
    response.body_mut().read_to_string().ok()
}

#[cfg(target_os = "linux")]
#[derive(Debug, Deserialize)]
struct VfsStatsResponse {
    #[serde(default)]
    fs: String,
    #[serde(rename = "diskCache", default)]
    disk_cache: VfsDiskCache,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Default, Deserialize)]
struct VfsDiskCache {
    #[serde(rename = "uploadsInProgress", default)]
    uploads_in_progress: u64,
    #[serde(rename = "uploadsQueued", default)]
    uploads_queued: u64,
    #[serde(rename = "erroredFiles", default)]
    errored_files: u64,
    #[serde(rename = "outOfSpace", default)]
    out_of_space: bool,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Default, Deserialize)]
struct CoreStatsResponse {
    #[serde(rename = "fatalError", default)]
    fatal_error: bool,
    #[serde(default)]
    transferring: Vec<serde_json::Value>,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Default, Deserialize)]
struct VfsQueueResponse {
    #[serde(default)]
    queue: Vec<VfsQueueItem>,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Default, Deserialize)]
struct VfsQueueItem {
    #[serde(default)]
    tries: u64,
    #[serde(default)]
    uploading: bool,
}

#[cfg(target_os = "linux")]
fn fetch_rc_snapshot(agent: &ureq::Agent, base_url: &str) -> Option<RcSnapshot> {
    let vfs_json = post_json(agent, &format!("{base_url}/vfs/stats"))?;
    let vfs: VfsStatsResponse = serde_json::from_str(&vfs_json).ok()?;

    let core: CoreStatsResponse = post_json(agent, &format!("{base_url}/core/stats"))
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();

    // Only query `vfs/queue` when something is queued or errored to keep polling cheap.
    let retrying_files = if vfs.disk_cache.uploads_queued > 0 || vfs.disk_cache.errored_files > 0 {
        post_json(agent, &format!("{base_url}/vfs/queue"))
            .and_then(|json| serde_json::from_str::<VfsQueueResponse>(&json).ok())
            .map(|q| {
                q.queue
                    .iter()
                    .filter(|item| !item.uploading && item.tries > 0)
                    .count() as u64
            })
            .unwrap_or(0)
    } else {
        0
    };

    Some(RcSnapshot {
        fs: vfs.fs,
        uploads_in_progress: vfs.disk_cache.uploads_in_progress,
        uploads_queued: vfs.disk_cache.uploads_queued,
        errored_files: vfs.disk_cache.errored_files,
        out_of_space: vfs.disk_cache.out_of_space,
        active_transfers: core.transferring.len() as u64,
        fatal_error: core.fatal_error,
        retrying_files,
    })
}

#[cfg(target_os = "linux")]
fn count_dirty_vfs_meta(cache_dir: Option<PathBuf>, remote: &str) -> u64 {
    if remote.is_empty()
        || remote.starts_with('/')
        || remote.contains('/')
        || remote.contains('\\')
        || remote.contains('\0')
        || remote.contains("..")
    {
        return 0;
    }
    let base = cache_dir.or_else(default_rclone_cache_dir);
    let Some(base) = base else {
        return 0;
    };
    let meta_root = base.join("vfsMeta").join(remote);
    if !meta_root.is_dir() {
        return 0;
    }
    walk_dirty_meta(&meta_root)
}

#[cfg(target_os = "linux")]
fn default_rclone_cache_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CACHE_HOME") {
        return Some(PathBuf::from(dir).join("rclone"));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".cache/rclone"))
}

#[cfg(target_os = "linux")]
fn walk_dirty_meta(dir: &Path) -> u64 {
    let mut dirty = 0;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            dirty += walk_dirty_meta(&path);
        } else if ft.is_file()
            && let Ok(content) = std::fs::read_to_string(&path)
            && is_vfs_meta_dirty(&content)
        {
            dirty += 1;
        }
    }
    dirty
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    fn spawn_mock_rc(
        vfs_stats: &'static str,
        core_stats: &'static str,
        vfs_queue: &'static str,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let body = if first_line.contains("/vfs/stats") {
                    vfs_stats
                } else if first_line.contains("/core/stats") {
                    core_stats
                } else if first_line.contains("/vfs/queue") {
                    vfs_queue
                } else {
                    "{}"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn rc_snapshot_parses_idle_and_retrying_uploads() {
        let agent = build_agent();

        let idle_url = spawn_mock_rc(
            r#"{"fs":"Google Drive:","diskCache":{"uploadsInProgress":0,"uploadsQueued":0,"erroredFiles":0,"outOfSpace":false}}"#,
            r#"{"fatalError":false}"#,
            r#"{"queue":[]}"#,
        );
        let snap = fetch_rc_snapshot(&agent, &idle_url).unwrap();
        assert_eq!(snap.fs, "Google Drive:");
        assert_eq!(evaluate_rc(&snap), (GdriveState::Idle, None));

        let retry_url = spawn_mock_rc(
            r#"{"fs":"Google Drive:","diskCache":{"uploadsInProgress":0,"uploadsQueued":1,"erroredFiles":0,"outOfSpace":false}}"#,
            r#"{"fatalError":false}"#,
            r#"{"queue":[{"name":"doc.pdf","tries":2,"uploading":false}]}"#,
        );
        let snap = fetch_rc_snapshot(&agent, &retry_url).unwrap();
        assert_eq!(snap.retrying_files, 1);
        assert_eq!(
            evaluate_rc(&snap),
            (GdriveState::Error, Some("1 envoi en échec".into()))
        );
    }

    #[test]
    fn walks_nested_vfs_meta_directories_for_dirty_files() {
        let root =
            std::env::temp_dir().join(format!("coquille-gdrive-test-{}", std::process::id()));
        let nested = root.join("sub");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(root.join("clean.pdf"), r#"{"Dirty":false,"Size":10}"#).unwrap();
        std::fs::write(nested.join("dirty.pdf"), r#"{"Dirty":true,"Size":20}"#).unwrap();

        assert_eq!(walk_dirty_meta(&root), 1);

        let _ = std::fs::remove_dir_all(&root);
    }
}
