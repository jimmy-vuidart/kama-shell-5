//! The elements of one window: its surfaces (clipped to its rounded
//! corners), a frozen picture while it moves, its title bar, shadow and
//! glass.

use super::*;

/// What the compositor draws around one window.
#[derive(Default)]
pub struct Chrome {
    /// What `titlebar` was painted from.
    pub spec: Option<TitlebarSpec>,
    pub titlebar: Option<MemoryRenderBuffer>,
    /// Window background where the client is narrower than its area.
    beside: PerView<ShapeCache>,
    /// Window background where the client is shorter than its area.
    below: PerView<ShapeCache>,
    /// Glass under a client that draws see-through glass of its own.
    pub glass: PerView<GlassCache>,
    pub titlebar_glass: PerView<GlassCache>,
    pub shadow: PerView<ShadowCache>,
    clip: PerView<ClipCache>,
    /// What the client showed at the last frame it stood still.
    pub snapshot: Vec<Piece>,
    /// The client draws its own shadow (X11 frame extents, client-side
    /// decorations): the shell adds none.
    pub own_shadow: bool,
}

/// What a client last showed of one of its surfaces: kept to draw it once
/// the client is gone.
#[derive(Debug, Clone)]
pub struct Piece {
    id: Id,
    texture: GlesTexture,
    src: Rectangle<f64, Logical>,
    transform: Transform,
    /// Where it was, from the corner of what it belongs to, in logical
    /// pixels.
    place: Area,
}

/// What `elements`, drawn with their corner at `corner`, show: the textures
/// and where they are.
pub(super) fn pieces(
    elements: &[WaylandSurfaceRenderElement<GlesRenderer>],
    corner: Point<i32, Physical>,
    scale: f64,
) -> Vec<Piece> {
    elements
        .iter()
        .filter_map(|element| {
            let WaylandSurfaceTexture::Texture(texture) = element.texture() else {
                return None;
            };
            let at = element.geometry(scale.into());
            let size = texture.size().to_f64();
            Some(Piece {
                id: Id::new(),
                texture: texture.clone(),
                src: element.src().to_logical(1.0, element.transform(), &size),
                transform: element.transform(),
                place: Area {
                    x: f64::from(at.loc.x - corner.x) / scale,
                    y: f64::from(at.loc.y - corner.y) / scale,
                    w: f64::from(at.size.w) / scale,
                    h: f64::from(at.size.h) / scale,
                },
            })
        })
        .collect()
}

/// `pieces` drawn as `look` shows what has its corner at `corner`, in the
/// view.
pub(super) fn frozen(
    renderer: &GlesRenderer,
    pieces: &[Piece],
    look: &Look,
    corner: (f64, f64),
    scale: f64,
) -> Vec<TextureRenderElement<GlesTexture>> {
    let (sx, sy) = look.scale();
    let (x, y) = look.point(corner.0, corner.1);
    pieces
        .iter()
        .map(|piece| {
            let location = Point::<f64, Physical>::from((
                ((x + piece.place.x * sx) * scale).round(),
                ((y + piece.place.y * sy) * scale).round(),
            ));
            let size = Size::<i32, Logical>::from((
                (piece.place.w * sx).round() as i32,
                (piece.place.h * sy).round() as i32,
            ));
            TextureRenderElement::from_static_texture(
                piece.id.clone(),
                renderer.context_id(),
                location,
                piece.texture.clone(),
                1,
                piece.transform,
                Some(look.alpha),
                Some(piece.src),
                Some(size),
                None,
                Kind::Unspecified,
            )
        })
        .collect()
}

/// What a window draws with.
pub enum Content<'a> {
    /// Its client's surfaces, as they are now.
    Live(&'a Window),
    /// What they last showed: the client is gone.
    Frozen,
}

/// One window to draw, in the global space.
pub struct WindowDraw<'a> {
    pub geometry: WindowGeometry,
    pub frame: Rect,
    pub titlebar: Option<Rect>,
    pub client: Rect,
    pub content: Content<'a>,
    pub chrome: &'a mut Chrome,
    /// Where its frame shows, and how opaque, in the global space.
    pub look: Look,
    /// Its client draws see-through glass of its own, with blur under it.
    pub glassy: bool,
}

/// What every window of a frame is drawn with.
pub(super) struct WindowCtx<'a> {
    pub(super) shaders: &'a Shaders,
    pub(super) theme: &'a Theme,
    pub(super) glass: &'a GlassConfig,
    pub(super) metrics: Metrics,
    pub(super) view: Rect,
    pub(super) scale: f64,
    pub(super) output_size: Size<i32, Physical>,
}

/// The elements of one window, topmost first, into `windows`; its menus
/// into `popups`.
pub(super) fn window_elements(
    renderer: &mut GlesRenderer,
    ctx: &WindowCtx<'_>,
    draw: WindowDraw<'_>,
    windows: &mut Vec<SceneElement>,
    popups: &mut Vec<SceneElement>,
) {
    let WindowDraw {
        geometry,
        frame,
        titlebar,
        client,
        content,
        chrome,
        look,
        glassy,
    } = draw;
    let (view, scale, theme, shaders, glass) =
        (ctx.view, ctx.scale, ctx.theme, ctx.shaders, ctx.glass);
    let shift = ModelPoint::new(-view.x, -view.y);
    let look = look.translated(shift);
    let (frame, client) = (frame.translated(shift), client.translated(shift));
    let bar = titlebar.map(|bar| bar.translated(shift));
    let (sx, sy) = look.scale();
    let alpha = look.alpha;
    // Corners shrink with the window, edges do not.
    let shrink = sx.min(sy).min(1.0);
    let scaled = |radius: i32| (f64::from(radius) * shrink).round() as i32;

    let decorated = !geometry.anchored;
    // Over its whole screen, a window has square corners.
    let radius = if decorated && !geometry.maximized {
        ctx.metrics.corner_radius
    } else {
        0
    };
    // Under the shell's title bar the client's top corners are square;
    // a client that draws its own bar is rounded all around.
    let top = if geometry.titlebar.is_some() {
        0
    } else {
        radius
    };
    let shown_client = look.rect(client);
    let corner = look.point(f64::from(client.x), f64::from(client.y));
    let surface_scale = (scale * sx, scale * sy);

    let live = match content {
        Content::Live(window) => window.wl_surface().map(|surface| (window, surface)),
        Content::Frozen => None,
    };
    if let Some((_, surface)) = &live {
        for (popup, offset) in PopupManager::popups_for_surface(surface) {
            let delta = offset - popup.geometry().loc;
            let location = pixel(
                corner.0 + f64::from(delta.x) * sx,
                corner.1 + f64::from(delta.y) * sy,
                scale,
            );
            popups.extend(render_elements_from_surface_tree::<_, SceneElement>(
                renderer,
                popup.wl_surface(),
                location,
                surface_scale,
                alpha,
                Kind::Unspecified,
            ));
        }
    }

    // The glass of the title bar goes under the client, not over it:
    // what it blurs is what is behind the window, never the window's own
    // content next to the bar.
    let mut titlebar_glass = None;
    if let (Some(bar), Some(buffer)) = (bar, &chrome.titlebar) {
        let at = chrome.spec.as_ref().map_or(Scale::ONE, |spec| spec.scale);
        let shown = look.rect(bar);
        match painted_as(renderer, buffer, bar.size(), shown, scale, at, alpha) {
            Ok(element) => {
                windows.push(SceneElement::Texture(element));
                if glass.blur {
                    let r = (f64::from(scaled(radius)) * scale) as f32;
                    titlebar_glass =
                        Some(SceneElement::Glass(chrome.titlebar_glass.get(view).faded(
                            shaders,
                            physical_rect(shown, scale),
                            ctx.output_size,
                            Mask::Rounded {
                                radii: [r, r, 0.0, 0.0],
                            },
                            Blur::new(glass.strength, scale),
                            alpha,
                        )));
                }
            }
            Err(error) => warn!(?error, "cannot upload a title bar"),
        }
    }

    let client_rect = physical_rect(shown_client, scale);
    let (top_px, radius_px) = (
        (f64::from(scaled(top)) * scale) as f32,
        (f64::from(scaled(radius)) * scale) as f32,
    );
    let radii = [top_px, top_px, radius_px, radius_px];
    let mut drawn = (client.w, client.h);

    if let Some((window, surface)) = &live {
        let loc = window.geometry().loc;
        let location = pixel(
            corner.0 - f64::from(loc.x) * sx,
            corner.1 - f64::from(loc.y) * sy,
            scale,
        );
        let surfaces = render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<_>>(
            renderer,
            surface,
            location,
            surface_scale,
            alpha,
            Kind::Unspecified,
        );
        // What it shows at rest is what it leaves when it closes.
        if look.is_still() {
            chrome.snapshot = pieces(&surfaces, pixel(corner.0, corner.1, scale), scale);
            let own_x11 = window.x11_surface().is_some_and(|s| {
                let e = s.frame_extents();
                e.left > 0 || e.right > 0 || e.top > 0 || e.bottom > 0
            });
            let own_csd = geometry.titlebar.is_none() && loc != (0, 0).into();
            chrome.own_shadow = own_x11 || own_csd;
        }

        let client_glass = if glassy && glass.blur {
            surfaces.first().and_then(|element| {
                alpha_glass(
                    element,
                    chrome.glass.get(view),
                    shaders,
                    glass,
                    ctx.output_size,
                    client_rect,
                    radii,
                    scale,
                    alpha,
                )
            })
        } else {
            None
        };

        if decorated {
            let output_scale = smithay::utils::Scale::from(scale);
            let clip_cache = chrome.clip.get(view);
            windows.extend(surfaces.into_iter().map(|inner| {
                // Square corners and nothing outside: the clip would change
                // nothing, and costs a shader of its own.
                if !needs_clip(inner.geometry(output_scale), client_rect, radii) {
                    return SceneElement::Surface(inner);
                }
                let id = clip_cache.id_for(inner.id(), client_rect, radii);
                SceneElement::Clipped(ClippedSurface::new(
                    id,
                    inner,
                    shaders.clip.clone(),
                    client_rect,
                    radii,
                ))
            }));
        } else {
            windows.extend(surfaces.into_iter().map(SceneElement::Surface));
        }
        windows.extend(client_glass);
        let size = window.geometry().size;
        drawn = (size.w.clamp(0, client.w), size.h.clamp(0, client.h));
    } else {
        let corner = (f64::from(client.x), f64::from(client.y));
        let elements = frozen(renderer, &chrome.snapshot, &look, corner, scale);
        if decorated {
            let clip_cache = chrome.clip.get(view);
            windows.extend(elements.into_iter().map(|inner| {
                let id = clip_cache.id_for(inner.id(), client_rect, radii);
                SceneElement::FrozenClipped(ClippedSurface::new(
                    id,
                    inner,
                    shaders.clip.clone(),
                    client_rect,
                    radii,
                ))
            }));
        } else {
            windows.extend(elements.into_iter().map(SceneElement::Frozen));
        }
    }
    windows.extend(titlebar_glass);

    // The client may draw less than its area (fixed-size dialogs, or no
    // buffer yet): the rest shows the window background. Nothing is put
    // behind the client itself, so see-through clients stay see-through.
    let (drawn_w, drawn_h) = drawn;
    let background = Shape {
        outline: shown_client,
        area: shown_client,
        color: if decorated {
            theme.surface
        } else {
            Rgba::rgb(0)
        },
        radii: [scaled(top), scaled(top), scaled(radius), scaled(radius)],
        border: 0,
    };
    if drawn_w < client.w && drawn_h > 0 {
        let area = Rect::new(client.x + drawn_w, client.y, client.w - drawn_w, drawn_h);
        let shape = Shape {
            area: look.rect(area),
            ..background
        };
        windows.push(SceneElement::Shape(chrome.beside.get(view).element(
            &shaders.rounded,
            shape,
            scale,
            alpha,
        )));
    }
    if drawn_h < client.h {
        let area = Rect::new(client.x, client.y + drawn_h, client.w, client.h - drawn_h);
        let shape = Shape {
            area: look.rect(area),
            ..background
        };
        windows.push(SceneElement::Shape(chrome.below.get(view).element(
            &shaders.rounded,
            shape,
            scale,
            alpha,
        )));
    }

    // Only a floating window casts a shadow: one over its whole screen has
    // nothing beside it to darken.
    if decorated && geometry.floating && !chrome.own_shadow {
        let (blur, dy) = if geometry.focused {
            (28.0, 8)
        } else {
            (22.0, 6)
        };
        let shadow = Shadow {
            shape: look.rect(frame),
            offset: ModelPoint::new(0, dy),
            blur,
            color: theme.shadow,
            radii: [scaled(radius) as f32; 4],
            alpha,
        };
        if overlaps(shadow.area(), Rect::new(0, 0, view.w, view.h)) {
            windows.push(SceneElement::Shape(
                chrome.shadow.get(view).element(&shaders.shadow, shadow),
            ));
        }
    }
}
