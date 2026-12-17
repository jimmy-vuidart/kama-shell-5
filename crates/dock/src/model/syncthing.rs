//! Pure Syncthing status model: parses `config.xml` and `syncthing serve --paths`,
//! and computes the indicator state following `gnome-shell-extension-syncthing-indicator`.

use coquille_ui::glyph::Glyph;

/// Overall state of the local Syncthing daemon, matching the four symbolic icons
/// of `gnome-shell-extension-syncthing-indicator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncthingState {
    /// Connected, at least one online peer and active folder, nothing syncing.
    Idle,
    /// Actively syncing or scanning a folder, or a connected peer is syncing.
    Working,
    /// Connected to the daemon, but all peers or all folders are paused / offline.
    Paused,
    /// Not detected, not configured, or daemon unreachable.
    #[default]
    Disconnected,
}

/// Snapshot held by the dock for the Syncthing indicator and control-center card.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Syncthing {
    pub state: SyncthingState,
    /// Web UI URL discovered from Syncthing's `config.xml`.
    pub web_url: Option<String>,
}

impl Syncthing {
    pub fn disconnected() -> Self {
        Self::default()
    }

    /// Whether the daemon is reachable and exposes a Web UI URL to open.
    pub fn is_available(&self) -> bool {
        self.state != SyncthingState::Disconnected && self.web_url.is_some()
    }

    /// Whether the control-center tile should be highlighted with the accent color.
    pub fn is_active(&self) -> bool {
        matches!(self.state, SyncthingState::Idle | SyncthingState::Working)
    }

    /// The symbolic icon for the current state.
    pub fn glyph(&self) -> Glyph {
        match self.state {
            SyncthingState::Idle => Glyph::SyncthingIdle,
            SyncthingState::Working => Glyph::SyncthingWorking,
            SyncthingState::Paused => Glyph::SyncthingPaused,
            SyncthingState::Disconnected => Glyph::SyncthingDisconnected,
        }
    }

    /// Short French status line shown under « Syncthing » in the control center.
    pub fn detail(&self) -> &'static str {
        match self.state {
            SyncthingState::Idle => "À jour",
            SyncthingState::Working => "Synchronisation…",
            SyncthingState::Paused => "Suspendu",
            SyncthingState::Disconnected => "Non détecté",
        }
    }
}

/// GUI/REST API connection settings extracted from Syncthing's `config.xml`.
#[derive(Clone, PartialEq, Eq)]
pub struct GuiConfig {
    pub enabled: bool,
    pub tls: bool,
    pub address: String,
    pub api_key: String,
}

impl std::fmt::Debug for GuiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuiConfig")
            .field("enabled", &self.enabled)
            .field("tls", &self.tls)
            .field("address", &self.address)
            .field("api_key", &"[redacted]")
            .finish()
    }
}

impl GuiConfig {
    /// Normalizes `<address>` and prepends `http://` or `https://`.
    pub fn service_url(&self) -> String {
        let addr = self.address.trim();
        if addr.starts_with("http://") || addr.starts_with("https://") {
            return addr.trim_end_matches('/').to_owned();
        }
        let host_port = normalize_address(addr);
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://{host_port}")
    }

    /// Whether the normalized address points strictly to the local loopback interface.
    pub fn is_loopback(&self) -> bool {
        let url = self.service_url();
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .unwrap_or(&url);
        crate::model::gdrive::is_strict_loopback_authority(rest)
    }
}

fn normalize_address(addr: &str) -> String {
    let trimmed = addr.trim().trim_end_matches('/');
    if let Some(port) = trimmed.strip_prefix(':') {
        return format!("127.0.0.1:{port}");
    }
    if let Some(port) = trimmed.strip_prefix("0.0.0.0:") {
        return format!("127.0.0.1:{port}");
    }
    if let Some(port) = trimmed.strip_prefix("[::]:") {
        return format!("[::1]:{port}");
    }
    if let Some(port) = trimmed.strip_prefix(":::") {
        return format!("[::1]:{port}");
    }
    trimmed.to_owned()
}

/// Extracts `<gui>` connection settings from Syncthing's `config.xml`.
/// Returns `None` if `<gui>` is missing, disabled, or lacks `<address>` or `<apikey>`.
pub fn parse_config_xml(xml: &str) -> Option<GuiConfig> {
    let gui_start = xml.find("<gui")?;
    let after_gui = &xml[gui_start..];
    // Ensure `<gui` is followed by whitespace, `>`, or `/` (not `<guisettings>`).
    let next_byte = after_gui.as_bytes().get(4).copied()?;
    if !matches!(next_byte, b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/') {
        return None;
    }
    let open_end = after_gui.find('>')?;
    let attrs = &after_gui[4..open_end];
    if attrs.trim_end().ends_with('/') {
        return None;
    }
    let body_and_rest = &after_gui[open_end + 1..];
    let close_idx = body_and_rest.find("</gui>")?;
    let body = &body_and_rest[..close_idx];

    let enabled = xml_attr(attrs, "enabled").is_none_or(|v| !v.eq_ignore_ascii_case("false"));
    if !enabled {
        return None;
    }
    let tls = xml_attr(attrs, "tls").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let address = xml_tag_text(body, "address")?.trim().to_owned();
    let api_key = xml_tag_text(body, "apikey")?.trim().to_owned();
    if address.is_empty() || api_key.is_empty() {
        return None;
    }

    Some(GuiConfig {
        enabled,
        tls,
        address,
        api_key,
    })
}

fn xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while let Some(pos) = rest.find(name) {
        let before_ok = pos == 0 || rest.as_bytes()[pos - 1].is_ascii_whitespace();
        let after = &rest[pos + name.len()..];
        if before_ok {
            let trimmed = after.trim_start();
            if let Some(after_eq) = trimmed.strip_prefix('=') {
                let val_part = after_eq.trim_start();
                let quote = val_part.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let inner = &val_part[quote.len_utf8()..];
                    let end = inner.find(quote)?;
                    return Some(&inner[..end]);
                }
            }
        }
        rest = after;
    }
    None
}

fn xml_tag_text(body: &str, tag: &str) -> Option<String> {
    let open_prefix = format!("<{tag}");
    let close_tag = format!("</{tag}>");
    let mut rest = body;
    while let Some(start) = rest.find(&open_prefix) {
        let after_name = &rest[start + open_prefix.len()..];
        let next = after_name.as_bytes().first().copied()?;
        if matches!(next, b'>' | b' ' | b'\t' | b'\r' | b'\n') {
            let open_end = after_name.find('>')?;
            let content = &after_name[open_end + 1..];
            let end = content.find(&close_tag)?;
            return Some(unescape_xml(&content[..end]));
        }
        rest = after_name;
    }
    None
}

fn unescape_xml(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// Parses the `Configuration file:` path from `syncthing serve --paths` or `syncthing paths`.
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_cli_config_path(stdout: &str) -> Option<String> {
    let mut lines = stdout.lines();
    while let Some(line) = lines.next() {
        if line.trim() == "Configuration file:" {
            let path = lines.next()?.trim();
            if !path.is_empty() {
                return Some(path.to_owned());
            }
        }
    }
    None
}

/// Mapped operational state of a Syncthing folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderState {
    Idle,
    Working,
    Paused,
    Erroneous,
    Unknown,
}

impl FolderState {
    /// Maps a Syncthing `/rest/db/status` or `StateChanged` folder state string.
    pub fn from_api(raw: &str) -> Self {
        match raw {
            "idle" => Self::Idle,
            "syncing" | "scanning" | "sync-waiting" | "sync-preparing" | "clean-waiting"
            | "scan-waiting" => Self::Working,
            "paused" | "unshared" => Self::Paused,
            "outofsync" | "faileditems" | "error" => Self::Erroneous,
            _ => Self::Unknown,
        }
    }
}

/// Runtime state of a configured local folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderInfo {
    pub id: String,
    pub paused: bool,
    pub state: FolderState,
}

/// Runtime state of a configured Syncthing device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub paused: bool,
    pub connected: bool,
    /// Whether any shared folder with this remote peer has completion < 100 %.
    pub syncing: bool,
}

/// Computes the aggregate host state following `HostDevice.determineState()` in
/// `gnome-shell-extension-syncthing-indicator`:
///
/// - If no remote device is online (all paused, disconnected, or none configured)
///   → `Paused`.
/// - If any online remote device is syncing → `Working`.
/// - Otherwise inspects local folders: any active `Working` folder → `Working`,
///   any active non-paused folder → `Idle`, else `Paused`.
pub fn evaluate_state(
    my_id: &str,
    folders: &[FolderInfo],
    devices: &[DeviceInfo],
) -> SyncthingState {
    let mut any_online_peer = false;
    for device in devices.iter().filter(|d| d.id != my_id) {
        if !device.paused && device.connected {
            any_online_peer = true;
            if device.syncing {
                return SyncthingState::Working;
            }
        }
    }

    if !any_online_peer {
        return SyncthingState::Paused;
    }

    let mut any_active_folder = false;
    for folder in folders {
        if folder.paused || folder.state == FolderState::Paused {
            continue;
        }
        if folder.state == FolderState::Working {
            return SyncthingState::Working;
        }
        any_active_folder = true;
    }

    if any_active_folder {
        SyncthingState::Idle
    } else {
        SyncthingState::Paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_XML: &str = r#"
<configuration version="37">
    <gui enabled="true" tls="false" debugging="false">
        <address>127.0.0.1:8384</address>
        <apikey>abc123XYZ</apikey>
        <theme>default</theme>
    </gui>
</configuration>
"#;

    #[test]
    fn parses_standard_gui_config() {
        let cfg = parse_config_xml(SAMPLE_XML).unwrap();
        assert!(cfg.enabled);
        assert!(!cfg.tls);
        assert_eq!(cfg.address, "127.0.0.1:8384");
        assert_eq!(cfg.api_key, "abc123XYZ");
        assert_eq!(cfg.service_url(), "http://127.0.0.1:8384");
        assert!(cfg.is_loopback());
    }

    #[test]
    fn normalizes_wildcard_and_tls_addresses() {
        let xml = r#"<configuration><gui tls="true" enabled="true"><address>0.0.0.0:8384</address><apikey>k&amp;1</apikey></gui></configuration>"#;
        let cfg = parse_config_xml(xml).unwrap();
        assert!(cfg.tls);
        assert_eq!(cfg.api_key, "k&1");
        assert_eq!(cfg.service_url(), "https://127.0.0.1:8384");
        assert!(cfg.is_loopback());

        let ipv6 = r#"<configuration><gui tls="true"><address>[::]:8385</address><apikey>key</apikey></gui></configuration>"#;
        let cfg6 = parse_config_xml(ipv6).unwrap();
        assert_eq!(cfg6.service_url(), "https://[::1]:8385");
        assert!(cfg6.is_loopback());

        let bare_port = r#"<configuration><gui><address>:8384</address><apikey>key</apikey></gui></configuration>"#;
        let cfg_port = parse_config_xml(bare_port).unwrap();
        assert_eq!(cfg_port.service_url(), "http://127.0.0.1:8384");
    }

    #[test]
    fn rejects_disabled_or_incomplete_gui_config() {
        let disabled = r#"<configuration><gui enabled="false"><address>127.0.0.1:8384</address><apikey>k</apikey></gui></configuration>"#;
        assert_eq!(parse_config_xml(disabled), None);

        let no_key = r#"<configuration><gui enabled="true"><address>127.0.0.1:8384</address></gui></configuration>"#;
        assert_eq!(parse_config_xml(no_key), None);

        let empty_key = r#"<configuration><gui enabled="true"><address>127.0.0.1:8384</address><apikey>  </apikey></gui></configuration>"#;
        assert_eq!(parse_config_xml(empty_key), None);

        assert_eq!(parse_config_xml("not xml"), None);
    }

    #[test]
    fn detects_non_loopback_remote_host() {
        let cfg = GuiConfig {
            enabled: true,
            tls: true,
            address: "192.168.1.50:8384".into(),
            api_key: "key".into(),
        };
        assert_eq!(cfg.service_url(), "https://192.168.1.50:8384");
        assert!(!cfg.is_loopback());
    }

    #[test]
    fn parses_syncthing_paths_cli_output() {
        let output = "\
Configuration file:
\t/home/jimmy/.local/state/syncthing/config.xml

Database directory:
\t/home/jimmy/.local/state/syncthing/index-v0.14.0.db
";
        assert_eq!(
            parse_cli_config_path(output).as_deref(),
            Some("/home/jimmy/.local/state/syncthing/config.xml")
        );
        assert_eq!(parse_cli_config_path("something else"), None);
    }

    fn folder(id: &str, paused: bool, state: FolderState) -> FolderInfo {
        FolderInfo {
            id: id.into(),
            paused,
            state,
        }
    }

    fn device(id: &str, paused: bool, connected: bool, syncing: bool) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            paused,
            connected,
            syncing,
        }
    }

    #[test]
    fn idle_when_peer_online_and_folders_idle() {
        let folders = [folder("work", false, FolderState::Idle)];
        let devices = [
            device("ME", false, false, false),
            device("EUROPA", false, true, false),
        ];
        assert_eq!(
            evaluate_state("ME", &folders, &devices),
            SyncthingState::Idle
        );
    }

    #[test]
    fn working_when_local_folder_syncing_or_scanning() {
        let folders = [
            folder("work", false, FolderState::Idle),
            folder("docs", false, FolderState::Working),
        ];
        let devices = [device("EUROPA", false, true, false)];
        assert_eq!(
            evaluate_state("ME", &folders, &devices),
            SyncthingState::Working
        );
    }

    #[test]
    fn working_when_online_peer_is_syncing_even_if_local_folders_idle() {
        let folders = [folder("work", false, FolderState::Idle)];
        let devices = [device("EUROPA", false, true, true)];
        assert_eq!(
            evaluate_state("ME", &folders, &devices),
            SyncthingState::Working
        );
    }

    #[test]
    fn paused_when_all_remote_devices_paused_or_offline() {
        let folders = [folder("work", false, FolderState::Idle)];
        let all_paused = [
            device("ME", false, false, false),
            device("EUROPA", true, false, false),
        ];
        assert_eq!(
            evaluate_state("ME", &folders, &all_paused),
            SyncthingState::Paused
        );

        let all_offline = [device("EUROPA", false, false, false)];
        assert_eq!(
            evaluate_state("ME", &folders, &all_offline),
            SyncthingState::Paused
        );
    }

    #[test]
    fn paused_when_all_folders_paused_even_if_peer_online() {
        let folders = [
            folder("work", true, FolderState::Paused),
            folder("docs", true, FolderState::Idle),
        ];
        let devices = [device("EUROPA", false, true, false)];
        assert_eq!(
            evaluate_state("ME", &folders, &devices),
            SyncthingState::Paused
        );
    }

    #[test]
    fn partial_folder_pause_stays_idle_when_another_folder_is_active() {
        let folders = [
            folder("archive", true, FolderState::Paused),
            folder("work", false, FolderState::Idle),
        ];
        let devices = [device("EUROPA", false, true, false)];
        assert_eq!(
            evaluate_state("ME", &folders, &devices),
            SyncthingState::Idle
        );
    }

    #[test]
    fn maps_syncthing_api_folder_states() {
        assert_eq!(FolderState::from_api("idle"), FolderState::Idle);
        assert_eq!(FolderState::from_api("syncing"), FolderState::Working);
        assert_eq!(FolderState::from_api("scanning"), FolderState::Working);
        assert_eq!(FolderState::from_api("sync-waiting"), FolderState::Working);
        assert_eq!(
            FolderState::from_api("sync-preparing"),
            FolderState::Working
        );
        assert_eq!(FolderState::from_api("clean-waiting"), FolderState::Working);
        assert_eq!(FolderState::from_api("paused"), FolderState::Paused);
        assert_eq!(FolderState::from_api("unshared"), FolderState::Paused);
        assert_eq!(FolderState::from_api("outofsync"), FolderState::Erroneous);
    }

    #[test]
    fn availability_and_glyphs_match_four_states() {
        let disconnected = Syncthing::disconnected();
        assert!(!disconnected.is_available());
        assert!(!disconnected.is_active());
        assert_eq!(disconnected.glyph(), Glyph::SyncthingDisconnected);
        assert_eq!(disconnected.detail(), "Non détecté");

        let idle = Syncthing {
            state: SyncthingState::Idle,
            web_url: Some("http://127.0.0.1:8384".into()),
        };
        assert!(idle.is_available());
        assert!(idle.is_active());
        assert_eq!(idle.glyph(), Glyph::SyncthingIdle);
        assert_eq!(idle.detail(), "À jour");

        let working = Syncthing {
            state: SyncthingState::Working,
            web_url: Some("http://127.0.0.1:8384".into()),
        };
        assert!(working.is_available());
        assert!(working.is_active());
        assert_eq!(working.glyph(), Glyph::SyncthingWorking);
        assert_eq!(working.detail(), "Synchronisation…");

        let paused = Syncthing {
            state: SyncthingState::Paused,
            web_url: Some("http://127.0.0.1:8384".into()),
        };
        assert!(paused.is_available());
        assert!(!paused.is_active());
        assert_eq!(paused.glyph(), Glyph::SyncthingPaused);
        assert_eq!(paused.detail(), "Suspendu");
    }
}
