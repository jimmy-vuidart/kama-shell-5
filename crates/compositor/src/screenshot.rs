//! Taking screenshots of a screen or an interactive region.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Context;
use coquille_model::{OutputId, Rect, Scale};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::utils::Transform;
use tracing::{info, warn};

use crate::render::capture::{CaptureMode, CaptureTarget};
use crate::state::State;

/// Finds or creates the folder where screenshots are stored.
fn screenshots_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_PICTURES_DIR") {
        let path = PathBuf::from(dir).join("Captures d’écran");
        if std::fs::create_dir_all(&path).is_ok() {
            return path;
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        let primary = home.join("Images").join("Captures d’écran");
        if primary.exists() || std::fs::create_dir_all(&primary).is_ok() {
            return primary;
        }
        let fallback = home.join("Pictures").join("Screenshots");
        if fallback.exists() || std::fs::create_dir_all(&fallback).is_ok() {
            return fallback;
        }
        return home;
    }
    PathBuf::from("/tmp")
}

/// Generates a unique timestamped file path for the screenshot.
fn screenshot_path() -> PathBuf {
    let dir = screenshots_dir();
    let base = chrono::Local::now()
        .format("Capture d’écran du %Y-%m-%d %H-%M-%S")
        .to_string();
    let mut candidate = dir.join(format!("{base}.png"));
    let mut counter = 1;
    while candidate.exists() {
        candidate = dir.join(format!("{base}_{counter}.png"));
        counter += 1;
    }
    candidate
}

const MAX_SCREENSHOT_WORKERS: usize = 4;
static ACTIVE_WORKERS: AtomicUsize = AtomicUsize::new(0);

struct WorkerSlot;

impl WorkerSlot {
    fn acquire() -> Option<Self> {
        let mut current = ACTIVE_WORKERS.load(Ordering::Relaxed);
        loop {
            if current >= MAX_SCREENSHOT_WORKERS {
                return None;
            }
            match ACTIVE_WORKERS.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self),
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        ACTIVE_WORKERS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn write_png_and_copy(
    path: &std::path::Path,
    socket_name: &std::ffi::OsStr,
    pixmap: &tiny_skia::Pixmap,
) {
    if let Err(error) = pixmap.save_png(path) {
        warn!(%error, path = %path.display(), "cannot save the screenshot image");
        return;
    }
    info!(path = %path.display(), "screenshot saved");
    match std::fs::File::open(path) {
        Ok(file) => {
            let mut cmd = std::process::Command::new("wl-copy");
            cmd.arg("--type")
                .arg("image/png")
                .env("WAYLAND_DISPLAY", socket_name)
                .stdin(file);
            match cmd.spawn() {
                Ok(mut child) => {
                    info!(pid = child.id(), "wl-copy started for screenshot");
                    let _ = child.wait();
                }
                Err(error) => warn!(%error, "cannot start wl-copy"),
            }
        }
        Err(error) => {
            warn!(%error, path = %path.display(), "cannot open screenshot file for copying");
        }
    }
}

fn spawn_save_and_copy(state: &State, pixmap: tiny_skia::Pixmap) -> anyhow::Result<PathBuf> {
    let slot = WorkerSlot::acquire()
        .context("too many screenshots encoding in parallel; try again in a moment")?;
    let path = screenshot_path();
    let out_path = path.clone();
    let socket_name = state.socket_name.clone();
    std::thread::Builder::new()
        .name("coquille-shot".to_owned())
        .spawn(move || {
            let _slot = slot;
            write_png_and_copy(&out_path, &socket_name, &pixmap);
        })
        .context("cannot spawn screenshot encoder thread")?;
    Ok(path)
}

/// Renders a screen offscreen into a pixmap, excluding the launcher and cursor.
pub fn capture_output(state: &mut State, output_id: OutputId) -> anyhow::Result<tiny_skia::Pixmap> {
    CaptureTarget::default().capture(state, output_id, CaptureMode::Screenshot)
}

/// Captures the specified screen (or the one under the pointer) and saves it.
pub fn capture_screen(state: &mut State, output_id: Option<OutputId>) -> anyhow::Result<PathBuf> {
    let screen_id = output_id
        .or_else(|| state.pointer_screen().map(|screen| screen.id))
        .or_else(|| state.outputs.first().map(|s| s.id))
        .context("no screen to capture")?;
    let pixmap = capture_output(state, screen_id)?;
    spawn_save_and_copy(state, pixmap)
}

/// Pre-captured screen buffer for interactive region selection.
pub struct ScreenFreeze {
    /// Logical; the pixmap has as many pixels as the screen.
    pub rect: Rect,
    pub scale: Scale,
    pub pixmap: tiny_skia::Pixmap,
    pub buffer: MemoryRenderBuffer,
}

pub struct ScreenshotFreeze {
    pub screens: Vec<ScreenFreeze>,
}

impl ScreenshotFreeze {
    pub fn buffers(&self) -> Vec<(MemoryRenderBuffer, Rect)> {
        self.screens
            .iter()
            .map(|s| (s.buffer.clone(), s.rect))
            .collect()
    }
}

/// Pre-captures all screens into offscreen pixmaps and textures.
pub fn freeze_screens(state: &mut State) -> ScreenshotFreeze {
    let screen_ids: Vec<_> = state
        .shell
        .screens
        .iter()
        .map(|s| (s.id, s.rect, s.scale))
        .collect();
    let mut screens = Vec::new();
    for (id, rect, scale) in screen_ids {
        match capture_output(state, id) {
            Ok(pixmap) => {
                let buffer = MemoryRenderBuffer::from_slice(
                    pixmap.data(),
                    Fourcc::Abgr8888,
                    (pixmap.width() as i32, pixmap.height() as i32),
                    1,
                    Transform::Normal,
                    None,
                );
                screens.push(ScreenFreeze {
                    rect,
                    scale,
                    pixmap,
                    buffer,
                });
            }
            Err(error) => {
                warn!(%error, ?id, "cannot pre-capture screen for region screenshot");
            }
        }
    }
    ScreenshotFreeze { screens }
}

/// Crops a global region from the pre-captured screen freeze and saves it
/// asynchronously (PNG encoding and `wl-copy` run off the compositor thread).
pub fn save_frozen_region(
    state: &State,
    freeze: Option<ScreenshotFreeze>,
    global_rect: Rect,
) -> anyhow::Result<PathBuf> {
    let Some(freeze) = freeze else {
        anyhow::bail!("no pre-captured screen freeze available");
    };
    if global_rect.w <= 0 || global_rect.h <= 0 {
        anyhow::bail!("selection region is empty");
    }
    let intersects = freeze.screens.iter().any(|screen| {
        screen
            .rect
            .intersection(global_rect)
            .is_some_and(|i| i.w > 0 && i.h > 0)
    });
    if !intersects {
        anyhow::bail!("selection region did not intersect any screen");
    }
    let slot = WorkerSlot::acquire()
        .context("too many screenshots encoding in parallel; try again in a moment")?;
    let path = screenshot_path();
    let out_path = path.clone();
    let socket_name = state.socket_name.clone();
    std::thread::Builder::new()
        .name("coquille-shot".to_owned())
        .spawn(move || {
            let _slot = slot;
            let cropped = match crop_freeze(&freeze, global_rect) {
                Ok(pixmap) => pixmap,
                Err(error) => {
                    warn!(%error, "cannot crop region screenshot");
                    return;
                }
            };
            drop(freeze);
            write_png_and_copy(&out_path, &socket_name, &cropped);
        })
        .context("cannot spawn screenshot encoder thread")?;
    Ok(path)
}

fn crop_freeze(freeze: &ScreenshotFreeze, global_rect: Rect) -> anyhow::Result<tiny_skia::Pixmap> {
    // The image has the pixels of the most detailed screen it covers.
    let scale = freeze
        .screens
        .iter()
        .filter(|screen| screen.rect.intersection(global_rect).is_some())
        .map(|screen| screen.scale)
        .max()
        .unwrap_or(Scale::ONE);
    let pixels = |length: i32| (f64::from(length) * scale.get()).round() as u32;
    let (w, h) = (pixels(global_rect.w), pixels(global_rect.h));
    let mut cropped = tiny_skia::Pixmap::new(w, h).context("cannot allocate cropped pixmap")?;
    cropped.fill(tiny_skia::Color::BLACK);

    let mut copied_any = false;
    for screen in &freeze.screens {
        if let Some(inter) = screen.rect.intersection(global_rect)
            && inter.w > 0
            && inter.h > 0
        {
            // A screen of another scale is copied pixel for pixel, not
            // resized: only a selection over two screens can have one.
            let own = |length: i32| (f64::from(length) * screen.scale.get()).round() as u32;
            let src_x = own(inter.x - screen.rect.x);
            let src_y = own(inter.y - screen.rect.y);
            let dst_x = pixels(inter.x - global_rect.x);
            let dst_y = pixels(inter.y - global_rect.y);
            let copy_w = own(inter.w)
                .min(screen.pixmap.width().saturating_sub(src_x))
                .min(w.saturating_sub(dst_x));
            let copy_h = own(inter.h)
                .min(screen.pixmap.height().saturating_sub(src_y))
                .min(h.saturating_sub(dst_y));
            if copy_w > 0 && copy_h > 0 {
                copy_rect(
                    &screen.pixmap,
                    &mut cropped,
                    (src_x, src_y),
                    (dst_x, dst_y),
                    (copy_w, copy_h),
                );
                copied_any = true;
            }
        }
    }

    if !copied_any {
        anyhow::bail!("selection region did not intersect any screen");
    }

    Ok(cropped)
}

fn copy_rect(
    src: &tiny_skia::Pixmap,
    dst: &mut tiny_skia::Pixmap,
    src_pos: (u32, u32),
    dst_pos: (u32, u32),
    size: (u32, u32),
) {
    let (src_x, src_y) = src_pos;
    let (dst_x, dst_y) = dst_pos;
    let (w, h) = size;
    let src_stride = src.width() as usize * 4;
    let dst_stride = dst.width() as usize * 4;
    let copy_stride = w as usize * 4;

    for row in 0..h {
        let src_start = ((src_y + row) as usize * src_stride) + (src_x as usize * 4);
        let dst_start = ((dst_y + row) as usize * dst_stride) + (dst_x as usize * 4);
        let src_slice = &src.data()[src_start..src_start + copy_stride];
        let dst_slice = &mut dst.data_mut()[dst_start..dst_start + copy_stride];
        dst_slice.copy_from_slice(src_slice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_file_name_is_valid() {
        let path = screenshot_path();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("Capture d’écran du "));
        assert!(name.ends_with(".png"));
    }

    #[test]
    fn copy_rect_extracts_the_exact_region() {
        let mut original = tiny_skia::Pixmap::new(10, 10).unwrap();
        // Fill pixel at (2, 3) with red
        let index = (3 * 10 + 2) * 4;
        original.data_mut()[index] = 255; // R
        original.data_mut()[index + 1] = 0; // G
        original.data_mut()[index + 2] = 0; // B
        original.data_mut()[index + 3] = 255; // A

        let mut cropped = tiny_skia::Pixmap::new(4, 4).unwrap();
        copy_rect(&original, &mut cropped, (2, 3), (0, 0), (4, 4));
        assert_eq!(cropped.width(), 4);
        assert_eq!(cropped.height(), 4);
        // The top-left pixel (0, 0) of cropped must be the red pixel
        assert_eq!(cropped.data()[0], 255);
        assert_eq!(cropped.data()[1], 0);
        assert_eq!(cropped.data()[2], 0);
        assert_eq!(cropped.data()[3], 255);
    }
}
