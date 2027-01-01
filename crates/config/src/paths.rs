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

/// Directory holding persistent user data (such as saved audio volumes).
pub fn data_dir() -> Option<PathBuf> {
    data_dir_with(|k| std::env::var_os(k))
}

/// Directory holding runtime sockets on Unix (`$XDG_RUNTIME_DIR`); `None` on Windows.
pub fn runtime_dir() -> Option<PathBuf> {
    runtime_dir_with(|k| std::env::var_os(k))
}

/// The user's home directory: `$HOME`, ignored when empty or relative
/// (`%USERPROFILE%` on Windows).
pub fn home_dir() -> Option<PathBuf> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    unix_abs_env(&|k: &str| std::env::var_os(k), key)
}

/// `$XDG_CONFIG_HOME`, or `~/.config` (Unix base directory, not coquille's own).
pub fn xdg_config_home() -> Option<PathBuf> {
    xdg_home_with(|k| std::env::var_os(k), "XDG_CONFIG_HOME", ".config")
}

/// `$XDG_DATA_HOME`, or `~/.local/share`.
pub fn xdg_data_home() -> Option<PathBuf> {
    xdg_home_with(|k| std::env::var_os(k), "XDG_DATA_HOME", ".local/share")
}

/// `$XDG_STATE_HOME`, or `~/.local/state`.
pub fn xdg_state_home() -> Option<PathBuf> {
    xdg_home_with(|k| std::env::var_os(k), "XDG_STATE_HOME", ".local/state")
}

/// `$XDG_CACHE_HOME`, or `~/.cache`.
pub fn xdg_cache_home() -> Option<PathBuf> {
    xdg_home_with(|k| std::env::var_os(k), "XDG_CACHE_HOME", ".cache")
}

/// A directory named by an environment variable, when absolute and non-empty.
pub fn unix_env_dir(key: &str) -> Option<PathBuf> {
    unix_abs_env(&|k: &str| std::env::var_os(k), key)
}

/// An XDG base directory: the variable when absolute and non-empty, else
/// `fallback` under an absolute `$HOME`.
fn xdg_home_with(
    env: impl Fn(&str) -> Option<OsString>,
    key: &str,
    fallback: &str,
) -> Option<PathBuf> {
    unix_abs_env(&env, key).or_else(|| Some(unix_abs_env(&env, "HOME")?.join(fallback)))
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
    fn xdg_base_directories_reject_empty_or_relative_values() {
        let env = fake_env(&[("XDG_CACHE_HOME", "/var/cache/me"), ("HOME", "/home/alice")]);
        assert_eq!(
            xdg_home_with(&env, "XDG_CACHE_HOME", ".cache"),
            Some(PathBuf::from("/var/cache/me"))
        );
        assert_eq!(
            xdg_home_with(&env, "XDG_DATA_HOME", ".local/share"),
            Some(PathBuf::from("/home/alice/.local/share"))
        );
        let bad = fake_env(&[("XDG_STATE_HOME", "relative"), ("HOME", "/home/alice")]);
        assert_eq!(
            xdg_home_with(&bad, "XDG_STATE_HOME", ".local/state"),
            Some(PathBuf::from("/home/alice/.local/state"))
        );
        let empty = fake_env(&[("XDG_CONFIG_HOME", ""), ("HOME", "")]);
        assert_eq!(xdg_home_with(&empty, "XDG_CONFIG_HOME", ".config"), None);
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
