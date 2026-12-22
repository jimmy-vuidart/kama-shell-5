//! The side bars: showing and fitting them, their entries and tray, the
//! menus they open and the favorites.

use super::*;

impl Dock {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn handle_bars(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::EntryHover(id, index) => {
                let Some(bar) = self.bar_mut(id) else {
                    return Task::none();
                };
                bar.hover_entry = index;
                let pinned = bar.pinned();
                if let (Some(drag), Some(to)) = (self.drag.as_mut(), index)
                    && to < pinned
                    && to != drag.at
                {
                    bar::reorder(&mut self.config.favorites, drag.at, to);
                    drag.at = to;
                    drag.moved = true;
                    self.rebuild_entries();
                }
                Task::none()
            }
            Message::EntryPress(id, index) => {
                let entry = self.bar(id).and_then(|bar| bar.entries.get(index));
                let pinned = entry.is_some_and(|entry| entry.pinned);
                self.drag = pinned.then_some(Drag {
                    at: index,
                    moved: false,
                });
                self.close_menu().chain(self.close_tray_menu())
            }
            Message::EntryRelease(id, index) => {
                if let Some(Drag { moved: true, .. }) = self.drag.take() {
                    self.save_favorites();
                    return self.dismiss_overlays();
                }
                let Some((screen, entry)) = self.bar(id).and_then(|bar| {
                    bar.entries
                        .get(index)
                        .map(|entry| (bar.screen, entry.clone()))
                }) else {
                    return Task::none();
                };
                let launcher_visible = self.launcher_visible_on(screen);
                self.notify.mark_app_read(&entry.identity.names);
                let close_pop = self.close_popover();
                match bar::left_click(&entry, screen, launcher_visible) {
                    Click::Launch => {
                        self.send(Command::OpenOn {
                            apps: entry.identity.names.clone(),
                            screen,
                        });
                        match &entry.identity.command {
                            Some(command) => spawn(command),
                            None => warn!(name = entry.identity.name, "no command to start this"),
                        }
                    }
                    Click::Activate(window) => self.send(Command::Activate { window }),
                    Click::Teleport(window) => self.send(Command::MoveToScreen { window, screen }),
                    Click::ToggleLauncher => {
                        return close_pop.chain(self.toggle_launcher(Some(screen), true));
                    }
                }
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::EntryMiddle(id, index) => {
                let entry = self.bar(id).and_then(|bar| bar.entries.get(index)).cloned();
                if let Some(window) = entry.and_then(|entry| entry.windows.first().cloned()) {
                    self.send(Command::Close { window: window.id });
                }
                self.dismiss_overlays()
            }
            Message::EntryMenu(id, index) => {
                let Some(bar) = self.bar(id) else {
                    return Task::none();
                };
                let Some(entry) = bar.entries.get(index) else {
                    return Task::none();
                };
                let menu = bar::menu(entry, &self.present_screens());
                let size = (ui::menu::WIDTH, ui::menu::height(&menu));
                let rect =
                    self.metrics()
                        .entry_menu_rect(bar.side, bar.size.0, index, bar.pinned());
                let (parent, anchor) = self.menu_parent(id, rect);
                let spec = PopupSpec {
                    parent,
                    size,
                    anchor_rect: anchor,
                    side: Some(bar.side),
                };
                let key = entry.identity.key.clone();
                // Keep the launcher open only when it covers this bar (the menu
                // hangs from it); close any popover or launcher on another screen.
                let close_pop = self.close_popover();
                let close_other_launcher = if self.covered(id) {
                    Task::none()
                } else {
                    self.update(Message::CloseLauncher)
                };
                let close = self.close_menu().chain(self.close_tray_menu());
                let open = self.open_popup(PendingPopup::Entry {
                    spec,
                    bar_id: id,
                    key,
                });
                self.drag = None;
                close_pop
                    .chain(close_other_launcher)
                    .chain(close)
                    .chain(open)
            }
            Message::TrayHover(id, hover) => {
                let Some(bar) = self.bar_mut(id) else {
                    return Task::none();
                };
                bar.hover_tray = hover;
                Task::none()
            }
            Message::TrayClick(address) => {
                let (x, y) = self.tray_pointed(&address);
                self.request(backend::Request::TrayActivate { address, x, y });
                self.dismiss_overlays()
            }
            Message::TrayMiddle(address) => {
                let (x, y) = self.tray_pointed(&address);
                self.request(backend::Request::TraySecondary { address, x, y });
                self.dismiss_overlays()
            }
            Message::TrayMenu(id, index) => {
                let Some(bar) = self.bar(id) else {
                    return Task::none();
                };
                let Some(item) = self.tray.get(index) else {
                    return Task::none();
                };
                // No menu to show: the item draws its own (Wine and other
                // X11 tray icons do).
                if item.menu.is_none() || item.menu_path.is_none() {
                    let address = item.address.clone();
                    let (x, y) = self.tray_point(id, index);
                    self.request(backend::Request::TrayContextMenu { address, x, y });
                    // The item's own menu opens under the launcher.
                    let dismiss = self.dismiss_overlays();
                    return self
                        .close_tray_menu()
                        .chain(self.close_menu())
                        .chain(dismiss);
                }
                let height = ui::tray_menu::height(item);
                let size = (ui::tray_menu::WIDTH, height);
                let rect = self.metrics().tray_menu_rect(
                    bar.side,
                    bar.size.0,
                    bar.size.1.max(1080),
                    self.tray.len(),
                    index,
                    self.snapshot.layout_label().is_some(),
                    self.battery.is_some(),
                );
                let (parent, anchor) = self.menu_parent(id, rect);
                let spec = PopupSpec {
                    parent,
                    size,
                    anchor_rect: anchor,
                    side: Some(bar.side),
                };
                let address = item.address.clone();
                let close_pop = self.close_popover();
                let close_other_launcher = if self.covered(id) {
                    Task::none()
                } else {
                    self.update(Message::CloseLauncher)
                };
                let close = self.close_tray_menu().chain(self.close_menu());
                let open = self.open_popup(PendingPopup::Tray {
                    spec,
                    bar_id: id,
                    address,
                });
                close_pop
                    .chain(close_other_launcher)
                    .chain(close)
                    .chain(open)
            }
            Message::TrayMenuItemClick {
                address,
                menu_path,
                id,
            } => {
                self.request(backend::Request::TrayMenuItem {
                    address,
                    menu_path,
                    id,
                });
                self.close_tray_menu()
            }
            Message::Launcher(asked) => self.toggle_launcher(asked, true),
            Message::Menu(action) => {
                let Some((_, parent, key, cached)) = self.menu.clone() else {
                    return Task::none();
                };
                let Some(entry) = cached.or_else(|| self.entry_for_menu(parent, &key)) else {
                    return self.close_menu();
                };
                // What starts or shows an application leaves the launcher.
                let leaves = matches!(
                    action,
                    MenuAction::OpenOn(_) | MenuAction::Run { .. } | MenuAction::NewWindow
                );
                match action {
                    // An open application comes to that screen; a closed
                    // one starts there.
                    MenuAction::OpenOn(screen) => match entry.windows.first() {
                        Some(window) => self.send(Command::MoveToScreen {
                            window: window.id,
                            screen,
                        }),
                        None => {
                            self.send(Command::OpenOn {
                                apps: entry.identity.names.clone(),
                                screen,
                            });
                            if let Some(command) = &entry.identity.command {
                                spawn(command);
                            }
                        }
                    },
                    MenuAction::Run { command, .. } => spawn(&command),
                    MenuAction::NewWindow => {
                        if let Some(command) = &entry.identity.command {
                            spawn(command);
                        }
                    }
                    MenuAction::Pin => {
                        bar::pin(&mut self.config.favorites, &entry);
                        self.save_favorites();
                    }
                    MenuAction::Unpin => {
                        let (catalog, games) = (&self.catalog, &self.games);
                        let identify = |name: &str| identify(catalog, games, name);
                        bar::unpin(&mut self.config.favorites, &entry, &identify);
                        self.save_favorites();
                    }
                    MenuAction::Close(window) => self.send(Command::Close { window }),
                }
                self.rebuild_entries();
                let leave = if leaves {
                    self.update(Message::CloseLauncher)
                } else {
                    Task::none()
                };
                Task::batch([self.close_menu(), leave])
            }
            _ => Task::none(),
        }
    }

    /// Finds an entry for a context menu: on the bar it opened from, else
    /// made up for an application of the grid of a launcher.
    pub(super) fn entry_for_menu(&self, parent: window::Id, key: &str) -> Option<Entry> {
        if let Some(bar) = self.bar(parent)
            && let Some(entry) = bar.entries.iter().find(|entry| entry.identity.key == key)
        {
            return Some(entry.clone());
        }
        let identity = self.identify(key);
        let windows: Vec<_> = self
            .snapshot
            .windows
            .iter()
            .filter(|window| self.identify(&window.app).key == identity.key)
            .cloned()
            .collect();
        let pinned = self
            .config
            .favorites
            .iter()
            .any(|fav| self.identify(fav).key == identity.key);
        Some(Entry {
            identity,
            pinned,
            windows,
        })
    }

    /// Whether the launcher is open on the screen of bar `id`.
    pub(super) fn covered(&self, id: window::Id) -> bool {
        let screen = self.bar(id).map(|bar| bar.screen);
        self.launcher
            .as_ref()
            .is_some_and(|launcher| Some(launcher.screen) == screen)
    }

    /// What a menu of bar `id` hangs from, and next to what: `rect` is in
    /// the surface of the bar. While the launcher covers the bar, the menu
    /// hangs from the launcher, at the same place on the screen.
    pub(super) fn menu_parent(
        &self,
        id: window::Id,
        rect: (i32, i32, i32, i32),
    ) -> (window::Id, (i32, i32, i32, i32)) {
        let launcher = self.launcher.as_ref().filter(|_| self.covered(id));
        let screen = self.launcher_screen_size();
        let (Some(launcher), Some(bar), Some(screen)) = (launcher, self.bar(id), screen) else {
            return (id, rect);
        };
        let (left, top) = crate::model::tray::surface_origin(
            bar.side,
            (screen.width as i32, screen.height as i32),
            (bar.size.0 as i32, bar.size.1 as i32),
        );
        let (x, y, width, height) = rect;
        (launcher.id, (left + x, top + y, width, height))
    }

    /// Where tray item `index` of bar `id` is on the whole desktop, as X11
    /// counts (in real pixels): where a program that draws its own menu
    /// (Wine) opens it.
    pub(super) fn tray_point(&self, id: window::Id, index: usize) -> (i32, i32) {
        let Some(bar) = self.bar(id) else {
            return (0, 0);
        };
        let Some(screen) = self.screen(bar.screen) else {
            return (0, 0);
        };
        let (x, y, width, height) = self.metrics().tray_menu_rect(
            bar.side,
            bar.size.0,
            bar.size.1.max(1080),
            self.tray.len(),
            index,
            self.snapshot.layout_label().is_some(),
            self.battery.is_some(),
        );
        let surface = (bar.size.0 as i32, bar.size.1 as i32);
        let (left, top) =
            crate::model::tray::surface_origin(bar.side, (screen.width, screen.height), surface);
        let x11 =
            |logical: i32| (f64::from(logical) * self.snapshot.x11_scale.get()).round() as i32;
        (
            x11(screen.x + left + x + width / 2),
            x11(screen.y + top + y + height / 2),
        )
    }

    /// Where the tray item at `address` was clicked: on the bar the pointer
    /// is over, else on the bar its menu came from.
    pub(super) fn tray_pointed(&self, address: &str) -> (i32, i32) {
        let Some(index) = self.tray.iter().position(|item| item.address == address) else {
            return (0, 0);
        };
        let hovered = self
            .bars
            .iter()
            .find(|bar| bar.hover_tray == Some(index))
            .map(|bar| bar.id);
        let from_menu = self.tray_menu.as_ref().map(|(_, bar, _)| *bar);
        hovered
            .or(from_menu)
            .map_or((0, 0), |id| self.tray_point(id, index))
    }

    /// Opens the side bar of each screen, once the dock knows which output
    /// that screen is.
    pub(super) fn show_bars(&mut self) -> Task<Message> {
        let simulated = !self.options.is_real(Backend::Compositor);
        let metrics = self.metrics();
        let mut tasks = Vec::new();
        for (index, (screen, side)) in self.docks().into_iter().enumerate() {
            if self.bar_on(screen).is_some() {
                continue;
            }
            // `--output` names the screen of the first bar; a made-up world
            // has no real output to put the others on.
            let named = self.options.output.clone().filter(|_| index == 0);
            let (output, output_name) = match (named, simulated) {
                (Some(name), _) => (OutputTarget::OutputName(name.clone()), Some(name)),
                (None, true) if index == 0 => (OutputTarget::Active, None),
                (None, true) => continue,
                (None, false) => match self.screen(screen) {
                    Some(known) => (
                        OutputTarget::OutputName(known.name.clone()),
                        Some(known.name.clone()),
                    ),
                    // Not known yet: the state of the compositor will tell.
                    None => continue,
                },
            };
            let height = self.screen(screen).map_or(1080, |s| s.height.max(1) as u32);
            let (id, task) = surfaces::open_surface(
                SurfaceSpec {
                    role: SurfaceRole::SideBar {
                        side,
                        width: metrics.surface_width,
                        exclusive: metrics.exclusive_zone,
                    },
                    output,
                    namespace: BAR_NAMESPACE.to_owned(),
                },
                self.snapshot.theme.is_dark(),
            );
            self.bars.push(BarState {
                id,
                screen,
                output_name,
                side,
                entries: self.entries(),
                size: (metrics.surface_width, height),
                hover_entry: None,
                hover_tray: None,
            });
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    /// Gives each bar the width of the icon size of the configuration, the
    /// edge it keeps, and limits what takes the pointer to what shows.
    pub(super) fn fit_bars(&mut self) -> Task<Message> {
        let metrics = self.metrics();
        let mut tasks = Vec::new();
        for index in 0..self.bars.len() {
            let id = self.bars[index].id;
            let resize = if self.bars[index].size.0 != metrics.surface_width {
                self.bars[index].size.0 = metrics.surface_width;
                surfaces::resize_surface(id, (metrics.surface_width, 0))
            } else {
                Task::none()
            };
            let exclusive = surfaces::set_exclusive_zone(id, metrics.exclusive_zone);
            tasks.push(resize.chain(exclusive).chain(self.input_region(id)));
        }
        Task::batch(tasks)
    }

    /// A bar takes the pointer where it shows only: the windows beside it
    /// stay clickable, and its tooltips let the clicks through.
    pub(super) fn input_region(&self, id: window::Id) -> Task<Message> {
        let Some(bar) = self.bar(id) else {
            return Task::none();
        };
        let rect = self
            .metrics()
            .input_region(bar.side, bar.size.0, bar.size.1.max(1080));
        surfaces::set_input_region(id, rect)
    }

    /// A bar whose screen is gone, or which changed sides, goes; `show_bars`
    /// opens the ones that are missing.
    pub(super) fn drop_stale_bars(&mut self) -> Task<Message> {
        let simulated = !self.options.is_real(Backend::Compositor);
        let docks = self.docks();
        let (kept, gone): (Vec<BarState>, Vec<BarState>) =
            std::mem::take(&mut self.bars).into_iter().partition(|bar| {
                let same_output = simulated
                    || self.options.output.is_some()
                    || self
                        .screen(bar.screen)
                        .is_some_and(|s| bar.output_name.as_deref() == Some(s.name.as_str()));
                docks.contains(&(bar.screen, bar.side)) && same_output
            });
        self.bars = kept;
        if gone.is_empty() {
            return Task::none();
        }
        self.drag = None;
        let mut tasks = Vec::new();
        // The launcher goes with the bar of its screen.
        let orphan = |launcher: &Launcher| gone.iter().any(|bar| bar.screen == launcher.screen);
        if self.launcher.as_ref().is_some_and(orphan) {
            tasks.push(self.update(Message::CloseLauncher));
        }
        tasks.extend(gone.iter().map(|bar| window::close(bar.id)));
        Task::batch(tasks)
    }

    pub(super) fn save_favorites(&self) {
        let favorites = self.config.favorites.clone();
        self.save_config(move |text| config::with_favorites(text, &favorites));
    }

    pub(super) fn track_closing_popup(&mut self, id: window::Id) -> Task<Message> {
        self.closing_popups.push((id, Instant::now()));
        let timeout = Task::perform(tokio::time::sleep(Duration::from_millis(500)), move |()| {
            Message::PopupCloseTimeout(id)
        });
        Task::batch([window::close(id), timeout])
    }

    pub(super) fn close_menu(&mut self) -> Task<Message> {
        self.pending_popup = None;
        match self.menu.take() {
            Some((id, ..)) => self.track_closing_popup(id),
            None => Task::none(),
        }
    }

    pub(super) fn close_tray_menu(&mut self) -> Task<Message> {
        self.pending_popup = None;
        match self.tray_menu.take() {
            Some((id, ..)) => self.track_closing_popup(id),
            None => Task::none(),
        }
    }

    /// Opens a popup only once no previous popup is still tearing down, so the
    /// compositor never receives a second `xdg_popup.grab` while the first is alive.
    pub(super) fn open_popup(&mut self, pending: PendingPopup) -> Task<Message> {
        self.closing_popups
            .retain(|(_, since)| since.elapsed() < Duration::from_millis(500));
        if !self.closing_popups.is_empty() {
            self.pending_popup = Some(pending);
            return Task::none();
        }
        let dark = self.snapshot.theme.is_dark();
        match pending {
            PendingPopup::Entry { spec, bar_id, key } => {
                let (popup, open) = surfaces::open_popup(spec, dark);
                self.menu = Some((popup, bar_id, key, None));
                open
            }
            PendingPopup::Tray {
                spec,
                bar_id,
                address,
            } => {
                let (popup, open) = surfaces::open_popup(spec, dark);
                self.tray_menu = Some((popup, bar_id, address));
                open
            }
            PendingPopup::App {
                spec,
                surface_id,
                key,
                entry,
            } => {
                let (popup, open) = surfaces::open_popup(spec, dark);
                self.menu = Some((popup, surface_id, key, Some(*entry)));
                open
            }
        }
    }
}
