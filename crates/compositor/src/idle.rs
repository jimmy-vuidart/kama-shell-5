//! Screen idle tracking, Wayland idle protocols (`ext-idle-notify-v1` and
//! `zwp_idle_inhibit_manager_v1`), and automatic DPMS screen power-off.
//!
//! The pure timeout/inhibition/sleep state machine ([`IdleTracker`]) is kept
//! separate from Wayland and calloop glue ([`IdleController`] and the methods
//! on [`State`]) so that every state transition can be unit-tested directly.

use std::time::{Duration, Instant};

use smithay::backend::input::{ButtonState, KeyState};
use smithay::desktop::{WindowSurfaceType, layer_map_for_output};
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::compositor::get_parent;
use tracing::{debug, error, info};

use crate::config::IdleConfig;
use crate::state::State;

/// What kind of user input arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    /// Relative or absolute pointer motion.
    Motion,
    /// Keyboard, pointer button, scroll wheel, touch, or gesture input.
    Other,
}

/// Output power transition requested by [`IdleTracker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleAction {
    /// No output power change.
    None,
    /// Outputs should be powered off (DPMS off).
    Sleep,
    /// Outputs should be powered back on (DPMS on).
    Wake,
}

/// Decision made by [`IdleTracker::on_activity`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityOutcome {
    /// Output power change to apply, if any.
    pub action: IdleAction,
    /// Whether `ext-idle-notify-v1` clients should be notified of activity.
    pub notify_clients: bool,
    /// Whether this input event should be swallowed (not forwarded to clients
    /// or shortcuts) because screens were asleep.
    pub swallow: bool,
}

/// Minimum interval between `ext-idle-notify-v1` activity notifications while awake
/// so high-rate pointer motion (e.g. 1 kHz) does not flood clients or timers.
const NOTIFY_THROTTLE: Duration = Duration::from_millis(500);

/// Pure state machine tracking user inactivity, inhibition, and DPMS sleep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdleTracker {
    timeout: Option<Duration>,
    wake_on_motion: bool,
    inhibited: bool,
    asleep: bool,
    last_activity: Instant,
    last_notified: Option<Instant>,
}

impl IdleTracker {
    pub fn new(config: IdleConfig, now: Instant) -> Self {
        Self {
            timeout: timeout_from_secs(config.screen_off_secs()),
            wake_on_motion: config.wake_on_motion(),
            inhibited: false,
            asleep: false,
            last_activity: now,
            last_notified: None,
        }
    }

    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    pub fn is_inhibited(&self) -> bool {
        self.inhibited
    }

    #[cfg(test)]
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    #[cfg(test)]
    pub fn wake_on_motion(&self) -> bool {
        self.wake_on_motion
    }

    /// When the screens should power off next, or `None` when already asleep,
    /// inhibited, or automatic screen-off is disabled (`screen_off_secs == 0`).
    pub fn next_deadline(&self) -> Option<Instant> {
        if self.asleep || self.inhibited {
            return None;
        }
        self.timeout
            .and_then(|timeout| self.last_activity.checked_add(timeout))
    }

    /// Records a user input event at `now`.
    ///
    /// While awake, any input (including pointer motion) resets the idle timer
    /// and notifies Wayland idle listeners. While asleep, input wakes the
    /// screens (except pointer motion when `wake_on_motion` is `false`) and
    /// is swallowed so a blind click or key press never triggers an unintended
    /// action in an application.
    pub fn on_activity(&mut self, kind: ActivityKind, now: Instant) -> ActivityOutcome {
        if self.asleep {
            if kind == ActivityKind::Motion && !self.wake_on_motion {
                return ActivityOutcome {
                    action: IdleAction::None,
                    notify_clients: false,
                    swallow: true,
                };
            }
            self.asleep = false;
            self.last_activity = now;
            self.last_notified = Some(now);
            return ActivityOutcome {
                action: IdleAction::Wake,
                notify_clients: true,
                swallow: true,
            };
        }
        self.last_activity = now;
        let notify_clients = self
            .last_notified
            .is_none_or(|last| now.saturating_duration_since(last) >= NOTIFY_THROTTLE);
        if notify_clients {
            self.last_notified = Some(now);
        }
        ActivityOutcome {
            action: IdleAction::None,
            notify_clients,
            swallow: false,
        }
    }

    /// Evaluates whether the inactivity timeout has elapsed at `now`.
    pub fn on_timeout(&mut self, now: Instant) -> IdleAction {
        if self.asleep || self.inhibited {
            return IdleAction::None;
        }
        let Some(timeout) = self.timeout else {
            return IdleAction::None;
        };
        if now.saturating_duration_since(self.last_activity) >= timeout {
            self.asleep = true;
            IdleAction::Sleep
        } else {
            IdleAction::None
        }
    }

    /// Updates whether idle is inhibited (by a visible inhibiting surface or
    /// an anchored fullscreen game).
    ///
    /// When inhibition ends, the full inactivity period starts fresh from
    /// `now` so finishing a long video never blanks the screens immediately.
    pub fn set_inhibited(&mut self, inhibited: bool, now: Instant) -> IdleAction {
        if self.inhibited == inhibited {
            return IdleAction::None;
        }
        self.inhibited = inhibited;
        if inhibited {
            if self.asleep {
                self.asleep = false;
                self.last_activity = now;
                return IdleAction::Wake;
            }
        } else {
            self.last_activity = now;
        }
        IdleAction::None
    }

    /// Applies a reloaded `[idle]` configuration.
    pub fn set_config(&mut self, config: IdleConfig, now: Instant) -> IdleAction {
        self.wake_on_motion = config.wake_on_motion();
        let new_timeout = timeout_from_secs(config.screen_off_secs());
        if new_timeout != self.timeout {
            self.timeout = new_timeout;
            if self.timeout.is_none() && self.asleep {
                self.asleep = false;
                self.last_activity = now;
                return IdleAction::Wake;
            }
            if !self.asleep {
                self.last_activity = now;
            }
        }
        IdleAction::None
    }

    /// Unconditionally wakes from sleep and resets the idle clock (e.g. when
    /// opening a laptop lid or returning to this VT).
    pub fn force_wake(&mut self, now: Instant) -> IdleAction {
        self.last_activity = now;
        self.last_notified = Some(now);
        if self.asleep {
            self.asleep = false;
            IdleAction::Wake
        } else {
            IdleAction::None
        }
    }
}

fn timeout_from_secs(secs: u64) -> Option<Duration> {
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// Compositor-side controller wiring [`IdleTracker`], active Wayland idle
/// inhibitors, the calloop screen-off timer, and wake-event suppression.
pub struct IdleController {
    tracker: IdleTracker,
    /// Active `zwp_idle_inhibitor_v1` counts per surface.
    inhibitors: Vec<(WlSurface, usize)>,
    /// Currently armed screen-off timer and the deadline it fires at.
    timer: Option<(RegistrationToken, Instant)>,
    /// Raw keycodes whose press woke the screens and was swallowed; their
    /// matching release is swallowed too so XKB and client key state stay
    /// balanced.
    wake_suppressed_keys: Vec<u32>,
    /// Pointer button codes whose press woke the screens and was swallowed;
    /// their matching release is swallowed too.
    wake_suppressed_buttons: Vec<u32>,
}

impl IdleController {
    pub fn new(config: IdleConfig) -> Self {
        Self {
            tracker: IdleTracker::new(config, Instant::now()),
            inhibitors: Vec::new(),
            timer: None,
            wake_suppressed_keys: Vec::new(),
            wake_suppressed_buttons: Vec::new(),
        }
    }

    pub fn has_inhibitors(&self) -> bool {
        !self.inhibitors.is_empty()
    }

    pub fn inhibits_surface(&self, surface: &WlSurface) -> bool {
        self.inhibitors.iter().any(|(s, _)| s == surface)
    }

    fn add_inhibitor(&mut self, surface: WlSurface) {
        if let Some((_, count)) = self.inhibitors.iter_mut().find(|(s, _)| *s == surface) {
            *count += 1;
        } else {
            self.inhibitors.push((surface, 1));
        }
    }

    fn remove_inhibitor(&mut self, surface: &WlSurface) {
        if let Some(index) = self.inhibitors.iter().position(|(s, _)| s == surface) {
            if self.inhibitors[index].1 > 1 {
                self.inhibitors[index].1 -= 1;
            } else {
                self.inhibitors.swap_remove(index);
            }
        }
    }

    fn remove_all_for_surface(&mut self, surface: &WlSurface) -> bool {
        let before = self.inhibitors.len();
        self.inhibitors.retain(|(s, _)| s != surface);
        self.inhibitors.len() != before
    }

    fn prune_dead(&mut self) {
        self.inhibitors.retain(|(surface, _)| surface.is_alive());
    }

    fn suppress_key(&mut self, keycode: u32) {
        if !self.wake_suppressed_keys.contains(&keycode) {
            self.wake_suppressed_keys.push(keycode);
        }
    }

    fn take_suppressed_key(&mut self, keycode: u32) -> bool {
        let before = self.wake_suppressed_keys.len();
        self.wake_suppressed_keys.retain(|code| *code != keycode);
        self.wake_suppressed_keys.len() != before
    }

    fn suppress_button(&mut self, button: u32) {
        if !self.wake_suppressed_buttons.contains(&button) {
            self.wake_suppressed_buttons.push(button);
        }
    }

    fn take_suppressed_button(&mut self, button: u32) -> bool {
        let before = self.wake_suppressed_buttons.len();
        self.wake_suppressed_buttons.retain(|code| *code != button);
        self.wake_suppressed_buttons.len() != before
    }
}

/// Walks subsurface parents up to the root toplevel/layer surface.
fn root_surface(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

impl State {
    /// Arms the initial screen-off timer after `State` is constructed.
    pub fn arm_idle_timer(&mut self) {
        self.sync_idle_timer(Instant::now());
    }

    /// Registers a `zwp_idle_inhibitor_v1` on `surface`.
    pub fn inhibit_idle(&mut self, surface: WlSurface) {
        debug!(id = ?surface.id(), "idle inhibitor created");
        self.idle.add_inhibitor(surface);
        self.refresh_idle_inhibition();
    }

    /// Removes a `zwp_idle_inhibitor_v1` from `surface`.
    pub fn uninhibit_idle(&mut self, surface: WlSurface) {
        debug!(id = ?surface.id(), "idle inhibitor destroyed");
        self.idle.remove_inhibitor(&surface);
        self.refresh_idle_inhibition();
    }

    /// Drops any inhibitors bound to a destroyed `WlSurface` (including when
    /// a client disconnects without destroying its inhibitor objects).
    pub fn remove_idle_inhibitors_for(&mut self, surface: &WlSurface) {
        if self.idle.remove_all_for_surface(surface) {
            debug!(id = ?surface.id(), "idle inhibitor dropped with surface");
            self.refresh_idle_inhibition();
        }
    }

    /// Recomputes whether idle is currently inhibited and updates both
    /// `ext-idle-notify-v1` and the built-in screen-off timer.
    pub fn refresh_idle_inhibition(&mut self) {
        self.idle.prune_dead();
        let inhibited = self.compute_idle_inhibited();
        let was_inhibited = self.idle.tracker.is_inhibited();
        self.protocols
            .idle_notifier_state
            .set_is_inhibited(inhibited);

        let now = Instant::now();
        let action = self.idle.tracker.set_inhibited(inhibited, now);
        if inhibited != was_inhibited {
            debug!(inhibited, "idle inhibition changed");
        }
        self.apply_idle_action(action);
        self.sync_idle_timer(now);
    }

    /// Applies a reloaded `[idle]` configuration immediately.
    pub fn set_idle_config(&mut self, config: IdleConfig) {
        let now = Instant::now();
        let action = self.idle.tracker.set_config(config, now);
        debug!(
            screen_off_secs = config.screen_off_secs(),
            wake_on_motion = config.wake_on_motion(),
            "idle configuration updated"
        );
        self.apply_idle_action(action);
        self.sync_idle_timer(now);
    }

    /// Handles a keyboard event for idle tracking and wake-event swallowing.
    /// Returns `true` when the event must be swallowed (do not forward to XKB
    /// or clients).
    pub fn handle_idle_key(&mut self, keycode: u32, key_state: KeyState) -> bool {
        if key_state == KeyState::Released && self.idle.take_suppressed_key(keycode) {
            self.record_idle_activity(ActivityKind::Other);
            return true;
        }
        let swallow = self.record_idle_activity(ActivityKind::Other);
        if swallow && key_state == KeyState::Pressed {
            self.idle.suppress_key(keycode);
        }
        swallow
    }

    /// Handles a pointer button event for idle tracking and wake-event
    /// swallowing. Returns `true` when the event must be swallowed.
    pub fn handle_idle_button(&mut self, button: u32, button_state: ButtonState) -> bool {
        if button_state == ButtonState::Released && self.idle.take_suppressed_button(button) {
            self.record_idle_activity(ActivityKind::Other);
            return true;
        }
        let swallow = self.record_idle_activity(ActivityKind::Other);
        if swallow && button_state == ButtonState::Pressed {
            self.idle.suppress_button(button);
        }
        swallow
    }

    /// Handles pointer motion for idle tracking. Returns `true` when the
    /// motion should be swallowed (screens were asleep).
    pub fn handle_idle_motion(&mut self) -> bool {
        self.record_idle_activity(ActivityKind::Motion)
    }

    /// Handles scroll wheel, touch, or gesture input for idle tracking.
    /// Returns `true` when the event should be swallowed (screens were asleep).
    pub fn handle_idle_other(&mut self) -> bool {
        self.record_idle_activity(ActivityKind::Other)
    }

    /// Wakes screens from DPMS off and resets idle timers (lid opened, VT
    /// session re-activated).
    pub fn wake_idle(&mut self) {
        let now = Instant::now();
        let action = self.idle.tracker.force_wake(now);
        self.protocols
            .idle_notifier_state
            .notify_activity(&self.seat);
        self.apply_idle_action(action);
        self.sync_idle_timer(now);
    }

    fn record_idle_activity(&mut self, kind: ActivityKind) -> bool {
        let now = Instant::now();
        let outcome = self.idle.tracker.on_activity(kind, now);
        if outcome.notify_clients {
            self.protocols
                .idle_notifier_state
                .notify_activity(&self.seat);
        }
        self.apply_idle_action(outcome.action);
        self.sync_idle_timer(now);
        outcome.swallow
    }

    /// True when any screen is anchored by a fullscreen game or any live
    /// inhibiting surface is currently visible on screen.
    fn compute_idle_inhibited(&self) -> bool {
        // Hidden desktop windows/games must never inhibit idle or wake screens
        // while locked or already powered off (DPMS off).
        if self.is_locked() || self.idle.tracker.is_asleep() {
            return false;
        }
        if self
            .outputs
            .iter()
            .any(|screen| self.is_anchored(screen.id))
        {
            return true;
        }
        self.idle
            .inhibitors
            .iter()
            .any(|(surface, _)| surface.is_alive() && self.is_surface_visible(surface))
    }

    fn is_surface_visible(&self, surface: &WlSurface) -> bool {
        let root = root_surface(surface);
        if let Some(managed) = self.shell.by_surface(&root) {
            return managed.geometry.visible && !managed.geometry.minimized;
        }
        self.outputs.iter().any(|screen| {
            let map = layer_map_for_output(&screen.output);
            map.layer_for_surface(&root, WindowSurfaceType::TOPLEVEL)
                .is_some_and(|layer| map.layer_geometry(layer).is_some())
        })
    }

    fn on_idle_timeout(&mut self) {
        // Re-verify inhibitors before powering off in case a surface died
        // without an explicit uninhibit.
        self.refresh_idle_inhibition();
        let now = Instant::now();
        let action = self.idle.tracker.on_timeout(now);
        self.apply_idle_action(action);
        self.sync_idle_timer(now);
    }

    fn apply_idle_action(&mut self, action: IdleAction) {
        match action {
            IdleAction::None => {}
            IdleAction::Sleep => {
                info!("inactivity timeout reached: powering outputs off");
                self.backend.set_outputs_power(false);
                // Dark screens show nothing: a lock waiting for them to turn
                // black is confirmed.
                self.confirm_pending_lock();
            }
            IdleAction::Wake => {
                info!("user activity: powering outputs on");
                self.backend.set_outputs_power(true);
                if matches!(self.backend, crate::backend::Backend::Udev(_)) {
                    self.screens_woke();
                    self.track_visible_lock_outputs();
                }
                self.redraw_whole();
                self.queue_redraw();
            }
        }
    }

    /// Ensures a single calloop `Timer` is armed for the next screen-off
    /// deadline, without rescheduling on every pointer event while an earlier
    /// timer is already armed (when that timer fires, `on_idle_timeout` arms
    /// the exact remaining duration).
    fn sync_idle_timer(&mut self, now: Instant) {
        let desired = self.idle.tracker.next_deadline();
        match (self.idle.timer, desired) {
            (Some((token, _)), None) => {
                self.loop_handle.remove(token);
                self.idle.timer = None;
            }
            (Some((_, scheduled)), Some(wanted)) if scheduled <= wanted => {
                // Keep the already-armed earlier timer to avoid calloop churn
                // on high-frequency pointer motion; when it fires it will
                // re-arm for the exact remaining time.
            }
            (existing, Some(wanted)) => {
                if let Some((token, _)) = existing {
                    self.loop_handle.remove(token);
                    self.idle.timer = None;
                }
                let delay = wanted.saturating_duration_since(now);
                let timer = Timer::from_duration(delay);
                match self.loop_handle.insert_source(timer, |_, _, state| {
                    state.idle.timer = None;
                    state.on_idle_timeout();
                    TimeoutAction::Drop
                }) {
                    Ok(token) => self.idle.timer = Some((token, wanted)),
                    Err(err) => error!(%err, "cannot arm the screen-off idle timer"),
                }
            }
            (None, None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(screen_off_secs: u64, wake_on_motion: bool) -> IdleConfig {
        IdleConfig {
            screen_off_secs: Some(screen_off_secs),
            wake_on_motion: Some(wake_on_motion),
        }
    }

    #[test]
    fn sleeps_once_timeout_elapses_and_wakes_on_activity() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(600, true), t0);

        assert!(!tracker.is_asleep());
        assert_eq!(tracker.next_deadline(), Some(t0 + Duration::from_secs(600)));

        // Firing early does not sleep.
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_secs(599)),
            IdleAction::None
        );
        assert!(!tracker.is_asleep());

        // At the exact deadline, screens power off.
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_secs(600)),
            IdleAction::Sleep
        );
        assert!(tracker.is_asleep());
        assert_eq!(tracker.next_deadline(), None);

        // Activity wakes screens and swallows the waking input event.
        let t1 = t0 + Duration::from_secs(650);
        let outcome = tracker.on_activity(ActivityKind::Other, t1);
        assert_eq!(
            outcome,
            ActivityOutcome {
                action: IdleAction::Wake,
                notify_clients: true,
                swallow: true,
            }
        );
        assert!(!tracker.is_asleep());
        assert_eq!(tracker.next_deadline(), Some(t1 + Duration::from_secs(600)));

        // Subsequent activity while awake is forwarded normally.
        let t2 = t1 + Duration::from_secs(10);
        let outcome = tracker.on_activity(ActivityKind::Other, t2);
        assert_eq!(
            outcome,
            ActivityOutcome {
                action: IdleAction::None,
                notify_clients: true,
                swallow: false,
            }
        );
        assert_eq!(tracker.next_deadline(), Some(t2 + Duration::from_secs(600)));
    }

    #[test]
    fn zero_timeout_disables_automatic_screen_off() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(0, true), t0);

        assert_eq!(tracker.timeout(), None);
        assert_eq!(tracker.next_deadline(), None);
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_secs(86_400)),
            IdleAction::None
        );
        assert!(!tracker.is_asleep());
    }

    #[test]
    fn wake_on_motion_false_ignores_motion_while_asleep_only() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(300, false), t0);
        assert!(!tracker.wake_on_motion());

        // While awake, pointer motion still counts as user activity.
        let t1 = t0 + Duration::from_secs(100);
        let awake_motion = tracker.on_activity(ActivityKind::Motion, t1);
        assert_eq!(
            awake_motion,
            ActivityOutcome {
                action: IdleAction::None,
                notify_clients: true,
                swallow: false,
            }
        );
        assert_eq!(tracker.next_deadline(), Some(t1 + Duration::from_secs(300)));

        // Enter sleep.
        let t_sleep = t1 + Duration::from_secs(300);
        assert_eq!(tracker.on_timeout(t_sleep), IdleAction::Sleep);
        assert!(tracker.is_asleep());

        // Pointer motion while asleep does not wake or notify, and is swallowed.
        let asleep_motion =
            tracker.on_activity(ActivityKind::Motion, t_sleep + Duration::from_secs(5));
        assert_eq!(
            asleep_motion,
            ActivityOutcome {
                action: IdleAction::None,
                notify_clients: false,
                swallow: true,
            }
        );
        assert!(tracker.is_asleep());

        // A key press or button click wakes and is swallowed.
        let t_wake = t_sleep + Duration::from_secs(10);
        let wake = tracker.on_activity(ActivityKind::Other, t_wake);
        assert_eq!(
            wake,
            ActivityOutcome {
                action: IdleAction::Wake,
                notify_clients: true,
                swallow: true,
            }
        );
        assert!(!tracker.is_asleep());
    }

    #[test]
    fn wake_on_motion_true_wakes_on_pointer_motion() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(60, true), t0);

        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_secs(60)),
            IdleAction::Sleep
        );
        let wake = tracker.on_activity(ActivityKind::Motion, t0 + Duration::from_secs(70));
        assert_eq!(
            wake,
            ActivityOutcome {
                action: IdleAction::Wake,
                notify_clients: true,
                swallow: true,
            }
        );
        assert!(!tracker.is_asleep());
    }

    #[test]
    fn inhibition_prevents_sleep_and_restarts_full_delay_when_released() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(600, true), t0);

        // Video starts playing after 5 minutes.
        let t_video = t0 + Duration::from_secs(300);
        assert_eq!(tracker.set_inhibited(true, t_video), IdleAction::None);
        assert!(tracker.is_inhibited());
        assert_eq!(tracker.next_deadline(), None);

        // Two hours later, still inhibited: never sleeps.
        let t_end = t_video + Duration::from_secs(7200);
        assert_eq!(tracker.on_timeout(t_end), IdleAction::None);
        assert!(!tracker.is_asleep());

        // Video ends: full 600s period starts fresh from t_end.
        assert_eq!(tracker.set_inhibited(false, t_end), IdleAction::None);
        assert!(!tracker.is_inhibited());
        assert_eq!(
            tracker.next_deadline(),
            Some(t_end + Duration::from_secs(600))
        );
        assert_eq!(
            tracker.on_timeout(t_end + Duration::from_secs(599)),
            IdleAction::None
        );
        assert_eq!(
            tracker.on_timeout(t_end + Duration::from_secs(600)),
            IdleAction::Sleep
        );
    }

    #[test]
    fn inhibition_wakes_screens_if_already_asleep() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(60, true), t0);

        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_secs(60)),
            IdleAction::Sleep
        );
        assert_eq!(
            tracker.set_inhibited(true, t0 + Duration::from_secs(90)),
            IdleAction::Wake
        );
        assert!(!tracker.is_asleep());
        assert!(tracker.is_inhibited());
    }

    #[test]
    fn config_reload_updates_timeout_and_wakes_when_disabled() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(600, true), t0);

        // Shorten timeout to 5 minutes at t0 + 100s -> deadline is t0 + 400s.
        let t1 = t0 + Duration::from_secs(100);
        assert_eq!(tracker.set_config(config(300, false), t1), IdleAction::None);
        assert_eq!(tracker.next_deadline(), Some(t1 + Duration::from_secs(300)));
        assert!(!tracker.wake_on_motion());

        // Enter sleep, then disable automatic screen-off via config reload.
        let t_sleep = t1 + Duration::from_secs(300);
        assert_eq!(tracker.on_timeout(t_sleep), IdleAction::Sleep);
        assert!(tracker.is_asleep());

        assert_eq!(
            tracker.set_config(config(0, false), t_sleep + Duration::from_secs(5)),
            IdleAction::Wake
        );
        assert!(!tracker.is_asleep());
        assert_eq!(tracker.next_deadline(), None);
    }

    #[test]
    fn force_wake_wakes_and_resets_clock() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(60, true), t0);

        assert_eq!(
            tracker.force_wake(t0 + Duration::from_secs(30)),
            IdleAction::None
        );
        assert_eq!(tracker.next_deadline(), Some(t0 + Duration::from_secs(90)));

        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_secs(90)),
            IdleAction::Sleep
        );
        assert_eq!(
            tracker.force_wake(t0 + Duration::from_secs(120)),
            IdleAction::Wake
        );
        assert!(!tracker.is_asleep());
        assert_eq!(tracker.next_deadline(), Some(t0 + Duration::from_secs(180)));
    }

    #[test]
    fn awake_client_notifications_are_throttled() {
        let t0 = Instant::now();
        let mut tracker = IdleTracker::new(config(600, true), t0);
        assert!(tracker.on_activity(ActivityKind::Motion, t0).notify_clients);
        assert!(
            !tracker
                .on_activity(ActivityKind::Motion, t0 + Duration::from_millis(100))
                .notify_clients
        );
        assert!(
            tracker
                .on_activity(ActivityKind::Motion, t0 + Duration::from_millis(500))
                .notify_clients
        );
    }

    #[test]
    fn suppressed_wake_keys_and_buttons_are_consumed_once() {
        let mut controller = IdleController::new(IdleConfig::default());
        controller.suppress_key(57);
        controller.suppress_key(57);
        assert!(controller.take_suppressed_key(57));
        assert!(!controller.take_suppressed_key(57));

        controller.suppress_button(0x110);
        assert!(controller.take_suppressed_button(0x110));
        assert!(!controller.take_suppressed_button(0x110));
    }
}
