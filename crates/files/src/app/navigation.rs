//! Going from folder to folder: tabs, history, the path bar, the sidebar
//! and its volumes, and loading a folder.

use std::sync::atomic::Ordering;

use super::*;

impl App {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn update_navigation(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(loc) => {
                self.context_menu = None;
                self.view_menu_open = false;
                self.editing_path = false;
                self.search_query.clear();
                self.recursive_results = None;
                self.invalidate_navigation_tasks();
                self.tabs.active_mut().navigate(loc);
                let scroll = self.reset_scroll();
                let load = self.trigger_load();
                Task::batch([scroll, load])
            }
            Message::Back => {
                self.context_menu = None;
                self.editing_path = false;
                if self.tabs.active_mut().go_back() {
                    self.invalidate_navigation_tasks();
                    let scroll = self.reset_scroll();
                    let load = self.trigger_load();
                    return Task::batch([scroll, load]);
                }
                Task::none()
            }
            Message::Forward => {
                self.context_menu = None;
                self.editing_path = false;
                if self.tabs.active_mut().go_forward() {
                    self.invalidate_navigation_tasks();
                    let scroll = self.reset_scroll();
                    let load = self.trigger_load();
                    return Task::batch([scroll, load]);
                }
                Task::none()
            }
            Message::Refresh => {
                self.context_menu = None;
                self.view_menu_open = false;
                self.reset_disk_usage();
                let load_dir = self.trigger_load();
                let load_sb = self.reload_sidebar();
                Task::batch([load_dir, load_sb])
            }
            Message::OpenTab(loc) => {
                self.context_menu = None;
                self.invalidate_navigation_tasks();
                self.tabs.open_tab(loc);
                let scroll = self.reset_scroll();
                let load = self.trigger_load();
                Task::batch([scroll, load])
            }
            Message::SelectTab(id) => {
                self.context_menu = None;
                self.invalidate_navigation_tasks();
                self.tabs.active_id = id;
                let scroll = self.reset_scroll();
                let load = self.trigger_load();
                Task::batch([scroll, load])
            }
            Message::CloseTab(id) => {
                if self.tabs.close_tab(id) {
                    self.invalidate_navigation_tasks();
                    let scroll = self.reset_scroll();
                    let load = self.trigger_load();
                    return Task::batch([scroll, load]);
                }
                Task::none()
            }
            Message::TogglePathEdit => {
                self.editing_path = !self.editing_path;
                if self.editing_path {
                    self.path_input = self
                        .tabs
                        .active()
                        .location
                        .as_dir()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    return operation::focus(PATH_INPUT);
                }
                Task::none()
            }
            Message::PathInputChanged(val) => {
                self.path_input = val;
                Task::none()
            }
            Message::PathInputSubmit => {
                let raw = self.path_input.trim();
                let expanded = if let Some(rest) = raw.strip_prefix("~/") {
                    self.home
                        .as_ref()
                        .map(|h| h.join(rest))
                        .unwrap_or_else(|| PathBuf::from(raw))
                } else if raw == "~" {
                    self.home.clone().unwrap_or_else(|| PathBuf::from("/"))
                } else {
                    PathBuf::from(raw)
                };
                self.editing_path = false;
                if expanded.is_dir() {
                    self.update(Message::Navigate(Location::Directory(expanded)))
                } else {
                    self.show_toast(format!("Dossier introuvable : {}", expanded.display()));
                    Task::none()
                }
            }

            Message::SidebarLoaded(seq, data) => {
                if seq == self.sidebar_seq {
                    self.sidebar = data;
                }
                Task::none()
            }
            Message::ClickVolume(vol) => {
                if vol.mounted
                    && let Some(mp) = vol.mount_point
                {
                    return self.update(Message::Navigate(Location::Directory(mp)));
                }
                self.mounting_volume = Some(vol.label.clone());
                self.show_toast(format!("Montage de {}…", vol.label));
                Task::perform(volumes::mount_volume(vol), Message::VolumeMounted)
            }
            Message::VolumeMounted(res) => {
                self.mounting_volume = None;
                let reload_sb = self.reload_sidebar();
                match res {
                    Ok(mp) => {
                        self.show_toast("Volume monté");
                        let nav = self.update(Message::Navigate(Location::Directory(mp)));
                        Task::batch([reload_sb, nav])
                    }
                    Err(err) => {
                        self.show_toast(err);
                        reload_sb
                    }
                }
            }
            Message::EjectVolume(vol) => {
                let label = vol.label.clone();
                self.show_toast(format!("Éjection de {label}…"));
                Task::perform(volumes::unmount_volume(vol), move |res| {
                    Message::VolumeUnmounted(label, res)
                })
            }
            Message::VolumeUnmounted(label, res) => {
                let reload_sb = self.reload_sidebar();
                match res {
                    Ok(()) => {
                        self.show_toast(format!("{label} éjecté"));
                        if let Some(cur) = self.tabs.active().location.as_dir()
                            && !cur.exists()
                            && let Some(home) = self.home.clone()
                        {
                            let nav = self.update(Message::Navigate(Location::Directory(home)));
                            return Task::batch([reload_sb, nav]);
                        }
                    }
                    Err(err) => self.show_toast(err),
                }
                reload_sb
            }
            Message::AddBookmark(path) => {
                self.context_menu = None;
                Task::perform(volumes::add_bookmark(path), |res| {
                    Message::OpFinished("Signet ajouté".to_owned(), res)
                })
            }
            Message::RemoveBookmark(path) => {
                self.context_menu = None;
                Task::perform(volumes::remove_bookmark(path), |res| {
                    Message::OpFinished("Signet retiré".to_owned(), res)
                })
            }

            Message::DirectoryLoaded(seq, loc, res) => {
                if seq != self.load_seq || loc != self.tabs.active().location {
                    return Task::none();
                }
                self.loading = false;
                let mut count_task = Task::none();
                match res {
                    Ok(list) => {
                        if matches!(loc, Location::Directory(_)) {
                            let dirs: Vec<PathBuf> = list
                                .iter()
                                .filter(|e| e.is_dir && e.child_count.is_none())
                                .map(|e| e.path.clone())
                                .collect();
                            if !dirs.is_empty() {
                                count_task =
                                    Task::perform(fs::count_children(dirs), move |counts| {
                                        Message::ChildCountsLoaded(seq, counts)
                                    });
                            }
                        }
                        self.entries = list;
                        self.load_error = None;
                    }
                    Err(err) => {
                        self.entries.clear();
                        self.load_error = Some(err);
                    }
                }
                self.bump_entries_rev();
                count_task
            }
            Message::ChildCountsLoaded(seq, counts) => {
                if seq != self.load_seq || counts.is_empty() {
                    return Task::none();
                }
                let by_path: HashMap<PathBuf, usize> = counts.into_iter().collect();
                let mut changed = false;
                for entry in &mut self.entries {
                    if let Some(&count) = by_path.get(&entry.path)
                        && entry.child_count != Some(count)
                    {
                        entry.child_count = Some(count);
                        changed = true;
                    }
                }
                if changed {
                    self.bump_entries_rev();
                }
                Task::none()
            }
            Message::ContentScrolled(y, height) => {
                self.scroll_y = y.max(0.0);
                self.viewport_h = height.max(0.0);
                Task::none()
            }
            Message::FreeSpaceLoaded(seq, bytes) => {
                if seq == self.load_seq {
                    self.free_space = bytes;
                }
                Task::none()
            }
            Message::ComputeDiskUsage => {
                self.reset_disk_usage();
                let Some(dir) = self.tabs.active().location.as_dir() else {
                    return Task::none();
                };
                let dir = dir.to_path_buf();
                self.disk_usage_dir = Some(dir.clone());
                self.disk_usage_pending = true;
                let seq = self.disk_usage_seq.load(Ordering::Relaxed);
                Task::perform(
                    fs::disk_usage(dir, seq, self.disk_usage_seq.clone()),
                    move |bytes| Message::DiskUsageLoaded(seq, bytes),
                )
            }
            Message::DiskUsageLoaded(seq, bytes) => {
                if seq == self.disk_usage_seq.load(Ordering::Relaxed) {
                    self.disk_usage = bytes;
                    self.disk_usage_pending = false;
                }
                Task::none()
            }

            _ => Task::none(),
        }
    }

    pub(super) fn reset_scroll(&mut self) -> Task<Message> {
        self.scroll_y = 0.0;
        operation::snap_to(CONTENT_SCROLL, operation::RelativeOffset::START)
    }

    pub(super) fn reload_sidebar(&mut self) -> Task<Message> {
        self.sidebar_seq = self.sidebar_seq.wrapping_add(1);
        let seq = self.sidebar_seq;
        Task::perform(volumes::load_sidebar(), move |data| {
            Message::SidebarLoaded(seq, data)
        })
    }

    pub(super) fn invalidate_navigation_tasks(&mut self) {
        self.search_seq = self.search_seq.wrapping_add(1);
        self.paste_seq = self.paste_seq.wrapping_add(1);
    }

    /// Forgets the disk usage and stops the walk computing it, if any.
    fn reset_disk_usage(&mut self) {
        self.disk_usage_seq.fetch_add(1, Ordering::Relaxed);
        self.disk_usage_dir = None;
        self.disk_usage = None;
        self.disk_usage_pending = false;
    }

    pub(super) fn trigger_load(&mut self) -> Task<Message> {
        self.load_seq = self.load_seq.wrapping_add(1);
        let seq = self.load_seq;
        let loc = self.tabs.active().location.clone();
        let starred = self.prefs.starred.clone();
        self.loading = true;
        self.load_error = None;
        self.recursive_results = None;
        self.bump_entries_rev();

        let load_entries = Task::perform(fs::load_location(loc.clone(), starred), move |res| {
            Message::DirectoryLoaded(seq, loc, res)
        });

        // Kept when the same directory reloads by itself: a directory written to
        // constantly would otherwise never let the walk finish.
        if self.disk_usage_dir.as_deref() != self.tabs.active().location.as_dir() {
            self.reset_disk_usage();
        }
        let load_space = if let Some(dir) = self.tabs.active().location.as_dir() {
            Task::perform(fs::free_space(dir.to_path_buf()), move |bytes| {
                Message::FreeSpaceLoaded(seq, bytes)
            })
        } else {
            self.free_space = None;
            Task::none()
        };

        Task::batch([load_entries, load_space])
    }
}
