//! The login screen of coquille, without its window: the protocol of
//! greetd, the conversation with it, the sessions and the account offered,
//! the automatic login. Shared by `coquille-login` (the screen) and
//! `coquille-login-config` (the helper of the settings screen).

pub use coquille_login_core::{account, autologin, sessions};
pub mod flow;
pub mod greetd;
pub mod words;
