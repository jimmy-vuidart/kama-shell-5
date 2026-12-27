//! XDG Desktop Portal `FileChooser` backend (`org.freedesktop.impl.portal.FileChooser`)
//! implemented in pure Rust over D-Bus (`zbus`).
//!
//! Run with `coquille-files --portal --session` to follow the shell session,
//! or `--portal` for standalone use. Each incoming `OpenFile` / `SaveFile` / `SaveFiles`
//! request spawns `coquille-files` in modal picker mode so multiple dialogs or
//! cancellation via `org.freedesktop.impl.portal.Request::Close` never block
//! the D-Bus service.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::future::pending;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use tokio::io::unix::AsyncFd;
use tokio::net::UnixStream;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Mutex, RwLock, oneshot, watch};
use tracing::{info, warn};
use zbus::fdo::{DBusProxy, RequestNameFlags};
use zbus::zvariant::{ObjectPath, OwnedValue, Value};
use zbus::{Connection, ObjectServer, interface};

use crate::model::picker::{FilterRule, PickerFilter, PickerMode, PickerRequest, PickerResponse};
use crate::model::places::encode_file_uri;

pub const PORTAL_BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.coquille-files";
pub const PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";

/// Runs the portal for as long as it owns its bus name and the session is alive.
pub fn run_portal_daemon(require_session: bool, until_pid: Option<u32>) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Tokio runtime error: {e}"))?;

    rt.block_on(async move {
        let mut terminate = signal(SignalKind::terminate())
            .map_err(|e| format!("Surveillance de SIGTERM impossible : {e}"))?;
        let process = match until_pid {
            Some(pid) => {
                let pid = i32::try_from(pid)
                    .ok()
                    .filter(|&pid| pid > 0)
                    .and_then(Pid::from_raw)
                    .ok_or_else(|| format!("PID de session invalide : {pid}"))?;
                let fd = match pidfd_open(pid, PidfdFlags::empty()) {
                    Ok(fd) => fd,
                    Err(rustix::io::Errno::SRCH) => return Ok(()),
                    Err(e) => return Err(format!("Surveillance du PID {pid} impossible : {e}")),
                };
                let fd = AsyncFd::new(fd)
                    .map_err(|e| format!("Surveillance du PID {pid} impossible : {e}"))?;
                Some(fd)
            }
            None => None,
        };

        let socket = coquille_ipc::socket_from_env();
        let gui_env = if std::env::var_os("WAYLAND_DISPLAY").is_none() || socket.is_none() {
            read_session_gui_env().await
        } else {
            Vec::new()
        };
        let socket = if socket.is_none() && require_session {
            gui_env.iter().find_map(|(key, value)| {
                (key == coquille_ipc::SOCKET_ENV).then(|| PathBuf::from(value))
            })
        } else {
            socket
        };
        let session = match socket {
            Some(path) => Some(UnixStream::connect(&path).await.map_err(|e| {
                format!(
                    "Connexion à la session coquille ({}) impossible : {e}",
                    path.display()
                )
            })?),
            None if require_session => return Err("Aucune session coquille en cours".to_owned()),
            None => None,
        };

        let conn = Connection::session()
            .await
            .map_err(|e| format!("Connexion au bus D-Bus de session impossible : {e}"))?;

        let dialogs = Arc::new(Dialogs::default());
        let service = FileChooserPortal {
            dialogs: Arc::clone(&dialogs),
            gui_env,
        };

        conn.object_server()
            .at(PORTAL_OBJECT_PATH, service)
            .await
            .map_err(|e| format!("Enregistrement objet portail impossible : {e}"))?;

        let reason = {
            let dbus = DBusProxy::new(&conn).await.map_err(|e| e.to_string())?;
            // Subscribe before claiming the name so an immediate replacement is seen.
            let mut lost = dbus
                .receive_name_lost_with_args(&[(0, PORTAL_BUS_NAME)])
                .await
                .map_err(|e| e.to_string())?;
            let flags = RequestNameFlags::AllowReplacement | RequestNameFlags::DoNotQueue;
            conn.request_name_with_flags(PORTAL_BUS_NAME, flags)
                .await
                .map_err(|e| format!("Impossible de réserver {PORTAL_BUS_NAME} : {e}"))?;

            info!(bus_name = PORTAL_BUS_NAME, "FileChooser portal ready");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => "interrupted",
                _ = terminate.recv() => "terminated",
                _ = conn.closed() => "D-Bus disconnected",
                signal = lost.next() => {
                    if signal.is_some() { "D-Bus name lost" } else { "D-Bus disconnected" }
                }
                _ = session_ended(session) => "compositor disconnected",
                _ = process_ended(process) => "watched process exited",
            }
        };

        info!(reason, "stopping FileChooser portal");
        dialogs.stopping.send_replace(true);
        let _ = conn
            .object_server()
            .remove::<FileChooserPortal, _>(PORTAL_OBJECT_PATH)
            .await;
        // Wait for picker children and their request files to be gone before
        // dropping the runtime. Allow pending cancellation replies to go out.
        drop(dialogs.running.write().await);
        let _ = tokio::time::timeout(Duration::from_secs(1), conn.graceful_shutdown()).await;
        Ok(())
    })
}

async fn session_ended(session: Option<UnixStream>) {
    if let Some(mut stream) = session {
        // The socket carries snapshots. Drain them and stop on EOF or error.
        let _ = tokio::io::copy(&mut stream, &mut tokio::io::sink()).await;
    } else {
        pending().await
    }
}

async fn process_ended(process: Option<AsyncFd<OwnedFd>>) {
    if let Some(fd) = process {
        let _ = fd.readable().await;
    } else {
        pending().await
    }
}

#[derive(Default)]
struct Dialogs {
    active: Mutex<HashMap<String, ActiveRequest>>,
    stopping: watch::Sender<bool>,
    running: RwLock<()>,
}

struct ActiveRequest {
    cancel_tx: Option<oneshot::Sender<()>>,
}

struct PortalRequestHandle {
    handle_path: String,
    dialogs: Arc<Dialogs>,
}

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl PortalRequestHandle {
    async fn close(&self) {
        let mut guard = self.dialogs.active.lock().await;
        if let Some(req) = guard.get_mut(&self.handle_path)
            && let Some(tx) = req.cancel_tx.take()
        {
            let _ = tx.send(());
        }
    }
}

struct FileChooserPortal {
    dialogs: Arc<Dialogs>,
    gui_env: Vec<(String, String)>,
}

#[interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooserPortal {
    async fn open_file(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        _parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedValue>)> {
        let multiple = opt_bool(&options, "multiple").unwrap_or(false);
        let directory = opt_bool(&options, "directory").unwrap_or(false);
        let mode = if directory {
            PickerMode::OpenDirectory
        } else if multiple {
            PickerMode::OpenMultiple
        } else {
            PickerMode::OpenFile
        };
        let req = build_request(mode, app_id, title, &options);
        Ok(self.run_dialog(server, handle, req).await)
    }

    async fn save_file(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        _parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedValue>)> {
        let req = build_request(PickerMode::SaveFile, app_id, title, &options);
        Ok(self.run_dialog(server, handle, req).await)
    }

    async fn save_files(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        _parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedValue>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedValue>)> {
        let req = build_request(PickerMode::SaveFiles, app_id, title, &options);
        Ok(self.run_dialog(server, handle, req).await)
    }
}

impl FileChooserPortal {
    async fn run_dialog(
        &self,
        server: &ObjectServer,
        handle: ObjectPath<'_>,
        request: PickerRequest,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let _running = self.dialogs.running.read().await;
        let mut stopping = self.dialogs.stopping.subscribe();
        let cancelled = || build_dbus_result(&request, PickerResponse::cancelled());
        if *stopping.borrow() {
            return cancelled();
        }

        let (cancel_tx, cancel_rx) = oneshot::channel();
        let handle_path = handle.as_str();
        {
            let mut guard = self.dialogs.active.lock().await;
            let Entry::Vacant(entry) = guard.entry(handle_path.to_owned()) else {
                return cancelled();
            };
            entry.insert(ActiveRequest {
                cancel_tx: Some(cancel_tx),
            });
        }

        let req_obj = PortalRequestHandle {
            handle_path: handle_path.to_owned(),
            dialogs: Arc::clone(&self.dialogs),
        };
        if !matches!(server.at(handle.clone(), req_obj).await, Ok(true)) {
            self.dialogs.active.lock().await.remove(handle_path);
            return cancelled();
        }

        let cancel = async {
            tokio::select! {
                _ = cancel_rx => {},
                _ = stopping.wait_for(|stopping| *stopping) => {},
            }
        };
        let response = spawn_picker_process(&request, &self.gui_env, cancel).await;

        let _ = server
            .remove::<PortalRequestHandle, _>(handle.clone())
            .await;
        self.dialogs.active.lock().await.remove(handle_path);
        build_dbus_result(&request, response)
    }
}

/// Returns whether `name` is a single safe path segment (no separators, `.`,
/// `..`, root/prefix, or null bytes).
pub fn is_single_filename(name: &str) -> bool {
    if name.is_empty() || name.contains('\0') {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

fn create_private_file(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(contents)
}

async fn spawn_picker_process(
    request: &PickerRequest,
    gui_env: &[(String, String)],
    cancel: impl Future<Output = ()>,
) -> PickerResponse {
    let exe = resolve_picker_exe();

    // The directory and both exchange files are removed on every exit path.
    let base = coquille_config::paths::runtime_dir().unwrap_or_else(std::env::temp_dir);
    let Ok(dir) = tempfile::Builder::new()
        .prefix("coquille-files-picker-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(base)
    else {
        return PickerResponse::cancelled();
    };
    let req_file = dir.path().join("request.json");
    let res_file = dir.path().join("response.json");

    let Ok(json) = serde_json::to_string(request) else {
        return PickerResponse::cancelled();
    };
    if create_private_file(&req_file, json.as_bytes()).is_err() {
        return PickerResponse::cancelled();
    }
    if create_private_file(&res_file, &[]).is_err() {
        return PickerResponse::cancelled();
    }

    let mut cmd = tokio::process::Command::new(&exe);
    cmd.kill_on_drop(true)
        .arg("--pick-request")
        .arg(&req_file)
        .arg("--pick-response")
        .arg(&res_file);

    for (key, val) in gui_env {
        if std::env::var_os(key).is_none() {
            cmd.env(key, val);
        }
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(error) => {
            warn!(exe = %exe.display(), %error, "failed to spawn picker UI");
            return PickerResponse::cancelled();
        }
    };

    tokio::select! {
        biased;
        _ = cancel => {
            if let Err(error) = child.kill().await {
                warn!(%error, "cannot stop picker UI");
            }
            PickerResponse::cancelled()
        }
        _ = child.wait() => std::fs::read_to_string(&res_file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(PickerResponse::cancelled),
    }
}

/// Resolves the `coquille-files` executable even if the running portal binary
/// was replaced on disk by `scripts/install.sh` (`/proc/self/exe` -> `... (deleted)`).
fn resolve_picker_exe() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let cleaned = strip_deleted_suffix(&exe);
        if cleaned.is_file() {
            return cleaned;
        }
    }
    if let Some(arg0) = std::env::args_os().next() {
        let p = PathBuf::from(arg0);
        if p.is_absolute() && p.is_file() {
            return p;
        }
    }
    PathBuf::from("coquille-files")
}

fn strip_deleted_suffix(path: &std::path::Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_suffix(" (deleted)") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

async fn read_session_gui_env() -> Vec<(String, String)> {
    let mut vars = Vec::new();
    let output = tokio::process::Command::new("systemctl")
        .args(["--user", "show-environment"])
        .kill_on_drop(true)
        .output();
    if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(1), output).await
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=')
                && matches!(k, "WAYLAND_DISPLAY" | coquille_ipc::SOCKET_ENV | "DISPLAY")
                && !v.is_empty()
            {
                vars.push((k.to_owned(), v.to_owned()));
            }
        }
    }
    vars
}

fn build_request(
    mode: PickerMode,
    app_id: &str,
    title: &str,
    options: &HashMap<String, OwnedValue>,
) -> PickerRequest {
    let accept_label = opt_str(options, "accept_label")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| mode.default_accept_label().to_owned());

    let title = if title.trim().is_empty() {
        mode.default_title().to_owned()
    } else {
        title.to_owned()
    };

    let initial_dir = opt_byte_path(options, "current_folder");
    let initial_name = opt_str(options, "current_name").filter(|name| is_single_filename(name));
    let filters = opt_filters(options);
    let active_filter = if filters.is_empty() { None } else { Some(0) };
    let save_files = opt_byte_paths(options, "files")
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|name| is_single_filename(name))
        .collect();

    PickerRequest {
        mode,
        title,
        app_id: app_id.to_owned(),
        accept_label,
        initial_dir,
        initial_name,
        filters,
        active_filter,
        save_files,
    }
}

fn build_dbus_result(
    request: &PickerRequest,
    response: PickerResponse,
) -> (u32, HashMap<String, OwnedValue>) {
    let mut results: HashMap<String, OwnedValue> = HashMap::new();
    if response.code == 0 {
        let uris: Vec<String> = response.paths.iter().map(|p| encode_file_uri(p)).collect();
        if let Ok(val) = OwnedValue::try_from(Value::from(uris)) {
            results.insert("uris".to_owned(), val);
        }
        if let Some(idx) = response.selected_filter
            && let Some(filter) = request.filters.get(idx)
        {
            let rules: Vec<(u32, String)> = filter
                .rules
                .iter()
                .map(|r| match r {
                    FilterRule::Glob(g) => (0u32, g.clone()),
                    FilterRule::Mime(m) => (1u32, m.clone()),
                })
                .collect();
            if let Ok(val) = OwnedValue::try_from(Value::from((filter.label.clone(), rules))) {
                results.insert("current_filter".to_owned(), val);
            }
        }
    }
    (response.code, results)
}

fn opt_bool(options: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    let v = options.get(key)?;
    bool::try_from(v.clone()).ok()
}

fn opt_str(options: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let v = options.get(key)?;
    String::try_from(v.clone()).ok()
}

fn opt_byte_path(options: &HashMap<String, OwnedValue>, key: &str) -> Option<PathBuf> {
    let v = options.get(key)?;
    let bytes: Vec<u8> = Vec::try_from(v.clone()).ok()?;
    let trimmed = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(String::from_utf8_lossy(trimmed).into_owned()))
}

fn opt_byte_paths(options: &HashMap<String, OwnedValue>, key: &str) -> Vec<PathBuf> {
    let Some(v) = options.get(key) else {
        return Vec::new();
    };
    let Ok(list) = Vec::<Vec<u8>>::try_from(v.clone()) else {
        return Vec::new();
    };
    list.into_iter()
        .filter_map(|bytes| {
            let trimmed = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
            (!trimmed.is_empty())
                .then(|| PathBuf::from(String::from_utf8_lossy(trimmed).into_owned()))
        })
        .collect()
}

type RawFilter = (String, Vec<(u32, String)>);

fn opt_filters(options: &HashMap<String, OwnedValue>) -> Vec<PickerFilter> {
    let Some(v) = options.get("filters") else {
        return Vec::new();
    };
    let Ok(raw) = Vec::<RawFilter>::try_from(v.clone()) else {
        return Vec::new();
    };
    raw.into_iter()
        .map(|(label, patterns)| {
            let rules = patterns
                .into_iter()
                .map(|(kind, pat)| {
                    if kind == 1 {
                        FilterRule::Mime(pat)
                    } else {
                        FilterRule::Glob(pat)
                    }
                })
                .collect();
            PickerFilter { label, rules }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_deleted_suffix_recovers_replaced_binary_path() {
        let deleted = PathBuf::from("/home/jimmy/.local/bin/coquille-files (deleted)");
        assert_eq!(
            strip_deleted_suffix(&deleted),
            PathBuf::from("/home/jimmy/.local/bin/coquille-files")
        );
        let normal = PathBuf::from("/home/jimmy/.local/bin/coquille-files");
        assert_eq!(strip_deleted_suffix(&normal), normal);
    }

    #[test]
    fn dbus_result_encodes_file_uris_and_current_filter() {
        let req = PickerRequest {
            mode: PickerMode::OpenFile,
            title: "Ouvrir".to_owned(),
            app_id: "org.mozilla.firefox".to_owned(),
            accept_label: "Ouvrir".to_owned(),
            initial_dir: None,
            initial_name: None,
            filters: vec![PickerFilter {
                label: "Images".to_owned(),
                rules: vec![FilterRule::Glob("*.png".to_owned())],
            }],
            active_filter: Some(0),
            save_files: Vec::new(),
        };
        let resp = PickerResponse {
            code: 0,
            paths: vec![PathBuf::from("/home/jimmy/ma photo.png")],
            selected_filter: Some(0),
        };
        let (code, map) = build_dbus_result(&req, resp);
        assert_eq!(code, 0);
        let uris: Vec<String> = Vec::try_from(map.get("uris").unwrap().clone()).unwrap();
        assert_eq!(uris, vec!["file:///home/jimmy/ma%20photo.png"]);
        assert!(map.contains_key("current_filter"));
    }

    #[test]
    fn single_filename_rejects_traversal_and_separators() {
        assert!(is_single_filename("rapport.pdf"));
        assert!(is_single_filename(".gitignore"));
        for bad in ["", ".", "..", "../etc", "a/b", "/abs", "a\0b"] {
            assert!(!is_single_filename(bad), "{bad:?} should be rejected");
        }
    }
}
