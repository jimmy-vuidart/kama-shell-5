//! Windows 11 window manager proof-of-concept for coquille (§5.2).
//!
//! Runs a Win32 message loop with out-of-context `SetWinEventHook` hooks,
//! registers one mock AppBar per monitor, and feeds every window event into
//! `coquille_model::Desk`. Press `Ctrl+Alt+Shift+Escape` to exit cleanly.

mod steam;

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
    use crate::manager::{Config, Manager};
    use crate::monitors::enable_per_monitor_dpi_v2;
    use std::cell::RefCell;
    use std::fs::{self, OpenOptions};
    use std::time::{Duration, Instant};
    use tracing::{info, warn};
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
        UnregisterHotKey, VK_ESCAPE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CHILDID_SELF, DispatchMessageW, EVENT_MAX, EVENT_MIN, GetMessageW, MSG, OBJID_WINDOW,
        PostQuitMessage, SetTimer, TranslateMessage, WINEVENT_OUTOFCONTEXT,
        WINEVENT_SKIPOWNPROCESS, WM_HOTKEY, WM_TIMER,
    };

    const HOTKEY_EXIT_ID: i32 = 1;
    const EXIT_TIMER_ID: usize = 1;

    thread_local! {
        static MANAGER: RefCell<Option<Manager>> = const { RefCell::new(None) };
    }

    pub fn run() -> Result<(), String> {
        let args = parse_args();
        init_logging();
        enable_per_monitor_dpi_v2();

        info!(
            dry_run = args.config.dry_run,
            appbars = args.config.with_appbars,
            restore_on_exit = args.config.restore_on_exit,
            exit_after_secs = ?args.exit_after.map(|d| d.as_secs()),
            "Starting coquille-win PoC (Ctrl+Alt+Shift+Escape to exit)"
        );

        let mgr = Manager::new(args.config)?;
        let initial_snapshot = mgr.snapshot();
        // SAFETY: `GetCurrentThreadId` has no preconditions.
        #[allow(unsafe_code)]
        let ui_thread_id = unsafe { GetCurrentThreadId() };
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
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            match msg.message {
                WM_HOTKEY if msg.wParam.0 as i32 == HOTKEY_EXIT_ID => {
                    info!("Emergency exit hotkey pressed");
                    unsafe { PostQuitMessage(0) };
                }
                WM_IPC_COMMAND => {
                    if let Some(ipc) = ipc.as_ref() {
                        let cmds = ipc.drain_commands();
                        let mut quit = false;
                        MANAGER.with(|cell| {
                            if let Some(mgr) = cell.borrow_mut().as_mut() {
                                for cmd in cmds {
                                    if mgr.handle_command(cmd) {
                                        quit = true;
                                        break;
                                    }
                                }
                            }
                        });
                        if quit {
                            info!("Quit requested over IPC");
                            unsafe { PostQuitMessage(0) };
                        }
                    }
                }
                WM_TIMER if deadline.is_some_and(|t| Instant::now() >= t) => {
                    info!("--exit-after timer elapsed");
                    unsafe { PostQuitMessage(0) };
                }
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
        Ok(())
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
        exit_after: Option<Duration>,
    }

    fn parse_args() -> Args {
        let mut dry_run = false;
        let mut with_appbars = true;
        let mut restore_on_exit = false;
        let mut exit_after = None;

        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--dry-run" => dry_run = true,
                "--no-appbars" => with_appbars = false,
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
