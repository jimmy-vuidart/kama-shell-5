//! Acting on entries: selection, opening, the clipboard, the trash,
//! archives and the file operations themselves.

use super::*;

impl App {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn update_entries(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ClickEntry(path) => {
                self.context_menu = None;
                self.view_menu_open = false;
                let already_selected = self.tabs.active().selected.contains(&path);
                let was_multi = already_selected && self.tabs.active().selected.len() > 1;
                if self.modifiers.control() {
                    self.tabs.active_mut().toggle_select(path.clone());
                } else if self.modifiers.shift() {
                    let ordered: Vec<PathBuf> = self
                        .groups()
                        .iter()
                        .flat_map(|g| g.entries.iter())
                        .map(|e| e.path.clone())
                        .collect();
                    self.tabs.active_mut().select_range(&ordered, &path);
                } else if !was_multi {
                    self.tabs.active_mut().select_single(path.clone());
                }
                if self.tabs.active().location != Location::Trash {
                    let drag_paths: Vec<PathBuf> = if self.tabs.active().selected.contains(&path) {
                        self.tabs.active().selected.iter().cloned().collect()
                    } else {
                        vec![path.clone()]
                    };
                    let has_dir = drag_paths.iter().any(|p| p.is_dir());
                    self.cursor = last_cursor();
                    self.drag = Some(DragState {
                        paths: drag_paths,
                        has_dir,
                        pressed_path: path.clone(),
                        was_multi_selected: was_multi,
                        origin: self.cursor,
                        active: false,
                        hovered_target: None,
                    });
                }
                if let Some(picker) = &mut self.picker
                    && !path.is_dir()
                    && let Some(name) = path.file_name()
                {
                    picker.filename = name.to_string_lossy().into_owned();
                }
                Task::none()
            }
            Message::DoubleClickEntry(entry) => {
                self.drag = None;
                self.context_menu = None;
                if entry.is_dir {
                    return self.update(Message::Navigate(Location::Directory(entry.path)));
                }
                if self.picker.is_some() {
                    return self.update(Message::PickerAccept);
                }
                if let Err(err) = open::open_file(&entry.path) {
                    self.show_toast(err);
                }
                Task::none()
            }
            Message::MiddleClickEntry(entry) => {
                if entry.is_dir {
                    return self.update(Message::OpenTab(Location::Directory(entry.path)));
                }
                Task::none()
            }
            Message::RightClickEntry(entry) => {
                self.view_menu_open = false;
                if !self.tabs.active().selected.contains(&entry.path) {
                    self.tabs.active_mut().select_single(entry.path.clone());
                }
                self.cursor = last_cursor();
                self.context_menu = Some(ContextMenu {
                    position: self.cursor,
                    target: ContextTarget::Entry(entry),
                });
                Task::none()
            }
            Message::RightClickBackground => {
                self.view_menu_open = false;
                if self.tabs.active().location.as_dir().is_none() {
                    self.context_menu = None;
                    return Task::none();
                }
                self.cursor = last_cursor();
                self.context_menu = Some(ContextMenu {
                    position: self.cursor,
                    target: ContextTarget::Background,
                });
                Task::none()
            }
            Message::RightClickBookmark(path) => {
                self.view_menu_open = false;
                self.cursor = last_cursor();
                self.context_menu = Some(ContextMenu {
                    position: self.cursor,
                    target: ContextTarget::Bookmark(path),
                });
                Task::none()
            }
            Message::ToggleStar(path) => {
                let now_starred = self.prefs.toggle_star(&path);
                self.save_prefs();
                self.show_toast(if now_starred {
                    "Ajouté aux favoris"
                } else {
                    "Retiré des favoris"
                });
                if self.tabs.active().location == Location::Starred {
                    return self.trigger_load();
                }
                Task::none()
            }

            Message::OpenEntry(entry) => {
                self.context_menu = None;
                self.update(Message::DoubleClickEntry(entry))
            }
            Message::OpenTerminal(dir) => {
                self.context_menu = None;
                if let Err(err) = open::open_terminal(&dir) {
                    self.show_toast(err);
                }
                Task::none()
            }
            Message::CopyPath(path) => {
                self.context_menu = None;
                open::copy_path_text(path);
                self.show_toast("Chemin copié");
                Task::none()
            }
            Message::CopySelected => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                self.cut_paths.clear();
                let n = paths.len();
                self.show_toast(format!("{n} élément(s) copié(s)"));
                Task::perform(clipboard::write_files(paths, false), |res| {
                    if let Err(err) = res {
                        warn!(%err, "clipboard copy failed");
                    }
                    Message::Noop
                })
            }
            Message::CutSelected => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                self.cut_paths = paths.iter().cloned().collect();
                let n = paths.len();
                self.show_toast(format!("{n} élément(s) coupé(s)"));
                Task::perform(clipboard::write_files(paths, true), |res| {
                    if let Err(err) = res {
                        warn!(%err, "clipboard cut failed");
                    }
                    Message::Noop
                })
            }
            Message::Paste => {
                self.context_menu = None;
                let Some(dest) = self.tabs.active().location.as_dir().map(Path::to_path_buf) else {
                    return Task::none();
                };
                self.paste_seq = self.paste_seq.wrapping_add(1);
                let seq = self.paste_seq;
                Task::perform(clipboard::read_files(), move |clip| {
                    Message::ClipboardReadForPaste(seq, dest, clip)
                })
            }
            Message::ClipboardReadForPaste(seq, dest, clip) => {
                if seq != self.paste_seq
                    || self.tabs.active().location.as_dir() != Some(dest.as_path())
                {
                    return Task::none();
                }
                let Some(clip) = clip else {
                    self.show_toast("Aucun fichier dans le presse-papiers");
                    return Task::none();
                };
                let is_move = clip.is_cut;
                if is_move {
                    self.cut_paths.clear();
                }
                let label = if is_move {
                    "Déplacement en cours…"
                } else {
                    "Copie en cours…"
                };
                self.busy_task = Some(label.to_owned());
                let done_msg = if is_move {
                    "Déplacement terminé"
                } else {
                    "Copie terminée"
                };
                self.start_transfer(clip.paths, dest, is_move, done_msg.to_owned(), None)
            }
            Message::OpFinished(ok_msg, res) => {
                self.busy_task = None;
                self.transfer = None;
                match res {
                    Ok(()) => self.show_toast(ok_msg),
                    Err(err) => self.show_toast(err),
                }
                self.update(Message::Refresh)
            }
            Message::TrashSelected => {
                self.context_menu = None;
                if self.tabs.active().location == Location::Trash {
                    return self.update(Message::AskDeletePermanent);
                }
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                self.busy_task = Some("Déplacement vers la corbeille…".to_owned());
                Task::perform(ops::trash_entries(paths), |res| {
                    Message::OpFinished("Déplacé vers la corbeille".to_owned(), res.map(|_| ()))
                })
            }
            Message::RestoreSelected => {
                self.context_menu = None;
                let selected = &self.tabs.active().selected;
                let stems: Vec<String> = self
                    .entries
                    .iter()
                    .filter(|e| selected.contains(&e.path))
                    .filter_map(|e| e.trash_id.clone())
                    .collect();
                if stems.is_empty() {
                    return Task::none();
                }
                self.busy_task = Some("Restauration…".to_owned());
                Task::perform(ops::restore_from_trash(stems), |res| {
                    Message::OpFinished("Élément(s) restauré(s)".to_owned(), res.map(|_| ()))
                })
            }
            Message::AskEmptyTrash => {
                self.context_menu = None;
                self.dialog = Some(Dialog::ConfirmEmptyTrash);
                Task::none()
            }
            Message::EmptyTrash => {
                if !matches!(self.dialog.take(), Some(Dialog::ConfirmEmptyTrash)) {
                    return Task::none();
                }
                self.busy_task = Some("Vidage de la corbeille…".to_owned());
                Task::perform(ops::empty_trash(), |res| {
                    Message::OpFinished("Corbeille vidée".to_owned(), res)
                })
            }
            Message::AskDeletePermanent => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if !paths.is_empty() {
                    self.dialog = Some(Dialog::ConfirmDelete { paths });
                }
                Task::none()
            }
            Message::ConfirmDeletePermanent => {
                let Some(Dialog::ConfirmDelete { paths }) = self.dialog.take() else {
                    return Task::none();
                };
                self.busy_task = Some("Suppression définitive…".to_owned());
                Task::perform(ops::delete_permanently(paths), |res| {
                    Message::OpFinished("Supprimé définitivement".to_owned(), res.map(|_| ()))
                })
            }
            Message::ExtractArchive(archive, into_sub) => {
                self.context_menu = None;
                self.busy_task = Some("Extraction de l'archive…".to_owned());
                Task::perform(ops::extract_archive(archive, into_sub), |res| {
                    Message::OpFinished("Archive extraite".to_owned(), res.map(|_| ()))
                })
            }
            Message::CompressSelected(fmt) => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                self.busy_task = Some(format!("Compression ({})…", fmt.extension()));
                Task::perform(ops::compress_entries(paths, fmt), |res| {
                    Message::OpFinished("Archive créée".to_owned(), res.map(|_| ()))
                })
            }

            _ => Task::none(),
        }
    }
}
