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
                let done_msg = if is_move {
                    "Déplacement terminé"
                } else {
                    "Copie terminée"
                };
                self.start_transfer(clip.paths, dest, is_move, done_msg.to_owned(), None)
            }
            Message::JobFinished(id, res) => {
                if let Err(err) = &res
                    && err != ops::CANCELLED
                {
                    self.show_toast(err.clone());
                }
                self.jobs.finish(id, res);
                self.update(Message::Refresh)
            }
            Message::CancelJob(id) => {
                self.jobs.cancel(id);
                Task::none()
            }
            Message::DismissJob(id) => {
                self.jobs.dismiss(id);
                Task::none()
            }
            Message::ClearFinishedJobs => {
                self.jobs.clear_finished();
                Task::none()
            }
            Message::OpFinished(ok_msg, res) => {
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
                let id = self
                    .jobs
                    .start(JobKind::Trash, "Déplacement vers la corbeille", None);
                Task::perform(ops::trash_entries(paths), move |res| {
                    Message::JobFinished(id, res.map(|_| "Déplacé vers la corbeille".to_owned()))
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
                let id = self.jobs.start(JobKind::Restore, "Restauration", None);
                Task::perform(ops::restore_from_trash(stems), move |res| {
                    Message::JobFinished(id, res.map(|_| "Élément(s) restauré(s)".to_owned()))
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
                let id = self
                    .jobs
                    .start(JobKind::Trash, "Vidage de la corbeille", None);
                Task::perform(ops::empty_trash(), move |res| {
                    Message::JobFinished(id, res.map(|_| "Corbeille vidée".to_owned()))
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
                let id = self
                    .jobs
                    .start(JobKind::Delete, "Suppression définitive", None);
                Task::perform(ops::delete_permanently(paths), move |res| {
                    Message::JobFinished(id, res.map(|_| "Supprimé définitivement".to_owned()))
                })
            }
            Message::ExtractArchive(archive, into_sub) => {
                self.context_menu = None;
                let id = self
                    .jobs
                    .start(JobKind::Archive, "Extraction de l'archive", None);
                Task::perform(ops::extract_archive(archive, into_sub), move |res| {
                    Message::JobFinished(id, res.map(|_| "Archive extraite".to_owned()))
                })
            }
            Message::CompressSelected(fmt) => {
                self.context_menu = None;
                let paths: Vec<PathBuf> = self.tabs.active().selected.iter().cloned().collect();
                if paths.is_empty() {
                    return Task::none();
                }
                let id = self.jobs.start(
                    JobKind::Archive,
                    format!("Compression ({})…", fmt.extension()),
                    None,
                );
                Task::perform(ops::compress_entries(paths, fmt), move |res| {
                    Message::JobFinished(id, res.map(|_| "Archive créée".to_owned()))
                })
            }

            _ => Task::none(),
        }
    }
}
