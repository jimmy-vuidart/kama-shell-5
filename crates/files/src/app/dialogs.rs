//! Dialogs, the file chooser of the portal, and toasts.

use super::*;

/// Focuses the text field of the open dialog and selects its text, so the
/// user can type the name right away.
pub(super) fn focus_dialog_input<T: Send + 'static>() -> Task<T> {
    Task::batch([
        operation::focus(crate::view::DIALOG_INPUT),
        operation::select_all(crate::view::DIALOG_INPUT),
    ])
}

impl App {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn update_dialogs(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenNewFolderDialog => {
                self.context_menu = None;
                if self.tabs.active().location.as_dir().is_some() {
                    self.dialog = Some(Dialog::NewFolder {
                        input: "Nouveau dossier".to_owned(),
                    });
                    return focus_dialog_input();
                }
                Task::none()
            }
            Message::OpenRenameDialog(entry) => {
                self.context_menu = None;
                self.dialog = Some(Dialog::Rename {
                    path: entry.path,
                    input: entry.name,
                });
                focus_dialog_input()
            }
            Message::DialogInputChanged(val) => {
                if let Some(Dialog::NewFolder { input } | Dialog::Rename { input, .. }) =
                    &mut self.dialog
                {
                    *input = val;
                }
                Task::none()
            }
            Message::DialogSubmit => {
                let Some(dialog) = self.dialog.take() else {
                    return Task::none();
                };
                match dialog {
                    Dialog::NewFolder { input } => {
                        let Some(parent) =
                            self.tabs.active().location.as_dir().map(Path::to_path_buf)
                        else {
                            return Task::none();
                        };
                        Task::perform(ops::create_folder(parent, input), |res| {
                            Message::OpFinished("Dossier créé".to_owned(), res.map(|_| ()))
                        })
                    }
                    Dialog::Rename { path, input } => {
                        Task::perform(ops::rename_entry(path, input), |res| {
                            Message::OpFinished("Élément renommé".to_owned(), res.map(|_| ()))
                        })
                    }
                    Dialog::ConfirmDelete { .. }
                    | Dialog::ConfirmEmptyTrash
                    | Dialog::Properties { .. } => Task::none(),
                }
            }
            Message::OpenProperties(entry) => {
                self.context_menu = None;
                let path = entry.path.clone();
                self.properties_seq = self.properties_seq.wrapping_add(1);
                let seq = self.properties_seq;
                self.dialog = Some(Dialog::Properties { entry, info: None });
                Task::perform(fs::compute_properties(path), move |res| {
                    Message::PropertiesLoaded(seq, res)
                })
            }
            Message::PropertiesLoaded(seq, res) => {
                if seq == self.properties_seq
                    && let Some(Dialog::Properties { info, .. }) = &mut self.dialog
                    && let Ok(loaded) = res
                {
                    *info = Some(loaded);
                }
                Task::none()
            }
            Message::ToggleExecutable(path, val) => {
                let p2 = path.clone();
                self.properties_seq = self.properties_seq.wrapping_add(1);
                let seq = self.properties_seq;
                Task::perform(
                    async move {
                        ops::set_executable(path, val).await?;
                        fs::compute_properties(p2).await
                    },
                    move |res| Message::PropertiesLoaded(seq, res),
                )
            }
            Message::CloseDialog => {
                self.properties_seq = self.properties_seq.wrapping_add(1);
                self.dialog = None;
                Task::none()
            }

            Message::PickerNameChanged(val) => {
                if let Some(p) = &mut self.picker {
                    p.filename = val;
                }
                Task::none()
            }
            Message::PickerFilterSelected(idx) => {
                if let Some(p) = &mut self.picker {
                    p.active_filter = Some(idx);
                }
                Task::none()
            }
            Message::PickerAccept => self.finish_picker(true),
            Message::PickerCancel => self.finish_picker(false),

            Message::ToastTick => {
                if let Some((_, expires)) = &self.toast
                    && Instant::now() >= *expires
                {
                    self.toast = None;
                }
                Task::none()
            }
            Message::ClearToast => {
                self.toast = None;
                Task::none()
            }
            Message::Noop => Task::none(),
            Message::Tick => {
                // Keep directory contents fresh without external watcher overhead.
                if self.dialog.is_none()
                    && self.context_menu.is_none()
                    && self.recursive_results.is_none()
                    && !self.loading
                {
                    debug!("periodic directory refresh");
                    return self.trigger_load();
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub(super) fn show_toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now() + Duration::from_millis(2800)));
    }

    pub(super) fn finish_picker(&mut self, accepted: bool) -> Task<Message> {
        let Some(picker) = self.picker.clone() else {
            return Task::none();
        };
        let response = if !accepted {
            PickerResponse::cancelled()
        } else {
            let paths = match picker.request.mode {
                PickerMode::OpenDirectory => {
                    let selected_dirs: Vec<PathBuf> = self
                        .tabs
                        .active()
                        .selected
                        .iter()
                        .filter(|p| p.is_dir())
                        .cloned()
                        .collect();
                    if !selected_dirs.is_empty() {
                        selected_dirs
                    } else if let Some(cur) = self.tabs.active().location.as_dir() {
                        vec![cur.to_path_buf()]
                    } else {
                        Vec::new()
                    }
                }
                PickerMode::SaveFile => {
                    let name = picker.filename.trim();
                    if name.is_empty() {
                        self.show_toast("Veuillez saisir un nom de fichier.");
                        return Task::none();
                    }
                    if !crate::backend::portal::is_single_filename(name) {
                        self.show_toast("Nom de fichier invalide.");
                        return Task::none();
                    }
                    let Some(dir) = self.tabs.active().location.as_dir() else {
                        return Task::none();
                    };
                    vec![dir.join(name)]
                }
                PickerMode::SaveFiles => {
                    let Some(dir) = self.tabs.active().location.as_dir() else {
                        return Task::none();
                    };
                    let paths: Vec<PathBuf> = picker
                        .request
                        .save_files
                        .iter()
                        .filter(|n| crate::backend::portal::is_single_filename(n))
                        .map(|n| dir.join(n))
                        .collect();
                    if paths.is_empty() && !picker.request.save_files.is_empty() {
                        self.show_toast("Noms de fichiers invalides.");
                        return Task::none();
                    }
                    paths
                }
                PickerMode::OpenFile | PickerMode::OpenMultiple => {
                    let files: Vec<PathBuf> = self
                        .tabs
                        .active()
                        .selected
                        .iter()
                        .filter(|p| !p.is_dir())
                        .cloned()
                        .collect();
                    if files.is_empty() {
                        self.show_toast("Sélectionnez au moins un fichier.");
                        return Task::none();
                    }
                    if picker.request.mode == PickerMode::OpenFile {
                        vec![files[0].clone()]
                    } else {
                        files
                    }
                }
            };
            PickerResponse {
                code: 0,
                paths,
                selected_filter: picker.active_filter,
            }
        };

        self.dnd_guard = None;
        if let Ok(json) = serde_json::to_string(&response) {
            let _ = std::fs::write(&picker.response_path, json);
        }
        iced::exit()
    }
}
