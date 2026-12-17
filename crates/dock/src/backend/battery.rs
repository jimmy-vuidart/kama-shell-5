//! The battery of a laptop, through `upower` on Linux or `GetSystemPowerStatus`
//! on Windows. A desktop has none, and the dock shows none.

#![cfg_attr(windows, allow(dead_code, unused_imports))]

use std::process::Stdio;
use std::time::Duration;

use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tracing::{debug, info};

use super::Update;
use crate::model::battery::{self, Battery};

/// The output of `upower` with these arguments, when it ran.
async fn upower(arguments: &[&str]) -> Option<String> {
    let output = Command::new("upower")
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

async fn read(device: &str) -> Option<Battery> {
    battery::parse(&upower(&["-i", device]).await?)
}

#[cfg(windows)]
pub fn subscription() -> Subscription<Update> {
    Subscription::run(service_windows)
}

#[cfg(not(windows))]
pub fn subscription() -> Subscription<Update> {
    Subscription::run(service)
}

#[cfg(windows)]
fn read_windows_battery() -> Option<Battery> {
    use crate::model::battery::Charge;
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

fn service() -> impl Stream<Item = Update> {
    iced::stream::channel(4, async move |mut output: Sender<Update>| {
        let devices = upower(&["-e"]).await.unwrap_or_default();
        let Some(device) = battery::pick(&devices).map(str::to_owned) else {
            debug!("no battery (or no upower): none is shown");
            return;
        };
        info!(device, "battery found");
        let mut known = read(&device).await;
        let _ = output.send(Update::Battery(known)).await;

        // Each change of any device prints lines: the battery is read again
        // when they stop coming for a moment.
        let monitor = Command::new("upower")
            .arg("--monitor")
            .env("LC_ALL", "C")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn();
        let mut lines = monitor.ok().and_then(|mut child| {
            let stdout = child.stdout.take()?;
            // Kept with the reader: dropping it would end the monitor.
            Some((child, BufReader::new(stdout).lines()))
        });
        let mut minute = tokio::time::interval(Duration::from_secs(60));
        minute.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        minute.reset();
        loop {
            let changed = async {
                match lines.as_mut() {
                    Some((_, reader)) => reader.next_line().await.ok().flatten().is_some(),
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                more = changed => {
                    if !more {
                        lines = None;
                    }
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                _ = minute.tick() => {}
            }
            let now = read(&device).await;
            if now != known {
                known = now;
                let _ = output.send(Update::Battery(now)).await;
            }
        }
    })
}
