//! Renders a single compositor output to an offscreen buffer for capture.

use anyhow::Context;
use coquille_model::OutputId;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::GlesRenderbuffer;
use smithay::backend::renderer::{Bind, ExportMem, Offscreen};
use smithay::utils::{Buffer, Physical, Rectangle, Size, Transform};

use super::scene::{self, Layers, PanelAnimation};
use crate::state::State;

/// The offscreen target is reused by video capture and disposed with the stream.
#[derive(Default)]
pub struct CaptureTarget {
    buffer: Option<(Size<i32, Buffer>, GlesRenderbuffer)>,
}

pub enum CaptureMode {
    Screenshot,
    ScreenCast {
        cursor: bool,
        pixels: coquille_model::Size,
    },
}

impl CaptureTarget {
    pub fn capture(
        &mut self,
        state: &mut State,
        output_id: OutputId,
        mode: CaptureMode,
    ) -> anyhow::Result<tiny_skia::Pixmap> {
        if state.is_locked() {
            anyhow::bail!("cannot capture screen while session is locked");
        }
        let screen_info = *state.shell.screen(output_id).context("screen not found")?;
        // As many pixels as the screen has, not as many as it has logical ones.
        let pixels = match mode {
            CaptureMode::Screenshot => screen_info.scale.physical(screen_info.rect.size()),
            CaptureMode::ScreenCast { pixels, .. } => pixels,
        };
        let (width, height) = (pixels.w, pixels.h);
        let buffer_size: Size<i32, Buffer> = (width, height).into();
        let physical_size: Size<i32, Physical> = (width, height).into();

        state
            .shell
            .refresh_chrome(&mut state.painter, &state.theme, state.hover);

        let output = matches!(mode, CaptureMode::ScreenCast { .. }).then_some(output_id);
        let mut panels = state.panels();
        match mode {
            CaptureMode::Screenshot => {
                panels.retain(|p| p.surface.namespace() != "coquille-launcher")
            }
            CaptureMode::ScreenCast { .. } => panels.retain(|p| p.output == output_id),
        }
        let mut wallpapers = state.active_wallpapers();
        if output.is_some() {
            wallpapers.retain(|(_, rect)| *rect == screen_info.rect);
        }
        let cursor = if matches!(mode, CaptureMode::ScreenCast { cursor: true, .. })
            && state
                .pointer_screen()
                .is_some_and(|screen| screen.id == output_id)
        {
            state.cursor(true, screen_info.scale)
        } else {
            None
        };
        let shaders = state.backend.shaders().clone();
        let pointer = state.pointer_location();
        let renderer = state.backend.renderer();

        let layers = Layers {
            view: screen_info.rect,
            scale: screen_info.scale.get(),
            overlay: &[],
            panel: None,
            panel_shapes: &mut Default::default(),
            panels: &panels,
            cursor,
            share_panels: &[],
            capture_output: output,
            dnd_icon: None,
            wallpapers: &wallpapers,
            freeze: &[],
            glass: &state.glass,
            panel_glass: &mut state.caches.panel_glass,
            bar_glass: &mut state.caches.bar_glass,
            drop_glass: &mut state.caches.drop_glass,
            bar_shadow: &mut state.caches.bar_shadow,
            overlay_shapes: &mut state.caches.overlay_shapes,
            overlay_alpha: 1.0,
            panel_motion: PanelAnimation {
                motions: &mut state.caches.panel_motions,
                ghosts: if output.is_some() {
                    &mut Vec::new()
                } else {
                    &mut state.caches.panel_ghosts
                },
                pace: state.pace,
                pointer,
                now: std::time::Instant::now(),
                splash: None,
            },
            splash: None,
        };
        let elements = scene::build(renderer, &shaders, &mut state.shell, &state.theme, layers);

        if self
            .buffer
            .as_ref()
            .is_none_or(|(size, _)| *size != buffer_size)
        {
            let buffer = Offscreen::<GlesRenderbuffer>::create_buffer(
                renderer,
                Fourcc::Abgr8888,
                buffer_size,
            )
            .map_err(|error| anyhow::anyhow!("cannot allocate offscreen buffer: {error:?}"))?;
            self.buffer = Some((buffer_size, buffer));
        }
        let (_, offscreen) = self.buffer.as_mut().expect("offscreen buffer allocated");
        let mut target = renderer
            .bind(offscreen)
            .map_err(|error| anyhow::anyhow!("cannot bind offscreen buffer: {error:?}"))?;

        let mut tracker =
            OutputDamageTracker::new(physical_size, screen_info.scale.get(), Transform::Normal);
        let clear = state.theme.backdrop.premultiplied();
        tracker
            .render_output(renderer, &mut target, 0, &elements, clear)
            .map_err(|error| anyhow::anyhow!("cannot render offscreen frame: {error:?}"))?;

        let region = Rectangle::from_size(buffer_size);
        let mapping = renderer
            .copy_framebuffer(&target, region, Fourcc::Abgr8888)
            .map_err(|error| anyhow::anyhow!("cannot copy framebuffer: {error:?}"))?;
        let pixels = renderer
            .map_texture(&mapping)
            .map_err(|error| anyhow::anyhow!("cannot map texture: {error:?}"))?;

        let (w, h) = (u32::try_from(width)?, u32::try_from(height)?);
        let mut pixmap = tiny_skia::Pixmap::new(w, h).context("empty capture")?;
        // With the normal transform, Wayland y=0 maps to GL y=-1. The
        // readback already lists rows from the top of the selected screen.
        let rgba = pixmap.data_mut();
        let pixels = pixels
            .get(..rgba.len())
            .context("incomplete capture readback")?;
        rgba.copy_from_slice(pixels);
        if matches!(mode, CaptureMode::Screenshot) {
            for alpha in rgba.iter_mut().skip(3).step_by(4) {
                *alpha = 0xff;
            }
        }
        Ok(pixmap)
    }
}
