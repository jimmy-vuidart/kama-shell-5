//! Turning the shell state into render elements, front to back: `compose`
//! assembles a view from `window`, `panel` and `cursor`; the shapes, glass
//! and unit helpers they share are here.

mod compose;
mod cursor;
mod panel;
mod window;

pub use compose::{build, build_locked, session_feedback};
pub use cursor::Cursor;
use cursor::{CURSOR_REACH, push_cursor, push_dnd_icon};
use panel::{Edge, panel_elements};
pub use panel::{PanelAnimation, PanelGhost, PanelGlass, PanelMotions, SwitcherPanel};
pub use window::{Chrome, Content, Piece, WindowDraw};
use window::{WindowCtx, frozen, pieces, window_elements};

use std::collections::HashMap;
use std::time::Instant;

use coquille_ipc::GlassShape;
use coquille_model::{
    Metrics, OutputId, Point as ModelPoint, Rect, Scale, Size as ModelSize, WindowGeometry,
};

use smithay::backend::renderer::{
    Renderer, Texture,
    element::{
        Element, Id, Kind,
        memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
        render_elements,
        surface::{
            WaylandSurfaceRenderElement, WaylandSurfaceTexture, render_elements_from_surface_tree,
        },
        texture::TextureRenderElement,
    },
    gles::{
        GlesError, GlesPixelProgram, GlesRenderer, GlesTexture, Uniform,
        element::PixelShaderElement,
    },
};

use smithay::desktop::{PopupManager, Window};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size, Transform};
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::shell::wlr_layer::Layer;
use tracing::warn;

use super::clipped::{ClipCache, ClippedSurface, inscribed, needs_clip};
use super::glass::{Blur, GlassCache, GlassElement, LiquidLight, Mask};
use super::per_view::PerView;
use super::shaders::Shaders;
use super::shadow::{Shadow, ShadowCache};
use crate::animation::{Area, Arrival, Curve, Entry, Exit, Look, Pace, durations::PANEL};
use crate::config::GlassConfig;
use crate::decoration::paint::{SWITCHER_TILE_RADIUS, TitlebarSpec};
use crate::panels::Panel;
use crate::shell::Shell;
use crate::theme::{Rgba, Theme};
use coquille_theme::shine;

render_elements! {
    pub SceneElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Clipped=ClippedSurface,
    Frozen=TextureRenderElement<GlesTexture>,
    FrozenClipped=ClippedSurface<TextureRenderElement<GlesTexture>>,
    Texture=MemoryRenderBufferRenderElement<GlesRenderer>,
    Shape=PixelShaderElement,
    Glass=GlassElement,
}

/// A rounded rectangle drawn by the `rounded` shader, or a part of one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    /// The rounded rectangle.
    pub outline: Rect,
    /// The part of it that is drawn.
    pub area: Rect,
    pub color: Rgba,
    /// Top-left, top-right, bottom-right, bottom-left.
    pub radii: [i32; 4],
    /// 0 fills the shape; otherwise the thickness of the ring.
    pub border: i32,
}

/// Keeps a shape's element between frames, so that an unchanged shape
/// causes no damage.
#[derive(Default)]
pub struct ShapeCache(Option<((Shape, f64, f32), PixelShaderElement)>);

impl ShapeCache {
    fn element(
        &mut self,
        program: &GlesPixelProgram,
        shape: Shape,
        scale: f64,
        alpha: f32,
    ) -> PixelShaderElement {
        if let Some((cached, element)) = &self.0
            && *cached == (shape, scale, alpha)
        {
            return element.clone();
        }
        let element = shape_element(program, shape, scale, alpha);
        self.0 = Some(((shape, scale, alpha), element.clone()));
        element
    }
}

/// The part of a shape that hides what is under it, relative to the area
/// drawn: a filled shape of an opaque color, less its rounded corners and
/// smoothed edges.
fn opaque_part(shape: Shape, alpha: f32) -> Option<Vec<Rectangle<i32, Logical>>> {
    if shape.border != 0 || shape.color.a != u8::MAX || alpha < 1.0 {
        return None;
    }
    let (outline, area) = (shape.outline, shape.area);
    let outline = Rectangle::new(
        (outline.x - area.x, outline.y - area.y).into(),
        (outline.w, outline.h).into(),
    );
    let drawn = Rectangle::from_size((area.w, area.h).into());
    let regions: Vec<_> = inscribed(outline, shape.radii.map(|radius| radius as f32))
        .into_iter()
        .filter_map(|band| band.intersection(drawn))
        .collect();
    (!regions.is_empty()).then_some(regions)
}

fn shape_element(
    program: &GlesPixelProgram,
    shape: Shape,
    scale: f64,
    alpha: f32,
) -> PixelShaderElement {
    let (outline, area) = (shape.outline, shape.area);
    PixelShaderElement::new(
        program.clone(),
        rectangle(area),
        opaque_part(shape, alpha),
        alpha,
        vec![
            Uniform::new("shape_size", [outline.w as f32, outline.h as f32]),
            Uniform::new(
                "shape_offset",
                [(area.x - outline.x) as f32, (area.y - outline.y) as f32],
            ),
            Uniform::new("color", shape.color.premultiplied()),
            Uniform::new("radius", shape.radii.map(|radius| radius as f32)),
            Uniform::new("border", shape.border as f32),
            Uniform::new("pixel", (1.0 / scale) as f32),
        ],
        Kind::Unspecified,
    )
}

/// The physical pixel a logical point of the view falls on.
fn pixel(x: f64, y: f64, scale: f64) -> Point<i32, Physical> {
    (((x * scale).round()) as i32, ((y * scale).round()) as i32).into()
}

/// What a frame shows besides the windows.
pub struct Layers<'a> {
    /// The part of the global space the frame shows: one screen, or all of
    /// them nested.
    pub view: Rect,
    /// How many pixels of the frame a logical pixel of the view takes.
    pub scale: f64,
    /// Shell hints above the windows (drop zones), in the global space.
    pub overlay: &'a [Shape],
    /// How opaque the hints are: they fade in.
    pub overlay_alpha: f32,
    /// A panel of the compositor above everything but the cursor, with its
    /// place in the global space and how it shows there.
    pub panel: Option<&'a SwitcherPanel>,
    /// The highlight of the chosen tile of the switcher.
    pub panel_shapes: &'a mut [PerView<ShapeCache>; 2],
    /// Panels of other programs (the side bars, the launchers), topmost first.
    pub panels: &'a [Panel],
    pub cursor: Option<Cursor>,
    /// Trusted ScreenCast controls in the desktop coordinates.
    pub share_panels: &'a [crate::screencast::SharePanel],
    /// For video capture, don't include windows assigned to another screen.
    pub capture_output: Option<OutputId>,
    /// Floating drag-and-drop badge or client icon shown under the cursor.
    pub dnd_icon: Option<Cursor>,
    /// Screen wallpapers in the global space, shown under every window and panel.
    pub wallpapers: &'a [(MemoryRenderBuffer, Rect)],
    /// Pre-captured frozen screens for interactive region screenshot.
    pub freeze: &'a [(MemoryRenderBuffer, Rect)],
    pub glass: &'a GlassConfig,
    pub panel_glass: &'a mut PanelGlass,
    pub bar_glass: &'a mut PerView<GlassCache>,
    /// The glass of each drop zone, by its place in the global space.
    pub drop_glass: &'a mut HashMap<Rect, GlassCache>,
    pub bar_shadow: &'a mut PerView<ShadowCache>,
    /// The elements of the shell hints, by place and kind (fill or ring).
    pub overlay_shapes: &'a mut OverlayShapes,
    /// How the panels of the shell come and go.
    pub panel_motion: PanelAnimation<'a>,
    /// The startup splash, over everything while it lasts.
    pub splash: Option<&'a super::splash::SplashLayer>,
}

pub fn rectangle(rect: Rect) -> Rectangle<i32, Logical> {
    Rectangle::new((rect.x, rect.y).into(), (rect.w, rect.h).into())
}

fn physical(point: Point<i32, Logical>, scale: f64) -> Point<i32, Physical> {
    point.to_physical_precise_round(scale)
}

/// Where in the frame a logical rectangle of the view lands.
fn physical_rect(rect: Rect, scale: f64) -> Rectangle<i32, Physical> {
    rectangle(rect).to_physical_precise_round(scale)
}

/// An image the compositor painted for a screen of scale `at`, with as many
/// pixels as `rect` takes there: shown over `rect`, in a view of `scale`.
fn painted(
    renderer: &mut GlesRenderer,
    buffer: &MemoryRenderBuffer,
    rect: Rect,
    scale: f64,
    at: Scale,
    kind: Kind,
) -> Result<MemoryRenderBufferRenderElement<GlesRenderer>, GlesError> {
    let pixels = at.physical(rect.size());
    image(
        renderer,
        buffer,
        physical((rect.x, rect.y).into(), scale).to_f64(),
        (pixels.w, pixels.h).into(),
        (rect.w, rect.h).into(),
        kind,
        None,
    )
}

/// An image painted for `size` at the scale `at`, stretched over `rect`
/// and `alpha` opaque: on its way somewhere.
fn painted_as(
    renderer: &mut GlesRenderer,
    buffer: &MemoryRenderBuffer,
    size: ModelSize,
    rect: Rect,
    scale: f64,
    at: Scale,
    alpha: f32,
) -> Result<MemoryRenderBufferRenderElement<GlesRenderer>, GlesError> {
    let pixels = at.physical(size);
    image(
        renderer,
        buffer,
        physical((rect.x, rect.y).into(), scale).to_f64(),
        (pixels.w, pixels.h).into(),
        (rect.w, rect.h).into(),
        Kind::Unspecified,
        (alpha < 1.0).then_some(alpha),
    )
}

/// An image of `pixels` shown over `size`, logical, at `location`.
pub(super) fn image(
    renderer: &mut GlesRenderer,
    buffer: &MemoryRenderBuffer,
    location: Point<f64, Physical>,
    pixels: Size<i32, Logical>,
    size: Size<i32, Logical>,
    kind: Kind,
    alpha: Option<f32>,
) -> Result<MemoryRenderBufferRenderElement<GlesRenderer>, GlesError> {
    // The buffer has scale 1: its source, in logical units, is its pixels.
    let src = Rectangle::from_size(pixels.to_f64());
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        location,
        buffer,
        alpha,
        Some(src),
        Some(size),
        kind,
    )
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// The elements of the shell hints: by outline in the global space and ring
/// width (0 for a fill).
pub type OverlayShapes = HashMap<(Rect, i32), PerView<ShapeCache>>;

/// The glass under a client surface, shaped by its alpha, when it has a
/// texture.
#[allow(clippy::too_many_arguments)]
fn alpha_glass(
    element: &WaylandSurfaceRenderElement<GlesRenderer>,
    cache: &mut GlassCache,
    shaders: &Shaders,
    glass: &GlassConfig,
    output_size: Size<i32, Physical>,
    shape: Rectangle<i32, Physical>,
    radii: [f32; 4],
    scale: f64,
    alpha: f32,
) -> Option<SceneElement> {
    let WaylandSurfaceTexture::Texture(texture) = element.texture() else {
        return None;
    };
    let mask = Mask::Alpha {
        texture: texture.clone(),
        src: element.src(),
        dst: element.geometry(scale.into()),
        transform: element.transform(),
        commit: element.current_commit(),
        radii,
    };
    Some(SceneElement::Glass(cache.faded(
        shaders,
        shape,
        output_size,
        mask,
        Blur::new(glass.strength, scale),
        alpha,
    )))
}

/// Pushes the elements of a surface tree, each with its glass under it when
/// `glass_of` names the tree's surface and the caches of its glass.
#[allow(clippy::too_many_arguments)]
fn push_with_glass(
    elements: &mut Vec<SceneElement>,
    rendered: Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
    glass_of: Option<(&WlSurface, &mut PanelGlass)>,
    shaders: &Shaders,
    glass: &GlassConfig,
    output_size: Size<i32, Physical>,
    scale: f64,
    alpha: f32,
) {
    let Some((surface, caches)) = glass_of else {
        elements.extend(rendered.into_iter().map(SceneElement::Surface));
        return;
    };
    for (index, element) in rendered.into_iter().enumerate() {
        // One cache per element of the tree: two elements sharing an Id
        // would be captured again at every frame.
        let cache = caches.entry((surface.clone(), index)).or_default();
        let shape = element.geometry(scale.into());
        let under = alpha_glass(
            &element,
            cache,
            shaders,
            glass,
            output_size,
            shape,
            [0.0; 4],
            scale,
            alpha,
        );
        elements.push(SceneElement::Surface(element));
        elements.extend(under);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(color: Rgba, border: i32) -> Shape {
        Shape {
            outline: Rect::new(100, 100, 400, 300),
            area: Rect::new(100, 100, 400, 300),
            color,
            radii: [0, 0, 12, 12],
            border,
        }
    }

    const OPAQUE: Rgba = Rgba {
        r: 10,
        g: 20,
        b: 30,
        a: 255,
    };

    #[test]
    fn an_opaque_fill_hides_what_is_under_it_but_its_corners() {
        let regions = opaque_part(shape(OPAQUE, 0), 1.0).unwrap();
        let area: i32 = regions.iter().map(|r| r.size.w * r.size.h).sum();
        assert_eq!(area, 398 * 298 - 2 * 11 * 11);
        // Relative to the area drawn.
        assert!(regions.iter().all(|r| r.loc.x >= 1 && r.loc.y >= 1));
    }

    #[test]
    fn see_through_shapes_hide_nothing() {
        let translucent = Rgba { a: 200, ..OPAQUE };
        assert!(opaque_part(shape(translucent, 0), 1.0).is_none());
        assert!(opaque_part(shape(OPAQUE, 2), 1.0).is_none());
        assert!(opaque_part(shape(OPAQUE, 0), 0.5).is_none());
    }

    #[test]
    fn only_the_part_drawn_counts() {
        let mut part = shape(OPAQUE, 0);
        part.area = Rect::new(100, 300, 400, 100);
        let regions = opaque_part(part, 1.0).unwrap();
        assert!(
            regions
                .iter()
                .all(|r| r.loc.y >= 0 && r.loc.y + r.size.h <= 100)
        );
    }
}
