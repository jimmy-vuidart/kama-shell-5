//! Steam library discovery on Windows: the libraries and manifests read by
//! `coquille_apps::steam` (registry `SteamPath`, VDF/ACF), indexed by the
//! folder each game is installed in.
//!
//! Maps installed game directories (`steamapps/common/<installdir>`) to
//! `steam_app_<appid>` so `coquille_model::AppKey::is_game()` works identically
//! on Windows and Linux.

#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};

use coquille_apps::steam;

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
        let Some(root) = steam::steam_root() else {
            return Self::default();
        };
        Self::from_steam_root(&root)
    }

    /// Scans Steam libraries starting from `root` (e.g. `C:\Program Files (x86)\Steam`).
    pub fn from_steam_root(root: &Path) -> Self {
        let mut games = Vec::new();
        for library in steam::libraries(root) {
            let steamapps = library.join("steamapps");
            for path in steam::manifests(&library) {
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

/// Extracts `(appid, installdir)` from a Steam `appmanifest_*.acf`.
pub fn parse_app_manifest(acf: &str) -> Option<(u32, String)> {
    let app_id = steam::manifest_value(acf, "appid")?.parse().ok()?;
    let install_dir = steam::manifest_value(acf, "installdir").filter(|dir| !dir.is_empty())?;
    Some((app_id, install_dir.to_owned()))
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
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
            steam::parse_libraries(vdf),
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"D:\SteamLibrary"),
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

    #[test]
    fn a_manifest_without_id_or_folder_is_left_out() {
        assert_eq!(
            parse_app_manifest("\"AppState\"\n{\n\t\"installdir\"\t\"X\"\n}"),
            None
        );
        assert_eq!(
            parse_app_manifest("\"AppState\"\n{\n\t\"appid\"\t\"10\"\n\t\"installdir\"\t\"\"\n}"),
            None
        );
        assert_eq!(
            parse_app_manifest("\"appid\"\t\"abc\"\n\"installdir\"\t\"X\""),
            None
        );
    }

    #[test]
    fn a_sibling_folder_with_a_longer_name_is_another_game() {
        let index = SteamIndex {
            games: vec![SteamGame {
                app_id: 1,
                install_dir: PathBuf::from(r"D:\Steam\steamapps\common\Factorio"),
            }],
        };
        assert_eq!(
            index.app_key_for_exe(Path::new(r"D:\Steam\steamapps\common\Factorio2\game.exe")),
            None
        );
        assert_eq!(
            index.app_key_for_exe(Path::new(r"D:/Steam/steamapps/common/Factorio/")),
            Some("steam_app_1".to_owned())
        );
    }

    #[test]
    fn libraries_and_manifests_are_read_from_the_steam_folder() {
        let root = std::env::temp_dir().join(format!("coquille-win-steam-{}", std::process::id()));
        let other = root.join("library");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("steamapps")).unwrap();
        std::fs::create_dir_all(other.join("steamapps")).unwrap();
        std::fs::write(
            root.join("steamapps").join("libraryfolders.vdf"),
            format!(
                "\"libraryfolders\"\n{{\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
                other.display()
            ),
        )
        .unwrap();
        let manifest = |id: u32, dir: &str| {
            format!("\"AppState\"\n{{\n\t\"appid\"\t\"{id}\"\n\t\"installdir\"\t\"{dir}\"\n}}\n")
        };
        std::fs::write(
            root.join("steamapps/appmanifest_10.acf"),
            manifest(10, "Alpha"),
        )
        .unwrap();
        std::fs::write(
            other.join("steamapps/appmanifest_20.acf"),
            manifest(20, "Beta"),
        )
        .unwrap();
        // Not a manifest: no `.acf` suffix.
        std::fs::write(
            other.join("steamapps/appmanifest_30.tmp"),
            manifest(30, "Gamma"),
        )
        .unwrap();

        let index = SteamIndex::from_steam_root(&root);
        assert_eq!(index.len(), 2);
        let exe =
            |library: &Path, dir: &str| library.join("steamapps/common").join(dir).join("game");
        assert_eq!(
            index.app_key_for_exe(&exe(&root, "Alpha")),
            Some("steam_app_10".to_owned())
        );
        assert_eq!(
            index.app_key_for_exe(&exe(&other, "Beta")),
            Some("steam_app_20".to_owned())
        );
        assert_eq!(index.app_key_for_exe(&exe(&other, "Gamma")), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
