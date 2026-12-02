//! Steam library discovery on Windows (registry `SteamPath` + VDF/ACF parsing).
//!
//! Maps installed game directories (`steamapps/common/<installdir>`) to
//! `steam_app_<appid>` so `coquille_model::AppKey::is_game()` works identically
//! on Windows and Linux.

#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};

/// An installed Steam game directory mapped to its `steam_app_<id>` key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamGame {
    pub app_id: u32,
    pub install_dir: PathBuf,
}

/// Lookup table from executable paths to `steam_app_<id>` keys.
#[derive(Debug, Default, Clone)]
pub struct SteamIndex {
    games: Vec<SteamGame>,
}

impl SteamIndex {
    /// Scans Steam libraries starting from the Windows registry `SteamPath`.
    #[cfg(windows)]
    pub fn discover() -> Self {
        let Some(root) = read_steam_path_from_registry() else {
            return Self::default();
        };
        Self::from_steam_root(&root)
    }

    /// Scans Steam libraries starting from `root` (e.g. `C:\Program Files (x86)\Steam`).
    pub fn from_steam_root(root: &Path) -> Self {
        let mut libraries = vec![root.to_path_buf()];
        let vdf_path = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(content) = std::fs::read_to_string(&vdf_path) {
            for extra in parse_library_folders(&content) {
                let p = PathBuf::from(extra);
                if !libraries.iter().any(|existing| eq_path_ci(existing, &p)) {
                    libraries.push(p);
                }
            }
        }

        let mut games = Vec::new();
        for lib in libraries {
            let steamapps = lib.join("steamapps");
            let Ok(entries) = std::fs::read_dir(&steamapps) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !name.starts_with("appmanifest_") || !name.ends_with(".acf") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if let Some((app_id, dir_name)) = parse_app_manifest(&text) {
                    games.push(SteamGame {
                        app_id,
                        install_dir: steamapps.join("common").join(dir_name),
                    });
                }
            }
        }

        Self { games }
    }

    /// Number of indexed Steam games.
    pub fn len(&self) -> usize {
        self.games.len()
    }

    /// Returns `steam_app_<id>` if `exe_path` lives inside a known Steam game folder.
    pub fn app_key_for_exe(&self, exe_path: &Path) -> Option<String> {
        let exe_norm = normalize_path(exe_path);
        for game in &self.games {
            let dir_norm = normalize_path(&game.install_dir);
            if exe_norm.starts_with(&dir_norm)
                && (exe_norm.len() == dir_norm.len()
                    || exe_norm.as_bytes().get(dir_norm.len()) == Some(&b'/'))
            {
                return Some(format!("steam_app_{}", game.app_id));
            }
        }
        None
    }
}

/// Extracts `"path" "..."` values from `libraryfolders.vdf`.
pub fn parse_library_folders(vdf: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in vdf.lines() {
        if let Some((key, value)) = parse_vdf_kv(line)
            && key.eq_ignore_ascii_case("path")
            && !value.is_empty()
        {
            paths.push(value.replace("\\\\", "\\"));
        }
    }
    paths
}

/// Extracts `(appid, installdir)` from a Steam `appmanifest_*.acf`.
pub fn parse_app_manifest(acf: &str) -> Option<(u32, String)> {
    let mut app_id = None;
    let mut install_dir = None;
    for line in acf.lines() {
        let Some((key, value)) = parse_vdf_kv(line) else {
            continue;
        };
        if key.eq_ignore_ascii_case("appid") {
            app_id = value.parse::<u32>().ok();
        } else if key.eq_ignore_ascii_case("installdir") && !value.is_empty() {
            install_dir = Some(value.to_owned());
        }
    }
    Some((app_id?, install_dir?))
}

fn parse_vdf_kv(line: &str) -> Option<(&str, &str)> {
    let mut parts = line.trim().split('"');
    let _before = parts.next()?;
    let key = parts.next()?;
    let _between = parts.next()?;
    let value = parts.next()?;
    Some((key, value))
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn eq_path_ci(a: &Path, b: &Path) -> bool {
    normalize_path(a) == normalize_path(b)
}

#[cfg(windows)]
fn read_steam_path_from_registry() -> Option<PathBuf> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;

    let mut size: u32 = 0;
    // SAFETY: Standard Win32 two-step `RegGetValueW` size query on `HKEY_CURRENT_USER`.
    #[allow(unsafe_code)]
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam"),
            w!("SteamPath"),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status.is_err() || size == 0 {
        return None;
    }

    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: `buf` has at least `size` bytes allocated for the `REG_SZ` string.
    #[allow(unsafe_code)]
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam"),
            w!("SteamPath"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..len]);
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_folders_vdf() {
        let vdf = r#"
        "libraryfolders"
        {
            "0"
            {
                "path"		"C:\\Program Files (x86)\\Steam"
            }
            "1"
            {
                "path"		"D:\\SteamLibrary"
            }
        }
        "#;
        assert_eq!(
            parse_library_folders(vdf),
            vec![
                r"C:\Program Files (x86)\Steam".to_owned(),
                r"D:\SteamLibrary".to_owned(),
            ]
        );
    }

    #[test]
    fn parses_app_manifest_and_matches_exe() {
        let acf = r#"
        "AppState"
        {
            "appid"		"427520"
            "name"		"Factorio"
            "installdir"		"Factorio"
        }
        "#;
        let (id, dir) = parse_app_manifest(acf).unwrap();
        assert_eq!(id, 427_520);
        assert_eq!(dir, "Factorio");

        let index = SteamIndex {
            games: vec![SteamGame {
                app_id: id,
                install_dir: PathBuf::from(r"D:\SteamLibrary\steamapps\common\Factorio"),
            }],
        };
        assert_eq!(
            index.app_key_for_exe(Path::new(
                r"d:\steamlibrary\steamapps\common\factorio\bin\x64\factorio.exe"
            )),
            Some("steam_app_427520".to_owned())
        );
        assert_eq!(
            index.app_key_for_exe(Path::new(r"C:\Windows\notepad.exe")),
            None
        );
    }
}
