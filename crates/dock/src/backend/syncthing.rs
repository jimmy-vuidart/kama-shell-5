//! Syncthing status backend: auto-discovers `config.xml`, queries the local
//! REST API, and follows `/rest/events` in real time.

use std::collections::HashMap;
use std::path::PathBuf;
#[cfg(not(windows))]
use std::process::Stdio;
use std::time::Duration;

use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use serde::Deserialize;
use tracing::{debug, info};

use super::Update;
#[cfg(not(windows))]
use crate::model::syncthing::parse_cli_config_path;
use crate::model::syncthing::{
    DeviceInfo, FolderInfo, FolderState, GuiConfig, Syncthing, evaluate_state, parse_config_xml,
};

const SHORT_TIMEOUT: Duration = Duration::from_secs(4);
const EVENTS_SERVER_TIMEOUT_SECS: u64 = 30;
const EVENTS_CLIENT_TIMEOUT: Duration = Duration::from_secs(36);
const RETRY_DELAY: Duration = Duration::from_secs(5);
const EVENT_FILTER: &str = "StateChanged,FolderPaused,FolderResumed,DevicePaused,DeviceResumed,DeviceConnected,DeviceDisconnected,FolderCompletion,ConfigSaved,StartupComplete";

pub fn subscription() -> Subscription<Update> {
    Subscription::run(service)
}

fn service() -> impl Stream<Item = Update> {
    iced::stream::channel(4, async move |mut output: Sender<Update>| {
        let mut last_sent: Option<Syncthing> = None;

        loop {
            let config = tokio::task::spawn_blocking(discover_config)
                .await
                .ok()
                .flatten();

            let Some(config) = config else {
                send_if_changed(&mut output, &mut last_sent, Syncthing::disconnected()).await;
                tokio::time::sleep(RETRY_DELAY).await;
                continue;
            };

            let web_url = config.service_url();
            let loopback = config.is_loopback();
            if !loopback && !web_url.starts_with("https://") {
                tracing::warn!(%web_url, "refusing to send Syncthing API key over plain HTTP to non-loopback host");
                send_if_changed(&mut output, &mut last_sent, Syncthing::disconnected()).await;
                tokio::time::sleep(RETRY_DELAY).await;
                continue;
            }
            let short_agent = build_agent(&config, SHORT_TIMEOUT);
            let events_agent = build_agent(&config, EVENTS_CLIENT_TIMEOUT);

            let initial = {
                let agent = short_agent.clone();
                let url = web_url.clone();
                let key = config.api_key.clone();
                tokio::task::spawn_blocking(move || fetch_initial(&agent, &url, &key))
                    .await
                    .ok()
                    .flatten()
            };

            let Some(mut tracker) = initial else {
                debug!(%web_url, "Syncthing API unreachable");
                send_if_changed(&mut output, &mut last_sent, Syncthing::disconnected()).await;
                tokio::time::sleep(RETRY_DELAY).await;
                continue;
            };

            info!(%web_url, "connected to Syncthing API");
            let current = tracker.snapshot(&web_url);
            send_if_changed(&mut output, &mut last_sent, current).await;

            // Real-time event loop until connection drops.
            loop {
                let since = tracker.last_event_id;
                let agent = events_agent.clone();
                let url = web_url.clone();
                let key = config.api_key.clone();
                let polled =
                    tokio::task::spawn_blocking(move || poll_events(&agent, &url, &key, since))
                        .await
                        .ok()
                        .flatten();

                let Some(events) = polled else {
                    debug!(%web_url, "Syncthing event stream interrupted");
                    send_if_changed(&mut output, &mut last_sent, Syncthing::disconnected()).await;
                    tokio::time::sleep(RETRY_DELAY).await;
                    break;
                };

                let mut need_full_refresh = false;
                let mut refreshed_folders: Vec<String> = Vec::new();
                let mut refreshed_devices: Vec<String> = Vec::new();

                for event in events {
                    if event.id > tracker.last_event_id {
                        tracker.last_event_id = event.id;
                    }
                    match event.kind.as_str() {
                        "ConfigSaved" | "StartupComplete" => {
                            need_full_refresh = true;
                        }
                        "StateChanged" => {
                            if let (Some(folder_id), Some(to)) = (
                                event.data.get("folder").and_then(|v| v.as_str()),
                                event.data.get("to").and_then(|v| v.as_str()),
                            ) {
                                tracker.set_folder_state(folder_id, FolderState::from_api(to));
                            }
                        }
                        "FolderPaused" => {
                            if let Some(folder_id) = event.data.get("id").and_then(|v| v.as_str()) {
                                tracker.set_folder_paused(folder_id, true);
                            }
                        }
                        "FolderResumed" => {
                            if let Some(folder_id) = event.data.get("id").and_then(|v| v.as_str()) {
                                tracker.set_folder_paused(folder_id, false);
                                refreshed_folders.push(folder_id.to_owned());
                            }
                        }
                        "DevicePaused" => {
                            if let Some(device_id) =
                                event.data.get("device").and_then(|v| v.as_str())
                            {
                                tracker.set_device_paused(device_id, true);
                            }
                        }
                        "DeviceResumed" => {
                            if let Some(device_id) =
                                event.data.get("device").and_then(|v| v.as_str())
                            {
                                tracker.set_device_paused(device_id, false);
                            }
                        }
                        "DeviceConnected" => {
                            if let Some(device_id) = event.data.get("id").and_then(|v| v.as_str()) {
                                tracker.set_device_connected(device_id, true);
                                refreshed_devices.push(device_id.to_owned());
                            }
                        }
                        "DeviceDisconnected" => {
                            if let Some(device_id) = event.data.get("id").and_then(|v| v.as_str()) {
                                tracker.set_device_connected(device_id, false);
                            }
                        }
                        "FolderCompletion" => {
                            if let (Some(device_id), Some(folder_id), Some(completion)) = (
                                event.data.get("device").and_then(|v| v.as_str()),
                                event.data.get("folder").and_then(|v| v.as_str()),
                                event.data.get("completion").and_then(|v| v.as_f64()),
                            ) {
                                tracker.set_completion(device_id, folder_id, completion);
                            }
                        }
                        _ => {}
                    }
                }

                if need_full_refresh {
                    let agent = short_agent.clone();
                    let url = web_url.clone();
                    let key = config.api_key.clone();
                    let next =
                        tokio::task::spawn_blocking(move || fetch_initial(&agent, &url, &key))
                            .await
                            .ok()
                            .flatten();
                    match next {
                        Some(mut fresh) => {
                            fresh.last_event_id = fresh.last_event_id.max(tracker.last_event_id);
                            tracker = fresh;
                        }
                        None => {
                            send_if_changed(&mut output, &mut last_sent, Syncthing::disconnected())
                                .await;
                            tokio::time::sleep(RETRY_DELAY).await;
                            break;
                        }
                    }
                } else if !refreshed_folders.is_empty() || !refreshed_devices.is_empty() {
                    let agent = short_agent.clone();
                    let url = web_url.clone();
                    let key = config.api_key.clone();
                    let updates = tokio::task::spawn_blocking(move || {
                        let folder_states: Vec<(String, FolderState)> = refreshed_folders
                            .into_iter()
                            .filter_map(|id| {
                                let state = fetch_folder_state(&agent, &url, &key, &id)?;
                                Some((id, state))
                            })
                            .collect();
                        let device_syncing: Vec<(String, bool)> = refreshed_devices
                            .into_iter()
                            .filter_map(|id| {
                                let syncing = fetch_device_syncing(&agent, &url, &key, &id)?;
                                Some((id, syncing))
                            })
                            .collect();
                        (folder_states, device_syncing)
                    })
                    .await
                    .ok();

                    if let Some((folder_states, device_syncing)) = updates {
                        for (id, state) in folder_states {
                            tracker.set_folder_state(&id, state);
                        }
                        for (id, syncing) in device_syncing {
                            tracker.set_device_syncing(&id, syncing);
                        }
                    }
                }

                let current = tracker.snapshot(&web_url);
                send_if_changed(&mut output, &mut last_sent, current).await;
            }
        }
    })
}

async fn send_if_changed(
    output: &mut Sender<Update>,
    last_sent: &mut Option<Syncthing>,
    now: Syncthing,
) {
    if last_sent.as_ref() != Some(&now) {
        *last_sent = Some(now.clone());
        let _ = output.send(Update::Syncthing(now)).await;
    }
}

fn discover_config() -> Option<GuiConfig> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("STCONFDIR") {
        candidates.push(PathBuf::from(dir).join("config.xml"));
    }
    if let Some(dir) = std::env::var_os("STHOMEDIR") {
        candidates.push(PathBuf::from(dir).join("config.xml"));
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Syncthing").join("config.xml"));
    }
    #[cfg(not(windows))]
    if let Some(path) = cli_config_path() {
        candidates.push(PathBuf::from(path));
    }
    if let Some(state_dir) = coquille_config::paths::xdg_state_home() {
        candidates.push(state_dir.join("syncthing/config.xml"));
    }
    if let Some(config_dir) = coquille_config::paths::xdg_config_home() {
        candidates.push(config_dir.join("syncthing/config.xml"));
    }

    for path in candidates {
        let Ok(xml) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(cfg) = parse_config_xml(&xml) {
            return Some(cfg);
        }
    }
    None
}

#[cfg(not(windows))]
fn cli_config_path() -> Option<String> {
    for args in [&["serve", "--paths"][..], &["paths"][..]] {
        let output = std::process::Command::new("syncthing")
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(path) = parse_cli_config_path(&stdout) {
                return Some(path);
            }
        }
    }
    None
}

fn build_agent(config: &GuiConfig, timeout: Duration) -> ureq::Agent {
    let loopback = config.is_loopback();
    let mut builder = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(0);
    if loopback {
        builder = builder.proxy(None);
    } else {
        builder = builder.https_only(true);
    }
    // Syncthing uses a self-signed certificate when HTTPS is enabled on localhost.
    if config.tls && loopback {
        builder = builder.tls_config(
            ureq::tls::TlsConfig::builder()
                .disable_verification(true)
                .build(),
        );
    }
    builder.build().into()
}

fn get_json(agent: &ureq::Agent, url: &str, api_key: &str) -> Option<String> {
    let mut response = agent.get(url).header("X-API-Key", api_key).call().ok()?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return None;
    }
    response.body_mut().read_to_string().ok()
}

#[derive(Debug, Deserialize)]
struct SystemStatus {
    #[serde(rename = "myID")]
    my_id: String,
}

#[derive(Debug, Deserialize)]
struct ApiFolderConfig {
    id: String,
    #[serde(default)]
    paused: bool,
}

#[derive(Debug, Deserialize)]
struct ApiDeviceConfig {
    #[serde(rename = "deviceID")]
    device_id: String,
    #[serde(default)]
    paused: bool,
}

#[derive(Debug, Deserialize)]
struct ConnectionsResponse {
    #[serde(default)]
    connections: HashMap<String, ApiConnection>,
}

#[derive(Debug, Deserialize)]
struct ApiConnection {
    #[serde(default)]
    connected: bool,
    #[serde(default)]
    paused: bool,
}

#[derive(Debug, Deserialize)]
struct DbStatusResponse {
    #[serde(default)]
    state: String,
}

#[derive(Debug, Deserialize)]
struct DbCompletionResponse {
    #[serde(default = "full_completion")]
    completion: f64,
}

fn full_completion() -> f64 {
    100.0
}

#[derive(Debug, Deserialize)]
struct ApiEvent {
    id: u64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    data: serde_json::Value,
}

struct Tracker {
    my_id: String,
    folders: Vec<FolderInfo>,
    devices: Vec<DeviceInfo>,
    /// Per `(device_id, folder_id)` completion percentage from `FolderCompletion` events.
    completions: HashMap<(String, String), f64>,
    last_event_id: u64,
}

impl Tracker {
    fn snapshot(&self, web_url: &str) -> Syncthing {
        Syncthing {
            state: evaluate_state(&self.my_id, &self.folders, &self.devices),
            web_url: Some(web_url.to_owned()),
        }
    }

    fn set_folder_state(&mut self, id: &str, state: FolderState) {
        if let Some(folder) = self.folders.iter_mut().find(|f| f.id == id) {
            folder.state = state;
            if state == FolderState::Paused {
                folder.paused = true;
            }
        }
    }

    fn set_folder_paused(&mut self, id: &str, paused: bool) {
        if let Some(folder) = self.folders.iter_mut().find(|f| f.id == id) {
            folder.paused = paused;
            folder.state = if paused {
                FolderState::Paused
            } else {
                FolderState::Idle
            };
        }
    }

    fn set_device_paused(&mut self, id: &str, paused: bool) {
        if let Some(device) = self.devices.iter_mut().find(|d| d.id == id) {
            device.paused = paused;
            if paused {
                device.connected = false;
                device.syncing = false;
            }
        }
    }

    fn set_device_connected(&mut self, id: &str, connected: bool) {
        if let Some(device) = self.devices.iter_mut().find(|d| d.id == id) {
            device.connected = connected;
            if !connected {
                device.syncing = false;
                self.completions.retain(|(dev, _), _| dev != id);
            }
        }
    }

    fn set_device_syncing(&mut self, id: &str, syncing: bool) {
        if let Some(device) = self.devices.iter_mut().find(|d| d.id == id) {
            device.syncing = syncing;
        }
    }

    fn set_completion(&mut self, device_id: &str, folder_id: &str, completion: f64) {
        self.completions
            .insert((device_id.to_owned(), folder_id.to_owned()), completion);
        let syncing = self
            .completions
            .iter()
            .any(|((dev, _), pct)| dev == device_id && *pct < 100.0);
        self.set_device_syncing(device_id, syncing);
    }
}

fn fetch_initial(agent: &ureq::Agent, base_url: &str, api_key: &str) -> Option<Tracker> {
    let status_json = get_json(agent, &format!("{base_url}/rest/system/status"), api_key)?;
    let status: SystemStatus = serde_json::from_str(&status_json).ok()?;

    let folders_json = get_json(agent, &format!("{base_url}/rest/config/folders"), api_key)?;
    let api_folders: Vec<ApiFolderConfig> = serde_json::from_str(&folders_json).ok()?;

    let devices_json = get_json(agent, &format!("{base_url}/rest/config/devices"), api_key)?;
    let api_devices: Vec<ApiDeviceConfig> = serde_json::from_str(&devices_json).ok()?;

    let conns_json = get_json(
        agent,
        &format!("{base_url}/rest/system/connections"),
        api_key,
    )?;
    let conns: ConnectionsResponse = serde_json::from_str(&conns_json).ok()?;

    let mut folders = Vec::with_capacity(api_folders.len());
    for folder in api_folders {
        let state = if folder.paused {
            FolderState::Paused
        } else {
            fetch_folder_state(agent, base_url, api_key, &folder.id).unwrap_or(FolderState::Idle)
        };
        folders.push(FolderInfo {
            id: folder.id,
            paused: folder.paused,
            state,
        });
    }

    let mut devices = Vec::with_capacity(api_devices.len());
    for device in api_devices {
        let conn = conns.connections.get(&device.device_id);
        let paused = device.paused || conn.is_some_and(|c| c.paused);
        let connected = !paused && conn.is_some_and(|c| c.connected);
        let syncing = if connected && device.device_id != status.my_id {
            fetch_device_syncing(agent, base_url, api_key, &device.device_id).unwrap_or(false)
        } else {
            false
        };
        devices.push(DeviceInfo {
            id: device.device_id,
            paused,
            connected,
            syncing,
        });
    }

    // Event ids are **per subscription**, not global: `/rest/events` without the
    // `events=` filter is a different subscription with a different — much larger —
    // counter. Seeding `since` from it would silently discard every filtered event
    // (the dock then stayed stuck on its startup snapshot), so ask the very same
    // filter used by `poll_events` for its latest id.
    let last_event_id = get_json(
        agent,
        &format!("{base_url}/rest/events?events={EVENT_FILTER}&limit=1&timeout=0"),
        api_key,
    )
    .and_then(|json| serde_json::from_str::<Vec<ApiEvent>>(&json).ok())
    .and_then(|events| events.last().map(|e| e.id))
    .unwrap_or(0);

    Some(Tracker {
        my_id: status.my_id,
        folders,
        devices,
        completions: HashMap::new(),
        last_event_id,
    })
}

fn fetch_folder_state(
    agent: &ureq::Agent,
    base_url: &str,
    api_key: &str,
    folder_id: &str,
) -> Option<FolderState> {
    let encoded = encode_query_param(folder_id);
    let json = get_json(
        agent,
        &format!("{base_url}/rest/db/status?folder={encoded}"),
        api_key,
    )?;
    let parsed: DbStatusResponse = serde_json::from_str(&json).ok()?;
    Some(FolderState::from_api(&parsed.state))
}

fn fetch_device_syncing(
    agent: &ureq::Agent,
    base_url: &str,
    api_key: &str,
    device_id: &str,
) -> Option<bool> {
    let encoded = encode_query_param(device_id);
    let json = get_json(
        agent,
        &format!("{base_url}/rest/db/completion?device={encoded}"),
        api_key,
    )?;
    let parsed: DbCompletionResponse = serde_json::from_str(&json).ok()?;
    Some(parsed.completion < 100.0)
}

fn poll_events(
    agent: &ureq::Agent,
    base_url: &str,
    api_key: &str,
    since: u64,
) -> Option<Vec<ApiEvent>> {
    let url = format!(
        "{base_url}/rest/events?since={since}&events={EVENT_FILTER}&timeout={EVENTS_SERVER_TIMEOUT_SECS}"
    );
    let json = get_json(agent, &url, api_key)?;
    serde_json::from_str::<Vec<ApiEvent>>(&json).ok()
}

fn encode_query_param(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encodes_folder_ids_safely() {
        assert_eq!(encode_query_param("abc-123_x.y~"), "abc-123_x.y~");
        assert_eq!(encode_query_param("my folder/1&2"), "my%20folder%2F1%262");
    }
}
