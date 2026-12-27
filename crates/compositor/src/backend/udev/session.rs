//! The seat session: leaving for another virtual terminal and coming back.

use super::*;

impl State {
    /// The user switched to another virtual terminal, or came back.
    pub(super) fn session_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::PauseSession => {
                info!("session paused");
                self.stop_sharing("seat session paused");
                self.stop_key_repeat();
                let timers: Vec<RegistrationToken> = {
                    let Backend::Udev(udev) = &mut self.backend else {
                        return;
                    };
                    udev.active = false;
                    udev.libinput.suspend();
                    udev.manager.pause();
                    udev.screens
                        .iter_mut()
                        .flat_map(|screen| {
                            screen.scanout_stats.finish(&screen.name);
                            screen.pacer.stop();
                            [screen.frame_timer.take(), screen.callback_timer.take()]
                        })
                        .flatten()
                        .chain(udev.connector_timer.take())
                        .collect()
                };
                for token in timers {
                    self.loop_handle.remove(token);
                }
                // Nothing of the desktop is visible from another terminal.
                self.confirm_pending_lock();
            }
            SessionEvent::ActivateSession => {
                info!("session resumed");
                {
                    let Backend::Udev(udev) = &mut self.backend else {
                        return;
                    };
                    if udev.libinput.resume().is_err() {
                        error!("cannot resume input devices");
                    }
                    if let Err(error) = udev.manager.lock().activate(false) {
                        error!(%error, "cannot take the screens back");
                    }
                    udev.active = true;
                    udev.outputs_powered = true;
                    for screen in &mut udev.screens {
                        screen.pacer.resume();
                        // Asked again with the next frame of a game.
                        screen.vrr_on = false;
                    }
                }
                // Re-scan connectors to catch monitors disconnected or
                // reconnected while another virtual terminal was shown.
                self.sync_connectors();
                self.track_visible_lock_outputs();
                // Coming back counts as activity: the idle timer starts over.
                self.wake_idle();
                // `activate` reset the state of each connected screen
                // (`reset_state`); draw every connected screen whole again.
                for id in self.connected_screen_ids() {
                    self.redraw.whole(id);
                }
            }
        }
    }
}
