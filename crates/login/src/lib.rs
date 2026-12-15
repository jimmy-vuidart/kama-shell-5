//! The login screen of coquille, without its window: the protocol of
//! greetd, the conversation with it, the sessions and the account offered,
//! the automatic login. Shared by `coquille-login` (the screen) and
//! `coquille-login-config` (the helper of the settings screen).

pub mod account;
pub mod autologin;
pub mod flow;
pub mod greetd;
pub mod sessions;
pub mod words;
