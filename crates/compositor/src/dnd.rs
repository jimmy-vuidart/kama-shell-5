//! Server-initiated Wayland drag-and-drop source for shell programs (`coquille-files`).
//!
//! Because `iced` / `winit` cannot currently call `wl_data_device.start_drag`
//! directly, `coquille-files` hands off an active file drag to the compositor
//! over the shell IPC socket (`Command::StartFileDrag`) as soon as the pointer
//! leaves its window. The compositor installs a native Smithay `DnDGrab` backed
//! by [`FileDragSource`], offering `text/uri-list`, `x-special/gnome-copied-files`
//! and `text/plain` to any Wayland application (browsers, Discord, editors,
//! terminals, other file managers).

use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use smithay::input::dnd::{DnDGrab, DndAction, Source, SourceMetadata};
use smithay::input::pointer::{CursorIcon, CursorImageStatus, Focus};
use smithay::utils::{IsAlive, SERIAL_COUNTER};
use tracing::{debug, warn};

use crate::state::State;

const ACTION_COPY: u8 = 0;
const ACTION_MOVE: u8 = 1;

/// Compositor-owned drag-and-drop source carrying local file paths.
pub struct FileDragSource {
    paths: Vec<PathBuf>,
    force_copy: bool,
    chosen_action: AtomicU8,
    alive: AtomicBool,
}

impl FileDragSource {
    pub fn new(paths: Vec<PathBuf>, force_copy: bool) -> Self {
        let initial = if force_copy { ACTION_COPY } else { ACTION_MOVE };
        Self {
            paths,
            force_copy,
            chosen_action: AtomicU8::new(initial),
            alive: AtomicBool::new(true),
        }
    }

    fn payload(&self, mime_type: &str) -> Option<Vec<u8>> {
        match mime_type {
            "text/uri-list" => Some(format_uri_list(&self.paths).into_bytes()),
            "x-special/gnome-copied-files" => {
                let is_cut =
                    !self.force_copy && self.chosen_action.load(Ordering::Relaxed) == ACTION_MOVE;
                Some(format_gnome_copied_files(&self.paths, is_cut).into_bytes())
            }
            "text/plain;charset=utf-8" | "text/plain" | "UTF8_STRING" => {
                let joined = self
                    .paths
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\n");
                Some(joined.into_bytes())
            }
            _ => None,
        }
    }
}

impl IsAlive for FileDragSource {
    fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }
}

impl Source for FileDragSource {
    fn metadata(&self) -> Option<SourceMetadata> {
        let mut meta = SourceMetadata {
            mime_types: vec![
                "text/uri-list".to_owned(),
                "x-special/gnome-copied-files".to_owned(),
                "text/plain;charset=utf-8".to_owned(),
                "text/plain".to_owned(),
            ],
            ..Default::default()
        };
        meta.dnd_actions.push(DndAction::Copy);
        if !self.force_copy {
            meta.dnd_actions.push(DndAction::Move);
        }
        Some(meta)
    }

    fn choose_action(&self, action: DndAction) {
        let code = match action {
            DndAction::Move => ACTION_MOVE,
            _ => ACTION_COPY,
        };
        self.chosen_action.store(code, Ordering::Relaxed);
    }

    fn send(&self, mime_type: &str, fd: OwnedFd) {
        let Some(bytes) = self.payload(mime_type) else {
            debug!(
                mime_type,
                "unsupported MIME requested from file drag source"
            );
            return;
        };
        // Write on a helper thread so a slow target client can never stall the
        // compositor's event loop.
        std::thread::spawn(move || {
            let mut file = std::fs::File::from(fd);
            if let Err(error) = file.write_all(&bytes) {
                debug!(%error, "file drag target closed pipe before reading all bytes");
            }
        });
    }

    fn drop_performed(&self) {
        debug!(count = self.paths.len(), "file drag drop performed");
    }

    fn cancel(&self) {
        self.alive.store(false, Ordering::Relaxed);
        debug!("file drag cancelled");
    }

    fn finished(&self) {
        self.alive.store(false, Ordering::Relaxed);
        debug!("file drag finished");
    }
}

impl State {
    /// Hands an ongoing pointer press off to a native Wayland `DnDGrab`
    /// offering `paths` to any Wayland window the user drops them on.
    pub fn start_file_drag(&mut self, paths: Vec<PathBuf>, copy: bool) {
        if paths.is_empty() {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let Some(start_data) = pointer.grab_start_data() else {
            warn!("StartFileDrag ignored: no active pointer button grab");
            return;
        };

        debug!(
            count = paths.len(),
            copy, "starting inter-app Wayland file drag"
        );
        let source = FileDragSource::new(paths, copy);
        let grab =
            DnDGrab::new_pointer(&self.display_handle, start_data, source, self.seat.clone());
        let serial = SERIAL_COUNTER.next_serial();
        pointer.set_grab(self, grab, serial, Focus::Keep);

        let icon = if copy {
            CursorIcon::Copy
        } else {
            CursorIcon::Grabbing
        };
        self.set_cursor(CursorImageStatus::Named(icon));

        // Immediately notify whichever surface is already under the pointer.
        self.notify_pointer_position();
    }
}

/// Encodes a local path as a `file://` URI (percent-encoding special bytes per RFC 3986).
pub fn encode_file_uri(path: &Path) -> String {
    let raw = path.as_os_str().as_encoded_bytes();
    let mut out = String::with_capacity(raw.len() + 16);
    out.push_str("file://");
    for &b in raw {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(char::from(b));
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn format_uri_list(paths: &[PathBuf]) -> String {
    let mut out = String::new();
    for path in paths {
        out.push_str(&encode_file_uri(path));
        out.push_str("\r\n");
    }
    out
}

fn format_gnome_copied_files(paths: &[PathBuf], is_cut: bool) -> String {
    let mut out = String::from(if is_cut { "cut" } else { "copy" });
    for path in paths {
        out.push('\n');
        out.push_str(&encode_file_uri(path));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_uris_with_spaces_and_accents() {
        let p = Path::new("/home/jimmy/Téléchargements/ma photo #1.png");
        let uri = encode_file_uri(p);
        assert_eq!(
            uri,
            "file:///home/jimmy/T%C3%A9l%C3%A9chargements/ma%20photo%20%231.png"
        );
    }

    #[test]
    fn source_offers_uri_list_gnome_and_plain_text() {
        let src = FileDragSource::new(vec![PathBuf::from("/tmp/a b.txt")], false);
        let meta = src.metadata().unwrap();
        assert!(meta.mime_types.contains(&"text/uri-list".to_owned()));
        assert!(
            meta.mime_types
                .contains(&"x-special/gnome-copied-files".to_owned())
        );
        assert_eq!(
            String::from_utf8(src.payload("text/uri-list").unwrap()).unwrap(),
            "file:///tmp/a%20b.txt\r\n"
        );
        src.choose_action(DndAction::Copy);
        assert_eq!(
            String::from_utf8(src.payload("x-special/gnome-copied-files").unwrap()).unwrap(),
            "copy\nfile:///tmp/a%20b.txt"
        );
        assert_eq!(
            String::from_utf8(src.payload("text/plain;charset=utf-8").unwrap()).unwrap(),
            "/tmp/a b.txt"
        );
    }
}
