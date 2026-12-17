//! The elements of the shell's panels (dock, launcher, notifications):
//! their glass, how they slide in and out, and the ghosts of closed ones.

use super::*;

/// The window switcher, as the compositor shows it over everything.
#[derive(Debug, Clone)]
pub struct SwitcherPanel {
    pub background: MemoryRenderBuffer,
    pub foreground: MemoryRenderBuffer,
    /// In the global space.
    pub place: Rect,
    pub look: Look,
    /// The tint and the ring of the chosen tile, in the global space:
    /// outline, color, ring width (0 fills).
    pub selection: [(Rect, Rgba, i32); 2],
}

/// The glass caches of the shell's panels: one per element of each surface
/// tree, menus included, and one per piece of liquid glass (from
/// [`LIQUID_CACHES`] on).
pub type PanelGlass = HashMap<(WlSurface, usize), GlassCache>;

/// Where the caches of the liquid glass of a panel start, past those of the
/// elements of its tree.
pub(super) const LIQUID_CACHES: usize = 1 << 16;

/// How a panel of the shell comes in, and what it leaves when it goes.
#[derive(Debug, Default)]
pub struct PanelMotion {
    /// It drew already: it came in.
    seen: bool,
    entry: Option<Entry>,
    /// What it showed at the last frame it stood still.
    pub snapshot: Vec<Piece>,
    /// The light along the edge of each pane of its liquid glass.
    lights: Vec<shine::Light<Instant>>,
}

impl PanelMotion {
    /// Drops metallic edge light state (e.g. after switching away from `gold`).
    pub fn clear_lights(&mut self) {
        self.lights.clear();
    }

    /// Still coming in, or the light of its glass still gliding.
    pub fn busy(&self, now: Instant) -> bool {
        self.entry.is_some_and(|entry| !entry.done(now))
            || self.lights.iter().any(shine::Light::moving)
    }
}

/// How the edge of liquid glass is lit: its strength, and the metal of a
/// metallic theme.
#[derive(Debug, Clone, Copy)]
pub(super) struct Edge {
    pub(super) specular: f32,
    pub(super) metal: Option<coquille_theme::Metal>,
}

impl Edge {
    /// The light of an edge, gathered at `at` on a metallic theme.
    fn light_at(&self, at: f32) -> LiquidLight {
        self.metal
            .as_ref()
            .map_or(LiquidLight::WHITE, |metal| LiquidLight::metal(metal, at))
    }
}

/// The motion of each panel of the shell, by its surface.
pub type PanelMotions = HashMap<WlSurface, PanelMotion>;

/// A panel of the shell that is gone, fading out where it was.
#[derive(Debug)]
pub struct PanelGhost {
    pub layer: Layer,
    /// Where it was, in the global space.
    pub place: Rect,
    pub snapshot: Vec<Piece>,
    /// Its liquid glass, from its corner.
    pub liquid: Vec<GlassShape>,
    pub exit: Exit,
    glass: Vec<GlassCache>,
}

impl PanelGhost {
    pub fn new(
        layer: Layer,
        place: Rect,
        snapshot: Vec<Piece>,
        liquid: Vec<GlassShape>,
        exit: Exit,
    ) -> Self {
        Self {
            layer,
            place,
            snapshot,
            liquid,
            exit,
            glass: Vec::new(),
        }
    }
}

/// The surfaces of the panels on some layers, with their menus, topmost
/// first; the panels gone from these layers above them, fading out.
#[allow(clippy::too_many_arguments)]
pub(super) fn panel_elements(
    renderer: &mut GlesRenderer,
    shaders: &Shaders,
    glass: &GlassConfig,
    panel_glass: &mut PanelGlass,
    output_size: Size<i32, Physical>,
    panels: &[Panel],
    motion: &mut PanelAnimation<'_>,
    layers: &[Layer],
    view: Rect,
    scale: f64,
    edge: Edge,
) -> Vec<SceneElement> {
    let specular = edge.specular;
    let to_view = Point::<i32, Logical>::from((-view.x, -view.y));
    let shift = ModelPoint::new(-view.x, -view.y);
    let now = motion.now;
    let mut elements = Vec::new();

    for ghost in motion.ghosts.iter_mut() {
        if !layers.contains(&ghost.layer) || !overlaps(ghost.place, view) {
            continue;
        }
        let place = ghost.place.translated(shift);
        let look = ghost.exit.look(place, now);
        let corner = (f64::from(place.x), f64::from(place.y));
        let pieces = frozen(renderer, &ghost.snapshot, &look, corner, scale);
        elements.extend(pieces.into_iter().map(SceneElement::Frozen));
        if glass.blur {
            ghost
                .glass
                .resize_with(ghost.liquid.len(), GlassCache::default);
            for (shape, cache) in ghost.liquid.iter().zip(&mut ghost.glass) {
                let rect = Rect::new(
                    place.x + shape.x,
                    place.y + shape.y,
                    shape.width,
                    shape.height,
                );
                let (sx, sy) = look.scale();
                let radius = (f64::from(shape.radius) * scale * sx.min(sy).min(1.0)) as f32;
                elements.push(SceneElement::Glass(cache.faded(
                    shaders,
                    physical_rect(look.rect(rect), scale),
                    output_size,
                    Mask::Liquid {
                        radii: [radius; 4],
                        specular,
                        light: edge.light_at(shine::REST),
                    },
                    Blur::new(glass.strength, scale),
                    look.alpha,
                )));
            }
        }
    }

    for panel in panels.iter().filter(|panel| layers.contains(&panel.layer)) {
        let covered = panel.surface.bbox_with_popups();
        let corner = panel.origin + covered.loc;
        let covered = Rect::new(corner.x, corner.y, covered.size.w, covered.size.h);
        if !overlaps(covered, view) {
            continue;
        }
        let surface = panel.surface.wl_surface();
        let origin = panel.origin + to_view;
        let is_coquille = panel.surface.namespace().starts_with("coquille-");
        let bbox = panel.surface.bbox();
        let place = Rect::new(
            origin.x + bbox.loc.x,
            origin.y + bbox.loc.y,
            bbox.size.w,
            bbox.size.h,
        );

        // Not before the circle of the startup splash reaches them.
        if is_coquille && motion.splash.is_some_and(|splash| !splash.shows(covered)) {
            continue;
        }
        // The panels of the shell come in once they have something to show.
        let mut state = is_coquille.then(|| motion.motions.entry(surface.clone()).or_default());
        if let Some(state) = state.as_deref_mut()
            && !state.seen
            && !place.is_empty()
        {
            state.seen = true;
            state.entry = motion
                .pace
                .tween(now, PANEL, Curve::Settle)
                .filter(|_| panel.arrival != Arrival::Own)
                .map(|tween| Entry {
                    tween,
                    slide: panel.arrival.offset(place),
                });
        }
        let look = state
            .as_deref()
            .and_then(|state| state.entry)
            .map_or(Look::still(place), |entry| entry.look(place, now));
        // The light along the edge of each pane of its liquid glass: on a
        // metallic theme, it glides after the pointer over the pane.
        let lights: Vec<LiquidLight> = match (edge.metal, state.as_deref_mut()) {
            (Some(_), Some(state)) if is_coquille => {
                state
                    .lights
                    .resize_with(panel.liquid.len(), shine::Light::default);
                let pointer = (
                    motion.pointer.x - f64::from(view.x),
                    motion.pointer.y - f64::from(view.y),
                );
                panel
                    .liquid
                    .iter()
                    .zip(&mut state.lights)
                    .map(|(piece, light)| {
                        let (x, y, w, h) = (
                            f64::from(origin.x + piece.x),
                            f64::from(origin.y + piece.y),
                            f64::from(piece.width),
                            f64::from(piece.height),
                        );
                        let over = pointer.0 >= x
                            && pointer.0 < x + w
                            && pointer.1 >= y
                            && pointer.1 < y + h;
                        light.target = shine::target(pointer.0 as f32, x as f32, w as f32, over);
                        let elapsed = light
                            .last
                            .map_or(1.0 / 60.0, |last| now.duration_since(last).as_secs_f32())
                            .min(0.1);
                        light.current = if motion.pace.enabled() {
                            shine::step(light.current, light.target, elapsed)
                        } else {
                            light.target
                        };
                        light.last = light.moving().then_some(now);
                        edge.light_at(light.current)
                    })
                    .collect()
            }
            (_, state) => {
                if let Some(state) = state {
                    state.lights.clear();
                }
                vec![edge.light_at(shine::REST); panel.liquid.len()]
            }
        };
        let (sx, sy) = look.scale();
        let surface_scale = (scale * sx, scale * sy);
        let at = |point: Point<i32, Logical>| {
            let (x, y) = look.point(f64::from(point.x), f64::from(point.y));
            pixel(x, y, scale)
        };

        for (popup, offset) in PopupManager::popups_for_surface(surface) {
            let popup_surface = popup.wl_surface();
            let location = at(origin + offset - popup.geometry().loc);
            let rendered =
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    popup_surface,
                    location,
                    surface_scale,
                    look.alpha,
                    Kind::Unspecified,
                );
            push_with_glass(
                &mut elements,
                rendered,
                (is_coquille && glass.blur).then_some((popup_surface, &mut *panel_glass)),
                shaders,
                glass,
                output_size,
                scale,
                look.alpha,
            );
        }

        let rendered =
            render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                surface,
                at(origin),
                surface_scale,
                look.alpha,
                Kind::Unspecified,
            );
        // What it shows at rest is what it leaves when it goes.
        if let Some(state) = state.filter(|_| look.is_still()) {
            state.snapshot = pieces(&rendered, physical((place.x, place.y).into(), scale), scale);
        }
        // The program said where its liquid glass is: under the surface,
        // exactly there, rather than wherever it is opaque enough.
        if is_coquille && glass.blur && !panel.liquid.is_empty() {
            elements.extend(rendered.into_iter().map(SceneElement::Surface));
            for (index, piece) in panel.liquid.iter().enumerate() {
                let rect = Rect::new(
                    origin.x + piece.x,
                    origin.y + piece.y,
                    piece.width,
                    piece.height,
                );
                let shape = physical_rect(look.rect(rect), scale);
                let radius = (f64::from(piece.radius) * scale * sx.min(sy).min(1.0)) as f32;
                let cache = panel_glass
                    .entry((surface.clone(), LIQUID_CACHES + index))
                    .or_default();
                elements.push(SceneElement::Glass(cache.faded(
                    shaders,
                    shape,
                    output_size,
                    Mask::Liquid {
                        radii: [radius; 4],
                        specular,
                        light: lights[index],
                    },
                    Blur::new(glass.strength, scale),
                    look.alpha,
                )));
            }
            continue;
        }
        push_with_glass(
            &mut elements,
            rendered,
            (is_coquille && glass.blur).then_some((surface, &mut *panel_glass)),
            shaders,
            glass,
            output_size,
            scale,
            look.alpha,
        );
    }
    elements
}

/// How the panels of the shell come and go, for one frame.
pub struct PanelAnimation<'a> {
    pub motions: &'a mut PanelMotions,
    pub ghosts: &'a mut [PanelGhost],
    pub pace: Pace,
    pub now: Instant,
    /// Where the pointer is, in the global space.
    pub pointer: Point<f64, Logical>,
    /// While the startup splash lasts: a panel of the shell comes in when
    /// the circle of the reveal reaches it.
    pub splash: Option<crate::splash::SplashLook>,
}
