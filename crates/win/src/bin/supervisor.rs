//! Supervisor for the Windows 11 coquille session (§4.5).
//!
//! Launches `coquille-win.exe --no-appbars` and `coquille-dock.exe` together,
//! restarts either child on unexpected crash (up to a bounded crash-loop
//! budget), optionally hides the Windows taskbar while running, and always
//! restores the taskbar on clean exit, `Ctrl+C`, or repeated failure.
//!
//! Run `coquille-win-supervisor.exe --restore` at any time to restore the
//! Windows taskbar immediately.

#[path = "../taskbar.rs"]
mod taskbar;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Rolling crash-loop budget: allows at most `max_restarts` within `window`.
// Pure logic, tested everywhere; only the Windows build uses it.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug)]
struct CrashWindow {
    window: Duration,
    max_restarts: usize,
    events: VecDeque<Instant>,
}

// Pure logic, tested everywhere; only the Windows build uses it.
#[cfg_attr(not(windows), allow(dead_code))]
impl CrashWindow {
    fn new(window: Duration, max_restarts: usize) -> Self {
        Self {
            window,
            max_restarts,
            events: VecDeque::new(),
        }
    }

    /// Records a crash at `now`. Returns `true` if a restart is still allowed,
    /// `false` if the crash budget has been exceeded.
    fn record(&mut self, now: Instant) -> bool {
        while let Some(&oldest) = self.events.front() {
            if now.saturating_duration_since(oldest) > self.window {
                self.events.pop_front();
            } else {
                break;
            }
        }
        if self.events.len() >= self.max_restarts {
            return false;
        }
        self.events.push_back(now);
        true
    }
}

#[cfg(not(windows))]
fn main() {
    let _ = CrashWindow::new(Duration::from_secs(60), 3);
    eprintln!("coquille-win-supervisor only runs on Windows.");
}

#[cfg(windows)]
fn main() {
    if let Err(err) = win_supervisor::run() {
        eprintln!("coquille-win-supervisor error: {err}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod win_supervisor {
    use super::CrashWindow;
    use crate::taskbar::{TaskbarGuard, restore_if_dirty, restore_taskbar};
    use std::fs::{self, OpenOptions};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};
    use tracing::{error, info, warn};
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use windows::Win32::System::Console::SetConsoleCtrlHandler;
    use windows::core::BOOL;

    static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

    const POLL_INTERVAL: Duration = Duration::from_millis(200);
    const PIPE_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
    const RESTART_BACKOFF: Duration = Duration::from_millis(500);

    struct Args {
        hide_taskbar: bool,
        no_super_hook: bool,
        restore_only: bool,
    }

    fn parse_args() -> Args {
        let mut hide_taskbar = false;
        let mut no_super_hook = false;
        let mut restore_only = false;

        for arg in std::env::args().skip(1) {
            match arg.as_str() {
                "--hide-taskbar" => hide_taskbar = true,
                "--no-super-hook" => no_super_hook = true,
                "--restore" => restore_only = true,
                _ => {}
            }
        }
        Args {
            hide_taskbar,
            no_super_hook,
            restore_only,
        }
    }

    pub fn run() -> Result<(), String> {
        let args = parse_args();
        init_logging();

        if args.restore_only {
            restore_taskbar();
            return Ok(());
        }

        // Recover any dirty taskbar state left by a hard-killed previous run.
        if !args.hide_taskbar {
            restore_if_dirty();
        }

        let bin_dir = std::env::current_exe()
            .map_err(|e| format!("current_exe: {e}"))?
            .parent()
            .ok_or_else(|| "supervisor binary has no parent directory".to_owned())?
            .to_path_buf();

        let win_exe = bin_dir.join("coquille-win.exe");
        let dock_exe = bin_dir.join("coquille-dock.exe");
        if !win_exe.is_file() {
            return Err(format!("missing {}", win_exe.display()));
        }
        if !dock_exe.is_file() {
            return Err(format!("missing {}", dock_exe.display()));
        }

        // SAFETY: Registers a static console Ctrl+C / close handler.
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true);
        }

        info!(
            hide_taskbar = args.hide_taskbar,
            super_hook = !args.no_super_hook,
            dir = %bin_dir.display(),
            "Starting coquille-win-supervisor (Ctrl+C or Ctrl+Alt+Shift+Escape to exit)"
        );

        let _taskbar_guard = args.hide_taskbar.then(TaskbarGuard::hide);

        let mut win_child = spawn_win(&win_exe, args.no_super_hook)?;
        wait_for_ipc_pipe(PIPE_WAIT_TIMEOUT);
        let mut dock_child = spawn_dock(&dock_exe)?;

        let mut win_crashes = CrashWindow::new(Duration::from_secs(60), 3);
        let mut dock_crashes = CrashWindow::new(Duration::from_secs(60), 5);

        let exit_result = loop {
            if STOP_REQUESTED.load(Ordering::Relaxed) {
                info!("Stop requested; shutting down coquille session");
                break Ok(());
            }

            // Check coquille-win status.
            match win_child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() {
                        info!("coquille-win exited cleanly; ending session");
                        break Ok(());
                    }
                    warn!(?status, "coquille-win exited unexpectedly");
                    if !win_crashes.record(Instant::now()) {
                        error!("coquille-win crash limit reached; restoring desktop");
                        break Err("coquille-win crashed repeatedly".to_owned());
                    }
                    thread::sleep(RESTART_BACKOFF);
                    win_child = spawn_win(&win_exe, args.no_super_hook)?;
                    wait_for_ipc_pipe(PIPE_WAIT_TIMEOUT);
                }
                Ok(None) => {}
                Err(err) => {
                    warn!(error = %err, "Failed to poll coquille-win");
                }
            }

            // Check coquille-dock status.
            match dock_child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() && STOP_REQUESTED.load(Ordering::Relaxed) {
                        break Ok(());
                    }
                    warn!(?status, "coquille-dock exited; restarting");
                    if !dock_crashes.record(Instant::now()) {
                        error!("coquille-dock crash limit reached; restoring desktop");
                        break Err("coquille-dock crashed repeatedly".to_owned());
                    }
                    thread::sleep(RESTART_BACKOFF);
                    dock_child = spawn_dock(&dock_exe)?;
                }
                Ok(None) => {}
                Err(err) => {
                    warn!(error = %err, "Failed to poll coquille-dock");
                }
            }

            thread::sleep(POLL_INTERVAL);
        };

        terminate_child("coquille-dock", &mut dock_child);
        terminate_child("coquille-win", &mut win_child);
        // `_taskbar_guard` drops here and restores the Windows taskbar if hidden.
        exit_result
    }

    fn spawn_win(exe: &Path, no_super_hook: bool) -> Result<Child, String> {
        let mut cmd = Command::new(exe);
        cmd.arg("--no-appbars");
        if no_super_hook {
            cmd.arg("--no-super-hook");
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", exe.display()))?;
        info!(pid = child.id(), "Launched coquille-win");
        Ok(child)
    }

    fn spawn_dock(exe: &Path) -> Result<Child, String> {
        let child = Command::new(exe)
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", exe.display()))?;
        info!(pid = child.id(), "Launched coquille-dock");
        Ok(child)
    }

    fn wait_for_ipc_pipe(timeout: Duration) {
        let Some(pipe) = coquille_ipc::default_endpoint() else {
            thread::sleep(Duration::from_millis(300));
            return;
        };
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline && !STOP_REQUESTED.load(Ordering::Relaxed) {
            if Path::new(&pipe).exists() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn terminate_child(name: &str, child: &mut Child) {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        // Give the child a short moment if it already received Ctrl+C from the
        // shared console group before force-killing it.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                info!(child = name, "Child exited cleanly");
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        warn!(child = name, pid = child.id(), "Terminating child process");
        let _ = child.kill();
        let _ = child.wait();
    }

    #[allow(unsafe_code)]
    unsafe extern "system" fn ctrl_handler(_ctrl_type: u32) -> BOOL {
        STOP_REQUESTED.store(true, Ordering::Relaxed);
        BOOL(1)
    }

    fn init_logging() {
        let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
        let log_path: Option<PathBuf> =
            coquille_config::paths::state_dir().map(|p| p.join("supervisor.log"));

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

#[cfg(test)]
mod tests {
    use super::CrashWindow;
    use std::time::{Duration, Instant};

    #[test]
    fn crash_window_blocks_after_limit_and_recovers_after_window() {
        let mut cw = CrashWindow::new(Duration::from_secs(60), 2);
        let t0 = Instant::now();

        assert!(cw.record(t0));
        assert!(cw.record(t0 + Duration::from_secs(10)));
        assert!(!cw.record(t0 + Duration::from_secs(20)));
        // Once t0 ages out of the 60s window, restarts are allowed again.
        assert!(cw.record(t0 + Duration::from_secs(61)));
    }
}
