//! Compositor-owned consent, selection and revocation for monitor sharing.

mod pipewire;
mod portal;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use coquille_ipc::LockStatus;
use coquille_model::{OutputId, OutputRole, Point, Rect, Size};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::reexports::calloop::{
    channel,
    timer::{TimeoutAction, Timer},
};
use smithay::utils::Transform;
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

use crate::backend::Backend;
use crate::render::capture::{CaptureMode, CaptureTarget};
use crate::shell::ScreenInfo;
use crate::state::State;

use pipewire::{FRAME_INTERVAL, Frames};
use portal::{End, Session};

pub const PANEL_SIZE: Size = Size::new(392, 100);
pub const CANCEL_BUTTON: Rect = Rect::new(12, 56, 114, 32);
pub const ACCEPT_BUTTON: Rect = Rect::new(174, 56, 206, 32);
pub const STOP_BUTTON: Rect = Rect::new(174, 56, 206, 32);

#[derive(Clone, Copy)]
enum CursorMode {
    Hidden,
    Embedded,
}

struct Prompt {
    session: Arc<Session>,
    cursor: CursorMode,
    reply: oneshot::Sender<StreamInfo>,
}

struct StreamInfo {
    node: u32,
    serial: u64,
    rect: Rect,
}

#[derive(Default)]
pub struct ScreenCast {
    _portal: Option<oneshot::Sender<()>>,
    cast: Option<Cast>,
    ticking: bool,
    pressed: HashMap<u32, Option<Action>>,
}

enum Cast {
    Prompt { prompt: Prompt, cards: Vec<Card> },
    Active(Box<Active>),
}

impl Cast {
    fn session(&self) -> &Session {
        match self {
            Self::Prompt { prompt, .. } => &prompt.session,
            Self::Active(active) => &active.session,
        }
    }
}

struct Active {
    session: Arc<Session>,
    screen: ScreenInfo,
    pixels: Size,
    cursor: CursorMode,
    card: Card,
    frames: Arc<Frames>,
    target: CaptureTarget,
    total: Duration,
    count: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Cancel,
    Share(OutputId),
    Stop,
}

struct Card {
    screen: OutputId,
    buffer: MemoryRenderBuffer,
    shown: Rc<Cell<Option<Rect>>>,
}

pub struct SharePanel {
    pub buffer: MemoryRenderBuffer,
    pub rect: Rect,
    pub rendered: Cell<bool>,
    shown: Rc<Cell<Option<Rect>>>,
}

impl SharePanel {
    pub fn presented_in(&self, view: Rect) {
        if self.rendered.get() && view.contains(Point::new(self.rect.x, self.rect.y)) {
            self.shown.set(Some(self.rect));
        }
    }
}

fn card_place(screen: Rect) -> Option<Rect> {
    let width = PANEL_SIZE.w.min(screen.w - 16);
    (width >= 240 && screen.h >= PANEL_SIZE.h + 16).then(|| {
        Rect::new(
            screen.x + (screen.w - width) / 2,
            screen.y + 8,
            width,
            PANEL_SIZE.h,
        )
    })
}

fn card(screen: OutputId, pixmap: tiny_skia::Pixmap) -> Card {
    let buffer = MemoryRenderBuffer::from_slice(
        pixmap.data(),
        Fourcc::Abgr8888,
        (PANEL_SIZE.w, PANEL_SIZE.h),
        1,
        Transform::Normal,
        None,
    );
    Card {
        screen,
        buffer,
        shown: Rc::new(Cell::new(None)),
    }
}

fn screen_name(role: OutputRole) -> &'static str {
    match role {
        OutputRole::Left => "Écran gauche",
        OutputRole::Center => "Écran central",
        OutputRole::Right => "Écran droit",
    }
}

impl State {
    pub fn start_screencast_portal(&mut self) -> anyhow::Result<()> {
        let (tx, rx) = channel::channel();
        self.loop_handle
            .insert_source(rx, |event, _, state| {
                if let channel::Event::Msg(prompt) = event {
                    state.ask_to_share(prompt);
                }
            })
            .map_err(|error| {
                anyhow::anyhow!("could not listen for ScreenCast requests: {error}")
            })?;
        self.screencast._portal = Some(portal::start(tx)?);
        Ok(())
    }

    fn share_screen(&self, id: OutputId) -> Option<ScreenInfo> {
        if self.lock.status() != LockStatus::Unlocked
            || matches!(&self.backend, Backend::Udev(backend) if !backend.can_draw())
            || self.is_anchored(id)
        {
            return None;
        }
        let screen = *self.shell.screen(id)?;
        card_place(screen.rect)?;
        Some(screen)
    }

    fn share_pixels(&self, id: OutputId) -> Option<Size> {
        let mode = self.output(id)?.current_mode()?;
        Some(Size::new(mode.size.w, mode.size.h))
    }

    fn ask_to_share(&mut self, prompt: Prompt) {
        if prompt.session.ended() {
            return;
        }
        if self.screencast.cast.is_some() {
            prompt.session.end(End::Failed);
            return;
        }
        let app = short_app_id(&prompt.session.app_id);
        let screens: Vec<_> = self
            .outputs
            .iter()
            .filter_map(|s| self.share_screen(s.id))
            .collect();
        let cards: Vec<_> = screens
            .into_iter()
            .filter_map(|screen| {
                let title = format!("{} · Autoriser le partage ?", screen_name(screen.role));
                let pixmap = self
                    .painter
                    .screencast_card(&title, &app, false, &self.theme)?;
                Some(card(screen.id, pixmap))
            })
            .collect();
        if cards.is_empty() {
            prompt.session.end(End::Failed);
            return;
        }
        if !self.screencast.ticking
            && let Err(error) = self.loop_handle.insert_source(
                Timer::from_duration(FRAME_INTERVAL),
                |_, _, state| {
                    state.capture_share_frame();
                    if state.screencast.cast.is_some() {
                        TimeoutAction::ToDuration(FRAME_INTERVAL)
                    } else {
                        state.screencast.ticking = false;
                        TimeoutAction::Drop
                    }
                },
            )
        {
            warn!(%error, "cannot schedule ScreenCast frames");
            prompt.session.end(End::Failed);
            return;
        }
        debug!(outputs = cards.len(), "waiting for ScreenCast consent");
        self.screencast.ticking = true;
        self.screencast.cast = Some(Cast::Prompt { prompt, cards });
        self.update_share_card();
    }

    pub fn share_panels(&self) -> Vec<SharePanel> {
        let Some(cast) = &self.screencast.cast else {
            return Vec::new();
        };
        let panel = |card: &Card| {
            let screen = self.share_screen(card.screen)?;
            Some(SharePanel {
                buffer: card.buffer.clone(),
                rect: card_place(screen.rect)?,
                rendered: Cell::new(false),
                shown: card.shown.clone(),
            })
        };
        match cast {
            Cast::Prompt { cards, .. } => cards.iter().filter_map(panel).collect(),
            Cast::Active(active) => panel(&active.card).into_iter().collect(),
        }
    }

    /// The panel is compositor chrome with its own mouse hit area.
    fn share_card_hit(&self, point: Point) -> Option<(OutputId, Point)> {
        let cast = self.screencast.cast.as_ref()?;
        let screen = self.share_screen(self.shell.screen_at(point)?.id)?;
        let rect = card_place(screen.rect)?;
        let shown = match cast {
            Cast::Prompt { cards, .. } => cards
                .iter()
                .any(|card| card.screen == screen.id && card.shown.get() == Some(rect)),
            Cast::Active(active) => {
                active.screen == screen && active.card.shown.get() == Some(rect)
            }
        };
        (shown && rect.contains(point)).then(|| {
            let x = (point.x - rect.x) * PANEL_SIZE.w / rect.w;
            (screen.id, Point::new(x, point.y - rect.y))
        })
    }

    pub fn share_card_at(&self, point: Point) -> bool {
        self.share_card_hit(point).is_some()
    }

    pub fn share_press(&mut self, point: Point, button: u32, primary: bool) -> bool {
        let Some((id, local)) = self.share_card_hit(point) else {
            return false;
        };
        let action = primary.then(|| self.share_action(id, local)).flatten();
        self.screencast.pressed.insert(button, action);
        true
    }

    pub fn share_release(&mut self, point: Point, button: u32) -> bool {
        let Some(pressed) = self.screencast.pressed.remove(&button) else {
            return false;
        };
        if let Some(action) = pressed
            && self
                .share_card_hit(point)
                .and_then(|(id, local)| self.share_action(id, local))
                == Some(action)
        {
            match action {
                Action::Share(id) => self.allow_share(id),
                Action::Cancel | Action::Stop => self.stop_sharing("cancelled by the user"),
            }
        }
        true
    }

    fn share_action(&self, id: OutputId, point: Point) -> Option<Action> {
        match self.screencast.cast.as_ref()? {
            Cast::Prompt { .. } if ACCEPT_BUTTON.contains(point) => Some(Action::Share(id)),
            Cast::Prompt { .. } if CANCEL_BUTTON.contains(point) => Some(Action::Cancel),
            Cast::Active(_) if STOP_BUTTON.contains(point) => Some(Action::Stop),
            _ => None,
        }
    }

    fn allow_share(&mut self, id: OutputId) {
        let Some(screen) = self.share_screen(id) else {
            return;
        };
        let Some(Cast::Prompt { prompt, .. }) = self.screencast.cast.take() else {
            return;
        };
        let session = prompt.session.clone();
        let cursor = prompt.cursor;
        if session.ended() {
            self.update_share_card();
            return;
        }
        let app = short_app_id(&session.app_id);
        let Some(pixmap) = self
            .painter
            .screencast_card("Écran partagé", &app, true, &self.theme)
        else {
            session.end(End::Failed);
            self.update_share_card();
            return;
        };
        let Some(pixels) = self.share_pixels(id) else {
            session.end(End::Failed);
            self.update_share_card();
            return;
        };
        let frames = Arc::new(Frames::default());
        let dimensions = ::pipewire::spa::utils::Rectangle {
            width: pixels.w as u32,
            height: pixels.h as u32,
        };
        match pipewire::start(prompt, screen.rect, dimensions, frames.clone()) {
            Ok(()) => {
                self.screencast.cast = Some(Cast::Active(Box::new(Active {
                    session,
                    screen,
                    pixels,
                    cursor,
                    card: card(id, pixmap),
                    frames,
                    target: CaptureTarget::default(),
                    total: Duration::ZERO,
                    count: 0,
                })));
                info!(?id, "ScreenCast output selected");
            }
            Err(error) => {
                warn!(%error, "cannot start PipeWire producer");
                session.end(End::Failed);
            }
        }
        self.update_share_card();
    }

    pub fn check_screencast(&mut self) {
        let Some(cast) = &self.screencast.cast else {
            return;
        };
        if cast.session().ended() {
            self.stop_sharing("session closed");
        } else if !match cast {
            Cast::Prompt { cards, .. } => cards
                .iter()
                .any(|card| self.share_screen(card.screen).is_some()),
            Cast::Active(active) => {
                self.share_screen(active.screen.id) == Some(active.screen)
                    && self.share_pixels(active.screen.id) == Some(active.pixels)
            }
        } {
            self.stop_sharing("selected display is no longer available for sharing");
        }
    }

    fn capture_share_frame(&mut self) {
        self.check_screencast();
        let Some(Cast::Active(active)) = &mut self.screencast.cast else {
            return;
        };
        if active.card.shown.get().is_none() || !active.frames.wanted.swap(false, Ordering::Relaxed)
        {
            return;
        }
        // The capture renderer borrows the compositor without holding any
        // PipeWire lock across GL calls or readback.
        let id = active.screen.id;
        let mode = CaptureMode::ScreenCast {
            cursor: matches!(active.cursor, CursorMode::Embedded),
            pixels: active.pixels,
        };
        let mut target = std::mem::take(&mut active.target);
        let start = Instant::now();
        let pixels = target.capture(self, id, mode);
        let Some(Cast::Active(active)) = &mut self.screencast.cast else {
            return;
        };
        active.target = target;
        match pixels {
            Ok(pixels) if !active.session.ended() => {
                active.total += start.elapsed();
                active.count = active.count.saturating_add(1);
                *active.frames.next.lock().unwrap() = Some(pixels);
            }
            Ok(_) => self.stop_sharing("session closed during rendering"),
            Err(error) => {
                warn!(%error, "cannot render ScreenCast frame");
                active.session.end(End::Failed);
                self.stop_sharing("capture failed");
            }
        }
    }

    pub fn withdraw_share_output(&mut self, id: OutputId) {
        let stop = match &mut self.screencast.cast {
            Some(Cast::Prompt { cards, .. }) => {
                cards.retain(|card| card.screen != id);
                cards.is_empty()
            }
            Some(Cast::Active(active)) => active.screen.id == id,
            None => false,
        };
        if stop {
            self.stop_sharing("shared display disconnected");
        }
    }

    pub fn stop_sharing(&mut self, reason: &'static str) {
        let Some(cast) = self.screencast.cast.take() else {
            return;
        };
        cast.session().end(End::Cancelled);
        if let Cast::Active(active) = cast {
            active.frames.next.lock().unwrap().take();
            info!(
                output = ?active.screen.id,
                frames = active.count,
                mean_capture_ms = active.total.as_secs_f64() * 1000.0 / f64::from(active.count.max(1)),
                reason,
                "ScreenCast ended"
            );
        }
        self.update_share_card();
    }

    fn update_share_card(&mut self) {
        self.screencast
            .pressed
            .values_mut()
            .for_each(|action| *action = None);
        self.redraw_whole();
        self.queue_redraw();
    }
}

fn short_app_id(app: &str) -> String {
    if app.is_empty() {
        "Application locale".into()
    } else {
        app.chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || "._-".contains(*ch))
            .take(72)
            .collect()
    }
}
