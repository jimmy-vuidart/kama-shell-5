//! Where the specular light of a metallic theme sits along an edge, and how
//! it glides after the pointer (`docs/nouveau_design/`, § 3.3): shared by
//! the programs drawn with iced (`coquille_ui::shine`) and by the liquid
//! glass of the compositor. Positions are fractions of the width, from the
//! left.

/// Where the light rests.
pub const REST: f32 = 0.24;
/// How far the light may go under the pointer.
const RANGE: (f32, f32) = (0.04, 0.96);
/// Smoothing per frame at 60 Hz: the light covers 16 % of the way left.
const LERP: f32 = 0.16;
/// Closer than this, the light is where it goes.
const SETTLED: f32 = 0.0005;

/// Where the light goes: under the pointer at `x` when it is over the span
/// `left..left + width` (`over`), at rest otherwise.
pub fn target(x: f32, left: f32, width: f32, over: bool) -> f32 {
    if over && width > 0.0 {
        ((x - left) / width).clamp(RANGE.0, RANGE.1)
    } else {
        REST
    }
}

/// The light after `elapsed` seconds on its way: the smoothing of the
/// design, per frame at 60 Hz, made independent of the frame rate. Once
/// close enough, it is exactly there.
pub fn step(current: f32, target: f32, elapsed: f32) -> f32 {
    let kept = (1.0 - LERP).powf(elapsed.max(0.0) * 60.0);
    let next = target + (current - target) * kept;
    if (next - target).abs() <= SETTLED {
        target
    } else {
        next
    }
}

/// A light on its way, with the time of its last step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light<Time> {
    pub current: f32,
    pub target: f32,
    pub last: Option<Time>,
}

impl<Time> Default for Light<Time> {
    fn default() -> Self {
        Self {
            current: REST,
            target: REST,
            last: None,
        }
    }
}

impl<Time> Light<Time> {
    /// Still on its way.
    pub fn moving(&self) -> bool {
        self.current != self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_follows_the_pointer_over_it_and_rests_elsewhere() {
        assert_eq!(target(200.0, 100.0, 200.0, true), 0.5);
        // Never quite to the ends.
        assert_eq!(target(101.0, 100.0, 200.0, true), 0.04);
        assert_eq!(target(299.0, 100.0, 200.0, true), 0.96);
        assert_eq!(target(200.0, 100.0, 200.0, false), REST);
    }

    #[test]
    fn the_light_glides_at_the_same_pace_whatever_the_frame_rate() {
        let at_60 = step(REST, 0.74, 1.0 / 60.0);
        assert!((at_60 - (REST + 0.5 * LERP)).abs() < 1e-5);

        let mut at_144 = REST;
        for _ in 0..12 {
            at_144 = step(at_144, 0.74, 1.0 / 144.0);
        }
        let mut at_60 = REST;
        for _ in 0..5 {
            at_60 = step(at_60, 0.74, 1.0 / 60.0);
        }
        assert!((at_144 - at_60).abs() < 5e-4, "{at_144} vs {at_60}");
    }

    #[test]
    fn the_light_settles_exactly_where_it_goes() {
        let mut light = 0.8;
        for _ in 0..200 {
            light = step(light, REST, 1.0 / 60.0);
        }
        assert_eq!(light, REST);
        assert_eq!(step(REST + 0.0004, REST, 1.0 / 60.0), REST);
    }
}
