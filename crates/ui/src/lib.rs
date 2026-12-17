//! What the programs of the shell drawn with iced share, so that they look
//! and behave alike: colors, font, symbols, and the link to the compositor.

#[cfg(feature = "audio")]
pub mod audio;
pub mod compositor;
pub mod glyph;
pub mod icon;
pub mod logging;
pub mod mounts;
#[cfg(feature = "secrets")]
pub mod secrets;
pub mod shine;
pub mod style;
#[cfg(target_os = "linux")]
pub mod watch;
