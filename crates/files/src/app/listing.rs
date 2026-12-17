//! What the content area lists and how: the visible entries, their
//! groups, search, sorting and the view options kept per folder.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GroupsCacheKey {
    entries_rev: u64,
    show_hidden: bool,
    dirs_first: bool,
    group_by: GroupBy,
    sort_by: SortBy,
    sort_ascending: bool,
    search_query: String,
    is_recursive: bool,
    active_filter: Option<usize>,
    only_dirs: bool,
    today: NaiveDate,
}

impl App {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn update_listing(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ToggleSearch => {
                self.search_open = !self.search_open;
                if !self.search_open {
                    self.search_seq = self.search_seq.wrapping_add(1);
                    self.search_query.clear();
                    self.recursive_results = None;
                    self.busy_task = None;
                    self.bump_entries_rev();
                    return Task::none();
                }
                operation::focus(SEARCH_INPUT)
            }
            Message::SearchChanged(q) => {
                self.search_query = q;
                if self.search_query.trim().is_empty() && self.recursive_results.take().is_some() {
                    self.bump_entries_rev();
                }
                Task::none()
            }
            Message::SearchRecursiveSubmit => {
                let q = self.search_query.trim().to_owned();
                if q.is_empty() {
                    if self.recursive_results.take().is_some() {
                        self.bump_entries_rev();
                    }
                    return Task::none();
                }
                let Some(root) = self.tabs.active().location.as_dir().map(Path::to_path_buf) else {
                    return Task::none();
                };
                self.search_seq = self.search_seq.wrapping_add(1);
                let seq = self.search_seq;
                self.busy_task = Some(format!("Recherche de « {q} »…"));
                let include_hidden = self.prefs.show_hidden;
                Task::perform(fs::search_recursive(root, q, include_hidden), move |res| {
                    Message::SearchLoaded(seq, res)
                })
            }
            Message::SearchLoaded(seq, res) => {
                if seq != self.search_seq {
                    return Task::none();
                }
                self.busy_task = None;
                match res {
                    Ok(list) => {
                        let n = list.len();
                        self.recursive_results = Some(list);
                        self.bump_entries_rev();
                        self.show_toast(format!("{n} résultat(s) trouvé(s)"));
                    }
                    Err(err) => self.show_toast(err),
                }
                Task::none()
            }

            Message::ToggleViewMode => {
                self.update_current_folder_view(|fv| {
                    fv.view = match fv.view {
                        ViewMode::List => ViewMode::Grid,
                        ViewMode::Grid => ViewMode::List,
                    };
                });
                self.reset_scroll()
            }
            Message::ToggleViewMenu => {
                self.view_menu_open = !self.view_menu_open;
                self.context_menu = None;
                Task::none()
            }
            Message::CloseOverlays => {
                self.view_menu_open = false;
                self.context_menu = None;
                Task::none()
            }
            Message::SetGroupBy(group_by) => {
                self.update_current_folder_view(|fv| fv.group_by = group_by);
                self.tabs.active_mut().collapsed_groups.clear();
                self.view_menu_open = false;
                self.reset_scroll()
            }
            Message::SetSortBy(sort_by) => {
                self.update_current_folder_view(|fv| {
                    if fv.sort_by == sort_by {
                        fv.sort_ascending = !fv.sort_ascending;
                    } else {
                        fv.sort_by = sort_by;
                        fv.sort_ascending = true;
                    }
                });
                self.reset_scroll()
            }
            Message::ToggleDirsFirst => {
                self.prefs.dirs_first = !self.prefs.dirs_first;
                self.save_prefs();
                Task::none()
            }
            Message::ToggleShowHidden => {
                self.prefs.show_hidden = !self.prefs.show_hidden;
                self.save_prefs();
                Task::none()
            }
            Message::SaveViewAsDefault => {
                let current = self.current_folder_view();
                self.prefs.defaults = current;
                self.save_prefs();
                self.view_menu_open = false;
                self.show_toast("Affichage enregistré par défaut");
                Task::none()
            }
            Message::ToggleGroupCollapse(key) => {
                self.tabs.active_mut().toggle_group(&key);
                Task::none()
            }
            Message::SelectGroup(key) => {
                let groups = self.groups();
                if let Some(group) = groups.iter().find(|g| g.key == key) {
                    let count = group.entries.len();
                    let label = group.label.as_deref().unwrap_or_default().to_owned();
                    let selected: HashSet<PathBuf> =
                        group.entries.iter().map(|e| e.path.clone()).collect();
                    drop(groups);
                    self.tabs.active_mut().selected = selected;
                    self.show_toast(format!(
                        "{count} élément(s) sélectionné(s) dans « {label} »"
                    ));
                }
                Task::none()
            }
            Message::ExpandAllGroups => {
                self.tabs.active_mut().collapsed_groups.clear();
                self.view_menu_open = false;
                Task::none()
            }

            _ => Task::none(),
        }
    }

    pub fn current_folder_view(&self) -> FolderView {
        self.prefs.view_for(self.tabs.active().location.as_dir())
    }

    pub(super) fn bump_entries_rev(&mut self) {
        self.entries_rev = self.entries_rev.wrapping_add(1);
    }

    /// Iterates entries matching the hidden flag, active search query, and picker filter.
    pub(super) fn visible_entries_iter(&self) -> impl Iterator<Item = &FileEntry> {
        let source = self.recursive_results.as_deref().unwrap_or(&self.entries);
        let query = self.search_query.trim().to_lowercase();
        let active_filter = self
            .picker
            .as_ref()
            .and_then(|p| p.active_filter.and_then(|idx| p.request.filters.get(idx)));
        let only_dirs = self
            .picker
            .as_ref()
            .is_some_and(|p| p.request.mode == PickerMode::OpenDirectory);
        let show_hidden = self.prefs.show_hidden;
        let is_recursive = self.recursive_results.is_some();

        source
            .iter()
            .filter(move |e| show_hidden || !e.is_hidden)
            .filter(move |e| !only_dirs || e.is_dir)
            .filter(move |e| {
                is_recursive || query.is_empty() || e.name.to_lowercase().contains(&query)
            })
            .filter(move |e| active_filter.is_none_or(|f| f.matches(e)))
    }

    /// Counts visible entries without cloning them (used by the status bar).
    pub fn visible_entries_count(&self) -> usize {
        self.visible_entries_iter().count()
    }

    /// Returns entries filtered by hidden flag, active search query, and picker filter.
    pub fn visible_entries(&self) -> Vec<FileEntry> {
        self.visible_entries_iter().cloned().collect()
    }

    /// Computes ordered groups ready for List or Grid rendering, reusing the
    /// cached grouping/sort output in O(1) (`Arc`) while entries and view criteria stay unchanged.
    pub fn groups(&self) -> Arc<Vec<FileGroup>> {
        let fv = self.current_folder_view();
        let today = Local::now().date_naive();
        let key = GroupsCacheKey {
            entries_rev: self.entries_rev,
            show_hidden: self.prefs.show_hidden,
            dirs_first: self.prefs.dirs_first,
            group_by: fv.group_by,
            sort_by: fv.sort_by,
            sort_ascending: fv.sort_ascending,
            search_query: self.search_query.clone(),
            is_recursive: self.recursive_results.is_some(),
            active_filter: self.picker.as_ref().and_then(|p| p.active_filter),
            only_dirs: self
                .picker
                .as_ref()
                .is_some_and(|p| p.request.mode == PickerMode::OpenDirectory),
            today,
        };
        if let Some((cached_key, cached_groups)) = self.groups_cache.borrow().as_ref()
            && *cached_key == key
        {
            return Arc::clone(cached_groups);
        }
        let entries = self.visible_entries();
        let built = Arc::new(build_groups(
            &entries,
            fv.group_by,
            fv.sort_by,
            fv.sort_ascending,
            self.prefs.dirs_first,
            today,
        ));
        *self.groups_cache.borrow_mut() = Some((key, Arc::clone(&built)));
        built
    }

    pub(super) fn save_prefs(&self) {
        if let Err(err) = self.prefs.save(&self.state_path) {
            warn!(%err, "failed to save files-state.json");
        }
    }

    pub(super) fn update_current_folder_view(&mut self, mutate: impl FnOnce(&mut FolderView)) {
        let dir = self.tabs.active().location.as_dir().map(Path::to_path_buf);
        let mut fv = self.prefs.view_for(dir.as_deref());
        mutate(&mut fv);
        self.prefs.set_view_for(dir.as_deref(), fv);
        self.save_prefs();
    }
}
