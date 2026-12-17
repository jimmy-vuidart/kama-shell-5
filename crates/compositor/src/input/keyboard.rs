//! Keyboard input: shortcuts, the tap of the shell modifier, key repeat of
//! shell actions and the Alt + Shift layout chord.

use super::*;

/// Whether a key is one of the Alt + Shift chord that switches the layout.
pub(super) fn chord_key(syms: &[Keysym]) -> Option<crate::keyboard_layout::ChordKey> {
    use crate::keyboard_layout::ChordKey;
    syms.iter().find_map(|sym| match *sym {
        Keysym::Alt_L | Keysym::Alt_R | Keysym::Meta_L | Keysym::Meta_R => Some(ChordKey::Alt),
        Keysym::Shift_L | Keysym::Shift_R => Some(ChordKey::Shift),
        _ => None,
    })
}

impl State {
    pub(super) fn key(&mut self, keycode: Keycode, key_state: KeyState, time: InputTime) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let mod_key = self.mod_key;
        let mut tapped = false;
        let mut chord = false;
        let mut cancelled = false;
        let mut switch = None;
        let mut released = None;
        let pressed = keycode.raw();

        let action = keyboard.input::<Option<Action>, _>(
            self,
            keycode,
            key_state,
            serial,
            time,
            |state, modifiers, handle| {
                let keycode = handle.raw_code().raw();
                if key_state == KeyState::Released {
                    released = Some(keycode);
                }
                if state.is_locked() {
                    if key_state == KeyState::Released {
                        let before = state.keys.suppressed_keys.len();
                        state.keys.suppressed_keys.retain(|key| *key != keycode);
                        return if state.keys.suppressed_keys.len() != before {
                            FilterResult::Intercept(None)
                        } else {
                            FilterResult::Forward
                        };
                    }
                    let press = KeyPress {
                        main: mod_key.is_held(modifiers),
                        shift: modifiers.shift,
                        ctrl: modifiers.ctrl,
                        alt: modifiers.alt,
                        syms: &handle.raw_syms(),
                        modified: handle.modified_sym(),
                    };
                    return match action_for_locked(press) {
                        Some(action) => {
                            state.keys.suppressed_keys.push(keycode);
                            FilterResult::Intercept(Some(action))
                        }
                        None => FilterResult::Forward,
                    };
                }
                // Nothing reaches the desktop while the startup splash
                // hides it, but the ways out.
                if state.splash.is_some() && key_state == KeyState::Pressed {
                    let press = KeyPress {
                        main: mod_key.is_held(modifiers),
                        shift: modifiers.shift,
                        ctrl: modifiers.ctrl,
                        alt: modifiers.alt,
                        syms: &handle.raw_syms(),
                        modified: handle.modified_sym(),
                    };
                    state.keys.suppressed_keys.push(keycode);
                    return FilterResult::Intercept(match action_for(press) {
                        Some(action @ (Action::SwitchVt(_) | Action::Quit)) => Some(action),
                        _ => None,
                    });
                }
                if state.screenshot_mode.is_some() {
                    let is_escape = handle.raw_syms().contains(&Keysym::Escape);
                    if is_escape && key_state == KeyState::Pressed {
                        state.screenshot_mode = None;
                        state.screenshot_freeze = None;
                        state.redraw_whole();
                        state.refresh_pointer_focus();
                        state.queue_redraw();
                    }
                    return FilterResult::Intercept(None);
                }
                let is_mod = mod_key.is_key(&handle.raw_syms());
                let chord_key = chord_key(&handle.raw_syms());
                if key_state == KeyState::Released {
                    chord = state.keys.layout_chord.key_released(chord_key);
                    released = Some(keycode);
                    // Alt let go ends the switch; the client saw Alt go
                    // down, it sees it go up.
                    let alt = [Keysym::Alt_L, Keysym::Alt_R];
                    if state.switcher.is_some() && handle.raw_syms().iter().any(|s| alt.contains(s))
                    {
                        switch = Some(SwitcherKey::Finish);
                    }
                    tapped = state.keys.mod_tap.key_released(is_mod);
                    // The client never saw the press: hide the release too.
                    let before = state.keys.suppressed_keys.len();
                    state.keys.suppressed_keys.retain(|key| *key != keycode);
                    return if state.keys.suppressed_keys.len() != before {
                        FilterResult::Intercept(None)
                    } else {
                        FilterResult::Forward
                    };
                }
                state
                    .keys
                    .mod_tap
                    .key_pressed(is_mod, mod_key.is_alone(modifiers));
                state
                    .keys
                    .layout_chord
                    .key_pressed(chord_key, modifiers.ctrl || modifiers.logo);
                if state.gesture.is_some() {
                    // Held to show the drop zones in the middle of a drag,
                    // the modifier is not a tap.
                    state.keys.mod_tap.disturb();
                    if handle.raw_syms().contains(&Keysym::Escape) && state.can_cancel_gesture() {
                        state.keys.suppressed_keys.push(keycode);
                        cancelled = true;
                        return FilterResult::Intercept(None);
                    }
                }
                if state.switcher.is_some() {
                    // While choosing, keys go to the switcher, not to the
                    // window that has the focus; modifiers and Tab go on.
                    let syms = handle.raw_syms();
                    let has = |sym: Keysym| syms.contains(&sym);
                    switch = if has(Keysym::Escape) {
                        Some(SwitcherKey::Cancel)
                    } else if has(Keysym::Right) || has(Keysym::Down) {
                        Some(SwitcherKey::Step(true))
                    } else if has(Keysym::Left) || has(Keysym::Up) {
                        Some(SwitcherKey::Step(false))
                    } else {
                        None
                    };
                    let passes = has(Keysym::Tab) || syms.iter().all(|sym| sym.is_modifier_key());
                    if switch.is_some() || !passes {
                        state.keys.suppressed_keys.push(keycode);
                        return FilterResult::Intercept(None);
                    }
                }
                let press = KeyPress {
                    main: mod_key.is_held(modifiers),
                    shift: modifiers.shift,
                    ctrl: modifiers.ctrl,
                    alt: modifiers.alt,
                    syms: &handle.raw_syms(),
                    modified: handle.modified_sym(),
                };
                match action_for(press) {
                    Some(action) => {
                        state.keys.suppressed_keys.push(keycode);
                        FilterResult::Intercept(Some(action))
                    }
                    None => FilterResult::Forward,
                }
            },
        );
        if released.is_some_and(|code| self.keys.key_repeat.is_some_and(|(held, _)| held == code)) {
            self.stop_key_repeat();
        }
        if let Some(Some(action)) = action {
            if action.repeats() {
                self.start_key_repeat(pressed, action);
            }
            self.run(action);
        }
        if cancelled {
            self.cancel_gesture();
        }
        match switch {
            Some(SwitcherKey::Step(forward)) => self.switch_window(forward),
            Some(SwitcherKey::Cancel) => self.cancel_switch(),
            Some(SwitcherKey::Finish) => self.finish_switch(),
            None => {}
        }
        // The shell modifier alone, pressed and released: the launcher of the
        // dock, and with it the way out of a game that holds the pointer.
        if tapped && !self.greeter {
            self.toggle_launcher();
        }
        // Alt + Shift, as on Windows: QWERTY for games, or the usual layout
        // back. Applied once both are up, so no modifier stays stuck.
        if chord && !self.greeter {
            self.set_qwerty(!self.qwerty);
        }
    }

    /// Repeats a held step key, as clients repeat theirs: after a delay,
    /// then at a steady pace, until it is let go.
    pub(super) fn start_key_repeat(&mut self, keycode: u32, action: Action) {
        const DELAY: Duration = Duration::from_millis(400);
        const PACE: Duration = Duration::from_millis(80);
        self.stop_key_repeat();
        let token =
            self.loop_handle
                .insert_source(Timer::from_duration(DELAY), move |_, _, state| {
                    state.run(action);
                    TimeoutAction::ToDuration(PACE)
                });
        match token {
            Ok(token) => self.keys.key_repeat = Some((keycode, token)),
            Err(error) => warn!(?error, "no repeat for a held key"),
        }
    }

    pub fn stop_key_repeat(&mut self) {
        if let Some((_, token)) = self.keys.key_repeat.take() {
            self.loop_handle.remove(token);
        }
    }

    pub(super) fn run(&mut self, action: Action) {
        debug!(?action, "shortcut");
        if self.greeter && !matches!(action, Action::SwitchVt(_) | Action::Quit) {
            return;
        }
        match action {
            Action::Quit => {
                info!("quitting on request");
                self.loop_signal.stop();
            }
            Action::SpawnTerminal => {
                let terminal = self.terminal.clone();
                self.spawn(&terminal);
            }
            Action::OpenSettings => {
                let beside = std::env::current_exe().ok();
                let beside = beside.as_deref().and_then(std::path::Path::parent);
                let command = settings_command(beside, self.config_path.as_deref());
                self.spawn(&command);
            }
            Action::LockSession => self.trigger_lock(),
            Action::RestoreWindow => {
                if self.shell.desk.restore_last().is_some() {
                    self.apply_arrangement();
                }
            }
            Action::LeaveFullscreen => {
                let screen = self.pointer_screen();
                let game = screen.and_then(|screen| self.shell.desk.game_to_release(screen.id));
                if let Some(game) = game {
                    self.leave_fullscreen(game);
                }
            }
            Action::SwitchVt(vt) => self.backend.switch_vt(vt),
            // The dock holds the brightness, and shows it.
            Action::Brightness { up } => self.brightness_key(up),
            // The dock holds the sound and talks to the players.
            Action::Media(key) => self.media_key(key),
            Action::ScreenshotRegion => self.start_region_screenshot(),
            Action::SwitchWindow { forward } => self.switch_window(forward),
        }
    }
}

#[cfg(test)]
mod tests {
    // What Smithay makes of the keyboard LEDs and of xkb's Num Lock, as
    // `apply_keyboard_layout` relies on it.
    #[test]
    fn led_state_conversion_sets_num_lock_flag() {
        use smithay::input::keyboard::LedState;
        use smithay::reexports::input::Led;

        let state = LedState {
            num: Some(true),
            caps: Some(false),
            scroll: None,
        };
        let leds: Led = state.into();
        assert!(leds.contains(Led::NUMLOCK));
        assert!(!leds.contains(Led::CAPSLOCK));
        assert!(!leds.contains(Led::SCROLLLOCK));

        let state_off = LedState {
            num: Some(false),
            caps: Some(true),
            scroll: Some(false),
        };
        let leds_off: Led = state_off.into();
        assert!(!leds_off.contains(Led::NUMLOCK));
        assert!(leds_off.contains(Led::CAPSLOCK));
    }

    #[test]
    fn xkb_num_lock_key_toggles_modifier() {
        use smithay::input::keyboard::xkb;

        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            "fr",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .unwrap();
        let mut state = xkb::State::new(&keymap);

        let num_mod = keymap.mod_get_index(xkb::MOD_NAME_NUM);
        assert_ne!(num_mod, xkb::MOD_INVALID);

        assert!(!state.mod_index_is_active(num_mod, xkb::STATE_MODS_LOCKED));

        // Keycode 77 is KEY_NUMLOCK in XKB (evdev 69 + 8)
        let num_lock_kc = xkb::Keycode::new(77);
        state.update_key(num_lock_kc, xkb::KeyDirection::Down);
        state.update_key(num_lock_kc, xkb::KeyDirection::Up);

        assert!(state.mod_index_is_active(num_mod, xkb::STATE_MODS_LOCKED));

        state.update_key(num_lock_kc, xkb::KeyDirection::Down);
        state.update_key(num_lock_kc, xkb::KeyDirection::Up);

        assert!(!state.mod_index_is_active(num_mod, xkb::STATE_MODS_LOCKED));
    }
}
