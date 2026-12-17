//! Low-level keyboard hook (`WH_KEYBOARD_LL`) that turns a bare `Super`
//! (`LWin` / `RWin`) tap into a launcher toggle while suppressing the Windows
//! Start menu (§3.6).
//!
//! All `Win+<key>` combinations (`Win+L`, `Win+E`, `Win+D`, `Win+Shift+S`,
//! etc.) are left untouched: if any other key is pressed while `Super` is held,
//! the tap is disarmed and Windows handles the shortcut normally.

use coquille_model::ModTap;

/// Pure state machine distinguishing a bare `Super` tap from a shortcut.
///
/// Wraps the compositor's [`ModTap`] with what Win32 virtual key events need:
/// two Super keys, and key repeats sending repeated `key_down` events.
// Pure logic, tested everywhere; only the Windows build uses it.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SuperTap {
    /// Currently held Super key virtual-key code (if any).
    held_vk: Option<u16>,
    /// Whether the held Super key is still eligible to fire as a bare tap.
    tap: ModTap,
}

// Pure logic, tested everywhere; only the Windows build uses it.
#[cfg_attr(not(windows), allow(dead_code))]
impl SuperTap {
    /// Virtual-key codes treated as the shell `Super` key (`VK_LWIN` / `VK_RWIN`).
    pub const VK_LWIN: u16 = 0x5B;
    pub const VK_RWIN: u16 = 0x5C;

    /// Nothing held.
    pub const fn new() -> Self {
        Self {
            held_vk: None,
            tap: ModTap::new(),
        }
    }

    pub const fn is_super(vk: u16) -> bool {
        vk == Self::VK_LWIN || vk == Self::VK_RWIN
    }

    /// Processes a key-down event. `other_modifier_held` is `true` when Ctrl,
    /// Alt, or Shift is already down.
    pub fn key_down(&mut self, vk: u16, other_modifier_held: bool) {
        if Self::is_super(vk) {
            if self.held_vk == Some(vk) {
                // Auto-repeat while Super is held: keep current armed state.
                return;
            }
            if self.held_vk.is_none() {
                self.held_vk = Some(vk);
                self.tap.key_pressed(true, !other_modifier_held);
            } else {
                // Both LWin and RWin pressed together: not a bare tap.
                self.tap.disturb();
            }
        } else if self.held_vk.is_some() {
            // Any other key pressed while Super is held turns this into a shortcut.
            self.tap.key_pressed(false, false);
        }
    }

    /// Processes a key-up event. Returns `true` when this ends a bare `Super`
    /// tap (caller should inject the neutral mask key and toggle the launcher).
    pub fn key_up(&mut self, vk: u16) -> bool {
        if Self::is_super(vk) {
            if self.held_vk == Some(vk) {
                self.held_vk = None;
                return self.tap.key_released(true);
            }
            self.tap.disturb();
        }
        false
    }
}

#[cfg(windows)]
mod win_hook {
    use super::SuperTap;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tracing::info;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
        VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, PostThreadMessageW,
        SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP,
        WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    /// Posted to the Win32 message-pump thread when a bare `Super` tap completes.
    pub const WM_SUPER_TAP: u32 = WM_APP + 3;

    /// Unassigned Win32 virtual key used as a neutral "mask key" (AutoHotkey
    /// technique) to prevent Explorer from opening the Start menu on `Win` up.
    const VK_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

    static TARGET_THREAD: AtomicU32 = AtomicU32::new(0);

    thread_local! {
        static TAP_STATE: RefCell<SuperTap> = const { RefCell::new(SuperTap::new()) };
    }

    /// RAII guard for the low-level keyboard hook. Unhooks on drop.
    pub struct KeyboardHook {
        handle: HHOOK,
    }

    impl KeyboardHook {
        /// Installs `WH_KEYBOARD_LL` on the current message-pump thread.
        pub fn install(ui_thread_id: u32) -> Result<Self, String> {
            TARGET_THREAD.store(ui_thread_id, Ordering::Relaxed);
            // SAFETY: Hook callback runs on this thread's Win32 message loop and
            // performs only fast state updates + `PostThreadMessageW`.
            #[allow(unsafe_code)]
            let handle =
                unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0) }
                    .map_err(|e| format!("SetWindowsHookExW(WH_KEYBOARD_LL): {e}"))?;
            info!("Super-tap keyboard hook installed (bare Win toggles launcher)");
            Ok(Self { handle })
        }
    }

    impl Drop for KeyboardHook {
        fn drop(&mut self) {
            if !self.handle.0.is_null() {
                // SAFETY: Unhooks the handle created in `KeyboardHook::install`.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = UnhookWindowsHookEx(self.handle);
                }
            }
        }
    }

    fn is_other_modifier_down() -> bool {
        // SAFETY: `GetAsyncKeyState` is a read-only Win32 query.
        #[allow(unsafe_code)]
        unsafe {
            (GetAsyncKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0
        }
    }

    fn send_mask_key() {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_MASK,
                        wScan: 0,
                        dwFlags: Default::default(),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_MASK,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        // SAFETY: Valid stack array of `INPUT` structs passed to `SendInput`.
        #[allow(unsafe_code)]
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn ll_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 && lparam.0 != 0 {
            // SAFETY: When `code >= 0`, Win32 guarantees `lparam` points to `KBDLLHOOKSTRUCT`.
            let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            // Ignore injected keys (including our own VK_MASK).
            if (kb.flags.0 & LLKHF_INJECTED.0) == 0 {
                let vk = kb.vkCode as u16;
                let msg = wparam.0 as u32;
                match msg {
                    WM_KEYDOWN | WM_SYSKEYDOWN => {
                        let other_mod = SuperTap::is_super(vk) && is_other_modifier_down();
                        TAP_STATE.with(|cell| cell.borrow_mut().key_down(vk, other_mod));
                    }
                    WM_KEYUP | WM_SYSKEYUP => {
                        let fired = TAP_STATE.with(|cell| cell.borrow_mut().key_up(vk));
                        if fired {
                            send_mask_key();
                            let tid = TARGET_THREAD.load(Ordering::Relaxed);
                            if tid != 0 {
                                // SAFETY: `PostThreadMessageW` is async and non-blocking.
                                unsafe {
                                    let _ =
                                        PostThreadMessageW(tid, WM_SUPER_TAP, WPARAM(0), LPARAM(0));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // SAFETY: Standard hook chaining.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }
}

#[cfg(windows)]
pub use win_hook::{KeyboardHook, WM_SUPER_TAP};

#[cfg(test)]
mod tests {
    use super::SuperTap;

    #[test]
    fn bare_lwin_tap_fires_once() {
        let mut tap = SuperTap::default();
        tap.key_down(SuperTap::VK_LWIN, false);
        assert!(tap.key_up(SuperTap::VK_LWIN));
        assert!(!tap.key_up(SuperTap::VK_LWIN));
    }

    #[test]
    fn bare_rwin_tap_fires() {
        let mut tap = SuperTap::default();
        tap.key_down(SuperTap::VK_RWIN, false);
        assert!(tap.key_up(SuperTap::VK_RWIN));
    }

    #[test]
    fn lwin_auto_repeat_still_fires_on_release() {
        let mut tap = SuperTap::default();
        tap.key_down(SuperTap::VK_LWIN, false);
        tap.key_down(SuperTap::VK_LWIN, false);
        tap.key_down(SuperTap::VK_LWIN, false);
        assert!(tap.key_up(SuperTap::VK_LWIN));
    }

    #[test]
    fn win_plus_key_is_not_a_tap() {
        let mut tap = SuperTap::default();
        tap.key_down(SuperTap::VK_LWIN, false);
        tap.key_down(b'E' as u16, false);
        assert!(!tap.key_up(b'E' as u16));
        assert!(!tap.key_up(SuperTap::VK_LWIN));
    }

    #[test]
    fn ctrl_plus_win_is_not_a_tap() {
        let mut tap = SuperTap::default();
        tap.key_down(SuperTap::VK_LWIN, true);
        assert!(!tap.key_up(SuperTap::VK_LWIN));
    }

    #[test]
    fn releasing_unrelated_key_during_win_hold_keeps_tap_armed() {
        // e.g. user was holding W in a game, taps Win while releasing W.
        let mut tap = SuperTap::default();
        tap.key_down(SuperTap::VK_LWIN, false);
        assert!(!tap.key_up(b'W' as u16));
        assert!(tap.key_up(SuperTap::VK_LWIN));
    }

    #[test]
    fn both_win_keys_together_are_not_a_tap() {
        let mut tap = SuperTap::new();
        tap.key_down(SuperTap::VK_LWIN, false);
        tap.key_down(SuperTap::VK_RWIN, false);
        assert!(!tap.key_up(SuperTap::VK_RWIN));
        assert!(!tap.key_up(SuperTap::VK_LWIN));
    }

    #[test]
    fn a_stray_win_release_spoils_the_held_one() {
        // RWin released while LWin is held (its press was missed).
        let mut tap = SuperTap::new();
        tap.key_down(SuperTap::VK_LWIN, false);
        assert!(!tap.key_up(SuperTap::VK_RWIN));
        assert!(!tap.key_up(SuperTap::VK_LWIN));
        // The next tap starts afresh.
        tap.key_down(SuperTap::VK_LWIN, false);
        assert!(tap.key_up(SuperTap::VK_LWIN));
    }

    #[test]
    fn keys_pressed_before_win_do_not_count() {
        let mut tap = SuperTap::new();
        tap.key_down(b'W' as u16, false);
        tap.key_down(SuperTap::VK_LWIN, false);
        assert!(tap.key_up(SuperTap::VK_LWIN));
        assert!(SuperTap::is_super(0x5B) && SuperTap::is_super(0x5C) && !SuperTap::is_super(0x5D));
        assert_eq!(SuperTap::new(), SuperTap::default());
    }
}
