//! Reconciles the desktop with DRM connectors after hotplug, wake and VT resume.

use super::super::hotplug::{MAX_RECOVERY_RETRIES, RECOVERY_RETRY_DELAY};
use super::*;
use setup::{light, scan};

impl State {
    pub fn screens_woke(&mut self) {
        self.sync_connectors();
    }

    pub(super) fn udev_event(&mut self, event: UdevEvent) {
        match (&self.backend, event) {
            (Backend::Udev(udev), UdevEvent::Changed { device_id })
                if udev.manager.device().device_id() == device_id =>
            {
                self.sync_connectors();
            }
            _ => {}
        }
    }

    pub(super) fn sync_connectors(&mut self) {
        self.scan_outputs(0);
    }

    fn scan_outputs(&mut self, retries: u8) {
        let Backend::Udev(udev) = &mut self.backend else {
            return;
        };
        if !udev.can_draw() {
            // DPMS and VT switches preserve the desktop. On wake the fresh
            // scan detects actual topology changes, including missed events.
            return;
        }
        if let Some(token) = udev.connector_timer.take() {
            self.loop_handle.remove(token);
        }
        let before = self.shell.screens.clone();
        let now = Instant::now();
        let mut changed = false;
        let mut retry;
        match scan(&mut udev.scanner, &udev.manager) {
            Ok(found) => {
                retry = udev.scanner.connectors().values().any(|connector| {
                    connector.state() == connector::State::Connected
                        && !found
                            .iter()
                            .any(|candidate| candidate.connector.handle() == connector.handle())
                });
                // Release stale surfaces before reassigned CRTCs are used
                // again. Scan the entire catalogue, including connectors for
                // which Smithay has no new edge/event on this pass.
                let lost: Vec<_> = udev
                    .screens
                    .iter()
                    .filter(|screen| {
                        screen.is_connected()
                            && !found.iter().any(|candidate| {
                                candidate.connector.handle() == screen.connector
                                    && candidate.name == screen.name
                                    && candidate.crtc == screen.crtc
                                    && candidate.mode == screen.mode
                            })
                    })
                    .map(|screen| screen.id)
                    .collect();
                if !lost.is_empty() {
                    self.cancel_gesture_silent();
                }
                for id in lost {
                    self.interrupt_output(id, now);
                    changed = true;
                }

                // Returning connectors get their original model output,
                // using the mode and CRTC from the new DRM scan.
                let mut reassign = false;
                for candidate in &found {
                    let Backend::Udev(udev) = &self.backend else {
                        unreachable!()
                    };
                    let known = udev
                        .screens
                        .iter()
                        .find(|screen| screen.name == candidate.name);
                    if let Some(screen) = known.filter(|screen| !screen.is_connected()) {
                        let resized = screen.mode.size() != candidate.mode.size();
                        let info = self.shell.desk.screen(screen.id).unwrap().info();
                        match self.light_output(candidate, info.id, info.role, false) {
                            Ok(()) => {
                                changed = true;
                                reassign |= resized;
                            }
                            Err(error) => {
                                warn!(
                                    name = candidate.name,
                                    "cannot recover DRM output: {error:#}"
                                );
                                retry = true;
                            }
                        }
                    }
                }

                let expired = self.expire_outputs(now);
                reassign |= expired;
                changed |= expired;
                let Backend::Udev(udev) = &self.backend else {
                    unreachable!()
                };
                let configured = [&udev.roles.left, &udev.roles.center, &udev.roles.right];
                let mut candidates: Vec<_> = found.iter().collect();
                candidates.sort_by_key(|candidate| {
                    configured
                        .iter()
                        .all(|name| name.as_ref() != Some(&candidate.name))
                });
                for candidate in candidates {
                    let Backend::Udev(udev) = &self.backend else {
                        unreachable!()
                    };
                    if udev
                        .screens
                        .iter()
                        .any(|screen| screen.name == candidate.name)
                    {
                        continue;
                    }
                    let free = |role| {
                        self.shell
                            .desk
                            .screens()
                            .iter()
                            .all(|screen| screen.role() != role)
                    };
                    let wanted = [
                        (&udev.roles.center, OutputRole::Center),
                        (&udev.roles.left, OutputRole::Left),
                        (&udev.roles.right, OutputRole::Right),
                    ];
                    let role = wanted
                        .iter()
                        .find(|(name, role)| name.as_ref() == Some(&candidate.name) && free(*role))
                        .map(|(_, role)| *role)
                        .or_else(|| {
                            [OutputRole::Center, OutputRole::Left, OutputRole::Right]
                                .into_iter()
                                .find(|role| free(*role))
                        });
                    let Some(role) = role else { continue };
                    let id = OutputId(udev.next_output_id);
                    match self.light_output(candidate, id, role, true) {
                        Ok(()) => {
                            changed = true;
                            reassign = true;
                        }
                        Err(error) => {
                            warn!(name = candidate.name, "cannot add DRM output: {error:#}");
                            retry = true;
                        }
                    }
                }
                if reassign {
                    self.apply_drm_roles_and_scales();
                }
            }
            Err(error) => {
                warn!(%error, "cannot scan DRM connectors");
                changed = self.expire_outputs(now);
                if changed {
                    self.apply_drm_roles_and_scales();
                }
                retry = true;
            }
        }
        if changed {
            self.cancel_gesture_silent();
            self.finish_output_change(&before);
        }
        let Backend::Udev(udev) = &mut self.backend else {
            unreachable!()
        };
        let interrupted = udev.screens.iter().any(|screen| !screen.is_connected());
        if interrupted || (retry && retries < MAX_RECOVERY_RETRIES) {
            match self.loop_handle.insert_source(
                Timer::from_duration(RECOVERY_RETRY_DELAY),
                move |_, _, state| {
                    if let Backend::Udev(udev) = &mut state.backend {
                        udev.connector_timer = None;
                    }
                    state.scan_outputs(retries.saturating_add(1));
                    TimeoutAction::Drop
                },
            ) {
                Ok(token) => udev.connector_timer = Some(token),
                Err(error) => warn!(%error, "cannot schedule another DRM connector scan"),
            }
        }
    }

    fn interrupt_output(&mut self, id: OutputId, now: Instant) {
        let Backend::Udev(udev) = &mut self.backend else {
            unreachable!()
        };
        let screen = udev
            .screens
            .iter_mut()
            .find(|screen| screen.id == id)
            .unwrap();
        if let (Some(feedback), Some(old)) = (&screen.feedback, screen.fed.take())
            && old.alive()
        {
            set_feedback(&old, &feedback.usual);
        }
        screen.scanout_stats.finish(&screen.name);
        screen.surface = None;
        screen.connection = Connection::Interrupted(now);
        screen.pacer.restart();
        for token in [screen.frame_timer.take(), screen.callback_timer.take()]
            .into_iter()
            .flatten()
        {
            self.loop_handle.remove(token);
        }
        info!(name = screen.name, "DRM output interrupted");
        let connected = udev.connected_screen_ids();
        let _ = self.redraw.take(id, &connected);
        self.withdraw_output(id);
    }

    fn expire_outputs(&mut self, now: Instant) -> bool {
        let Backend::Udev(udev) = &mut self.backend else {
            unreachable!()
        };
        let mut expired = Vec::new();
        udev.screens.retain(|screen| {
            if screen.connection.expired(now) {
                info!(name = screen.name, "DRM output removed after link loss");
                expired.push(screen.id);
                false
            } else {
                true
            }
        });
        for id in &expired {
            self.forget_output(*id);
        }
        !expired.is_empty()
    }

    fn light_output(
        &mut self,
        found: &Found,
        id: OutputId,
        role: OutputRole,
        new: bool,
    ) -> anyhow::Result<()> {
        let Backend::Udev(udev) = &mut self.backend else {
            unreachable!()
        };
        let scale = udev.scales.of(role);
        let (w, h) = found.mode.size();
        let size = scale.logical(ModelSize::new(i32::from(w), i32::from(h)));
        let info = ScreenInfo {
            id,
            role,
            rect: Rect::from_size(size),
            scale,
        };
        let (screen, output) = light(
            &mut udev.manager,
            &mut udev.renderer,
            found,
            &info,
            &udev.game,
        )?;
        if new {
            udev.next_output_id += 1;
            udev.screens.push(screen);
        } else {
            let known = udev
                .screens
                .iter_mut()
                .find(|screen| screen.id == id)
                .unwrap();
            *known = screen;
        }
        self.publish_output(info, output);
        Ok(())
    }

    pub fn configure_drm_outputs(&mut self, roles: &RoleConfig, scales: &ScaleConfig) {
        let Backend::Udev(udev) = &mut self.backend else {
            return;
        };
        udev.roles = roles.clone();
        if !self.scale_pinned {
            udev.scales = *scales;
        }
        let before = self.shell.screens.clone();
        self.apply_drm_roles_and_scales();
        if before != self.shell.screens {
            self.cancel_gesture_silent();
            self.finish_output_change(&before);
        }
    }

    fn apply_drm_roles_and_scales(&mut self) {
        let Backend::Udev(udev) = &self.backend else {
            unreachable!()
        };
        let mut known: Vec<_> = udev.screens.iter().collect();
        known.sort_by(|a, b| a.name.cmp(&b.name));
        let connected: Vec<_> = known
            .iter()
            .map(|screen| {
                let (w, h) = screen.mode.size();
                Connected {
                    name: screen.name.clone(),
                    size: ModelSize::new(i32::from(w), i32::from(h)),
                }
            })
            .collect();
        let assigned = assign_roles(&connected, &udev.roles);
        let roles: Vec<_> = known
            .iter()
            .zip(assigned)
            .map(|(screen, role)| (screen.id, role.expect("each known output has a role")))
            .collect();
        self.shell.desk.set_output_roles(&roles).unwrap();
        for ((id, role), connector) in roles.into_iter().zip(connected) {
            let scale = udev.scales.of(role);
            let size = scale.logical(connector.size);
            if let Some(screen) = self.shell.screens.iter_mut().find(|screen| screen.id == id) {
                screen.role = role;
                screen.scale = scale;
                screen.rect.w = size.w;
                screen.rect.h = size.h;
            }
        }
    }
}
