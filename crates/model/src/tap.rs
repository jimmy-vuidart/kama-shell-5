//! Tap of the shell modifier: pressed and released with nothing in between,
//! as opposed to its use in a shortcut or a drag. Shared by the compositor
//! (game mode, launcher) and the Windows shell (`SuperTap`).

/// Tells a tap of the shell modifier (pressed and released with nothing in
/// between) from its use in a shortcut or a drag. A tap frees the pointer
/// from the game that holds it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ModTap {
    armed: bool,
}

impl ModTap {
    /// No tap under way.
    pub const fn new() -> Self {
        Self { armed: false }
    }

    /// A key went down. `is_mod` says it is the shell modifier, and `alone`
    /// that no other modifier was held at that moment.
    pub fn key_pressed(&mut self, is_mod: bool, alone: bool) {
        self.armed = is_mod && alone;
    }

    /// A key went up. Returns whether this ends a tap of the shell modifier.
    /// Letting go of another key (one held to walk, in a game) spoils
    /// nothing.
    pub fn key_released(&mut self, is_mod: bool) -> bool {
        is_mod && std::mem::take(&mut self.armed)
    }

    /// Something else happened while the modifier was held (a mouse button):
    /// this is no longer a tap.
    pub fn disturb(&mut self) {
        self.armed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressing_and_releasing_the_modifier_alone_is_a_tap() {
        let mut tap = ModTap::default();

        tap.key_pressed(true, true);

        assert!(tap.key_released(true));
    }

    #[test]
    fn a_shortcut_is_not_a_tap() {
        let mut tap = ModTap::default();

        tap.key_pressed(true, true);
        tap.key_pressed(false, false);

        assert!(!tap.key_released(false));
        assert!(!tap.key_released(true));
    }

    #[test]
    fn the_modifier_pressed_with_another_modifier_held_is_not_a_tap() {
        let mut tap = ModTap::default();

        tap.key_pressed(true, false);

        assert!(!tap.key_released(true));
    }

    #[test]
    fn a_drag_with_the_modifier_is_not_a_tap() {
        let mut tap = ModTap::default();

        tap.key_pressed(true, true);
        tap.disturb();

        assert!(!tap.key_released(true));
    }

    #[test]
    fn letting_go_of_another_key_during_the_tap_spoils_nothing() {
        let mut tap = ModTap::default();

        tap.key_pressed(true, true);

        assert!(!tap.key_released(false));
        assert!(tap.key_released(true));
    }

    #[test]
    fn a_tap_counts_once() {
        let mut tap = ModTap::default();

        tap.key_pressed(true, true);
        tap.key_released(true);

        assert!(!tap.key_released(true));
    }
}
