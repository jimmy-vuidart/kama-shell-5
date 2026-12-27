//! The whole desk: every screen, every window, and the placement rules.

use std::collections::BTreeMap;

use thiserror::Error;

use crate::geometry::{Insets, Point, Rect, Size};
use crate::ids::{AppKey, OutputId, WindowId};
use crate::metrics::Metrics;
use crate::output::{OutputInfo, OutputRole};
use crate::screen::Screen;

#[cfg(test)]
mod tests;

// Kept at the end of the screen list and hidden from physical output lookups.
const PARKED: OutputId = OutputId(u32::MAX);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ModelError {
    #[error("unknown window {0:?}")]
    UnknownWindow(WindowId),
    #[error("window {0:?} already exists")]
    DuplicateWindow(WindowId),
    #[error("unknown output {0:?}")]
    UnknownOutput(OutputId),
    #[error("output {0:?} already exists")]
    DuplicateOutput(OutputId),
    #[error("output role {0:?} is already assigned")]
    DuplicateRole(OutputRole),
    #[error("output {0:?} is unavailable")]
    UnavailableOutput(OutputId),
    #[error("rectangle size must be at least 1x1")]
    InvalidSize,
    #[error("output {0:?} is anchored by a fullscreen window")]
    Anchored(OutputId),
    #[error("window {0:?} is not floating")]
    NotFloating(WindowId),
    #[error("window {0:?} is a game: it stays on its screen")]
    Game(WindowId),
}

/// Where a window lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// A dialog, or a window brought over a game.
    Floating { output: OutputId, rect: Rect },
    /// Over the whole usable area of its screen.
    Maximized(OutputId),
}

/// Context of a window opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenRequest {
    /// The output the cursor is on.
    pub cursor_output: Option<OutputId>,
    /// Size the window asks for, decorations included: that of a dialog.
    pub preferred_size: Option<Size>,
    /// The window is a dialog of this one: it floats over it when it is
    /// on the same screen.
    pub parent: Option<WindowId>,
    /// The window is a dialog, a splash screen or a toolbox: it floats,
    /// centered, instead of covering its screen.
    pub dialog: bool,
}

impl OpenRequest {
    pub const fn at(cursor_output: OutputId) -> Self {
        Self {
            cursor_output: Some(cursor_output),
            preferred_size: None,
            parent: None,
            dialog: false,
        }
    }

    /// There is no live output. Keep the window until one becomes available.
    pub const fn headless() -> Self {
        Self {
            cursor_output: None,
            preferred_size: None,
            parent: None,
            dialog: false,
        }
    }

    pub const fn with_size(mut self, size: Size) -> Self {
        self.preferred_size = Some(size);
        self
    }

    /// A dialog of `parent`.
    pub const fn with_parent(mut self, parent: WindowId) -> Self {
        self.parent = Some(parent);
        self.dialog = true;
        self
    }

    /// A dialog whose window is not known.
    pub const fn as_dialog(mut self) -> Self {
        self.dialog = true;
        self
    }
}

/// What the model knows about a window besides its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRecord {
    pub app: Option<AppKey>,
    pub title: String,
    /// The client draws its own title bar, so the shell adds none.
    pub own_titlebar: bool,
    parent: Option<WindowId>,
}

/// Where a floating window stood when the user took hold of it, to put it
/// back there if they change their mind ([`Desk::lift`], [`Desk::put_down`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lifted {
    id: WindowId,
    output: OutputId,
    rect: Rect,
}

impl Lifted {
    pub fn window(&self) -> WindowId {
        self.id
    }
}

/// Where a window dragged by its title bar can be released: another screen
/// that no game holds, filling its usable area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenDropZone {
    pub output: OutputId,
    /// Relative to the screen: the usable area the window will fill.
    pub rect: Rect,
}

/// Geometry and state of one window, as the compositor must apply it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeometry {
    pub id: WindowId,
    pub output: OutputId,
    /// Whole decorated window.
    pub frame: Rect,
    /// `None` for an anchored window, or one that draws its own bar.
    pub titlebar: Option<Rect>,
    /// What the client draws into.
    pub client: Rect,
    /// Hidden windows are behind the one their screen shows, minimized, or
    /// under an anchored window.
    pub visible: bool,
    pub focused: bool,
    pub floating: bool,
    /// Over the whole usable area of its screen.
    pub maximized: bool,
    pub anchored: bool,
    /// Hidden by the user, until restored.
    pub minimized: bool,
}

/// Where a window is inside its screen.
#[derive(Debug, Clone, Copy)]
enum Spot {
    Maximized,
    Floating(Rect),
}

/// Every screen and every window. See the crate documentation.
#[derive(Debug, Clone)]
pub struct Desk {
    metrics: Metrics,
    screens: Vec<Screen>,
    windows: BTreeMap<WindowId, WindowRecord>,
    /// Every window exactly once, most recently focused last. Each screen
    /// shows the one of its windows that comes last here.
    focus_order: Vec<WindowId>,
    /// Windows hidden by the user, the one hidden last at the end.
    minimized: Vec<WindowId>,
    extra_games: Vec<AppKey>,
    last_side: Option<OutputId>,
    /// Screens asked for the next window of an application, once each. An
    /// application is asked for under every name its windows may bear.
    asked: Vec<(Vec<AppKey>, OutputId)>,
    /// Windows the user brought over the game that holds their screen:
    /// shown above it until the game is clicked again.
    over_game: Vec<WindowId>,
    /// Windows a game opened itself (its web pages, its dialogs), with that
    /// game: they stay over it while it anchors their screen.
    of_game: BTreeMap<WindowId, WindowId>,
}

impl Desk {
    /// Creates a desk from `outputs`.
    ///
    /// # Panics
    ///
    /// Panics if two outputs share the same [`OutputId`] or [`OutputRole`].
    pub fn new(outputs: Vec<OutputInfo>, metrics: Metrics) -> Self {
        Self::try_new(outputs, metrics).expect("outputs must have unique ids and roles")
    }

    /// Creates a desk from `outputs`, rejecting duplicate ids or roles.
    pub fn try_new(outputs: Vec<OutputInfo>, metrics: Metrics) -> Result<Self, ModelError> {
        let mut seen_ids = vec![PARKED];
        let mut seen_roles = Vec::with_capacity(outputs.len());
        for info in &outputs {
            if seen_ids.contains(&info.id) {
                return Err(ModelError::DuplicateOutput(info.id));
            }
            if seen_roles.contains(&info.role) {
                return Err(ModelError::DuplicateRole(info.role));
            }
            seen_ids.push(info.id);
            seen_roles.push(info.role);
        }
        let mut screens: Vec<_> = outputs.into_iter().map(Screen::new).collect();
        let mut parked = Screen::new(OutputInfo::new(
            PARKED,
            OutputRole::Center,
            Size::new(1280, 720),
        ));
        parked.set_available(false);
        screens.push(parked);
        Ok(Self {
            metrics,
            screens,
            windows: BTreeMap::new(),
            focus_order: Vec::new(),
            minimized: Vec::new(),
            last_side: None,
            extra_games: Vec::new(),
            asked: Vec::new(),
            over_game: Vec::new(),
            of_game: BTreeMap::new(),
        })
    }

    pub fn metrics(&self) -> &Metrics {
        &self.metrics
    }

    pub fn screens(&self) -> &[Screen] {
        &self.screens[..self.screens.len() - 1]
    }

    pub fn screen(&self, output: OutputId) -> Option<&Screen> {
        self.screens().iter().find(|screen| screen.id() == output)
    }

    pub fn window(&self, id: WindowId) -> Option<&WindowRecord> {
        self.windows.get(&id)
    }

    pub fn placement(&self, id: WindowId) -> Option<Placement> {
        let (screen, spot) = self.locate(id)?;
        let output = self.screens[screen].id();
        Some(match spot {
            Spot::Floating(rect) => Placement::Floating { output, rect },
            Spot::Maximized => Placement::Maximized(output),
        })
    }

    /// The window with the focus: the one focused last that is neither
    /// minimized nor under a fullscreen window. It is always the one its
    /// screen shows.
    pub fn focused(&self) -> Option<WindowId> {
        let shown = |id: &&WindowId| {
            self.window_has_output(**id) && !self.minimized.contains(id) && !self.under_a_game(**id)
        };
        self.focus_order.iter().rev().find(shown).copied()
    }

    pub fn window_has_output(&self, id: WindowId) -> bool {
        self.locate(id)
            .is_some_and(|(index, _)| self.screens[index].is_available())
    }

    /// The window `output` shows over its whole area: the one of its own
    /// focused last, unless minimized or under the game that holds the
    /// screen. Floating windows show above it.
    pub fn shown(&self, output: OutputId) -> Option<WindowId> {
        self.screen(output).and_then(|screen| self.shown_on(screen))
    }

    fn shown_on(&self, screen: &Screen) -> Option<WindowId> {
        if !screen.is_available() {
            return None;
        }
        let can_show = |id: &&WindowId| {
            screen.windows().contains(id)
                && !self.minimized.contains(id)
                && !self.under_a_game(**id)
        };
        self.focus_order.iter().rev().find(can_show).copied()
    }

    /// `id` is on a screen that another window anchors, and was not
    /// brought over it.
    fn under_a_game(&self, id: WindowId) -> bool {
        let hidden = |screen: &Screen| {
            screen.anchored().is_some_and(|game| game != id) && screen.contains(id)
        };
        !self.over_game.contains(&id) && self.screens.iter().any(hidden)
    }

    /// The user asks for a window (from the dock): it shows and takes the
    /// focus. One that a game hides comes over the game, which stays
    /// fullscreen: on a lone screen there is nowhere else to show it.
    /// Clicking the game puts the game back in front.
    pub fn bring(&mut self, id: WindowId) -> Result<(), ModelError> {
        let (index, _) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        self.available_index(self.screens[index].id())?;
        if self.under_a_game(id) {
            self.over_game.push(id);
        }
        self.mark_focused(id);
        Ok(())
    }

    /// `id` was brought over the game of its screen.
    pub fn is_over_game(&self, id: WindowId) -> bool {
        self.over_game.contains(&id)
    }

    /// A new window appears and takes the focus, unless a game is being
    /// played: the game keeps it, and the new window, shown on another
    /// screen, is next in line.
    ///
    /// It covers the cursor's screen, or, when a game is anchored, the
    /// side screen used last (rule 7). A dialog
    /// ([`OpenRequest::with_parent`], [`OpenRequest::as_dialog`]) floats
    /// over its window instead.
    pub fn open_window(
        &mut self,
        id: WindowId,
        app: Option<AppKey>,
        request: OpenRequest,
    ) -> Result<Placement, ModelError> {
        if self.windows.contains_key(&id) {
            return Err(ModelError::DuplicateWindow(id));
        }
        let cursor = match request.cursor_output {
            Some(output) => self.available_index(output)?,
            None => self
                .screens()
                .iter()
                .position(Screen::is_available)
                .unwrap_or(self.screens.len() - 1),
        };
        let game = self.game_in_play().and_then(|_| self.focused());

        // A screen asked for this window comes first, then the center for a
        // game; both give way to a game being played there.
        let asked = app.as_ref().and_then(|app| {
            let is_named = |names: &Vec<AppKey>| names.iter().any(|name| name.same_app(app));
            let index = self.asked.iter().position(|(names, _)| is_named(names))?;
            Some(self.asked.remove(index).1)
        });
        let asked = asked.and_then(|output| self.available_index(output).ok());
        let is_game = app.as_ref().is_some_and(|app| self.is_game(app));
        let center = || {
            let is_center =
                |screen: &Screen| screen.is_available() && screen.role() == OutputRole::Center;
            self.screens.iter().position(is_center)
        };
        // A window the game being played opens itself (a web page of a
        // gacha, a launcher's news) belongs to it: it floats over the game,
        // on its screen, instead of being sent to a side screen.
        let anchors = |window: WindowId| {
            self.screens()
                .iter()
                .any(|s| s.is_available() && s.anchored() == Some(window))
        };
        let companion = match (&app, asked, request.parent) {
            (_, _, Some(parent)) => Some(parent).filter(|parent| anchors(*parent)),
            (Some(app), None, None) => self.anchoring_window_of(app),
            _ => None,
        };
        let wanted = asked.or_else(|| is_game.then(center).flatten());

        let placement = if let Some(game) = companion {
            let (screen, _) = self.locate(game).ok_or(ModelError::UnknownWindow(game))?;
            let rect = self.opening_rect_over(screen, request.preferred_size, Some(game));
            let screen = &mut self.screens[screen];
            screen.push_floating(id, rect);
            self.over_game.push(id);
            self.of_game.insert(id, game);
            Placement::Floating {
                output: screen.id(),
                rect,
            }
        } else {
            let free = wanted.filter(|screen| self.screens[*screen].anchored().is_none());
            let screen = free.unwrap_or_else(|| self.opening_screen_index(cursor));
            if !request.dialog {
                let screen = &mut self.screens[screen];
                screen.push(id);
                Placement::Maximized(screen.id())
            } else {
                let rect = self.opening_rect_over(screen, request.preferred_size, request.parent);
                let screen = &mut self.screens[screen];
                screen.push_floating(id, rect);
                Placement::Floating {
                    output: screen.id(),
                    rect,
                }
            }
        };

        self.windows.insert(
            id,
            WindowRecord {
                app,
                title: String::new(),
                own_titlebar: false,
                parent: request.parent,
            },
        );
        let game = game.filter(|_| companion.is_none());
        match game.and_then(|game| self.focus_order.iter().position(|id| *id == game)) {
            // Shown where it opened, right behind the game in the focus order.
            Some(rank) => self.focus_order.insert(rank, id),
            None => self.mark_focused(id),
        }
        Ok(placement)
    }

    /// The next window of an application opens on `output`. Asked from
    /// the dock ("open on"), which gives every name the windows of the
    /// application may bear. Asking again replaces what was asked before.
    pub fn open_next_on(&mut self, names: Vec<AppKey>, output: OutputId) -> Result<(), ModelError> {
        /// Applications asked for that never showed up are not kept for ever.
        const KEPT: usize = 8;
        self.available_index(output)?;
        let overlaps = |known: &Vec<AppKey>| {
            known
                .iter()
                .any(|name| names.iter().any(|other| other.same_app(name)))
        };
        self.asked.retain(|(known, _)| !overlaps(known));
        self.asked.push((names, output));
        let excess = self.asked.len().saturating_sub(KEPT);
        self.asked.drain(..excess);
        Ok(())
    }

    /// Every window, the one focused last first.
    pub fn recent_windows(&self) -> impl Iterator<Item = WindowId> + '_ {
        self.focus_order.iter().rev().copied()
    }

    /// A window is gone. If it had the focus, the window its screen shows
    /// now gets it, else the window focused before it.
    pub fn close_window(&mut self, id: WindowId) -> Result<(), ModelError> {
        let (screen, spot) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        let was_focused = self.focused() == Some(id);

        self.screens[screen].remove(id);
        self.windows.remove(&id);
        self.focus_order.retain(|window| *window != id);
        self.minimized.retain(|window| *window != id);
        self.over_game.retain(|window| *window != id);
        self.of_game.remove(&id);
        self.of_game.retain(|_, game| *game != id);
        self.forget_over_game();

        if was_focused {
            self.focus_successor(screen, spot);
        }
        Ok(())
    }

    /// The focused window of `screen` went away from `spot`: the window
    /// the screen shows now takes the focus, else the one focused before.
    fn focus_successor(&mut self, screen: usize, spot: Spot) {
        let here = match spot {
            Spot::Maximized => self.shown_on(&self.screens[screen]),
            Spot::Floating(_) => None,
        };
        let here = here.filter(|window| !self.under_a_game(*window));
        if let Some(next) = here.or_else(|| self.focused()) {
            self.mark_focused(next);
        }
    }

    pub fn set_title(&mut self, id: WindowId, title: impl Into<String>) -> Result<(), ModelError> {
        let record = self
            .windows
            .get_mut(&id)
            .ok_or(ModelError::UnknownWindow(id))?;
        record.title = title.into();
        Ok(())
    }

    /// The user moves a floating window, on its screen or onto another.
    /// `rect` is kept inside the screen.
    pub fn float_window(
        &mut self,
        id: WindowId,
        output: OutputId,
        rect: Rect,
    ) -> Result<(), ModelError> {
        if rect.is_empty() {
            return Err(ModelError::InvalidSize);
        }
        let (from, spot) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        if !matches!(spot, Spot::Floating(_)) {
            return Err(ModelError::NotFloating(id));
        }
        let to = self.available_index(output)?;
        self.ensure_not_anchored(from)?;
        self.ensure_not_anchored(to)?;

        self.screens[from].remove(id);
        let rect = rect.clamped_to(self.screens[to].floating_area(&self.metrics));
        self.screens[to].push_floating(id, rect);
        self.mark_focused(id);
        Ok(())
    }

    /// Where floating `id` stands, before the user drags it away.
    pub fn lift(&self, id: WindowId) -> Option<Lifted> {
        let (screen, spot) = self.locate(id)?;
        match spot {
            Spot::Floating(rect) => Some(Lifted {
                id,
                output: self.screens[screen].id(),
                rect,
            }),
            Spot::Maximized => None,
        }
    }

    /// The user changed their mind while dragging a window: it goes back
    /// where [`Desk::lift`] saw it.
    pub fn put_down(&mut self, lifted: Lifted) -> Result<(), ModelError> {
        self.float_window(lifted.id, lifted.output, lifted.rect)
    }

    /// A floating window's client chose another size. Unlike
    /// [`Desk::float_window`], this is not an action of the user: the focus
    /// stays where it is.
    pub fn set_floating_rect(&mut self, id: WindowId, rect: Rect) -> Result<(), ModelError> {
        if rect.is_empty() {
            return Err(ModelError::InvalidSize);
        }
        let (index, spot) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        if !matches!(spot, Spot::Floating(_)) {
            return Err(ModelError::NotFloating(id));
        }
        let screen = &mut self.screens[index];
        let rect = rect.clamped_to(screen.floating_area(&self.metrics));
        screen.set_floating_rect(id, rect);
        Ok(())
    }

    /// The output changed size; floating windows are kept inside it.
    pub fn set_output_size(&mut self, output: OutputId, size: Size) -> Result<(), ModelError> {
        let index = self.screen_index(output)?;
        self.screens[index].set_size(size, &self.metrics);
        Ok(())
    }

    /// Adds a newly connected output. Rejects empty sizes and duplicate ids or roles.
    pub fn add_output(&mut self, info: OutputInfo) -> Result<(), ModelError> {
        if info.size.w <= 0 || info.size.h <= 0 {
            return Err(ModelError::InvalidSize);
        }
        if self.screens.iter().any(|screen| screen.id() == info.id) {
            return Err(ModelError::DuplicateOutput(info.id));
        }
        if self
            .screens()
            .iter()
            .any(|screen| screen.role() == info.role)
        {
            return Err(ModelError::DuplicateRole(info.role));
        }
        let index = self.screens.len() - 1;
        self.screens.insert(index, Screen::new(info));
        self.restore_parked(index);
        Ok(())
    }

    /// Hides an interrupted output without moving its windows or releasing its game.
    pub fn set_output_available(
        &mut self,
        output: OutputId,
        available: bool,
    ) -> Result<(), ModelError> {
        let index = self.screen_index(output)?;
        if self.screens[index].is_available() == available {
            return Ok(());
        }
        let game = self.game_in_play().and_then(|_| self.focused());
        self.screens[index].set_available(available);
        if available {
            self.restore_parked(index);
            self.keep_game_focused(game);
        } else {
            self.asked.retain(|(_, asked_out)| *asked_out != output);
        }
        Ok(())
    }

    /// Removes an output, releasing its anchor and moving its windows. With
    /// no surviving output they wait off screen for the next one.
    pub fn remove_output(&mut self, output: OutputId) -> Result<Option<OutputId>, ModelError> {
        let index = self.screen_index(output)?;
        let game = self.game_in_play().and_then(|_| self.focused());
        let removed = self.screens.remove(index);
        self.over_game.retain(|id| !removed.contains(*id));
        // Prefer a free center, then the last-used free side, then any free
        // screen. If only games remain, the migrated windows wait behind one.
        let fallback = self
            .screens()
            .iter()
            .enumerate()
            .filter(|(_, screen)| screen.is_available())
            .min_by_key(|(_, screen)| {
                (
                    screen.anchored().is_some(),
                    screen.role() != OutputRole::Center,
                    Some(screen.id()) != self.last_side,
                )
            })
            .map(|(index, _)| index);
        self.migrate(removed, fallback.unwrap_or(self.screens.len() - 1));
        if self.last_side == Some(output) {
            self.last_side = None;
        }
        self.asked.retain(|(_, asked_out)| *asked_out != output);
        self.forget_over_game();
        self.keep_game_focused(game);
        Ok(fallback.map(|index| self.screens[index].id()))
    }

    fn restore_parked(&mut self, target: usize) {
        let parked = self.screens.last_mut().expect("the desk has parking space");
        let mut empty = Screen::new(*parked.info());
        empty.set_available(false);
        let parked = std::mem::replace(parked, empty);
        self.migrate(parked, target);
    }

    fn migrate(&mut self, from: Screen, target: usize) {
        for &id in from.windows() {
            self.screens[target].push(id);
        }
        for window in from.floating() {
            let parent_output = self.windows[&window.id]
                .parent
                .and_then(|parent| self.locate(parent))
                .map(|(index, _)| index)
                .filter(|index| self.screens[*index].is_available());
            let screen = &mut self.screens[parent_output.unwrap_or(target)];
            let rect = if screen.is_available() {
                window.rect.clamped_to(screen.floating_area(&self.metrics))
            } else {
                window.rect
            };
            screen.push_floating(window.id, rect);
        }
    }

    fn keep_game_focused(&mut self, game: Option<WindowId>) {
        if let Some(game) = game.filter(|id| self.window_has_output(*id)) {
            self.focus_order.retain(|id| *id != game);
            self.focus_order.push(game);
        }
    }

    /// Reassigns each output's role (for instance when `[outputs]` is
    /// reloaded at runtime). Keeps every window on its output.
    pub fn set_output_roles(&mut self, roles: &[(OutputId, OutputRole)]) -> Result<(), ModelError> {
        let mut seen_ids = Vec::with_capacity(roles.len());
        let mut next_roles: Vec<OutputRole> = self.screens().iter().map(Screen::role).collect();
        for &(output, role) in roles {
            let index = self.screen_index(output)?;
            if seen_ids.contains(&output) {
                return Err(ModelError::DuplicateOutput(output));
            }
            seen_ids.push(output);
            next_roles[index] = role;
        }
        for (i, &role) in next_roles.iter().enumerate() {
            if next_roles[i + 1..].contains(&role) {
                return Err(ModelError::DuplicateRole(role));
            }
        }
        for (screen, role) in self.screens.iter_mut().zip(next_roles) {
            screen.set_role(role);
        }
        if self.last_side.is_some_and(|id| {
            self.screen(id)
                .is_some_and(|screen| !screen.role().is_side())
        }) {
            self.last_side = None;
        }
        Ok(())
    }

    /// A panel of the shell takes (or gives back) room along the edges of an
    /// output: windows keep out of it.
    pub fn set_reserved(&mut self, output: OutputId, reserved: Insets) -> Result<(), ModelError> {
        let index = self.screen_index(output)?;
        self.screens[index].set_reserved(reserved, &self.metrics);
        Ok(())
    }

    /// Gives the focus to a window, showing it on its screen or raising it.
    pub fn focus(&mut self, id: WindowId) -> Result<(), ModelError> {
        let (index, _) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        self.available_index(self.screens[index].id())?;
        self.mark_focused(id);
        Ok(())
    }

    /// An application asks to be brought forward (its tray icon, a second
    /// launch, a notification): the window shows, minimized or behind
    /// another, and takes the focus. While a game is being played, the game
    /// keeps it, and the window is next in line, as one that opens then.
    pub fn activate(&mut self, id: WindowId) -> Result<(), ModelError> {
        let (index, _) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        self.available_index(self.screens[index].id())?;
        let game = self.game_in_play().and_then(|_| self.focused());
        self.mark_focused(id);
        if let Some(game) = game.filter(|game| *game != id) {
            self.focus_order.retain(|window| *window != game);
            self.focus_order.push(game);
        }
        Ok(())
    }

    /// The user acted on `output` (pointer, click). Only side screens are
    /// recorded: rule 7 sends new windows to the one used last.
    pub fn note_output_used(&mut self, output: OutputId) {
        if self
            .screen(output)
            .is_some_and(|screen| screen.is_available() && screen.role().is_side())
        {
            self.last_side = Some(output);
        }
    }

    /// Moves `id` to `target` screen (teleportation). If already on
    /// `target`, unminimizes and focuses it. On a different screen,
    /// refuses if `target` is anchored by another window, otherwise moves
    /// `id` onto `target` and focuses it; the source screen shows the
    /// window focused before it there, if any. A floating window keeps
    /// floating.
    pub fn move_to_screen(&mut self, id: WindowId, target: OutputId) -> Result<(), ModelError> {
        let (src_idx, spot) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        let dst_idx = self.available_index(target)?;
        if src_idx == dst_idx {
            return self.bring(id);
        }
        if self.stays_put(id) {
            return Err(ModelError::Game(id));
        }
        self.ensure_not_anchored(dst_idx)?;

        self.screens[src_idx].remove(id);
        match spot {
            Spot::Maximized => self.screens[dst_idx].push(id),
            Spot::Floating(rect) => {
                let area = self.screens[dst_idx].floating_area(&self.metrics);
                self.screens[dst_idx].push_floating(id, rect.clamped_to(area));
            }
        }
        self.minimized.retain(|window| *window != id);
        self.forget_over_game();
        self.mark_focused(id);
        Ok(())
    }

    /// Hides a window until it is restored or shown again. Its screen shows
    /// the window focused before it there, which takes the focus the
    /// hidden one had, else the window focused before does.
    pub fn minimize(&mut self, id: WindowId) -> Result<(), ModelError> {
        let (index, spot) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        self.ensure_not_anchored(index)?;
        let was_focused = self.focused() == Some(id);
        if !self.minimized.contains(&id) {
            self.minimized.push(id);
        }
        if was_focused {
            self.focus_successor(index, spot);
        }
        Ok(())
    }

    /// Brings back the window minimized last, focused, where it was.
    pub fn restore_last(&mut self) -> Option<WindowId> {
        let index = self
            .minimized
            .iter()
            .rposition(|id| self.window_has_output(*id))?;
        let id = self.minimized.remove(index);
        self.mark_focused(id);
        Some(id)
    }

    /// A window entered or left fullscreen on the screen it is on. While
    /// anchored, it covers its whole output and no shell gesture applies to
    /// that screen.
    pub fn set_anchored(&mut self, id: WindowId, anchored: bool) -> Result<(), ModelError> {
        if anchored {
            return self.set_fullscreen(id, None);
        }
        let (screen, _) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        if self.screens[screen].anchored() == Some(id) {
            self.screens[screen].set_anchored(None);
            self.forget_over_game();
        }
        Ok(())
    }

    /// Windows only stay over a game while there is one.
    fn forget_over_game(&mut self) {
        let screens = &self.screens;
        self.over_game.retain(|id| {
            screens.iter().any(|screen| {
                screen.anchored().is_some_and(|game| game != *id) && screen.contains(*id)
            })
        });
    }

    /// A window goes fullscreen on `output`, or on its own screen when it
    /// names none: that screen is anchored, and the window takes the focus.
    ///
    /// A window sent to another screen stays there once it leaves
    /// fullscreen, as it was: over the whole screen, or floating. A window
    /// that already anchored the target screen gives it up.
    pub fn set_fullscreen(
        &mut self,
        id: WindowId,
        output: Option<OutputId>,
    ) -> Result<(), ModelError> {
        let (from, spot) = self.locate(id).ok_or(ModelError::UnknownWindow(id))?;
        self.available_index(self.screens[from].id())?;
        let to = match output {
            Some(output) => self.available_index(output)?,
            None => from,
        };
        // A window of the game (a web page it opens) never takes its screen
        // from it: the game would be left fullscreen on a screen no longer
        // anchored. It stays floating over the game.
        let app = self.windows.get(&id).and_then(|record| record.app.as_ref());
        let game = self.screens[to].anchored().filter(|game| *game != id);
        if let Some(game) = game {
            let same_app = app.is_some_and(|app| self.anchoring_window_of(app) == Some(game));
            if same_app || self.of_game.get(&id) == Some(&game) {
                return Err(ModelError::Anchored(self.screens[to].id()));
            }
        }
        if to != from {
            self.screens[from].remove(id);
            match spot {
                Spot::Maximized => self.screens[to].push(id),
                Spot::Floating(rect) => {
                    let rect = self.opening_rect(to, Some(rect.size()));
                    self.screens[to].push_floating(id, rect);
                }
            }
        }
        self.screens[to].set_anchored(Some(id));
        self.mark_focused(id);
        self.forget_over_game();
        // What the game opened comes back over it.
        let screen = &self.screens[to];
        for (window, _) in self.of_game.iter().filter(|(_, game)| **game == id) {
            if screen.contains(*window) && !self.over_game.contains(window) {
                self.over_game.push(*window);
            }
        }
        Ok(())
    }

    /// The fullscreen window the user means when asking to put "the game"
    /// back in a window: the focused one, else the one of the screen the
    /// pointer is on, else the first one found, center first.
    pub fn game_to_release(&self, cursor: OutputId) -> Option<WindowId> {
        let anchors = |screen: &Screen| screen.is_available().then(|| screen.anchored()).flatten();
        let focused = self.focused().filter(|id| {
            self.screens
                .iter()
                .any(|screen| anchors(screen) == Some(*id))
        });
        let under_cursor = || self.screen(cursor).and_then(anchors);
        let any = || {
            let center = self
                .screens
                .iter()
                .filter(|screen| screen.role() == OutputRole::Center);
            center.chain(&self.screens).find_map(anchors)
        };
        focused.or_else(under_cursor).or_else(any)
    }

    /// The screen of the game being played: the one anchored by the window
    /// that has the focus.
    pub fn game_in_play(&self) -> Option<OutputId> {
        let focused = self.focused()?;
        let screen = self
            .screens
            .iter()
            .find(|screen| screen.anchored() == Some(focused))?;
        Some(screen.id())
    }

    /// Where `dragged` can be moved by dragging its title bar: every other
    /// screen no game holds, filling its usable area.
    ///
    /// Empty for floating windows, which move freely, and for a game,
    /// which stays on its screen.
    pub fn screen_drop_zones(&self, dragged: WindowId) -> Vec<ScreenDropZone> {
        let Some((src_idx, spot)) = self.locate(dragged) else {
            return Vec::new();
        };
        if matches!(spot, Spot::Floating(_)) || self.stays_put(dragged) {
            return Vec::new();
        }
        let src_output = self.screens[src_idx].id();
        self.screens
            .iter()
            .filter(|screen| {
                screen.is_available() && screen.id() != src_output && screen.anchored().is_none()
            })
            .map(|screen| ScreenDropZone {
                output: screen.id(),
                rect: screen.info().usable(),
            })
            .collect()
    }

    /// Says whether a window draws its own title bar.
    pub fn set_own_titlebar(&mut self, id: WindowId, own: bool) -> Result<(), ModelError> {
        let record = self
            .windows
            .get_mut(&id)
            .ok_or(ModelError::UnknownWindow(id))?;
        record.own_titlebar = own;
        Ok(())
    }

    /// Every window with its geometry, screen by screen, bottom to top.
    pub fn arrangement(&self) -> Vec<WindowGeometry> {
        let mut arrangement = Vec::with_capacity(self.windows.len());
        let focused = self.focused();
        for screen in &self.screens {
            let mut on_top = None;
            // Over the game: what the user brought there.
            let mut above = Vec::new();
            let mut add = |geometry: WindowGeometry| {
                if geometry.anchored {
                    on_top = Some(geometry);
                } else if self.over_game.contains(&geometry.id) {
                    above.push(geometry);
                } else {
                    arrangement.push(geometry);
                }
            };

            let shown = self.shown_on(screen);
            let usable = screen.info().usable();
            for id in screen.windows() {
                let shown = shown == Some(*id);
                add(self.geometry(screen, *id, usable, shown, false, focused));
            }
            for window in screen.floating() {
                add(self.geometry(screen, window.id, window.rect, true, true, focused));
            }
            arrangement.extend(on_top);
            arrangement.extend(above);
        }
        arrangement
    }

    fn geometry(
        &self,
        screen: &Screen,
        id: WindowId,
        frame: Rect,
        shown: bool,
        floating: bool,
        focused: Option<WindowId>,
    ) -> WindowGeometry {
        let anchored = screen.anchored() == Some(id);
        let minimized = self.minimized.contains(&id);
        let own_titlebar = self
            .windows
            .get(&id)
            .is_some_and(|record| record.own_titlebar);
        let (frame, titlebar, client) = if anchored {
            let bounds = screen.info().bounds();
            (bounds, None, bounds)
        } else if own_titlebar {
            // The client draws its bar itself: the whole frame is its own.
            (frame, None, frame)
        } else {
            let (titlebar, client) = frame.split_rows(self.metrics.titlebar_height, 0);
            (frame, Some(titlebar), client)
        };
        WindowGeometry {
            id,
            output: screen.id(),
            frame,
            titlebar,
            client,
            visible: screen.is_available()
                && (anchored
                    || (shown
                        && !minimized
                        && (screen.anchored().is_none() || self.over_game.contains(&id)))),
            focused: focused == Some(id),
            floating,
            maximized: !anchored && !floating,
            anchored,
            minimized,
        }
    }

    fn screen_index(&self, output: OutputId) -> Result<usize, ModelError> {
        self.screens()
            .iter()
            .position(|screen| screen.id() == output)
            .ok_or(ModelError::UnknownOutput(output))
    }

    fn available_index(&self, output: OutputId) -> Result<usize, ModelError> {
        if output == PARKED {
            return Err(ModelError::UnavailableOutput(output));
        }
        let index = self.screen_index(output)?;
        self.screens[index]
            .is_available()
            .then_some(index)
            .ok_or(ModelError::UnavailableOutput(output))
    }

    fn locate(&self, id: WindowId) -> Option<(usize, Spot)> {
        self.screens.iter().enumerate().find_map(|(index, screen)| {
            let maximized = screen.windows().contains(&id).then_some(Spot::Maximized);
            let spot = maximized.or_else(|| screen.floating_rect(id).map(Spot::Floating))?;
            Some((index, spot))
        })
    }

    /// Replace the extra Wayland app IDs and X11 classes treated as games.
    pub fn set_extra_games(&mut self, games: Vec<AppKey>) {
        self.extra_games = games;
    }

    fn is_game(&self, app: &AppKey) -> bool {
        app.is_game() || self.extra_games.iter().any(|game| game.same_app(app))
    }

    /// A game is never sent to another screen by the shell: it anchors
    /// its screen, or its application is a game. Moving one breaks its
    /// display mode (resolution, direct scanout, VRR).
    fn stays_put(&self, id: WindowId) -> bool {
        let anchors = self
            .screens
            .iter()
            .any(|screen| screen.anchored() == Some(id));
        let record = self.windows.get(&id);
        anchors
            || record
                .and_then(|record| record.app.as_ref())
                .is_some_and(|app| self.is_game(app))
    }

    /// The window of `app` that anchors a screen, if any.
    fn anchoring_window_of(&self, app: &AppKey) -> Option<WindowId> {
        self.screens
            .iter()
            .filter(|screen| screen.is_available())
            .filter_map(Screen::anchored)
            .find(|game| {
                let record = self.windows.get(game);
                record
                    .and_then(|record| record.app.as_ref())
                    .is_some_and(|other| other.same_app(app))
            })
    }

    fn ensure_not_anchored(&self, screen: usize) -> Result<(), ModelError> {
        let screen = &self.screens[screen];
        match screen.anchored() {
            Some(_) => Err(ModelError::Anchored(screen.id())),
            None => Ok(()),
        }
    }

    /// The screen a panel that names none opens on (a password asked by
    /// polkit): the one a window would open on, never in front of a game
    /// while another screen is free (rule 7).
    pub fn opening_screen(&self, cursor: OutputId) -> Result<OutputId, ModelError> {
        let cursor = self.available_index(cursor)?;
        Ok(self.screens[self.opening_screen_index(cursor)].id())
    }

    /// The screen a window opens on: the cursor's, or, while a game holds
    /// the center or the cursor's screen, the side screen used last (rule 7).
    fn opening_screen_index(&self, cursor: usize) -> usize {
        let is_free = |screen: &Screen| screen.is_available() && screen.anchored().is_none();
        if self.screens[cursor].id() == PARKED {
            return cursor;
        }
        let game_at_center = self.screens.iter().any(|screen| {
            screen.role() == OutputRole::Center && screen.is_available() && !is_free(screen)
        });
        if !game_at_center && is_free(&self.screens[cursor]) {
            return cursor;
        }

        let position = |wanted: &dyn Fn(&Screen) -> bool| {
            self.screens
                .iter()
                .position(|screen| is_free(screen) && wanted(screen))
        };
        position(&|screen| Some(screen.id()) == self.last_side)
            .or_else(|| position(&|screen| screen.role().is_side()))
            .or_else(|| position(&|_| true))
            .unwrap_or(cursor)
    }

    /// Where a window opens floating on a screen: centered, at `preferred`
    /// size when it fits.
    fn opening_rect(&self, screen: usize, preferred: Option<Size>) -> Rect {
        self.opening_rect_over(screen, preferred, None)
    }

    /// Where a window opens floating on a screen: centered on `parent` (the
    /// window a dialog belongs to) when it is on that screen, else on the
    /// screen, at `preferred` size when it fits. A floating window already
    /// centered there moves it down and to the right, so that the new one
    /// never hides it; the parent itself does not count.
    ///
    /// Centers are compared, not corners: a client that then chooses its own
    /// size stays centered where it opened.
    fn opening_rect_over(
        &self,
        screen: usize,
        preferred: Option<Size>,
        parent: Option<WindowId>,
    ) -> Rect {
        /// How far each window opened at the same place is moved from the
        /// one before.
        const CASCADE: i32 = 32;
        /// Past this many, windows pile up where the cascade stopped.
        const STEPS: usize = 12;

        let area = self.screens[screen].floating_area(&self.metrics);
        let size = preferred.unwrap_or(Size::new(area.w * 3 / 5, area.h * 7 / 10));
        let size = Size::new(
            size.w.clamp(1, area.w.max(1)),
            size.h.clamp(1, area.h.max(1)),
        );
        let over = parent.and_then(|parent| self.frame_on(screen, parent));
        let mut rect = Rect::centered(size, over.unwrap_or(area)).clamped_to(area);
        let center = |rect: Rect| (rect.x + rect.w / 2, rect.y + rect.h / 2);
        let others = self.screens[screen].floating().iter();
        let others: Vec<Rect> = others
            .filter(|window| Some(window.id) != parent)
            .map(|window| window.rect)
            .collect();
        for _ in 0..STEPS {
            let (x, y) = center(rect);
            let taken = others.iter().any(|other| {
                let (ox, oy) = center(*other);
                (x - ox).abs() < CASCADE / 2 && (y - oy).abs() < CASCADE / 2
            });
            let next = rect.translated(Point::new(CASCADE, CASCADE));
            if !taken || next.right() > area.right() || next.bottom() > area.bottom() {
                break;
            }
            rect = next;
        }
        rect
    }

    /// The frame of `id`, relative to its screen, if it is on `screen`.
    fn frame_on(&self, screen: usize, id: WindowId) -> Option<Rect> {
        let screen = &self.screens[screen];
        if screen.windows().contains(&id) {
            return Some(screen.info().usable());
        }
        screen.floating_rect(id)
    }

    /// Records `id` as focused, which shows it on its screen or raises it,
    /// and notes its side screen as used. `id` must be a known window.
    fn mark_focused(&mut self, id: WindowId) {
        self.focus_order.retain(|window| *window != id);
        self.focus_order.push(id);
        self.minimized.retain(|window| *window != id);
        // The game is back in front of what was brought over it.
        if let Some(screen) = self
            .screens
            .iter()
            .find(|screen| screen.anchored() == Some(id))
        {
            let of_game = &self.of_game;
            self.over_game
                .retain(|window| !screen.contains(*window) || of_game.get(window) == Some(&id));
        }

        if let Some((index, spot)) = self.locate(id) {
            let screen = &mut self.screens[index];
            if let Spot::Floating(_) = spot {
                screen.raise(id);
            }
            if screen.is_available() && screen.role().is_side() {
                self.last_side = Some(screen.id());
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn check_invariants(&self) -> Result<(), String> {
        let mut seen_outputs = Vec::with_capacity(self.screens.len());
        let mut seen_roles = Vec::with_capacity(self.screens.len());
        let mut seen = BTreeMap::new();
        for screen in &self.screens {
            let output = screen.id();
            if seen_outputs.contains(&output) {
                return Err(format!("duplicate output {output:?}"));
            }
            if output != PARKED && seen_roles.contains(&screen.role()) {
                return Err(format!("duplicate role {:?}", screen.role()));
            }
            seen_outputs.push(output);
            seen_roles.push(screen.role());
            let area = screen.floating_area(&self.metrics);
            for window in screen.floating() {
                if window.rect.is_empty()
                    || (output != PARKED && window.rect != window.rect.clamped_to(area))
                {
                    return Err(format!("{:?} floats outside {output:?}", window.id));
                }
            }
            if screen.anchored().is_some_and(|id| !screen.contains(id)) {
                return Err(format!(
                    "{output:?} is anchored by a window it does not hold"
                ));
            }
            for id in screen.all_windows() {
                *seen.entry(id).or_insert(0) += 1;
            }
        }

        if seen.values().any(|count| *count != 1) {
            return Err("a window is in several places".into());
        }
        if !seen.keys().eq(self.windows.keys()) {
            return Err("screens and records disagree on which windows exist".into());
        }
        let mut order = self.focus_order.clone();
        order.sort();
        if !order.iter().eq(self.windows.keys()) {
            return Err("the focus order does not hold every window once".into());
        }

        let mut hidden = self.minimized.clone();
        hidden.sort();
        hidden.dedup();
        if hidden.len() != self.minimized.len()
            || hidden.iter().any(|id| !self.windows.contains_key(id))
        {
            return Err("the minimized windows are not a set of known windows".into());
        }

        if self.over_game.iter().any(|id| {
            !self.screens.iter().any(|screen| {
                screen.anchored().is_some_and(|game| game != *id) && screen.contains(*id)
            })
        }) {
            return Err("over_game holds a window without an anchoring game on its screen".into());
        }

        let arrangement = self.arrangement();
        for screen in &self.screens {
            let shown = arrangement
                .iter()
                .filter(|g| g.output == screen.id() && g.maximized && g.visible)
                .count();
            if shown > 1 {
                return Err(format!("{:?} shows {shown} windows at once", screen.id()));
            }
        }
        let focused: Vec<_> = arrangement.iter().filter(|g| g.focused).collect();
        let hidden = |id: &WindowId| {
            !self.window_has_output(*id) || self.minimized.contains(id) || self.under_a_game(*id)
        };
        match focused.as_slice() {
            [] if self.windows.keys().all(hidden) => {}
            [one] => {
                if !one.visible {
                    return Err(format!("focused {:?} cannot be seen", one.id));
                }
            }
            _ => return Err(format!("{} windows are focused", focused.len())),
        }
        Ok(())
    }
}
