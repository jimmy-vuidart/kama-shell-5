//! Reading the configuration file again while the compositor runs, when the
//! settings screen asks for it.
//!
//! What takes effect at once: theme, accent, terminal, keyboard layout,
//! the role and scale of each screen, and what game mode may do on the
//! hardware. XWayland (the scale of X11 applications
//! included) is decided when the compositor starts.

use smithay::input::keyboard::XkbConfig;
use tracing::{info, warn};

use crate::backend::Backend;
use crate::outputs::RoleConfig;
use crate::state::State;
use crate::{config, default_terminal, keyboard_layout};

impl State {
    /// Reads the configuration again and applies what can change now. A
    /// file that is gone or broken changes nothing.
    pub fn reload_config(&mut self) {
        let Some(config) = config::reload(self.config_path.as_deref()) else {
            return;
        };
        info!("configuration read again");
        self.share_appearance();

        // A file that names no theme leaves the one in use.
        let kind = config.theme.unwrap_or(self.theme.kind);
        self.painter.set_font(config.font());
        self.restyle(kind, config.accent());
        self.terminal = config.terminal.clone().unwrap_or_else(default_terminal);
        self.lock_command = config.lock_command.clone();
        self.detect_locker();
        self.shell
            .desk
            .set_extra_games(config.game.extra_games.clone());
        self.set_idle_config(config.idle);
        if !self.keyboard_pinned {
            let keyboard = &config.keyboard;
            self.set_keyboard_layout(keyboard.layout.as_deref(), keyboard.variant.as_deref());
        }
        if let Backend::Udev(udev) = &mut self.backend {
            udev.set_game(&config.game);
            udev.set_pointers(&config.mouse, &config.touchpad);
        }
        self.pace.set_enabled(config.animations.enabled());
        self.set_outputs(&config.outputs, &config.scale);
        let blur_changed = self.glass.blur != config.glass.blur;
        self.glass = config.glass;
        if blur_changed && let Some(app_theme) = &self.app_theme {
            app_theme.tell(crate::app_theme::AppAppearance {
                kind: self.theme.kind,
                accent: self.accent,
                glass_blur: self.glass.blur,
            });
        }
        self.wallpaper_config = config.wallpaper.clone();
        self.refresh_wallpapers_async();
        self.redraw_whole();
        // A screen that just lost its variable refresh rate needs a frame
        // to learn it.
        self.queue_redraw();
        self.config_changed();
    }

    /// Applies role and scale settings to the live backend.
    fn set_outputs(&mut self, roles: &RoleConfig, scales: &config::ScaleConfig) {
        let Backend::Winit(winit) = &mut self.backend else {
            self.configure_drm_outputs(roles, scales);
            return;
        };
        if self.scale_pinned {
            return;
        }
        let scale = winit.simulated.scale(scales);
        if scale != winit.scale {
            info!(scale = scale.get(), "scale changed");
            winit.scale = scale;
            let size = winit.backend.window_size();
            self.resize_window(size);
            self.after_rescale();
        }
    }

    /// What follows a change of scale, on either backend.
    pub(crate) fn after_rescale(&mut self) {
        let largest = self.shell.screens.iter().map(|screen| screen.scale).max();
        if self.xdisplay.is_some() && largest != Some(self.x11_scale) {
            info!(
                x11_scale = self.x11_scale.get(),
                "X11 applications keep their scale until the next start"
            );
        }
        self.refresh_wallpapers_async();
        self.reconfigure_lock_surfaces();
        self.shell_changed();
    }

    /// Gives the keyboard the layout the configuration names, or the one of
    /// the system. A layout XKB does not know leaves the keyboard as it is.
    fn set_keyboard_layout(&mut self, layout: Option<&str>, variant: Option<&str>) {
        self.keyboard_base = keyboard_layout::detect(layout, variant);
        self.apply_keyboard_layout();
    }

    /// Forces QWERTY (for games), or gives the usual layout back.
    pub fn set_qwerty(&mut self, on: bool) {
        if self.qwerty == on {
            return;
        }
        self.qwerty = on;
        self.apply_keyboard_layout();
        self.shell_changed();
    }

    /// Gives the keyboard the usual layout, or QWERTY while it is forced.
    fn apply_keyboard_layout(&mut self) {
        let wanted = keyboard_layout::effective(&self.keyboard_base, self.qwerty);
        if wanted == self.keyboard {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let config = XkbConfig {
            layout: &wanted.layout,
            variant: &wanted.variant,
            options: wanted.options.clone(),
            ..XkbConfig::default()
        };
        // A new layout starts with every lock off: Num Lock and Caps Lock
        // stay as they were.
        let before = keyboard.modifier_state();
        match keyboard.set_xkb_config(self, config) {
            Ok(()) => {
                let mut locks = keyboard.modifier_state();
                locks.num_lock = before.num_lock;
                locks.caps_lock = before.caps_lock;
                keyboard.set_modifier_state(locks);
                keyboard.advertise_modifier_state(self);
                self.backend.update_led_state(keyboard.led_state());
                info!(
                    layout = wanted.layout,
                    variant = wanted.variant,
                    "keyboard layout changed"
                );
                self.keyboard = wanted;
            }
            Err(error) => warn!(
                layout = wanted.layout,
                variant = wanted.variant,
                ?error,
                "not a keyboard layout: the keyboard stays as it was"
            ),
        }
    }
}
