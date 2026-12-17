//! Lightweight Linux `inotify` directory watcher built on `libc` and
//! `tokio::io::unix::AsyncFd` (zero extra crate dependencies, zero polling).

use std::collections::HashSet;
use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use iced::Subscription;
use iced::futures::{SinkExt, Stream};
use tokio::io::unix::AsyncFd;
use tracing::debug;

const WATCH_MASK: u32 = libc::IN_CREATE
    | libc::IN_DELETE
    | libc::IN_MOVED_FROM
    | libc::IN_MOVED_TO
    | libc::IN_CLOSE_WRITE
    | libc::IN_ATTRIB
    | libc::IN_DELETE_SELF
    | libc::IN_MOVE_SELF;

/// Subscribes to debounced filesystem change notifications for `paths`.
///
/// Missing paths are skipped at registration time (re-attempted whenever another
/// watched directory changes). Dropping the subscription closes the `inotify` fd
/// cleanly without spawning any background thread.
pub fn subscription(paths: Vec<PathBuf>, debounce: Duration) -> Subscription<()> {
    if paths.is_empty() {
        return Subscription::none();
    }
    Subscription::run_with((paths, debounce), |(paths, debounce)| {
        stream(paths.clone(), *debounce)
    })
}

/// Async stream emitting `()` once per debounced burst of changes across `paths`.
pub fn stream(paths: Vec<PathBuf>, debounce: Duration) -> impl Stream<Item = ()> {
    iced::stream::channel(4, async move |mut output| {
        let Some(fd) = init_inotify() else {
            return;
        };
        let mut watched: HashSet<PathBuf> = HashSet::new();
        register_missing(fd.as_raw_fd(), &paths, &mut watched);
        if watched.is_empty() {
            // None of the target directories exist yet: stay quiet until the
            // subscription identity changes.
            std::future::pending::<()>().await;
            return;
        }
        let Ok(async_fd) = AsyncFd::new(fd) else {
            return;
        };
        loop {
            let Ok(mut guard) = async_fd.readable().await else {
                break;
            };
            let ignored = drain_events(async_fd.as_raw_fd());
            guard.clear_ready();
            if !debounce.is_zero() {
                tokio::time::sleep(debounce).await;
                let _ = drain_events(async_fd.as_raw_fd());
            }
            if ignored {
                watched.clear();
                register_missing(async_fd.as_raw_fd(), &paths, &mut watched);
            }
            if output.send(()).await.is_err() {
                break;
            }
        }
    })
}

fn init_inotify() -> Option<OwnedFd> {
    // SAFETY: `inotify_init1` only takes flag constants and returns a fresh fd or -1.
    #[allow(unsafe_code)]
    let raw = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if raw < 0 {
        debug!(error = %std::io::Error::last_os_error(), "inotify_init1 failed");
        return None;
    }
    // SAFETY: `raw` is a newly created valid fd owned exclusively by this `OwnedFd`.
    #[allow(unsafe_code)]
    Some(unsafe { OwnedFd::from_raw_fd(raw) })
}

fn add_watch(fd: i32, path: &Path) -> bool {
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `fd` is an open inotify descriptor and `c_path` is NUL-terminated.
    #[allow(unsafe_code)]
    let wd = unsafe { libc::inotify_add_watch(fd, c_path.as_ptr(), WATCH_MASK) };
    wd >= 0
}

fn register_missing(fd: i32, paths: &[PathBuf], watched: &mut HashSet<PathBuf>) {
    for path in paths {
        if !watched.contains(path) && add_watch(fd, path) {
            watched.insert(path.clone());
        }
    }
}

/// Drains all queued `inotify_event` structs; returns `true` if any watch was
/// removed by the kernel (`IN_IGNORED` or `IN_DELETE_SELF` / `IN_MOVE_SELF`).
fn drain_events(fd: i32) -> bool {
    let mut buf = [0u8; 4096];
    let mut saw_ignored = false;
    let header_size = std::mem::size_of::<libc::inotify_event>();
    loop {
        // SAFETY: `fd` is an open non-blocking inotify fd and `buf` is writable for `buf.len()`.
        #[allow(unsafe_code)]
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            break;
        }
        let len = n as usize;
        let mut offset = 0;
        while offset + header_size <= len {
            // SAFETY: `header_size` bytes remain starting at `offset`; `read_unaligned` handles alignment.
            #[allow(unsafe_code)]
            let ev = unsafe {
                buf.as_ptr()
                    .add(offset)
                    .cast::<libc::inotify_event>()
                    .read_unaligned()
            };
            if (ev.mask & (libc::IN_IGNORED | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF)) != 0 {
                saw_ignored = true;
            }
            let step = header_size.saturating_add(ev.len as usize);
            if step == 0 {
                break;
            }
            offset += step;
        }
    }
    saw_ignored
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::StreamExt;

    #[tokio::test]
    async fn watcher_emits_on_file_creation() {
        let dir = std::env::temp_dir().join(format!("coquille-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let dir_clone = dir.clone();
        let waiter = tokio::spawn(async move {
            let mut events = std::pin::pin!(stream(vec![dir_clone], Duration::from_millis(20)));
            events.next().await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        std::fs::write(dir.join("hello"), b"x").unwrap();

        let got = tokio::time::timeout(Duration::from_secs(1), waiter).await;
        assert_eq!(got.unwrap().unwrap(), Some(()));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
