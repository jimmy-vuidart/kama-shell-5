//! Screens plugged and unplugged: udev notifications, connector rescans,
//! disconnecting a screen and lighting it again, with delayed retries.

use super::*;

impl State {
    /// The screens were powered back on after an idle sleep. Some monitors
    /// drop their connection while asleep: whatever came back meanwhile is
    /// lit again.
    pub fn screens_woke(&mut self) {
        self.sync_connectors();
    }

    /// Handles a udev notification from the DRM subsystem.
    pub(super) fn udev_event(&mut self, event: UdevEvent) {
        let UdevEvent::Changed { device_id } = event else {
            debug!(?event, "ignoring non-change DRM udev event");
            return;
        };
        let matches_gpu = match &self.backend {
            Backend::Udev(udev) => udev.manager.device().device_id() == device_id,
            Backend::Winit(_) => false,
        };
        if !matches_gpu {
            debug!(device_id, "ignoring udev change for another DRM device");
            return;
        }
        self.sync_connectors();
    }

    /// Rescans DRM connectors and updates known screens that disconnected or
    /// came back. Unknown connectors are ignored (dynamic monitors are out of
    /// scope).
    pub(super) fn sync_connectors(&mut self) {
        let events = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            if !udev.active || !udev.outputs_powered {
                debug!("deferring connector scan while session is paused or outputs are off");
                return;
            }
            match udev.scanner.scan_connectors(udev.manager.device()) {
                Ok(result) => result,
                Err(error) => {
                    warn!(%error, "cannot scan DRM connectors");
                    return;
                }
            }
        };

        let mut handled = Vec::new();
        for event in events {
            let (connector_info, kind) = match event {
                DrmScanEvent::Disconnected { connector, .. } => {
                    (connector, ConnectorEvent::Disconnected)
                }
                DrmScanEvent::Connected { connector, .. } => (connector, ConnectorEvent::Connected),
                DrmScanEvent::Changed { connector, .. } => (connector, ConnectorEvent::Changed),
            };
            let handle = connector_info.handle();
            let action = {
                let Backend::Udev(udev) = &self.backend else {
                    return;
                };
                let known: Vec<_> = udev
                    .screens
                    .iter()
                    .map(|screen| (screen.connector, screen.connection))
                    .collect();
                decide_event(&known, &handle, kind)
            };
            match action {
                HotplugAction::Disconnect { index } => {
                    handled.push(index);
                    self.disconnect_screen(index);
                }
                HotplugAction::Reconnect { index } => {
                    handled.push(index);
                    self.reconnect_screen(index);
                }
                HotplugAction::Noop => {}
                HotplugAction::IgnoreUnknown => {
                    let name = connector_name(&connector_info);
                    info!(
                        name,
                        event = ?kind,
                        "ignoring hotplug event for unknown connector (dynamic monitors are not supported yet)"
                    );
                }
            }
        }

        // If an earlier reconnect failed while the connector stayed connected,
        // a later udev `Changed` event emits no new `DrmScanEvent` unless the
        // mode list changed; retry any known disconnected screen whose
        // connector is now reported connected.
        let retry_indices: Vec<usize> = {
            let Backend::Udev(udev) = &self.backend else {
                return;
            };
            udev.screens
                .iter()
                .enumerate()
                .filter(|(index, _)| !handled.contains(index))
                .filter_map(|(index, screen)| {
                    let is_connected = udev
                        .scanner
                        .connectors()
                        .get(&screen.connector)
                        .is_some_and(|info| info.state() == connector::State::Connected);
                    needs_recovery_retry(screen.connection, is_connected).then_some(index)
                })
                .collect()
        };
        for index in retry_indices {
            self.reconnect_screen(index);
        }
    }

    /// Marks a known screen disconnected, stops frame pacing and timers, and
    /// releases its DRM surface while keeping its windows and layout intact.
    pub(super) fn disconnect_screen(&mut self, index: usize) {
        let (id, name, role, timers) = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            let Some(screen) = udev.screens.get_mut(index) else {
                return;
            };
            let id = screen.id;
            let name = screen.name.clone();
            let role = self.shell.screen(id).map(|info| info.role);

            if let (Some(feedback), Some(old)) = (&screen.feedback, screen.fed.take())
                && old.alive()
            {
                set_feedback(&old, &feedback.usual);
            }

            // Drop the DrmOutput so KMS clears its CRTC/planes and any pending
            // frame inside DrmCompositor is discarded.
            screen.surface = None;
            screen.connection = Connection::Disconnected {
                recovery_attempts: 0,
            };
            screen.pacer.restart();
            screen.vrr_on = false;

            let timers = [
                screen.frame_timer.take(),
                screen.callback_timer.take(),
                screen.recovery_timer.take(),
            ];
            (id, name, role, timers)
        };

        for token in timers.into_iter().flatten() {
            self.loop_handle.remove(token);
        }
        // Drop any queued redraw for this screen so it does not keep waking
        // the redraw pass while disconnected.
        let connected = self.connected_screen_ids();
        let _ = self.redraw.take(id, &connected);

        info!(name, ?role, "screen disconnected: pausing output rendering");
        // A lock waiting for this screen to turn black waits no more: it
        // shows nothing.
        self.lock_frame_presented(Some(id));
    }

    /// Re-applies mode setting on a known returning screen using its original
    /// CRTC, mode, and `Output`, then schedules a full redraw.
    pub(super) fn reconnect_screen(&mut self, index: usize) {
        let (id, name, connector, crtc, mode, role) = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            if !udev.active || !udev.outputs_powered {
                return;
            }
            let Some(screen) = udev.screens.get_mut(index) else {
                return;
            };
            if screen.is_connected() {
                return;
            }
            if let Some(token) = screen.recovery_timer.take() {
                self.loop_handle.remove(token);
            }
            let id = screen.id;
            let role = self.shell.screen(id).map(|info| info.role);
            (
                id,
                screen.name.clone(),
                screen.connector,
                screen.crtc,
                screen.mode,
                role,
            )
        };
        let Some(output) = self.output(id).cloned() else {
            warn!(name, ?role, "cannot recover screen: Wayland output missing");
            return;
        };

        let result = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            init_surface(
                &mut udev.manager,
                &mut udev.renderer,
                connector,
                crtc,
                mode,
                &output,
            )
        };

        match result {
            Ok((surface, vrr, feedback)) => {
                surface.with_compositor(|compositor| compositor.reset_buffer_ages());
                self.track_lock_output(id);
                let vrr_usable = matches!(vrr, Some(VrrSupport::Supported));
                if let Backend::Udev(udev) = &mut self.backend
                    && let Some(screen) = udev.screens.get_mut(index)
                {
                    screen.surface = Some(surface);
                    screen.connection = Connection::Connected;
                    screen.pacer.restart();
                    screen.vrr_on = false;
                    screen.vrr_usable = vrr_usable;
                    screen.boost =
                        Boost::new(udev.game.direct_scanout(), udev.game.vrr() && vrr_usable);
                    screen.feedback = feedback;
                    screen.fed = None;
                    screen.cursor_plane = true;
                }
                self.redraw.whole(id);
                info!(
                    name,
                    ?role,
                    vrr = ?vrr,
                    "screen reconnected: mode restored"
                );
            }
            Err(error) => {
                let should_retry = if let Backend::Udev(udev) = &mut self.backend {
                    if let Some(screen) = udev.screens.get_mut(index) {
                        let (next, retry) = next_recovery_failure(screen.connection);
                        screen.connection = next;
                        retry
                    } else {
                        false
                    }
                } else {
                    false
                };
                warn!(
                    name,
                    ?role,
                    will_retry = should_retry,
                    "screen reconnected but mode recovery failed: {error:#}"
                );
                if should_retry {
                    let timer = Timer::from_duration(RECOVERY_RETRY_DELAY);
                    match self.loop_handle.insert_source(timer, move |_, _, state| {
                        state.retry_screen_recovery(connector);
                        TimeoutAction::Drop
                    }) {
                        Ok(token) => {
                            if let Backend::Udev(udev) = &mut self.backend
                                && let Some(screen) = udev.screens.get_mut(index)
                            {
                                screen.recovery_timer = Some(token);
                            }
                        }
                        Err(timer_error) => {
                            error!(%timer_error, "cannot arm screen recovery retry timer");
                        }
                    }
                }
            }
        }
    }

    /// Retries mode recovery for a connector whose initial reconnect failed
    /// (for instance while the DisplayPort link or EDID was still settling).
    pub(super) fn retry_screen_recovery(&mut self, connector: connector::Handle) {
        let index = {
            let Backend::Udev(udev) = &mut self.backend else {
                return;
            };
            let Some(index) = udev
                .screens
                .iter()
                .position(|screen| screen.connector == connector)
            else {
                return;
            };
            udev.screens[index].recovery_timer = None;
            if !udev.active || udev.screens[index].is_connected() {
                return;
            }
            let still_connected = udev
                .manager
                .device()
                .get_connector(connector, false)
                .is_ok_and(|info| info.state() == connector::State::Connected);
            if !still_connected {
                return;
            }
            index
        };
        self.reconnect_screen(index);
    }
}
