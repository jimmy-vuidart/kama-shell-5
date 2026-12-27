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
    available: bool,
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
            available: true,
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

    pub fn is_available(&self) -> bool {
        self.available
    }

    pub(crate) fn set_available(&mut self, available: bool) {
        self.available = available;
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

#[cfg(test)]
mod tests {
    use super::*;

    const A: WindowId = WindowId(1);
    const B: WindowId = WindowId(2);
    const DIALOG: WindowId = WindowId(3);

    fn screen() -> Screen {
        Screen::new(OutputInfo::new(
            OutputId(7),
            OutputRole::Center,
            Size::new(1920, 1080),
        ))
    }

    #[test]
    fn a_window_is_listed_once_and_floating_ones_come_last() {
        let mut screen = screen();
        screen.push(A);
        screen.push(B);
        screen.push(A);
        screen.push_floating(DIALOG, Rect::new(100, 100, 400, 300));
        assert_eq!(screen.windows(), [A, B]);
        assert_eq!(screen.all_windows().collect::<Vec<_>>(), [A, B, DIALOG]);
        assert!(screen.contains(DIALOG));
        assert_eq!(screen.id(), OutputId(7));
        assert_eq!(screen.role(), OutputRole::Center);
    }

    #[test]
    fn removing_the_anchoring_window_frees_the_screen() {
        let mut screen = screen();
        screen.push(A);
        screen.push(B);
        screen.set_anchored(Some(A));
        assert!(!screen.remove(WindowId(99)));
        assert!(screen.remove(B));
        assert_eq!(screen.anchored(), Some(A));
        assert!(screen.remove(A));
        assert_eq!(screen.anchored(), None);
        assert!(screen.windows().is_empty());
    }

    #[test]
    fn raising_a_dialog_puts_it_on_top_without_moving_it() {
        let mut screen = screen();
        let first = Rect::new(10, 10, 100, 100);
        screen.push_floating(DIALOG, first);
        screen.push_floating(B, Rect::new(50, 50, 100, 100));
        screen.raise(DIALOG);
        let order: Vec<_> = screen.floating().iter().map(|window| window.id).collect();
        assert_eq!(order, [B, DIALOG]);
        assert_eq!(screen.floating_rect(DIALOG), Some(first));
        screen.raise(WindowId(99));
        assert_eq!(screen.floating().len(), 2);
    }

    #[test]
    fn floating_windows_stay_inside_when_the_screen_shrinks_or_reserves() {
        let metrics = Metrics::default();
        let mut screen = screen();
        assert_eq!(
            screen.floating_area(&metrics),
            Rect::new(8, 8, 1920 - 16, 1080 - 16)
        );
        screen.push_floating(DIALOG, Rect::new(1500, 700, 400, 300));
        screen.set_size(Size::new(1280, 720), &metrics);
        assert_eq!(
            screen.floating_rect(DIALOG),
            Some(Rect::new(1280 - 8 - 400, 720 - 8 - 300, 400, 300))
        );
        // A side bar reserved on the left pushes the dialog right.
        screen.set_floating_rect(DIALOG, Rect::new(0, 100, 400, 300));
        screen.set_reserved(
            Insets {
                left: 72,
                ..Insets::ZERO
            },
            &metrics,
        );
        assert_eq!(screen.floating_rect(DIALOG).map(|rect| rect.x), Some(80));
    }

    #[test]
    fn a_screen_takes_its_new_role() {
        let mut screen = screen();
        screen.set_role(OutputRole::Left);
        assert_eq!(screen.info().role, OutputRole::Left);
    }
}
