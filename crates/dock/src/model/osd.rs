//! The on-screen indicator of the hardware keys: a small pill that tells the
//! new volume, the mute of the sound or of the microphone, or the
//! brightness, for a moment after the key, then goes by itself.

use std::time::{Duration, Instant};

use coquille_model::OutputRole;

/// How long the pill stays after the last key.
pub const SHOWN_FOR: Duration = Duration::from_millis(1500);
/// Its size, in logical pixels.
pub const WIDTH: u32 = 240;
pub const HEIGHT: u32 = 48;
/// Its distance from the bottom of the screen.
pub const MARGIN: i32 = 96;

/// What the pill tells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reading {
    /// The volume of the output, from 0 to 1, and whether it is muted.
    Volume { level: f32, muted: bool },
    /// The microphone is muted or listens.
    Microphone { muted: bool },
    /// The brightness of the screens, from 0 to 1.
    Brightness { level: f32 },
}

impl Reading {
    /// The level the gauge shows, if the reading has one: none when muted.
    pub fn level(self) -> Option<f32> {
        match self {
            Self::Volume { muted: true, .. } | Self::Microphone { .. } => None,
            Self::Volume { level, .. } | Self::Brightness { level } => Some(level.clamp(0.0, 1.0)),
        }
    }

    /// The words of the pill.
    pub fn label(self) -> String {
        match self {
            Self::Volume { muted: true, .. } => "Son coupé".to_owned(),
            Self::Volume { level, .. } => format!("Volume {} %", percent(level)),
            Self::Microphone { muted: true } => "Micro coupé".to_owned(),
            Self::Microphone { muted: false } => "Micro activé".to_owned(),
            Self::Brightness { level } => format!("Luminosité {} %", percent(level)),
        }
    }
}

fn percent(level: f32) -> u32 {
    (level.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// The pill on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Osd {
    pub reading: Reading,
    pub screen: OutputRole,
    pub until: Instant,
}

impl Osd {
    pub fn new(reading: Reading, screen: OutputRole, now: Instant) -> Self {
        Self {
            reading,
            screen,
            until: now + SHOWN_FOR,
        }
    }

    pub fn expired(&self, now: Instant) -> bool {
        now >= self.until
    }
}

/// The screen the pill shows on: the preferred one (the dock's) unless a
/// game holds it, else the first screen no game holds; none when games hold
/// them all, so that nothing ever covers a game.
pub fn screen_for(
    preferred: Option<OutputRole>,
    screens: &[OutputRole],
    anchored: &[OutputRole],
) -> Option<OutputRole> {
    let free = |role: &OutputRole| !anchored.contains(role);
    preferred
        .filter(free)
        .or_else(|| screens.iter().copied().find(free))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_goes_after_its_time() {
        let now = Instant::now();
        let osd = Osd::new(Reading::Brightness { level: 0.5 }, OutputRole::Left, now);

        assert!(!osd.expired(now));
        assert!(!osd.expired(now + Duration::from_millis(1499)));
        assert!(osd.expired(now + SHOWN_FOR));
    }

    #[test]
    fn a_new_key_keeps_the_pill_longer() {
        let now = Instant::now();
        let first = Osd::new(Reading::Brightness { level: 0.5 }, OutputRole::Left, now);
        let later = now + Duration::from_secs(1);
        let second = Osd::new(Reading::Brightness { level: 0.55 }, OutputRole::Left, later);

        assert!(first.expired(now + Duration::from_millis(1600)));
        assert!(!second.expired(now + Duration::from_millis(1600)));
    }

    #[test]
    fn the_words_say_the_level_or_the_mute() {
        let volume = Reading::Volume {
            level: 0.554,
            muted: false,
        };
        assert_eq!(volume.label(), "Volume 55 %");
        assert_eq!(volume.level(), Some(0.554));

        let muted = Reading::Volume {
            level: 0.5,
            muted: true,
        };
        assert_eq!(muted.label(), "Son coupé");
        assert_eq!(muted.level(), None);

        assert_eq!(Reading::Microphone { muted: true }.label(), "Micro coupé");
        assert_eq!(Reading::Microphone { muted: false }.label(), "Micro activé");
        assert_eq!(Reading::Brightness { level: 1.2 }.level(), Some(1.0));
    }

    #[test]
    fn the_pill_never_shows_over_a_game() {
        use OutputRole::*;
        let all = [Left, Center, Right];

        assert_eq!(screen_for(Some(Left), &all, &[]), Some(Left));
        assert_eq!(screen_for(Some(Center), &all, &[Center]), Some(Left));
        assert_eq!(screen_for(None, &all, &[Left]), Some(Center));
        assert_eq!(screen_for(Some(Center), &[Center], &[Center]), None);
    }
}
