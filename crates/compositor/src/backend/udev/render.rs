//! Drawing the screens that are due: the scene shared by a batch of
//! screens, one frame per screen handed to DRM, and the end of each frame
//! cycle (the decisions themselves are in `backend::pacing`).

use super::*;

/// Per-batch scene data shared across every output rendered in one `redraw_screens`
/// cycle so `refresh_chrome`, `refresh_switcher`, `panels` and `wallpapers` run once.
pub(super) struct FrameScene {
    locked: bool,
    lock_surfaces: Vec<(WlSurface, Rect)>,
    overlay: Vec<crate::render::scene::Shape>,
    overlay_alpha: f32,
    share_panels: Vec<crate::screencast::SharePanel>,
    switcher: Option<crate::render::scene::SwitcherPanel>,
    panels: Vec<crate::panels::Panel>,
    wallpapers: Vec<(MemoryRenderBuffer, Rect)>,
    freeze: Vec<(MemoryRenderBuffer, Rect)>,
    pointer: smithay::utils::Point<f64, smithay::utils::Logical>,
    now: Instant,
}

impl State {
    pub(super) fn prepare_frame_scene(&mut self, all_due_anchored: bool) -> FrameScene {
        let locked = self.is_locked();
        let pointer = self.pointer_location();
        let now = Instant::now();
        let empty = |locked, lock_surfaces| FrameScene {
            locked,
            lock_surfaces,
            overlay: Vec::new(),
            overlay_alpha: 0.0,
            share_panels: Vec::new(),
            switcher: None,
            panels: Vec::new(),
            wallpapers: Vec::new(),
            freeze: Vec::new(),
            pointer,
            now,
        };
        if locked {
            return empty(true, self.lock_surfaces_to_render());
        }
        self.flush_configures();
        self.caches
            .panel_glass
            .retain(|(surface, _), _| surface.is_alive());
        let any_unanchored = self
            .outputs
            .iter()
            .any(|screen| !self.is_anchored(screen.id));
        // Fast path when only a game screen is due and another screen holds the shell.
        if all_due_anchored
            && any_unanchored
            && self.switcher.is_none()
            && self.screenshot_mode.is_none()
            && self.gesture.is_none()
            && self.overlay_since.is_none()
        {
            return empty(false, Vec::new());
        }
        self.shell
            .refresh_chrome(&mut self.painter, &self.theme, self.hover);
        self.refresh_switcher();
        let overlay = self.overlay();
        let overlay_alpha = self.overlay_alpha(!overlay.is_empty());
        let accent = self.theme.accent;
        let switcher = self
            .switcher
            .as_ref()
            .and_then(|switcher| switcher.panel(self.switcher_look(switcher.rect), accent));
        let panels = self.panels();
        let wallpapers = self.active_wallpapers();
        let freeze = self.active_freeze();
        FrameScene {
            locked: false,
            lock_surfaces: Vec::new(),
            overlay,
            overlay_alpha,
            share_panels: self.share_panels(),
            switcher,
            panels,
            wallpapers,
            freeze,
            pointer,
            now,
        }
    }

    pub(super) fn redraw_one_screen(&mut self, index: usize) {
        let anchored = match &self.backend {
            Backend::Udev(udev) => udev
                .screens
                .get(index)
                .is_some_and(|screen| self.is_anchored(screen.id)),
            Backend::Winit(_) => return,
        };
        let scene = self.prepare_frame_scene(anchored);
        let rendered = self.render_screen(index, &scene);
        if rendered && !scene.locked {
            self.keep_animating();
        }
    }

    pub(super) fn connected_screen_ids(&self) -> Vec<OutputId> {
        match &self.backend {
            Backend::Udev(udev) => udev.connected_screen_ids(),
            Backend::Winit(_) => Vec::new(),
        }
    }

    /// Draws the screens that are due. Called after each batch of events.
    pub fn redraw_screens(&mut self) {
        let Backend::Udev(udev) = &self.backend else {
            return;
        };
        if !udev.can_draw() || !self.redraw.any() {
            return;
        }
        // Only the connected screens asked for, and among them the screens of
        // games first: their frame must not wait for the blur of another
        // screen. A screen still showing its last frame draws once it is done.
        let mut due: Vec<(bool, usize)> = udev
            .screens
            .iter()
            .enumerate()
            .filter(|(_, screen)| {
                screen.surface.is_some()
                    && should_draw_screen(
                        udev.active,
                        screen.connection,
                        screen.pacer.is_idle(),
                        self.redraw.is_due(screen.id),
                    )
            })
            .map(|(index, screen)| (!self.is_anchored(screen.id), index))
            .collect();
        if due.is_empty() {
            self.popups.cleanup();
            return;
        }
        due.sort_by_key(|(not_a_game, _)| *not_a_game);
        let all_due_anchored = due.iter().all(|(not_a_game, _)| !*not_a_game);
        let scene = self.prepare_frame_scene(all_due_anchored);
        let mut rendered_any = false;
        for (_, index) in due {
            rendered_any |= self.render_screen(index, &scene);
        }
        if rendered_any && !scene.locked {
            self.keep_animating();
        }
        self.popups.cleanup();
    }

    /// Draws one screen and sends the frame on its way. Returns `true` when
    /// a frame was actually built/submitted for the screen.
    pub(super) fn render_screen(&mut self, index: usize, scene: &FrameScene) -> bool {
        let (id, connected) = {
            let Backend::Udev(udev) = &self.backend else {
                return false;
            };
            let Some(screen) = udev.screens.get(index) else {
                return false;
            };
            if !screen.is_connected() {
                return false;
            }
            (screen.id, udev.connected_screen_ids())
        };
        if let Some(true) = self.redraw.take(id, &connected) {
            // What damage tracking cannot see: the next frame is drawn
            // whole. Forgetting the buffers' ages is enough; they stay.
            if let Backend::Udev(udev) = &self.backend
                && let Some(surface) = &udev.screens[index].surface
            {
                surface.with_compositor(|compositor| compositor.reset_buffer_ages());
            }
        }
        let locked = scene.locked;
        let scale = self.shell.scale_of(id);
        let cursor = self.cursor(true, scale);
        let dnd_icon = (!locked).then(|| self.dnd_cursor(scale)).flatten();
        let splash = self
            .shell
            .screen(id)
            .map(|info| info.rect)
            .filter(|_| !locked)
            .and_then(|view| self.splash_layer(view));
        let Backend::Udev(udev) = &mut self.backend else {
            return false;
        };
        let Some(screen) = udev.screens.get_mut(index) else {
            return false;
        };
        if !screen.is_connected() {
            return false;
        }
        let Some(view) = self.shell.screen(screen.id).map(|info| info.rect) else {
            return false;
        };
        let scale = scale.get();

        let mut elements = if locked {
            scene::build_locked(
                &mut udev.renderer,
                view,
                scale,
                &scene.lock_surfaces,
                cursor,
            )
        } else {
            scene::build(
                &mut udev.renderer,
                &udev.shaders,
                &mut self.shell,
                &self.theme,
                Layers {
                    view,
                    scale,
                    overlay: &scene.overlay,
                    panel: scene.switcher.as_ref(),
                    panel_shapes: &mut self.caches.switcher_shapes,
                    panels: &scene.panels,
                    cursor,
                    share_panels: &scene.share_panels,
                    capture_output: None,
                    dnd_icon,
                    wallpapers: &scene.wallpapers,
                    freeze: &scene.freeze,
                    glass: &self.glass,
                    panel_glass: &mut self.caches.panel_glass,
                    bar_glass: &mut self.caches.bar_glass,
                    drop_glass: &mut self.caches.drop_glass,
                    bar_shadow: &mut self.caches.bar_shadow,
                    overlay_shapes: &mut self.caches.overlay_shapes,
                    overlay_alpha: scene.overlay_alpha,
                    panel_motion: PanelAnimation {
                        motions: &mut self.caches.panel_motions,
                        ghosts: &mut self.caches.panel_ghosts,
                        pace: self.pace,
                        pointer: scene.pointer,
                        now: scene.now,
                        splash: splash.as_ref().map(|layer| layer.look),
                    },
                    splash: splash.as_ref(),
                },
            )
        };
        if let Some(feedback) = self.lock.feedback()
            && let Some(element) =
                scene::session_feedback(&mut udev.renderer, feedback, view, scale)
        {
            elements.insert(0, element);
        }
        let Screen {
            id,
            crtc,
            surface: Some(surface),
            pacer,
            frame_timer,
            callback_timer,
            frame,
            boost,
            vrr_on,
            feedback,
            fed,
            cursor_plane,
            ..
        } = screen
        else {
            return false;
        };
        let id = *id;
        let crtc = *crtc;
        let frame_duration = *frame;
        // Game mode: a screen held by a fullscreen window may show the
        // buffer of that window as it is, and follow its pace. Every other
        // screen is composited, as it always was. While locked, direct
        // scanout and VRR are bypassed so the lock surface / black screen is
        // always composited.
        let anchored = !locked
            && self
                .shell
                .desk
                .screen(id)
                .is_some_and(|model| model.anchored().is_some());
        // The game hears which buffers the screen shows as they are; a
        // window that stopped being the game hears the usual again.
        let game = self
            .shell
            .desk
            .screen(id)
            .and_then(|model| model.anchored())
            .and_then(|window| self.shell.by_id(window))
            .and_then(|managed| managed.window.wl_surface())
            .map(|surface| surface.into_owned())
            .filter(|_| !locked && boost.scanout(true));
        if *fed != game {
            if let Some(feedback) = feedback {
                if let Some(old) = fed.take().filter(|old| old.alive()) {
                    set_feedback(&old, &feedback.usual);
                }
                if let Some(new) = &game {
                    set_feedback(new, &feedback.scanout);
                }
            }
            *fed = game;
        }
        let wants_vrr = !locked && boost.vrr(anchored);
        if wants_vrr != *vrr_on {
            let switched = surface.with_compositor(|compositor| compositor.use_vrr(wants_vrr));
            match switched {
                Ok(()) => {
                    info!(?crtc, on = wants_vrr, "variable refresh rate switched");
                    *vrr_on = wants_vrr;
                }
                Err(error) => {
                    // Not asked again: the screen keeps its fixed rate.
                    boost.vrr_failed();
                    *vrr_on = false;
                    warn!(?crtc, %error, "the driver refused the variable refresh rate: left off");
                }
            }
        }

        // Around a game (and while locked) the screen is solid black.
        let clear = if locked || anchored {
            [0.0, 0.0, 0.0, 1.0]
        } else {
            self.theme.backdrop.premultiplied()
        };
        let scanout = !locked && boost.scanout(anchored) && self.screenshot_mode.is_none();
        // The game's buffer on the primary plane whatever its format (10
        // bits, with alpha…), and the pointer on the cursor plane, so that a
        // game showing a pointer is still shown as it is. Whatever the
        // driver refuses is composited instead.
        let flags = frame_flags(scanout, *cursor_plane);
        let mut draw = |flags| {
            surface
                .render_frame(&mut udev.renderer, &elements, clear, flags)
                .map(|frame| {
                    let direct = matches!(frame.primary_element, PrimaryPlaneElement::Element(_));
                    (frame.is_empty, direct)
                })
                .map_err(|error| error.to_string())
        };
        let mut rendered = draw(flags);
        let mut gave_up = false;
        if let (Err(error), false) = (&rendered, flags.is_empty()) {
            // Whatever went wrong, the composited path is known to work.
            warn!(
                ?crtc,
                error, scanout, "a frame with planes failed: this screen is composited from now on"
            );
            rendered = draw(FrameFlags::empty());
            if scanout {
                gave_up = boost.scanout_failed();
            }
            if rendered.is_ok() && std::mem::take(cursor_plane) {
                gave_up = true;
            }
        }
        let direct = matches!(rendered, Ok((_, true)));
        match boost.frame_shown(anchored, direct) {
            Some(FrameNote::Direct) => {
                info!(
                    ?crtc,
                    "direct scanout: the buffer of the game is shown as it is"
                );
            }
            Some(FrameNote::Composited) => info!(
                ?crtc,
                elements = elements.len(),
                "direct scanout not possible for this frame: composited \
                 (more than one element means something else is on the screen, \
                 one element that the driver or the buffer format did not allow it)"
            ),
            None => {}
        }
        let queued = match rendered {
            Ok((true, _)) => Ok(false),
            Ok((false, _)) => surface
                .queue_frame(())
                .map(|()| true)
                .map_err(|error| error.to_string()),
            Err(error) => Err(error),
        };
        if matches!(queued, Ok(true)) {
            for panel in &scene.share_panels {
                panel.presented_in(view);
            }
        }
        if queued.is_err() && direct && boost.scanout_failed() {
            warn!(
                ?crtc,
                "a directly shown frame was refused: this screen is composited from now on"
            );
            gave_up = true;
        }
        // A frame that fails while the refresh rate follows the game: the
        // fixed rate is known to work, and comes back with the next frame.
        if queued.is_err() && *vrr_on && boost.vrr_failed() {
            warn!(
                ?crtc,
                "a frame failed with the variable refresh rate on: it is turned off for good"
            );
            gave_up = true;
        }
        if gave_up {
            // Start again from clean buffers, with the next frame.
            surface.reset_buffers();
            self.redraw.whole(id);
        }

        let outcome = match &queued {
            Ok(true) => Outcome::Sent,
            Ok(false) => Outcome::Unchanged,
            Err(_) => Outcome::Failed,
        };
        let after = pacer.rendered(outcome, anchored, locked);
        if let (Err(error), true) = (&queued, after.log_failure) {
            // Said once, then every few seconds: a broken screen must not
            // flood the log.
            warn!(?crtc, error, "cannot draw a frame");
        }
        // After a failure, another try follows this frame's time.
        if after.retry {
            self.redraw.screen(id);
        }
        if after.callback_timer {
            // Clients still hear, a refresh later, that a frame went by.
            if callback_timer.is_none() {
                let timer = Timer::from_duration(frame_duration);
                let armed = self.loop_handle.insert_source(timer, move |_, _, state| {
                    state.frame_went_by(crtc);
                    TimeoutAction::Drop
                });
                match armed {
                    Ok(token) => *callback_timer = Some(token),
                    Err(error) => error!(%error, "cannot arm a frame timer"),
                }
            }
            return true;
        }
        if let Some(confirm_locked) = after.end_timer {
            // Nothing went to the screen, so nothing will come back from it:
            // a timer ends this frame instead.
            if let Some(old) = frame_timer.take() {
                self.loop_handle.remove(old);
            }
            let timer = Timer::from_duration(frame_duration);
            let armed = self.loop_handle.insert_source(timer, move |_, _, state| {
                state.frame_timer_fired(crtc, confirm_locked);
                TimeoutAction::Drop
            });
            match armed {
                Ok(token) => *frame_timer = Some(token),
                Err(error) => {
                    error!(%error, "cannot arm a frame timer");
                    pacer.timer_failed();
                }
            }
        }
        true
    }

    /// The screen showed the frame that was queued.
    pub(super) fn frame_shown(&mut self, crtc: crtc::Handle) {
        let outcome = if let Backend::Udev(udev) = &mut self.backend {
            let screen = udev
                .screens
                .iter_mut()
                .find(|screen| screen.crtc == crtc && screen.is_connected());
            if let Some(screen) = screen {
                if let Some(surface) = &screen.surface {
                    if !screen.shown {
                        screen.shown = true;
                        crate::startup::reached(&format!("first frame shown on {}", screen.name));
                    }
                    let submitted = match surface.frame_submitted() {
                        Ok(Some(_)) => true,
                        Ok(None) => false,
                        Err(error) => {
                            debug!(?crtc, %error, "frame not acknowledged");
                            false
                        }
                    };
                    Some(screen.pacer.presented(submitted))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(presented_locked) = outcome {
            self.frame_done(crtc, presented_locked);
        }
    }

    /// The fallback/retry timer armed when no frame was sent to DRM fired.
    pub(super) fn frame_timer_fired(&mut self, crtc: crtc::Handle, presented_locked: bool) {
        if let Backend::Udev(udev) = &mut self.backend
            && let Some(screen) = udev
                .screens
                .iter_mut()
                .find(|screen| screen.crtc == crtc && screen.is_connected())
        {
            screen.frame_timer = None;
        }
        self.frame_done(crtc, presented_locked);
    }

    /// A refresh went by on a game's screen that drew nothing new: clients
    /// may draw again. The screen did not wait for it.
    pub(super) fn frame_went_by(&mut self, crtc: crtc::Handle) {
        let Backend::Udev(udev) = &mut self.backend else {
            return;
        };
        let Some(screen) = udev
            .screens
            .iter_mut()
            .find(|screen| screen.crtc == crtc && screen.is_connected())
        else {
            return;
        };
        screen.callback_timer = None;
        if !screen.is_connected() {
            return;
        }
        let id = screen.id;
        self.send_frame_callbacks(Some(id));
    }

    /// A frame cycle ended: clients may draw again, and a redraw asked in
    /// the meantime starts now.
    pub(super) fn frame_done(&mut self, crtc: crtc::Handle, presented_locked: bool) {
        let Backend::Udev(udev) = &mut self.backend else {
            return;
        };
        let Some(index) = udev
            .screens
            .iter()
            .position(|screen| screen.crtc == crtc && screen.is_connected())
        else {
            return;
        };
        let powered = udev.can_draw();
        let screen = &mut udev.screens[index];
        screen.pacer.stop();
        let id = screen.id;
        let can_draw = powered && screen.is_connected();

        if presented_locked {
            self.lock_frame_presented(Some(id));
        }
        self.send_frame_callbacks(Some(id));
        if can_draw && self.redraw.is_due(id) {
            self.redraw_one_screen(index);
        }
    }
}
