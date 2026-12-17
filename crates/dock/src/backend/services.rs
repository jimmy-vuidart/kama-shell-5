//! The switches and the brightness of the control center: on Linux,
//! NetworkManager and BlueZ are watched over the shared system D-Bus (`zbus`,
//! zero periodic polling or CLI subprocesses), while brightness uses the
//! laptop backlight (`backlight.rs`, via logind `SetBrightness`) or `ddcutil`
//! over DDC/CI on a desktop. On Windows, the subscriptions delegate to
//! `services_win` (WinRT `NetworkInformation` & `Radio`).

#![cfg_attr(windows, allow(dead_code, unused_imports))]

#[cfg(target_os = "linux")]
use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;

use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
#[cfg(target_os = "linux")]
use iced::futures::{FutureExt, StreamExt};
use iced::futures::{SinkExt, Stream};
use tokio::process::Command;
use tokio::sync::mpsc::unbounded_channel;
use tracing::{debug, warn};
#[cfg(target_os = "linux")]
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::backlight::{self, Backlight};
use super::{Backend, Request, Switch, Update};

/// The output of a tool, when it ran and succeeded.
async fn run(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(arguments)
        .env("LC_ALL", "C")
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The network, from `nmcli networking` and
/// `nmcli -t -f TYPE,STATE,CONNECTION device`: on or off, and what it is
/// connected through.
#[cfg(test)]
pub fn parse_network(networking: &str, devices: &str) -> Switch {
    let on = networking.trim() == "enabled";
    let connected = devices.lines().filter_map(|line| {
        let mut fields = line.splitn(3, ':');
        let (kind, state, name) = (fields.next()?, fields.next()?, fields.next()?);
        (state == "connected").then_some((kind, name))
    });
    // A cable first, then Wi-Fi under the name of its network.
    let mut detail = None;
    for (kind, name) in connected {
        match kind {
            "ethernet" => {
                detail = Some("Ethernet".to_owned());
                break;
            }
            "wifi" if detail.is_none() => detail = Some(name.to_owned()),
            _ => {}
        }
    }
    let fallback = if on { "Déconnecté" } else { "Désactivé" };
    let detail = detail.filter(|_| on);
    Switch {
        on,
        linked: detail.is_some(),
        detail: detail.unwrap_or_else(|| fallback.to_owned()),
        available: true,
    }
}

/// Bluetooth, from `bluetoothctl show` and `bluetoothctl devices
/// Connected`: on or off, and the device connected.
#[cfg(test)]
pub fn parse_bluetooth(controller: &str, devices: &str) -> Switch {
    let on = controller.lines().any(|line| line.trim() == "Powered: yes");
    // `Device AA:BB:CC:DD:EE:FF Name of the device`.
    let names: Vec<&str> = devices
        .lines()
        .filter_map(|line| line.strip_prefix("Device ")?.split_once(' '))
        .map(|(_, name)| name)
        .collect();
    let detail = match (on, names.as_slice()) {
        (false, _) => "Désactivé".to_owned(),
        (true, []) => "Activé".to_owned(),
        (true, [name]) => (*name).to_owned(),
        (true, names) => format!("{} appareils", names.len()),
    };
    Switch {
        on,
        linked: on && !names.is_empty(),
        detail,
        available: controller.contains("Controller"),
    }
}

/// The brightness in the answer of `ddcutil getvcp 10 --brief`
/// (`VCP 10 C 70 100`: current value, then maximum), from 0 to 1.
pub fn parse_brightness(answer: &str) -> Option<f32> {
    let mut words = answer.split_whitespace().skip_while(|word| *word != "VCP");
    let (_vcp, _code, _kind) = (words.next()?, words.next()?, words.next()?);
    let current: f32 = words.next()?.parse().ok()?;
    let maximum: f32 = words.next()?.parse().ok()?;
    (maximum > 0.0).then(|| (current / maximum).clamp(0.0, 1.0))
}

/// The brightness after a press of a brightness key: 5 % brighter or
/// dimmer, never so dim that the screen looks off.
pub fn brightness_step(level: f32, up: bool) -> f32 {
    let step = if up { 0.05 } else { -0.05 };
    // On the grid of the steps, so that up then down comes back.
    (((level + step) * 20.0).round() / 20.0).clamp(MIN_BRIGHTNESS, 1.0)
}

/// The dimmest the dock makes a screen.
pub const MIN_BRIGHTNESS: f32 = 0.05;

/// The numbers of the screens `ddcutil detect --brief` can talk to.
pub fn parse_displays(answer: &str) -> Vec<u32> {
    let numbers = answer
        .lines()
        .filter_map(|line| line.strip_prefix("Display ")?.trim().parse().ok());
    numbers.collect()
}

#[cfg(target_os = "linux")]
const NM_BUS: &str = "org.freedesktop.NetworkManager";
#[cfg(target_os = "linux")]
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
#[cfg(target_os = "linux")]
const NM_ACTIVE_STATE_ACTIVATED: u32 = 2;
#[cfg(target_os = "linux")]
const BLUEZ_BUS: &str = "org.bluez";
#[cfg(target_os = "linux")]
const DBUS_DEBOUNCE: Duration = Duration::from_millis(150);
#[cfg(target_os = "linux")]
const DBUS_RETRY: Duration = Duration::from_secs(3);

#[cfg(target_os = "linux")]
fn network_switch(on: bool, active: &[(String, String)]) -> Switch {
    let mut detail = None;
    for (kind, name) in active {
        match kind.as_str() {
            "802-3-ethernet" => {
                detail = Some("Ethernet".to_owned());
                break;
            }
            "802-11-wireless" if detail.is_none() => detail = Some(name.clone()),
            _ => {}
        }
    }
    let fallback = if on { "Déconnecté" } else { "Désactivé" };
    let detail = detail.filter(|_| on);
    Switch {
        on,
        linked: detail.is_some(),
        detail: detail.unwrap_or_else(|| fallback.to_owned()),
        available: true,
    }
}

#[cfg(target_os = "linux")]
fn bluetooth_switch(available: bool, on: bool, connected_names: &[String]) -> Switch {
    if !available {
        return Switch::default();
    }
    let detail = match (on, connected_names) {
        (false, _) => "Désactivé".to_owned(),
        (true, []) => "Activé".to_owned(),
        (true, [name]) => name.clone(),
        (true, names) => format!("{} appareils", names.len()),
    };
    Switch {
        on,
        linked: on && !connected_names.is_empty(),
        detail,
        available: true,
    }
}

#[cfg(target_os = "linux")]
async fn read_network(conn: &zbus::Connection) -> Switch {
    let Ok(proxy) = zbus::Proxy::new(conn, NM_BUS, NM_PATH, NM_BUS).await else {
        return Switch::default();
    };
    let Ok(on) = proxy.get_property::<bool>("NetworkingEnabled").await else {
        return Switch::default();
    };
    let Ok(paths) = proxy
        .get_property::<Vec<OwnedObjectPath>>("ActiveConnections")
        .await
    else {
        return network_switch(on, &[]);
    };
    let mut active = Vec::new();
    for path in paths {
        let Ok(ac) = zbus::Proxy::new(
            conn,
            NM_BUS,
            path.as_str(),
            "org.freedesktop.NetworkManager.Connection.Active",
        )
        .await
        else {
            continue;
        };
        let state = ac.get_property::<u32>("State").await.unwrap_or(0);
        if state != NM_ACTIVE_STATE_ACTIVATED {
            continue;
        }
        let kind = ac.get_property::<String>("Type").await.unwrap_or_default();
        let id = ac.get_property::<String>("Id").await.unwrap_or_default();
        active.push((kind, id));
    }
    network_switch(on, &active)
}

#[cfg(target_os = "linux")]
async fn set_network(conn: &zbus::Connection, on: bool) {
    let res = conn
        .call_method(Some(NM_BUS), NM_PATH, Some(NM_BUS), "Enable", &(on,))
        .await;
    if let Err(error) = res {
        warn!(%error, "NetworkManager refused to switch the network");
    }
}

#[cfg(target_os = "linux")]
type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[cfg(target_os = "linux")]
async fn read_bluetooth(conn: &zbus::Connection) -> Switch {
    let Ok(reply) = conn
        .call_method(
            Some(BLUEZ_BUS),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
    else {
        return Switch::default();
    };
    let Ok(objects) = reply.body().deserialize::<ManagedObjects>() else {
        return Switch::default();
    };
    let mut available = false;
    let mut on = false;
    let mut connected = Vec::new();
    for ifaces in objects.values() {
        if let Some(adapter) = ifaces.get("org.bluez.Adapter1") {
            available = true;
            if adapter
                .get("Powered")
                .and_then(|v| bool::try_from(v.clone()).ok())
                .unwrap_or(false)
            {
                on = true;
            }
        }
        if let Some(device) = ifaces.get("org.bluez.Device1")
            && device
                .get("Connected")
                .and_then(|v| bool::try_from(v.clone()).ok())
                .unwrap_or(false)
        {
            let name = device
                .get("Alias")
                .or_else(|| device.get("Name"))
                .and_then(|v| String::try_from(v.clone()).ok())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Appareil".to_owned());
            connected.push(name);
        }
    }
    connected.sort();
    bluetooth_switch(available, on, &connected)
}

#[cfg(target_os = "linux")]
async fn set_bluetooth(conn: &zbus::Connection, on: bool) {
    let Ok(reply) = conn
        .call_method(
            Some(BLUEZ_BUS),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
    else {
        warn!("BlueZ unreachable while switching Bluetooth");
        return;
    };
    let Ok(objects) = reply.body().deserialize::<ManagedObjects>() else {
        return;
    };
    let mut found = false;
    for (path, ifaces) in objects {
        if !ifaces.contains_key("org.bluez.Adapter1") {
            continue;
        }
        found = true;
        let res = conn
            .call_method(
                Some(BLUEZ_BUS),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &("org.bluez.Adapter1", "Powered", Value::Bool(on)),
            )
            .await;
        if let Err(error) = res {
            warn!(%error, "BlueZ refused to switch Bluetooth");
        }
    }
    if !found {
        warn!("no Bluetooth adapter found");
    }
}

#[cfg(target_os = "linux")]
async fn watch_sender(
    conn: &zbus::Connection,
    sender: &'static str,
) -> zbus::Result<zbus::MessageStream> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(sender)?
        .build();
    zbus::MessageStream::for_match_rule(rule, conn, Some(64)).await
}

#[cfg(target_os = "linux")]
async fn drain_signal_burst<S, T>(stream: &mut S)
where
    S: Stream<Item = T> + Unpin,
{
    tokio::time::sleep(DBUS_DEBOUNCE).await;
    while stream
        .next()
        .now_or_never()
        .is_some_and(|item| item.is_some())
    {}
}

#[cfg(target_os = "linux")]
fn dbus_switch_service<R, RFut, S, SFut, M>(
    backend: Backend,
    bus_name: &'static str,
    read_fn: R,
    set_fn: S,
    wrap: M,
) -> impl Stream<Item = Update>
where
    R: Fn(zbus::Connection) -> RFut + Send + 'static,
    RFut: std::future::Future<Output = Switch> + Send,
    S: Fn(zbus::Connection, bool) -> SFut + Send + 'static,
    SFut: std::future::Future<Output = ()> + Send,
    M: Fn(Switch) -> Update + Send + 'static,
{
    iced::stream::channel(8, async move |mut output: Sender<Update>| {
        let (requests, mut asked) = unbounded_channel::<Request>();
        let _ = output.send(Update::Link(backend, requests)).await;
        let mut known = None;
        loop {
            let Ok(conn) = super::system_bus().await else {
                let fallback = Switch::default();
                if known.as_ref() != Some(&fallback) {
                    known = Some(fallback.clone());
                    let _ = output.send(wrap(fallback)).await;
                }
                tokio::select! {
                    req = asked.recv() => if req.is_none() { return; },
                    () = tokio::time::sleep(DBUS_RETRY) => {}
                }
                continue;
            };
            let Ok(mut signals) = watch_sender(&conn, bus_name).await else {
                super::reset_system_bus().await;
                tokio::time::sleep(DBUS_RETRY).await;
                continue;
            };
            let Ok(dbus) = zbus::fdo::DBusProxy::new(&conn).await else {
                super::reset_system_bus().await;
                tokio::time::sleep(DBUS_RETRY).await;
                continue;
            };
            let Ok(mut owners) = dbus
                .receive_name_owner_changed_with_args(&[(0, bus_name)])
                .await
            else {
                super::reset_system_bus().await;
                tokio::time::sleep(DBUS_RETRY).await;
                continue;
            };
            loop {
                let now = read_fn(conn.clone()).await;
                if known.as_ref() != Some(&now) {
                    known = Some(now.clone());
                    if output.send(wrap(now)).await.is_err() {
                        return;
                    }
                }
                tokio::select! {
                    request = asked.recv() => match (backend, request) {
                        (Backend::Network, Some(Request::Network(on)))
                        | (Backend::Bluetooth, Some(Request::Bluetooth(on))) => {
                            set_fn(conn.clone(), on).await;
                            drain_signal_burst(&mut signals).await;
                        }
                        (_, Some(_)) => {}
                        (_, None) => return,
                    },
                    sig = signals.next() => {
                        if sig.is_none() {
                            super::reset_system_bus().await;
                            break;
                        }
                        drain_signal_burst(&mut signals).await;
                    }
                    owner = owners.next() => {
                        if owner.is_none() {
                            super::reset_system_bus().await;
                            break;
                        }
                        drain_signal_burst(&mut owners).await;
                    }
                }
            }
            tokio::time::sleep(DBUS_RETRY).await;
        }
    })
}

#[cfg(windows)]
pub fn network_subscription() -> Subscription<Update> {
    super::services_win::network_subscription()
}

#[cfg(target_os = "linux")]
pub fn network_subscription() -> Subscription<Update> {
    Subscription::run(|| {
        dbus_switch_service(
            Backend::Network,
            NM_BUS,
            |conn| async move { read_network(&conn).await },
            |conn, on| async move { set_network(&conn, on).await },
            Update::Network,
        )
    })
}

#[cfg(windows)]
pub fn bluetooth_subscription() -> Subscription<Update> {
    super::services_win::bluetooth_subscription()
}

#[cfg(target_os = "linux")]
pub fn bluetooth_subscription() -> Subscription<Update> {
    Subscription::run(|| {
        dbus_switch_service(
            Backend::Bluetooth,
            BLUEZ_BUS,
            |conn| async move { read_bluetooth(&conn).await },
            |conn, on| async move { set_bluetooth(&conn, on).await },
            Update::Bluetooth,
        )
    })
}

#[cfg(windows)]
pub fn brightness_subscription() -> Subscription<Update> {
    super::services_win::brightness_subscription()
}

#[cfg(not(windows))]
pub fn brightness_subscription() -> Subscription<Update> {
    Subscription::run(brightness_service)
}

fn brightness_service() -> impl Stream<Item = Update> {
    iced::stream::channel(8, async move |mut output: Sender<Update>| {
        let (requests, mut asked) = unbounded_channel::<Request>();
        let _ = output
            .send(Update::Link(Backend::Brightness, requests))
            .await;

        // A laptop: its own screen has a backlight.
        if let Some(found) = backlight::find() {
            tracing::info!(
                device = found.name,
                "brightness of the screen through its backlight"
            );
            backlight_service(found, output, asked).await;
            return;
        }

        // Talking to a screen takes a while: the screens are listed once.
        let detected = run("ddcutil", &["detect", "--brief"]).await;
        let displays = detected.as_deref().map(parse_displays).unwrap_or_default();
        let mut level = None;
        if let Some(first) = displays.first() {
            let answer = run(
                "ddcutil",
                &["getvcp", "10", "--brief", "--display", &first.to_string()],
            )
            .await;
            level = answer.as_deref().and_then(parse_brightness);
        }
        if level.is_none() {
            debug!("no screen answers over DDC/CI (is ddcutil installed?): brightness unavailable");
        }
        let _ = output.send(Update::Brightness(level)).await;

        while let Some(request) = asked.recv().await {
            let Request::Brightness(mut wanted) = request else {
                continue;
            };
            // While the slider moves, only where it ends up matters.
            tokio::time::sleep(Duration::from_millis(250)).await;
            while let Ok(later) = asked.try_recv() {
                if let Request::Brightness(value) = later {
                    wanted = value;
                }
            }
            let value = ((wanted * 100.0).round() as u32).to_string();
            for display in &displays {
                let display = display.to_string();
                run("ddcutil", &["setvcp", "10", &value, "--display", &display]).await;
            }
        }
    })
}

/// The brightness of a laptop's screen: set when asked, and read again now
/// and then, should the firmware change it by itself (keys it handles).
async fn backlight_service(
    found: Backlight,
    mut output: Sender<Update>,
    mut asked: tokio::sync::mpsc::UnboundedReceiver<Request>,
) {
    let mut shown = found.read();
    let _ = output.send(Update::Brightness(shown)).await;
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick.reset();
    loop {
        tokio::select! {
            request = asked.recv() => {
                let Some(request) = request else {
                    return;
                };
                let Request::Brightness(mut wanted) = request else {
                    continue;
                };
                // While the slider moves, only where it ends up matters.
                tokio::time::sleep(Duration::from_millis(50)).await;
                while let Ok(later) = asked.try_recv() {
                    if let Request::Brightness(value) = later {
                        wanted = value;
                    }
                }
                found.set(wanted).await;
                shown = found.read();
            }
            _ = tick.tick() => {
                let now = found.read();
                if now.is_some() && now != shown {
                    shown = now;
                    let _ = output.send(Update::Brightness(now)).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brightness_key_moves_by_five_percent_and_never_turns_the_screen_off() {
        assert_eq!(brightness_step(0.5, true), 0.55);
        assert_eq!(brightness_step(0.52, false), 0.45);
        assert_eq!(brightness_step(0.98, true), 1.0);
        assert_eq!(brightness_step(0.07, false), MIN_BRIGHTNESS);
        assert_eq!(brightness_step(brightness_step(0.3, true), false), 0.3);
    }

    const DEVICES: &str = "wifi:connected:Freebox-5GHz\nloopback:connected (externally):lo\nbridge:connected (externally):virbr0\nwifi-p2p:disconnected:\nethernet:unavailable:\n";

    #[test]
    fn a_wifi_connection_goes_by_the_name_of_its_network() {
        let network = parse_network("enabled\n", DEVICES);

        assert!(network.on && network.available);
        assert_eq!(network.detail, "Freebox-5GHz");
    }

    #[test]
    fn a_cable_wins_over_wifi() {
        let devices = "wifi:connected:Freebox\nethernet:connected:Connexion filaire 1\n";

        assert_eq!(parse_network("enabled", devices).detail, "Ethernet");
    }

    #[test]
    fn a_network_name_may_hold_colons() {
        let network = parse_network("enabled", "wifi:connected:Chez: nous\n");

        assert_eq!(network.detail, "Chez: nous");
    }

    #[test]
    fn a_network_that_is_on_without_connection_says_so() {
        let network = parse_network("enabled", "ethernet:unavailable:\n");

        assert!(network.on);
        assert!(!network.linked);
        assert_eq!(network.detail, "Déconnecté");
    }

    #[test]
    fn a_network_switched_off_is_off_whatever_the_devices_say() {
        let network = parse_network("disabled\n", DEVICES);

        assert!(!network.on);
        assert_eq!(network.detail, "Désactivé");
    }

    #[test]
    fn bluetooth_names_the_device_connected() {
        let controller = "Controller FC:B0:DE:7E:41:2A (public)\n\tName: tour\n\tPowered: yes\n";
        let devices = "Device 11:22:33:44:55:66 Casque de Jimmy\n";

        let bluetooth = parse_bluetooth(controller, devices);

        assert!(bluetooth.on && bluetooth.available);
        assert_eq!(bluetooth.detail, "Casque de Jimmy");
    }

    #[test]
    fn bluetooth_counts_several_devices_and_admits_having_none() {
        let controller = "Controller FC:B0:DE:7E:41:2A (public)\n\tPowered: yes\n";
        let two = "Device 11:22:33:44:55:66 Casque\nDevice 11:22:33:44:55:77 Manette\n";

        assert_eq!(parse_bluetooth(controller, two).detail, "2 appareils");
        assert_eq!(parse_bluetooth(controller, "").detail, "Activé");
    }

    #[test]
    fn bluetooth_switched_off_is_off() {
        let controller = "Controller FC:B0:DE:7E:41:2A (public)\n\tPowered: no\n";

        let bluetooth = parse_bluetooth(controller, "Device 11:22:33:44:55:66 Casque\n");

        assert!(!bluetooth.on && bluetooth.available);
        assert_eq!(bluetooth.detail, "Désactivé");
    }

    #[test]
    fn without_controller_bluetooth_is_not_available() {
        assert!(!parse_bluetooth("No default controller available\n", "").available);
    }

    #[test]
    fn the_brightness_of_a_screen_is_read_against_its_maximum() {
        assert_eq!(parse_brightness("VCP 10 C 70 100\n"), Some(0.7));
        assert_eq!(parse_brightness("VCP 10 C 128 255"), Some(128.0 / 255.0));
    }

    #[test]
    fn an_answer_that_is_not_a_brightness_gives_none() {
        assert_eq!(parse_brightness("VCP 10 ERR"), None);
        assert_eq!(parse_brightness("Display not found"), None);
        assert_eq!(parse_brightness("VCP 10 C 5 0"), None);
        assert_eq!(parse_brightness(""), None);
    }

    #[test]
    fn the_screens_that_answer_are_numbered() {
        let answer = "Display 1\n   I2C bus:  /dev/i2c-4\n   Monitor:  DEL:AW3418DW\n\nDisplay 2\n   I2C bus:  /dev/i2c-5\n\nInvalid display\n   I2C bus:  /dev/i2c-6\n";

        assert_eq!(parse_displays(answer), [1, 2]);
        assert!(parse_displays("").is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dbus_switch_helpers_match_priority_rules() {
        let wifi = vec![("802-11-wireless".to_owned(), "Freebox".to_owned())];
        assert_eq!(network_switch(true, &wifi).detail, "Freebox");
        let both = vec![
            ("802-11-wireless".to_owned(), "Freebox".to_owned()),
            ("802-3-ethernet".to_owned(), "eth0".to_owned()),
        ];
        assert_eq!(network_switch(true, &both).detail, "Ethernet");
        assert_eq!(network_switch(false, &both).detail, "Désactivé");

        assert!(!bluetooth_switch(false, false, &[]).available);
        assert_eq!(bluetooth_switch(true, true, &[]).detail, "Activé");
        assert_eq!(
            bluetooth_switch(true, true, &["Casque".to_owned()]).detail,
            "Casque"
        );
        assert_eq!(
            bluetooth_switch(true, true, &["A".to_owned(), "B".to_owned()]).detail,
            "2 appareils"
        );
    }
}
