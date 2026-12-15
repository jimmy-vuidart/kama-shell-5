//! Windows system services for the control center:
//! - Network status via `Windows::Networking::Connectivity::NetworkInformation`
//!   and Wi-Fi radio toggling via `Windows::Devices::Radios::Radio`.
//! - Bluetooth radio state & toggling via `Windows::Devices::Radios::Radio`.
//! - Brightness: reports `None` cleanly (desktop monitors without laptop backlight).

#![cfg(windows)]

use std::time::Duration;

use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use tokio::sync::mpsc::unbounded_channel;
use tracing::{debug, warn};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};

use super::{Backend, Request, Switch, Update};

const POLL_INTERVAL: Duration = Duration::from_secs(5);

pub fn network_subscription() -> Subscription<Update> {
    Subscription::run(network_service)
}

fn network_service() -> impl Stream<Item = Update> {
    iced::stream::channel(8, async move |mut output: Sender<Update>| {
        let (requests, mut asked) = unbounded_channel::<Request>();
        let _ = output.send(Update::Link(Backend::Network, requests)).await;
        let mut known = None;
        loop {
            let now = tokio::task::spawn_blocking(query_network)
                .await
                .unwrap_or_default();
            if known.as_ref() != Some(&now) {
                known = Some(now.clone());
                let _ = output.send(Update::Network(now)).await;
            }
            let wait = tokio::time::sleep(POLL_INTERVAL);
            tokio::select! {
                request = asked.recv() => match request {
                    Some(Request::Network(on)) => {
                        let res = tokio::task::spawn_blocking(move || set_radio(RadioKind::WiFi, on)).await;
                        if let Ok(Err(err)) = res {
                            warn!(error = %err, "Failed to toggle Wi-Fi radio");
                        }
                        tokio::time::sleep(Duration::from_millis(600)).await;
                    }
                    Some(_) => {}
                    None => return,
                },
                () = wait => {}
            }
        }
    })
}

pub fn bluetooth_subscription() -> Subscription<Update> {
    Subscription::run(bluetooth_service)
}

fn bluetooth_service() -> impl Stream<Item = Update> {
    iced::stream::channel(8, async move |mut output: Sender<Update>| {
        let (requests, mut asked) = unbounded_channel::<Request>();
        let _ = output
            .send(Update::Link(Backend::Bluetooth, requests))
            .await;
        let mut known = None;
        loop {
            let now = tokio::task::spawn_blocking(query_bluetooth)
                .await
                .unwrap_or_default();
            if known.as_ref() != Some(&now) {
                known = Some(now.clone());
                let _ = output.send(Update::Bluetooth(now)).await;
            }
            let wait = tokio::time::sleep(POLL_INTERVAL);
            tokio::select! {
                request = asked.recv() => match request {
                    Some(Request::Bluetooth(on)) => {
                        let res = tokio::task::spawn_blocking(move || set_radio(RadioKind::Bluetooth, on)).await;
                        if let Ok(Err(err)) = res {
                            warn!(error = %err, "Failed to toggle Bluetooth radio");
                        }
                        tokio::time::sleep(Duration::from_millis(600)).await;
                    }
                    Some(_) => {}
                    None => return,
                },
                () = wait => {}
            }
        }
    })
}

pub fn brightness_subscription() -> Subscription<Update> {
    Subscription::run(brightness_service)
}

fn brightness_service() -> impl Stream<Item = Update> {
    iced::stream::channel(8, async move |mut output: Sender<Update>| {
        let (requests, mut asked) = unbounded_channel::<Request>();
        let _ = output
            .send(Update::Link(Backend::Brightness, requests))
            .await;
        debug!("Windows brightness backend: reporting unavailable");
        let _ = output.send(Update::Brightness(None)).await;
        while asked.recv().await.is_some() {}
    })
}

fn query_network() -> Switch {
    let profile = NetworkInformation::GetInternetConnectionProfile().ok();

    if let Some(profile) = profile {
        let level = profile
            .GetNetworkConnectivityLevel()
            .unwrap_or(NetworkConnectivityLevel::None);
        let connected = matches!(
            level,
            NetworkConnectivityLevel::InternetAccess
                | NetworkConnectivityLevel::ConstrainedInternetAccess
                | NetworkConnectivityLevel::LocalAccess
        );
        if connected {
            let iana = profile
                .NetworkAdapter()
                .and_then(|a| a.IanaInterfaceType())
                .unwrap_or(0);
            let detail = match iana {
                6 => "Ethernet".to_owned(),
                71 => profile
                    .ProfileName()
                    .map(|s| s.to_string())
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Wi-Fi".to_owned()),
                _ => profile
                    .ProfileName()
                    .map(|s| s.to_string())
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Connecté".to_owned()),
            };
            return Switch {
                on: true,
                detail,
                available: true,
                linked: true,
            };
        }
    }

    // No active internet profile: check if a Wi-Fi radio exists and is off.
    if let Some(wifi_on) = query_radio_on(RadioKind::WiFi) {
        return Switch {
            on: wifi_on,
            detail: if wifi_on {
                "Déconnecté".to_owned()
            } else {
                "Désactivé".to_owned()
            },
            available: true,
            linked: false,
        };
    }

    Switch {
        on: false,
        detail: "Déconnecté".to_owned(),
        available: true,
        linked: false,
    }
}

fn query_bluetooth() -> Switch {
    match query_radio_on(RadioKind::Bluetooth) {
        Some(true) => Switch {
            on: true,
            detail: "Activé".to_owned(),
            available: true,
            linked: false,
        },
        Some(false) => Switch {
            on: false,
            detail: "Désactivé".to_owned(),
            available: true,
            linked: false,
        },
        None => Switch::default(),
    }
}

fn query_radio_on(kind: RadioKind) -> Option<bool> {
    let op = Radio::GetRadiosAsync().ok()?;
    let radios = op.join().ok()?;
    for radio in radios {
        if radio.Kind().ok() == Some(kind) {
            return Some(radio.State().ok() == Some(RadioState::On));
        }
    }
    None
}

fn set_radio(kind: RadioKind, on: bool) -> Result<(), String> {
    let op = Radio::GetRadiosAsync().map_err(|e| e.to_string())?;
    let radios = op.join().map_err(|e| e.to_string())?;
    let target = if on { RadioState::On } else { RadioState::Off };
    for radio in radios {
        if radio.Kind().ok() == Some(kind) {
            radio
                .SetStateAsync(target)
                .map_err(|e| e.to_string())?
                .join()
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
    }
    Err("Radio introuvable".to_owned())
}
