//! Session locking (`ext-session-lock-v1`).
//!
//! While the session is locked:
//! - every output renders its lock surface over black, with the cursor and
//!   compositor feedback if needed. No desktop content is included;
//! - direct scanout and VRR game mode are bypassed;
//! - all shell shortcuts except VT switching (`Ctrl+Alt+F1..F12`) and the
//!   `Super` tap are blocked;
//! - keyboard and pointer input go exclusively to lock surfaces.
//!
//! ## Crash invariant
//!
//! Per the `ext-session-lock-v1` specification, if the owning lock client dies
//! or disconnects without calling `unlock_and_destroy`, the session **must
//! remain locked**. Its state transitions to [`LockPhase::Defunct`]: screens
//! stay solid black and desktop input stays completely blocked. A replacement
//! locker client is allowed to connect and take ownership while defunct so the
//! user can still authenticate and unlock their session without losing open
//! windows (whereas while an active locker is alive, any second lock request
//! is rejected with `finished`).

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use coquille_ipc::{Event, LockStatus};
use coquille_model::{OutputId, OutputRole, Rect, Size};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::desktop::WindowSurfaceType;
use smithay::desktop::utils::{send_frames_surface_tree, under_from_surface_tree};
use smithay::input::pointer::{CursorImageStatus, MotionEvent};
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Transform};
use smithay::wayland::compositor::get_parent;
use smithay::wayland::pointer_constraints::with_pointer_constraint;
use smithay::wayland::session_lock::{
    LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
};
use tracing::{debug, info, warn};

use crate::backend::Backend;
use crate::focus::KeyFocus;
use crate::game::ModTap;
use crate::state::State;

/// Default clients use a direct exec so a missing binary fails at spawn.
const DEFAULT_LOCKERS: [&str; 2] = ["hyprlock", "swaylock"];
const LOCK_TIMEOUT: Duration = Duration::from_secs(8);
const CHECK_CHILD: Duration = Duration::from_millis(100);
const FEEDBACK_DURATION: Duration = Duration::from_secs(8);
pub const FEEDBACK_SIZE: Size = Size::new(472, 92);

#[derive(Debug, PartialEq, Eq)]
enum Locker {
    Program(String),
    Shell(String),
}

impl Locker {
    fn name(&self) -> &str {
        match self {
            Self::Program(name) | Self::Shell(name) => name,
        }
    }

    fn spawn(&self, state: &State) -> std::io::Result<Child> {
        let mut command = match self {
            Self::Program(name) => Command::new(name),
            Self::Shell(script) => {
                let mut command = Command::new("sh");
                command.args(["-c", script]);
                command
            }
        };
        state.configure_client_command(&mut command);
        command.env_remove("WAYLAND_SOCKET").spawn()
    }
}

fn executable(name: &str) -> bool {
    let executable = |path: &Path| {
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        executable(Path::new(name))
    } else {
        std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|dir| executable(&dir.join(name))))
    }
}

fn resolve_lock_command(
    configured: Option<&str>,
    installed: impl Fn(&str) -> bool,
) -> Option<Locker> {
    if let Some(command) = configured.map(str::trim).filter(|cmd| !cmd.is_empty()) {
        // Preserve configured shell commands. A plain name or path can be
        // checked directly, including execute permissions.
        if command
            .chars()
            .all(|c| c.is_alphanumeric() || "/_-.+".contains(c))
        {
            return installed(command).then(|| Locker::Program(command.to_owned()));
        }
        return Some(Locker::Shell(command.to_owned()));
    }
    DEFAULT_LOCKERS
        .into_iter()
        .find(|name| installed(name))
        .map(|name| Locker::Program(name.to_owned()))
}

pub fn detected_locker(configured: Option<&str>) -> Option<String> {
    resolve_lock_command(configured, executable).map(|locker| locker.name().to_owned())
}

struct LockAttempt {
    child: Option<Child>,
    deadline: Instant,
}

/// Phase of the session lock state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockPhase<L> {
    /// Normal unlocked desktop session.
    Unlocked,
    /// Locked and owned by a live locker `L`.
    ///
    /// `confirmed` becomes `true` once every active output has presented a
    /// cleared frame and `ext_session_lock_v1.locked` has been sent.
    Locked { owner: L, confirmed: bool },
    /// The owning locker died without calling `unlock_and_destroy`.
    ///
    /// The session remains locked (black screens, desktop input blocked), and a
    /// new locker may take ownership to let the user unlock cleanly.
    Defunct,
}

/// Outcome of a client requesting `ext_session_lock_manager_v1.lock`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockDecision {
    /// Accepted as the active owning locker.
    Accept {
        /// `true` when transitioning from `Unlocked` (shell grabs/focus/state
        /// must be torn down); `false` when taking over from `Defunct`.
        newly_locked: bool,
        /// `true` when no outputs need to present a clearing frame first, so
        /// `SessionLocker::lock()` can be sent immediately.
        confirm_now: bool,
    },
    /// Rejected because another live locker already owns the session.
    Reject,
}

/// Pure, Wayland-independent state machine for `ext-session-lock-v1`.
#[derive(Debug, Clone)]
pub struct LockMachine<L> {
    phase: LockPhase<L>,
    /// Outputs that must still present a cleared frame before `locked` is sent.
    pending_outputs: HashSet<OutputId>,
}

impl<L> Default for LockMachine<L> {
    fn default() -> Self {
        Self {
            phase: LockPhase::Unlocked,
            pending_outputs: HashSet::new(),
        }
    }
}

impl<L: PartialEq> LockMachine<L> {
    /// Whether the session is locked (either actively or defunct after a crash).
    pub fn is_locked(&self) -> bool {
        !matches!(self.phase, LockPhase::Unlocked)
    }

    /// A live owner has been confirmed and no visible screen is waiting for
    /// its first protected frame.
    fn is_confirmed(&self) -> bool {
        matches!(
            self.phase,
            LockPhase::Locked {
                confirmed: true,
                ..
            }
        ) && self.pending_outputs.is_empty()
    }

    fn protect(&mut self, outputs: impl IntoIterator<Item = OutputId>) -> bool {
        if self.is_locked() {
            return false;
        }
        self.phase = LockPhase::Defunct;
        self.pending_outputs.extend(outputs);
        true
    }

    fn track_output(&mut self, id: OutputId) -> bool {
        self.is_locked() && self.pending_outputs.insert(id)
    }

    /// Whether a live locker currently owns the lock.
    pub fn is_live_locked(&self) -> bool {
        matches!(self.phase, LockPhase::Locked { .. })
    }

    /// Whether `lock` is the current live owner.
    pub fn is_owner(&self, lock: &L) -> bool {
        matches!(&self.phase, LockPhase::Locked { owner, .. } if owner == lock)
    }

    /// The current live owner, if any.
    pub fn owner(&self) -> Option<&L> {
        match &self.phase {
            LockPhase::Locked { owner, .. } => Some(owner),
            LockPhase::Unlocked | LockPhase::Defunct => None,
        }
    }

    /// Current phase (for inspection and tests).
    #[cfg(test)]
    pub fn phase(&self) -> &LockPhase<L> {
        &self.phase
    }

    /// Handles a client requesting to lock the session.
    ///
    /// `outputs_to_clear` lists the outputs that must present a cleared frame
    /// before confirming `locked` when locking from `Unlocked`. When taking
    /// over from `Defunct`, screens are already cleared and black, so the lock
    /// can be confirmed immediately.
    pub fn request_lock(
        &mut self,
        lock: L,
        outputs_to_clear: impl IntoIterator<Item = OutputId>,
    ) -> LockDecision {
        match &self.phase {
            LockPhase::Locked { .. } => LockDecision::Reject,
            LockPhase::Unlocked => {
                self.pending_outputs = outputs_to_clear.into_iter().collect();
                let confirm_now = self.pending_outputs.is_empty();
                self.phase = LockPhase::Locked {
                    owner: lock,
                    confirmed: confirm_now,
                };
                LockDecision::Accept {
                    newly_locked: true,
                    confirm_now,
                }
            }
            LockPhase::Defunct => {
                // Only confirm immediately if every output already presented a
                // cleared frame before (or after) the previous locker died.
                let confirm_now = self.pending_outputs.is_empty();
                self.phase = LockPhase::Locked {
                    owner: lock,
                    confirmed: confirm_now,
                };
                LockDecision::Accept {
                    newly_locked: false,
                    confirm_now,
                }
            }
        }
    }

    /// Marks an output (or all outputs when `None`) as having presented a
    /// cleared locked frame. Returns `true` if `locked` should be sent now.
    pub fn mark_output_presented(&mut self, output: Option<OutputId>) -> bool {
        let remove = |pending: &mut HashSet<OutputId>| match output {
            Some(id) => {
                pending.remove(&id);
            }
            None => {
                pending.clear();
            }
        };
        match &mut self.phase {
            LockPhase::Unlocked => false,
            LockPhase::Defunct => {
                remove(&mut self.pending_outputs);
                false
            }
            LockPhase::Locked { confirmed, .. } => {
                remove(&mut self.pending_outputs);
                if !*confirmed && self.pending_outputs.is_empty() {
                    *confirmed = true;
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Unlocks the session upon explicit `unlock_and_destroy` from the live
    /// owner. Returns `true` if the session transitioned to `Unlocked`.
    pub fn unlock(&mut self) -> bool {
        if matches!(self.phase, LockPhase::Locked { .. }) {
            self.phase = LockPhase::Unlocked;
            self.pending_outputs.clear();
            true
        } else {
            false
        }
    }

    /// Records that the owning lock client disconnected without unlocking.
    /// The session stays locked in [`LockPhase::Defunct`], preserving any
    /// outputs that have not yet presented a cleared frame.
    pub fn owner_died(&mut self) -> bool {
        if matches!(self.phase, LockPhase::Locked { .. }) {
            self.phase = LockPhase::Defunct;
            true
        } else {
            false
        }
    }
}

/// Compositor session lock state stored in [`State`].
#[derive(Default)]
pub struct SessionLock {
    machine: LockMachine<ExtSessionLockV1>,
    pending_confirmation: Option<SessionLocker>,
    surfaces: HashMap<OutputId, LockSurface>,
    locker: Option<Locker>,
    attempt: Option<LockAttempt>,
    attempt_id: u64,
    feedback: Option<MemoryRenderBuffer>,
    feedback_id: u64,
}

impl SessionLock {
    pub fn is_locked(&self) -> bool {
        self.machine.is_locked()
    }

    pub fn is_live_locked(&self) -> bool {
        self.machine.is_live_locked()
    }

    pub fn locker_name(&self) -> Option<String> {
        self.locker.as_ref().map(|locker| locker.name().to_owned())
    }

    pub fn confirmed(&self) -> bool {
        self.machine.is_confirmed()
            && self.machine.owner().is_some_and(Resource::is_alive)
            && self.surfaces.values().any(|surface| {
                surface.alive() && surface.with_committed_state(|state| state.is_some())
            })
    }

    pub fn status(&self) -> LockStatus {
        if self.confirmed() {
            LockStatus::Confirmed
        } else if self.attempt.is_some() || self.is_live_locked() {
            LockStatus::Pending
        } else if self.is_locked() {
            LockStatus::Protected
        } else {
            LockStatus::Unlocked
        }
    }

    pub fn feedback(&self) -> Option<&MemoryRenderBuffer> {
        self.feedback.as_ref()
    }
}

impl SessionLockHandler for State {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.protocols.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        // Reap any dead owner before deciding so a replacement locker can
        // immediately take over if the previous locker just crashed.
        self.maintain_lock();

        let outputs_to_clear = self.outputs_needing_clear();
        let handle = confirmation.ext_session_lock().clone();
        match self.lock.machine.request_lock(handle, outputs_to_clear) {
            LockDecision::Reject => {
                debug!("rejecting second session lock request while already locked");
                // Dropping `confirmation` sends `finished` to the client.
                drop(confirmation);
            }
            LockDecision::Accept {
                newly_locked,
                confirm_now,
            } => {
                if newly_locked {
                    self.enter_lock();
                } else {
                    info!("replacement locker took over protected session");
                }

                if confirm_now {
                    confirmation.lock();
                } else {
                    self.lock.pending_confirmation = Some(confirmation);
                }
                self.shell_changed();
                self.redraw_whole();
                self.queue_redraw();
            }
        }
    }

    fn unlock(&mut self) {
        let held = self.power.hold_protection();
        let cleared = if held {
            self.lock.machine.owner_died()
        } else {
            self.lock.machine.unlock()
        };
        if !cleared {
            warn!("ignoring unlock while no live lock is active");
            return;
        }
        self.end_lock_attempt(false);
        self.lock.pending_confirmation = None;
        self.lock.surfaces.clear();
        self.clear_session_feedback();
        self.shell_changed();
        if self.power.waiting_for_lock() {
            self.lock_failed("Le verrouilleur s’est fermé avant la confirmation.");
        }
        if held {
            info!("authentication completed while preparing sleep; keeping the desktop covered");
            self.clear_lock_focus();
            self.redraw_whole();
            self.queue_redraw();
            return;
        }
        info!("session unlocked");
        self.backend.clear_lock_frames();

        // If the cursor was a surface owned by the locker, reset to default.
        if matches!(self.cursor_status, CursorImageStatus::Surface(_)) {
            self.set_cursor(CursorImageStatus::default_named());
        }

        self.redraw_whole();
        self.queue_redraw();
        self.refresh_idle_inhibition();
        self.sync_keyboard_focus();
        self.refresh_pointer_focus();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        if !self.lock.machine.is_owner(surface.ext_session_lock()) {
            debug!("ignoring lock surface for non-owning session lock");
            return;
        }
        let Some(wl_output) = Output::from_resource(&output) else {
            warn!("lock surface requested for unknown wl_output");
            return;
        };
        let Some(output_id) = self
            .outputs
            .iter()
            .find(|screen| screen.output == wl_output)
            .map(|screen| screen.id)
        else {
            warn!(
                output = wl_output.name(),
                "lock surface for unmapped output"
            );
            return;
        };
        let Some(info) = self.shell.screen(output_id) else {
            return;
        };

        let width = u32::try_from(info.rect.w.max(1)).unwrap_or(1);
        let height = u32::try_from(info.rect.h.max(1)).unwrap_or(1);
        let scale = info.scale;

        wl_output.enter(surface.wl_surface());
        crate::scale::tell_scale(surface.wl_surface(), scale);
        // Smithay calls `send_configure()` immediately after `new_surface`
        // returns; setting the pending size here populates that configure.
        surface.with_pending_state(|state| {
            state.size = Some((width, height).into());
        });

        debug!(
            output = wl_output.name(),
            width, height, "attached session lock surface"
        );
        self.lock.surfaces.insert(output_id, surface);
        self.sync_keyboard_focus();
        self.queue_redraw_on(output_id);
    }
}

impl State {
    /// Whether the session is locked (actively or defunct after a locker crash).
    pub fn is_locked(&self) -> bool {
        self.lock.is_locked()
    }

    pub fn detect_locker(&mut self) {
        self.lock.locker = resolve_lock_command(self.lock_command.as_deref(), executable);
        self.shell_changed();
    }

    /// Starts (or joins) an attempt to obtain a confirmed, usable lock.
    pub fn trigger_lock(&mut self) {
        self.maintain_lock();
        if self.greeter || self.lock.confirmed() || self.lock.attempt.is_some() {
            return;
        }
        self.stop_sharing("session lock requested");
        self.clear_session_feedback();
        let child = if self.lock.is_live_locked() {
            None
        } else {
            self.detect_locker();
            let Some(locker) = &self.lock.locker else {
                self.lock_failed(
                    "Aucun verrouilleur disponible. Installez swaylock ou vérifiez lock_command.",
                );
                return;
            };
            info!(command = locker.name(), "launching screen locker");
            match locker.spawn(self) {
                Ok(child) => Some(child),
                Err(error) => {
                    warn!(%error, "cannot start screen locker");
                    self.lock_failed("Impossible de démarrer le verrouilleur.");
                    return;
                }
            }
        };

        self.lock.attempt_id = self.lock.attempt_id.wrapping_add(1);
        let id = self.lock.attempt_id;
        self.lock.attempt = Some(LockAttempt {
            child,
            deadline: Instant::now() + LOCK_TIMEOUT,
        });
        self.shell_changed();
        let timer = Timer::from_duration(CHECK_CHILD);
        if let Err(error) = self.loop_handle.insert_source(timer, move |_, _, state| {
            if state.lock.attempt_id != id || state.lock.attempt.is_none() {
                return TimeoutAction::Drop;
            }
            state.check_locker();
            if state.lock.attempt.is_some() {
                TimeoutAction::ToDuration(CHECK_CHILD)
            } else {
                TimeoutAction::Drop
            }
        }) {
            warn!(%error, "cannot monitor screen locker");
            self.lock_failed("Impossible de surveiller le verrouilleur.");
        }
    }

    fn check_locker(&mut self) {
        if self.lock.confirmed() {
            self.finish_lock_attempt();
            return;
        }
        let Some(attempt) = &mut self.lock.attempt else {
            return;
        };
        if let Some(child) = &mut attempt.child {
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => {
                    warn!(%status, "screen locker process exited before confirmation");
                    attempt.child = None;
                    let message = if matches!(status.code(), Some(126 | 127)) {
                        "Impossible de démarrer le verrouilleur. Vérifiez lock_command."
                    } else {
                        "Le verrouilleur s’est arrêté avant la confirmation."
                    };
                    self.lock_failed(message);
                    return;
                }
                Err(error) => {
                    warn!(%error, "cannot monitor screen locker");
                    self.lock_failed("Impossible de surveiller le verrouilleur.");
                    return;
                }
            }
        }

        if Instant::now() >= attempt.deadline {
            self.lock_failed("Le verrouillage n’a pas été confirmé à temps.");
        }
    }

    /// Runs after client dispatch and rendering, so a failed owner in the
    /// same dispatch batch cannot authorize sleep.
    pub fn finish_lock_attempt(&mut self) {
        if self.lock.confirmed() && self.lock.attempt.is_some() {
            self.end_lock_attempt(false);
            self.shell_changed();
            info!("session lock confirmed");
        }
    }

    fn end_lock_attempt(&mut self, failed: bool) {
        let Some(mut child) = self.lock.attempt.take().and_then(|attempt| attempt.child) else {
            return;
        };
        if failed {
            let _ = child.kill();
        }
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }

    fn lock_failed(&mut self, reason: &str) {
        self.end_lock_attempt(true);
        self.shell_changed();
        let reason = if self.power.cancel_waiting() {
            format!("Mise en veille refusée. {reason}")
        } else {
            reason.to_owned()
        };
        self.session_problem(reason);
    }

    /// Covers the desktop immediately when logind announces sleep, even if the
    /// locker is missing or takes longer than logind allows.
    pub fn protect_for_sleep(&mut self) {
        let outputs = self.outputs_needing_clear();
        if self.lock.machine.protect(outputs) {
            self.enter_lock();
        }
    }

    fn enter_lock(&mut self) {
        self.stop_sharing("session locking");
        self.lock.surfaces.clear();
        self.set_cursor(CursorImageStatus::default_named());
        self.refresh_idle_inhibition();
        // Ending a pointer grab from a Wayland request handler can lock up
        // the compositor. Defer the teardown until after dispatch.
        self.loop_handle.insert_idle(|state| {
            if state.is_locked() {
                state.tear_down_for_lock();
            }
        });
        self.shell_changed();
        self.redraw_whole();
        self.queue_redraw();
    }

    pub fn track_lock_output(&mut self, id: OutputId) {
        if self.lock.machine.track_output(id) {
            self.shell_changed();
        }
    }

    pub fn detach_lock_surface(&mut self, id: OutputId) -> Option<WlSurface> {
        self.lock
            .surfaces
            .remove(&id)
            .map(|surface| surface.wl_surface().clone())
    }

    pub fn track_visible_lock_outputs(&mut self) {
        if self.is_locked() {
            for id in self.outputs_needing_clear() {
                self.track_lock_output(id);
            }
        }
    }

    pub fn session_problem(&mut self, reason: String) {
        warn!(%reason, "session action failed");
        self.ipc_broadcast(&Event::SessionError {
            reason: reason.clone(),
        });
        let hint = if self.is_locked() {
            if matches!(self.backend, Backend::Winit(_)) {
                "Alt+L pour relancer le verrouilleur."
            } else {
                "Super+L pour relancer le verrouilleur."
            }
        } else {
            ""
        };
        self.lock.feedback = self.painter.session_feedback(&reason, hint).map(|pixmap| {
            MemoryRenderBuffer::from_slice(
                pixmap.data(),
                Fourcc::Abgr8888,
                (pixmap.width() as i32, pixmap.height() as i32),
                1,
                Transform::Normal,
                None,
            )
        });
        self.lock.feedback_id = self.lock.feedback_id.wrapping_add(1);
        self.redraw_whole();
        self.queue_redraw();
        if !self.is_locked() {
            let id = self.lock.feedback_id;
            let _ = self.loop_handle.insert_source(
                Timer::from_duration(FEEDBACK_DURATION),
                move |_, _, state| {
                    if state.lock.feedback_id == id {
                        state.clear_session_feedback();
                    }
                    TimeoutAction::Drop
                },
            );
        }
    }

    fn clear_session_feedback(&mut self) {
        if self.lock.feedback.take().is_some() {
            self.redraw_whole();
            self.queue_redraw();
        }
    }

    /// Outputs that must present a cleared frame before `locked` is sent.
    ///
    /// Only the screens showing something: none while the hardware session is
    /// paused (another VT) or the screens sleep (idle DPMS), and never a
    /// disconnected one, which would never present a frame and leave the
    /// locker waiting for `locked` forever.
    fn outputs_needing_clear(&self) -> Vec<OutputId> {
        match &self.backend {
            Backend::Udev(udev) => udev.visible_screen_ids(),
            Backend::Winit(_) => self.outputs.iter().map(|screen| screen.id).collect(),
        }
    }

    /// Tears down interactive desktop state (grabs, switcher, screenshot mode,
    /// constraints, focus) when entering the locked state.
    fn tear_down_for_lock(&mut self) {
        self.stop_key_repeat();
        if self.qwerty {
            self.set_qwerty(false);
        }
        // Restore any lifted window from an in-progress drag without leaving
        // stray focus or grabs behind.
        self.cancel_gesture_silent();
        self.switcher = None;
        self.screenshot_mode = None;
        self.screenshot_freeze = None;
        self.dnd_visual = None;
        self.hover = None;
        self.panel_focus = None;
        self.pointer_freed = None;
        self.swallowed_press = false;
        self.keys.mod_tap = ModTap::default();
        self.keys.layout_chord = Default::default();

        let serial = SERIAL_COUNTER.next_serial();
        if let Some(pointer) = self.seat.get_pointer() {
            if let Some((surface, _)) = &self.pointer_on {
                with_pointer_constraint(surface, &pointer, |constraint| {
                    if let Some(constraint) = constraint.filter(|c| c.is_active()) {
                        constraint.deactivate();
                    }
                });
            }
            if pointer.is_grabbed() {
                pointer.unset_grab(self, serial, smithay::backend::input::InputTime::now());
            }
            let location = pointer.current_location();
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial,
                    time: smithay::backend::input::InputTime::now(),
                },
            );
            pointer.frame(self);
        }
        self.pointer_on = None;

        if let Some(keyboard) = self.seat.get_keyboard() {
            if keyboard.is_grabbed() {
                keyboard.unset_grab(self);
            }
            keyboard.set_focus(self, None, serial);
        }

        // If the locker already attached a `LockSurface` in the same dispatch
        // batch as `lock`, restore keyboard and pointer focus to it immediately.
        if !self.lock.surfaces.is_empty() {
            self.sync_keyboard_focus();
            self.refresh_pointer_focus();
        }
    }

    /// Reaps dead lock owners or dead lock surfaces after client dispatch.
    ///
    /// If the owning locker disconnected without calling `unlock_and_destroy`,
    /// the session transitions to [`LockPhase::Defunct`] and **remains
    /// locked** (solid black screens, zero desktop input).
    pub fn maintain_lock(&mut self) {
        let owner_dead = self
            .lock
            .machine
            .owner()
            .is_some_and(|owner| !owner.is_alive());
        if owner_dead && self.lock.machine.owner_died() {
            warn!(
                "session lock client disconnected without unlocking; session remains locked (Mod+L starts a new locker)"
            );
            self.lock.pending_confirmation = None;
            self.lock.surfaces.clear();
            self.lock_failed("Le verrouilleur s’est arrêté. La session reste protégée.");
            self.clear_lock_focus();
            self.redraw_whole();
            self.queue_redraw();
            return;
        }

        if self.lock.is_locked() {
            let before = self.lock.surfaces.len();
            self.lock.surfaces.retain(|_, surface| surface.alive());
            if self.lock.surfaces.len() != before {
                self.shell_changed();
                self.sync_keyboard_focus();
                self.refresh_pointer_focus();
                self.redraw_whole();
                self.queue_redraw();
            }
        }
    }

    /// Clears pointer and keyboard focus while staying locked.
    fn clear_lock_focus(&mut self) {
        let serial = SERIAL_COUNTER.next_serial();
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, None, serial);
        }
        if let Some(pointer) = self.seat.get_pointer() {
            let location = pointer.current_location();
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location,
                    serial,
                    time: smithay::backend::input::InputTime::now(),
                },
            );
            pointer.frame(self);
        }
        self.pointer_on = None;
        if matches!(self.cursor_status, CursorImageStatus::Surface(_)) {
            self.set_cursor(CursorImageStatus::default_named());
        }
    }

    /// Called once a locked frame has been presented on `output` (or on all
    /// outputs in nested mode when `output` is `None`). Sends `locked` to the
    /// locker client once every output is cleared.
    pub fn lock_frame_presented(&mut self, output: Option<OutputId>) {
        let was_confirmed = self.lock.machine.is_confirmed();
        if self.lock.machine.mark_output_presented(output) {
            self.send_pending_lock_confirmation();
        }
        if was_confirmed != self.lock.machine.is_confirmed() {
            self.shell_changed();
        }
    }

    /// Forces confirmation of any pending lock (e.g. when pausing the VT).
    pub fn confirm_pending_lock(&mut self) {
        self.lock_frame_presented(None);
    }

    fn send_pending_lock_confirmation(&mut self) {
        let Some(locker) = self.lock.pending_confirmation.take() else {
            return;
        };
        if locker.ext_session_lock().is_alive() {
            locker.lock();
        } else {
            // The locker died while we were clearing the screens; stay locked
            // in the defunct state without sending `locked`.
            drop(locker);
            self.maintain_lock();
        }
    }

    /// Mapped lock surfaces with their output's global rectangle, for locked
    /// scene rendering.
    pub fn lock_surfaces_to_render(&self) -> Vec<(WlSurface, Rect)> {
        self.lock
            .surfaces
            .iter()
            .filter_map(|(&output_id, lock_surface)| {
                if !lock_surface.alive() {
                    return None;
                }
                let mapped = lock_surface.with_committed_state(|state| state.is_some());
                if !mapped {
                    return None;
                }
                let screen = self.shell.screen(output_id)?;
                Some((lock_surface.wl_surface().clone(), screen.rect))
            })
            .collect()
    }

    /// Keyboard focus target while locked: the lock surface on the pointer's
    /// screen, else the center screen's lock surface, else any live lock
    /// surface, else `None` (never a desktop window or panel).
    pub fn lock_keyboard_focus(&self) -> Option<KeyFocus> {
        let on_output = |id: OutputId| {
            self.lock
                .surfaces
                .get(&id)
                .filter(|surface| surface.alive())
                .map(|surface| KeyFocus::from(surface.wl_surface().clone()))
        };
        if let Some(screen) = self.pointer_screen()
            && let Some(focus) = on_output(screen.id)
        {
            return Some(focus);
        }
        if let Some(center) = self
            .shell
            .screens
            .iter()
            .find(|screen| screen.role == OutputRole::Center)
            && let Some(focus) = on_output(center.id)
        {
            return Some(focus);
        }
        self.lock
            .surfaces
            .values()
            .find(|surface| surface.alive())
            .map(|surface| KeyFocus::from(surface.wl_surface().clone()))
    }

    /// Pointer hit-test while locked: only live lock surfaces can receive
    /// pointer events.
    pub fn lock_surface_under(
        &self,
        location: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let point =
            coquille_model::Point::new(location.x.floor() as i32, location.y.floor() as i32);
        let screen = self.shell.screen_at(point)?;
        let lock_surface = self
            .lock
            .surfaces
            .get(&screen.id)
            .filter(|surface| surface.alive())?;
        let origin = Point::<i32, Logical>::from((screen.rect.x, screen.rect.y));
        let (surface, offset) = under_from_surface_tree(
            lock_surface.wl_surface(),
            location - origin.to_f64(),
            (0, 0),
            WindowSurfaceType::ALL,
        )?;
        Some((surface, (offset + origin).to_f64()))
    }

    /// Returns the output ID owning `surface` if it is a tracked lock surface
    /// (or a subsurface of one).
    pub fn lock_surface_output(&self, surface: &WlSurface) -> Option<OutputId> {
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        self.lock
            .surfaces
            .iter()
            .find_map(|(&id, lock_surface)| (*lock_surface.wl_surface() == root).then_some(id))
    }

    /// Handles a commit on a lock surface (updates keyboard/pointer focus once
    /// the surface maps).
    pub fn commit_lock_surface(&mut self, surface: &WlSurface) {
        self.shell_changed();
        if !self.is_locked() {
            return;
        }
        if self.lock_surface_output(surface).is_some() {
            self.sync_keyboard_focus();
            self.refresh_pointer_focus();
        }
    }

    /// Reconfigures live lock surfaces after output sizes or scales change.
    pub fn reconfigure_lock_surfaces(&self) {
        if !self.is_locked() {
            return;
        }
        for (&output_id, lock_surface) in &self.lock.surfaces {
            if !lock_surface.alive() {
                continue;
            }
            let Some(info) = self.shell.screen(output_id) else {
                continue;
            };
            let width = u32::try_from(info.rect.w.max(1)).unwrap_or(1);
            let height = u32::try_from(info.rect.h.max(1)).unwrap_or(1);
            crate::scale::tell_scale(lock_surface.wl_surface(), info.scale);
            lock_surface.with_pending_state(|state| {
                state.size = Some((width, height).into());
            });
            lock_surface.send_configure();
        }
    }

    /// Sends frame callbacks exclusively to lock surfaces (and cursor surface)
    /// while the session is locked.
    pub fn send_lock_frame_callbacks(&self, screen: Option<OutputId>) {
        let time = self.start_time.elapsed();
        let throttle = Some(Duration::ZERO);
        for (&output_id, lock_surface) in &self.lock.surfaces {
            if !lock_surface.alive() {
                continue;
            }
            if screen.is_some_and(|wanted| wanted != output_id) {
                continue;
            }
            if let Some(output) = self.output(output_id) {
                send_frames_surface_tree(
                    lock_surface.wl_surface(),
                    output,
                    time,
                    throttle,
                    |_, _| Some(output.clone()),
                );
            }
        }
        if let CursorImageStatus::Surface(surface) = &self.cursor_status {
            let pointer_screen = self.pointer_screen().map(|s| s.id);
            let output = pointer_screen
                .filter(|id| screen.is_none_or(|wanted| wanted == *id))
                .and_then(|id| self.output(id));
            if let Some(output) = output {
                send_frames_surface_tree(surface, output, time, throttle, |_, _| {
                    Some(output.clone())
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_waits_for_all_outputs_before_confirming_then_unlocks() {
        let mut machine = LockMachine::<u32>::default();
        assert!(!machine.is_locked());

        let decision = machine.request_lock(1, [OutputId(0), OutputId(1)]);
        assert_eq!(
            decision,
            LockDecision::Accept {
                newly_locked: true,
                confirm_now: false,
            }
        );
        assert!(machine.is_locked());
        assert!(machine.is_live_locked());
        assert!(machine.is_owner(&1));
        assert!(!machine.is_owner(&2));

        // First output presented: still waiting for the second.
        assert!(!machine.mark_output_presented(Some(OutputId(0))));
        assert_eq!(
            machine.phase(),
            &LockPhase::Locked {
                owner: 1,
                confirmed: false
            }
        );

        // Second output presented: lock is confirmed now.
        assert!(machine.mark_output_presented(Some(OutputId(1))));
        assert_eq!(
            machine.phase(),
            &LockPhase::Locked {
                owner: 1,
                confirmed: true
            }
        );
        // Subsequent frames do not re-confirm.
        assert!(!machine.mark_output_presented(Some(OutputId(0))));

        // Explicit unlock restores the desktop.
        assert!(machine.unlock());
        assert!(!machine.is_locked());
        assert!(!machine.is_live_locked());
        assert_eq!(machine.phase(), &LockPhase::Unlocked);
    }

    #[test]
    fn lock_with_no_pending_outputs_confirms_immediately() {
        let mut machine = LockMachine::<u32>::default();
        let decision = machine.request_lock(7, []);
        assert_eq!(
            decision,
            LockDecision::Accept {
                newly_locked: true,
                confirm_now: true,
            }
        );
        assert_eq!(
            machine.phase(),
            &LockPhase::Locked {
                owner: 7,
                confirmed: true
            }
        );
    }

    #[test]
    fn nested_frame_presentation_clears_all_outputs_at_once() {
        let mut machine = LockMachine::<u32>::default();
        machine.request_lock(1, [OutputId(0), OutputId(1), OutputId(2)]);
        assert!(machine.mark_output_presented(None));
        assert_eq!(
            machine.phase(),
            &LockPhase::Locked {
                owner: 1,
                confirmed: true
            }
        );
    }

    #[test]
    fn second_locker_is_rejected_while_active_lock_is_alive() {
        let mut machine = LockMachine::<u32>::default();
        assert!(matches!(
            machine.request_lock(1, [OutputId(0)]),
            LockDecision::Accept { .. }
        ));
        assert_eq!(machine.request_lock(2, [OutputId(0)]), LockDecision::Reject);
        // Even after confirmation, another locker is still rejected.
        assert!(machine.mark_output_presented(Some(OutputId(0))));
        assert_eq!(machine.request_lock(3, [OutputId(0)]), LockDecision::Reject);
        assert!(machine.is_owner(&1));
    }

    #[test]
    fn locker_crash_keeps_session_locked_and_allows_replacement_locker() {
        let mut machine = LockMachine::<u32>::default();
        machine.request_lock(1, [OutputId(0)]);
        assert!(machine.mark_output_presented(Some(OutputId(0))));

        // Locker 1 crashes without calling unlock_and_destroy.
        assert!(machine.owner_died());
        assert!(machine.is_locked());
        assert!(!machine.is_live_locked());
        assert!(!machine.is_owner(&1));
        assert_eq!(machine.phase(), &LockPhase::Defunct);

        // Unlock cannot succeed while defunct (no owning locker).
        assert!(!machine.unlock());
        assert!(machine.is_locked());

        // A replacement locker can connect and take ownership immediately
        // because screens are already cleared and black.
        assert_eq!(
            machine.request_lock(2, [OutputId(0)]),
            LockDecision::Accept {
                newly_locked: false,
                confirm_now: true,
            }
        );
        assert!(machine.is_locked());
        assert!(machine.is_live_locked());
        assert!(machine.is_owner(&2));

        // The replacement locker can now authenticate and unlock the session.
        assert!(machine.unlock());
        assert!(!machine.is_locked());
        assert_eq!(machine.phase(), &LockPhase::Unlocked);
    }

    #[test]
    fn locker_crash_before_confirmation_also_stays_locked() {
        let mut machine = LockMachine::<u32>::default();
        machine.request_lock(1, [OutputId(0), OutputId(1)]);
        assert!(machine.owner_died());
        assert!(machine.is_locked());
        assert_eq!(machine.phase(), &LockPhase::Defunct);
        // One output clears while defunct: still waiting for the other.
        assert!(!machine.mark_output_presented(Some(OutputId(0))));
        assert_eq!(
            machine.request_lock(2, [OutputId(0), OutputId(1)]),
            LockDecision::Accept {
                newly_locked: false,
                confirm_now: false,
            }
        );
        assert!(machine.mark_output_presented(Some(OutputId(1))));
    }

    #[test]
    fn resolve_lock_command_prefers_config_then_hyprlock_then_swaylock() {
        assert_eq!(
            resolve_lock_command(Some("my-locker --flag"), |_| false),
            Some(Locker::Shell("my-locker --flag".to_owned()))
        );
        assert_eq!(
            resolve_lock_command(Some("   "), |name| name == "swaylock"),
            Some(Locker::Program("swaylock".to_owned()))
        );
        assert_eq!(
            resolve_lock_command(None, |name| matches!(name, "hyprlock" | "swaylock")),
            Some(Locker::Program("hyprlock".to_owned()))
        );
        assert_eq!(
            resolve_lock_command(None, |name| name == "swaylock"),
            Some(Locker::Program("swaylock".to_owned()))
        );
        assert_eq!(resolve_lock_command(None, |_| false), None);
        assert_eq!(
            resolve_lock_command(Some("/missing/locker"), |name| name == "swaylock"),
            None
        );
    }

    #[test]
    fn sleep_guard_precedes_the_client_and_a_disconnected_screen_cannot_stall_it() {
        let mut machine = LockMachine::<u32>::default();
        assert!(machine.protect([OutputId(0), OutputId(1), OutputId(2)]));
        assert!(machine.is_locked());
        assert!(!machine.is_confirmed());
        assert!(!machine.mark_output_presented(Some(OutputId(0))));
        assert_eq!(
            machine.request_lock(1, []),
            LockDecision::Accept {
                newly_locked: false,
                confirm_now: false
            }
        );
        assert!(!machine.mark_output_presented(Some(OutputId(1))));
        assert!(!machine.is_confirmed());
        // The unplugged output no longer has anything visible to clear.
        assert!(machine.mark_output_presented(Some(OutputId(2))));
        assert!(machine.is_confirmed());
        // A returning screen must clear a frame before readiness is restored.
        assert!(machine.track_output(OutputId(2)));
        assert!(!machine.is_confirmed());
        assert!(!machine.mark_output_presented(Some(OutputId(2))));
        assert!(machine.is_confirmed());
        assert!(machine.owner_died());
        assert!(machine.is_locked());
        assert!(!machine.is_confirmed());
    }
}
