//! Notifications: the toasts, their surfaces, opening, dismissing and
//! acting on them, and the battery warnings.

use super::*;

impl Dock {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn handle_notices(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::NoticeDismiss(id) => self.dismiss_notice(id),
            Message::NoticeOpen(id) => self.open_notice(id),
            Message::NoticeAction { id, key } => self.invoke_notice(id, key),
            Message::ExpireOsd => {
                if self.osd.is_some_and(|osd| osd.expired(Instant::now())) {
                    self.osd = None;
                    return self.close_osd();
                }
                Task::none()
            }
            Message::ExpireToasts => {
                for id in self.notify.expire(Instant::now()) {
                    self.request(Request::NotifyClose {
                        id,
                        reason: CloseReason::Expired.as_u32(),
                    });
                }
                self.sync_toasts()
            }
            Message::ClearNotices => {
                for id in self.notify.clear() {
                    self.request(Request::NotifyClose {
                        id,
                        reason: CloseReason::Dismissed.as_u32(),
                    });
                }
                self.sync_toasts()
            }
            _ => Task::none(),
        }
    }

    /// Tells that the battery runs low, as a notification of the dock
    /// itself. The last warning passes « Ne pas déranger ».
    pub(super) fn warn_battery(&mut self, alert: Alert) -> Task<Message> {
        let Some(level) = self.battery else {
            return Task::none();
        };
        let received = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs() as i64);
        let notice = Notice {
            id: 0,
            app: "Batterie".to_owned(),
            summary: alert.summary(&level),
            body: alert.body().to_owned(),
            plain_body: String::new(),
            icon: Some(NoticeIcon::Named("battery-caution".to_owned())),
            actions: Vec::new(),
            expire_ms: match alert {
                Alert::Low => Some(8000),
                Alert::Critical => None,
            },
            image: None,
            received,
            desktop_entry: None,
            transient: false,
            resident: false,
            critical: alert == Alert::Critical,
        };
        self.notify.user_dnd = self.do_not_disturb;
        let bars = self.notify_bars();
        let anchored = self.anchored_roles();
        self.notify.ingest(notice, &bars, &anchored);
        self.sync_toasts()
    }

    pub(super) fn notify_bars(&self) -> Vec<(OutputRole, Side)> {
        self.bars.iter().map(|bar| (bar.screen, bar.side)).collect()
    }

    /// Bar that should host toasts: none on an anchored screen, when DND
    /// is in effect, or while the launcher (and its control center, that
    /// lists the notices) is open.
    pub(super) fn toast_target(&self) -> Option<(OutputRole, Side)> {
        let anchored = self.anchored_roles();
        if self.notify.effective_dnd(!anchored.is_empty())
            || self.launcher.is_some()
            || self.popover.is_some()
        {
            return None;
        }
        self.notify.toast_bar(&self.notify_bars(), &anchored)
    }

    pub(super) fn close_toasts(&mut self) -> Task<Message> {
        match self.toasts.take() {
            Some(surface) => window::close(surface.id),
            None => Task::none(),
        }
    }

    /// Where toasts go now: the bar's screen, its side, how many capsules
    /// show and the overlay that holds them. `None` when none is to show.
    pub(super) fn toast_layout(&self) -> Option<(OutputRole, Side, usize, ToastGeometry)> {
        if self.notify.visible.is_empty() {
            return None;
        }
        let (screen, side) = self.toast_target()?;
        let thickness = self.toast_metrics().thickness.round() as u32;
        let shown = self.notify.visible.len().min(MAX_VISIBLE);
        let geometry = toast_geometry(side, shown, thickness);
        Some((screen, side, shown, geometry))
    }

    pub(super) fn open_toasts(
        &mut self,
        screen: OutputRole,
        side: Side,
        shown: usize,
        geometry: ToastGeometry,
    ) -> Task<Message> {
        let (id, task) = surfaces::open_surface(
            SurfaceSpec {
                role: SurfaceRole::Toasts {
                    anchor: geometry.anchor,
                    width: geometry.width,
                    height: geometry.height,
                },
                output: self.output_for_bar(screen),
                namespace: TOASTS_NAMESPACE.to_owned(),
            },
            self.snapshot.theme.is_dark(),
        );
        self.toasts = Some(ToastSurface {
            id,
            screen,
            side,
            geometry,
            shown,
        });
        task.chain(self.toast_input_region())
    }

    /// The overlay takes the pointer on its capsules only: the shadow
    /// around them lets clicks through to the windows.
    pub(super) fn toast_input_region(&self) -> Task<Message> {
        let Some(surface) = self.toasts else {
            return Task::none();
        };
        let (x, y, width, height) = surface.geometry.pile;
        surfaces::set_input_region(
            surface.id,
            (x as i32, y as i32, width as i32, height as i32),
        )
    }

    pub(super) fn sync_toasts(&mut self) -> Task<Message> {
        self.notify.user_dnd = self.do_not_disturb;
        let anchored = self.anchored_roles();
        if !anchored.is_empty() {
            self.notify.hide_toasts();
        } else if self.notify.user_dnd {
            self.notify.hide_non_critical_toasts();
        }
        let layout = self.toast_layout();
        let open = self
            .toasts
            .map(|surface| (surface.screen, surface.geometry));
        let wanted = layout.map(|(screen, _, _, geometry)| (screen, geometry));
        match toast_surface_plan(open, wanted) {
            ToastSurfacePlan::Close => self.close_toasts(),
            ToastSurfacePlan::Open | ToastSurfacePlan::Relocate => {
                let (screen, side, shown, geometry) =
                    layout.expect("the plan opens a wanted overlay");
                let close = self.close_toasts();
                close.chain(self.open_toasts(screen, side, shown, geometry))
            }
            plan @ (ToastSurfacePlan::Keep | ToastSurfacePlan::Resize { .. }) => {
                let (Some(surface), Some((_, side, shown, geometry))) = (&mut self.toasts, layout)
                else {
                    return Task::none();
                };
                surface.side = side;
                surface.shown = shown;
                surface.geometry = geometry;
                let id = surface.id;
                match plan {
                    ToastSurfacePlan::Resize { size } => {
                        surfaces::resize_surface(id, size).chain(self.toast_input_region())
                    }
                    _ => Task::none(),
                }
            }
        }
    }

    /// The user closes a notice: its toast and its line in history go.
    pub(super) fn dismiss_notice(&mut self, id: u32) -> Task<Message> {
        if self.notify.close(id) {
            self.request(Request::NotifyClose {
                id,
                reason: CloseReason::Dismissed.as_u32(),
            });
        }
        self.sync_toasts()
    }

    /// Tells the application which button was pressed. The notice is then
    /// done with, unless it asked to stay (`resident`).
    pub(super) fn invoke_notice(&mut self, id: u32, key: String) -> Task<Message> {
        let Some(notice) = self.notify.notice(id) else {
            return Task::none();
        };
        let resident = notice.resident;
        self.request(Request::NotifyAction { id, key });
        if resident {
            self.notify.hide(id);
            return self.sync_toasts();
        }
        self.dismiss_notice(id)
    }

    /// A click on the notice: its default action when it has one (the
    /// application then shows what it was about), and its window comes to
    /// the front either way.
    pub(super) fn open_notice(&mut self, id: u32) -> Task<Message> {
        let Some(notice) = self.notify.notice(id).cloned() else {
            return Task::none();
        };
        self.notify.mark_read(id);
        let default = notice.actions.iter().any(|(key, _)| key == "default");
        if let Some(window) = self.window_of_notice(&notice) {
            if let Some(popover) = &self.popover {
                self.send(Command::MoveToScreen {
                    window,
                    screen: popover.screen,
                });
            } else {
                self.send(Command::Activate { window });
            }
        }
        let close_pop = self.close_popover();
        let rest = if default {
            self.invoke_notice(id, "default".into())
        } else {
            self.dismiss_notice(id)
        };
        close_pop.chain(rest)
    }

    /// The window of the application that sent a notice: the one its
    /// desktop entry names, else the one of its name.
    pub(super) fn window_of_notice(&self, notice: &Notice) -> Option<u64> {
        let names = notice.desktop_entry.iter().chain([&notice.app]);
        names.filter(|name| !name.is_empty()).find_map(|name| {
            let identity = self.identify(name);
            let owned = |app: &str| {
                app.eq_ignore_ascii_case(name)
                    || identity
                        .names
                        .iter()
                        .any(|own| own.eq_ignore_ascii_case(app))
            };
            let windows = self
                .snapshot
                .windows
                .iter()
                .filter(|window| owned(&window.app));
            // The one in sight rather than a minimized one.
            let mut windows: Vec<_> = windows.collect();
            windows.sort_by_key(|window| window.minimized);
            windows.first().map(|window| window.id)
        })
    }
}
