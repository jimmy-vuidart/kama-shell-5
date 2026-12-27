//! The window and the compositor: the link to the shell, the window
//! buttons, the pointer and the modifiers.

use super::*;

impl App {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn update_window(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Compositor(update) => {
                match update {
                    compositor::Update::Connected(sender) => {
                        self.link = Some(sender);
                        self.connected = true;
                    }
                    compositor::Update::Disconnected => {
                        self.link = None;
                        self.connected = false;
                        self.snapshot = None;
                    }
                    compositor::Update::Event(Event::State(snap)) => {
                        self.settings.theme = Some(snap.theme);
                        self.settings.accent = Some(snap.accent.clone());
                        self.snapshot = Some(snap);
                    }
                    compositor::Update::Event(Event::ConfigChanged) => self.reload_settings(),
                    compositor::Update::Event(
                        Event::Brightness { .. }
                        | Event::Media { .. }
                        | Event::ToggleLauncher { .. }
                        | Event::DismissPanels
                        | Event::SessionError { .. },
                    ) => {}
                }
                Task::none()
            }
            Message::WindowOpened(id) => {
                let first = self.window_id.is_none();
                self.window_id = Some(id);
                if !first {
                    return Task::none();
                }
                window::run(id, |window| {
                    use window::raw_window_handle::RawDisplayHandle;
                    match window.display_handle().map(|h| h.as_raw()) {
                        Ok(RawDisplayHandle::Wayland(handle)) => {
                            // SAFETY: `handle.display` is the live `wl_display` owned by
                            // the single application window. `exit_on_close_request` is
                            // `false` and `App` drops `dnd_guard` (stopping and joining
                            // all DnD threads) in `WindowClose`, `finish_picker`, and `Drop`
                            // before `window::close` / `iced::exit` destroys the display.
                            #[allow(unsafe_code)]
                            let foreign = unsafe { dnd::ForeignDisplay::new(handle.display) };
                            Some(foreign)
                        }
                        _ => None,
                    }
                })
                .map(Message::DisplayFound)
            }
            Message::WindowResized(size) => {
                self.window_size = size;
                Task::none()
            }
            Message::WindowDrag => self.with_window_id(window::drag),
            Message::WindowToggleMaximize => self.with_window_id(window::toggle_maximize),
            Message::WindowMinimize => self.with_window_id(|id| window::minimize(id, true)),
            Message::WindowClose => {
                self.dnd_guard = None;
                if self.picker.is_some() {
                    return self.finish_picker(false);
                }
                self.with_window_id(window::close)
            }
            Message::CursorMoved(pos) => {
                self.cursor = pos;
                let mut handoff = false;
                if let Some(drag) = &mut self.drag {
                    if !drag.active {
                        let dx = pos.x - drag.origin.x;
                        let dy = pos.y - drag.origin.y;
                        if (dx * dx + dy * dy).sqrt() >= 8.0 {
                            drag.active = true;
                            self.context_menu = None;
                            self.view_menu_open = false;
                        }
                    }
                    if drag.active {
                        let outside = pos.x <= 1.0
                            || pos.y <= 1.0
                            || pos.x >= self.window_size.width - 1.0
                            || pos.y >= self.window_size.height - 1.0;
                        if outside {
                            handoff = true;
                        }
                    }
                }
                if handoff {
                    self.handoff_external_drag();
                }
                Task::none()
            }
            // Alt+Tab mid-drag hides this window under the pointer without
            // the pointer ever leaving it: hand the drag off all the same.
            Message::CursorLeft | Message::WindowUnfocused => {
                if self.active_drag().is_some() {
                    self.handoff_external_drag();
                }
                Task::none()
            }
            Message::ModifiersChanged(mods) => {
                self.modifiers = mods;
                Task::none()
            }
            Message::KeyPressed(key, mods) => self.handle_key(key, mods),
            Message::MouseBack => self.update(Message::Back),
            Message::MouseForward => self.update(Message::Forward),
            _ => Task::none(),
        }
    }

    pub(super) fn with_window_id(
        &self,
        action: impl Fn(window::Id) -> Task<Message> + Send + 'static,
    ) -> Task<Message> {
        if let Some(id) = self.window_id {
            action(id)
        } else {
            window::latest().and_then(action)
        }
    }
}
