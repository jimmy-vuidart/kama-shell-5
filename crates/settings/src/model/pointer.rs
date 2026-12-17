//! How the sliders of the mouse, the touchpad and the dock map to the
//! values of `config.toml`.

/// The pointer speed range on the slider, as a percentage (-100 to 100).
pub const MOUSE_SPEED_RANGE: std::ops::RangeInclusive<i32> = -100..=100;

pub const MOUSE_SPEED_STEP: i32 = 5;

/// Converts a speed from config [-1.0, 1.0] to a slider value [-100, 100].
pub fn speed_to_slider(speed: f64) -> i32 {
    let percent = (speed.clamp(-1.0, 1.0) * 100.0).round() as i32;
    percent.clamp(*MOUSE_SPEED_RANGE.start(), *MOUSE_SPEED_RANGE.end())
}

/// Converts a slider value [-100, 100] to a config speed [-1.0, 1.0].
pub fn slider_to_speed(slider: i32) -> f64 {
    let clamped = slider.clamp(*MOUSE_SPEED_RANGE.start(), *MOUSE_SPEED_RANGE.end());
    (clamped as f64) / 100.0
}

/// The dock icon sizes the slider offers, in pixels.
pub const DOCK_ICON_SIZE_RANGE: std::ops::RangeInclusive<u32> = 16..=64;

pub const DOCK_ICON_SIZE_STEP: u32 = 4;

/// What the slider of dock icon size shows for a size in the config.
pub fn dock_icon_size_on_slider(size: u32) -> u32 {
    let clamped = size.clamp(*DOCK_ICON_SIZE_RANGE.start(), *DOCK_ICON_SIZE_RANGE.end());
    let start = *DOCK_ICON_SIZE_RANGE.start();
    let rounded = ((clamped - start + DOCK_ICON_SIZE_STEP / 2) / DOCK_ICON_SIZE_STEP)
        * DOCK_ICON_SIZE_STEP
        + start;
    rounded.clamp(*DOCK_ICON_SIZE_RANGE.start(), *DOCK_ICON_SIZE_RANGE.end())
}
