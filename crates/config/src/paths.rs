//! Platform-aware directories for coquille's configuration, state, and data.
//!
//! On Unix (Linux), this follows XDG (`$XDG_CONFIG_HOME`, `$XDG_STATE_HOME`,
//! `$XDG_DATA_HOME`, `$XDG_RUNTIME_DIR`, falling back to `$HOME/.config` etc.).
//! On Windows, configuration lives in `%APPDATA%\coquille` and state/logs/data
//! live in `%LOCALAPPDATA%\coquille`.

use std::ffi::OsString;
use std::path::PathBuf;

/// Directory holding `config.toml`.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_with(|k| std::env::var_os(k))
}

/// Default path to `config.toml`.
pub fn config_file() -> Option<PathBuf> {
    Some(config_dir()?.join("config.toml"))
}

/// Directory holding logs and runtime state (`win.log`, etc.).
pub fn state_dir() -> Option<PathBuf> {
    state_dir_with(|k| std::env::var_os(k))
}

/// Directory holding persistent user data (`game_notes.json`, etc.).
pub fn data_dir() -> Option<PathBuf> {
    data_dir_with(|k| std::env::var_os(k))
}

/// Directory holding runtime sockets on Unix (`$XDG_RUNTIME_DIR`); `None` on Windows.
pub fn runtime_dir() -> Option<PathBuf> {
    runtime_dir_with(|k| std::env::var_os(k))
}

#[cfg(windows)]
fn config_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    windows_config_dir_with(env)
}

#[cfg(not(windows))]
fn config_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    unix_config_dir_with(env)
}

#[cfg(windows)]
fn state_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    windows_local_dir_with(env)
}

#[cfg(not(windows))]
fn state_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    unix_state_dir_with(env)
}

#[cfg(windows)]
fn data_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    windows_local_dir_with(env)
}

#[cfg(not(windows))]
fn data_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    unix_data_dir_with(env)
}

#[cfg(windows)]
fn runtime_dir_with(_env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    None
}

#[cfg(not(windows))]
fn runtime_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    unix_abs_env(&env, "XDG_RUNTIME_DIR")
}

#[cfg_attr(windows, allow(dead_code))]
fn unix_abs_env(env: &impl Fn(&str) -> Option<OsString>, key: &str) -> Option<PathBuf> {
    env(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg_attr(windows, allow(dead_code))]
fn unix_config_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let base = unix_abs_env(&env, "XDG_CONFIG_HOME")
        .or_else(|| Some(unix_abs_env(&env, "HOME")?.join(".config")))?;
    Some(base.join("coquille"))
}

#[cfg_attr(windows, allow(dead_code))]
fn unix_state_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let base = unix_abs_env(&env, "XDG_STATE_HOME")
        .or_else(|| Some(unix_abs_env(&env, "HOME")?.join(".local/state")))?;
    Some(base.join("coquille"))
}

#[cfg_attr(windows, allow(dead_code))]
fn unix_data_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let base = unix_abs_env(&env, "XDG_DATA_HOME")
        .or_else(|| Some(unix_abs_env(&env, "HOME")?.join(".local/share")))?;
    Some(base.join("coquille"))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_config_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let base = env("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            Some(
                PathBuf::from(env("USERPROFILE").filter(|v| !v.is_empty())?)
                    .join("AppData")
                    .join("Roaming"),
            )
        })?;
    Some(base.join("coquille"))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn windows_local_dir_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let base = env("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            Some(
                PathBuf::from(env("USERPROFILE").filter(|v| !v.is_empty())?)
                    .join("AppData")
                    .join("Local"),
            )
        })?;
    Some(base.join("coquille"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| OsString::from(v))
        }
    }

    #[test]
    fn unix_paths_follow_xdg_and_home_fallbacks() {
        let with_xdg = fake_env(&[
            ("XDG_CONFIG_HOME", "/tmp/cfg"),
            ("XDG_STATE_HOME", "/tmp/state"),
            ("XDG_DATA_HOME", "/tmp/data"),
            ("HOME", "/home/alice"),
        ]);
        assert_eq!(
            unix_config_dir_with(&with_xdg),
            Some(PathBuf::from("/tmp/cfg").join("coquille"))
        );
        assert_eq!(
            unix_state_dir_with(&with_xdg),
            Some(PathBuf::from("/tmp/state").join("coquille"))
        );
        assert_eq!(
            unix_data_dir_with(&with_xdg),
            Some(PathBuf::from("/tmp/data").join("coquille"))
        );

        let home_only = fake_env(&[("HOME", "/home/alice")]);
        assert_eq!(
            unix_config_dir_with(&home_only),
            Some(
                PathBuf::from("/home/alice")
                    .join(".config")
                    .join("coquille")
            )
        );
        assert_eq!(
            unix_state_dir_with(&home_only),
            Some(
                PathBuf::from("/home/alice")
                    .join(".local/state")
                    .join("coquille")
            )
        );
        assert_eq!(
            unix_data_dir_with(&home_only),
            Some(
                PathBuf::from("/home/alice")
                    .join(".local/share")
                    .join("coquille")
            )
        );
    }

    #[test]
    fn windows_paths_follow_appdata_and_userprofile_fallbacks() {
        let with_appdata = fake_env(&[
            ("APPDATA", r"C:\Users\alice\AppData\Roaming"),
            ("LOCALAPPDATA", r"C:\Users\alice\AppData\Local"),
        ]);
        assert_eq!(
            windows_config_dir_with(&with_appdata),
            Some(PathBuf::from(r"C:\Users\alice\AppData\Roaming").join("coquille"))
        );
        assert_eq!(
            windows_local_dir_with(&with_appdata),
            Some(PathBuf::from(r"C:\Users\alice\AppData\Local").join("coquille"))
        );

        let profile_only = fake_env(&[("USERPROFILE", r"C:\Users\alice")]);
        assert_eq!(
            windows_config_dir_with(&profile_only),
            Some(
                PathBuf::from(r"C:\Users\alice")
                    .join("AppData")
                    .join("Roaming")
                    .join("coquille")
            )
        );
        assert_eq!(
            windows_local_dir_with(&profile_only),
            Some(
                PathBuf::from(r"C:\Users\alice")
                    .join("AppData")
                    .join("Local")
                    .join("coquille")
            )
        );
    }

    #[test]
    fn empty_and_relative_env_vars_are_ignored() {
        let relative = fake_env(&[("XDG_CONFIG_HOME", "relative/cfg"), ("HOME", "")]);
        assert_eq!(unix_config_dir_with(&relative), None);

        let relative_with_home = fake_env(&[("XDG_CONFIG_HOME", "rel"), ("HOME", "/home/alice")]);
        assert_eq!(
            unix_config_dir_with(&relative_with_home),
            Some(
                PathBuf::from("/home/alice")
                    .join(".config")
                    .join("coquille")
            )
        );

        let empty_win = fake_env(&[("APPDATA", ""), ("USERPROFILE", "")]);
        assert_eq!(windows_config_dir_with(&empty_win), None);
    }
}
