//! What lies under the pointer: a window, its title bar or a button, a
//! panel, a resize edge.

use super::*;

/// The pixel a position falls in.
pub(super) fn model_point(location: Point<f64, Logical>) -> ModelPoint {
    ModelPoint::new(location.x.floor() as i32, location.y.floor() as i32)
}

impl State {
    /// Finds what is under `location`, in the order things are drawn: the
    /// panels above everything, menus, the panels above the windows, the
    /// windows from the top one down, then the panels under them.
    pub(super) fn hit_test(&self, location: Point<f64, Logical>) -> Hit {
        let point = model_point(location);
        if self.shell.screen_at(point).is_none() {
            return Hit::default();
        }
        if self.is_locked() {
            return Hit {
                surface: self.lock_surface_under(location),
                ..Hit::default()
            };
        }
        if self.share_card_at(point) {
            return Hit::default();
        }
        // Asked at every move of the pointer: the panels are looked at
        // where they are, nothing is copied but the one found.
        let panel_at = |layers: &[Layer]| {
            self.find_panel(layers, |shown| {
                let origin = shown.origin.to_f64();
                let kind = WindowSurfaceType::ALL;
                let (surface, offset) = shown.surface.surface_under(location - origin, kind)?;
                Some(Hit {
                    surface: Some((surface, offset.to_f64() + origin)),
                    panel: Some(shown.surface.clone()),
                    ..Hit::default()
                })
            })
        };
        if let Some(hit) = panel_at(&[Layer::Overlay]) {
            return hit;
        }

        let visible = || {
            self.shell
                .windows
                .iter()
                .rev()
                .filter(|managed| managed.geometry.visible)
        };
        // Where the window's surface tree starts.
        let origin = |managed: &ManagedWindow| {
            let client = managed.client();
            let geometry = managed.window.geometry();
            Point::<i32, Logical>::from((client.x, client.y)) - geometry.loc
        };
        let surface_at = |managed: &ManagedWindow, kind: WindowSurfaceType| {
            let origin = origin(managed).to_f64();
            managed
                .window
                .surface_under(location - origin, kind)
                .map(|(surface, offset)| (surface, offset.to_f64() + origin))
        };

        // X11 menus, tooltips and dropdowns sit above every window.
        for window in self.shell.visible_overrides().rev() {
            let origin = window.last_configure().loc;
            let under =
                window.surface_under(location - origin.to_f64(), (0, 0), WindowSurfaceType::ALL);
            if let Some((surface, offset)) = under {
                return Hit {
                    surface: Some((surface, (offset + origin).to_f64())),
                    ..Hit::default()
                };
            }
        }

        for managed in visible() {
            if let Some(surface) = surface_at(managed, WindowSurfaceType::POPUP) {
                return Hit {
                    window: Some(managed.id),
                    surface: Some(surface),
                    ..Hit::default()
                };
            }
        }

        if let Some(hit) = panel_at(&[Layer::Top]) {
            return hit;
        }

        for managed in visible() {
            let resizable = managed.geometry.floating && !managed.geometry.anchored;
            if let Some(edges) = Edges::at(managed.frame(), point).filter(|_| resizable) {
                return Hit {
                    window: Some(managed.id),
                    resize: Some(edges),
                    ..Hit::default()
                };
            }
            if let Some(bar) = managed.titlebar().filter(|bar| bar.contains(point)) {
                let layout = TitlebarLayout::new(bar.size());
                let local = ModelPoint::new(point.x - bar.x, point.y - bar.y);
                let button = layout.button_at(local);
                return Hit {
                    window: Some(managed.id),
                    surface: None,
                    titlebar: true,
                    button,
                    ..Hit::default()
                };
            }
            if managed.client().contains(point) {
                let kind = WindowSurfaceType::TOPLEVEL | WindowSurfaceType::SUBSURFACE;
                return Hit {
                    window: Some(managed.id),
                    surface: surface_at(managed, kind),
                    ..Hit::default()
                };
            }
        }
        panel_at(&[Layer::Bottom, Layer::Background]).unwrap_or_default()
    }
}
