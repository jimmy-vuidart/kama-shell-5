//! Pointer input: motion (absolute and relative), pointer constraints
//! (locked or confined in games), focus under the pointer, buttons and the
//! wheel.

use super::*;

/// More than any desk has: the screens are copied without allocating.
pub(super) const MAX_SCREENS: usize = 8;

/// `point` is still on the surface that confines the pointer, and in the
/// region it confines it to. Asked a few dozen times per move of the mouse
/// along an edge: only the surface's own size is looked at.
pub(super) fn is_inside(hit: &Hit, region: Option<&RegionAttributes>, point: (f64, f64)) -> bool {
    let Some((surface, origin)) = hit.surface.as_ref() else {
        return false;
    };
    let size = smithay::backend::renderer::utils::with_renderer_surface_state(surface, |state| {
        state.surface_size()
    })
    .flatten();
    let local = Point::<f64, Logical>::from(point) - *origin;
    inside_surface(size, local) && region.is_none_or(|region| region.contains(local.to_i32_round()))
}

/// `local` (from the surface's corner) is on a surface of `size`.
pub(super) fn inside_surface(
    size: Option<smithay::utils::Size<i32, Logical>>,
    local: Point<f64, Logical>,
) -> bool {
    size.is_some_and(|size| {
        (0.0..f64::from(size.w)).contains(&local.x) && (0.0..f64::from(size.h)).contains(&local.y)
    })
}

impl State {
    /// A mouse moved by `delta`: the pointer moves from where it is, stays
    /// on the screens, and obeys the client that holds it. This is the path
    /// of the hardware backend.
    pub fn pointer_relative(
        &mut self,
        delta: Point<f64, Logical>,
        delta_unaccel: Point<f64, Logical>,
        time: InputTime,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let from = pointer.current_location();
        // Games read the distances, whether the pointer moves or not.
        let event = RelativeMotionEvent {
            delta,
            delta_unaccel,
            time,
        };
        // A game that locked the pointer (most shooters): it stays where it
        // is, under the same surface; nothing to look for.
        if self.locked(&pointer) {
            pointer.relative_motion(self, self.pointer_on.clone(), &event);
            pointer.frame(self);
            return;
        }
        let hit = self.hit_test(from);
        let hold = self.hold_at(&hit, from);
        pointer.relative_motion(self, hit.surface.clone(), &event);

        let mut wanted = from + delta;
        match hold {
            Some(Hold::Locked) => {
                pointer.frame(self);
                return;
            }
            Some(Hold::Confined(region)) => {
                let inside = |point| is_inside(&hit, region.as_ref(), point);
                wanted = confine((from.x, from.y), (wanted.x, wanted.y), inside).into();
            }
            None => {}
        }
        let (screens, count) = self.screen_rects();
        let location = cross((from.x, from.y), (wanted.x, wanted.y), &screens[..count]);
        let hit = self.pointer_moved(location.into(), time);
        self.refresh_constraint_with(hit);
    }

    /// The screens, without allocating: there are never more than a few.
    pub(super) fn screen_rects(&self) -> ([Rect; MAX_SCREENS], usize) {
        let mut rects = [Rect::default(); MAX_SCREENS];
        let mut count = 0;
        for (slot, screen) in rects.iter_mut().zip(&self.shell.screens) {
            *slot = screen.rect;
            count += 1;
        }
        (rects, count)
    }

    /// The surface under the pointer locked it, and the shell lets it.
    pub(super) fn locked(&self, pointer: &smithay::input::pointer::PointerHandle<State>) -> bool {
        if self.is_locked() || self.gesture.is_some() || self.screenshot_mode.is_some() {
            return false;
        }
        let Some(focus) = pointer.current_focus() else {
            return false;
        };
        if self
            .pointer_on
            .as_ref()
            .is_none_or(|(surface, _)| *surface != focus)
        {
            return false;
        }
        with_pointer_constraint(&focus, pointer, |constraint| {
            constraint.is_some_and(|constraint| {
                constraint.is_active() && matches!(&*constraint, PointerConstraint::Locked(_))
            })
        })
    }

    /// The pointer is asked to be at `location`: the nested window says
    /// where the host's pointer is. A client that holds the pointer keeps
    /// it; the distance travelled is still told, so that a game can be tried
    /// nested.
    pub fn pointer_absolute(&mut self, location: Point<f64, Logical>, time: InputTime) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let from = pointer.current_location();
        let hit = self.hit_test(from);
        let hold = self.hold_at(&hit, from);
        if let Some(last) = self.last_absolute.replace(location) {
            let delta = location - last;
            let event = RelativeMotionEvent {
                delta,
                delta_unaccel: delta,
                time,
            };
            pointer.relative_motion(self, hit.surface.clone(), &event);
        }

        let held = match hold {
            Some(Hold::Locked) => true,
            Some(Hold::Confined(region)) => {
                !is_inside(&hit, region.as_ref(), (location.x, location.y))
            }
            None => false,
        };
        if held {
            pointer.frame(self);
            return;
        }
        let hit = self.pointer_moved(location, time);
        self.refresh_constraint_with(hit);
    }

    /// How the client under the pointer holds it, if it does. A shell
    /// gesture in progress is never held back.
    pub(super) fn hold_at(&self, hit: &Hit, location: Point<f64, Logical>) -> Option<Hold> {
        if self.is_locked() || self.gesture.is_some() || self.screenshot_mode.is_some() {
            return None;
        }
        let pointer = self.seat.get_pointer()?;
        let (surface, origin) = hit.surface.as_ref()?;
        let local = (location - *origin).to_i32_round::<i32>();
        with_pointer_constraint(surface, &pointer, |constraint| {
            let constraint = constraint?;
            let applies = constraint.is_active()
                && constraint
                    .region()
                    .is_none_or(|region| region.contains(local));
            if !applies {
                return None;
            }
            Some(match &*constraint {
                PointerConstraint::Locked(_) => Hold::Locked,
                PointerConstraint::Confined(confined) => Hold::Confined(confined.region().cloned()),
            })
        })
    }

    /// Lets the client under the pointer hold it, if it asked to: its
    /// window has the focus, the pointer is on its surface, and the user did
    /// not free the pointer from it.
    pub fn refresh_constraint(&mut self) {
        let hit = self.hit_test(self.pointer_location());
        self.refresh_constraint_with(Some(hit));
    }

    /// [`Self::refresh_constraint`], with what is under the pointer already
    /// known (`None`: nothing for a client, during a shell drag).
    pub(super) fn refresh_constraint_with(&mut self, hit: Option<Hit>) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let location = pointer.current_location();
        let Some(Hit {
            window,
            surface: Some((surface, origin)),
            ..
        }) = hit
        else {
            return;
        };
        let local = (location - origin).to_i32_round::<i32>();
        // `None`: no constraint waiting on this surface, nothing to say.
        let waiting = with_pointer_constraint(&surface, &pointer, |constraint| {
            constraint.map(|constraint| {
                let in_region = constraint
                    .region()
                    .is_none_or(|region| region.contains(local));
                (constraint.is_active(), in_region)
            })
        });
        let Some((false, in_region)) = waiting else {
            return;
        };
        let refusal = if self.is_locked() {
            Some("session locked")
        } else if self.pointer_freed.is_some() {
            Some("pointer freed by the shell modifier")
        } else if self.gesture.is_some() {
            Some("shell gesture in progress")
        } else if window.is_none() {
            Some("surface is not a window")
        } else if self.shell.desk.focused() != window {
            Some("window does not have the focus")
        } else if pointer.current_focus().as_ref() != Some(&surface) {
            Some("pointer focus is another surface")
        } else if !in_region {
            Some("pointer outside the constraint region")
        } else {
            None
        };
        if let Some(reason) = refusal {
            if self.constraint_refusal != Some(reason) {
                info!(?window, surface = ?surface.id(), reason, "pointer constraint left inactive");
                self.constraint_refusal = Some(reason);
            }
            return;
        }
        self.constraint_refusal = None;
        info!(?window, "pointer held by its window");
        with_pointer_constraint(&surface, &pointer, |constraint| {
            if let Some(constraint) = constraint {
                constraint.activate();
            }
        });
    }

    /// The user tapped the shell modifier: the game under the pointer lets
    /// go of it, until the next click in that window.
    pub fn free_pointer(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let location = pointer.current_location();
        let hit = self.hit_test(location);
        let Some(window) = hit.window else {
            return;
        };
        // Where the client says its own cursor was, if it locked the pointer.
        let mut shown_at = None;
        let held = hit.surface.as_ref().is_some_and(|(surface, origin)| {
            with_pointer_constraint(surface, &pointer, |constraint| match constraint {
                Some(constraint) if constraint.is_active() => {
                    if let PointerConstraint::Locked(locked) = &*constraint {
                        shown_at = locked.cursor_position_hint().map(|hint| *origin + hint);
                    }
                    constraint.deactivate();
                    true
                }
                _ => false,
            })
        });
        let anchored = self
            .shell
            .by_id(window)
            .is_some_and(|managed| managed.geometry.anchored);
        if !(held || anchored) {
            return;
        }
        info!(?window, held, "pointer freed from its window");
        self.pointer_freed = Some(window);
        if let Some(location) = shown_at {
            self.pointer_moved(location, InputTime::now());
        }
        self.queue_redraw();
    }

    /// Where `surface` is in the global space, if the pointer is on it.
    pub fn surface_origin_under_pointer(&self, surface: &WlSurface) -> Option<Point<f64, Logical>> {
        let (under, origin) = self.hit_test(self.pointer_location()).surface?;
        (under == *surface).then_some(origin)
    }

    /// Looks again at what is under the pointer when a panel drew: it may
    /// have grown or shrunk under it. Nothing is said to clients unless the
    /// surface under the pointer is another one.
    pub fn refresh_pointer_focus_over_panels(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let under = self.hit_test(pointer.current_location()).surface;
        if pointer.current_focus() != under.map(|(surface, _)| surface) {
            self.refresh_pointer_focus();
        }
    }

    /// Moves the pointer to `location`, clamped inside the screens, after
    /// screens changed position or role.
    pub fn relocate_pointer(&mut self, location: Point<f64, Logical>) {
        let rects: Vec<Rect> = self.shell.screens.iter().map(|s| s.rect).collect();
        let (x, y) = crate::outputs::constrain((location.x, location.y), &rects);
        self.last_absolute = None;
        let location = (x, y).into();
        if self.keep_locked_pointer(location) {
            return;
        }
        self.pointer_moved(location, InputTime::now());
        self.refresh_constraint();
    }

    /// Carry a game's pointer along with its surface without sending an
    /// absolute motion to a client that is reading relative events.
    fn keep_locked_pointer(&mut self, location: Point<f64, Logical>) -> bool {
        let Some(pointer) = self.seat.get_pointer() else {
            return false;
        };
        if !self.locked(&pointer) {
            return false;
        }
        let surface = self.hit_test(location).surface;
        if !surface
            .as_ref()
            .zip(self.pointer_on.as_ref())
            .is_some_and(|((under, _), (locked, _))| under == locked)
        {
            return false;
        }
        pointer.set_location(location);
        self.pointer_on = surface;
        true
    }

    /// Looks again at what is under the pointer, after windows moved without
    /// it moving.
    pub fn refresh_pointer_focus(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if pointer.is_grabbed() || self.gesture.is_some() {
            return;
        }
        let location = pointer.current_location();
        if self.keep_locked_pointer(location) {
            return;
        }
        self.pointer_moved(location, InputTime::now());
        self.refresh_constraint();
    }

    /// Delivers the current pointer location to whichever grab or surface sits
    /// under it right now (used when handing off into a `DnDGrab`).
    pub(crate) fn notify_pointer_position(&mut self) {
        if let Some(pointer) = self.seat.get_pointer() {
            let _ = self.pointer_moved(pointer.current_location(), InputTime::now());
        }
    }

    /// Returns what is under the pointer for clients, when the shell does
    /// not hold it.
    pub(super) fn pointer_moved(
        &mut self,
        location: Point<f64, Logical>,
        time: InputTime,
    ) -> Option<Hit> {
        let pointer = self.seat.get_pointer()?;
        if self.is_locked() {
            let from = pointer.current_location();
            let surface = self.lock_surface_under(location);
            self.hover = None;
            if surface.is_none() && !pointer.is_grabbed() {
                self.set_cursor(CursorImageStatus::Named(CursorIcon::Default));
            }
            self.pointer_on.clone_from(&surface);
            pointer.motion(
                self,
                surface,
                &MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            pointer.frame(self);
            self.sync_keyboard_focus();
            for point in [from, location] {
                match self.shell.screen_at(model_point(point)) {
                    Some(screen) => {
                        let id = screen.id;
                        self.queue_redraw_on(id);
                    }
                    None => self.queue_redraw(),
                }
            }
            return None;
        }
        if let Some(ScreenshotMode::DraggingRegion { start, .. }) = self.screenshot_mode {
            self.screenshot_mode = Some(ScreenshotMode::DraggingRegion {
                start,
                current: location,
            });
            self.set_cursor(CursorImageStatus::Named(CursorIcon::Crosshair));
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            pointer.frame(self);
            self.queue_redraw();
            self.pointer_on = None;
            return None;
        } else if self.screenshot_mode == Some(ScreenshotMode::SelectingRegion) {
            self.set_cursor(CursorImageStatus::Named(CursorIcon::Crosshair));
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            pointer.frame(self);
            self.queue_redraw();
            self.pointer_on = None;
            return None;
        }
        let from = pointer.current_location();
        self.advance_gesture(location);
        // While the shell drags a window, clients see no pointer at all.
        let dragging = matches!(
            self.gesture,
            Some(Gesture::Moving { .. } | Gesture::MovingScreen { .. } | Gesture::Resizing { .. })
        );
        let hit = if dragging {
            Hit::default()
        } else {
            self.hit_test(location)
        };

        self.hover = hit.window.zip(hit.button);
        // Freed from a window, the pointer is free until it leaves it.
        if self.pointer_freed.is_some() && self.pointer_freed != hit.window {
            self.pointer_freed = None;
        }
        // Over the shell's own chrome (or during a shell drag, even when a CSD
        // client holds an implicit button grab) no client sets the cursor: it
        // shows what a press would grab or the drag in progress.
        if hit.surface.is_none() && (!pointer.is_grabbed() || dragging) {
            let shape = match self.gesture {
                Some(Gesture::Resizing { edges, .. }) => edges.cursor(),
                Some(Gesture::MovingScreen { .. }) => CursorIcon::Grabbing,
                Some(_) => CursorIcon::Default,
                None => hit.resize.map_or(CursorIcon::Default, Edges::cursor),
            };
            self.set_cursor(CursorImageStatus::Named(shape));
        }

        self.pointer_on.clone_from(&hit.surface);
        pointer.motion(
            self,
            hit.surface.clone(),
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);

        // Rule 7 sends new windows to the side screen used last.
        if let Some(screen) = self.pointer_screen() {
            self.shell.desk.note_output_used(screen.id);
        }
        // The pointer itself may have to be redrawn, and so may a hover:
        // on the screens it left and reached. The drop zones show on every
        // screen.
        if self.dnd_visual.is_some() || matches!(self.gesture, Some(Gesture::MovingScreen { .. })) {
            self.queue_redraw();
        } else {
            for point in [from, location] {
                match self.shell.screen_at(model_point(point)) {
                    Some(screen) => {
                        let id = screen.id;
                        self.queue_redraw_on(id);
                    }
                    None => self.queue_redraw(),
                }
            }
        }
        (!dragging).then_some(hit)
    }

    pub(super) fn pointer_button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let location = pointer.current_location();
        let point = model_point(location);
        let handled = match state {
            ButtonState::Pressed if !pointer.is_grabbed() && self.gesture.is_none() => {
                self.share_press(point, button, button == BTN_LEFT)
            }
            ButtonState::Released => self.share_release(point, button),
            _ => false,
        };
        if handled {
            return;
        }
        if self.is_locked() {
            let serial = SERIAL_COUNTER.next_serial();
            if state == ButtonState::Pressed {
                self.sync_keyboard_focus();
            }
            pointer.button(
                self,
                &ButtonEvent {
                    button,
                    state,
                    serial,
                    time,
                },
            );
            pointer.frame(self);
            return;
        }
        if let Some(mode) = self.screenshot_mode {
            match (state, button) {
                (ButtonState::Pressed, BTN_RIGHT) => {
                    self.screenshot_mode = None;
                    self.screenshot_freeze = None;
                    self.redraw_whole();
                    self.refresh_pointer_focus();
                    self.queue_redraw();
                }
                (ButtonState::Pressed, BTN_LEFT) => {
                    self.screenshot_mode = Some(ScreenshotMode::DraggingRegion {
                        start: location,
                        current: location,
                    });
                    self.queue_redraw();
                }
                (ButtonState::Released, BTN_LEFT) => {
                    if let ScreenshotMode::DraggingRegion { start, .. } = mode {
                        let p1 = model_point(start);
                        let p2 = model_point(location);
                        let x = p1.x.min(p2.x);
                        let y = p1.y.min(p2.y);
                        let w = (p1.x - p2.x).abs();
                        let h = (p1.y - p2.y).abs();
                        if w >= 4 && h >= 4 {
                            self.screenshot_mode = None;
                            let freeze = self.screenshot_freeze.take();
                            self.redraw_whole();
                            self.refresh_pointer_focus();
                            self.queue_redraw();
                            let rect = Rect::new(x, y, w, h);
                            if let Err(error) =
                                crate::screenshot::save_frozen_region(self, freeze, rect)
                            {
                                warn!(%error, "cannot capture region screenshot");
                            }
                        } else {
                            self.screenshot_mode = Some(ScreenshotMode::SelectingRegion);
                            self.queue_redraw();
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        let serial = SERIAL_COUNTER.next_serial();
        let was_grabbed = pointer.is_grabbed();
        let mut for_clients = true;
        let mut ended_screen_drag = false;
        self.keys.mod_tap.disturb();
        self.keys.layout_chord.disturb();
        if state == ButtonState::Pressed {
            // A click gives the pointer back to the game it was freed from.
            self.pointer_freed = None;
        }

        match state {
            // During a grab (a popup menu, a drag) clicks belong to the grab.
            ButtonState::Pressed if !was_grabbed => {
                let hit = self.hit_test(location);
                let hit_ns = hit.panel.as_ref().map(|panel| panel.namespace());
                if crate::panels::click_dismisses_dock_panels(
                    self.has_dismissible_dock_panel(),
                    hit_ns,
                ) {
                    self.dismiss_dock_panels();
                }
                if let Some(window) = hit.window {
                    self.focus_window(window);
                }
                // A click on a panel that accepts the keyboard gives it to
                // that panel; a click on a window takes it back.
                if hit.panel.is_some() || hit.window.is_some() {
                    self.panel_focus = hit.panel.clone();
                    self.sync_keyboard_focus();
                }
                if button == BTN_LEFT {
                    for_clients = !self.start_gesture(&hit, location);
                    self.swallowed_press = !for_clients;
                }
            }
            ButtonState::Released if button == BTN_LEFT => {
                match self.gesture.take() {
                    // A click counts when it ends on the button it began on.
                    Some(Gesture::Pressed {
                        window,
                        button: Some(pressed),
                        ..
                    }) => {
                        let hit = self.hit_test(location);
                        if hit.window.zip(hit.button) == Some((window, pressed)) {
                            self.click_titlebar_button(window, pressed);
                        }
                    }
                    Some(Gesture::MovingScreen { window }) => {
                        ended_screen_drag = true;
                        self.set_cursor(CursorImageStatus::Named(CursorIcon::Default));
                        self.drop_on_screen(window, location);
                    }
                    // The client drew during the drag without the frame
                    // following: settle on what it has now.
                    Some(Gesture::Resizing { window, .. }) => {
                        let surface = self
                            .shell
                            .by_id(window)
                            .and_then(|managed| managed.window.wl_surface())
                            .map(|surface| surface.into_owned());
                        if let Some(surface) = surface {
                            self.follow_client_size(&surface);
                        }
                        // What the drag held back (sizes, the shell's state)
                        // goes out now.
                        self.apply_arrangement();
                    }
                    Some(Gesture::Moving { .. }) => self.apply_arrangement(),
                    Some(Gesture::Pressed { .. }) | None => {}
                }
                for_clients = !std::mem::take(&mut self.swallowed_press);
                self.queue_redraw();
            }
            _ => {}
        }

        if for_clients {
            pointer.button(
                self,
                &ButtonEvent {
                    button,
                    state,
                    serial,
                    time,
                },
            );
            pointer.frame(self);
        }
        // If a popup grab just ended because the user clicked outside the
        // popup (for example on another screen while the launcher was also
        // open), close the dock's overlay too and focus what was clicked.
        if state == ButtonState::Pressed && was_grabbed && !pointer.is_grabbed() {
            let hit = self.hit_test(location);
            let hit_ns = hit.panel.as_ref().map(|panel| panel.namespace());
            if crate::panels::click_dismisses_dock_panels(self.has_dismissible_dock_panel(), hit_ns)
            {
                self.dismiss_dock_panels();
                if let Some(window) = hit.window {
                    self.focus_window(window);
                }
                if hit.panel.is_some() || hit.window.is_some() {
                    self.panel_focus = hit.panel.clone();
                    self.sync_keyboard_focus();
                }
            }
        }
        if state == ButtonState::Pressed {
            self.refresh_constraint();
        } else if ended_screen_drag {
            self.refresh_pointer_focus();
        } else {
            self.refresh_pointer_focus_over_panels();
        }
    }

    pub(super) fn on_axis<I: InputBackend>(&mut self, event: I::PointerAxisEvent) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let source = event.source();
        let mut frame = AxisFrame::new(event.time()).source(source);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let discrete = event.amount_v120(axis);
            let amount = event
                .amount(axis)
                .unwrap_or_else(|| discrete.unwrap_or(0.0) * 15.0 / 120.0);
            if amount != 0.0 {
                frame = frame.value(axis, amount);
                if let Some(discrete) = discrete {
                    frame = frame.v120(axis, discrete as i32);
                }
            }
            if source == AxisSource::Finger && event.amount(axis) == Some(0.0) {
                frame = frame.stop(axis);
            }
        }
        pointer.axis(self, frame);
        pointer.frame(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_confined_pointer_stays_on_its_surface() {
        let size = Some((800, 600).into());
        assert!(inside_surface(size, (0.0, 0.0).into()));
        assert!(inside_surface(size, (799.5, 599.5).into()));
        assert!(!inside_surface(size, (800.0, 10.0).into()));
        assert!(!inside_surface(size, (-0.5, 10.0).into()));
        // A surface that has not drawn holds nothing.
        assert!(!inside_surface(None, (1.0, 1.0).into()));
    }

    #[test]
    fn confining_along_an_edge_stays_inside() {
        let size = Some((800, 600).into());
        let inside = |(x, y): (f64, f64)| inside_surface(size, (x, y).into());
        let (x, y) = confine((790.0, 300.0), (850.0, 320.0), inside);
        assert!(inside((x, y)));
        assert!(x >= 790.0 && y > 300.0);
    }
}
