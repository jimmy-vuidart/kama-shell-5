//! Windows 11 window manager for coquille.
//!
//! Runs a Win32 message loop with out-of-context `SetWinEventHook` hooks,
//! optional `WH_KEYBOARD_LL` Super-tap hook (bare `Win` toggles the launcher
//! instead of opening the Windows Start menu), optional reversible taskbar
//! hiding, and a named-pipe IPC server feeding `coquille_model::Desk`.
//! Press `Ctrl+Alt+Shift+Escape` or `Ctrl+C` to exit cleanly.

mod keyboard;
mod steam;
mod taskbar;

#[cfg(windows)]
mod appbar;
#[cfg(windows)]
mod ipc_server;
#[cfg(windows)]
mod manager;
#[cfg(windows)]
mod monitors;
#[cfg(windows)]
mod win32;

#[cfg(not(windows))]
fn main() {
    eprintln!("coquille-win only runs on Windows.");
}

#[cfg(windows)]
fn main() {
    if let Err(err) = win_main::run() {
        eprintln!("coquille-win error: {err}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod win_main {
    use crate::appbar;
    use crate::ipc_server::{IpcServer, WM_IPC_COMMAND};
    use crate::keyboard::{KeyboardHook, WM_SUPER_TAP};
    use crate::manager::{CommandOutcome, Config, Manager};
    use crate::monitors::enable_per_monitor_dpi_v2;
    use crate::taskbar::{TaskbarGuard, restore_taskbar};
    use coquille_ipc::Event;
    use std::cell::RefCell;
    use std::fs::{self, OpenOptions};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};
    use tracing::{info, warn};
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::Console::SetConsoleCtrlHandler;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
        UnregisterHotKey, VK_ESCAPE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CHILDID_SELF, DispatchMessageW, EVENT_MAX, EVENT_MIN, GetMessageW, MSG, OBJID_WINDOW,
        PostQuitMessage, PostThreadMessageW, SetTimer, TranslateMessage, WINEVENT_OUTOFCONTEXT,
        WINEVENT_SKIPOWNPROCESS, WM_HOTKEY, WM_QUIT, WM_TIMER,
    };
    use windows::core::BOOL;

    const HOTKEY_EXIT_ID: i32 = 1;
    const EXIT_TIMER_ID: usize = 1;

    static UI_THREAD_ID: AtomicU32 = AtomicU32::new(0);

    thread_local! {
        static MANAGER: RefCell<Option<Manager>> = const { RefCell::new(None) };
    }

    pub fn run() -> Result<(), String> {
        let args = parse_args();
        init_logging();
        enable_per_monitor_dpi_v2();

        if args.restore_taskbar_only {
            restore_taskbar();
            return Ok(());
        }

        info!(
            dry_run = args.config.dry_run,
            appbars = args.config.with_appbars,
            super_hook = args.super_hook,
            hide_taskbar = args.hide_taskbar,
            restore_on_exit = args.config.restore_on_exit,
            exit_after_secs = ?args.exit_after.map(|d| d.as_secs()),
            "Starting coquille-win (Ctrl+Alt+Shift+Escape or Ctrl+C to exit)"
        );

        let _taskbar_guard = if args.hide_taskbar && !args.config.dry_run {
            Some(TaskbarGuard::hide())
        } else {
            None
        };

        let mgr = Manager::new(args.config)?;
        let initial_snapshot = mgr.snapshot();
        // SAFETY: `GetCurrentThreadId` has no preconditions.
        #[allow(unsafe_code)]
        let ui_thread_id = unsafe { GetCurrentThreadId() };
        UI_THREAD_ID.store(ui_thread_id, Ordering::Relaxed);

        // Install Ctrl+C / console-close handler so cleanup (taskbar restore,
        // hooks, AppBars) always runs when stopped from a terminal or supervisor.
        // SAFETY: Registers a static console control handler callback.
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
        }

        let ipc = coquille_ipc::default_endpoint().and_then(|pipe| {
            match IpcServer::start(pipe, initial_snapshot, ui_thread_id) {
                Ok(server) => Some(server),
                Err(err) => {
                    warn!(error = %err, "IPC server disabled");
                    None
                }
            }
        });
        MANAGER.with(|cell| *cell.borrow_mut() = Some(mgr));

        // Optional low-level keyboard hook: bare Super tap toggles the launcher.
        let _keyboard_hook = if args.super_hook {
            match KeyboardHook::install(ui_thread_id) {
                Ok(hook) => Some(hook),
                Err(err) => {
                    warn!(error = %err, "Could not install Super-tap keyboard hook");
                    None
                }
            }
        } else {
            None
        };

        // Register emergency exit hotkey: Ctrl+Alt+Shift+Escape.
        let mods = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0);
        // SAFETY: Registers a thread-owned hotkey with a unique ID.
        #[allow(unsafe_code)]
        let hotkey_ok =
            unsafe { RegisterHotKey(None, HOTKEY_EXIT_ID, mods, u32::from(VK_ESCAPE.0)) }.is_ok();
        if !hotkey_ok {
            warn!("Could not register Ctrl+Alt+Shift+Escape hotkey");
        }

        // Install out-of-context WinEvent hook (no DLL injection, safe across integrity levels).
        // SAFETY: Hook callback runs on this thread's message loop and accesses thread-local `MANAGER`.
        #[allow(unsafe_code)]
        let hook = unsafe {
            SetWinEventHook(
                EVENT_MIN,
                EVENT_MAX,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.0.is_null() {
            cleanup_manager();
            return Err("SetWinEventHook failed".to_owned());
        }

        let deadline = args.exit_after.map(|d| Instant::now() + d);
        if let Some(d) = args.exit_after {
            let ms = d.as_millis().min(u32::MAX as u128) as u32;
            // SAFETY: Thread timer with `None` HWND delivers `WM_TIMER` to `GetMessageW`.
            #[allow(unsafe_code)]
            unsafe {
                SetTimer(None, EXIT_TIMER_ID, ms.max(100), None);
            }
        }

        let mut msg = MSG::default();
        // SAFETY: Standard Win32 message pump on the thread owning hooks, timers, and AppBars.
        #[allow(unsafe_code)]
        // `GetMessageW` returns -1 on error, which `BOOL::as_bool()` treats as true.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            match msg.message {
                WM_HOTKEY if msg.wParam.0 as i32 == HOTKEY_EXIT_ID => {
                    info!("Emergency exit hotkey pressed");
                    // SAFETY: posts WM_QUIT to this thread's own queue.
                    unsafe { PostQuitMessage(0) };
                }
                WM_SUPER_TAP => {
                    let screen = MANAGER.with(|cell| {
                        cell.borrow()
                            .as_ref()
                            .and_then(Manager::pointer_screen_role)
                    });
                    info!(?screen, "Super tap -> toggling launcher");
                    if let Some(ipc) = ipc.as_ref() {
                        ipc.emit(Event::ToggleLauncher { screen });
                    }
                }
                WM_IPC_COMMAND => {
                    if let Some(ipc) = ipc.as_ref() {
                        let cmds = ipc.drain_commands();
                        let mut quit = false;
                        let mut emitted = Vec::new();
                        MANAGER.with(|cell| {
                            if let Some(mgr) = cell.borrow_mut().as_mut() {
                                for cmd in cmds {
                                    match mgr.handle_command(cmd) {
                                        CommandOutcome::Continue => {}
                                        CommandOutcome::Emit(ev) => emitted.push(ev),
                                        CommandOutcome::Quit => {
                                            quit = true;
                                            break;
                                        }
                                    }
                                }
                            }
                        });
                        for ev in emitted {
                            ipc.emit(ev);
                        }
                        if quit {
                            info!("Quit requested over IPC");
                            // SAFETY: posts WM_QUIT to this thread's own queue.
                            unsafe { PostQuitMessage(0) };
                        }
                    }
                }
                WM_TIMER if deadline.is_some_and(|t| Instant::now() >= t) => {
                    info!("--exit-after timer elapsed");
                    // SAFETY: posts WM_QUIT to this thread's own queue.
                    unsafe { PostQuitMessage(0) };
                }
                // SAFETY: `msg` was just filled by `GetMessageW` on this thread.
                _ => unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                },
            }

            let bar_events = appbar::take_events();
            if !bar_events.is_empty() {
                MANAGER.with(|cell| {
                    if let Some(mgr) = cell.borrow_mut().as_mut() {
                        mgr.handle_appbar_events(bar_events);
                    }
                });
            }

            if let Some(ipc) = ipc.as_ref() {
                MANAGER.with(|cell| {
                    if let Some(mgr) = cell.borrow().as_ref() {
                        ipc.publish(mgr.snapshot());
                    }
                });
            }
        }

        // SAFETY: Unhook the WinEvent hook and unregister the hotkey installed above.
        #[allow(unsafe_code)]
        unsafe {
            let _ = UnhookWinEvent(hook);
            if hotkey_ok {
                let _ = UnregisterHotKey(None, HOTKEY_EXIT_ID);
            }
        }
        cleanup_manager();
        // `_keyboard_hook` and `_taskbar_guard` drop here, restoring hooks & taskbar.
        Ok(())
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> BOOL {
        let tid = UI_THREAD_ID.load(Ordering::Relaxed);
        if tid != 0 {
            // SAFETY: Posting `WM_QUIT` wakes `GetMessageW` cleanly so all RAII guards run.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            BOOL(1)
        } else {
            BOOL(0)
        }
    }

    fn cleanup_manager() {
        let mgr = MANAGER.with(|cell| cell.borrow_mut().take());
        if let Some(mgr) = mgr {
            mgr.shutdown();
        }
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn win_event_proc(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _event_thread: u32,
        _event_time: u32,
    ) {
        if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || hwnd.0.is_null() {
            return;
        }
        MANAGER.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut()
                && let Some(mgr) = guard.as_mut()
            {
                mgr.handle_win_event(event, hwnd);
            }
        });
    }

    struct Args {
        config: Config,
        super_hook: bool,
        hide_taskbar: bool,
        restore_taskbar_only: bool,
        exit_after: Option<Duration>,
    }

    fn parse_args() -> Args {
        let mut dry_run = false;
        let mut with_appbars = true;
        let mut restore_on_exit = false;
        let mut super_hook = true;
        let mut hide_taskbar = false;
        let mut restore_taskbar_only = false;
        let mut exit_after = None;

        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--dry-run" => dry_run = true,
                "--no-appbars" => with_appbars = false,
                "--no-super-hook" => super_hook = false,
                "--hide-taskbar" => hide_taskbar = true,
                "--restore-taskbar" => restore_taskbar_only = true,
                "--restore-on-exit" => restore_on_exit = true,
                "--exit-after" => {
                    if let Some(secs) = it.next().and_then(|s| s.parse::<u64>().ok()) {
                        exit_after = Some(Duration::from_secs(secs));
                    }
                }
                _ => {}
            }
        }
        Args {
            config: Config {
                dry_run,
                with_appbars,
                restore_on_exit,
            },
            super_hook,
            hide_taskbar,
            restore_taskbar_only,
            exit_after,
        }
    }

    fn init_logging() {
        let filter = EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| EnvFilter::new("info,coquille_win=debug"));

        let log_path = coquille_config::paths::state_dir().map(|p| p.join("win.log"));

        if let Some(path) = log_path
            && let Some(parent) = path.parent()
            && fs::create_dir_all(parent).is_ok()
            && let Ok(file) = OpenOptions::new().create(true).append(true).open(&path)
        {
            let file_layer = tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(file);
            let stdout_layer = tracing_subscriber::fmt::layer();
            tracing_subscriber::registry()
                .with(filter)
                .with(stdout_layer)
                .with(file_layer)
                .init();
            return;
        }

        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
}
