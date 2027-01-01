//! What is installed while the dock runs: on Linux, desktop-file directories
//! and Steam library folders are watched via `inotify` (`coquille_ui::watch`,
//! zero periodic polling); on other targets, a light periodic fingerprint is
//! kept. A 2 s debounce lets a package manager finish writing icons beside its
//! `.desktop` file before the dock reloads.

use std::time::Duration;

use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};

use super::Update;
use coquille_apps::steam;

/// Quiet period after a change before telling the dock to reload.
const DEBOUNCE: Duration = Duration::from_secs(2);

/// The desktop files and the Steam library, summed up. Reads many files:
/// not on the thread of the interface.
pub fn fingerprint() -> u64 {
    coquille_apps::fingerprint() ^ steam::fingerprint().rotate_left(1)
}

pub fn subscription() -> Subscription<Update> {
    Subscription::run(service)
}

#[cfg(target_os = "linux")]
fn watched_directories() -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = coquille_apps::data_directories()
        .into_iter()
        .map(|directory| directory.join("applications"))
        .collect();
    dirs.extend(steam::watch_directories());
    dirs.sort();
    dirs.dedup();
    dirs
}

#[cfg(target_os = "linux")]
fn service() -> impl Stream<Item = Update> {
    use iced::futures::StreamExt;

    iced::stream::channel(1, async move |mut output: Sender<Update>| {
        let mut told = None;
        let dirs = tokio::task::spawn_blocking(watched_directories)
            .await
            .unwrap_or_default();
        let mut events = std::pin::pin!(coquille_ui::watch::stream(dirs, DEBOUNCE));
        // Emit one initial settled fingerprint in case an app was installed
        // right as the dock started, then sleep until `inotify` fires.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if let Ok(now) = tokio::task::spawn_blocking(fingerprint).await {
            told = Some(now);
            if output.send(Update::Installed(now)).await.is_err() {
                return;
            }
        }
        while events.next().await.is_some() {
            let Ok(now) = tokio::task::spawn_blocking(fingerprint).await else {
                continue;
            };
            if told != Some(now) {
                told = Some(now);
                if output.send(Update::Installed(now)).await.is_err() {
                    return;
                }
            }
        }
    })
}

#[cfg(not(target_os = "linux"))]
fn service() -> impl Stream<Item = Update> {
    iced::stream::channel(1, async move |mut output: Sender<Update>| {
        let (mut told, mut last) = (None, None);
        let mut every = tokio::time::interval(Duration::from_secs(10));
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            let Ok(now) = tokio::task::spawn_blocking(fingerprint).await else {
                continue;
            };
            let settled = last.replace(now) == Some(now);
            if settled && told != Some(now) {
                told = Some(now);
                if output.send(Update::Installed(now)).await.is_err() {
                    return;
                }
            }
        }
    })
}
