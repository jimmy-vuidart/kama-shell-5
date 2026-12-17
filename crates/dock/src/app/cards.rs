//! The cards of the launcher fed from the network (daily tasks, project
//! tickets), their API tokens and game notes.

use super::*;

impl Dock {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn handle_cards(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::DailyTaskToggle(id) => {
                self.widgets.toggle_daily_task(&id);
                Task::none()
            }
            Message::GameNoteEdit(target, key, current) => {
                self.editing_game = Some((target, key, current));
                operation::focus(ui::cards::game_note_input_id(target))
            }
            Message::GameNoteDraft(text) => {
                if let Some((_, _, draft)) = &mut self.editing_game {
                    *draft = text;
                }
                Task::none()
            }
            Message::GameNoteSave => {
                if let Some((_, key, draft)) = self.editing_game.take() {
                    self.widgets.game_notes.set(key, draft);
                    self.invalidate_started_games();
                    if let Err(error) = self.widgets.game_notes.save(&self.options.state_dir) {
                        warn!(%error, "cannot save game notes");
                    }
                }
                Task::none()
            }
            Message::GameNoteCancel => {
                self.editing_game = None;
                Task::none()
            }
            Message::LaunchGame(key) => {
                let games = self.started_games();
                if let Some(game) = games.iter().find(|g| g.key == key) {
                    if let Some(id) = game.steam_id {
                        self.send(Command::OpenOn {
                            apps: vec![format!("steam_app_{id}")],
                            screen: OutputRole::Center,
                        });
                    }
                    if let Some(command) = &game.command {
                        spawn(command);
                    }
                }
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::RefreshDailyTasks => self.fetch_daily_tasks(),
            Message::DailyTasksLoaded(seq, result) => {
                if seq != self.tasks_fetch_seq {
                    return Task::none();
                }
                self.tasks_fetching = false;
                match result {
                    Ok(items) => {
                        self.widgets.daily_tasks = items;
                        self.widgets.daily_tasks_status = DailyTasksStatus::Ready;
                    }
                    Err(error) => {
                        warn!(?error, "failed to load daily tasks");
                        if matches!(error, TasksError::Unauthorized) {
                            self.widgets.daily_tasks.clear();
                        }
                        self.widgets.daily_tasks_status =
                            DailyTasksStatus::Error(error.user_message().to_owned());
                    }
                }
                Task::none()
            }
            Message::RefreshProjectTasks => self.fetch_project_tasks(),
            Message::ProjectTasksLoaded(seq, result) => {
                if seq != self.foundry_fetch_seq {
                    return Task::none();
                }
                self.foundry_fetching = false;
                match result {
                    Ok(items) => {
                        self.widgets.project_tasks = items;
                        self.widgets.project_tasks_status = ProjectTasksStatus::Ready;
                    }
                    Err(error) => {
                        warn!(?error, "failed to load Kama-Foundry tickets");
                        if matches!(error, FoundryError::Unauthorized) {
                            self.widgets.project_tasks.clear();
                        }
                        self.widgets.project_tasks_status =
                            ProjectTasksStatus::Error(error.user_message().to_owned());
                    }
                }
                Task::none()
            }
            Message::TokensLoaded(tokens) => {
                if !self.options.is_real(Backend::Compositor) {
                    return Task::none();
                }
                let tasks_changed = tokens.tasks != self.config.tasks_token;
                let foundry_changed = tokens.foundry != self.config.foundry_token;
                self.config.tasks_token = tokens.tasks.clone();
                self.config.foundry_token = tokens.foundry.clone();
                let mut tasks = Vec::new();
                if tasks_changed {
                    tasks.push(self.reset_daily_tasks_for_config());
                } else if self.config.tasks_token.is_none()
                    && matches!(self.widgets.daily_tasks_status, DailyTasksStatus::Loading)
                {
                    self.widgets.daily_tasks_status = DailyTasksStatus::MissingToken;
                }
                if foundry_changed {
                    tasks.push(self.reset_project_tasks_for_config());
                } else if self.config.foundry_token.is_none()
                    && matches!(
                        self.widgets.project_tasks_status,
                        ProjectTasksStatus::Loading
                    )
                {
                    self.widgets.project_tasks_status = ProjectTasksStatus::MissingToken;
                }
                Task::batch(tasks)
            }
            Message::OpenProjectTask(url) | Message::OpenExternalUrl(url) => {
                if let Err(error) = coquille_apps::open_url(&url) {
                    warn!(%url, %error, "failed to open URL");
                }
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::OpenSyncthing => {
                if let Some(url) = self.syncthing.web_url.clone() {
                    return self.update(Message::OpenExternalUrl(url));
                }
                Task::none()
            }
            Message::OpenGdrive => {
                if !self.options.is_real(Backend::Gdrive) {
                    if self.gdrive.mounted {
                        self.gdrive.mounted = false;
                        self.gdrive.state = GdriveState::Unmounted;
                        self.gdrive.detail = None;
                    } else {
                        self.gdrive.mounted = true;
                        self.gdrive.state = GdriveState::Idle;
                        self.gdrive.detail = None;
                    }
                    return Task::none();
                }
                if self.gdrive.mounted {
                    if let Some(path) = self.gdrive.mount_point.clone() {
                        spawn(&files_command(&path));
                        let close_pop = self.close_popover();
                        return close_pop.chain(self.update(Message::CloseLauncher));
                    }
                } else if self.gdrive.mount_point.is_some() {
                    self.request(Request::GdriveMount);
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub(super) fn load_tokens(&self, legacy: coquille_ui::secrets::Tokens) -> Task<Message> {
        let config_path = self.options.config.clone();
        Task::perform(
            coquille_ui::secrets::load_and_migrate(config_path, legacy),
            Message::TokensLoaded,
        )
    }

    pub(super) fn reset_daily_tasks_for_config(&mut self) -> Task<Message> {
        self.tasks_fetch_seq += 1;
        self.tasks_fetching = false;
        self.last_tasks_fetch = None;
        if !self.options.is_real(Backend::Compositor) && self.config.tasks_token.is_none() {
            return Task::none();
        }
        self.widgets.daily_tasks.clear();
        if self.config.tasks_token.is_some() {
            self.widgets.daily_tasks_status = DailyTasksStatus::Loading;
            if self.should_poll_widgets() {
                return self.fetch_daily_tasks();
            }
        } else {
            self.widgets.daily_tasks_status = DailyTasksStatus::MissingToken;
        }
        Task::none()
    }

    pub(super) fn fetch_daily_tasks_if_due(&mut self, interval: Duration) -> Task<Message> {
        if self.config.tasks_token.is_none() || self.tasks_fetching {
            return Task::none();
        }
        let due = self
            .last_tasks_fetch
            .is_none_or(|last| last.elapsed() >= interval);
        if due {
            self.fetch_daily_tasks()
        } else {
            Task::none()
        }
    }

    pub(super) fn fetch_daily_tasks(&mut self) -> Task<Message> {
        if !self.options.is_real(Backend::Compositor) {
            return Task::none();
        }
        let Some(token) = self.config.tasks_token.clone() else {
            self.widgets.daily_tasks_status = DailyTasksStatus::MissingToken;
            return Task::none();
        };
        self.tasks_fetch_seq += 1;
        let seq = self.tasks_fetch_seq;
        self.tasks_fetching = true;
        self.last_tasks_fetch = Some(Instant::now());
        if self.widgets.daily_tasks.is_empty() {
            self.widgets.daily_tasks_status = DailyTasksStatus::Loading;
        }
        Task::perform(
            async move {
                match tokio::task::spawn_blocking(move || tasks::fetch(&token)).await {
                    Ok(result) => result,
                    Err(error) => Err(TasksError::Failed(error.to_string())),
                }
            },
            move |result| Message::DailyTasksLoaded(seq, result),
        )
    }

    pub(super) fn reset_project_tasks_for_config(&mut self) -> Task<Message> {
        self.foundry_fetch_seq += 1;
        self.foundry_fetching = false;
        self.last_foundry_fetch = None;
        if !self.options.is_real(Backend::Compositor) && self.config.foundry_token.is_none() {
            return Task::none();
        }
        self.widgets.project_tasks.clear();
        if self.config.foundry_token.is_some() {
            self.widgets.project_tasks_status = ProjectTasksStatus::Loading;
            if self.should_poll_widgets() {
                return self.fetch_project_tasks();
            }
        } else {
            self.widgets.project_tasks_status = ProjectTasksStatus::MissingToken;
        }
        Task::none()
    }

    pub(super) fn fetch_project_tasks_if_due(&mut self, interval: Duration) -> Task<Message> {
        if self.config.foundry_token.is_none() || self.foundry_fetching {
            return Task::none();
        }
        let due = self
            .last_foundry_fetch
            .is_none_or(|last| last.elapsed() >= interval);
        if due {
            self.fetch_project_tasks()
        } else {
            Task::none()
        }
    }

    pub(super) fn fetch_project_tasks(&mut self) -> Task<Message> {
        if !self.options.is_real(Backend::Compositor) {
            return Task::none();
        }
        let Some(token) = self.config.foundry_token.clone() else {
            self.widgets.project_tasks_status = ProjectTasksStatus::MissingToken;
            return Task::none();
        };
        self.foundry_fetch_seq += 1;
        let seq = self.foundry_fetch_seq;
        self.foundry_fetching = true;
        self.last_foundry_fetch = Some(Instant::now());
        if self.widgets.project_tasks.is_empty() {
            self.widgets.project_tasks_status = ProjectTasksStatus::Loading;
        }
        Task::perform(
            async move {
                match tokio::task::spawn_blocking(move || foundry::fetch(&token)).await {
                    Ok(result) => result,
                    Err(error) => Err(FoundryError::Failed(error.to_string())),
                }
            },
            move |result| Message::ProjectTasksLoaded(seq, result),
        )
    }

    /// Whether background HTTPS polling for launcher cards should run: a
    /// launcher (overlay or `coquille-home`) must be visible, and no screen
    /// may be anchored by a fullscreen game.
    pub(super) fn should_poll_widgets(&self) -> bool {
        widgets_poll_allowed(
            &self.snapshot,
            self.launcher.is_some(),
            !self.homes.is_empty(),
        )
    }

    pub(super) fn fetch_widgets_if_due(&mut self, interval: Duration) -> Task<Message> {
        if !self.should_poll_widgets() {
            return Task::none();
        }
        Task::batch([
            self.fetch_daily_tasks_if_due(interval),
            self.fetch_project_tasks_if_due(interval),
        ])
    }
}
