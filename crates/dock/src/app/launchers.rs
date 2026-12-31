//! The launcher and the home pages: opening and closing them, search,
//! pages, and starting applications and games.

use super::*;

impl Dock {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn handle_launchers(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Query(target, query) => {
                if let Some((text, page)) = self.search_of(target) {
                    *text = query;
                    *page = 0;
                }
                Task::none()
            }
            Message::Page(target, page) => {
                let Some((screen, query, _, surface)) = self.grid_of(target) else {
                    return Task::none();
                };
                let page = self.clamped_page(screen, &query, page, surface);
                if let Some((_, shown)) = self.search_of(target) {
                    *shown = page;
                }
                Task::none()
            }
            Message::CardPage(card, page) => {
                match card {
                    crate::ui::cards::CardKind::Games => self.games_page = page,
                    crate::ui::cards::CardKind::Calendar => self.calendar_page = page,
                }
                self.editing_game = None;
                Task::none()
            }
            Message::TurnPage(target, forward) => {
                let Some((screen, query, current, surface)) = self.grid_of(target) else {
                    return Task::none();
                };
                let count = self.filtered_apps(&query).len();
                let size = self.page_size_on(screen, surface);
                let next = launcher::turn_page(current, count, size, forward);
                if let Some((_, shown)) = self.search_of(target) {
                    *shown = next;
                }
                Task::none()
            }
            Message::ScrollPages(target, scroll) => match self.wheel.turn(scroll) {
                Some(forward) => self.update(Message::TurnPage(target, forward)),
                None => Task::none(),
            },
            Message::Submit(target) => {
                let Some((screen, query, ..)) = self.grid_of(target) else {
                    return Task::none();
                };
                let found = self.filtered_apps(&query);
                let Some(app_id) = found.first().map(|app| app.id.clone()) else {
                    return Task::none();
                };
                // The search is emptied once the application is started.
                if let Some((text, page)) = self.search_of(target) {
                    text.clear();
                    *page = 0;
                }
                self.update(Message::LaunchApp(screen, app_id))
            }
            Message::LaunchApp(screen, key) => {
                let identity = self.identify(&key);
                self.notify.mark_app_read(&identity.names);
                let existing = self.snapshot.windows.iter().find(|window| {
                    identity
                        .names
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&window.app))
                });
                if let Some(window) = existing {
                    if window.screen == screen {
                        self.send(Command::Activate { window: window.id });
                    } else {
                        self.send(Command::MoveToScreen {
                            window: window.id,
                            screen,
                        });
                    }
                } else {
                    self.send(Command::OpenOn {
                        apps: identity.names.clone(),
                        screen,
                    });
                    match &identity.command {
                        Some(command) => spawn(command),
                        None => warn!(name = identity.name, "no command known to start this"),
                    }
                }
                let close_pop = self.close_popover();
                close_pop.chain(self.update(Message::CloseLauncher))
            }
            Message::AppMenu(surface_id, _screen, key) => {
                let Some(entry) = self.entry_for_menu(surface_id, &key) else {
                    return Task::none();
                };
                let menu = bar::menu(&entry, &self.present_screens());
                let size = (ui::menu::WIDTH, ui::menu::height(&menu));
                let anchor = (200, 320, 1, 1);
                let spec = PopupSpec {
                    parent: surface_id,
                    size,
                    anchor_rect: anchor,
                    side: None,
                };
                let close = self.close_menu().chain(self.close_tray_menu());
                let entry_key = entry.identity.key.clone();
                let open = self.open_popup(PendingPopup::App {
                    spec,
                    surface_id,
                    key: entry_key,
                    entry: Box::new(entry),
                });
                close.chain(open)
            }
            Message::PopupCloseTimeout(id) => {
                let before = self.closing_popups.len();
                self.closing_popups.retain(|(closing, _)| *closing != id);
                if self.closing_popups.len() != before {
                    debug!(?id, "popup close timed out; releasing pending popup queue");
                }
                if self.closing_popups.is_empty() {
                    self.pending_popup
                        .take()
                        .map(|pending| self.open_popup(pending))
                        .unwrap_or_else(Task::none)
                } else {
                    Task::none()
                }
            }
            _ => Task::none(),
        }
    }

    /// The launcher of `screen` is gone without the pointer leaving the bar
    /// beside it: that bar shows no icon under the pointer any more.
    pub(super) fn forget_launcher_pointer(&mut self, screen: OutputRole) {
        if let Some(bar) = self.bars.iter_mut().find(|bar| bar.screen == screen) {
            bar.hover_entry = None;
            bar.hover_tray = None;
        }
        if let Some(drag) = self.drag.take()
            && drag.moved
        {
            self.save_favorites();
        }
    }

    /// Keeps the launcher always there (`Layer::Bottom`) on every screen
    /// that no window covers (or whose windows are all minimized). A screen
    /// covered by a window, or held by a game, has none: a full-screen wgpu
    /// surface nobody sees costs its swapchain in video memory.
    pub(super) fn sync_homes(&mut self) -> Task<Message> {
        let simulated = !self.options.is_real(Backend::Compositor);
        let wanted: Vec<(OutputRole, Option<String>, OutputTarget)> = if simulated {
            // In `--mock`, a single active output exists.
            let screen = self.bars.first().map_or(OutputRole::Left, |bar| bar.screen);
            let output = self
                .options
                .output
                .clone()
                .map_or(OutputTarget::Active, OutputTarget::OutputName);
            vec![(screen, self.options.output.clone(), output)]
                .into_iter()
                .filter(|(role, ..)| launcher::shows_home(&self.snapshot, *role))
                .collect()
        } else {
            self.snapshot
                .screens
                .iter()
                .filter(|screen| !self.settling_outputs.contains(&screen.name))
                .filter(|screen| launcher::shows_home(&self.snapshot, screen.role))
                .map(|screen| {
                    (
                        screen.role,
                        Some(screen.name.clone()),
                        OutputTarget::OutputName(screen.name.clone()),
                    )
                })
                .collect()
        };
        let (kept, gone): (Vec<Home>, Vec<Home>) = std::mem::take(&mut self.homes)
            .into_iter()
            .partition(|home| {
                wanted
                    .iter()
                    .any(|(role, name, _)| *role == home.screen && *name == home.output_name)
            });
        self.homes = kept;
        let mut tasks: Vec<Task<Message>> = gone
            .into_iter()
            .map(|home| window::close(home.id))
            .collect();
        for (role, output_name, output) in wanted {
            if self
                .homes
                .iter()
                .any(|home| home.screen == role && home.output_name == output_name)
            {
                continue;
            }
            let (id, task) = surfaces::open_surface(
                SurfaceSpec {
                    role: SurfaceRole::Home,
                    output,
                    namespace: HOME_NAMESPACE.to_owned(),
                },
                self.snapshot.theme.is_dark(),
            );
            self.homes.push(Home {
                id,
                screen: role,
                output_name,
                query: String::new(),
                page: 0,
                surface: None,
            });
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    /// How many applications a page of the grid of a launcher holds.
    pub(super) fn page_size_on(&self, screen: OutputRole, surface: Option<Size>) -> usize {
        let fallback = self.snapshot.screens.iter().find(|s| s.role == screen);
        let width = surface
            .map(|size| size.width)
            .or_else(|| fallback.map(|s| s.width as f32))
            .unwrap_or(1920.0);
        let height = surface
            .map(|size| size.height)
            .or_else(|| fallback.map(|s| s.height as f32))
            .unwrap_or(1080.0);
        launcher::Layout::for_size(width, height).page_size()
    }

    pub(super) fn clamp_launcher_pages(&mut self) {
        if let Some(open) = &self.launcher {
            let page = self.clamped_page(open.screen, &open.query, open.page, open.surface);
            if let Some(open) = &mut self.launcher {
                open.page = page;
            }
        }
        for index in 0..self.homes.len() {
            let home = &self.homes[index];
            let page = self.clamped_page(home.screen, &home.query, home.page, home.surface);
            self.homes[index].page = page;
        }
    }

    /// `page` of the grid of a launcher, or its last one when there are
    /// fewer.
    pub(super) fn clamped_page(
        &self,
        screen: OutputRole,
        query: &str,
        page: usize,
        surface: Option<Size>,
    ) -> usize {
        let count = self.filtered_apps(query).len();
        let pages = launcher::page_count(count, self.page_size_on(screen, surface));
        page.min(pages - 1)
    }

    /// Resolves which screen the launcher should open on for `asked`.
    fn resolve_launcher_screen(&self, asked: Option<OutputRole>) -> Option<OutputRole> {
        let held = |role| self.screen(role).is_some_and(|screen| screen.anchored);
        let docks: Vec<(OutputRole, bool)> = self
            .bars
            .iter()
            .map(|bar| (bar.screen, held(bar.screen)))
            .collect();
        let every_screen = self.every_screen_held();
        asked
            .filter(|role| !held(*role) || every_screen)
            .or_else(|| bar::launcher_screen(&docks, asked, every_screen))
            .or_else(|| self.snapshot.screens.first().map(|s| s.role))
    }

    /// Opens the launcher on `screen`, or focuses its permanent home launcher
    /// when no window covers `screen`.
    fn open_launcher_on(&mut self, screen: OutputRole) -> Task<Message> {
        let held = self.screen(screen).is_some_and(|s| s.anchored);
        if !launcher::screen_has_visible_window(&self.snapshot.windows, screen) && !held {
            let focus = operation::focus(ui::launcher::search_id(Some(screen)));
            let refresh = self.fetch_widgets_if_due(Duration::from_secs(10));
            return Task::batch([focus, refresh]);
        }
        let (id, task) = surfaces::open_surface(
            SurfaceSpec {
                role: SurfaceRole::Launcher,
                output: self.output_for_bar(screen),
                namespace: LAUNCHER_NAMESPACE.to_owned(),
            },
            self.snapshot.theme.is_dark(),
        );
        self.launcher = Some(Launcher {
            id,
            screen,
            query: String::new(),
            page: 0,
            surface: None,
        });
        // The control center shows the notices: no toast over it.
        let toasts = self.sync_toasts();
        let refresh = self.fetch_widgets_if_due(Duration::from_secs(10));
        self.close_menu().chain(task).chain(toasts).chain(refresh)
    }

    /// Opens the launcher, or closes it. It opens over the window of the
    /// screen asked for when no game holds it, else on the first screen
    /// with a bar no game holds. On a screen without window, the launcher
    /// always there takes the keyboard instead.
    ///
    /// When `switch_screen` is `true` (clicked the launcher button of another
    /// screen's bar), an open launcher on a different screen closes and opens
    /// on the requested screen; when `false` (`Super` key), any open launcher
    /// simply closes.
    pub(super) fn toggle_launcher(
        &mut self,
        asked: Option<OutputRole>,
        switch_screen: bool,
    ) -> Task<Message> {
        let close_popover = self.close_popover();
        if let Some(prev_screen) = self.launcher.as_ref().map(|open| open.screen) {
            let close = self.update(Message::CloseLauncher);
            let target = switch_screen
                .then(|| self.resolve_launcher_screen(asked))
                .flatten()
                .filter(|screen| *screen != prev_screen);
            return match target {
                Some(screen) => close_popover
                    .chain(close)
                    .chain(self.open_launcher_on(screen)),
                None => close_popover.chain(close),
            };
        }
        let Some(screen) = self.resolve_launcher_screen(asked) else {
            return close_popover;
        };
        close_popover.chain(self.open_launcher_on(screen))
    }

    /// The size of the screen of the launcher: what its surface says, and
    /// before that the compositor's word.
    pub(super) fn launcher_screen_size(&self) -> Option<Size> {
        let launcher = self.launcher.as_ref()?;
        let told = || {
            let real = self.options.is_real(Backend::Compositor);
            let screen = self.screen(launcher.screen).filter(|_| real)?;
            Some(Size::new(screen.width as f32, screen.height as f32))
        };
        launcher.surface.or_else(told)
    }

    /// The search and the page of a launcher: the one over a window
    /// (`None`), or the one always there on a screen.
    pub(super) fn search_of(
        &mut self,
        target: Option<OutputRole>,
    ) -> Option<(&mut String, &mut usize)> {
        match target {
            None => self
                .launcher
                .as_mut()
                .map(|open| (&mut open.query, &mut open.page)),
            Some(screen) => self
                .homes
                .iter_mut()
                .find(|home| home.screen == screen)
                .map(|home| (&mut home.query, &mut home.page)),
        }
    }

    /// The screen, search, page and size of a launcher.
    pub(super) fn grid_of(
        &self,
        target: Option<OutputRole>,
    ) -> Option<(OutputRole, String, usize, Option<Size>)> {
        match target {
            None => self
                .launcher
                .as_ref()
                .map(|open| (open.screen, open.query.clone(), open.page, open.surface)),
            Some(screen) => self
                .homes
                .iter()
                .find(|home| home.screen == screen)
                .map(|home| (screen, home.query.clone(), home.page, home.surface)),
        }
    }
}
