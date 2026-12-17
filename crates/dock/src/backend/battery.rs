//! The battery of a laptop, through UPower over D-Bus (`zbus`, zero `upower`
//! subprocess or periodic poll) on Linux, or `GetSystemPowerStatus` on Windows.
//! A desktop has none, and the dock shows none.

#![cfg_attr(windows, allow(dead_code, unused_imports))]

#[cfg(target_os = "linux")]
use std::collections::HashMap;
use std::time::Duration;

use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
#[cfg(target_os = "linux")]
use iced::futures::{FutureExt, StreamExt};
use iced::futures::{SinkExt, Stream};
use tracing::debug;
#[cfg(target_os = "linux")]
use tracing::info;
#[cfg(target_os = "linux")]
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use super::Update;
use crate::model::battery::{Battery, Charge};

#[cfg(target_os = "linux")]
const UPOWER_BUS: &str = "org.freedesktop.UPower";
#[cfg(target_os = "linux")]
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
#[cfg(target_os = "linux")]
const UPOWER_DEVICE_IFACE: &str = "org.freedesktop.UPower.Device";
#[cfg(target_os = "linux")]
const BURST_DEBOUNCE: Duration = Duration::from_millis(300);

#[cfg(windows)]
pub fn subscription() -> Subscription<Update> {
    Subscription::run(service_windows)
}

#[cfg(target_os = "linux")]
pub fn subscription() -> Subscription<Update> {
    Subscription::run(service)
}

#[cfg(windows)]
fn read_windows_battery() -> Option<Battery> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a valid out-pointer to `SYSTEM_POWER_STATUS`.
    #[allow(unsafe_code)]
    let ok = unsafe { GetSystemPowerStatus(&mut status) }.is_ok();
    if !ok {
        return None;
    }
    // 128 = no system battery, 255 = unknown status.
    if (status.BatteryFlag & 128) != 0 || status.BatteryLifePercent == 255 {
        return None;
    }
    let percent = status.BatteryLifePercent.min(100);
    let charge = if (status.BatteryFlag & 8) != 0 {
        Charge::Charging
    } else if status.ACLineStatus == 1 {
        Charge::Full
    } else {
        Charge::Discharging
    };
    let time = if charge == Charge::Discharging && status.BatteryLifeTime != u32::MAX {
        Some(Duration::from_secs(u64::from(status.BatteryLifeTime)))
    } else {
        None
    };
    Some(Battery {
        percent,
        charge,
        time,
    })
}

#[cfg(windows)]
fn service_windows() -> impl Stream<Item = Update> {
    iced::stream::channel(4, async move |mut output: Sender<Update>| {
        let mut known = read_windows_battery();
        if known.is_none() {
            debug!("Windows: no system battery detected");
            let _ = output.send(Update::Battery(None)).await;
            return;
        }
        let _ = output.send(Update::Battery(known)).await;
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.reset();
        loop {
            tick.tick().await;
            let now = read_windows_battery();
            if now != known {
                known = now;
                let _ = output.send(Update::Battery(now)).await;
            }
        }
    })
}

#[cfg(target_os = "linux")]
fn parse_upower_props(props: &HashMap<String, OwnedValue>) -> Option<Battery> {
    let present = props
        .get("IsPresent")
        .and_then(|v| bool::try_from(v.clone()).ok())
        .unwrap_or(true);
    if !present {
        return None;
    }
    let percent = props
        .get("Percentage")
        .and_then(|v| f64::try_from(v.clone()).ok())?
        .round()
        .clamp(0.0, 100.0) as u8;
    // UPower Device.State: 1=charging, 2=discharging, 3=empty, 4=fully-charged,
    // 5=pending-charge, 6=pending-discharge.
    let state = props
        .get("State")
        .and_then(|v| u32::try_from(v.clone()).ok())
        .unwrap_or(0);
    let charge = match state {
        1 | 5 => Charge::Charging,
        2 | 3 | 6 => Charge::Discharging,
        _ => Charge::Full,
    };
    let time_key = match charge {
        Charge::Charging => Some("TimeToFull"),
        Charge::Discharging => Some("TimeToEmpty"),
        Charge::Full => None,
    };
    let time = time_key
        .and_then(|key| props.get(key))
        .and_then(|v| i64::try_from(v.clone()).ok())
        .filter(|&secs| secs > 0)
        .map(|secs| Duration::from_secs(secs as u64));
    Some(Battery {
        percent,
        charge,
        time,
    })
}

#[cfg(target_os = "linux")]
async fn find_battery(conn: &zbus::Connection) -> Option<String> {
    let reply = conn
        .call_method(
            Some(UPOWER_BUS),
            UPOWER_PATH,
            Some(UPOWER_BUS),
            "EnumerateDevices",
            &(),
        )
        .await
        .ok()?;
    let paths: Vec<OwnedObjectPath> = reply.body().deserialize().ok()?;
    let joined = paths
        .iter()
        .map(|p| p.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    crate::model::battery::pick(&joined).map(str::to_owned)
}

#[cfg(target_os = "linux")]
async fn read(conn: &zbus::Connection, device: &str) -> Option<Battery> {
    let reply = conn
        .call_method(
            Some(UPOWER_BUS),
            device,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(UPOWER_DEVICE_IFACE,),
        )
        .await
        .ok()?;
    let props: HashMap<String, OwnedValue> = reply.body().deserialize().ok()?;
    parse_upower_props(&props)
}

#[cfg(target_os = "linux")]
fn service() -> impl Stream<Item = Update> {
    iced::stream::channel(4, async move |mut output: Sender<Update>| {
        let mut known = None;
        loop {
            let Ok(conn) = super::system_bus().await else {
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let Some(device) = find_battery(&conn).await else {
                debug!("no battery (or no upower): none is shown");
                if known.is_some() {
                    let _ = output.send(Update::Battery(None)).await;
                }
                return;
            };
            info!(device, "battery found");
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(UPOWER_BUS)
                .and_then(|b| b.path(device.as_str()))
                .and_then(|b| b.interface("org.freedesktop.DBus.Properties"))
                .and_then(|b| b.member("PropertiesChanged"))
                .map(|b| b.build());
            let Ok(rule) = rule else {
                return;
            };
            let Ok(mut signals) = zbus::MessageStream::for_match_rule(rule, &conn, Some(32)).await
            else {
                super::reset_system_bus().await;
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            };
            let Ok(dbus) = zbus::fdo::DBusProxy::new(&conn).await else {
                super::reset_system_bus().await;
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            };
            let Ok(mut owners) = dbus
                .receive_name_owner_changed_with_args(&[(0, UPOWER_BUS)])
                .await
            else {
                super::reset_system_bus().await;
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            };

            loop {
                let now = read(&conn, &device).await;
                if now != known {
                    known = now;
                    if output.send(Update::Battery(now)).await.is_err() {
                        return;
                    }
                }
                tokio::select! {
                    sig = signals.next() => {
                        if sig.is_none() {
                            super::reset_system_bus().await;
                            break;
                        }
                        tokio::time::sleep(BURST_DEBOUNCE).await;
                        while signals.next().now_or_never().is_some_and(|item| item.is_some()) {}
                    }
                    owner = owners.next() => {
                        if owner.is_none() {
                            super::reset_system_bus().await;
                            break;
                        }
                        tokio::time::sleep(BURST_DEBOUNCE).await;
                        while owners.next().now_or_never().is_some_and(|item| item.is_some()) {}
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn upower_dbus_properties_map_to_battery() {
        let mut props = HashMap::new();
        props.insert("IsPresent".to_owned(), OwnedValue::from(true));
        props.insert("Percentage".to_owned(), OwnedValue::from(42.6_f64));
        props.insert("State".to_owned(), OwnedValue::from(2_u32));
        props.insert("TimeToEmpty".to_owned(), OwnedValue::from(3600_i64));
        let bat = parse_upower_props(&props).unwrap();
        assert_eq!(bat.percent, 43);
        assert_eq!(bat.charge, Charge::Discharging);
        assert_eq!(bat.time, Some(Duration::from_secs(3600)));

        props.insert("IsPresent".to_owned(), OwnedValue::from(false));
        assert_eq!(parse_upower_props(&props), None);
    }
}
