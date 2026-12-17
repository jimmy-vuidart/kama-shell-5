//! Frame pacing of a hardware screen, as pure decisions (ticket 20): when a
//! screen may be drawn again, what follows a frame that went out, brought
//! no change or failed, and whether a frame shown while the session was
//! locked confirms the lock. `udev.rs` only applies them to DRM and calloop.

/// Where a screen is in its frame cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pacing {
    /// Nothing pending: a redraw may start at once.
    #[default]
    Idle,
    /// A frame is on its way to the screen, or one brought no change and a
    /// timer stands in for the screen's refresh. A redraw asked for in the
    /// meantime (see [`crate::redraw::Pending`]) starts as soon as it is done.
    Waiting,
}

/// What became of a frame handed to a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Queued in KMS: the screen will tell when it shows it.
    Sent,
    /// Nothing changed: nothing went to the screen.
    Unchanged,
    /// Rendering or queueing failed.
    Failed,
}

/// What the backend must do once a frame was handed to a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AfterFrame {
    /// Ask for this screen again: a failed frame is tried once more.
    pub retry: bool,
    /// Say why the frame failed: once, then every few seconds.
    pub log_failure: bool,
    /// Nothing will come back from the screen: a timer of one refresh ends
    /// the cycle, confirming the lock (`true`) when it fires.
    pub end_timer: Option<bool>,
    /// A game's screen that showed nothing new stays ready; clients hear a
    /// refresh later that a frame went by (when no such timer runs yet).
    pub callback_timer: bool,
}

/// One failure in this many is logged.
const FAILURE_LOG_EVERY: u32 = 240;

/// The frame cycle of one screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FramePacer {
    pacing: Pacing,
    /// Frames that failed in a row, to keep the log readable.
    failures: u32,
    /// The frame currently queued in KMS was rendered while locked.
    pending_lock_frame: bool,
    /// A locked frame has already been presented (or confirmed unchanged)
    /// since the last unlocked frame.
    locked_frame_shown: bool,
}

impl FramePacer {
    /// The screen may start a frame now.
    pub fn is_idle(&self) -> bool {
        self.pacing == Pacing::Idle
    }

    #[cfg(test)]
    pub fn pacing(&self) -> Pacing {
        self.pacing
    }

    /// Frames stop (outputs powered off or on again, session paused): the
    /// next redraw may start at once.
    pub fn stop(&mut self) {
        self.pacing = Pacing::Idle;
    }

    /// Forgets which frames were shown while locked (after unlocking).
    pub fn clear_lock(&mut self) {
        self.pending_lock_frame = false;
        self.locked_frame_shown = false;
    }

    /// Back from another virtual terminal: ready, nothing known of the lock.
    pub fn resume(&mut self) {
        self.stop();
        self.clear_lock();
    }

    /// The screen was disconnected or lit again: everything starts over.
    pub fn restart(&mut self) {
        *self = Self::default();
    }

    /// A frame was handed to the screen (`locked`: the session lock was
    /// drawn; `anchored`: a game holds the screen).
    pub fn rendered(&mut self, outcome: Outcome, anchored: bool, locked: bool) -> AfterFrame {
        let failed = outcome == Outcome::Failed;
        let log_failure = failed && self.failures.is_multiple_of(FAILURE_LOG_EVERY);
        if failed {
            self.failures += 1;
        } else {
            self.failures = 0;
        }
        if locked {
            match outcome {
                Outcome::Sent => self.pending_lock_frame = true,
                Outcome::Unchanged => {
                    self.pending_lock_frame = false;
                    self.locked_frame_shown = true;
                }
                Outcome::Failed => self.pending_lock_frame = false,
            }
        } else {
            self.clear_lock();
        }
        let mut after = AfterFrame {
            retry: failed,
            log_failure,
            end_timer: None,
            callback_timer: false,
        };
        if outcome == Outcome::Unchanged && anchored {
            // Nothing changed on a game's screen: it stays ready, so that
            // the game's next frame goes out at once instead of waiting for
            // a refresh that never came (with a variable refresh rate, it
            // would wait for nothing).
            self.pacing = Pacing::Idle;
            after.callback_timer = true;
            return after;
        }
        self.pacing = Pacing::Waiting;
        if outcome != Outcome::Sent {
            // Nothing went to the screen, so nothing will come back from it.
            after.end_timer = Some(locked && !failed && self.locked_frame_shown);
        }
        after
    }

    /// The timer that should have ended the cycle could not be armed.
    pub fn timer_failed(&mut self) {
        self.pacing = Pacing::Idle;
    }

    /// The screen showed the queued frame (`submitted`: DRM acknowledged
    /// one). Whether a locked frame is now on screen.
    pub fn presented(&mut self, submitted: bool) -> bool {
        if !submitted {
            return false;
        }
        let was_locked = std::mem::take(&mut self.pending_lock_frame);
        if was_locked {
            self.locked_frame_shown = true;
        }
        was_locked || self.locked_frame_shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sent_frame_waits_for_the_screen() {
        let mut pacer = FramePacer::default();
        let after = pacer.rendered(Outcome::Sent, false, false);
        assert_eq!(
            after,
            AfterFrame {
                retry: false,
                log_failure: false,
                end_timer: None,
                callback_timer: false
            }
        );
        assert!(!pacer.is_idle());
        assert!(!pacer.presented(true), "nothing was locked");
        pacer.stop();
        assert!(pacer.is_idle());
    }

    #[test]
    fn an_empty_frame_is_ended_by_a_timer() {
        let mut pacer = FramePacer::default();
        let after = pacer.rendered(Outcome::Unchanged, false, false);
        assert_eq!(after.end_timer, Some(false));
        assert!(!after.retry && !after.callback_timer);
        assert_eq!(pacer.pacing(), Pacing::Waiting);
    }

    #[test]
    fn an_empty_frame_of_a_game_keeps_the_screen_ready() {
        let mut pacer = FramePacer::default();
        let after = pacer.rendered(Outcome::Unchanged, true, false);
        assert!(after.callback_timer);
        assert_eq!(after.end_timer, None);
        assert!(pacer.is_idle());
    }

    #[test]
    fn repeated_failures_retry_and_log_only_now_and_then() {
        let mut pacer = FramePacer::default();
        let first = pacer.rendered(Outcome::Failed, true, false);
        assert!(first.retry && first.log_failure);
        // A failure ends with a timer even on a game's screen.
        assert_eq!(first.end_timer, Some(false));
        assert!(!pacer.is_idle());
        let logged = (1..FAILURE_LOG_EVERY * 2)
            .filter(|_| pacer.rendered(Outcome::Failed, false, false).log_failure)
            .count();
        assert_eq!(logged, 1, "the 241st failure is the only other one said");
        // A frame that goes out starts the count again.
        pacer.rendered(Outcome::Sent, false, false);
        assert!(pacer.rendered(Outcome::Failed, false, false).log_failure);
    }

    #[test]
    fn a_redraw_asked_while_waiting_starts_when_the_cycle_ends() {
        use super::super::hotplug::{Connection, should_draw_screen};
        let mut pacer = FramePacer::default();
        pacer.rendered(Outcome::Sent, false, false);
        let due = true;
        assert!(!should_draw_screen(
            true,
            Connection::Connected,
            pacer.is_idle(),
            due
        ));
        // The screen showed the frame (or the end timer fired).
        pacer.stop();
        assert!(should_draw_screen(
            true,
            Connection::Connected,
            pacer.is_idle(),
            due
        ));
        // Another terminal holds the screens: nothing is drawn.
        assert!(!should_draw_screen(
            false,
            Connection::Connected,
            pacer.is_idle(),
            due
        ));
    }

    #[test]
    fn a_locked_frame_confirms_the_lock_once_shown() {
        let mut pacer = FramePacer::default();
        pacer.rendered(Outcome::Sent, false, true);
        assert!(!pacer.presented(false), "not acknowledged by DRM");
        assert!(pacer.presented(true));
        // Later frames of the lock screen keep confirming it.
        pacer.rendered(Outcome::Sent, false, true);
        assert!(pacer.presented(true));
        // An unchanged locked frame confirms it through the end timer.
        assert_eq!(
            pacer.rendered(Outcome::Unchanged, false, true).end_timer,
            Some(true)
        );
    }

    #[test]
    fn an_unchanged_locked_frame_before_any_shown_still_confirms() {
        let mut pacer = FramePacer::default();
        assert_eq!(
            pacer.rendered(Outcome::Unchanged, false, true).end_timer,
            Some(true)
        );
        let mut failing = FramePacer::default();
        assert_eq!(
            failing.rendered(Outcome::Failed, false, true).end_timer,
            Some(false),
            "a failed frame confirms nothing"
        );
    }

    #[test]
    fn an_unlocked_frame_forgets_the_lock() {
        let mut pacer = FramePacer::default();
        pacer.rendered(Outcome::Sent, false, true);
        pacer.rendered(Outcome::Sent, false, false);
        assert!(!pacer.presented(true));
    }

    #[test]
    fn coming_back_from_another_terminal_starts_ready_and_unlocked() {
        let mut pacer = FramePacer::default();
        pacer.rendered(Outcome::Sent, false, true);
        pacer.resume();
        assert!(pacer.is_idle());
        assert!(!pacer.presented(true));
        pacer.rendered(Outcome::Failed, false, false);
        pacer.restart();
        assert_eq!(pacer, FramePacer::default());
    }

    #[test]
    fn a_timer_that_cannot_be_armed_leaves_the_screen_ready() {
        let mut pacer = FramePacer::default();
        pacer.rendered(Outcome::Unchanged, false, false);
        pacer.timer_failed();
        assert!(pacer.is_idle());
    }
}
