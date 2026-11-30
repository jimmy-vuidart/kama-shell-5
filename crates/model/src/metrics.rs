//! Sizes shared by the model and the renderer.

/// Logical pixel sizes of the shell chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    /// Space kept between floating windows and the edges of the usable
    /// area, and around the screens a window can be dropped on.
    pub gap: i32,
    /// Height of the server-side title bar.
    pub titlebar_height: i32,
    /// Corner radius of floating windows.
    pub corner_radius: i32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            gap: 8,
            titlebar_height: 38,
            corner_radius: 12,
        }
    }
}
