//! Server-initiated Wayland drag-and-drop source for shell programs (`coquille-files`).
//!
//! Because `iced` / `winit` cannot currently call `wl_data_device.start_drag`
//! directly, `coquille-files` hands off an active file drag to the compositor
//! over the shell IPC socket (`Command::StartFileDrag`) as soon as the pointer
//! leaves its window. The compositor installs a native Smithay `DnDGrab` backed
//! by [`FileDragSource`], offering `text/uri-list`, `x-special/gnome-copied-files`
//! and `text/plain` to any Wayland application (browsers, Discord, editors,
//! terminals, other file managers).

use std::collections::HashMap;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

use coquille_model::{Scale, Size};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::input::dnd::{DnDGrab, DndAction, Source, SourceMetadata};
use smithay::input::pointer::{CursorIcon, CursorImageStatus, Focus};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{IsAlive, Logical, Point, SERIAL_COUNTER, Transform};
use tracing::{debug, warn};

use crate::render::scene::Cursor;
use crate::state::State;

const ACTION_COPY: u8 = 0;
const ACTION_MOVE: u8 = 1;
/// Maximum concurrent helper threads streaming DnD MIME payloads to clients.
const MAX_DND_SENDS: usize = 8;
static ACTIVE_DND_SENDS: AtomicUsize = AtomicUsize::new(0);

/// Visual feedback attached to the pointer during an active Wayland DnD grab.
pub enum DragVisual {
    /// Icon surface provided by an external Wayland client.
    Surface(WlSurface),
    /// Shell-painted glass pill for `coquille-files` drags, cached per scale.
    FileBadge {
        title: String,
        subtitle: String,
        is_dir: bool,
        cached: HashMap<Scale, (MemoryRenderBuffer, Size, (i32, i32))>,
    },
}

impl DragVisual {
    pub fn from_files(paths: &[PathBuf], copy: bool, is_dir: bool) -> Self {
        let count = paths.len();
        let title = if count == 1 {
            paths[0]
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("1 élément")
                .to_owned()
        } else {
            format!("{count} éléments")
        };
        let subtitle = if copy {
            "Copier dans la cible".to_owned()
        } else {
            "Déposer dans une application".to_owned()
        };
        let is_dir = count == 1 && is_dir;
        Self::FileBadge {
            title,
            subtitle,
            is_dir,
            cached: HashMap::new(),
        }
    }
}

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
        // Atomically claim a send slot so stalled target clients cannot spawn
        // unbounded helper threads.
        let claimed = loop {
            let current = ACTIVE_DND_SENDS.load(Ordering::Acquire);
            if current >= MAX_DND_SENDS {
                break false;
            }
            if ACTIVE_DND_SENDS
                .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break true;
            }
        };
        if !claimed {
            warn!(
                limit = MAX_DND_SENDS,
                "dropping file drag MIME request: too many active transfers"
            );
            return;
        }
        struct SendSlot;
        impl Drop for SendSlot {
            fn drop(&mut self) {
                ACTIVE_DND_SENDS.fetch_sub(1, Ordering::Release);
            }
        }
        let slot = SendSlot;
        // Write on a helper thread so a slow target client can never stall the
        // compositor's event loop.
        if let Err(error) = std::thread::Builder::new()
            .name("dnd-send".to_owned())
            .spawn(move || {
                let _slot = slot;
                let mut file = std::fs::File::from(fd);
                if let Err(error) = file.write_all(&bytes) {
                    debug!(%error, "file drag target closed pipe before reading all bytes");
                }
            })
        {
            warn!(%error, "cannot spawn file drag transfer thread");
        }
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
    pub fn start_file_drag(&mut self, paths: Vec<PathBuf>, copy: bool, is_dir: bool) {
        if self.is_locked() || paths.is_empty() {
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
        let visual = DragVisual::from_files(&paths, copy, is_dir);
        let source = FileDragSource::new(paths, copy);
        let grab =
            DnDGrab::new_pointer(&self.display_handle, start_data, source, self.seat.clone());
        let serial = SERIAL_COUNTER.next_serial();
        pointer.set_grab(self, grab, serial, Focus::Keep);
        // Set after `set_grab` so cancelling any prior grab does not wipe it.
        self.dnd_visual = Some(visual);

        let icon = if copy {
            CursorIcon::Copy
        } else {
            CursorIcon::Grabbing
        };
        self.set_cursor(CursorImageStatus::Named(icon));

        // Immediately notify whichever surface is already under the pointer.
        self.notify_pointer_position();
        self.queue_redraw();
    }

    /// Floating drag-and-drop badge or client icon following the pointer on a
    /// screen of `scale`, if a Wayland DnD grab is active.
    pub fn dnd_cursor(&mut self, scale: Scale) -> Option<Cursor> {
        const BADGE_OFFSET: (f64, f64) = (16.0, 20.0);
        const SURFACE_OFFSET: (i32, i32) = (14, 18);

        let pointer_loc = self.pointer_location();
        let visual = self.dnd_visual.as_mut()?;
        match visual {
            DragVisual::Surface(surface) => {
                if !surface.alive() {
                    self.dnd_visual = None;
                    return None;
                }
                let loc = pointer_loc.to_i32_round() + Point::<i32, Logical>::from(SURFACE_OFFSET);
                Some(Cursor::Surface {
                    surface: surface.clone(),
                    location: loc,
                })
            }
            DragVisual::FileBadge {
                title,
                subtitle,
                is_dir,
                cached,
            } => {
                let (buffer, size, pixels) = match cached.entry(scale) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        let (pixmap, size) = self.painter.drag_badge(
                            title,
                            subtitle,
                            *is_dir,
                            &self.theme,
                            scale,
                        )?;
                        let pixels = (pixmap.width() as i32, pixmap.height() as i32);
                        let buffer = MemoryRenderBuffer::from_slice(
                            pixmap.data(),
                            Fourcc::Abgr8888,
                            pixels,
                            1,
                            Transform::Normal,
                            None,
                        );
                        entry.insert((buffer, size, pixels))
                    }
                };
                Some(Cursor::Image {
                    buffer: buffer.clone(),
                    location: pointer_loc + Point::<f64, Logical>::from(BADGE_OFFSET),
                    pixels: (*pixels).into(),
                    size: (size.w, size.h).into(),
                })
            }
        }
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

    #[test]
    fn drag_visual_summarizes_single_and_multiple_files() {
        let single = DragVisual::from_files(&[PathBuf::from("/tmp/rapport.pdf")], false, false);
        match single {
            DragVisual::FileBadge {
                title, subtitle, ..
            } => {
                assert_eq!(title, "rapport.pdf");
                assert_eq!(subtitle, "Déposer dans une application");
            }
            DragVisual::Surface(_) => panic!("expected file badge"),
        }

        let multi = DragVisual::from_files(
            &[PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b.png")],
            true,
            true,
        );
        match multi {
            DragVisual::FileBadge {
                title,
                subtitle,
                is_dir,
                ..
            } => {
                assert_eq!(title, "2 éléments");
                assert_eq!(subtitle, "Copier dans la cible");
                assert!(!is_dir);
            }
            DragVisual::Surface(_) => panic!("expected file badge"),
        }
    }

    #[test]
    fn drag_badge_paints_visible_pixmap_at_any_scale() {
        let mut painter = crate::decoration::paint::Painter::new();
        let theme = crate::theme::Theme::new(crate::theme::ThemeKind::Dark);
        let (pixmap_1x, size_1x) = painter
            .drag_badge(
                "document-très-long-pour-tester-la-troncature.pdf",
                "Déposer dans une application",
                false,
                &theme,
                Scale::ONE,
            )
            .unwrap();
        let (pixmap_2x, size_2x) = painter
            .drag_badge(
                "document-très-long-pour-tester-la-troncature.pdf",
                "Déposer dans une application",
                true,
                &theme,
                Scale::new(2.0),
            )
            .unwrap();

        assert_eq!(size_1x, size_2x);
        assert!(size_1x.w >= 140 && size_1x.w <= 280);
        assert_eq!(size_1x.h, 44);
        assert_eq!(pixmap_2x.width(), pixmap_1x.width() * 2);
        assert_eq!(pixmap_2x.height(), pixmap_1x.height() * 2);
        // Center pixel should be opaque enough to be visible.
        let cx = pixmap_1x.width() / 2;
        let cy = pixmap_1x.height() / 2;
        assert!(pixmap_1x.pixel(cx, cy).unwrap().alpha() > 150);
    }
}
