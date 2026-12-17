//! Gestures of the shell under the pointer: moving and resizing floating
//! windows, dragging a window to another screen, title bar buttons, and
//! cancelling a gesture.

use super::*;

/// Where the pointer holds a window that went from `was` to `now` wide,
/// when it held it at `grab` from its left edge: at the same share of its
/// width.
pub(super) fn held_at(grab: f64, was: i32, now: i32) -> f64 {
    if was == now || was <= 0 {
        return grab;
    }
    grab * f64::from(now) / f64::from(was)
}

impl State {
    /// Lets the gesture in progress react to the pointer moving.
    pub(super) fn advance_gesture(&mut self, location: Point<f64, Logical>) {
        let beyond = |at: Point<f64, Logical>, threshold: f64| {
            let travelled = (location - at).to_i32_round::<i32>();
            f64::from(travelled.x.pow(2) + travelled.y.pow(2)).sqrt() > threshold
        };
        match self.gesture {
            Some(Gesture::Pressed {
                window,
                at,
                button: None,
                drag: Drag::Move,
            }) if beyond(at, DRAG_THRESHOLD) => self.start_moving(window, at, location),
            Some(Gesture::Pressed {
                window,
                at,
                button: None,
                drag: Drag::MoveScreen,
            }) if beyond(at, MOVE_SCREEN_THRESHOLD) => {
                if !self.shell.desk.screen_drop_zones(window).is_empty() {
                    self.gesture = Some(Gesture::MovingScreen { window });
                }
            }
            Some(Gesture::Moving {
                window,
                grab,
                width,
                ..
            }) => self.move_floating(window, location, grab, width),
            Some(Gesture::Resizing {
                window,
                edges,
                from,
                frame,
            }) => {
                let moved = (location - from).to_i32_round::<i32>();
                self.resize_floating(
                    window,
                    edges.apply(frame, moved.x, moved.y, self.min_size()),
                );
            }
            _ => {}
        }
    }

    /// The smallest a floating window may be dragged to.
    pub(super) fn min_size(&self) -> Size {
        Size::new(160, self.shell.desk.metrics().titlebar_height + 60)
    }

    /// Gives a floating window the frame `wanted` (global space), on its own
    /// screen. From then on the compositor imposes its size on the client.
    pub(super) fn resize_floating(&mut self, window: WindowId, wanted: Rect) {
        let Some(managed) = self.shell.windows.iter_mut().find(|m| m.id == window) else {
            return;
        };
        // Less than a pixel: nothing to do.
        if managed.user_sized && managed.geometry.floating && managed.frame() == wanted {
            return;
        }
        managed.user_sized = true;
        managed.oversized = false;
        let output = managed.geometry.output;
        let local = wanted.translated(ModelPoint::new(-managed.origin.x, -managed.origin.y));
        if self.shell.desk.float_window(window, output, local).is_ok() {
            self.apply_arrangement();
        }
    }

    /// `window` starts following the pointer, which took hold of it at
    /// `held` and is now at `pointer`.
    pub fn start_moving(
        &mut self,
        window: WindowId,
        held: Point<f64, Logical>,
        pointer: Point<f64, Logical>,
    ) {
        let Some(frame) = self.shell.by_id(window).map(ManagedWindow::frame) else {
            return;
        };
        let corner = Point::<f64, Logical>::from((f64::from(frame.x), f64::from(frame.y)));
        let grab = held - corner;
        self.gesture = Some(Gesture::Moving {
            window,
            grab,
            width: frame.w,
            lifted: self.shell.desk.lift(window),
        });
        self.move_floating(window, pointer, grab, frame.w);
    }

    /// Makes `window` float with the pointer holding it at `grab`, taken
    /// when it was `width` wide.
    pub(super) fn move_floating(
        &mut self,
        window: WindowId,
        pointer: Point<f64, Logical>,
        grab: Point<f64, Logical>,
        width: i32,
    ) {
        let point = model_point(pointer);
        let (Some(screen), Some(managed)) = (
            self.shell.screen_at(point).copied(),
            self.shell.by_id(window),
        ) else {
            return;
        };
        let size = managed.frame().size();
        // Should its client change its width meanwhile, the pointer keeps
        // holding the same share of its title bar.
        let grab = Point::from((held_at(grab.x, width, size.w), grab.y));
        if let Some(Gesture::Moving {
            grab: held,
            width: was,
            ..
        }) = &mut self.gesture
        {
            *held = grab;
            *was = size.w;
        }
        let corner = model_point(pointer - grab);
        let rect = Rect::new(
            corner.x - screen.rect.x,
            corner.y - screen.rect.y,
            size.w,
            size.h,
        );
        // Less than a pixel: nothing to do.
        let geometry = managed.geometry;
        if geometry.floating && geometry.output == screen.id && geometry.frame == rect {
            return;
        }
        // Refused on a screen held by a fullscreen window: the window then
        // simply stays where it was.
        if self
            .shell
            .desk
            .float_window(window, screen.id, rect)
            .is_ok()
        {
            self.apply_arrangement();
        }
    }

    /// Moves a window to the screen under `location` when released on one of
    /// the screens it can go to.
    pub(super) fn drop_on_screen(&mut self, window: WindowId, location: Point<f64, Logical>) {
        let point = model_point(location);
        let Some(target) = self.shell.screen_at(point).map(|screen| screen.id) else {
            return;
        };
        let allowed = self
            .shell
            .desk
            .screen_drop_zones(window)
            .into_iter()
            .any(|zone| zone.output == target);
        if !allowed {
            return;
        }
        if let Err(error) = self.shell.desk.move_to_screen(window, target) {
            warn!(%error, "cannot move window to screen");
        }
        self.apply_arrangement();
    }

    /// `Escape` can end the gesture in progress: a window being moved or
    /// resized.
    pub(super) fn can_cancel_gesture(&self) -> bool {
        matches!(
            self.gesture,
            Some(Gesture::Moving { .. } | Gesture::MovingScreen { .. } | Gesture::Resizing { .. })
        )
    }

    /// Cancels an active shell gesture without refreshing pointer focus (used
    /// when locking the session).
    pub fn cancel_gesture_silent(&mut self) {
        match self.gesture.take() {
            Some(Gesture::Moving {
                lifted: Some(lifted),
                ..
            }) => {
                if let Err(error) = self.shell.desk.put_down(lifted) {
                    warn!(%error, "cannot put the window back where it was");
                }
                self.apply_arrangement();
            }
            Some(Gesture::Resizing { window, frame, .. }) => self.resize_floating(window, frame),
            _ => {}
        }
    }

    /// The user changed their mind (`Escape`): the window dragged goes back
    /// where it was, and releasing the button does nothing more.
    pub(super) fn cancel_gesture(&mut self) {
        match self.gesture.take() {
            Some(Gesture::Moving {
                lifted: Some(lifted),
                ..
            }) => {
                if let Err(error) = self.shell.desk.put_down(lifted) {
                    warn!(%error, "cannot put the window back where it was");
                }
                self.apply_arrangement();
            }
            Some(Gesture::Resizing { window, frame, .. }) => self.resize_floating(window, frame),
            Some(Gesture::MovingScreen { .. }) => {
                self.set_cursor(CursorImageStatus::Named(CursorIcon::Default));
            }
            _ => {}
        }
        // The release that ends the drag belongs to no client, unless a client
        // holds an implicit button grab (CSD move_request) that needs the
        // release to clear.
        if !self.seat.get_pointer().is_some_and(|p| p.is_grabbed()) {
            self.swallowed_press = true;
        }
        self.refresh_pointer_focus();
        self.queue_redraw();
    }

    /// Decides what a left press starts. Returns whether the shell keeps the
    /// press for itself.
    pub(super) fn start_gesture(&mut self, hit: &Hit, location: Point<f64, Logical>) -> bool {
        let Some(managed) = hit.window.and_then(|window| self.shell.by_id(window)) else {
            return false;
        };
        let window = managed.id;
        let floating = managed.geometry.floating;

        if let Some(edges) = hit.resize {
            self.gesture = Some(Gesture::Resizing {
                window,
                edges,
                from: location,
                frame: managed.frame(),
            });
            return true;
        }
        if hit.titlebar {
            // Dragged by its title bar, a floating window follows the
            // pointer; one over its whole screen goes to another screen.
            let drag = if floating {
                Drag::Move
            } else {
                Drag::MoveScreen
            };
            self.gesture = Some(Gesture::Pressed {
                window,
                at: location,
                button: hit.button,
                drag,
            });
        }
        false
    }

    pub(super) fn focus_window(&mut self, window: WindowId) {
        if self.shell.desk.focused() == Some(window) {
            return;
        }
        if let Err(error) = self.shell.desk.focus(window) {
            warn!(%error, "cannot focus a window");
        }
        self.apply_arrangement();
    }

    pub(super) fn click_titlebar_button(&mut self, window: WindowId, button: TitlebarButton) {
        match button {
            TitlebarButton::Close => self.close_window(window),
            TitlebarButton::Minimize => self.minimize_window(window),
        }
    }

    /// Hides a window until it is restored (the dock, or the shortcut).
    pub fn minimize_window(&mut self, window: WindowId) {
        if let Err(error) = self.shell.desk.minimize(window) {
            warn!(%error, "cannot minimize this window");
        }
        self.apply_arrangement();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_keeps_its_width_is_held_where_it_was_taken() {
        assert_eq!(held_at(300.0, 800, 800), 300.0);
    }

    #[test]
    fn a_window_that_shrinks_stays_under_the_pointer() {
        // Taken near the right end of a wide title bar: still near the
        // right end of the narrow one, not past it.
        assert_eq!(held_at(1500.0, 2000, 800), 600.0);
    }

    #[test]
    fn a_window_that_grows_is_held_at_the_same_share() {
        assert_eq!(held_at(200.0, 800, 1600), 400.0);
    }
}
