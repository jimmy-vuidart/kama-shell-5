//! Dragging files: inside the window, to the sidebar, out to other
//! applications and in from them.

use super::*;

/// Valid internal drop targets while dragging files inside `coquille-files`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropTarget {
    Directory(PathBuf),
    Trash,
    Bookmark,
}

impl DropTarget {
    pub fn label(&self) -> String {
        match self {
            Self::Directory(p) => p
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| "/".to_owned()),
            Self::Trash => "la corbeille".to_owned(),
            Self::Bookmark => "les signets".to_owned(),
        }
    }
}

/// Active pointer drag-and-drop state.
#[derive(Debug, Clone)]
pub struct DragState {
    pub paths: Vec<PathBuf>,
    /// True when at least one dragged path is a directory (computed once on press).
    pub has_dir: bool,
    pub pressed_path: PathBuf,
    pub was_multi_selected: bool,
    pub origin: Point,
    pub active: bool,
    pub hovered_target: Option<DropTarget>,
}

impl App {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn update_drag(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::DragEnter(target) => {
                if let Some(drag) = &mut self.drag
                    && drag.active
                {
                    let valid = match &target {
                        DropTarget::Directory(dir) => !drag.paths.iter().any(|p| p == dir),
                        DropTarget::Bookmark => drag.paths.iter().any(|p| p.is_dir()),
                        DropTarget::Trash => true,
                    };
                    if valid {
                        drag.hovered_target = Some(target);
                    }
                }
                Task::none()
            }
            Message::DragExit(target) => {
                if let Some(drag) = &mut self.drag
                    && drag.hovered_target.as_ref() == Some(&target)
                {
                    drag.hovered_target = None;
                }
                Task::none()
            }
            Message::MouseLeftReleased => {
                let Some(drag) = self.drag.take() else {
                    return Task::none();
                };
                if !drag.active {
                    if drag.was_multi_selected
                        && !self.modifiers.control()
                        && !self.modifiers.shift()
                    {
                        self.tabs.active_mut().select_single(drag.pressed_path);
                    }
                    return Task::none();
                }

                let Some(target) = drag.hovered_target else {
                    return Task::none();
                };
                let is_move = !self.modifiers.control();
                self.drop_on(target, drag.paths, is_move, None)
            }
            Message::DisplayFound(display) => {
                let Some(display) = display else {
                    return Task::none();
                };
                if self.dnd_guard.is_some() {
                    return Task::none();
                }
                // SAFETY: See `ForeignDisplay::new` in `WindowOpened`; `self.dnd_guard`
                // is dropped before closing the window or exiting.
                #[allow(unsafe_code)]
                let (stream, guard) = unsafe { dnd::listen(display.as_ptr()) };
                self.dnd_guard = Some(guard);
                Task::run(stream, Message::ExternalDrop)
            }
            Message::ExternalDrop(dnd::DropEvent::Hovered { x, y }) => {
                self.external_target_seq = self.external_target_seq.wrapping_add(1);
                if self.dialog.is_some() || self.context_menu.is_some() || self.view_menu_open {
                    self.external_drop_hover = false;
                    self.external_target = None;
                    return Task::none();
                }
                self.external_drop_hover = true;
                let seq = self.external_target_seq;
                view::drop_zone::find(self, Point::new(x, y))
                    .map(move |target| Message::ExternalTarget(seq, target))
            }
            Message::ExternalDrop(dnd::DropEvent::Action { is_move }) => {
                self.external_move = is_move;
                Task::none()
            }
            Message::ExternalTarget(seq, target) => {
                if self.external_drop_hover && seq == self.external_target_seq {
                    self.external_target = target;
                }
                Task::none()
            }
            Message::ExternalDrop(dnd::DropEvent::Left) => {
                self.external_target_seq = self.external_target_seq.wrapping_add(1);
                self.external_drop_hover = false;
                self.external_target = None;
                Task::none()
            }
            Message::ExternalDrop(dnd::DropEvent::Dropped {
                paths,
                is_move,
                completion,
            }) => {
                self.external_target_seq = self.external_target_seq.wrapping_add(1);
                self.external_drop_hover = false;
                if self.dialog.is_some() || self.context_menu.is_some() || self.view_menu_open {
                    self.external_target = None;
                    completion.finish(false);
                    return Task::none();
                }
                let target = self.external_target.take().or_else(|| {
                    let dir = self.tabs.active().location.as_dir()?;
                    Some(DropTarget::Directory(dir.to_path_buf()))
                });
                let Some(target) = target else {
                    completion.finish(false);
                    return Task::none();
                };
                debug!(
                    ?target,
                    count = paths.len(),
                    is_move,
                    "files dropped from another application"
                );
                self.drop_on(target, paths, is_move, Some(completion))
            }

            _ => Task::none(),
        }
    }

    /// Hands an active internal drag off to the coquille compositor as a native
    /// Wayland `wl_data_device` drag-and-drop so any application can receive it.
    pub(super) fn handoff_external_drag(&mut self) {
        let Some(link) = &self.link else {
            return;
        };
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.active || drag.paths.is_empty() {
            return;
        }
        let is_dir = drag.has_dir && drag.paths.len() == 1;
        let _ = link.send(Command::StartFileDrag {
            paths: drag.paths,
            copy: self.modifiers.control(),
            is_dir,
        });
    }

    /// Returns whether an internal drag operation is actively in flight.
    pub fn active_drag(&self) -> Option<&DragState> {
        self.drag.as_ref().filter(|d| d.active)
    }

    /// Returns whether `target` is currently highlighted as the active drop target.
    pub fn is_drop_hovered(&self, target: &DropTarget) -> bool {
        let internal = self.active_drag().and_then(|d| d.hovered_target.as_ref());
        let external = self
            .external_target
            .as_ref()
            .filter(|_| self.external_drop_hover);
        internal.or(external).is_some_and(|t| t == target)
    }

    /// Drops `paths` on `target`: into a folder (moved or copied), into
    /// the Trash, or among the bookmarks.
    /// Runs a copy or move listed, with its progress, in the sidebar operations.
    pub(super) fn start_transfer(
        &mut self,
        paths: Vec<PathBuf>,
        dest: PathBuf,
        is_move: bool,
        done: String,
        completion: Option<dnd::DropCompletion>,
    ) -> Task<Message> {
        let progress = ops::ProgressHandle::default();
        let label = DropTarget::Directory(dest.clone()).label();
        let count = paths.len();
        let s = if count > 1 { "s" } else { "" };
        let (kind, title) = if is_move {
            (
                JobKind::Move,
                format!("Déplacement de {count} élément{s} vers {label}"),
            )
        } else {
            (
                JobKind::Copy,
                format!("Copie de {count} élément{s} vers {label}"),
            )
        };
        let id = self.jobs.start(kind, title, Some(progress.clone()));
        Task::perform(
            ops::transfer_entries(paths, dest, is_move, progress),
            move |r| {
                if let Some(completion) = completion {
                    completion.finish(r.is_ok());
                }
                Message::JobFinished(id, r.map(|_| done))
            },
        )
    }

    pub(super) fn drop_on(
        &mut self,
        target: DropTarget,
        paths: Vec<PathBuf>,
        is_move: bool,
        completion: Option<dnd::DropCompletion>,
    ) -> Task<Message> {
        match target {
            DropTarget::Directory(dest) => {
                // Already there, or into itself: nothing to do.
                let paths: Vec<PathBuf> = paths
                    .into_iter()
                    .filter(|p| p.parent() != Some(dest.as_path()) && !dest.starts_with(p))
                    .collect();
                if paths.is_empty() {
                    if let Some(completion) = completion {
                        completion.finish(false);
                    }
                    return Task::none();
                }
                let count = paths.len();
                let label = DropTarget::Directory(dest.clone()).label();
                let done = if is_move {
                    format!("{count} élément(s) déplacé(s) dans {label}")
                } else {
                    format!("{count} élément(s) copié(s) dans {label}")
                };
                self.start_transfer(paths, dest, is_move, done, completion)
            }
            DropTarget::Trash => {
                let count = paths.len();
                let id = self.jobs.start(
                    JobKind::Trash,
                    format!("Mise à la corbeille de {count} élément(s)"),
                    None,
                );
                Task::perform(ops::trash_entries(paths), move |r| {
                    if let Some(completion) = completion {
                        completion.finish(r.is_ok());
                    }
                    Message::JobFinished(
                        id,
                        r.map(|_| format!("{count} élément(s) mis à la corbeille")),
                    )
                })
            }
            DropTarget::Bookmark => {
                let dirs: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_dir()).collect();
                if dirs.is_empty() {
                    if let Some(completion) = completion {
                        completion.finish(false);
                    }
                    return Task::none();
                }
                Task::perform(
                    async move {
                        for d in dirs {
                            volumes::add_bookmark(d).await?;
                        }
                        Ok(())
                    },
                    move |r| {
                        if let Some(completion) = completion {
                            // Never confirm a Move onto bookmarks so the source keeps the folder.
                            completion.finish(r.is_ok() && !is_move);
                        }
                        Message::OpFinished("Signet ajouté".to_owned(), r)
                    },
                )
            }
        }
    }
}
