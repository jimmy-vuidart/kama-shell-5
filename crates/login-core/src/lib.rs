//! Pure-Rust metadata shared by the login screen (`coquille-login`), the
//! settings screen (`coquille-settings`), and the `coquille-login-config`
//! helper: human accounts, installed Wayland/X11 sessions, and `greetd`
//! autologin editing. Free of any Wayland or `iced` dependency so it compiles
//! on every supported platform.

pub mod account;
pub mod autologin;
pub mod sessions;
