//! The life of the dock: start-up data, the installed applications and
//! their icons, the configuration, and what the compositor, the system
//! services and the keyboard tell it.

use super::*;

impl Dock {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn handle_lifecycle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                self.now = Local::now();
                self.ticks += 1;
                if !self.options.is_real(Backend::Audio) {
                    self.levels = mock::levels(&self.audio, self.ticks).into_iter().collect();
                }
                // Ticks come once a minute: a little less than a minute
                // keeps the cards of the launcher fetched each minute.
                self.fetch_widgets_if_due(WIDGETS_REFRESH)
            }
            Message::Compositor(update) => self.compositor(update),
            Message::Backend(update) => self.backend(update),
            Message::StartupLoaded(data) => self.apply_startup(*data),
            Message::Installed(installed, catalog, games) => {
                self.installed_read(installed, catalog, games)
            }
            Message::IconsLoaded(icons) => {
                // Icons asked for before the theme changed again are stale.
                if icons.style() == Some(self.icon_style) {
                    self.icons = icons;
                }
                Task::none()
            }
            Message::Window(id, window::Event::Opened { size, .. }) => {
                if let Some(bar) = self.bar_mut(id) {
                    bar.size = (size.width.round() as u32, size.height.round() as u32);
                    return self.input_region(id);
                }
                if let Some(home) = self.homes.iter_mut().find(|home| home.id == id) {
                    home.surface = Some(size);
                    return Task::none();
                }
                if let Some(open) = self.launcher.as_mut().filter(|open| open.id == id) {
                    open.surface = Some(size);
                    return operation::focus(ui::launcher::search_id(None));
                }
                Task::none()
            }
            Message::Window(id, window::Event::Resized(size)) => {
                if let Some(bar) = self.bar_mut(id) {
                    bar.size = (size.width.round() as u32, size.height.round() as u32);
                    return self.input_region(id);
                }
                if let Some(home) = self.homes.iter_mut().find(|home| home.id == id) {
                    home.surface = Some(size);
                    return Task::none();
                }
                if let Some(open) = self.launcher.as_mut().filter(|open| open.id == id) {
                    open.surface = Some(size);
                }
                Task::none()
            }
            Message::Window(_, _) => Task::none(),
            Message::SurfacePressed(id, captured) => self.surface_pressed(id, captured),
            Message::OutputsSettled => {
                self.settling_outputs.clear();
                let stale = self.drop_stale_bars();
                Task::batch([stale, self.show_bars(), self.sync_homes()])
            }
            Message::Closed(id) => {
                surfaces::on_surface_closed(id);
                self.closing_popups.retain(|(closing, _)| *closing != id);
                let pending_open = if self.closing_popups.is_empty() {
                    self.pending_popup
                        .take()
                        .map(|pending| self.open_popup(pending))
                        .unwrap_or_else(Task::none)
                } else {
                    Task::none()
                };
                // A click outside the menu closes it without telling more.
                if let Some((_, bar, ..)) = self.menu.take_if(|(menu, ..)| *menu == id) {
                    if let Some(bar) = self.bar_mut(bar) {
                        bar.hover_entry = None;
                    }
                    return self.input_region(bar).chain(pending_open);
                }
                if let Some((_, bar, _)) = self.tray_menu.take_if(|(menu, ..)| *menu == id) {
                    if let Some(bar) = self.bar_mut(bar) {
                        bar.hover_tray = None;
                    }
                    return self.input_region(bar).chain(pending_open);
                }
                let launcher = self.launcher.as_ref().is_some_and(|open| open.id == id);
                if launcher && let Some(open) = self.launcher.take() {
                    self.forget_launcher_pointer(open.screen);
                }
                let popover = self
                    .popover
                    .as_ref()
                    .is_some_and(|popover| popover.id == id);
                if popover {
                    self.popover = None;
                    self.request(Request::Levels(false));
                }
                self.homes.retain(|home| home.id != id);
                if self.toasts.as_ref().is_some_and(|surface| surface.id == id) {
                    self.toasts = None;
                }
                if self.osd_surface.is_some_and(|(osd, _)| osd == id) {
                    self.osd_surface = None;
                }
                self.bars.retain(|bar| bar.id != id);
                if launcher || popover {
                    return self.sync_toasts().chain(pending_open);
                }
                pending_open
            }
            _ => Task::none(),
        }
    }

    /// Looks the icons of the applications up again, in the icon theme that
    /// goes with `icon_style`. This reads many directories: off the
    /// interface.
    pub(super) fn load_icons(&self) -> Task<Message> {
        let mut names: Vec<String> = self
            .catalog
            .apps()
            .iter()
            .filter_map(|app| app.icon.clone())
            .collect();
        let favorites = self.config.favorites.iter();
        names.extend(favorites.filter_map(|name| self.identify(name).icon));
        let style = self.icon_style;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || Icons::load(names, style))
                    .await
                    .unwrap_or_default()
            },
            Message::IconsLoaded,
        )
    }

    /// The theme or the accent changed: the icons follow.
    pub(super) fn follow_icon_style(&mut self) -> Task<Message> {
        let style = icons::style(self.snapshot.theme, &self.snapshot.accent);
        if style == self.icon_style {
            return Task::none();
        }
        self.icon_style = style;
        self.load_icons()
    }

    pub(super) fn set_installed(&mut self, catalog: Catalog, games: Vec<Game>) {
        self.catalog = catalog;
        self.games_by_id = index_games(&games);
        self.games = games;
        self.apps = launcher_apps(&self.catalog);
        self.apps_folded = launcher::fold_apps(&self.apps);
        self.identities.borrow_mut().clear();
        self.invalidate_started_games();
    }

    pub(super) fn invalidate_started_games(&self) {
        *self.started_games_cache.borrow_mut() = None;
    }

    pub(super) fn save_config(&self, change: impl Fn(&str) -> Option<String>) {
        if let Err(error) = config::update(&self.options.config, change) {
            warn!(%error, path = %self.options.config.display(), "cannot write the configuration");
        }
    }

    /// The configuration file changed (the settings screen wrote it): the
    /// bars follow what it now says of each screen.
    pub(super) fn reload_config(&mut self) -> Task<Message> {
        self.apply_config(true)
    }

    pub(super) fn apply_config(&mut self, refresh_tokens: bool) -> Task<Message> {
        let mut config = read_config(&self.options.config, &self.catalog, &self.games);
        let real_compositor = self.options.is_real(Backend::Compositor);
        let legacy = coquille_ui::secrets::Tokens {
            tasks: config.tasks_token.take(),
            foundry: config.foundry_token.take(),
        };
        // Keep the tokens already loaded from the keyring until the async
        // refresh returns so unrelated edits never flicker cards to MissingToken.
        config.tasks_token = self.config.tasks_token.clone();
        config.foundry_token = self.config.foundry_token.clone();
        let token_task = (refresh_tokens && real_compositor).then(|| self.load_tokens(legacy));
        if config == self.config {
            return token_task.unwrap_or_else(Task::none);
        }
        info!("configuration read again");
        ui::style::set_font(config.font);
        self.config = config;
        let mut tasks = vec![self.close_menu()];
        tasks.push(self.drop_stale_bars());
        tasks.push(self.show_bars());
        self.rebuild_entries();
        tasks.push(self.fit_bars());
        tasks.push(self.sync_toasts());
        if let Some(task) = token_task {
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    /// Something was installed or removed: the applications and the games
    /// are read again, off the interface.
    pub(super) fn read_installed(&mut self, installed: u64) -> Task<Message> {
        if !self.startup_loaded {
            self.pending_installed = Some(installed);
            return Task::none();
        }
        if installed == self.installed {
            return Task::none();
        }
        self.installed = installed;
        Task::perform(
            tokio::task::spawn_blocking(|| {
                // New applications may bring the icons looked for in vain.
                coquille_apps::forget_icons();
                (Catalog::load(), steam::load())
            }),
            move |read| match read {
                Ok((catalog, games)) => Message::Installed(installed, catalog, games),
                Err(_) => Message::Installed(installed, Catalog::default(), Vec::new()),
            },
        )
    }

    /// Applies the initial asynchronous load of desktop entries, Steam library,
    /// playtimes, notes, and saved volumes.
    pub(super) fn apply_startup(&mut self, data: StartupData) -> Task<Message> {
        self.startup_loaded = true;
        self.installed = data.installed;
        self.playtimes = data.playtimes;
        self.widgets.game_notes.merge_missing(data.game_notes);
        self.set_installed(data.catalog, data.games);
        let restored: Vec<_> = self
            .audio
            .streams
            .iter()
            .filter_map(|stream| {
                let key = self.identify(&stream.app).key;
                (!self.volumes.contains(&key))
                    .then(|| data.volumes.restore(&key, stream))
                    .flatten()
                    .map(|saved| (stream.id, saved))
            })
            .collect();
        self.volumes.merge_missing(data.volumes);
        for (id, saved) in restored {
            self.request(Request::StreamVolume(vec![id], saved.volume));
            self.request(Request::StreamMute(vec![id], saved.muted));
        }
        info!(
            applications = self.catalog.apps().len(),
            games = self.games.len(),
            "startup catalog and Steam library loaded"
        );
        self.clamp_launcher_pages();
        // Re-deduplicate favorites against the full catalog/Steam library without
        // hitting the keyring a second time.
        let mut tasks = vec![self.apply_config(false)];
        self.rebuild_entries();
        tasks.push(self.fit_bars());
        tasks.push(self.load_icons());
        if let Some(pending) = self.pending_installed.take() {
            tasks.push(self.read_installed(pending));
        }
        Task::batch(tasks)
    }

    /// The applications and the games, as they are now: the launchers list
    /// them, the bars name and draw them so.
    pub(super) fn installed_read(
        &mut self,
        installed: u64,
        catalog: Catalog,
        games: Vec<Game>,
    ) -> Task<Message> {
        // Read for something older than what is now installed: the newer
        // reading follows. Empty, the reading failed: the lists stay.
        if installed != self.installed || catalog.apps().is_empty() {
            return Task::none();
        }
        let before = (self.catalog.apps().len(), self.games.len());
        self.set_installed(catalog, games);
        info!(
            applications = self.catalog.apps().len(),
            games = self.games.len(),
            ?before,
            "installed applications read again"
        );
        // The grids lost or gained pages: none shows past its last one.
        self.clamp_launcher_pages();
        // The favorites are told apart by application: read them again.
        let mut tasks = vec![self.apply_config(false)];
        self.rebuild_entries();
        tasks.push(self.load_icons());
        Task::batch(tasks)
    }

    pub(super) fn compositor(&mut self, update: compositor::Update) -> Task<Message> {
        match update {
            compositor::Update::Connected(link) => {
                self.link = Some(link);
                // A new compositor knows none of it.
                self.glass_told.clear();
                Task::none()
            }
            compositor::Update::Disconnected => {
                self.link = None;
                Task::none()
            }
            compositor::Update::Event(Event::ToggleLauncher { screen }) => {
                self.toggle_launcher(screen, false)
            }
            compositor::Update::Event(Event::DismissPanels) => self.dismiss_overlays(),
            compositor::Update::Event(Event::ConfigChanged) => self.reload_config(),
            compositor::Update::Event(Event::Brightness { up }) => {
                let Some(level) = self.brightness else {
                    return Task::none();
                };
                let level = services::brightness_step(level, up);
                self.request(Request::Brightness(level));
                self.show_osd(Reading::Brightness { level })
            }
            compositor::Update::Event(Event::Media { key }) => self.media_key(key),
            compositor::Update::Event(Event::SessionError { reason }) => {
                self.update(Message::SessionRefused(reason))
            }
            compositor::Update::Event(Event::State(snapshot)) => {
                let locked = snapshot.lock == coquille_ipc::LockStatus::Confirmed
                    && self.snapshot.lock != snapshot.lock;
                let close_for_lock = if locked {
                    self.dismiss_overlays()
                } else {
                    Task::none()
                };
                let could_poll = self.should_poll_widgets();
                let prev_focused = self
                    .snapshot
                    .windows
                    .iter()
                    .find(|w| w.active && !w.minimized)
                    .map(|w| w.id);
                // An output plugged back in reaches the dock over IPC before
                // layer-shell learns its name: wait before opening on it.
                let settle = if self.snapshot.screens.is_empty() {
                    Task::none()
                } else {
                    let fresh: Vec<String> = snapshot
                        .screens
                        .iter()
                        .filter(|new| !self.snapshot.screens.iter().any(|old| old.name == new.name))
                        .map(|new| new.name.clone())
                        .filter(|name| !self.settling_outputs.contains(name))
                        .collect();
                    if fresh.is_empty() {
                        Task::none()
                    } else {
                        self.settling_outputs.extend(fresh);
                        Task::perform(tokio::time::sleep(Duration::from_millis(500)), |()| {
                            Message::OutputsSettled
                        })
                    }
                };
                self.snapshot = snapshot;
                // Mark notifications read when an app's window gains focus.
                if let Some(focused) = self
                    .snapshot
                    .windows
                    .iter()
                    .find(|w| w.active && !w.minimized)
                    && Some(focused.id) != prev_focused
                {
                    let names = self.identify(&focused.app).names;
                    self.notify.mark_app_read(&names);
                }
                // The screens are known: each gets its bar.
                let stale = self.drop_stale_bars();
                let show = Task::batch([stale, self.show_bars(), self.sync_homes(), settle]);
                self.rebuild_entries();
                // A game took the screen of the launcher: the launcher goes.
                let screen = self.launcher.as_ref().map(|open| open.screen);
                let held = screen.and_then(|role| self.screen(role));
                let elsewhere = !self.every_screen_held();
                let close = if held.is_some_and(|screen| screen.anchored) && elsewhere {
                    self.update(Message::CloseLauncher)
                } else {
                    Task::none()
                };
                let pop_held = self
                    .popover
                    .as_ref()
                    .and_then(|p| self.screen(p.screen))
                    .is_some_and(|s| s.anchored);
                let close_pop = if pop_held && elsewhere {
                    self.close_popover()
                } else {
                    Task::none()
                };
                let icons = self.follow_icon_style();
                let toasts = self.sync_toasts();
                let widgets = if !could_poll && self.should_poll_widgets() {
                    self.fetch_widgets_if_due(WIDGETS_REFRESH)
                } else {
                    Task::none()
                };
                Task::batch([
                    close,
                    close_pop,
                    show,
                    icons,
                    toasts,
                    widgets,
                    close_for_lock,
                ])
            }
        }
    }

    pub(super) fn backend(&mut self, update: backend::Update) -> Task<Message> {
        match update {
            backend::Update::Link(backend, link) => {
                self.links.insert(backend, link);
            }
            backend::Update::Audio(mut audio) => {
                // An application that starts playing gets back the volume
                // it had last time.
                let known: Vec<u32> = self.audio.streams.iter().map(|stream| stream.id).collect();
                let mut restored = Vec::new();
                for stream in audio
                    .streams
                    .iter()
                    .filter(|stream| !known.contains(&stream.id))
                {
                    let key = self.identify(&stream.app).key;
                    if let Some(saved) = self.volumes.restore(&key, stream) {
                        restored.push((stream.id, saved));
                    }
                }
                // While a volume slider is being dragged (or just released), keep
                // the optimistic values so snapshots already in flight cannot snap
                // the handle backwards.
                if self
                    .audio_changed_at
                    .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
                {
                    audio.volume = self.audio.volume;
                    audio.muted = self.audio.muted;
                    for stream in &mut audio.streams {
                        if let Some(prev) =
                            self.audio.streams.iter().find(|prev| prev.id == stream.id)
                        {
                            stream.volume = prev.volume;
                        }
                    }
                }
                self.audio = audio;
                for (id, saved) in restored {
                    self.request(Request::StreamVolume(vec![id], saved.volume));
                    self.request(Request::StreamMute(vec![id], saved.muted));
                }
            }
            backend::Update::Levels(levels) => self.levels = levels.into_iter().collect(),
            backend::Update::Network(switch) => self.network = switch,
            backend::Update::Bluetooth(switch) => self.bluetooth = switch,
            backend::Update::Brightness(level) => self.brightness = level,
            backend::Update::Battery(now) => {
                let before = std::mem::replace(&mut self.battery, now);
                if let Some(alert) = now.and_then(|now| battery::alert(before, now)) {
                    return self.warn_battery(alert);
                }
            }
            backend::Update::Syncthing(syncthing) => self.syncthing = syncthing,
            backend::Update::Gdrive(gdrive) => self.gdrive = gdrive,
            backend::Update::Installed(installed) => return self.read_installed(installed),
            backend::Update::Tray(items) => self.tray = items,
            backend::Update::Notify(notice) => {
                self.notify.user_dnd = self.do_not_disturb;
                let bars = self.notify_bars();
                let anchored = self.anchored_roles();
                self.notify.ingest(notice, &bars, &anchored);
                return self.sync_toasts();
            }
            backend::Update::NotifyClosed { id, reason } => {
                if self.notify.close(id) {
                    self.request(Request::NotifyClose { id, reason });
                }
                return self.sync_toasts();
            }
        }
        Task::none()
    }

    pub(super) fn key(&mut self, event: keyboard::Event) -> Task<Message> {
        use keyboard::key::Named;
        let keyboard::Event::KeyPressed { key, .. } = event else {
            return Task::none();
        };
        let keyboard::Key::Named(named) = key else {
            return Task::none();
        };
        if named == Named::Escape {
            if self.editing_game.is_some() {
                return self.update(Message::GameNoteCancel);
            }
            if let Some(popover) = &self.popover {
                if popover.confirm.is_some() {
                    return self.update(Message::Confirm(false));
                }
                return self.update(Message::ClosePopover);
            }
        }
        if self.launcher.is_none() {
            return Task::none();
        }
        match named {
            Named::Escape => self.update(Message::CloseLauncher),
            Named::PageDown => self.update(Message::TurnPage(None, true)),
            Named::PageUp => self.update(Message::TurnPage(None, false)),
            _ => Task::none(),
        }
    }

    /// Closes any open popover (`coquille-controls`) and overlay launcher
    /// (`coquille-launcher`).
    pub(super) fn dismiss_overlays(&mut self) -> Task<Message> {
        let close_pop = self.close_popover();
        close_pop.chain(self.update(Message::CloseLauncher))
    }

    /// Handles a mouse press on one of the dock's own surfaces (`captured` is
    /// `true` when a widget inside that surface already handled the press).
    pub(super) fn surface_pressed(&mut self, id: window::Id, captured: bool) -> Task<Message> {
        if self.menu.as_ref().is_some_and(|(menu, ..)| *menu == id)
            || self
                .tray_menu
                .as_ref()
                .is_some_and(|(menu, ..)| *menu == id)
        {
            return Task::none();
        }
        if self.popover.as_ref().is_some_and(|p| p.id == id)
            || self.launcher.as_ref().is_some_and(|l| l.id == id)
        {
            return if captured {
                Task::none()
            } else {
                self.close_menu().chain(self.close_tray_menu())
            };
        }
        if self.homes.iter().any(|home| home.id == id) {
            let overlays = self.dismiss_overlays();
            return if captured {
                overlays
            } else {
                overlays
                    .chain(self.close_menu())
                    .chain(self.close_tray_menu())
            };
        }
        if self.bar(id).is_some() && !captured {
            return self
                .dismiss_overlays()
                .chain(self.close_menu())
                .chain(self.close_tray_menu());
        }
        Task::none()
    }
}
