//! The splash « Éveil », shown when the compositor starts, in the colors
//! of its theme ([`Inks`]): the backdrop of the theme fades in from the black the login screen
//! left, a point of light draws a scallop shell on the centre screen, and
//! once the shell of coquille is ready a circle of light grows from the
//! hinge of the shell and reveals the desktop, screen after screen.
//!
//! Pure decisions only (timeline, geometry, when to reveal), tested here;
//! `render/splash.rs` paints them. Times are in milliseconds of the splash,
//! slowed down with every animation (`--animation-slowdown`). The mockup is
//! `docs/maquettes/demarrage/eveil-or.html`.

use std::time::Instant;

use coquille_model::{OutputRole, Rect};

use crate::animation::Pace;
use crate::shell::ScreenInfo;
use crate::theme::{Rgba, ThemeKind};

/// A color without alpha.
pub type Rgb = (u8, u8, u8);

/// The colors of the splash in a theme. The gold theme has the brushed gold
/// of the mockup; the light and dark themes take their backdrop, and their
/// accent where the gold theme has gold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inks {
    /// The radial gradient of the backdrop, from the light to the edges.
    pub backdrop: [Rgb; 3],
    /// The micro-grid and the first halo.
    pub halo: Rgb,
    /// The second halo.
    pub halo_deep: Rgb,
    /// The two faint halos.
    pub halo_pale: Rgb,
    /// The ends of the metal of the shell and the word.
    pub metal: Rgb,
    /// Its middle, the glow of the wave and of the point of light.
    pub accent: Rgb,
    /// The brightest light: the rim of the wave, the heart of the point.
    pub light: Rgb,
}

impl Inks {
    pub const GOLD: Self = Self {
        backdrop: [(36, 27, 17), (20, 16, 11), (11, 9, 7)],
        halo: (245, 201, 106),
        halo_deep: (184, 134, 43),
        halo_pale: (255, 243, 196),
        metal: (207, 159, 62),
        accent: (245, 201, 106),
        light: (255, 248, 220),
    };

    /// The colors of `kind`, with its `accent` (ignored by the gold theme,
    /// which imposes its own).
    pub fn new(kind: ThemeKind, accent: Rgba) -> Self {
        let accent = (accent.r, accent.g, accent.b);
        match kind {
            ThemeKind::Gold => Self::GOLD,
            ThemeKind::Dark => Self {
                backdrop: [(40, 34, 70), (26, 22, 44), (20, 18, 30)],
                halo: accent,
                halo_deep: (124, 92, 245),
                halo_pale: (215, 210, 255),
                metal: mix(accent, (255, 255, 255), 0.25),
                accent,
                light: (246, 245, 255),
            },
            ThemeKind::Light => Self {
                backdrop: [(252, 251, 255), (241, 238, 251), (233, 230, 244)],
                halo: accent,
                halo_deep: (214, 120, 196),
                halo_pale: (190, 182, 245),
                metal: mix(accent, (0, 0, 0), 0.3),
                accent,
                light: (255, 255, 255),
            },
        }
    }
}

/// `a` moved towards `b` by `t`.
fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let channel = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
    (channel(a.0, b.0), channel(a.1, b.1), channel(a.2, b.2))
}

/// The backdrop fades in from black.
pub const FADE_IN: (f64, f64) = (0.0, 450.0);
/// The point of light is born at the hinge.
pub const SPARK: (f64, f64) = (120.0, 320.0);
/// It runs the outline, from the hinge round to the hinge.
pub const OUTLINE: (f64, f64) = (300.0, 1200.0);
/// The ribs burst out of the hinge together.
pub const RIBS: (f64, f64) = (1150.0, 1550.0);
/// A faint warm fill once the shell is whole.
pub const FILL: (f64, f64) = (1300.0, 1800.0);
/// A pearl of light stays at the hinge.
pub const PEARL: (f64, f64) = (1450.0, 1750.0);
/// The word fades in, its letters closing up.
pub const WORD: (f64, f64) = (700.0, 1250.0);
/// The shell is drawn: the reveal never starts before.
pub const TRACE_END: f64 = 1550.0;
/// After this, nothing of the mark changes any more but its shine.
pub const MARK_STILL: f64 = 1800.0;
/// A band of light crosses the word now and then.
pub const SHINE_START: f64 = 1100.0;
pub const SHINE_PERIOD: f64 = 2400.0;
pub const SHINE_SWEEP: f64 = 900.0;
/// The desktop is revealed by then, ready or not.
pub const CAP: f64 = 5000.0;
/// The circle grows over every screen.
pub const REVEAL: f64 = 950.0;
/// The mark swells a little and fades as the circle leaves it.
pub const MARK_OUT: f64 = 380.0;
/// Without animations, the splash only fades out.
pub const STILL_FADE: f64 = 150.0;

/// The size of the shell: the length of its longest lobe.
pub const SHELL_LENGTH: f64 = 300.0;
/// How thick its lines are.
pub const SHELL_STROKE: f32 = 8.0;
/// The word under the shell, and how high its letters are.
pub const WORD_TEXT: &str = "coquille";
pub const WORD_SIZE: f64 = 70.0;
/// Between the shell and the word.
const WORD_GAP: f64 = 64.0;
/// The circle goes this far past the farthest corner.
const REVEAL_MARGIN: f64 = 80.0;

/// The lobes of the shell, fanned out from the hinge: their direction (in
/// degrees from straight up, positive to the right), their length (a share
/// of [`SHELL_LENGTH`]) and their half-width (degrees).
const LOBES: [(f64, f64, f64); 9] = [
    (-104.0, 0.30, 15.0),
    (-78.0, 0.70, 18.0),
    (-52.0, 0.85, 18.0),
    (-26.0, 0.93, 18.0),
    (0.0, 1.00, 18.0),
    (26.0, 0.93, 18.0),
    (52.0, 0.85, 18.0),
    (78.0, 0.70, 18.0),
    (104.0, 0.30, 15.0),
];

/// Where `t` is between `from` and `to`, from 0 to 1.
pub fn progress(t: f64, (from, to): (f64, f64)) -> f64 {
    ((t - from) / (to - from)).clamp(0.0, 1.0)
}

pub fn ease_out(u: f64) -> f64 {
    1.0 - (1.0 - u).powi(3)
}

pub fn ease_in(u: f64) -> f64 {
    u.powi(3)
}

/// Slow, fast, slow: what goes from one end to the other.
pub fn ease_in_out(u: f64) -> f64 {
    if u < 0.5 {
        4.0 * u * u * u
    } else {
        1.0 - (-2.0 * u + 2.0).powi(3) / 2.0
    }
}

/// A point of the shell, around its hinge, with how far along the outline
/// it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutlinePoint {
    pub x: f64,
    pub y: f64,
    pub along: f64,
}

/// A rib, from the hinge to a cusp between two lobes, bowed outwards
/// through `control` (a quadratic curve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rib {
    pub control: (f64, f64),
    pub end: (f64, f64),
}

/// The scallop shell, its hinge at the origin, `y` going down.
#[derive(Debug, Clone, PartialEq)]
pub struct Scallop {
    /// From the hinge round to the hinge.
    pub outline: Vec<OutlinePoint>,
    pub ribs: Vec<Rib>,
    /// Left, top, right, bottom.
    pub bounds: (f64, f64, f64, f64),
}

impl Scallop {
    /// The outline in polar form around the hinge: the widest of the lobes in
    /// each direction. Where two lobes meet is a cusp, and a rib runs from it
    /// to the hinge.
    pub fn new() -> Self {
        let lobe_at = |angle: f64| {
            let mut best = (0.0, None);
            for (index, (direction, length, half)) in LOBES.iter().enumerate() {
                let u = (angle - direction) / half;
                if u.abs() < 1.0 {
                    let reach = length * SHELL_LENGTH * (1.0 - u * u).sqrt();
                    if reach > best.0 {
                        best = (reach, Some(index));
                    }
                }
            }
            best
        };
        let mut outline: Vec<OutlinePoint> = Vec::new();
        let mut cusps = Vec::new();
        let mut last_lobe = None;
        // Quarter degrees, from -119.5° to 119.5°.
        for step in 0..=956 {
            let angle = -119.5 + f64::from(step) * 0.25;
            let (reach, lobe) = lobe_at(angle);
            let radians = angle.to_radians();
            let (x, y) = (reach * radians.sin(), -reach * radians.cos());
            let along = outline
                .last()
                .map_or(0.0, |last| last.along + (x - last.x).hypot(y - last.y));
            outline.push(OutlinePoint { x, y, along });
            if let (Some(last), Some(lobe)) = (last_lobe, lobe) {
                if last != lobe {
                    cusps.push((x, y, angle));
                }
            }
            if lobe.is_some() {
                last_lobe = lobe;
            }
        }
        let ribs = cusps
            .into_iter()
            .map(|(x, y, angle)| {
                let length = x.hypot(y);
                let (nx, ny) = (-y / length, x / length);
                let bow = 0.07 * length * angle.signum();
                Rib {
                    control: (x / 2.0 + nx * bow, y / 2.0 + ny * bow),
                    end: (x, y),
                }
            })
            .collect();
        let bounds = outline.iter().fold(
            (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
            |(left, top, right, bottom), point| {
                (
                    left.min(point.x),
                    top.min(point.y),
                    right.max(point.x),
                    bottom.max(point.y),
                )
            },
        );
        Self {
            outline,
            ribs,
            bounds,
        }
    }

    /// The length of the outline.
    pub fn length(&self) -> f64 {
        self.outline.last().map_or(0.0, |point| point.along)
    }

    pub fn height(&self) -> f64 {
        self.bounds.3 - self.bounds.1
    }
}

impl Default for Scallop {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the splash is, in the global space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// The hinge of the shell, where the circle of the reveal starts.
    pub hinge: (f64, f64),
    /// Where the word sits: its centre, on its baseline.
    pub word: (f64, f64),
    /// Past the farthest corner of every screen, from the hinge.
    pub reach: f64,
}

impl Layout {
    /// The shell and the word, one above the other, in the middle of the
    /// centre screen (or of the first one).
    pub fn new(screens: &[ScreenInfo], scallop: &Scallop) -> Option<Self> {
        let center = screens
            .iter()
            .find(|screen| screen.role == OutputRole::Center)
            .or_else(|| screens.first())?
            .rect;
        let (cx, cy) = (
            f64::from(center.x) + f64::from(center.w) / 2.0,
            f64::from(center.y) + f64::from(center.h) / 2.0,
        );
        let height = scallop.height();
        let top = cy - (height + WORD_GAP + WORD_SIZE) / 2.0;
        let hinge = (cx, top - scallop.bounds.1);
        let word = (cx, top + height + WORD_GAP + WORD_SIZE * 0.8);
        let reach = screens
            .iter()
            .flat_map(|screen| corners(screen.rect))
            .map(|(x, y)| (x - hinge.0).hypot(y - hinge.1))
            .fold(0.0, f64::max)
            + REVEAL_MARGIN;
        Some(Self { hinge, word, reach })
    }
}

fn corners(rect: Rect) -> [(f64, f64); 4] {
    let (x0, y0) = (f64::from(rect.x), f64::from(rect.y));
    let (x1, y1) = (f64::from(rect.right()), f64::from(rect.bottom()));
    [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
}

/// The circle of the reveal at some instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    /// In the global space.
    pub center: (f64, f64),
    pub radius: f64,
    /// From 0 when it starts to 1 when every screen is revealed.
    pub progress: f64,
}

/// How the mark (shell and word) shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkLook {
    /// The instant of the splash it is painted at.
    pub t: f64,
    pub alpha: f64,
    /// It swells a little as the circle leaves it.
    pub scale: f64,
}

/// What the splash shows at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplashLook {
    /// Milliseconds of the splash.
    pub t: f64,
    /// How much of its backdrop shows over black.
    pub fade: f64,
    /// How opaque the whole splash is: below 1 only while it fades out,
    /// without animations.
    pub alpha: f64,
    pub wave: Option<Wave>,
    pub mark: Option<MarkLook>,
    /// When the reveal starts, once known.
    reveal: Option<f64>,
    layout: Layout,
    animated: bool,
}

impl SplashLook {
    /// Where the circle starts, in the global space.
    pub fn hinge(&self) -> (f64, f64) {
        self.layout.hinge
    }

    /// When the circle reaches `rect` (global space): a panel of the shell
    /// comes in then, not before.
    pub fn arrival(&self, rect: Rect) -> Option<f64> {
        let start = self.reveal?;
        if !self.animated {
            return Some(start);
        }
        let (hx, hy) = self.layout.hinge;
        let nearest_x = hx.clamp(f64::from(rect.x), f64::from(rect.right()));
        let nearest_y = hy.clamp(f64::from(rect.y), f64::from(rect.bottom()));
        let distance = (nearest_x - hx).hypot(nearest_y - hy);
        if distance == 0.0 {
            return Some(start);
        }
        // The share of the reveal at which the radius passes `distance`.
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let middle = (low + high) / 2.0;
            if ease_in_out(middle) * self.layout.reach < distance {
                low = middle;
            } else {
                high = middle;
            }
        }
        Some(start + high * REVEAL)
    }

    /// Whether a panel of the shell at `rect` may show yet.
    pub fn shows(&self, rect: Rect) -> bool {
        self.arrival(rect).is_some_and(|at| self.t >= at)
    }
}

/// What made the reveal start without the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reveal {
    /// The shell was ready (and the shell drawn).
    Ready,
    /// [`CAP`] went by first.
    Capped,
}

/// The splash, from the first frame to the desktop.
#[derive(Debug, Clone)]
pub struct Splash {
    start: Instant,
    slowdown: f64,
    animated: bool,
    layout: Layout,
    reveal: Option<f64>,
}

impl Splash {
    /// A splash starting `now` over `screens`; none without a screen.
    pub fn new(
        now: Instant,
        pace: Pace,
        screens: &[ScreenInfo],
        scallop: &Scallop,
    ) -> Option<Self> {
        Some(Self {
            start: now,
            slowdown: pace.slowdown(),
            animated: pace.enabled(),
            layout: Layout::new(screens, scallop)?,
            reveal: None,
        })
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Milliseconds of the splash at `now`.
    pub fn time(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.start).as_secs_f64() * 1000.0 / self.slowdown
    }

    /// Tells whether the shell is ready: the reveal starts once it is and
    /// the shell is drawn, or at [`CAP`]. Says why, the once it starts.
    pub fn advance(&mut self, now: Instant, ready: bool) -> Option<Reveal> {
        if self.reveal.is_some() {
            return None;
        }
        let t = self.time(now);
        let earliest = if self.animated { TRACE_END } else { 0.0 };
        if ready {
            self.reveal = Some(t.max(earliest).min(CAP));
            Some(Reveal::Ready)
        } else if t >= CAP {
            self.reveal = Some(CAP);
            Some(Reveal::Capped)
        } else {
            None
        }
    }

    /// The desktop is all there: the splash can go.
    pub fn is_over(&self, now: Instant) -> bool {
        let length = if self.animated { REVEAL } else { STILL_FADE };
        self.reveal
            .is_some_and(|start| self.time(now) >= start + length)
    }

    pub fn look(&self, now: Instant) -> SplashLook {
        let t = self.time(now);
        let base = SplashLook {
            t,
            fade: 1.0,
            alpha: 1.0,
            wave: None,
            // Without animations, the mark is there whole, without its shine.
            mark: Some(MarkLook {
                t: MARK_STILL + 200.0,
                alpha: 1.0,
                scale: 1.0,
            }),
            reveal: self.reveal,
            layout: self.layout,
            animated: self.animated,
        };
        if !self.animated {
            let alpha = self
                .reveal
                .map_or(1.0, |start| 1.0 - progress(t, (start, start + STILL_FADE)));
            return SplashLook { alpha, ..base };
        }
        let fade = ease_out(progress(t, FADE_IN));
        let (wave, out) = match self.reveal {
            Some(start) if t >= start => {
                let progress = progress(t, (start, start + REVEAL));
                let wave = Wave {
                    center: self.layout.hinge,
                    radius: ease_in_out(progress) * self.layout.reach,
                    progress,
                };
                (Some(wave), ((t - start) / MARK_OUT).clamp(0.0, 1.0))
            }
            _ => (None, 0.0),
        };
        let alpha = 1.0 - ease_in(out);
        let mark = (alpha > 0.0).then_some(MarkLook {
            t,
            alpha,
            scale: 1.0 + 0.08 * ease_out(out),
        });
        SplashLook {
            fade,
            wave,
            mark,
            ..base
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use coquille_model::{OutputId, Scale};

    use super::*;

    #[test]
    fn every_theme_has_its_splash() {
        let accent = Rgba::rgb(0x5b_63_e6);
        assert_eq!(Inks::new(ThemeKind::Gold, accent), Inks::GOLD);
        let light = Inks::new(ThemeKind::Light, accent);
        let dark = Inks::new(ThemeKind::Dark, accent);
        assert_eq!(light.accent, (0x5b, 0x63, 0xe6));
        assert_eq!(dark.halo, (0x5b, 0x63, 0xe6));
        // The light backdrop is light, the dark one dark.
        let sum = |c: Rgb| u32::from(c.0) + u32::from(c.1) + u32::from(c.2);
        assert!(light.backdrop.iter().all(|c| sum(*c) > 600));
        assert!(dark.backdrop.iter().all(|c| sum(*c) < 200));
        // The metal of the word stands out from its backdrop.
        assert!(sum(light.metal) < sum(light.accent));
        assert!(sum(dark.metal) > sum(dark.accent));
    }

    fn screens() -> Vec<ScreenInfo> {
        let screen = |id, role, x, w, h| ScreenInfo {
            id: OutputId(id),
            role,
            rect: Rect::new(x, 0, w, h),
            scale: Scale::ONE,
        };
        vec![
            screen(0, OutputRole::Left, 0, 1920, 1080),
            screen(1, OutputRole::Center, 1920, 3440, 1440),
            screen(2, OutputRole::Right, 5360, 1920, 1080),
        ]
    }

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn splash(pace: Pace) -> (Splash, Instant) {
        let start = Instant::now();
        let splash = Splash::new(start, pace, &screens(), &Scallop::new()).unwrap();
        (splash, start)
    }

    #[test]
    fn the_shell_is_closed_and_ribbed() {
        let scallop = Scallop::new();
        let (first, last) = (scallop.outline[0], *scallop.outline.last().unwrap());
        assert!(first.x.hypot(first.y) < 1.0 && last.x.hypot(last.y) < 1.0);
        // One rib between each pair of lobes.
        assert_eq!(scallop.ribs.len(), LOBES.len() - 1);
        let (left, top, right, bottom) = scallop.bounds;
        assert!((right + left).abs() < 1.0, "symmetric");
        // The outer lobes fall a little below the hinge.
        assert!(top < -280.0 && bottom > 0.0 && bottom < 40.0);
        assert!(right - left > 350.0 && right - left < 450.0);
    }

    #[test]
    fn the_mark_sits_in_the_middle_of_the_centre_screen() {
        let scallop = Scallop::new();
        let layout = Layout::new(&screens(), &scallop).unwrap();
        assert_eq!(layout.hinge.0, 1920.0 + 1720.0);
        let top = layout.hinge.1 + scallop.bounds.1;
        let bottom = layout.word.1 + WORD_SIZE * 0.2;
        assert!(
            (top + bottom - 1440.0).abs() < 2.0,
            "centred: {top} {bottom}"
        );
        assert!(layout.reach > 7280.0 - layout.hinge.0);
        assert!(Layout::new(&[], &scallop).is_none());
    }

    #[test]
    fn the_reveal_waits_for_the_shell_and_for_the_drawing() {
        let (mut splash, start) = splash(Pace::default());
        assert_eq!(splash.advance(start + at(400), false), None);
        assert_eq!(splash.advance(start + at(700), true), Some(Reveal::Ready));
        // Ready early: the shell is drawn first.
        assert!(splash.look(start + at(1500)).wave.is_none());
        let wave = splash.look(start + at(1600)).wave.unwrap();
        assert!(wave.radius > 0.0 && wave.progress < 0.1);
        assert!(!splash.is_over(start + at(1550 + 900)));
        assert!(splash.is_over(start + at(1550 + 950)));
        // Decided once.
        assert_eq!(splash.advance(start + at(1700), true), None);
    }

    #[test]
    fn a_late_shell_is_revealed_when_ready() {
        let (mut splash, start) = splash(Pace::default());
        assert_eq!(splash.advance(start + at(3000), true), Some(Reveal::Ready));
        assert!(splash.look(start + at(2999)).wave.is_none());
        assert!(splash.look(start + at(3001)).wave.is_some());
    }

    #[test]
    fn the_desktop_is_revealed_at_the_cap_ready_or_not() {
        let (mut splash, start) = splash(Pace::default());
        assert_eq!(splash.advance(start + at(4999), false), None);
        assert_eq!(
            splash.advance(start + at(5001), false),
            Some(Reveal::Capped)
        );
        assert!(splash.is_over(start + at(5000 + 950)));
    }

    #[test]
    fn slowed_down_with_every_animation() {
        let (mut splash, start) = splash(Pace::new(true, 5.0));
        assert!((splash.time(start + at(5000)) - 1000.0).abs() < 1e-6);
        assert_eq!(splash.advance(start + at(20_000), false), None);
        assert_eq!(
            splash.advance(start + at(25_000), false),
            Some(Reveal::Capped)
        );
    }

    #[test]
    fn the_backdrop_fades_in_from_black() {
        let (splash, start) = splash(Pace::default());
        let first = splash.look(start);
        assert_eq!(first.fade, 0.0);
        assert_eq!(first.alpha, 1.0);
        assert_eq!(splash.look(start + at(450)).fade, 1.0);
    }

    #[test]
    fn the_mark_swells_and_fades_as_the_circle_leaves() {
        let (mut splash, start) = splash(Pace::default());
        splash.advance(start + at(2000), true);
        let still = splash.look(start + at(1999)).mark.unwrap();
        assert_eq!((still.alpha, still.scale), (1.0, 1.0));
        let leaving = splash.look(start + at(2200)).mark.unwrap();
        assert!(leaving.alpha < 1.0 && leaving.scale > 1.0);
        assert!(splash.look(start + at(2000 + 380)).mark.is_none());
    }

    #[test]
    fn panels_come_in_as_the_circle_reaches_them() {
        let (mut splash, start) = splash(Pace::default());
        let centre_bar = Rect::new(1920, 0, 48, 1440);
        let left_bar = Rect::new(0, 0, 48, 1080);
        assert!(!splash.look(start + at(1000)).shows(centre_bar));
        splash.advance(start + at(1000), true);
        let look = splash.look(start + at(1550));
        let (centre, left) = (
            look.arrival(centre_bar).unwrap(),
            look.arrival(left_bar).unwrap(),
        );
        assert!(1550.0 < centre && centre < left && left <= 1550.0 + 950.0);
        assert!(!splash.look(start + at(1550)).shows(centre_bar));
        assert!(splash.look(start + at(2500)).shows(left_bar));
        // Under the hinge: at once.
        let (hx, hy) = splash.layout().hinge;
        let under = Rect::new(hx as i32 - 50, hy as i32 - 50, 100, 100);
        assert_eq!(look.arrival(under), Some(1550.0));
    }

    #[test]
    fn without_animations_it_only_fades_out() {
        let (mut splash, start) = splash(Pace::new(false, 1.0));
        let look = splash.look(start);
        assert_eq!((look.fade, look.alpha), (1.0, 1.0));
        assert!(look.wave.is_none());
        assert_eq!(splash.advance(start + at(300), true), Some(Reveal::Ready));
        assert!(
            splash
                .look(start + at(300))
                .shows(Rect::new(0, 0, 48, 1080))
        );
        assert!((splash.look(start + at(375)).alpha - 0.5).abs() < 1e-6);
        assert!(splash.is_over(start + at(450)));
    }
}
