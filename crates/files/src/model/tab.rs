//! Tabs, location history (back/forward), selection, and collapsed group state.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::model::grouping::GroupKey;

/// Any location a tab can display.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
    Directory(PathBuf),
    Recent,
    Starred,
    Trash,
}

impl Location {
    /// Human-readable title for tab labels and window subtitle (French).
    pub fn title(&self, home: Option<&Path>) -> String {
        match self {
            Self::Recent => "Récents".to_owned(),
            Self::Starred => "Favoris".to_owned(),
            Self::Trash => "Corbeille".to_owned(),
            Self::Directory(path) => {
                if home == Some(path.as_path()) {
                    return "Dossier personnel".to_owned();
                }
                path.file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| "/".to_owned())
            }
        }
    }

    /// Breadcrumb segments `(label, target_path)` for directory locations.
    pub fn breadcrumbs(&self, home: Option<&Path>) -> Vec<(String, Location)> {
        match self {
            Self::Recent => vec![("Récents".to_owned(), Self::Recent)],
            Self::Starred => vec![("Favoris".to_owned(), Self::Starred)],
            Self::Trash => vec![("Corbeille".to_owned(), Self::Trash)],
            Self::Directory(path) => {
                if let Some(home) = home
                    && let Ok(rel) = path.strip_prefix(home)
                {
                    let mut crumbs = vec![(
                        "Dossier personnel".to_owned(),
                        Self::Directory(home.to_path_buf()),
                    )];
                    let mut acc = home.to_path_buf();
                    for comp in rel.components() {
                        acc.push(comp);
                        crumbs.push((
                            comp.as_os_str().to_string_lossy().into_owned(),
                            Self::Directory(acc.clone()),
                        ));
                    }
                    return crumbs;
                }
                let mut crumbs = vec![("/".to_owned(), Self::Directory(PathBuf::from("/")))];
                let mut acc = PathBuf::from("/");
                for comp in path.components().skip(1) {
                    acc.push(comp);
                    crumbs.push((
                        comp.as_os_str().to_string_lossy().into_owned(),
                        Self::Directory(acc.clone()),
                    ));
                }
                crumbs
            }
        }
    }

    pub fn as_dir(&self) -> Option<&Path> {
        match self {
            Self::Directory(p) => Some(p.as_path()),
            _ => None,
        }
    }
}

/// State of one open tab.
#[derive(Debug, Clone)]
pub struct Tab {
    pub id: u64,
    pub location: Location,
    history: Vec<Location>,
    cursor: usize,
    pub selected: HashSet<PathBuf>,
    pub anchor: Option<PathBuf>,
    pub collapsed_groups: HashSet<GroupKey>,
}

impl Tab {
    pub fn new(id: u64, initial: Location) -> Self {
        Self {
            id,
            location: initial.clone(),
            history: vec![initial],
            cursor: 0,
            selected: HashSet::new(),
            anchor: None,
            collapsed_groups: HashSet::new(),
        }
    }

    pub fn navigate(&mut self, dest: Location) {
        if self.location == dest {
            return;
        }
        self.history.truncate(self.cursor + 1);
        self.history.push(dest.clone());
        self.cursor = self.history.len() - 1;
        self.location = dest;
        self.selected.clear();
        self.anchor = None;
        self.collapsed_groups.clear();
    }

    pub fn can_go_back(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.cursor + 1 < self.history.len()
    }

    pub fn go_back(&mut self) -> bool {
        if !self.can_go_back() {
            return false;
        }
        self.cursor -= 1;
        self.location = self.history[self.cursor].clone();
        self.selected.clear();
        self.anchor = None;
        true
    }

    pub fn go_forward(&mut self) -> bool {
        if !self.can_go_forward() {
            return false;
        }
        self.cursor += 1;
        self.location = self.history[self.cursor].clone();
        self.selected.clear();
        self.anchor = None;
        true
    }

    pub fn select_single(&mut self, path: PathBuf) {
        self.selected.clear();
        self.selected.insert(path.clone());
        self.anchor = Some(path);
    }

    pub fn toggle_select(&mut self, path: PathBuf) {
        if !self.selected.remove(&path) {
            self.selected.insert(path.clone());
        }
        self.anchor = Some(path);
    }

    pub fn select_range(&mut self, ordered_paths: &[PathBuf], target: &Path) {
        let Some(target_idx) = ordered_paths.iter().position(|p| p == target) else {
            return;
        };
        let anchor_idx = self
            .anchor
            .as_ref()
            .and_then(|a| ordered_paths.iter().position(|p| p == a))
            .unwrap_or(target_idx);
        let (start, end) = if anchor_idx <= target_idx {
            (anchor_idx, target_idx)
        } else {
            (target_idx, anchor_idx)
        };
        self.selected.clear();
        for p in &ordered_paths[start..=end] {
            self.selected.insert(p.clone());
        }
    }

    pub fn toggle_group(&mut self, key: &GroupKey) {
        if !self.collapsed_groups.remove(key) {
            self.collapsed_groups.insert(key.clone());
        }
    }
}

/// Ordered collection of tabs in a window.
#[derive(Debug, Clone)]
pub struct TabSet {
    pub tabs: Vec<Tab>,
    pub active_id: u64,
    next_id: u64,
}

impl TabSet {
    pub fn new(initial: Location) -> Self {
        Self {
            tabs: vec![Tab::new(1, initial)],
            active_id: 1,
            next_id: 2,
        }
    }

    pub fn active(&self) -> &Tab {
        self.tabs
            .iter()
            .find(|t| t.id == self.active_id)
            .unwrap_or(&self.tabs[0])
    }

    pub fn active_mut(&mut self) -> &mut Tab {
        let id = self.active_id;
        if let Some(pos) = self.tabs.iter().position(|t| t.id == id) {
            &mut self.tabs[pos]
        } else {
            &mut self.tabs[0]
        }
    }

    pub fn open_tab(&mut self, location: Location) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab::new(id, location));
        self.active_id = id;
        id
    }

    pub fn close_tab(&mut self, id: u64) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        self.tabs.remove(pos);
        if self.active_id == id {
            let next_pos = pos.saturating_sub(1).min(self.tabs.len() - 1);
            self.active_id = self.tabs[next_pos].id;
        }
        true
    }

    pub fn cycle_next(&mut self) {
        if self.tabs.len() <= 1 {
            return;
        }
        if let Some(pos) = self.tabs.iter().position(|t| t.id == self.active_id) {
            let next = (pos + 1) % self.tabs.len();
            self.active_id = self.tabs[next].id;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_back_and_forward_truncates_on_new_branch() {
        let mut tab = Tab::new(1, Location::Directory(PathBuf::from("/a")));
        tab.navigate(Location::Directory(PathBuf::from("/b")));
        tab.navigate(Location::Directory(PathBuf::from("/c")));
        assert!(tab.can_go_back());
        assert!(!tab.can_go_forward());

        assert!(tab.go_back());
        assert_eq!(tab.location, Location::Directory(PathBuf::from("/b")));
        assert!(tab.can_go_forward());

        tab.navigate(Location::Directory(PathBuf::from("/d")));
        assert!(!tab.can_go_forward());
        assert!(tab.go_back());
        assert_eq!(tab.location, Location::Directory(PathBuf::from("/b")));
    }

    #[test]
    fn breadcrumbs_collapse_home_prefix() {
        let home = PathBuf::from("/home/jimmy");
        let loc = Location::Directory(PathBuf::from("/home/jimmy/Projets/coquille"));
        let crumbs = loc.breadcrumbs(Some(&home));
        let labels: Vec<&str> = crumbs.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, vec!["Dossier personnel", "Projets", "coquille"]);
    }

    #[test]
    fn range_selection_spans_anchor_to_target() {
        let paths: Vec<PathBuf> = (0..5).map(|i| PathBuf::from(format!("/{i}"))).collect();
        let mut tab = Tab::new(1, Location::Directory(PathBuf::from("/")));
        tab.select_single(paths[1].clone());
        tab.select_range(&paths, &paths[3]);
        assert_eq!(tab.selected.len(), 3);
        assert!(tab.selected.contains(&paths[1]));
        assert!(tab.selected.contains(&paths[2]));
        assert!(tab.selected.contains(&paths[3]));
    }
}
