//! Light or dark for the applications, kept in step with the chrome: GTK,
//! libadwaita and the portals through the GNOME settings and GTK's own files
//! (`coquille_apps::tell_applications`), Qt through its gtk3 platform theme,
//! which reads the same settings and follows them while running.
//!
//! Coquille's GTK4 stylesheet is stored under `$XDG_DATA_HOME/coquille/gtk-4.0/`
//! and imported from `~/.config/gtk-4.0/gtk.css` ONLY while a coquille session
//! owns app theming: `Drop` removes the marked import block on clean exit, and
//! an XDG autostart guard (`NotShowIn=coquille;`) removes it if a crash left it
//! behind before GNOME or Plasma starts.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tracing::warn;

use crate::theme::{Rgba, ThemeKind};

/// Maximum time `Drop` waits for an in-flight `gsettings` call before
/// detaching the worker thread so logout cleanup never hits systemd's kill timeout.
const DROP_WAIT_TIMEOUT: Duration = Duration::from_secs(2);

/// The variable that picks the platform theme of Qt applications.
pub const QT_PLATFORM_THEME_VAR: &str = "QT_QPA_PLATFORMTHEME";
/// Qt's gtk3 platform theme takes its palette and its light or dark from
/// the GTK theme, and follows its changes; the portal's one changes the color
/// scheme but keeps the palette it started with.
const QT_PLATFORM_THEME: &str = "gtk3";

/// The platform theme to give Qt applications: none when the user chose
/// one in the environment of the session.
pub fn qt_platform_theme() -> Option<&'static str> {
    std::env::var_os(QT_PLATFORM_THEME_VAR)
        .is_none()
        .then_some(QT_PLATFORM_THEME)
}

/// Appearance snapshot propagated to GTK, libadwaita and Qt applications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppAppearance {
    pub kind: ThemeKind,
    pub accent: Option<Rgba>,
    pub glass_blur: bool,
}

/// Tells the applications each appearance it is given, one after the other, on
/// a thread of its own: `gsettings` may wait on D-Bus, and the compositor must
/// not. On drop (session exit), removes coquille's GTK4 import block so GNOME
/// or Plasma sessions remain isolated.
pub struct AppTheme {
    sender: Option<Sender<AppAppearance>>,
    worker: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    done: Arc<(Mutex<bool>, Condvar)>,
}

impl AppTheme {
    pub fn start(initial: AppAppearance) -> Option<Self> {
        // Activate the GTK4 stylesheet synchronously before child applications
        // spawn so even the very first window launched sees coquille's theme.
        if let Err(error) = coquille_apps::sync_gtk4_theme(
            initial.kind.tokens(),
            initial.accent,
            initial.glass_blur,
            true,
        ) {
            warn!(%error, "cannot activate GTK4 theme at startup");
        }

        let (sender, receiver) = channel::<AppAppearance>();
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_stop = Arc::clone(&stop);
        let worker_done = Arc::clone(&done);
        let spawned = std::thread::Builder::new()
            .name("app-theme".to_owned())
            .spawn(move || {
                struct DoneGuard(Arc<(Mutex<bool>, Condvar)>);
                impl Drop for DoneGuard {
                    fn drop(&mut self) {
                        let (lock, cvar) = &*self.0;
                        let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
                        *finished = true;
                        cvar.notify_all();
                    }
                }
                let _guard = DoneGuard(worker_done);
                while !worker_stop.load(Ordering::Acquire)
                    && let Ok(mut appearance) = receiver.recv()
                {
                    if worker_stop.load(Ordering::Acquire) {
                        break;
                    }
                    // Only the last of quick changes matters.
                    while let Ok(newer) = receiver.try_recv() {
                        appearance = newer;
                    }
                    coquille_apps::tell_applications(
                        appearance.kind.into(),
                        appearance.accent,
                        appearance.glass_blur,
                    );
                    if worker_stop.load(Ordering::Acquire) {
                        break;
                    }
                    // Title bars draw the icons of this theme, when Reversal
                    // is not there: read here, never on the compositor's
                    // thread.
                    coquille_apps::reread_icon_theme();
                }
            });
        match spawned {
            Ok(worker) => {
                let this = Self {
                    sender: Some(sender),
                    worker: Some(worker),
                    stop,
                    done,
                };
                this.tell(initial);
                Some(this)
            }
            Err(error) => {
                warn!(%error, "cannot start telling the applications the theme");
                None
            }
        }
    }

    pub fn tell(&self, appearance: AppAppearance) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(appearance);
        }
    }
}

impl Drop for AppTheme {
    fn drop(&mut self) {
        // Close the channel first and wait briefly for any in-flight write to
        // finish before removing the import block, without blocking logout on
        // a stalled `gsettings` D-Bus call.
        self.stop.store(true, Ordering::Release);
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let (lock, cvar) = &*self.done;
            let deadline = Instant::now() + DROP_WAIT_TIMEOUT;
            let mut finished = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*finished {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    break;
                };
                let (guard, result) = cvar
                    .wait_timeout(finished, remaining)
                    .unwrap_or_else(|e| e.into_inner());
                finished = guard;
                if result.timed_out() {
                    break;
                }
            }
            let exited = *finished;
            drop(finished);
            if exited {
                let _ = worker.join();
            } else {
                warn!("app-theme worker still busy on exit; detaching to finish cleanup");
            }
        }
        if let Err(error) = coquille_apps::deactivate_gtk4_theme() {
            warn!(%error, "cannot clean up GTK4 theme on exit");
        }
        coquille_apps::forget_gold_gtk_theme();
    }
}
