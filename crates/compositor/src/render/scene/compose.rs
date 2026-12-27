//! Assembling a whole view, front to back: the lock screen alone, or the
//! desk with its windows, panels, overlays and pointer.

use super::*;

/// Builds the render elements for a locked frame: strictly the cursor and any
/// mapped `ext-session-lock-v1` surfaces overlapping `view`, over a solid black
/// background cleared by the caller. No windows, panels, decorations,
/// wallpaper, blur, switcher, or drop zones are ever included.
pub fn build_locked(
    renderer: &mut GlesRenderer,
    view: Rect,
    scale: f64,
    lock_surfaces: &[(WlSurface, Rect)],
    cursor: Option<Cursor>,
) -> Vec<SceneElement> {
    let shift = ModelPoint::new(-view.x, -view.y);
    let to_view: Point<i32, Logical> = (shift.x, shift.y).into();
    let near_view = Rect::new(
        view.x - CURSOR_REACH,
        view.y - CURSOR_REACH,
        view.w + 2 * CURSOR_REACH,
        view.h + 2 * CURSOR_REACH,
    );
    let cursor = cursor.filter(|cursor| near_view.contains(cursor.point()));

    let mut elements = Vec::new();
    push_cursor(&mut elements, renderer, cursor, to_view, scale);
    for (surface, rect) in lock_surfaces {
        if !overlaps(*rect, view) {
            continue;
        }
        let location = Point::<i32, Logical>::from((rect.x - view.x, rect.y - view.y));
        elements.extend(render_elements_from_surface_tree::<_, SceneElement>(
            renderer,
            surface,
            physical(location, scale),
            scale,
            1.0,
            Kind::Unspecified,
        ));
    }
    elements
}

/// Draws the compositor’s own session feedback above the current scene.
pub fn session_feedback(
    renderer: &mut GlesRenderer,
    buffer: &MemoryRenderBuffer,
    view: Rect,
    scale: f64,
) -> Option<SceneElement> {
    let size = crate::lock::FEEDBACK_SIZE;
    let width = size.w.min((view.w - 16).max(1));
    painted_as(
        renderer,
        buffer,
        size,
        Rect::new((view.w - width) / 2, 24, width, size.h),
        scale,
        Scale::ONE,
        1.0,
    )
    .map(SceneElement::Texture)
    .ok()
}

/// Every element of a frame, topmost first: cursor, panels above everything,
/// the shell's own panel, shell hints, menus, panels above the windows, windows from
/// the top one down, panels under them. Positions are relative to the corner of the
/// view.
pub fn build(
    renderer: &mut GlesRenderer,
    shaders: &Shaders,
    shell: &mut Shell,
    theme: &Theme,
    layers: Layers<'_>,
) -> Vec<SceneElement> {
    let Layers {
        view,
        scale,
        overlay,
        panel,
        panel_shapes,
        panels,
        cursor,
        share_panels,
        capture_output,
        dnd_icon,
        wallpapers,
        freeze,
        glass,
        panel_glass,
        bar_glass,
        drop_glass,
        bar_shadow,
        overlay_shapes,
        overlay_alpha,
        mut panel_motion,
        splash,
    } = layers;
    // The pointer shows once the desktop is there.
    let cursor = cursor.filter(|_| splash.is_none());
    let now = panel_motion.now;
    let share_elements = |renderer: &mut GlesRenderer| {
        share_panels
            .iter()
            .filter(|panel| overlaps(panel.rect, view))
            .filter_map(|panel| {
                let at = panel.rect.translated(ModelPoint::new(-view.x, -view.y));
                let element = painted_as(
                    renderer,
                    &panel.buffer,
                    crate::screencast::PANEL_SIZE,
                    at,
                    scale,
                    Scale::ONE,
                    1.0,
                )
                .ok()?;
                panel.rendered.set(true);
                Some(SceneElement::Texture(element))
            })
            .collect::<Vec<_>>()
    };
    let output_size = physical_rect(Rect::from_size(view.size()), scale).size;
    // The edge of liquid glass shows more on a light theme.
    let specular = match theme.kind {
        crate::theme::ThemeKind::Light => 0.75,
        crate::theme::ThemeKind::Dark => 0.4,
        // A gold edge, lit like brushed metal.
        crate::theme::ThemeKind::Gold => 0.6,
    };
    let edge = Edge {
        specular,
        metal: theme.metal,
    };

    if !freeze.is_empty() {
        let shift = ModelPoint::new(-view.x, -view.y);
        let to_view: Point<i32, Logical> = (shift.x, shift.y).into();
        let near_view = Rect::new(
            view.x - CURSOR_REACH,
            view.y - CURSOR_REACH,
            view.w + 2 * CURSOR_REACH,
            view.h + 2 * CURSOR_REACH,
        );
        let cursor = cursor.filter(|cursor| near_view.contains(cursor.point()));

        let mut elements = Vec::new();
        push_cursor(&mut elements, renderer, cursor, to_view, scale);

        elements.extend(share_elements(renderer));
        for shape in overlay {
            let shape = Shape {
                outline: shape.outline.translated(shift),
                area: shape.area.translated(shift),
                ..*shape
            };
            if overlaps(shape.area, Rect::new(0, 0, view.w, view.h)) {
                elements.push(SceneElement::Shape(shape_element(
                    &shaders.rounded,
                    shape,
                    scale,
                    1.0,
                )));
            }
        }

        for (buffer, rect) in freeze {
            if overlaps(*rect, view) {
                let place = rect.translated(shift);
                let at = Scale::new(scale);
                match painted(renderer, buffer, place, scale, at, Kind::Unspecified) {
                    Ok(element) => elements.push(SceneElement::Texture(element)),
                    Err(error) => warn!(?error, "cannot upload the frozen screenshot buffer"),
                }
            }
        }

        return elements;
    }
    let metrics = *shell.desk.metrics();
    // From the global space to the view.
    let shift = ModelPoint::new(-view.x, -view.y);
    let mut popups = Vec::new();
    let mut windows = Vec::new();
    let ctx = WindowCtx {
        shaders,
        theme,
        glass,
        metrics,
        view,
        scale,
        output_size,
    };

    // Closed windows fade out over the others.
    for ghost in &mut shell.ghosts {
        if capture_output.is_some_and(|id| ghost.geometry.output != id) {
            continue;
        }
        let look = ghost.exit.look(ghost.frame, now);
        if !overlaps(look.rect(ghost.frame), view) {
            continue;
        }
        window_elements(
            renderer,
            &ctx,
            WindowDraw {
                geometry: ghost.geometry,
                frame: ghost.frame,
                titlebar: ghost.titlebar,
                client: ghost.client,
                content: Content::Frozen,
                chrome: &mut ghost.chrome,
                look,
                glassy: false,
            },
            &mut windows,
            &mut popups,
        );
    }

    for managed in shell.windows.iter_mut().rev() {
        let geometry = managed.geometry;
        if capture_output.is_some_and(|id| geometry.output != id) {
            continue;
        }
        if !geometry.visible && !managed.motion.drawn_hidden(now) {
            continue;
        }
        let (frame, titlebar, client) = (managed.frame(), managed.titlebar(), managed.client());
        // A game is never animated: its buffer may go straight to the screen.
        let look = if geometry.anchored {
            Look::still(frame)
        } else {
            managed.motion.look(frame, now)
        };
        if !overlaps(look.rect(frame), view) {
            continue;
        }
        let glassy = !geometry.anchored && glass.is_glassy(&managed.app_id);
        window_elements(
            renderer,
            &ctx,
            WindowDraw {
                geometry,
                frame,
                titlebar,
                client,
                content: Content::Live(&managed.window),
                chrome: &mut managed.chrome,
                look,
                glassy,
            },
            &mut windows,
            &mut popups,
        );
    }
    // What is not on this view is left out altogether: a screen that shows
    // a single window can then hand its buffer straight to the hardware.
    let mut elements = Vec::new();
    let to_view: Point<i32, Logical> = (shift.x, shift.y).into();
    let near_view = Rect::new(
        view.x - CURSOR_REACH,
        view.y - CURSOR_REACH,
        view.w + 2 * CURSOR_REACH,
        view.h + 2 * CURSOR_REACH,
    );
    let cursor = cursor.filter(|cursor| near_view.contains(cursor.point()));
    push_cursor(&mut elements, renderer, cursor, to_view, scale);
    let share_position = elements.len();
    let dnd_reach = 320;
    let dnd_view = Rect::new(
        view.x - dnd_reach,
        view.y - dnd_reach,
        view.w + 2 * dnd_reach,
        view.h + 2 * dnd_reach,
    );
    let dnd_icon = dnd_icon.filter(|icon| dnd_view.contains(icon.point()));
    push_dnd_icon(&mut elements, renderer, dnd_icon, to_view, scale);
    elements.extend(panel_elements(
        renderer,
        shaders,
        glass,
        panel_glass,
        output_size,
        panels,
        &mut panel_motion,
        &[Layer::Overlay],
        view,
        scale,
        edge,
    ));
    if let Some(panel) = panel.filter(|panel| overlaps(panel.place, view)) {
        let look = panel.look.translated(shift);
        let place_rect = panel.place.translated(shift);
        let shown = look.rect(place_rect);
        let at = Scale::new(scale);
        let alpha = look.alpha;
        let (sx, sy) = look.scale();
        let radius = 14.0 * sx.min(sy).min(1.0);
        let size = place_rect.size();
        let foreground = painted_as(renderer, &panel.foreground, size, shown, scale, at, alpha);
        let background = painted_as(renderer, &panel.background, size, shown, scale, at, alpha);
        match foreground.and_then(|foreground| Ok((foreground, background?))) {
            Ok((foreground, background)) => {
                // Front to back: icons and names, the highlight of the
                // chosen tile (its ring over its tint), the background.
                elements.push(SceneElement::Texture(foreground));
                let (tile_sx, tile_sy) = (sx.min(1.0), sy.min(1.0));
                for ((outline, color, border), cache) in panel
                    .selection
                    .iter()
                    .rev()
                    .zip(panel_shapes.iter_mut().rev())
                {
                    let outline = look.rect(outline.translated(shift));
                    let radius = (f64::from(SWITCHER_TILE_RADIUS) * tile_sx.min(tile_sy)).round();
                    let shape = Shape {
                        outline,
                        area: outline,
                        color: *color,
                        radii: [radius as i32; 4],
                        border: *border,
                    };
                    elements.push(SceneElement::Shape(cache.get(view).element(
                        &shaders.rounded,
                        shape,
                        scale,
                        alpha,
                    )));
                }
                elements.push(SceneElement::Texture(background));
                if glass.blur {
                    let shape = physical_rect(shown, scale);
                    let radii = [(radius * scale) as f32; 4];
                    elements.push(SceneElement::Glass(bar_glass.get(view).faded(
                        shaders,
                        shape,
                        output_size,
                        Mask::Rounded { radii },
                        Blur::new(glass.strength, scale),
                        alpha,
                    )));
                }
                let shadow = Shadow {
                    shape: shown,
                    offset: ModelPoint::new(0, 4),
                    blur: 18.0,
                    color: theme.shadow,
                    radii: [radius as f32; 4],
                    alpha,
                };
                if overlaps(shadow.area(), Rect::new(0, 0, view.w, view.h)) {
                    elements.push(SceneElement::Shape(
                        bar_shadow.get(view).element(&shaders.shadow, shadow),
                    ));
                }
            }
            Err(error) => warn!(?error, "cannot upload the window switcher"),
        }
    }
    // Shell hints (drop zones) sit above every window, in the global space.
    // Each keeps its element while it stays where it is: a drag that only
    // moves the window under them damages nothing else.
    overlay_shapes.retain(|(outline, border), _| {
        overlay
            .iter()
            .any(|shape| shape.outline == *outline && shape.border == *border)
    });
    drop_glass.retain(|outline, _| overlay.iter().any(|shape| shape.outline == *outline));
    for global in overlay {
        let shape = Shape {
            outline: global.outline.translated(shift),
            area: global.area.translated(shift),
            ..*global
        };
        if overlaps(shape.area, Rect::new(0, 0, view.w, view.h)) {
            let cache = overlay_shapes
                .entry((global.outline, global.border))
                .or_default()
                .get(view);
            elements.push(SceneElement::Shape(cache.element(
                &shaders.rounded,
                shape,
                scale,
                overlay_alpha,
            )));
            if shape.border == 0 && glass.blur {
                let cache = drop_glass.entry(global.outline).or_default();
                let rect = physical_rect(shape.outline, scale);
                let radii = shape.radii.map(|r| (f64::from(r) * scale) as f32);
                elements.push(SceneElement::Glass(cache.faded(
                    shaders,
                    rect,
                    output_size,
                    Mask::Rounded { radii },
                    Blur::new(glass.strength, scale),
                    overlay_alpha,
                )));
            }
        }
    }
    // X11 menus, tooltips and dropdowns: where they ask to be, above every
    // window, the one shown last on top.
    for window in shell.visible_overrides().rev() {
        let Some(surface) = window.wl_surface() else {
            continue;
        };
        let place = window.last_configure();
        let covered = Rect::new(place.loc.x, place.loc.y, place.size.w, place.size.h);
        if !overlaps(covered, view)
            || (capture_output.is_some() && !view.contains(ModelPoint::new(covered.x, covered.y)))
        {
            continue;
        }
        let location = place.loc + to_view;
        elements.extend(render_elements_from_surface_tree::<_, SceneElement>(
            renderer,
            &surface,
            physical(location, scale),
            scale,
            1.0,
            Kind::Unspecified,
        ));
    }
    elements.extend(popups);
    elements.extend(panel_elements(
        renderer,
        shaders,
        glass,
        panel_glass,
        output_size,
        panels,
        &mut panel_motion,
        &[Layer::Top],
        view,
        scale,
        edge,
    ));
    elements.extend(windows);
    let under = [Layer::Bottom, Layer::Background];
    elements.extend(panel_elements(
        renderer,
        shaders,
        glass,
        panel_glass,
        output_size,
        panels,
        &mut panel_motion,
        &under,
        view,
        scale,
        edge,
    ));
    for (buffer, rect) in wallpapers {
        if overlaps(*rect, view) {
            let place = rect.translated(shift);
            match painted(
                renderer,
                buffer,
                place,
                scale,
                Scale::new(scale),
                Kind::Unspecified,
            ) {
                Ok(element) => elements.push(SceneElement::Texture(element)),
                Err(error) => warn!(?error, "cannot upload a wallpaper"),
            }
        }
    }
    if let Some(splash) = splash {
        let mut front = super::super::splash::elements(renderer, shaders, splash, view, scale);
        front.append(&mut elements);
        elements = front;
    }
    let share_position = if splash.is_some() { 0 } else { share_position };
    elements.splice(share_position..share_position, share_elements(renderer));
    if tracing::enabled!(tracing::Level::TRACE) {
        let glass_count = elements
            .iter()
            .filter(|e| matches!(e, SceneElement::Glass(_)))
            .count();
        tracing::trace!(?view, glass_count, "built scene elements");
    }
    elements
}
