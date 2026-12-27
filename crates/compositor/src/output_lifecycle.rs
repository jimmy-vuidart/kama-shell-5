//! Publishes live outputs and keeps the Wayland desktop in step with the model.

use std::time::Duration;

use coquille_model::{OutputId, OutputInfo, Point as ModelPoint};
use smithay::backend::input::InputTime;
use smithay::desktop::space::SpaceElement;
use smithay::desktop::{PopupManager, find_popup_root_surface, layer_map_for_output};
use smithay::input::pointer::MotionEvent;
use smithay::output::{Output, Scale};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::compositor::get_parent;
use smithay::wayland::pointer_constraints::with_pointer_constraint;
use smithay::wayland::seat::WaylandFocus;
use tracing::{info, warn};

use crate::outputs::{constrain, origins};
use crate::shell::ScreenInfo;
use crate::state::{ScreenOutput, State};

impl State {
    /// Publishes an output after the backend has prepared it for rendering.
    pub fn publish_output(&mut self, info: ScreenInfo, output: Output) {
        let desk = &mut self.shell.desk;
        if desk.screen(info.id).is_none() {
            desk.add_output(OutputInfo::new(info.id, info.role, info.rect.size()))
                .expect("a new output needs a unique id and a free role");
        } else {
            desk.set_output_size(info.id, info.rect.size())
                .expect("the returning output is in the model");
            desk.set_output_available(info.id, true)
                .expect("the returning output is in the model");
        }
        self.shell.screens.push(info);
        self.outputs
            .push(ScreenOutput::new(info.id, output, &self.display_handle));
        self.track_lock_output(info.id);
        self.redraw.whole(info.id);
    }

    /// Withdraws an interrupted output. The model keeps its layout until the
    /// backend either publishes the output again or removes it from the desk.
    pub fn withdraw_output(&mut self, id: OutputId) {
        let Some(index) = self.outputs.iter().position(|screen| screen.id == id) else {
            return;
        };
        self.withdraw_share_output(id);
        let mut roots: Vec<_> = self
            .shell
            .windows
            .iter()
            .filter(|window| window.geometry.output == id)
            .filter_map(|window| {
                window
                    .window
                    .wl_surface()
                    .map(|surface| surface.into_owned())
            })
            .collect();
        let screen = self.outputs.remove(index);
        let panels: Vec<_> = layer_map_for_output(&screen.output)
            .layers()
            .cloned()
            .collect();
        roots.extend(panels.iter().map(|panel| panel.wl_surface().clone()));
        if let Some(lock) = self.detach_lock_surface(id) {
            roots.push(lock);
        }
        self.release_output_input(id, &roots);
        for root in &roots {
            for (popup, _) in PopupManager::popups_for_surface(root).collect::<Vec<_>>() {
                let _ = PopupManager::dismiss_popup(root, &popup);
            }
        }
        let mut map = layer_map_for_output(&screen.output);
        for panel in panels {
            if self.panel_focus.as_ref() == Some(&panel) {
                self.panel_focus = None;
            }
            self.caches.panel_motions.remove(panel.wl_surface());
            panel.layer_surface().send_close();
            map.unmap_layer(&panel);
        }
        drop(map);
        for managed in &self.shell.windows {
            managed.window.output_leave(&screen.output);
        }
        screen.output.leave_all();
        let global = screen.global;
        self.display_handle.disable_global::<Self>(global.clone());
        // A client may already have sent a bind for the withdrawn global.
        // Keep it valid long enough for that request to reach the server.
        if let Err(error) = self.loop_handle.insert_source(
            Timer::from_duration(Duration::from_secs(5)),
            move |_, _, state| {
                state.display_handle.remove_global::<Self>(global.clone());
                TimeoutAction::Drop
            },
        ) {
            warn!(%error, "cannot schedule cleanup of a withdrawn output global");
        }
        self.shell.screens.retain(|screen| screen.id != id);
        self.shell.desk.set_output_available(id, false).unwrap();
        self.lock_frame_presented(Some(id));
    }

    fn release_output_input(&mut self, id: OutputId, roots: &[WlSurface]) {
        let belongs = |surface: &WlSurface| {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            if let Some(popup) = self.popups.find_popup(&root)
                && let Ok(parent) = find_popup_root_surface(&popup)
            {
                root = parent;
            }
            roots.contains(&root)
        };
        let pointer = self.seat.get_pointer();
        let keyboard = self.seat.get_keyboard();
        let pointer_lost = self.pointer_screen().is_some_and(|screen| screen.id == id)
            || pointer.as_ref().is_some_and(|pointer| {
                let grab_origin = pointer.grab_start_data().and_then(|grab| grab.focus);
                pointer
                    .current_focus()
                    .is_some_and(|surface| belongs(&surface))
                    || grab_origin.is_some_and(|(surface, _)| belongs(&surface))
            });
        let keyboard_lost = keyboard.as_ref().is_some_and(|keyboard| {
            let grab_origin = keyboard.grab_start_data().and_then(|grab| grab.focus);
            keyboard
                .current_focus()
                .is_some_and(|focus| belongs(focus.surface()))
                || grab_origin.is_some_and(|focus| belongs(focus.surface()))
        });
        let serial = SERIAL_COUNTER.next_serial();
        if pointer_lost && let Some(pointer) = pointer {
            if let Some(surface) = pointer.current_focus() {
                with_pointer_constraint(&surface, &pointer, |constraint| {
                    if let Some(constraint) = constraint.filter(|constraint| constraint.is_active())
                    {
                        constraint.deactivate();
                    }
                });
            }
            let time = InputTime::now();
            if pointer.is_grabbed() {
                pointer.unset_grab(self, serial, time);
            }
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location: pointer.current_location(),
                    serial,
                    time,
                },
            );
            pointer.frame(self);
            self.pointer_on = None;
            self.pointer_freed = None;
            self.dnd_visual = None;
        }
        if keyboard_lost && let Some(keyboard) = keyboard {
            self.stop_key_repeat();
            if keyboard.is_grabbed() {
                keyboard.unset_grab(self);
            }
            keyboard.set_focus(self, None, serial);
        }
    }

    /// Applies changes as one layout before clients or the dock see it.
    pub fn finish_output_change(&mut self, before: &[ScreenInfo]) {
        let mut screens = self.shell.screens.clone();
        screens.sort_by_key(|screen| screen.role);
        let placed: Vec<_> = screens.iter().map(|s| (s.role, s.rect.size())).collect();
        for (screen, corner) in screens.iter_mut().zip(origins(&placed)) {
            screen.rect.x = corner.x;
            screen.rect.y = corner.y;
            if let Some(output) = self.output(screen.id) {
                output.change_current_state(
                    None,
                    None,
                    Some(Scale::Fractional(screen.scale.get())),
                    Some((corner.x, corner.y).into()),
                );
            }
        }
        let location = self.pointer_location();
        let position = (location.x, location.y);
        let previous_screen = before.iter().find(|screen| {
            screen.rect.contains(ModelPoint::new(
                location.x.floor() as i32,
                location.y.floor() as i32,
            ))
        });
        let target = previous_screen
            .and_then(|previous| {
                let now = screens.iter().find(|screen| screen.id == previous.id)?;
                let (x, y) = (
                    location.x + f64::from(now.rect.x - previous.rect.x),
                    location.y + f64::from(now.rect.y - previous.rect.y),
                );
                Some(constrain((x, y), &[now.rect]))
            })
            .unwrap_or(position);
        if before.len() != screens.len() || before.iter().any(|screen| !screens.contains(screen)) {
            self.switcher = None;
            self.screenshot_mode = None;
            self.screenshot_freeze = None;
            self.shell.ghosts.clear();
            self.caches.panel_ghosts.clear();
            self.shell.overrides.retain(|window| {
                let location = window.last_configure().loc;
                let point = ModelPoint::new(location.x, location.y);
                before
                    .iter()
                    .find(|screen| screen.rect.contains(point))
                    .is_some_and(|old| {
                        screens
                            .iter()
                            .any(|new| new.id == old.id && new.rect == old.rect)
                    })
            });
        }
        self.shell.move_screens(screens);
        for id in self
            .outputs
            .iter()
            .map(|screen| screen.id)
            .collect::<Vec<_>>()
        {
            self.arrange_panels(id);
        }
        self.apply_arrangement();
        for window in &mut self.shell.windows {
            window.motion = Default::default();
        }
        self.relocate_pointer(target.into());
        self.sync_keyboard_focus();
        self.update_xwayland_primary();
        self.after_rescale();
        self.redraw_whole();
        info!(screens = self.outputs.len(), "desktop outputs updated");
    }

    /// Commits the removal and lets the model migrate the output's windows.
    pub fn forget_output(&mut self, id: OutputId) {
        self.shell.desk.remove_output(id).unwrap();
    }
}
