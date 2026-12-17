//! Input devices of libinput: mice and touchpads as configured, keyboard
//! LEDs.

use super::*;

/// A touchpad can be tapped; a mouse cannot.
pub(super) fn is_touchpad(device: &smithay::reexports::input::Device) -> bool {
    device.config_tap_finger_count() > 0
}

pub(super) fn apply_touchpad_to_device(
    device: &mut smithay::reexports::input::Device,
    touchpad: &TouchpadConfig,
) {
    use smithay::reexports::input::{ClickMethod, ScrollMethod};

    let name = device.name().into_owned();
    let check = |what: &str, result: Result<(), smithay::reexports::input::DeviceConfigError>| {
        if let Err(error) = result {
            warn!(name = %name, ?error, "cannot set the touchpad's {what}");
        }
    };
    check("tap", device.config_tap_set_enabled(touchpad.tap()));
    check(
        "tap and drag",
        device.config_tap_set_drag_enabled(touchpad.tap_drag()),
    );
    if device.config_dwt_is_available() {
        check(
            "disable while typing",
            device.config_dwt_set_enabled(touchpad.disable_while_typing()),
        );
    }
    if device.config_scroll_has_natural_scroll() {
        check(
            "natural scroll",
            device.config_scroll_set_natural_scroll_enabled(touchpad.natural_scroll()),
        );
    }
    if device
        .config_scroll_methods()
        .contains(&ScrollMethod::TwoFinger)
    {
        check(
            "two-finger scroll",
            device.config_scroll_set_method(ScrollMethod::TwoFinger),
        );
    }
    let method = match touchpad.click_method() {
        TouchpadClick::Fingers => ClickMethod::Clickfinger,
        TouchpadClick::Areas => ClickMethod::ButtonAreas,
    };
    if device.config_click_methods().contains(&method) {
        check("click method", device.config_click_set_method(method));
    }
    if device.config_accel_is_available() {
        let speed = touchpad.accel_speed.unwrap_or(0.0).clamp(-1.0, 1.0);
        check("speed", device.config_accel_set_speed(speed));
    }
}

pub(super) fn apply_mouse_to_device(
    device: &mut smithay::reexports::input::Device,
    mouse: &MouseConfig,
) {
    use crate::config::MouseAccelProfile;
    use smithay::reexports::input::AccelProfile;

    if device.config_accel_is_available() {
        let speed = mouse
            .accel_speed
            .unwrap_or_else(|| device.config_accel_default_speed());
        let clamped = speed.clamp(-1.0, 1.0);
        if let Err(err) = device.config_accel_set_speed(clamped) {
            warn!(name = %device.name(), ?err, speed = clamped, "cannot set pointer speed");
        }

        let profile = mouse
            .accel_profile
            .map(|p| match p {
                MouseAccelProfile::Flat => AccelProfile::Flat,
                MouseAccelProfile::Adaptive => AccelProfile::Adaptive,
            })
            .or_else(|| device.config_accel_default_profile());
        if let Some(profile) = profile
            && device.config_accel_profiles().contains(&profile)
            && let Err(err) = device.config_accel_set_profile(profile)
        {
            warn!(
                name = %device.name(),
                ?err,
                ?profile,
                "cannot set pointer acceleration profile"
            );
        }
    }

    if device.config_scroll_has_natural_scroll() {
        let natural = mouse
            .natural_scroll
            .unwrap_or_else(|| device.config_scroll_default_natural_scroll_enabled());
        if let Err(err) = device.config_scroll_set_natural_scroll_enabled(natural) {
            warn!(name = %device.name(), ?err, natural, "cannot set natural scroll");
        }
    }

    if device.config_left_handed_is_available() {
        let left_handed = mouse
            .left_handed
            .unwrap_or_else(|| device.config_left_handed_default());
        if let Err(err) = device.config_left_handed_set(left_handed) {
            warn!(name = %device.name(), ?err, left_handed, "cannot set left handed mode");
        }
    }
}

impl Udev {
    pub fn device_added(
        &mut self,
        device: &smithay::reexports::input::Device,
        led_state: Option<smithay::input::keyboard::LedState>,
    ) {
        if device.has_capability(smithay::reexports::input::DeviceCapability::Pointer) {
            let mut dev = device.clone();
            if is_touchpad(&dev) {
                info!(name = %device.name(), "touchpad added");
                apply_touchpad_to_device(&mut dev, &self.touchpad);
            } else {
                info!(name = %device.name(), "pointer device added");
                apply_mouse_to_device(&mut dev, &self.mouse);
            }
            if !self.pointer_devices.contains(&dev) {
                self.pointer_devices.push(dev);
            }
        }
        if device.has_capability(smithay::reexports::input::DeviceCapability::Keyboard) {
            info!(name = %device.name(), "keyboard device added");
            let mut dev = device.clone();
            if let Some(led_state) = led_state {
                dev.led_update(led_state.into());
            }
            if !self.keyboard_devices.contains(&dev) {
                self.keyboard_devices.push(dev);
            }
        }
    }

    pub fn device_removed(&mut self, device: &smithay::reexports::input::Device) {
        self.pointer_devices.retain(|d| d != device);
        self.keyboard_devices.retain(|d| d != device);
    }

    pub fn update_led_state(&mut self, led_state: smithay::input::keyboard::LedState) {
        let leds = led_state.into();
        for device in &mut self.keyboard_devices {
            device.led_update(leds);
        }
    }

    /// The mouse and the touchpad each get their own settings, when they
    /// changed.
    pub fn set_pointers(&mut self, mouse: &MouseConfig, touchpad: &TouchpadConfig) {
        if *mouse != self.mouse {
            info!(?mouse, "mouse settings changed");
            self.mouse = mouse.clone();
            for device in self
                .pointer_devices
                .iter_mut()
                .filter(|device| !is_touchpad(device))
            {
                apply_mouse_to_device(device, mouse);
            }
        }
        if *touchpad != self.touchpad {
            info!(?touchpad, "touchpad settings changed");
            self.touchpad = touchpad.clone();
            for device in self
                .pointer_devices
                .iter_mut()
                .filter(|device| is_touchpad(device))
            {
                apply_touchpad_to_device(device, touchpad);
            }
        }
    }

    /// A touchpad is plugged in (a laptop).
    pub fn has_touchpad(&self) -> bool {
        self.pointer_devices.iter().any(is_touchpad)
    }
}
