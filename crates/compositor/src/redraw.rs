//! Which screens are due a frame, and which must be drawn whole.
//!
//! Kept per screen, so that a client drawing on one screen (a video on the
//! left) or the pointer moving there does not wake the others: a game on the
//! centre screen keeps its own pace. Asking for every screen stays possible,
//! for what changes everywhere (the theme, an animation, a window moved by
//! the model).

use coquille_model::OutputId;

/// The frames asked for since the screens were last drawn.
#[derive(Debug, Default, Clone)]
pub struct Pending {
    /// Every screen is due.
    all: bool,
    /// Every screen must be drawn whole.
    whole_all: bool,
    screens: Vec<OutputId>,
    whole: Vec<OutputId>,
}

impl Pending {
    /// Every screen is due, from the start.
    pub fn everything() -> Self {
        Self {
            all: true,
            whole_all: true,
            ..Self::default()
        }
    }

    /// Asks for a frame on every screen.
    pub fn all(&mut self) {
        self.all = true;
    }

    /// Asks for a frame on one screen.
    pub fn screen(&mut self, id: OutputId) {
        if !self.all && !self.screens.contains(&id) {
            self.screens.push(id);
        }
    }

    /// Every screen is drawn whole at its next frame, whatever the damage
    /// says (it also asks for that frame).
    pub fn whole_all(&mut self) {
        self.all = true;
        self.whole_all = true;
    }

    /// One screen is drawn whole at its next frame.
    pub fn whole(&mut self, id: OutputId) {
        self.screen(id);
        if !self.whole_all && !self.whole.contains(&id) {
            self.whole.push(id);
        }
    }

    /// Something is due somewhere.
    pub fn any(&self) -> bool {
        self.all || !self.screens.is_empty()
    }

    /// Whether `id` is due a frame.
    pub fn is_due(&self, id: OutputId) -> bool {
        self.all || self.screens.contains(&id)
    }

    /// The frame of `id` starts: whether it was due, and whether it must be
    /// drawn whole. What the other screens are due stays.
    pub fn take(&mut self, id: OutputId, known: &[OutputId]) -> Option<bool> {
        if !self.is_due(id) {
            return None;
        }
        let whole = self.whole_all || self.whole.contains(&id);
        if self.all {
            // Spread "every screen" over the screens, so that each one is
            // taken on its own.
            self.all = false;
            self.screens = known.iter().copied().filter(|other| *other != id).collect();
        } else {
            self.screens.retain(|other| *other != id);
        }
        if self.whole_all {
            self.whole_all = false;
            self.whole = known.iter().copied().filter(|other| *other != id).collect();
        } else {
            self.whole.retain(|other| *other != id);
        }
        Some(whole)
    }

    /// One pass draws every screen (nested): whether anything was due, and
    /// whether it must be drawn whole.
    pub fn take_everything(&mut self) -> Option<bool> {
        if !self.any() {
            return None;
        }
        let whole = self.whole_all || !self.whole.is_empty();
        *self = Self::default();
        Some(whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: OutputId = OutputId(0);
    const CENTER: OutputId = OutputId(1);
    const RIGHT: OutputId = OutputId(2);
    const ALL: [OutputId; 3] = [LEFT, CENTER, RIGHT];

    #[test]
    fn one_screen_does_not_wake_the_others() {
        let mut pending = Pending::default();
        pending.screen(LEFT);
        assert_eq!(pending.take(CENTER, &ALL), None);
        assert_eq!(pending.take(RIGHT, &ALL), None);
        assert_eq!(pending.take(LEFT, &ALL), Some(false));
        assert!(!pending.any());
    }

    #[test]
    fn every_screen_is_taken_once_each() {
        let mut pending = Pending::default();
        pending.all();
        assert_eq!(pending.take(CENTER, &ALL), Some(false));
        assert_eq!(pending.take(CENTER, &ALL), None);
        assert!(pending.is_due(LEFT) && pending.is_due(RIGHT));
        assert_eq!(pending.take(LEFT, &ALL), Some(false));
        assert_eq!(pending.take(RIGHT, &ALL), Some(false));
        assert!(!pending.any());
    }

    #[test]
    fn drawn_whole_only_where_asked() {
        let mut pending = Pending::default();
        pending.all();
        pending.whole(RIGHT);
        assert_eq!(pending.take(LEFT, &ALL), Some(false));
        assert_eq!(pending.take(RIGHT, &ALL), Some(true));
        assert_eq!(pending.take(CENTER, &ALL), Some(false));

        pending.whole_all();
        assert_eq!(pending.take(CENTER, &ALL), Some(true));
        assert_eq!(pending.take(LEFT, &ALL), Some(true));
        assert_eq!(pending.take(RIGHT, &ALL), Some(true));
        assert!(!pending.any());
    }

    #[test]
    fn nested_draws_everything_at_once() {
        let mut pending = Pending::default();
        assert_eq!(pending.take_everything(), None);
        pending.screen(LEFT);
        assert_eq!(pending.take_everything(), Some(false));
        pending.whole(CENTER);
        assert_eq!(pending.take_everything(), Some(true));
        assert_eq!(pending.take_everything(), None);
        assert_eq!(Pending::everything().take_everything(), Some(true));
    }
}
