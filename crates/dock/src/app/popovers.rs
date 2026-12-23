//! The popovers of the side bars (calendar, controls) and the layout
//! switch.

use super::*;

impl Dock {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn handle_popovers(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::PopoverToggle(screen, kind) => self.toggle_popover(screen, kind),
            Message::ClosePopover => self.close_popover(),
            Message::CalendarMonth(delta) => {
                let this_month = crate::model::calendar::month_start(self.now.date_naive());
                let target = if let Some(popover) = &mut self.popover {
                    popover.month = if delta == 0 {
                        this_month
                    } else {
                        crate::model::calendar::shift_month(popover.month, delta)
                    };
                    Some(popover.month)
                } else {
                    None
                };
                match target {
                    Some(month) => self.ensure_calendar_month_loaded(month),
                    None => Task::none(),
                }
            }
            Message::ToggleQwerty => {
                let on = !self.snapshot.qwerty;
                self.send(Command::SetQwerty { on });
                self.dismiss_overlays()
                    .chain(self.close_menu())
                    .chain(self.close_tray_menu())
            }
            _ => Task::none(),
        }
    }

    pub(super) fn close_popover(&mut self) -> Task<Message> {
        let Some(popover) = self.popover.take() else {
            return Task::none();
        };
        self.request(Request::Levels(false));
        window::close(popover.id).chain(self.sync_toasts())
    }

    pub(super) fn toggle_popover(
        &mut self,
        screen: OutputRole,
        kind: PopoverKind,
    ) -> Task<Message> {
        let close_launcher = self.update(Message::CloseLauncher);
        let close_menus = self.close_menu().chain(self.close_tray_menu());
        if let Some(popover) = &mut self.popover
            && popover.screen == screen
        {
            if popover.kind == kind {
                return close_launcher
                    .chain(close_menus)
                    .chain(self.close_popover());
            }
            popover.kind = kind;
            popover.mixer = false;
            popover.confirm = None;
            popover.screenshot_prompt = false;
            popover.note = None;
            popover.month = crate::model::calendar::month_start(self.now.date_naive());
            self.request(Request::Levels(false));
            let fetch = if kind == PopoverKind::Calendar && !self.any_anchored() {
                self.fetch_calendar_events_if_due(Duration::from_secs(10))
            } else {
                Task::none()
            };
            return close_launcher
                .chain(close_menus)
                .chain(self.sync_toasts())
                .chain(fetch);
        }
        let close_prev = self.close_popover();
        let side = self.bar_on(screen).map_or(Side::Left, |bar| bar.side);
        let output = self.output_for_bar(screen);
        let (id, open) = surfaces::open_surface(
            SurfaceSpec {
                role: SurfaceRole::Controls,
                output,
                namespace: CONTROLS_NAMESPACE.to_owned(),
            },
            self.snapshot.theme.is_dark(),
        );
        self.popover = Some(Popover {
            id,
            screen,
            side,
            kind,
            mixer: false,
            confirm: None,
            screenshot_prompt: false,
            note: None,
            month: crate::model::calendar::month_start(self.now.date_naive()),
        });
        let fetch = if kind == PopoverKind::Calendar && !self.any_anchored() {
            self.fetch_calendar_events_if_due(Duration::from_secs(10))
        } else {
            Task::none()
        };
        close_launcher
            .chain(close_menus)
            .chain(close_prev)
            .chain(open)
            .chain(self.sync_toasts())
            .chain(fetch)
    }
}
