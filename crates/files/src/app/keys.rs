//! The keyboard shortcuts of the file manager.

use super::*;

impl App {
    pub(super) fn handle_key(&mut self, key: Key, mods: Modifiers) -> Task<Message> {
        if key == Key::Named(Named::Escape) {
            if self.drag.is_some() {
                self.drag = None;
                return Task::none();
            }
            if self.dialog.is_some() {
                self.properties_seq = self.properties_seq.wrapping_add(1);
                self.dialog = None;
                return Task::none();
            }
            if self.context_menu.is_some() || self.view_menu_open {
                self.context_menu = None;
                self.view_menu_open = false;
                return Task::none();
            }
            if self.editing_path {
                self.editing_path = false;
                return Task::none();
            }
            if self.search_open {
                return self.update(Message::ToggleSearch);
            }
            if self.picker.is_some() {
                return self.update(Message::PickerCancel);
            }
            return Task::none();
        }

        // Do not hijack typing when an input modal or text field is active.
        if self.dialog.is_some() || self.editing_path || self.search_open {
            return Task::none();
        }

        if mods.control() {
            match &key {
                Key::Character(c) if c.eq_ignore_ascii_case("l") => {
                    return self.update(Message::TogglePathEdit);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("f") => {
                    return self.update(Message::ToggleSearch);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("h") => {
                    return self.update(Message::ToggleShowHidden);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("t") => {
                    let loc = self.tabs.active().location.clone();
                    return self.update(Message::OpenTab(loc));
                }
                Key::Character(c) if c.eq_ignore_ascii_case("w") => {
                    let id = self.tabs.active_id;
                    return self.update(Message::CloseTab(id));
                }
                Key::Character(c) if c.eq_ignore_ascii_case("r") => {
                    return self.update(Message::Refresh);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                    return self.update(Message::CopySelected);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("x") => {
                    return self.update(Message::CutSelected);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("v") => {
                    return self.update(Message::Paste);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("n") && mods.shift() => {
                    return self.update(Message::OpenNewFolderDialog);
                }
                Key::Character(c) if c.eq_ignore_ascii_case("a") => {
                    let all: HashSet<PathBuf> =
                        self.visible_entries().into_iter().map(|e| e.path).collect();
                    self.tabs.active_mut().selected = all;
                    return Task::none();
                }
                Key::Named(Named::Tab) => {
                    self.tabs.cycle_next();
                    return self.trigger_load();
                }
                _ => {}
            }
        }

        if mods.alt() {
            match key {
                Key::Named(Named::ArrowLeft) => return self.update(Message::Back),
                Key::Named(Named::ArrowRight) => return self.update(Message::Forward),
                Key::Named(Named::ArrowUp) => {
                    if let Some(parent) = self
                        .tabs
                        .active()
                        .location
                        .as_dir()
                        .and_then(Path::parent)
                        .map(Path::to_path_buf)
                    {
                        return self.update(Message::Navigate(Location::Directory(parent)));
                    }
                }
                _ => {}
            }
        }

        match key {
            Key::Named(Named::F2) => {
                if let Some(path) = self.tabs.active().selected.iter().next().cloned()
                    && let Some(entry) = self.entries.iter().find(|e| e.path == path).cloned()
                {
                    return self.update(Message::OpenRenameDialog(entry));
                }
            }
            Key::Named(Named::F5) => return self.update(Message::Refresh),
            Key::Named(Named::Delete) => {
                if mods.shift() {
                    return self.update(Message::AskDeletePermanent);
                }
                return self.update(Message::TrashSelected);
            }
            Key::Named(Named::Enter) => {
                if let Some(path) = self.tabs.active().selected.iter().next().cloned()
                    && let Some(entry) = self.entries.iter().find(|e| e.path == path).cloned()
                {
                    return self.update(Message::DoubleClickEntry(entry));
                }
            }
            _ => {}
        }

        Task::none()
    }
}
