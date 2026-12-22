//! Panels of the shell: surfaces that clients pin to a screen with the
//! layer-shell protocol (the side bars of the dock, its launchers). A panel
//! is not a window: no title bar, never covering its screen as a window.
//! It may keep an edge of its screen for itself, and take the keyboard
//! while it needs it.

use std::sync::Mutex;

use coquille_ipc::GlassShape;
use coquille_model::{Insets, OutputId, OutputRole, Rect, Size};
use smithay::desktop::{LayerMap, LayerSurface, WindowSurfaceType, layer_map_for_output};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Size as SmithaySize};
use smithay::wayland::compositor::get_parent;
use smithay::wayland::shell::wlr_layer::{Anchor, ExclusiveZone, KeyboardInteractivity, Layer};
use tracing::{debug, warn};

use crate::animation::{Arrival, Side, edge_of};
use crate::state::State;

/// The namespace of the bar of the dock.
const BAR: &str = "coquille-dock";
/// The launcher of the dock, opened over the window of a screen.
const LAUNCHER: &str = "coquille-launcher";
/// The launcher always there on a screen without window.
const HOME: &str = "coquille-home";
/// The controls popover panel.
const CONTROLS: &str = "coquille-controls";

/// How a panel comes in: the launchers show at once; the control center
/// fades in; any other panel comes from the one edge it holds on to, else
/// from the side of the bar of the dock, `bar` (notifications, in a
/// corner). A panel held by no edge grows in place.
pub fn arrival_of(surface: &LayerSurface, bar: Option<Rect>, screen: Size) -> Arrival {
    if surface.namespace() == LAUNCHER || surface.namespace() == HOME {
        return Arrival::Own;
    }
    if surface.namespace() == CONTROLS {
        return Arrival::Fade;
    }
    let anchor = surface.cached_state().anchor;
    if anchor.is_empty() {
        return Arrival::Grow;
    }
    if anchor.is_all() {
        return Arrival::Fade;
    }
    let held = |edge: Anchor| anchor.contains(edge);
    let own = edge_of(
        held(Anchor::LEFT),
        held(Anchor::TOP),
        held(Anchor::RIGHT),
        held(Anchor::BOTTOM),
    );
    let side = own.or_else(|| Some(Side::of_bar(bar?, Rect::new(0, 0, screen.w, screen.h))));
    side.map_or(Arrival::Grow, Arrival::Slide)
}

/// Where the bar of the dock is on the screen of `map`, if it has one.
fn bar_of(map: &LayerMap) -> Option<Rect> {
    let bar = map.layers().find(|layer| layer.namespace() == BAR)?;
    let place = map.layer_geometry(bar)?;
    Some(Rect::new(
        place.loc.x,
        place.loc.y,
        place.size.w,
        place.size.h,
    ))
}

/// A panel and where it is.
#[derive(Debug, Clone)]
pub struct Panel {
    pub surface: LayerSurface,
    pub layer: Layer,
    pub output: OutputId,
    /// Its top-left corner in the global space.
    pub origin: Point<i32, Logical>,
    /// The liquid glass its program asked for (see `Command::SetGlass`).
    pub liquid: Vec<GlassShape>,
    /// How it comes in and goes.
    pub arrival: Arrival,
}

/// How a panel asks for the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// It never wants it (the dock).
    Never,
    /// It takes it when the user clicks on it.
    OnDemand,
    /// It has it for as long as it is shown (the launcher and its search).
    Exclusive,
}

/// Which panel has the keyboard, among those shown, topmost first: the first
/// that wants it for itself, else the one the user clicked if it accepts.
/// `None` leaves the keyboard to the focused window.
pub fn keyboard_holder(asks: &[Ask], clicked: Option<usize>) -> Option<usize> {
    let exclusive = asks.iter().position(|ask| *ask == Ask::Exclusive);
    exclusive.or(clicked.filter(|index| asks.get(*index) == Some(&Ask::OnDemand)))
}

/// What a screen keeps for its panels, given the room they leave free.
pub fn reserved(screen: Size, free: Rect) -> Insets {
    Insets {
        left: free.x.max(0),
        top: free.y.max(0),
        right: (screen.w - free.right()).max(0),
        bottom: (screen.h - free.bottom()).max(0),
    }
}

/// Every layer, topmost first.
pub const ALL_LAYERS: [Layer; 4] = [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background];

/// A panel shown, as [`State::find_panel`] goes through them.
pub struct ShownPanel<'a> {
    pub surface: &'a LayerSurface,
    pub map: &'a LayerMap,
    pub layer: Layer,
    pub output: OutputId,
    pub role: OutputRole,
    /// Its screen, in the global space.
    pub screen: Rect,
    /// Where it is, in the global space.
    pub origin: Point<i32, Logical>,
}

/// The panels that come over a game when games hold every screen: the
/// launcher of the dock, the controls popover, the password asked by polkit.
const OVER_GAME: [&str; 3] = [LAUNCHER, CONTROLS, "coquille-polkit"];

/// Whether a panel namespace is a dismissible overlay of the dock (the
/// launcher opened over a window, or a popover beside a side bar).
pub fn is_dismissible_dock_panel(namespace: &str) -> bool {
    matches!(namespace, LAUNCHER | CONTROLS)
}

/// Whether a pointer press that landed on `hit_namespace` (`None` for a
/// window, title bar, or empty desktop) should ask the dock to close its
/// open overlays (`coquille-launcher`, `coquille-controls`).
///
/// Clicks on those overlays themselves are handled inside them; clicks on a
/// side bar (`coquille-dock`) are handled synchronously by the dock so
/// opening a popover or launcher on another screen cannot race with an
/// asynchronous dismiss event.
pub fn click_dismisses_dock_panels(has_open_overlay: bool, hit_namespace: Option<&str>) -> bool {
    has_open_overlay && !matches!(hit_namespace, Some(LAUNCHER | CONTROLS | BAR))
}

impl State {
    /// The panels shown, topmost first. A screen held by a game shows none,
    /// unless games hold every screen (a laptop) and the launcher (or a
    /// password asked by polkit) is open on it: with nowhere else to go, it
    /// comes over the game.
    pub fn panels(&self) -> Vec<Panel> {
        let mut panels = Vec::new();
        self.find_panel(&ALL_LAYERS, |shown| {
            let bar = bar_of(shown.map);
            panels.push(Panel {
                surface: shown.surface.clone(),
                layer: shown.layer,
                output: shown.output,
                origin: shown.origin,
                liquid: self.liquid_of(shown.surface, shown.role),
                arrival: arrival_of(shown.surface, bar, shown.screen.size()),
            });
            None::<()>
        });
        panels
    }

    /// Goes through the panels shown on `layers`, topmost first, in the
    /// order of [`Self::panels`], until `found` finds what it looks for.
    /// Nothing is copied: the pointer asks this at every move.
    pub fn find_panel<T>(
        &self,
        layers: &[Layer],
        mut found: impl FnMut(ShownPanel<'_>) -> Option<T>,
    ) -> Option<T> {
        let elsewhere = self
            .outputs
            .iter()
            .any(|screen| !self.is_anchored(screen.id));
        for layer in ALL_LAYERS
            .into_iter()
            .filter(|layer| layers.contains(layer))
        {
            for screen in &self.outputs {
                let Some(info) = self.shell.screen(screen.id) else {
                    continue;
                };
                let anchored = self.is_anchored(screen.id);
                if anchored && elsewhere {
                    continue;
                }
                let corner = Point::from((info.rect.x, info.rect.y));
                let map = layer_map_for_output(&screen.output);
                for surface in map.layers_on(layer).rev() {
                    if anchored && !OVER_GAME.contains(&surface.namespace()) {
                        continue;
                    }
                    let Some(geometry) = map.layer_geometry(surface) else {
                        continue;
                    };
                    let shown = ShownPanel {
                        surface,
                        map: &map,
                        layer,
                        output: screen.id,
                        role: info.role,
                        screen: info.rect,
                        origin: corner + geometry.loc,
                    };
                    if let Some(result) = found(shown) {
                        return Some(result);
                    }
                }
            }
        }
        None
    }

    /// The liquid glass of a panel of the shell on the screen `role`.
    fn liquid_of(&self, surface: &LayerSurface, role: OutputRole) -> Vec<GlassShape> {
        self.liquid
            .get(&(surface.namespace().to_owned(), role))
            .cloned()
            .unwrap_or_default()
    }

    /// A fullscreen window holds this screen (game mode).
    pub fn is_anchored(&self, output: OutputId) -> bool {
        let screen = self.shell.desk.screen(output);
        screen.is_some_and(|screen| screen.anchored().is_some())
    }

    /// Whether the dock currently has a dismissible overlay (`coquille-launcher`
    /// or `coquille-controls`) mapped on any screen.
    pub fn has_dismissible_dock_panel(&self) -> bool {
        self.find_panel(&[Layer::Overlay], |shown| {
            is_dismissible_dock_panel(shown.surface.namespace()).then_some(())
        })
        .is_some()
    }

    /// Finds the launcher always there (`coquille-home`) mapped on
    /// `Layer::Bottom` for `role`, if any.
    pub fn home_panel_on(&self, role: OutputRole) -> Option<LayerSurface> {
        self.outputs.iter().find_map(|screen| {
            let info = self.shell.screen(screen.id)?;
            if info.role != role {
                return None;
            }
            let map = layer_map_for_output(&screen.output);
            map.layers_on(Layer::Bottom)
                .find(|surface| surface.namespace() == HOME)
                .cloned()
        })
    }

    /// The panel `surface` belongs to: its own surface, a subsurface of it.
    pub fn panel_of(&self, surface: &WlSurface) -> Option<Panel> {
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        self.outputs.iter().find_map(|screen| {
            let info = self.shell.screen(screen.id)?;
            let map = layer_map_for_output(&screen.output);
            let surface = map.layer_for_surface(&root, WindowSurfaceType::TOPLEVEL)?;
            let geometry = map.layer_geometry(surface)?;
            Some(Panel {
                surface: surface.clone(),
                layer: surface.layer(),
                output: screen.id,
                origin: Point::from((info.rect.x, info.rect.y)) + geometry.loc,
                liquid: self.liquid_of(surface, info.role),
                arrival: arrival_of(surface, bar_of(&map), info.rect.size()),
            })
        })
    }

    /// The panel that has the keyboard, when one does.
    pub fn keyboard_panel(&self) -> Option<LayerSurface> {
        let panels = self.panels();
        let asks: Vec<Ask> = panels.iter().map(ask).collect();
        let clicked = self
            .panel_focus
            .as_ref()
            .and_then(|clicked| panels.iter().position(|panel| panel.surface == *clicked));
        keyboard_holder(&asks, clicked).map(|index| panels[index].surface.clone())
    }

    /// Panels came, went or changed on a screen: they get the place they ask
    /// for, and windows keep out of what they reserve.
    pub fn arrange_panels(&mut self, output: OutputId) {
        let Some(wl_output) = self.output(output).cloned() else {
            return;
        };
        let free = {
            let mut map = layer_map_for_output(&wl_output);
            map.arrange();
            map.non_exclusive_zone()
        };
        self.tell_panels_scale(output);
        let Some(info) = self.shell.desk.screen(output).map(|screen| *screen.info()) else {
            return;
        };
        let free = Rect::new(free.loc.x, free.loc.y, free.size.w, free.size.h);
        let wanted = reserved(info.size, free);
        if wanted != info.reserved {
            debug!(?output, ?wanted, "room reserved for the panels of a screen");
            if let Err(error) = self.shell.desk.set_reserved(output, wanted) {
                warn!(%error, "cannot reserve room for a panel");
            }
            self.apply_arrangement();
        } else {
            self.sync_keyboard_focus();
            self.queue_redraw();
        }
    }

    /// A client drew on a panel whose root surface is `root`, or changed its
    /// layer-shell state. Returns the owning output when `root` is a panel.
    /// Pixel-only commits (no layout/interactivity change) skip `arrange_panels`
    /// and avoid waking every screen.
    pub fn commit_panel_root(&mut self, root: &WlSurface) -> Option<OutputId> {
        let (output, layer, has_geometry) = self.outputs.iter().find_map(|screen| {
            let map = layer_map_for_output(&screen.output);
            let layer = map
                .layer_for_surface(root, WindowSurfaceType::TOPLEVEL)?
                .clone();
            let has_geometry = map.layer_geometry(&layer).is_some();
            Some((screen.id, layer, has_geometry))
        })?;
        let state = layer.cached_state();
        let snapshot = PanelLayoutState {
            size: state.size,
            anchor: state.anchor,
            exclusive_zone: state.exclusive_zone,
            exclusive_edge: state.exclusive_edge,
            margin: (
                state.margin.top,
                state.margin.right,
                state.margin.bottom,
                state.margin.left,
            ),
            keyboard_interactivity: state.keyboard_interactivity,
            layer: state.layer,
        };
        let cell = layer
            .user_data()
            .get_or_insert_threadsafe(|| Mutex::new(None::<PanelLayoutState>));
        let changed = {
            let mut last = cell.lock().unwrap();
            let diff = last.as_ref() != Some(&snapshot) || !has_geometry;
            *last = Some(snapshot);
            diff
        };
        if changed {
            self.arrange_panels(output);
            // The first configure answers the first commit, as the protocol
            // wants; later ones are sent by the arrangement itself.
            layer.layer_surface().send_pending_configure();
            self.refresh_pointer_focus_over_panels();
        }
        Some(output)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PanelLayoutState {
    size: SmithaySize<i32, Logical>,
    anchor: Anchor,
    exclusive_zone: ExclusiveZone,
    exclusive_edge: Option<Anchor>,
    margin: (i32, i32, i32, i32),
    keyboard_interactivity: KeyboardInteractivity,
    layer: Layer,
}

fn ask(panel: &Panel) -> Ask {
    let wanted = panel.surface.cached_state().keyboard_interactivity;
    // Only what is above the windows may keep the keyboard from them.
    let above = matches!(panel.layer, Layer::Overlay | Layer::Top);
    match wanted {
        KeyboardInteractivity::Exclusive if above => Ask::Exclusive,
        KeyboardInteractivity::Exclusive | KeyboardInteractivity::OnDemand => Ask::OnDemand,
        KeyboardInteractivity::None => Ask::Never,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Size = Size::new(1920, 1080);

    #[test]
    fn without_panel_the_keyboard_stays_with_the_windows() {
        assert_eq!(keyboard_holder(&[], None), None);
    }

    #[test]
    fn the_dock_never_takes_the_keyboard_even_clicked() {
        assert_eq!(keyboard_holder(&[Ask::Never], Some(0)), None);
    }

    #[test]
    fn a_panel_on_demand_takes_the_keyboard_once_clicked() {
        let asks = [Ask::Never, Ask::OnDemand];

        assert_eq!(keyboard_holder(&asks, None), None);
        assert_eq!(keyboard_holder(&asks, Some(1)), Some(1));
    }

    #[test]
    fn an_exclusive_panel_has_the_keyboard_whatever_was_clicked() {
        let asks = [Ask::OnDemand, Ask::Never, Ask::Exclusive];

        assert_eq!(keyboard_holder(&asks, Some(0)), Some(2));
    }

    #[test]
    fn the_topmost_exclusive_panel_wins() {
        let asks = [Ask::Exclusive, Ask::Exclusive];

        assert_eq!(keyboard_holder(&asks, None), Some(0));
    }

    #[test]
    fn a_click_on_a_panel_that_is_gone_gives_nothing() {
        assert_eq!(keyboard_holder(&[Ask::OnDemand], Some(3)), None);
    }

    #[test]
    fn a_screen_without_panel_reserves_nothing() {
        assert_eq!(reserved(SCREEN, Rect::from_size(SCREEN)), Insets::ZERO);
    }

    #[test]
    fn a_dock_on_the_left_reserves_its_width() {
        let insets = reserved(SCREEN, Rect::new(60, 0, 1860, 1080));

        assert_eq!(
            insets,
            Insets {
                left: 60,
                ..Insets::ZERO
            }
        );
    }

    #[test]
    fn panels_on_several_edges_each_reserve_their_own() {
        let insets = reserved(SCREEN, Rect::new(0, 30, 1880, 1010));

        assert_eq!(
            insets,
            Insets {
                left: 0,
                top: 30,
                right: 40,
                bottom: 40,
            }
        );
    }

    #[test]
    fn free_room_larger_than_the_screen_reserves_nothing() {
        let insets = reserved(SCREEN, Rect::new(-10, -10, 2000, 1200));

        assert_eq!(insets, Insets::ZERO);
    }

    #[test]
    fn clicks_outside_dock_overlays_and_bars_dismiss_open_overlays() {
        assert!(!click_dismisses_dock_panels(false, None));
        assert!(!click_dismisses_dock_panels(false, Some(HOME)));

        // Clicking a window, empty wallpaper, another screen's home or polkit dismisses.
        assert!(click_dismisses_dock_panels(true, None));
        assert!(click_dismisses_dock_panels(true, Some(HOME)));
        assert!(click_dismisses_dock_panels(true, Some("coquille-polkit")));

        // Clicking the overlay itself or any side bar is handled by the dock directly.
        assert!(!click_dismisses_dock_panels(true, Some(LAUNCHER)));
        assert!(!click_dismisses_dock_panels(true, Some(CONTROLS)));
        assert!(!click_dismisses_dock_panels(true, Some(BAR)));
    }
}
