//! Drawing primitives of the painter: paths with rounded corners, the
//! icons of the title bar buttons, fills and strokes in a scale, pixel
//! blending and the light along a metal edge.

use super::*;

pub(super) fn blend(pixel: &mut PremultipliedColorU8, [r, g, b, a]: [u8; 4]) {
    let alpha = u32::from(a);
    let over = |source: u8, under: u8| {
        ((u32::from(source) * alpha + u32::from(under) * (255 - alpha) + 127) / 255) as u8
    };
    let blended = PremultipliedColorU8::from_rgba(
        over(r, pixel.red()),
        over(g, pixel.green()),
        over(b, pixel.blue()),
        over(255, pixel.alpha()),
    );
    // Each channel is at most the new alpha, so the color is always valid.
    if let Some(blended) = blended {
        *pixel = blended;
    }
}

/// Where the light of a metallic theme rests along an edge (`coquille_ui`
/// moves it under the pointer; painted pixmaps keep it there).
pub(super) const SHINE_REST: f32 = 0.24;

/// How far the bright part of an edge spreads on each side of the light.
pub(super) const SHINE_SPREAD: f32 = 0.22;

/// The lit edge of a metallic theme, `height` high, along `x..x + width`
/// at `y`: dim at both ends, bright around the light, its peak at rest.
#[allow(clippy::too_many_arguments)]
pub(super) fn metal_edge(
    pixmap: &mut Pixmap,
    metal: &coquille_theme::Metal,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    opacity: f32,
    s: f32,
) {
    use tiny_skia::{GradientStop, LinearGradient, Point, Rect as SkiaRect, SpreadMode};

    if width <= 0.0 {
        return;
    }
    let color = |color: Rgba| {
        let alpha = (f32::from(color.a) * opacity).round() as u8;
        Color::from_rgba8(color.r, color.g, color.b, alpha)
    };
    let stops = vec![
        GradientStop::new(0.0, color(metal.border_dim)),
        GradientStop::new(SHINE_REST - SHINE_SPREAD, color(metal.border_mid)),
        GradientStop::new(SHINE_REST, color(metal.shine_peak)),
        GradientStop::new(SHINE_REST + SHINE_SPREAD, color(metal.border_mid)),
        GradientStop::new(1.0, color(metal.border_dim)),
    ];
    let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + width, y),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let Some(rect) = SkiaRect::from_xywh(x, y, width, height) else {
        return;
    };
    let mut paint = Paint {
        shader,
        ..Paint::default()
    };
    paint.anti_alias = true;
    pixmap.fill_rect(rect, &paint, Transform::from_scale(s, s), None);
}

pub(super) fn paint(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(color.r, color.g, color.b, color.a));
    paint.anti_alias = true;
    paint
}

/// A transparent pixmap for something of logical `size`: as many pixels as
/// its screen shows it with. Everything is then drawn in logical units,
/// `s` times larger (`fill`, `stroke`, `outline`, `text`).
pub(super) fn canvas(size: Size, scale: Scale) -> Option<Pixmap> {
    let pixels = scale.physical(size);
    Pixmap::new(pixels.w.try_into().ok()?, pixels.h.try_into().ok()?)
}

pub(super) fn fill(pixmap: &mut Pixmap, path: &Path, color: Rgba, s: f32) {
    pixmap.fill_path(
        path,
        &paint(color),
        FillRule::Winding,
        Transform::from_scale(s, s),
        None,
    );
}

pub(super) fn stroke(pixmap: &mut Pixmap, path: &Path, color: Rgba, s: f32) {
    outline(pixmap, path, color, ICON_STROKE, s);
}

pub(super) fn outline(pixmap: &mut Pixmap, path: &Path, color: Rgba, width: f32, s: f32) {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(
        path,
        &paint(color),
        &stroke,
        Transform::from_scale(s, s),
        None,
    );
}

/// A rectangle with one radius per corner: top-left, top-right, bottom-right,
/// bottom-left.
pub(super) fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radii: [f32; 4]) -> Option<Path> {
    // Control-point distance that makes a cubic Bézier look like a quarter circle.
    const KAPPA: f32 = 0.552_284_8;
    let limit = (w.min(h) / 2.0).max(0.0);
    let [tl, tr, br, bl] = radii.map(|radius| radius.clamp(0.0, limit));
    let (right, bottom) = (x + w, y + h);

    let mut path = PathBuilder::new();
    path.move_to(x + tl, y);
    path.line_to(right - tr, y);
    path.cubic_to(
        right - tr + tr * KAPPA,
        y,
        right,
        y + tr - tr * KAPPA,
        right,
        y + tr,
    );
    path.line_to(right, bottom - br);
    path.cubic_to(
        right,
        bottom - br + br * KAPPA,
        right - br + br * KAPPA,
        bottom,
        right - br,
        bottom,
    );
    path.line_to(x + bl, bottom);
    path.cubic_to(
        x + bl - bl * KAPPA,
        bottom,
        x,
        bottom - bl + bl * KAPPA,
        x,
        bottom - bl,
    );
    path.line_to(x, y + tl);
    path.cubic_to(x, y + tl - tl * KAPPA, x + tl - tl * KAPPA, y, x + tl, y);
    path.close();
    path.finish()
}

/// An open path tracing the top edge of a titlebar and its rounded corners.
pub(super) fn titlebar_rim(w: f32, _h: f32, radius: f32) -> Option<Path> {
    const KAPPA: f32 = 0.552_284_8;
    let r = radius.clamp(0.0, w / 2.0);
    let mut builder = PathBuilder::new();
    let y = 0.5;
    builder.move_to(0.5, r);
    builder.cubic_to(0.5, r - r * KAPPA, r - r * KAPPA, y, r, y);
    builder.line_to(w - 0.5 - r, y);
    builder.cubic_to(
        w - 0.5 - r + r * KAPPA,
        y,
        w - 0.5,
        r - r * KAPPA,
        w - 0.5,
        r,
    );
    builder.finish()
}

/// The line icon of a title bar button, centered in its cell.
pub(super) fn button_icon(button: TitlebarButton, cell: Rect) -> Option<Path> {
    let glyph = match button {
        TitlebarButton::Minimize => Glyph::Dash,
        TitlebarButton::Close => Glyph::Cross,
    };
    line_icon(glyph, cell, 5.0)
}

/// What a button shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Glyph {
    /// Minimize.
    Dash,
    /// Close.
    Cross,
}

/// The line drawing of `glyph`, `reach` pixels around the center of `cell`.
pub(super) fn line_icon(glyph: Glyph, cell: Rect, reach: f32) -> Option<Path> {
    let cx = cell.x as f32 + cell.w as f32 / 2.0;
    let cy = cell.y as f32 + cell.h as f32 / 2.0;
    let mut path = PathBuilder::new();
    let mut lines = |points: &[(f32, f32)]| {
        for (index, (x, y)) in points.iter().enumerate() {
            if index == 0 {
                path.move_to(cx + x, cy + y);
            } else {
                path.line_to(cx + x, cy + y);
            }
        }
    };
    let r = reach;
    match glyph {
        Glyph::Dash => lines(&[(-r - 0.5, 0.0), (r + 0.5, 0.0)]),
        Glyph::Cross => {
            lines(&[(-r, -r), (r, r)]);
            lines(&[(r, -r), (-r, r)]);
        }
    }
    path.finish()
}
