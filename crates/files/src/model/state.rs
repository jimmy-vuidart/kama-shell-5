//! Persistent user preferences (global defaults, per-folder view/grouping
//! overrides, and starred files) stored in `~/.local/state/coquille/`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::entry::{SortBy, ViewMode};
use crate::model::grouping::GroupBy;

/// Per-folder view settings (overrides global defaults when present).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderView {
    pub view: ViewMode,
    pub group_by: GroupBy,
    pub sort_by: SortBy,
    pub sort_ascending: bool,
}

impl Default for FolderView {
    fn default() -> Self {
        Self {
            view: ViewMode::List,
            group_by: GroupBy::None,
            sort_by: SortBy::Name,
            sort_ascending: true,
        }
    }
}

/// Persistent file manager preferences and starred paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesState {
    #[serde(default)]
    pub defaults: FolderView,
    #[serde(default = "default_true")]
    pub dirs_first: bool,
    #[serde(default)]
    pub show_hidden: bool,
    /// Per-directory overrides keyed by absolute path string.
    #[serde(default)]
    pub per_folder: BTreeMap<String, FolderView>,
    /// Starred files and folders.
    #[serde(default)]
    pub starred: BTreeSet<PathBuf>,
}

const fn default_true() -> bool {
    true
}

impl Default for FilesState {
    fn default() -> Self {
        Self {
            defaults: FolderView::default(),
            dirs_first: true,
            show_hidden: false,
            per_folder: BTreeMap::new(),
            starred: BTreeSet::new(),
        }
    }
}

impl FilesState {
    /// Effective view settings for `folder` (falling back to global defaults).
    pub fn view_for(&self, folder: Option<&Path>) -> FolderView {
        if let Some(dir) = folder
            && let Some(custom) = self.per_folder.get(&dir.to_string_lossy().into_owned())
        {
            return custom.clone();
        }
        self.defaults.clone()
    }

    /// Saves a folder-specific view setting (or updates defaults when `folder` is `None`).
    pub fn set_view_for(&mut self, folder: Option<&Path>, view: FolderView) {
        if let Some(dir) = folder {
            let key = dir.to_string_lossy().into_owned();
            if view == self.defaults {
                self.per_folder.remove(&key);
            } else {
                // Keep state bounded for long-lived sessions.
                if self.per_folder.len() >= 256
                    && !self.per_folder.contains_key(&key)
                    && let Some(first) = self.per_folder.keys().next().cloned()
                {
                    self.per_folder.remove(&first);
                }
                self.per_folder.insert(key, view);
            }
        } else {
            self.defaults = view;
        }
    }

    /// Toggles starred state for `path`, returning `true` if now starred.
    pub fn toggle_star(&mut self, path: &Path) -> bool {
        if self.starred.contains(path) {
            self.starred.remove(path);
            false
        } else {
            self.starred.insert(path.to_path_buf());
            true
        }
    }

    pub fn is_starred(&self, path: &Path) -> bool {
        self.starred.contains(path)
    }

    /// Default path for the state JSON file (`~/.local/state/coquille/files-state.json`).
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("XDG_STATE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        base.join("coquille/files-state.json")
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json =
            serde_json::to_string_pretty(self).map_err(|e| std::io::Error::other(e.to_string()))?;
        std::fs::write(path, json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_folder_override_falls_back_to_defaults() {
        let mut st = FilesState::default();
        let dl = PathBuf::from("/home/jimmy/Téléchargements");
        let docs = PathBuf::from("/home/jimmy/Documents");

        let custom = FolderView {
            group_by: GroupBy::Date,
            ..FolderView::default()
        };
        st.set_view_for(Some(&dl), custom.clone());

        assert_eq!(st.view_for(Some(&dl)), custom);
        assert_eq!(st.view_for(Some(&docs)), st.defaults);
    }

    #[test]
    fn json_roundtrip_preserves_starred_and_overrides() {
        let mut st = FilesState::default();
        st.toggle_star(Path::new("/home/jimmy/notes.md"));
        st.set_view_for(
            Some(Path::new("/home/jimmy/Images")),
            FolderView {
                view: ViewMode::Grid,
                group_by: GroupBy::Date,
                sort_by: SortBy::Modified,
                sort_ascending: false,
            },
        );
        let json = serde_json::to_string(&st).unwrap();
        let parsed: FilesState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, st);
    }
}
