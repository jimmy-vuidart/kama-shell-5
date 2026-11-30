//! One output and what it holds: its windows, each over the whole screen,
//! the dialogs floating above them, and the game that anchors it.

use crate::geometry::{Insets, Rect, Size};
use crate::ids::{OutputId, WindowId};
use crate::metrics::Metrics;
use crate::output::{OutputInfo, OutputRole};

/// A window that floats: a dialog, or a window brought over a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloatingWindow {
    pub id: WindowId,
    /// Whole decorated window, relative to the output.
    pub rect: Rect,
}

/// State of one output.
#[derive(Debug, Clone)]
pub struct Screen {
    info: OutputInfo,
    /// The windows that take the whole screen, in the order they came. The
    /// one shown is decided by the desk: the one focused last.
    windows: Vec<WindowId>,
    /// Bottom to top.
    floating: Vec<FloatingWindow>,
    anchored: Option<WindowId>,
}

impl Screen {
    pub fn new(info: OutputInfo) -> Self {
        Self {
            info,
            windows: Vec::new(),
            floating: Vec::new(),
            anchored: None,
        }
    }

    pub fn info(&self) -> &OutputInfo {
        &self.info
    }

    pub fn id(&self) -> OutputId {
        self.info.id
    }

    pub fn role(&self) -> OutputRole {
        self.info.role
    }

    /// The windows that take the whole screen.
    pub fn windows(&self) -> &[WindowId] {
        &self.windows
    }

    pub fn floating(&self) -> &[FloatingWindow] {
        &self.floating
    }

    /// The fullscreen window that anchors this screen, if any.
    pub fn anchored(&self) -> Option<WindowId> {
        self.anchored
    }

    /// Where floating windows may be: the usable area minus the gap.
    pub fn floating_area(&self, metrics: &Metrics) -> Rect {
        self.info.usable().inset(Insets::uniform(metrics.gap))
    }

    pub fn floating_rect(&self, id: WindowId) -> Option<Rect> {
        self.floating
            .iter()
            .find(|window| window.id == id)
            .map(|window| window.rect)
    }

    pub fn contains(&self, id: WindowId) -> bool {
        self.windows.contains(&id) || self.floating_rect(id).is_some()
    }

    /// Every window of the screen, floating ones last.
    pub fn all_windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.windows
            .iter()
            .copied()
            .chain(self.floating.iter().map(|window| window.id))
    }

    /// Adds `id` over the whole screen.
    pub(crate) fn push(&mut self, id: WindowId) {
        if !self.windows.contains(&id) {
            self.windows.push(id);
        }
    }

    /// Takes `id` out of the screen, releasing the anchor if it held it.
    pub(crate) fn remove(&mut self, id: WindowId) -> bool {
        let before = self.windows.len() + self.floating.len();
        self.windows.retain(|window| *window != id);
        self.floating.retain(|window| window.id != id);
        let removed = self.windows.len() + self.floating.len() != before;
        if removed && self.anchored == Some(id) {
            self.anchored = None;
        }
        removed
    }

    /// Adds `id` on top of the floating windows.
    pub(crate) fn push_floating(&mut self, id: WindowId, rect: Rect) {
        self.floating.push(FloatingWindow { id, rect });
    }

    /// Changes the rectangle of a floating window, keeping its stacking.
    pub(crate) fn set_floating_rect(&mut self, id: WindowId, rect: Rect) {
        if let Some(window) = self.floating.iter_mut().find(|window| window.id == id) {
            window.rect = rect;
        }
    }

    pub(crate) fn raise(&mut self, id: WindowId) {
        if let Some(index) = self.floating.iter().position(|window| window.id == id) {
            let window = self.floating.remove(index);
            self.floating.push(window);
        }
    }

    pub(crate) fn set_role(&mut self, role: OutputRole) {
        self.info.role = role;
    }

    pub(crate) fn set_anchored(&mut self, anchored: Option<WindowId>) {
        self.anchored = anchored;
    }

    pub(crate) fn set_size(&mut self, size: Size, metrics: &Metrics) {
        self.info.size = size;
        self.keep_floating_inside(metrics);
    }

    pub(crate) fn set_reserved(&mut self, reserved: Insets, metrics: &Metrics) {
        self.info.reserved = reserved;
        self.keep_floating_inside(metrics);
    }

    fn keep_floating_inside(&mut self, metrics: &Metrics) {
        let area = self.floating_area(metrics);
        for window in &mut self.floating {
            window.rect = window.rect.clamped_to(area);
        }
    }
}
