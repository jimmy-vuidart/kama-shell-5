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

use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use tracing::warn;

use crate::theme::{Rgba, ThemeKind};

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
        let spawned = std::thread::Builder::new()
            .name("app-theme".to_owned())
            .spawn(move || {
                while let Ok(mut appearance) = receiver.recv() {
                    // Only the last of quick changes matters.
                    while let Ok(newer) = receiver.try_recv() {
                        appearance = newer;
                    }
                    coquille_apps::tell_applications(
                        appearance.kind.into(),
                        appearance.accent,
                        appearance.glass_blur,
                    );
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
        // Close the channel first and wait for any in-flight write to finish
        // before removing the import block.
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Err(error) = coquille_apps::deactivate_gtk4_theme() {
            warn!(%error, "cannot clean up GTK4 theme on exit");
        }
    }
}
