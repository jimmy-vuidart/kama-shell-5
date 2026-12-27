//! The nested backend: the compositor runs in a window of the host session,
//! which stands for one screen or for the three of them side by side.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context;
use coquille_model::{OutputId, OutputRole, Rect, Scale, Size as ModelSize};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::ExportMem;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTarget};
use smithay::backend::winit::{self, WinitEventLoop, WinitGraphicsBackend};
use smithay::desktop::space::SpaceElement;
use smithay::desktop::utils::send_frames_surface_tree;
use smithay::input::pointer::CursorImageStatus;
use smithay::output::{Mode, Output, PhysicalProperties, Scale as OutputScale, Subpixel};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::winit::cursor::Cursor as HostCursor;
use smithay::reexports::winit::dpi::LogicalSize;
use smithay::reexports::winit::monitor::Fullscreen;
use smithay::reexports::winit::window::WindowAttributes;
use smithay::utils::{Physical, Rectangle, Size, Transform};
use tracing::{info, warn};

use super::Backend;
use crate::config::ScaleConfig;
use crate::debug::OutputChange;
use crate::outputs::split_canvas;
use crate::render::scene::{self, Layers, PanelAnimation};
use crate::render::shaders::Shaders;
use crate::shell::ScreenInfo;
use crate::state::State;

const TITLE: &str = "coquille";
const INITIAL_SIZE: (f64, f64) = (1600.0, 900.0);
/// Refresh rate announced for the simulated screens, in mHz.
pub const REFRESH: i32 = 60_000;

impl Simulated {
    /// Drawn in one pass, the window has a single scale: the one of the
    /// screen it stands for, the center's when it stands for three.
    pub fn scale(self, scales: &ScaleConfig) -> Scale {
        match self {
            Self::One(role) => scales.of(role),
            Self::Three => scales.of(OutputRole::Center),
        }
    }
}

/// The size and scale a frame of the window is drawn at.
type Frame = (Size<i32, Physical>, Scale);

/// What the nested window stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Simulated {
    /// A single screen with this role.
    One(OutputRole),
    /// The left, center and right screens side by side.
    Three,
}

pub struct Winit {
    pub backend: WinitGraphicsBackend<GlesRenderer>,
    pub shaders: Shaders,
    pub simulated: Simulated,
    /// The window is drawn in one pass: every simulated screen has this
    /// scale.
    pub scale: Scale,
    /// A redraw requested from the host and still waiting for its callback.
    redraw_requested: bool,
    /// For the size and scale the window had when it was created.
    damage_tracker: Option<(Frame, OutputDamageTracker)>,
    /// The host window is still the renderer's current surface. Cleared by
    /// whoever uses the renderer outside of a frame.
    pub window_is_current: bool,
    /// Debug: save the next frame there, then quit.
    pub screenshot: Option<PathBuf>,
    /// Whether a locked frame has been presented on the host window since the
    /// last unlocked frame.
    pub locked_frame_shown: bool,
}

/// Opens the host window and prepares the renderer. In full screen, the
/// window covers the monitor it appears on, which makes the simulated screens
/// as large as a real one.
pub fn init(
    simulated: Simulated,
    fullscreen: bool,
    scale: Scale,
) -> anyhow::Result<(Winit, WinitEventLoop)> {
    let attributes = WindowAttributes::default()
        .with_title(TITLE)
        .with_surface_size(LogicalSize::new(INITIAL_SIZE.0, INITIAL_SIZE.1))
        .with_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
    let (mut backend, events) = winit::init_from_attributes::<GlesRenderer>(attributes)
        .map_err(|error| anyhow::anyhow!("cannot open the host window: {error}"))?;
    let shaders = Shaders::compile(backend.renderer()).context("cannot compile the shaders")?;

    let winit = Winit {
        backend,
        shaders,
        simulated,
        scale,
        redraw_requested: false,
        damage_tracker: None,
        window_is_current: false,
        screenshot: None,
        locked_frame_shown: false,
    };
    Ok((winit, events))
}

impl Winit {
    /// The simulated screens for a window of this size, in logical pixels.
    fn layout(&self, size: Size<i32, Physical>) -> Vec<ScreenInfo> {
        let canvas = self.scale.logical(ModelSize::new(size.w, size.h));
        let screens = match self.simulated {
            Simulated::One(role) => vec![(role, Rect::from_size(canvas))],
            Simulated::Three => split_canvas(canvas).to_vec(),
        };
        screens
            .into_iter()
            .zip(0..)
            .map(|((role, rect), id)| ScreenInfo {
                id: OutputId(id),
                role,
                rect,
                scale: self.scale,
            })
            .collect()
    }

    /// The screens to start with, as the model and as clients see them.
    pub fn screens(&self) -> Vec<(ScreenInfo, Output)> {
        self.layout(self.backend.window_size())
            .into_iter()
            .map(|info| {
                let output = Output::new(
                    format!("nested-{}", info.id.0),
                    PhysicalProperties {
                        size: (0, 0).into(),
                        subpixel: Subpixel::Unknown,
                        make: "coquille".into(),
                        model: "nested".into(),
                        serial_number: "Unknown".into(),
                    },
                );
                place(&output, &info);
                (info, output)
            })
            .collect()
    }

    pub fn show_host_cursor(&self, image: &CursorImageStatus) {
        let window = self.backend.window();
        match image {
            CursorImageStatus::Named(icon) => {
                window.set_cursor(HostCursor::Icon(*icon));
                window.set_cursor_visible(true);
            }
            CursorImageStatus::Hidden | CursorImageStatus::Surface(_) => {
                window.set_cursor_visible(false);
            }
        }
    }
}

/// Gives a simulated screen its size, scale and position.
fn place(output: &Output, info: &ScreenInfo) {
    let (rect, scale) = (info.rect, info.scale);
    let pixels = scale.physical(rect.size());
    let mode = Mode {
        size: (pixels.w, pixels.h).into(),
        refresh: REFRESH,
    };
    let position = Some((rect.x, rect.y).into());
    let scale = Some(OutputScale::Fractional(scale.get()));
    output.change_current_state(Some(mode), None, scale, position);
    output.set_preferred(mode);
}

impl State {
    /// The nested backend, when it is the one in use.
    fn winit(&mut self) -> Option<&mut Winit> {
        match &mut self.backend {
            Backend::Winit(winit) => Some(winit),
            Backend::Udev(_) => None,
        }
    }

    /// Simulates an interruption, removal or addition through the same
    /// desktop and Wayland output lifecycle as the DRM backend.
    pub fn debug_output(&mut self, role: OutputRole, change: OutputChange) {
        let Some(winit) = self.winit() else {
            return;
        };
        let Some((mut info, output)) = winit
            .screens()
            .into_iter()
            .find(|(info, _)| info.role == role)
        else {
            return;
        };
        let before = self.shell.screens.clone();
        self.cancel_gesture_silent();
        match change {
            OutputChange::Disconnect if self.output(info.id).is_some() => {
                self.withdraw_output(info.id);
            }
            OutputChange::Remove if self.shell.desk.screen(info.id).is_some() => {
                self.withdraw_output(info.id);
                self.forget_output(info.id);
            }
            OutputChange::Connect(scale) if self.output(info.id).is_none() => {
                if let Some(scale) = scale {
                    let size = scale.logical(info.scale.physical(info.rect.size()));
                    info.scale = scale;
                    info.rect.w = size.w;
                    info.rect.h = size.h;
                    place(&output, &info);
                }
                self.publish_output(info, output);
            }
            _ => return,
        }
        self.finish_output_change(&before);
    }

    /// The host window changed size: so do the simulated screens.
    pub fn resize_window(&mut self, size: Size<i32, Physical>) {
        let Some(winit) = self.winit() else {
            return;
        };
        let all_screens = winit.layout(size);
        let mut screens: Vec<_> = all_screens
            .iter()
            .filter(|screen| self.output(screen.id).is_some())
            .copied()
            .collect();
        if screens.len() != all_screens.len() {
            let placed: Vec<_> = screens
                .iter()
                .map(|screen| (screen.role, screen.rect.size()))
                .collect();
            for (screen, corner) in screens.iter_mut().zip(crate::outputs::origins(&placed)) {
                screen.rect.x = corner.x;
                screen.rect.y = corner.y;
            }
        }
        for info in &screens {
            if let Some(output) = self.output(info.id) {
                place(output, info);
            }
        }
        let ids: Vec<OutputId> = screens.iter().map(|screen| screen.id).collect();
        self.shell.move_screens(screens);
        // Panels follow their screen, and what they reserve with them.
        for id in ids {
            self.arrange_panels(id);
        }
        self.apply_arrangement();
        self.reconfigure_lock_surfaces();
    }

    /// Ask for one host redraw at the simulated refresh rate when dirty.
    pub fn frame_tick(&mut self) {
        if self.redraw.any()
            && let Some(winit) = self.winit()
            && !winit.redraw_requested
        {
            winit.redraw_requested = true;
            winit.backend.window().request_redraw();
        }
    }

    /// On Wayland, Smithay's submit calls pre_present_notify. Winit holds
    /// redraw events until that host frame callback comes back. Drawing only
    /// here keeps subsequent EGL calls out of the way while the host stops
    /// sending callbacks (for example when it minimises the window).
    pub fn host_redraw(&mut self) {
        if let Some(winit) = self.winit() {
            winit.redraw_requested = false;
        }
        self.queue_redraw();
        self.render_window();
    }

    /// Draws every simulated screen into the host window, then tells visible
    /// clients they may draw their next frame.
    fn render_window(&mut self) {
        let locked = self.is_locked();
        let scale = self.winit().map_or(Scale::ONE, |winit| winit.scale);
        let cursor = self.cursor(false, scale);
        let (lock_surfaces, dnd_icon, overlay, overlay_alpha, switcher, panels, wallpapers, freeze) =
            if locked {
                (
                    self.lock_surfaces_to_render(),
                    None,
                    Vec::new(),
                    0.0,
                    None,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                )
            } else {
                self.flush_configures();
                self.shell
                    .refresh_chrome(&mut self.painter, &self.theme, self.hover);
                let dnd_icon = self.dnd_cursor(scale);
                self.refresh_switcher();
                let overlay = self.overlay();
                let overlay_alpha = self.overlay_alpha(!overlay.is_empty());
                let accent = self.theme.accent;
                let switcher = self
                    .switcher
                    .as_ref()
                    .and_then(|switcher| switcher.panel(self.switcher_look(switcher.rect), accent));
                let panels = self.panels();
                let wallpapers = self.active_wallpapers();
                let freeze = self.active_freeze();
                (
                    Vec::new(),
                    dnd_icon,
                    overlay,
                    overlay_alpha,
                    switcher,
                    panels,
                    wallpapers,
                    freeze,
                )
            };
        let share_panels = self.share_panels();
        // One pass draws every simulated screen.
        let everywhere = self
            .shell
            .screens
            .iter()
            .fold(Rect::new(0, 0, 0, 0), |all, screen| {
                Rect::new(
                    0,
                    0,
                    all.w.max(screen.rect.right()),
                    all.h.max(screen.rect.bottom()),
                )
            });
        let splash = if locked {
            None
        } else {
            self.splash_layer(everywhere)
        };
        let full_redraw = self.redraw.take_everything().unwrap_or(false);
        let pointer = self.pointer_location();
        let Backend::Winit(winit) = &mut self.backend else {
            return;
        };
        let screenshot = winit.screenshot.take();

        // The buffer age can only be asked while the window is current, which
        // it is from one frame to the next unless the renderer was used in
        // between. Without an age, everything is redrawn.
        let was_current = std::mem::replace(&mut winit.window_is_current, true);
        let age = if full_redraw || screenshot.is_some() || !was_current {
            0
        } else {
            winit.backend.buffer_age().unwrap_or(0)
        };
        let size = winit.backend.window_size();
        let scale = winit.scale;
        if winit
            .damage_tracker
            .as_ref()
            .is_none_or(|(tracked, _)| *tracked != (size, scale))
        {
            // The host window is drawn upside down, hence the flip.
            let tracker = OutputDamageTracker::new(size, scale.get(), Transform::Flipped180);
            winit.damage_tracker = Some(((size, scale), tracker));
        }
        let Some((_, damage_tracker)) = winit.damage_tracker.as_mut() else {
            return;
        };

        let (damage, render_ok) = match winit.backend.bind() {
            Ok((renderer, mut framebuffer)) => {
                let canvas = scale.logical(ModelSize::new(size.w, size.h));
                let view = Rect::new(0, 0, canvas.w, canvas.h);
                let (mut elements, clear) = if locked {
                    let elements =
                        scene::build_locked(renderer, view, scale.get(), &lock_surfaces, cursor);
                    (elements, [0.0, 0.0, 0.0, 1.0])
                } else {
                    self.caches
                        .panel_glass
                        .retain(|(surface, _), _| surface.is_alive());
                    let elements = scene::build(
                        renderer,
                        &winit.shaders,
                        &mut self.shell,
                        &self.theme,
                        Layers {
                            view,
                            scale: scale.get(),
                            overlay: &overlay,
                            panel: switcher.as_ref(),
                            panel_shapes: &mut self.caches.switcher_shapes,
                            panels: &panels,
                            cursor,
                            share_panels: &share_panels,
                            capture_output: None,
                            dnd_icon,
                            wallpapers: &wallpapers,
                            freeze: &freeze,
                            glass: &self.glass,
                            panel_glass: &mut self.caches.panel_glass,
                            bar_glass: &mut self.caches.bar_glass,
                            drop_glass: &mut self.caches.drop_glass,
                            bar_shadow: &mut self.caches.bar_shadow,
                            overlay_shapes: &mut self.caches.overlay_shapes,
                            overlay_alpha,
                            panel_motion: PanelAnimation {
                                motions: &mut self.caches.panel_motions,
                                ghosts: &mut self.caches.panel_ghosts,
                                pace: self.pace,
                                pointer,
                                now: Instant::now(),
                                splash: splash.as_ref().map(|layer| layer.look),
                            },
                            splash: splash.as_ref(),
                        },
                    );
                    (elements, self.theme.backdrop.premultiplied())
                };
                if let Some(feedback) = self.lock.feedback()
                    && let Some(element) =
                        scene::session_feedback(renderer, feedback, view, scale.get())
                {
                    elements.insert(0, element);
                }
                let rendered =
                    damage_tracker.render_output(renderer, &mut framebuffer, age, &elements, clear);
                match rendered {
                    Ok(result) => {
                        let damage = result.damage.cloned();
                        if let Some(path) = &screenshot {
                            match save_screenshot(renderer, &framebuffer, size, path) {
                                Ok(()) => info!(path = %path.display(), "screenshot saved"),
                                Err(error) => warn!(%error, "cannot save the screenshot"),
                            }
                        }
                        (damage, true)
                    }
                    Err(error) => {
                        warn!(%error, "cannot render");
                        (None, false)
                    }
                }
            }
            Err(error) => {
                warn!(%error, "cannot bind the host window");
                (None, false)
            }
        };
        // Reading the frame back leaves the window not current; the
        // compositor quits right after a screenshot, so nothing is shown.
        let mut presented_ok = render_ok && screenshot.is_none();
        if let Some(damage) = damage.filter(|_| screenshot.is_none())
            && let Err(error) = winit.backend.submit(Some(&damage))
        {
            warn!(%error, "cannot present the frame");
            presented_ok = false;
        }
        if locked && presented_ok {
            winit.locked_frame_shown = true;
        } else if !locked {
            winit.locked_frame_shown = false;
        }

        if presented_ok {
            if locked {
                self.lock_frame_presented(None);
            } else {
                for panel in &share_panels {
                    panel.presented_in(everywhere);
                }
            }
        }
        self.send_frame_callbacks(None);
        if !locked {
            self.keep_animating();
        }
        if screenshot.is_some() {
            self.loop_signal.stop();
        }
    }

    /// Tells the clients shown on `screen` (or on any screen) that a frame
    /// went out: they may draw their next one.
    pub fn send_frame_callbacks(&mut self, screen: Option<OutputId>) {
        if self.is_locked() {
            self.send_lock_frame_callbacks(screen);
            return;
        }
        let time = self.start_time.elapsed();
        let throttle = Some(Duration::ZERO);
        for managed in &self.shell.windows {
            let on_screen = screen.is_none_or(|id| id == managed.geometry.output);
            let Some(output) = self.output(managed.geometry.output) else {
                continue;
            };
            if managed.geometry.visible && on_screen {
                managed
                    .window
                    .send_frame(output, time, throttle, |_, _| Some(output.clone()));
                managed.window.refresh();
            }
        }
        for panel in self.panels() {
            let on_screen = screen.is_none_or(|id| id == panel.output);
            if let Some(output) = self.output(panel.output).filter(|_| on_screen) {
                panel
                    .surface
                    .send_frame(output, time, throttle, |_, _| Some(output.clone()));
            }
        }
        // X11 menus draw again only once told that a frame went out.
        for window in self.shell.visible_overrides() {
            let rect = window.last_configure();
            let middle = rect.loc + rect.size.downscale(2).to_point();
            let on = self
                .shell
                .screen_at(coquille_model::Point::new(middle.x, middle.y))
                .or(self.shell.screens.first())
                .map(|info| info.id);
            let output = on
                .filter(|id| screen.is_none_or(|wanted| wanted == *id))
                .and_then(|id| self.output(id));
            if let (Some(output), Some(surface)) = (output, window.wl_surface()) {
                send_frames_surface_tree(&surface, output, time, throttle, |_, _| {
                    Some(output.clone())
                });
            }
        }
        if let CursorImageStatus::Surface(surface) = &self.cursor_status {
            let pointer_screen = self.pointer_screen().map(|screen| screen.id);
            let output = pointer_screen
                .filter(|id| screen.is_none_or(|wanted| wanted == *id))
                .and_then(|id| self.output(id));
            if let Some(output) = output {
                send_frames_surface_tree(surface, output, time, throttle, |_, _| {
                    Some(output.clone())
                });
            }
        }
        self.popups.cleanup();
    }
}

/// Debug helper: writes the frame just drawn as a PNG.
fn save_screenshot(
    renderer: &mut GlesRenderer,
    framebuffer: &GlesTarget<'_>,
    size: Size<i32, Physical>,
    path: &Path,
) -> anyhow::Result<()> {
    let region = Rectangle::from_size((size.w, size.h).into());
    let mapping = renderer.copy_framebuffer(framebuffer, region, Fourcc::Abgr8888)?;
    let pixels = renderer.map_texture(&mapping)?;

    let (width, height) = (u32::try_from(size.w)?, u32::try_from(size.h)?);
    let stride = width as usize * 4;
    let mut image = tiny_skia::Pixmap::new(width, height).context("empty screenshot")?;
    // The framebuffer is read bottom row first.
    let rows = pixels.chunks_exact(stride).rev();
    for (target, source) in image.data_mut().chunks_exact_mut(stride).zip(rows) {
        target.copy_from_slice(source);
        // The window's alpha channel is meaningless: make the image opaque.
        target
            .iter_mut()
            .skip(3)
            .step_by(4)
            .for_each(|alpha| *alpha = 0xff);
    }
    image.save_png(path)?;
    Ok(())
}
