//! Drawing the startup splash: its backdrop on each screen (a shader, the
//! circle of the reveal included) and its mark on the centre screen, the
//! scallop shell and the word painted with tiny-skia, again at each frame
//! while they move. See `splash.rs` for what shows when.

use coquille_model::{Rect, Scale};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::backend::renderer::gles::element::PixelShaderElement;
use smithay::backend::renderer::gles::{GlesRenderer, Uniform};
use smithay::utils::{Logical, Rectangle, Transform as BufferTransform};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint, PathBuilder,
    Pixmap, Point, RadialGradient, Shader, SpreadMode, Stroke, Transform,
};
use tracing::warn;

use super::scene::{SceneElement, image, rectangle};
use super::shaders::Shaders;
use crate::decoration::paint::{Letter, Painter};
use crate::splash::{
    FILL, Inks, Layout, MARK_STILL, MarkLook, OUTLINE, PEARL, RIBS, Rgb, SHELL_STROKE,
    SHINE_PERIOD, SHINE_START, SHINE_SWEEP, SPARK, Scallop, SplashLook, WORD, WORD_SIZE, WORD_TEXT,
    ease_in_out, ease_out, progress,
};

/// Half the width of the word at its widest.
const WORD_HALF_WIDTH: i32 = 340;
/// Room around the shell for the glow of the point of light.
const MARK_MARGIN: f64 = 60.0;

/// What the splash shows on a frame, ready to draw.
pub struct SplashLayer {
    pub look: SplashLook,
    /// Every screen, in the global space.
    pub screens: Vec<Rect>,
    /// The mark as painted (the shell, the word), with where each part
    /// goes in the global space before it swells.
    pub marks: Vec<(MemoryRenderBuffer, Rect)>,
    /// The colors of the theme.
    pub inks: Inks,
}

/// What a painted part of the mark looks like: painted again only when it
/// changes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    scale: f64,
    /// The instant it shows, in milliseconds, or `None` once it stands still.
    at: Option<u64>,
}

/// The shell of the splash, the letters of its word, and the parts of the
/// mark last painted.
pub struct SplashArt {
    pub scallop: Scallop,
    pub inks: Inks,
    shell: Option<(Key, MemoryRenderBuffer)>,
    word: Option<(Key, MemoryRenderBuffer)>,
    letters: Option<(f64, Vec<Letter>)>,
}

impl Default for SplashArt {
    fn default() -> Self {
        Self {
            scallop: Scallop::default(),
            inks: Inks::GOLD,
            shell: None,
            word: None,
            letters: None,
        }
    }
}

impl SplashArt {
    /// The colors of the theme: what was painted in others goes.
    pub fn set_inks(&mut self, inks: Inks) {
        if self.inks != inks {
            self.inks = inks;
            self.shell = None;
            self.word = None;
        }
    }

    /// Where the shell goes, around its hinge, logical.
    fn shell_area(&self) -> Rect {
        let (left, top, right, bottom) = self.scallop.bounds;
        let x = (left - MARK_MARGIN).floor() as i32;
        let y = (top - MARK_MARGIN).floor() as i32;
        Rect::new(
            x,
            y,
            (right + MARK_MARGIN).ceil() as i32 - x,
            (bottom + MARK_MARGIN).ceil() as i32 - y,
        )
    }

    /// Where the word goes, around the hinge, logical.
    fn word_area(layout: &Layout) -> Rect {
        let baseline = layout.word.1 - layout.hinge.1;
        let top = (baseline - WORD_SIZE * 1.05).floor() as i32;
        let bottom = (baseline + WORD_SIZE * 0.4).ceil() as i32;
        Rect::new(-WORD_HALF_WIDTH, top, 2 * WORD_HALF_WIDTH, bottom - top)
    }

    /// The parts of the mark that show on `view`, painted for `mark` at
    /// `scale`, each with where it goes in the global space.
    pub fn marks(
        &mut self,
        painter: &mut Painter,
        mark: &MarkLook,
        layout: &Layout,
        scale: f64,
        view: Rect,
    ) -> Vec<(MemoryRenderBuffer, Rect)> {
        let hinge = (layout.hinge.0.round() as i32, layout.hinge.1.round() as i32);
        let place = |area: Rect| Rect::new(hinge.0 + area.x, hinge.1 + area.y, area.w, area.h);
        let (shell, word) = (place(self.shell_area()), place(Self::word_area(layout)));
        // Not painted for a screen it does not show on (it swells a little).
        let near = |rect: Rect| {
            let grown = Rect::new(
                rect.x - rect.w / 8,
                rect.y - rect.h / 8,
                rect.w * 5 / 4,
                rect.h * 5 / 4,
            );
            overlaps(grown, view)
        };
        let mut marks = Vec::new();
        let t = mark.t;
        if near(shell) {
            let key = Key {
                scale,
                at: (t < MARK_STILL).then_some(t as u64),
            };
            let area = self.shell_area();
            let scallop = &self.scallop;
            let inks = self.inks;
            let buffer = cached(&mut self.shell, key, area, scale, |pixmap, s| {
                let at =
                    Transform::from_row(s, 0.0, 0.0, s, -area.x as f32 * s, -area.y as f32 * s);
                paint_shell(pixmap, scallop, &inks, t, at);
            });
            marks.extend(buffer.map(|buffer| (buffer, shell)));
        }
        if near(word) && t > WORD.0 {
            let key = Key {
                scale,
                at: (t < WORD.1 || shine(t).is_some()).then_some(t as u64),
            };
            if self.letters.as_ref().is_none_or(|(at, _)| *at != scale) {
                let letters = painter.letters(WORD_TEXT, WORD_SIZE as f32, scale as f32);
                self.letters = Some((scale, letters));
            }
            let letters = self
                .letters
                .as_ref()
                .map_or(&[][..], |(_, letters)| letters);
            let area = Self::word_area(layout);
            let baseline = (layout.word.1 - layout.hinge.1) as f32 - area.y as f32;
            let inks = self.inks;
            let buffer = cached(&mut self.word, key, area, scale, |pixmap, s| {
                paint_word(pixmap, letters, &inks, t, (-area.x as f32, baseline), s);
            });
            marks.extend(buffer.map(|buffer| (buffer, word)));
        }
        marks
    }
}

/// The part of the mark cached in `slot`, painted again by `paint` (on a
/// pixmap of `area` at `scale`) when `key` changed.
fn cached(
    slot: &mut Option<(Key, MemoryRenderBuffer)>,
    key: Key,
    area: Rect,
    scale: f64,
    paint: impl FnOnce(&mut Pixmap, f32),
) -> Option<MemoryRenderBuffer> {
    if let Some((painted, buffer)) = slot {
        if *painted == key {
            return Some(buffer.clone());
        }
    }
    let pixels = Scale::new(scale).physical(area.size());
    let mut pixmap = Pixmap::new(pixels.w.max(1) as u32, pixels.h.max(1) as u32)?;
    paint(&mut pixmap, scale as f32);
    let buffer = MemoryRenderBuffer::from_slice(
        pixmap.data(),
        Fourcc::Abgr8888,
        (pixmap.width() as i32, pixmap.height() as i32),
        1,
        BufferTransform::Normal,
        None,
    );
    *slot = Some((key, buffer.clone()));
    Some(buffer)
}

/// Where the band of light is across the word, from 0 to 1, while it is.
fn shine(t: f64) -> Option<f64> {
    if t <= SHINE_START {
        return None;
    }
    let phase = ((t - SHINE_START) % SHINE_PERIOD) / SHINE_SWEEP;
    (phase < 1.0).then_some(phase)
}

fn color(rgb: Rgb, alpha: f64) -> Color {
    Color::from_rgba8(
        rgb.0,
        rgb.1,
        rgb.2,
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// The metal of the theme (brushed gold on the gold theme) across `from`
/// to `to`.
fn metal(inks: &Inks, from: Point, to: Point, alpha: f64) -> Option<Shader<'static>> {
    LinearGradient::new(
        from,
        to,
        vec![
            GradientStop::new(0.0, color(inks.metal, alpha)),
            GradientStop::new(0.5, color(inks.accent, alpha)),
            GradientStop::new(1.0, color(inks.metal, alpha)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )
}

/// A round glow of light at `(x, y)`, `strength` from 0 to 1.
fn glow(
    pixmap: &mut Pixmap,
    inks: &Inks,
    (x, y): (f32, f32),
    radius: f32,
    strength: f64,
    at: Transform,
) {
    if strength <= 0.0 || radius <= 0.0 {
        return;
    }
    let center = Point::from_xy(x, y);
    let Some(shader) = RadialGradient::new(
        center,
        0.0,
        center,
        radius,
        vec![
            GradientStop::new(0.0, color(inks.light, 0.95 * strength)),
            GradientStop::new(0.28, color(inks.accent, 0.42 * strength)),
            GradientStop::new(1.0, color(inks.accent, 0.0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(rect) =
        tiny_skia::Rect::from_xywh(x - radius, y - radius, radius * 2.0, radius * 2.0)
    {
        pixmap.fill_rect(rect, &paint, at, None);
    }
}

/// The shell as drawn at `t`, its hinge at the origin of `at`.
fn paint_shell(pixmap: &mut Pixmap, scallop: &Scallop, inks: &Inks, t: f64, at: Transform) {
    if t < SPARK.0 {
        return;
    }
    let (left, top, right, bottom) = scallop.bounds;
    let corner = |x: f64, y: f64| Point::from_xy(x as f32, y as f32);
    let Some(brushed) = metal(inks, corner(left, top), corner(right, bottom), 1.0) else {
        return;
    };
    let stroke = Stroke {
        width: SHELL_STROKE,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let lines = Paint {
        shader: brushed,
        anti_alias: true,
        ..Paint::default()
    };

    // A faint warm fill once the shell is whole.
    let filled = ease_out(progress(t, FILL));
    if filled > 0.0 {
        let mut path = PathBuilder::new();
        for (index, point) in scallop.outline.iter().enumerate() {
            let (x, y) = (point.x as f32, point.y as f32);
            if index == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        path.close();
        if let Some(path) = path.finish() {
            let mut paint = Paint::default();
            paint.set_color(color(inks.accent, 0.07 * filled));
            paint.anti_alias = true;
            pixmap.fill_path(&path, &paint, FillRule::Winding, at, None);
        }
    }

    // The outline, from the hinge round to the hinge, as far as the light
    // went.
    let target = ease_in_out(progress(t, OUTLINE)) * scallop.length();
    let mut tip = (0.0, 0.0);
    if target > 0.0 {
        let mut path = PathBuilder::new();
        path.move_to(0.0, 0.0);
        for pair in scallop.outline.windows(2) {
            let (before, point) = (pair[0], pair[1]);
            if point.along >= target {
                let u = (target - before.along) / (point.along - before.along).max(1e-6);
                tip = (
                    before.x + (point.x - before.x) * u,
                    before.y + (point.y - before.y) * u,
                );
                path.line_to(tip.0 as f32, tip.1 as f32);
                break;
            }
            path.line_to(point.x as f32, point.y as f32);
            tip = (point.x, point.y);
        }
        if let Some(path) = path.finish() {
            pixmap.stroke_path(&path, &lines, &stroke, at, None);
        }
    }

    // The ribs, bursting out of the hinge together.
    let grown = ease_out(progress(t, RIBS));
    if grown > 0.0 {
        for rib in &scallop.ribs {
            let mut path = PathBuilder::new();
            path.move_to(0.0, 0.0);
            let mut end = (0.0, 0.0);
            for step in 1..=24 {
                let u = grown * f64::from(step) / 24.0;
                let v = 1.0 - u;
                end = (
                    2.0 * v * u * rib.control.0 + u * u * rib.end.0,
                    2.0 * v * u * rib.control.1 + u * u * rib.end.1,
                );
                path.line_to(end.0 as f32, end.1 as f32);
            }
            if let Some(path) = path.finish() {
                pixmap.stroke_path(&path, &lines, &stroke, at, None);
            }
            if grown < 1.0 {
                glow(
                    pixmap,
                    inks,
                    (end.0 as f32, end.1 as f32),
                    22.0,
                    1.0 - grown,
                    at,
                );
            }
        }
    }

    // The point of light: born at the hinge, running the outline, back home
    // as a pearl.
    if t < OUTLINE.1 {
        let spark = ease_out(progress(t, SPARK));
        glow(pixmap, inks, (tip.0 as f32, tip.1 as f32), 48.0, spark, at);
    }
    let pearl = ease_out(progress(t, PEARL));
    if pearl > 0.0 {
        glow(
            pixmap,
            inks,
            (0.0, 8.0),
            (18.0 + 14.0 * pearl) as f32,
            0.9,
            at,
        );
    }
}

/// The word at `t`, centred on `(x, baseline)` (logical, in the pixmap
/// `s` times larger): it fades in as its letters close up, then a band of
/// light crosses it now and then. Light only falls on the letters.
fn paint_word(
    pixmap: &mut Pixmap,
    letters: &[Letter],
    inks: &Inks,
    t: f64,
    (x, baseline): (f32, f32),
    s: f32,
) {
    let shown = ease_out(progress(t, WORD));
    if shown <= 0.0 || letters.is_empty() {
        return;
    }
    let Some(mut coverage) = Mask::new(pixmap.width(), pixmap.height()) else {
        return;
    };
    let size = WORD_SIZE as f32;
    let spacing = size * (0.46 - 0.14 * shown as f32) * s;
    let gaps = letters.len().saturating_sub(1) as f32;
    let total = letters.iter().map(|letter| letter.advance).sum::<f32>() + spacing * gaps;
    let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
    let data = coverage.data_mut();
    let mut pen = x * s - total / 2.0;
    let line = (baseline * s).round() as i32;
    for letter in letters {
        let (left, top) = (pen.round() as i32 + letter.left, line + letter.top);
        for row in 0..letter.height {
            for column in 0..letter.width {
                let (px, py) = (left + column, top + row);
                if px >= 0 && px < width && py >= 0 && py < height {
                    let ink = letter.coverage[(row * letter.width + column) as usize];
                    let index = (py * width + px) as usize;
                    data[index] = data[index].max(ink);
                }
            }
        }
        pen += letter.advance + spacing;
    }
    let (start, end) = ((x * s - total / 2.0) / s, (x * s + total / 2.0) / s);
    let at = Transform::from_scale(s, s);
    let Some(text) = tiny_skia::Rect::from_ltrb(
        (start - 4.0).max(0.0),
        0.0,
        (end + 4.0).min(width as f32 / s),
        height as f32 / s,
    ) else {
        return;
    };
    let Some(brushed) = metal(
        inks,
        Point::from_xy(start, baseline - size),
        Point::from_xy(end, baseline),
        shown,
    ) else {
        return;
    };
    let paint = Paint {
        shader: brushed,
        anti_alias: true,
        ..Paint::default()
    };
    pixmap.fill_rect(text, &paint, at, Some(&coverage));

    // One narrow band at 108°.
    if let Some(phase) = shine(t) {
        let x = start - 120.0 + (end - start + 240.0) * ease_in_out(phase) as f32;
        let tilt = size * 18f32.to_radians().tan();
        let light = |alpha: f64| color(inks.light, alpha * shown);
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(x - 40.0, baseline),
            Point::from_xy(x + 40.0 + tilt, baseline - size),
            vec![
                GradientStop::new(0.0, light(0.0)),
                GradientStop::new(0.5, light(0.85)),
                GradientStop::new(1.0, light(0.0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            };
            pixmap.fill_rect(text, &paint, at, Some(&coverage));
        }
    }
}

/// The splash over `view`, topmost first: its mark, then its backdrop on
/// each screen.
pub fn elements(
    renderer: &mut GlesRenderer,
    shaders: &Shaders,
    layer: &SplashLayer,
    view: Rect,
    scale: f64,
) -> Vec<SceneElement> {
    let look = &layer.look;
    let inks = layer.inks;
    let mut elements = Vec::new();
    if let Some(mark) = look.mark {
        // It swells around the hinge.
        let hinge = look.hinge();
        let grow = |value: i32, around: f64| {
            (around + (f64::from(value) - around) * mark.scale).round() as i32
        };
        for (buffer, place) in &layer.marks {
            let shown = Rect::new(
                grow(place.x, hinge.0),
                grow(place.y, hinge.1),
                (f64::from(place.w) * mark.scale).round() as i32,
                (f64::from(place.h) * mark.scale).round() as i32,
            );
            if !overlaps(shown, view) {
                continue;
            }
            let pixels = Scale::new(scale).physical(place.size());
            let location =
                rectangle(shown.translated(coquille_model::Point::new(-view.x, -view.y)))
                    .loc
                    .to_f64()
                    .to_physical(scale);
            match image(
                renderer,
                buffer,
                location,
                (pixels.w, pixels.h).into(),
                (shown.w, shown.h).into(),
                Kind::Unspecified,
                Some((mark.alpha * look.alpha) as f32),
            ) {
                Ok(element) => elements.push(SceneElement::Texture(element)),
                Err(error) => warn!(?error, "cannot upload the mark of the splash"),
            }
        }
    }
    let wave = look.wave.map_or([0.0, 0.0, -1.0, 0.0], |wave| {
        [
            wave.center.0 as f32,
            wave.center.1 as f32,
            wave.radius as f32,
            wave.progress as f32,
        ]
    });
    let opaque = look.wave.is_none() && look.alpha >= 1.0;
    for screen in layer
        .screens
        .iter()
        .filter(|screen| overlaps(**screen, view))
    {
        let area = rectangle(screen.translated(coquille_model::Point::new(-view.x, -view.y)));
        let whole: Rectangle<i32, Logical> = Rectangle::from_size(area.size);
        elements.push(SceneElement::Shape(PixelShaderElement::new(
            shaders.splash.clone(),
            area,
            opaque.then(|| vec![whole]),
            look.alpha as f32,
            vec![
                Uniform::new("screen_origin", [screen.x as f32, screen.y as f32]),
                Uniform::new("time", (look.t / 1000.0) as f32),
                Uniform::new("fade", look.fade as f32),
                Uniform::new("wave", wave),
                Uniform::new("pixel", (1.0 / scale) as f32),
                Uniform::new("backdrop_light", rgb(inks.backdrop[0])),
                Uniform::new("backdrop_middle", rgb(inks.backdrop[1])),
                Uniform::new("backdrop_edge", rgb(inks.backdrop[2])),
                Uniform::new("halo_color", rgb(inks.halo)),
                Uniform::new("halo_deep", rgb(inks.halo_deep)),
                Uniform::new("halo_pale", rgb(inks.halo_pale)),
                Uniform::new("glow_color", rgb(inks.accent)),
                Uniform::new("light_color", rgb(inks.light)),
            ],
            Kind::Unspecified,
        )));
    }
    elements
}

/// A color as the shader takes it.
fn rgb((r, g, b): Rgb) -> [f32; 3] {
    [r, g, b].map(|channel| f32::from(channel) / 255.0)
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}
