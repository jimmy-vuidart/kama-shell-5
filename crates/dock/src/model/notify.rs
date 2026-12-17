//! Session notification queue: history, replace, toasts, and do-not-disturb.
//! Pure logic; D-Bus and drawing live elsewhere.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use coquille_model::OutputRole;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::Side;

/// Client timeout omitted (`-1`): hide the toast after this many milliseconds.
pub const DEFAULT_EXPIRE_MS: u32 = 5_000;
/// Newest toasts kept on screen; the rest stay in history.
pub const MAX_VISIBLE: usize = 3;
const MAX_SUMMARY: usize = 512;
const MAX_BODY: usize = 4_096;
const MAX_APP: usize = 256;
const MAX_ACTION: usize = 128;
const MAX_ACTIONS: usize = 8;
const MAX_ICON_STR: usize = 512;
const MAX_HISTORY: usize = 200;
/// Pixel budget for `image-data` (and similar) payloads.
pub const MAX_IMAGE_PIXELS: u32 = 512 * 512;
/// Maximum edge (px) kept in memory for decoded `image-data` notification icons.
const MAX_STORED_ICON_SIDE: u32 = 64;

/// How a notification was closed, as `org.freedesktop.Notifications` reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CloseReason {
    Expired = 1,
    Dismissed = 2,
    Requested = 3,
}

impl CloseReason {
    pub const fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Where the icon comes from.
#[derive(Debug, Clone)]
pub enum Icon {
    /// Freedesktop icon name or a path the client sent as `app_icon`.
    Named(String),
    /// A file path from `image-path` / `image_path`.
    File(String),
    /// Decoded `image-data` (RGBA8) with a cached `iced` handle.
    Pixels {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        handle: Box<iced::widget::image::Handle>,
    },
}

impl Icon {
    pub fn pixels(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        let handle = Box::new(iced::widget::image::Handle::from_rgba(
            width,
            height,
            rgba.clone(),
        ));
        Self::Pixels {
            width,
            height,
            rgba,
            handle,
        }
    }
}

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Named(a), Self::Named(b)) | (Self::File(a), Self::File(b)) => a == b,
            (
                Self::Pixels {
                    width: aw,
                    height: ah,
                    rgba: ar,
                    ..
                },
                Self::Pixels {
                    width: bw,
                    height: bh,
                    rgba: br,
                    ..
                },
            ) => aw == bw && ah == bh && ar == br,
            _ => false,
        }
    }
}

impl Eq for Icon {}

/// One notification, as the dock stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    /// Precomputed plain-text version of [`Self::body`], populated by
    /// [`Self::sanitize`] so views do not re-parse markup on every frame.
    pub plain_body: String,
    pub icon: Option<Icon>,
    /// `(key, label)` pairs; `default` is the body click.
    pub actions: Vec<(String, String)>,
    /// `None` means sticky (timeout 0).
    pub expire_ms: Option<u32>,
    pub image: Option<Icon>,
    /// When the notice was received, in UTC seconds since the epoch.
    pub received: i64,
    /// The `desktop-entry` hint: the application, as its `.desktop` file
    /// names it.
    pub desktop_entry: Option<String>,
    /// The `transient` hint: gone with its toast, never kept in history.
    pub transient: bool,
    /// The `resident` hint: invoking an action does not close it.
    pub resident: bool,
    /// Bypasses user "Do not disturb" (still suppressed while a game anchors a
    /// screen). Used for the dock's own critical battery warning.
    pub critical: bool,
}

fn sanitize_icon(icon: Icon) -> Option<Icon> {
    match icon {
        Icon::Named(name) => {
            let clipped = clip(&name, MAX_ICON_STR);
            (!clipped.is_empty()).then_some(Icon::Named(clipped))
        }
        Icon::File(path) => {
            if path.contains('\0') {
                return None;
            }
            let clipped = clip(&path, MAX_ICON_STR);
            (!clipped.is_empty()).then_some(Icon::File(clipped))
        }
        pixels @ Icon::Pixels { .. } => Some(pixels),
    }
}

impl Notice {
    pub fn sanitize(mut self) -> Self {
        self.app = clip(&self.app, MAX_APP);
        self.desktop_entry = self
            .desktop_entry
            .map(|entry| clip(&entry, MAX_APP))
            .filter(|entry| !entry.is_empty());
        self.summary = clip(&self.summary, MAX_SUMMARY);
        self.body = sanitize_markup(&clip(&self.body, MAX_BODY));
        self.plain_body = plain_text(&self.body);
        self.icon = self.icon.and_then(sanitize_icon);
        self.image = self.image.and_then(sanitize_icon);
        self.actions = self
            .actions
            .into_iter()
            .map(|(key, label)| (clip(&key, MAX_ACTION), clip(&label, MAX_ACTION)))
            .filter(|(key, _)| !key.is_empty())
            .take(MAX_ACTIONS)
            .collect();
        self
    }

    /// Case-insensitive match against `desktop_entry` (or its last `.`-segment) or `app`.
    #[allow(dead_code)]
    pub fn matches_app(&self, names: &[String]) -> bool {
        names.iter().filter(|n| !n.is_empty()).any(|name| {
            let matches_app = !self.app.is_empty() && self.app.eq_ignore_ascii_case(name);
            let matches_desktop = self.desktop_entry.as_deref().is_some_and(|entry| {
                entry.eq_ignore_ascii_case(name)
                    || entry
                        .rsplit('.')
                        .next()
                        .is_some_and(|last| !last.is_empty() && last.eq_ignore_ascii_case(name))
            });
            matches_app || matches_desktop
        })
    }
}

/// Whether a newly ingested notice should show a toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastDecision {
    Shown,
    HistoryOnly,
    Replaced { id: u32 },
}

/// In-memory session notifications.
///
/// The server advertises `persistence`: a notice stays open, in history,
/// once its toast is gone, until the user acts on it or dismisses it, or
/// the application closes it. History therefore only holds open notices,
/// and closing one removes it.
#[derive(Debug, Clone, Default)]
pub struct NotifyState {
    /// Newest first.
    pub history: Vec<Notice>,
    pub visible: Vec<u32>,
    pub user_dnd: bool,
    next_id: u32,
    shown_at: HashMap<u32, Instant>,
    unread: HashSet<u32>,
}

impl NotifyState {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            ..Self::default()
        }
    }

    pub fn effective_dnd(&self, any_anchored: bool) -> bool {
        self.user_dnd || any_anchored
    }

    /// First bar still on a non-anchored screen, left → center → right.
    pub fn toast_bar(
        &self,
        bars: &[(OutputRole, Side)],
        anchored: &[OutputRole],
    ) -> Option<(OutputRole, Side)> {
        let order = [OutputRole::Left, OutputRole::Center, OutputRole::Right];
        for role in order {
            if anchored.contains(&role) {
                continue;
            }
            if let Some((_, side)) = bars.iter().find(|(bar, _)| *bar == role) {
                return Some((role, *side));
            }
        }
        None
    }

    pub fn ingest(
        &mut self,
        mut notice: Notice,
        bars: &[(OutputRole, Side)],
        anchored: &[OutputRole],
    ) -> ToastDecision {
        notice = notice.sanitize();
        let replacing = notice.id != 0 && self.history.iter().any(|known| known.id == notice.id);
        if notice.id == 0 {
            notice.id = self.allocate();
        } else if notice.id < u32::MAX {
            self.next_id = self.next_id.max(notice.id + 1);
        }
        let id = notice.id;
        let transient = notice.transient;
        let critical = notice.critical;
        let any_anchored = !anchored.is_empty();
        let dnd_blocked = any_anchored || (self.user_dnd && !critical);
        let show = !dnd_blocked && self.toast_bar(bars, anchored).is_some();

        if transient && !show {
            if replacing {
                self.close(id);
            }
            return ToastDecision::HistoryOnly;
        }

        if replacing {
            self.history.retain(|known| known.id != id);
        }
        self.history.insert(0, notice);
        self.history.truncate(MAX_HISTORY);
        if !transient {
            self.unread.insert(id);
        } else {
            self.unread.remove(&id);
        }
        self.unread
            .retain(|unread_id| self.history.iter().any(|n| n.id == *unread_id));

        self.visible.retain(|visible| *visible != id);
        self.shown_at.remove(&id);
        if show {
            self.visible.insert(0, id);
            if self.visible.len() > MAX_VISIBLE {
                for evicted in self.visible.drain(MAX_VISIBLE..) {
                    self.shown_at.remove(&evicted);
                    if self.history.iter().any(|n| n.id == evicted && n.transient) {
                        self.history.retain(|n| n.id != evicted);
                        self.unread.remove(&evicted);
                    }
                }
            }
            self.shown_at.insert(id, Instant::now());
            let kept: HashSet<_> = self.visible.iter().copied().collect();
            self.shown_at.retain(|shown, _| kept.contains(shown));
            if replacing {
                ToastDecision::Replaced { id }
            } else {
                ToastDecision::Shown
            }
        } else {
            ToastDecision::HistoryOnly
        }
    }

    /// Hides a toast; the line stays in history (session persistence).
    pub fn hide(&mut self, id: u32) -> bool {
        let before = self.visible.len();
        self.visible.retain(|visible| *visible != id);
        self.shown_at.remove(&id);
        before != self.visible.len()
    }

    /// Drops every toast without closing non-transient notices (anchored screen).
    pub fn hide_toasts(&mut self) {
        for id in self.visible.drain(..) {
            if self.history.iter().any(|n| n.id == id && n.transient) {
                self.history.retain(|n| n.id != id);
                self.unread.remove(&id);
            }
        }
        self.shown_at.clear();
    }

    /// Drops non-critical toasts while keeping critical ones visible (user DND).
    pub fn hide_non_critical_toasts(&mut self) {
        let history = &self.history;
        let mut hidden = Vec::new();
        self.visible.retain(|id| {
            let keep = history.iter().any(|n| n.id == *id && n.critical);
            if !keep {
                hidden.push(*id);
            }
            keep
        });
        for id in hidden {
            self.shown_at.remove(&id);
            if self.history.iter().any(|n| n.id == id && n.transient) {
                self.history.retain(|n| n.id != id);
                self.unread.remove(&id);
            }
        }
    }

    /// Visible notices, newest first.
    pub fn visible_notices(&self) -> Vec<&Notice> {
        self.visible
            .iter()
            .filter_map(|id| self.notice(*id))
            .collect()
    }

    #[cfg(test)]
    pub fn shown_at(&self, id: u32) -> Option<Instant> {
        self.shown_at.get(&id).copied()
    }

    /// Toasts whose timeout has elapsed. Sticky notices (`expire_ms` none) never appear.
    pub fn expire_due(&self, now: Instant) -> Vec<u32> {
        self.visible
            .iter()
            .copied()
            .filter(|id| {
                let Some(notice) = self.notice(*id) else {
                    return false;
                };
                let Some(ms) = notice.expire_ms else {
                    return false;
                };
                let Some(shown) = self.shown_at.get(id) else {
                    return false;
                };
                now.saturating_duration_since(*shown) >= Duration::from_millis(u64::from(ms))
            })
            .collect()
    }

    /// When the next visible toast is due to expire, by the same rules as
    /// [`Self::expire_due`]: none when every toast on screen is sticky (or
    /// none is shown), so nothing needs to wake up.
    pub fn next_expiry(&self) -> Option<Instant> {
        self.visible
            .iter()
            .filter_map(|id| {
                let ms = self.notice(*id)?.expire_ms?;
                let shown = self.shown_at.get(id)?;
                Some(*shown + Duration::from_millis(u64::from(ms)))
            })
            .min()
    }

    /// Hides the toasts whose time is up. Their notices stay open in
    /// history, except transient ones: those are closed, and their ids
    /// returned to emit `Expired`.
    pub fn expire(&mut self, now: Instant) -> Vec<u32> {
        let mut closed = Vec::new();
        for id in self.expire_due(now) {
            if self.notice(id).is_some_and(|notice| notice.transient) {
                self.close(id);
                closed.push(id);
            } else {
                self.hide(id);
            }
        }
        closed
    }

    /// Closes an open notification: its toast and its line in history go.
    /// `false` when it was not open (already closed, or never known), so a
    /// close is only ever signalled once.
    pub fn close(&mut self, id: u32) -> bool {
        let had = self.history.iter().any(|notice| notice.id == id);
        self.history.retain(|notice| notice.id != id);
        self.unread.remove(&id);
        self.hide(id);
        had
    }

    /// Closes every notification; returns the ids that were open.
    pub fn clear(&mut self) -> Vec<u32> {
        let ids = self.history.iter().map(|notice| notice.id).collect();
        self.history.clear();
        self.visible.clear();
        self.shown_at.clear();
        self.unread.clear();
        ids
    }

    #[allow(dead_code)]
    pub fn is_unread(&self, id: u32) -> bool {
        self.unread.contains(&id)
    }

    #[allow(dead_code)]
    pub fn mark_read(&mut self, id: u32) -> bool {
        self.unread.remove(&id)
    }

    #[allow(dead_code)]
    pub fn unread_count(&self) -> usize {
        self.unread.len()
    }

    #[allow(dead_code)]
    pub fn visible_unread_count(&self, any_anchored: bool) -> usize {
        if self.effective_dnd(any_anchored) {
            0
        } else {
            self.unread.len()
        }
    }

    #[allow(dead_code)]
    pub fn mark_app_read(&mut self, names: &[String]) -> usize {
        let mut changed = 0;
        for notice in &self.history {
            if notice.matches_app(names) && self.unread.remove(&notice.id) {
                changed += 1;
            }
        }
        changed
    }

    #[allow(dead_code)]
    pub fn unread_for_app(&self, names: &[String], any_anchored: bool) -> usize {
        if self.effective_dnd(any_anchored) {
            return 0;
        }
        self.history
            .iter()
            .filter(|notice| self.is_unread(notice.id) && notice.matches_app(names))
            .count()
    }

    pub fn notice(&self, id: u32) -> Option<&Notice> {
        self.history.iter().find(|notice| notice.id == id)
    }

    fn allocate(&mut self) -> u32 {
        let mut candidate = if self.next_id == 0 { 1 } else { self.next_id };
        for _ in 0..=(self.history.len() + 1) {
            if candidate != 0 && !self.history.iter().any(|n| n.id == candidate) {
                let next = candidate.wrapping_add(1);
                self.next_id = if next == 0 { 1 } else { next };
                return candidate;
            }
            candidate = candidate.wrapping_add(1);
            if candidate == 0 {
                candidate = 1;
            }
        }
        candidate
    }
}

/// Toasts are capsules of liquid glass in the bottom corner of the screen,
/// beside its side bar. They pile up from that corner.
pub const TOAST_WIDTH: u32 = 360;
/// Between two capsules.
pub const TOAST_GAP: u32 = 8;
/// From the screen's edges: the dock's own margin.
pub const TOAST_EDGE: u32 = 8;
/// Room left around the pile, inside the surface, for its shadow.
pub const TOAST_SHADOW: u32 = 24;

/// Which bottom corner of the screen the pile sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastAnchor {
    BottomLeft,
    BottomRight,
}

/// The overlay: its size, its corner, and where the pile is inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToastGeometry {
    pub width: u32,
    pub height: u32,
    pub anchor: ToastAnchor,
    /// Room around the pile (`top, right, bottom, left`): the screen's
    /// margin on the corner's sides, the shadow's on the others.
    pub padding: (u32, u32, u32, u32),
    /// The pile itself (`x, y, width, height`): what takes the pointer.
    pub pile: (u32, u32, u32, u32),
}

/// The overlay holding `count` capsules `thickness` high, in the bottom
/// corner beside the side bar on `side`.
pub fn toast_geometry(side: Side, count: usize, thickness: u32) -> ToastGeometry {
    let count = count.clamp(1, MAX_VISIBLE) as u32;
    let pile_height = thickness * count + TOAST_GAP * (count - 1);
    let anchor = match side {
        Side::Left => ToastAnchor::BottomLeft,
        Side::Right => ToastAnchor::BottomRight,
    };
    let (left, right) = match anchor {
        ToastAnchor::BottomLeft => (TOAST_EDGE, TOAST_SHADOW),
        ToastAnchor::BottomRight => (TOAST_SHADOW, TOAST_EDGE),
    };
    let (top, bottom) = (TOAST_SHADOW, TOAST_EDGE);
    ToastGeometry {
        width: left + TOAST_WIDTH + right,
        height: top + pile_height + bottom,
        anchor,
        padding: (top, right, bottom, left),
        pile: (left, top, TOAST_WIDTH, pile_height),
    }
}

/// What `sync_toasts` should do to the overlay surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastSurfacePlan {
    Keep,
    Resize { size: (u32, u32) },
    Relocate,
    Open,
    Close,
}

/// Pure overlay lifecycle: open, resize, relocate, or close.
///
/// `open` is the screen and geometry of an existing surface; `wanted`, the
/// ones toasts should have now (`None` when none is to show).
pub fn toast_surface_plan(
    open: Option<(OutputRole, ToastGeometry)>,
    wanted: Option<(OutputRole, ToastGeometry)>,
) -> ToastSurfacePlan {
    match (open, wanted) {
        (None, None) => ToastSurfacePlan::Keep,
        (Some(_), None) => ToastSurfacePlan::Close,
        (None, Some(_)) => ToastSurfacePlan::Open,
        (Some((open_screen, open)), Some((screen, next))) => {
            if screen != open_screen || next.anchor != open.anchor {
                ToastSurfacePlan::Relocate
            } else if (next.width, next.height) != (open.width, open.height) {
                ToastSurfacePlan::Resize {
                    size: (next.width, next.height),
                }
            } else {
                ToastSurfacePlan::Keep
            }
        }
    }
}

/// Markup as plain text for iced labels.
pub fn plain_text(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut rest = markup;
    while !rest.is_empty() {
        if rest.starts_with('<') {
            if let Some(end) = rest.find('>') {
                rest = &rest[end + 1..];
                continue;
            }
            rest = &rest[1..];
            continue;
        }
        if rest.starts_with('&') {
            if let Some(plain) = entity_plain(rest) {
                out.push_str(plain.0);
                rest = &rest[plain.1..];
                continue;
            }
            if let Some(entity) = numeric_entity(rest) {
                if let Some(ch) = numeric_char(entity) {
                    out.push(ch);
                }
                rest = &rest[entity.len()..];
                continue;
            }
            out.push('&');
            rest = &rest[1..];
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn entity_plain(rest: &str) -> Option<(&'static str, usize)> {
    const NAMED: &[(&str, &str)] = &[
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&apos;", "'"),
        ("&quot;", "\""),
    ];
    for (entity, plain) in NAMED {
        if rest.starts_with(entity) {
            return Some((plain, entity.len()));
        }
    }
    None
}

/// Client expire timeout: `0` sticky, negative → default, otherwise milliseconds.
pub fn expire_from_timeout(timeout_ms: i32) -> Option<u32> {
    match timeout_ms {
        0 => None,
        n if n < 0 => Some(DEFAULT_EXPIRE_MS),
        n => Some(n as u32),
    }
}

/// Flattened D-Bus `actions` array → `(key, label)` pairs.
pub fn actions_from_flat(flat: &[String]) -> Vec<(String, String)> {
    flat.chunks(2)
        .filter_map(|chunk| {
            let key = chunk.first()?.clone();
            let label = chunk.get(1).cloned().unwrap_or_default();
            (!key.is_empty()).then_some((key, label))
        })
        .collect()
}

/// Allows only `<b>`, `<i>`, `<u>`, named XML entities, and numeric character references.
/// Unknown tags are dropped (their inner text is kept); stray `<` / `>` are escaped.
pub fn sanitize_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        if rest.starts_with('&') {
            if let Some(entity) = known_entity(rest) {
                out.push_str(entity);
                rest = &rest[entity.len()..];
                continue;
            }
            out.push_str("&amp;");
            rest = &rest[1..];
            continue;
        }
        if rest.starts_with('<') {
            if let Some((tag, skip)) = allowed_tag(rest) {
                out.push_str(tag);
                rest = &rest[skip..];
                continue;
            }
            if let Some(skip) = skip_unknown_tag(rest) {
                rest = &rest[skip..];
                continue;
            }
            out.push_str("&lt;");
            rest = &rest[1..];
            continue;
        }
        let ch = rest.chars().next().unwrap();
        match ch {
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn known_entity(rest: &str) -> Option<&str> {
    for named in ["&amp;", "&lt;", "&gt;", "&apos;", "&quot;"] {
        if rest.starts_with(named) {
            return Some(named);
        }
    }
    numeric_entity(rest)
}

/// Well-formed `&#123;` / `&#x1F;` (GLib and Chromium emit `&#39;` for `'`).
fn numeric_entity(rest: &str) -> Option<&str> {
    let digits = rest.strip_prefix("&#")?;
    let (digits, prefix) = if let Some(hex) = digits.strip_prefix(['x', 'X']) {
        (hex, 3)
    } else {
        (digits, 2)
    };
    let end = digits.find(';')?;
    let body = &digits[..end];
    if body.is_empty() {
        return None;
    }
    let ok = if prefix == 3 {
        body.chars().all(|c| c.is_ascii_hexdigit())
    } else {
        body.chars().all(|c| c.is_ascii_digit())
    };
    ok.then_some(&rest[..prefix + end + 1])
}

/// The character a well-formed numeric reference stands for.
fn numeric_char(entity: &str) -> Option<char> {
    let digits = entity.strip_prefix("&#")?.strip_suffix(';')?;
    let code = match digits.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => digits.parse().ok()?,
    };
    char::from_u32(code)
}

fn skip_unknown_tag(rest: &str) -> Option<usize> {
    let inner = rest.strip_prefix('<')?;
    let name = inner.strip_prefix('/').unwrap_or(inner);
    let first = name.chars().next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    rest.find('>').map(|i| i + 1)
}

fn allowed_tag(rest: &str) -> Option<(&str, usize)> {
    ["<b>", "</b>", "<i>", "</i>", "<u>", "</u>"]
        .into_iter()
        .find(|tag| rest.starts_with(tag))
        .map(|tag| (tag, tag.len()))
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect()
}

/// Turns raw Freedesktop `image-data` into RGBA8, or `None` if it is unusable.
pub fn pixels_from_image_data(
    width: i32,
    height: i32,
    rowstride: i32,
    has_alpha: bool,
    bits_per_sample: i32,
    channels: i32,
    data: &[u8],
) -> Option<Icon> {
    if width <= 0 || height <= 0 || rowstride <= 0 {
        return None;
    }
    if bits_per_sample != 8 {
        return None;
    }
    let expected_channels = if has_alpha { 4 } else { 3 };
    if channels != expected_channels {
        return None;
    }
    let width = width as u32;
    let height = height as u32;
    if width.saturating_mul(height) > MAX_IMAGE_PIXELS {
        return None;
    }
    let rowstride = rowstride as usize;
    let channels = channels as usize;
    let row_bytes = (width as usize).checked_mul(channels)?;
    if rowstride < row_bytes {
        return None;
    }
    // libnotify omits padding on the last row: (height-1)*rowstride + width*channels.
    let needed = (height as usize - 1)
        .checked_mul(rowstride)?
        .checked_add(row_bytes)?;
    if data.len() < needed {
        return None;
    }
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        let row = &data[y * rowstride..];
        for x in 0..width as usize {
            let i = x * channels;
            if i + channels > row.len() {
                return None;
            }
            rgba.push(row[i]);
            rgba.push(row[i + 1]);
            rgba.push(row[i + 2]);
            rgba.push(if has_alpha { row[i + 3] } else { 255 });
        }
    }
    if width > MAX_STORED_ICON_SIDE || height > MAX_STORED_ICON_SIDE {
        let img = image::RgbaImage::from_raw(width, height, rgba)?;
        let scale = f64::from(MAX_STORED_ICON_SIDE) / f64::from(width.max(height));
        let new_w = ((f64::from(width) * scale).round() as u32).max(1);
        let new_h = ((f64::from(height) * scale).round() as u32).max(1);
        let resized =
            image::imageops::resize(&img, new_w, new_h, image::imageops::FilterType::Triangle);
        return Some(Icon::pixels(new_w, new_h, resized.into_raw()));
    }
    Some(Icon::pixels(width, height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(id: u32, summary: &str) -> Notice {
        Notice {
            id,
            app: "test".into(),
            summary: summary.into(),
            body: String::new(),
            plain_body: String::new(),
            icon: None,
            actions: Vec::new(),
            expire_ms: Some(DEFAULT_EXPIRE_MS),
            image: None,
            received: 0,
            desktop_entry: None,
            transient: false,
            resident: false,
            critical: false,
        }
    }

    fn left_bar() -> Vec<(OutputRole, Side)> {
        vec![(OutputRole::Left, Side::Left)]
    }

    #[test]
    fn replace_id_updates_the_same_notice() {
        let mut state = NotifyState::new();
        let bars = left_bar();
        let first = state.ingest(notice(0, "one"), &bars, &[]);
        assert_eq!(first, ToastDecision::Shown);
        let id = state.visible[0];
        let mut again = notice(id, "two");
        again.body = "updated".into();
        let decision = state.ingest(again, &bars, &[]);
        assert_eq!(decision, ToastDecision::Replaced { id });
        assert_eq!(state.history.len(), 1);
        assert_eq!(state.history[0].summary, "two");
        assert_eq!(state.visible, vec![id]);
    }

    #[test]
    fn timeout_zero_is_sticky() {
        assert_eq!(expire_from_timeout(0), None);
        assert_eq!(expire_from_timeout(-1), Some(DEFAULT_EXPIRE_MS));
        assert_eq!(expire_from_timeout(1200), Some(1200));
        let mut state = NotifyState::new();
        let mut sticky = notice(0, "stay");
        sticky.expire_ms = expire_from_timeout(0);
        state.ingest(sticky, &left_bar(), &[]);
        assert!(state.history[0].expire_ms.is_none());
    }

    #[test]
    fn user_dnd_keeps_history_without_toast() {
        let mut state = NotifyState::new();
        state.user_dnd = true;
        let decision = state.ingest(notice(0, "quiet"), &left_bar(), &[]);
        assert_eq!(decision, ToastDecision::HistoryOnly);
        assert!(state.visible.is_empty());
        assert_eq!(state.history.len(), 1);
        assert!(state.effective_dnd(false));
    }

    #[test]
    fn anchored_screen_falls_back_to_another_bar() {
        let state = NotifyState::new();
        let bars = vec![
            (OutputRole::Left, Side::Left),
            (OutputRole::Center, Side::Right),
        ];
        let bar = state.toast_bar(&bars, &[OutputRole::Left]);
        assert_eq!(bar, Some((OutputRole::Center, Side::Right)));
    }

    #[test]
    fn all_bars_anchored_means_history_only() {
        let mut state = NotifyState::new();
        let bars = left_bar();
        let decision = state.ingest(notice(0, "game"), &bars, &[OutputRole::Left]);
        assert_eq!(decision, ToastDecision::HistoryOnly);
        assert!(state.toast_bar(&bars, &[OutputRole::Left]).is_none());
        assert!(state.effective_dnd(true));
        assert!(!state.user_dnd);
    }

    #[test]
    fn toast_bar_prefers_left_then_center() {
        let state = NotifyState::new();
        let bars = vec![
            (OutputRole::Right, Side::Right),
            (OutputRole::Center, Side::Right),
            (OutputRole::Left, Side::Left),
        ];
        assert_eq!(
            state.toast_bar(&bars, &[]),
            Some((OutputRole::Left, Side::Left))
        );
        assert_eq!(
            state.toast_bar(&bars, &[OutputRole::Left]),
            Some((OutputRole::Center, Side::Right))
        );
    }

    #[test]
    fn markup_strips_unknown_tags() {
        let cleaned = sanitize_markup("<b>ok</b><script>x</script>& <i>and</i>");
        assert_eq!(cleaned, "<b>ok</b>x&amp; <i>and</i>");
        assert_eq!(
            sanitize_markup("<a href=\"https://example\">lien</a> 2 < 3 >"),
            "lien 2 &lt; 3 &gt;"
        );
        assert_eq!(sanitize_markup("<img src='x'/>ok"), "ok");
    }

    #[test]
    fn markup_keeps_numeric_entities() {
        assert_eq!(sanitize_markup("j&#39;arrive"), "j&#39;arrive");
        assert_eq!(sanitize_markup("&#x27;"), "&#x27;");
        assert_eq!(sanitize_markup("&amp;#39;"), "&amp;#39;");
        assert_eq!(sanitize_markup("&#;"), "&amp;#;");
    }

    #[test]
    fn ingest_with_one_anchored_bar_is_history_only() {
        let mut state = NotifyState::new();
        let bars = vec![
            (OutputRole::Left, Side::Left),
            (OutputRole::Center, Side::Right),
        ];
        let decision = state.ingest(notice(0, "game"), &bars, &[OutputRole::Left]);
        assert_eq!(decision, ToastDecision::HistoryOnly);
        assert!(state.visible.is_empty());
        assert_eq!(
            state.toast_bar(&bars, &[OutputRole::Left]),
            Some((OutputRole::Center, Side::Right))
        );
    }

    #[test]
    fn close_unknown_notice_is_ignored() {
        let mut state = NotifyState::new();
        assert!(!state.close(99));
        assert!(state.notice(99).is_none());
    }

    #[test]
    fn close_is_one_time_and_leaves_history() {
        let mut state = NotifyState::new();
        state.ingest(notice(7, "known"), &left_bar(), &[]);
        state.ingest(notice(8, "other"), &left_bar(), &[]);
        assert_eq!(state.visible, vec![8, 7]);

        assert!(state.close(7));
        assert_eq!(state.visible, vec![8]);
        assert!(state.notice(7).is_none());
        assert_eq!(state.history.len(), 1);
        assert!(!state.close(7));
    }

    #[test]
    fn a_closed_id_sent_again_opens_a_new_notice() {
        let mut state = NotifyState::new();
        let bars = left_bar();
        state.ingest(notice(7, "known"), &bars, &[]);
        assert!(state.close(7));

        assert_eq!(
            state.ingest(notice(7, "updated"), &bars, &[]),
            ToastDecision::Shown
        );
        assert_eq!(state.visible, vec![7]);
        assert_eq!(state.notice(7).unwrap().summary, "updated");
        assert!(state.close(7));
    }

    #[test]
    fn close_reasons_match_the_spec() {
        assert_eq!(CloseReason::Expired.as_u32(), 1);
        assert_eq!(CloseReason::Dismissed.as_u32(), 2);
        assert_eq!(CloseReason::Requested.as_u32(), 3);
    }

    #[test]
    fn clear_closes_every_open_notice_once() {
        let mut state = NotifyState::new();
        state.ingest(notice(0, "one"), &left_bar(), &[]);
        state.ingest(notice(0, "two"), &left_bar(), &[]);
        let (newest, oldest) = (state.history[0].id, state.history[1].id);
        assert!(state.close(oldest));
        assert_eq!(state.clear(), vec![newest]);
        assert!(state.history.is_empty());
        assert!(state.visible.is_empty());
        assert!(state.clear().is_empty());
    }

    #[test]
    fn image_data_rejects_oversized_payloads() {
        let none = pixels_from_image_data(1024, 1024, 1024 * 3, false, 8, 3, &[]);
        assert!(none.is_none());
        let rgb = [10, 20, 30];
        let icon = pixels_from_image_data(1, 1, 3, false, 8, 3, &rgb).unwrap();
        match icon {
            Icon::Pixels {
                width,
                height,
                rgba,
                ..
            } => {
                assert_eq!((width, height), (1, 1));
                assert_eq!(rgba, vec![10, 20, 30, 255]);
            }
            _ => panic!("expected pixels"),
        }
    }

    #[test]
    fn image_data_accepts_padded_and_unpadded_last_row() {
        // 2×2 RGB, rowstride 8 (> 6). Last row unpadded would be 8+6 = 14.
        let padded: Vec<u8> = vec![
            1, 2, 3, 4, 5, 6, 0, 0, // row 0
            7, 8, 9, 10, 11, 12, 0, 0, // row 1 padded
        ];
        let icon = pixels_from_image_data(2, 2, 8, false, 8, 3, &padded).unwrap();
        match icon {
            Icon::Pixels { rgba, .. } => {
                assert_eq!(
                    rgba,
                    vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
                );
            }
            _ => panic!("expected pixels"),
        }
        let unpadded = &padded[..14];
        assert!(pixels_from_image_data(2, 2, 8, false, 8, 3, unpadded).is_some());
        assert!(pixels_from_image_data(2, 2, 5, false, 8, 3, unpadded).is_none());
        let rgba_px = [1, 2, 3, 4, 5, 6, 7, 8];
        let icon = pixels_from_image_data(2, 1, 8, true, 8, 4, &rgba_px).unwrap();
        match icon {
            Icon::Pixels { rgba, .. } => assert_eq!(rgba, vec![1, 2, 3, 4, 5, 6, 7, 8]),
            _ => panic!("expected pixels"),
        }
    }

    #[test]
    fn sticky_toast_never_expires() {
        let mut state = NotifyState::new();
        let mut sticky = notice(0, "stay");
        sticky.expire_ms = None;
        state.ingest(sticky, &left_bar(), &[]);
        let id = state.visible[0];
        let later = state.shown_at(id).unwrap() + Duration::from_secs(60);
        assert!(state.expire_due(later).is_empty());
        assert!(state.expire(later).is_empty());
        assert_eq!(state.visible, vec![id]);
    }

    #[test]
    fn next_expiry_ignores_sticky_toasts() {
        let mut state = NotifyState::new();
        assert_eq!(state.next_expiry(), None);
        let mut sticky = notice(0, "stay");
        sticky.expire_ms = None;
        state.ingest(sticky, &left_bar(), &[]);
        assert_eq!(state.next_expiry(), None);
    }

    #[test]
    fn next_expiry_is_the_earliest_timed_deadline() {
        let mut state = NotifyState::new();
        let bars = left_bar();
        let mut sticky = notice(0, "stay");
        sticky.expire_ms = None;
        state.ingest(sticky, &bars, &[]);
        let mut long = notice(0, "long");
        long.expire_ms = Some(5000);
        state.ingest(long, &bars, &[]);
        let mut short = notice(0, "short");
        short.expire_ms = Some(800);
        state.ingest(short, &bars, &[]);
        let short_id = state
            .visible_notices()
            .into_iter()
            .find(|n| n.summary == "short")
            .unwrap()
            .id;
        let deadline = state.shown_at(short_id).unwrap() + Duration::from_millis(800);
        assert_eq!(state.next_expiry(), Some(deadline));
        // Nothing is due before it, and it is due at it.
        assert!(
            state
                .expire_due(deadline - Duration::from_millis(1))
                .is_empty()
        );
        assert_eq!(state.expire_due(deadline), vec![short_id]);
    }

    #[test]
    fn an_expired_toast_leaves_its_notice_open_in_history() {
        let mut state = NotifyState::new();
        let mut short = notice(0, "bye");
        short.expire_ms = Some(50);
        state.ingest(short, &left_bar(), &[]);
        let id = state.visible[0];
        let shown = state.shown_at(id).unwrap();
        assert!(
            state
                .expire_due(shown + Duration::from_millis(49))
                .is_empty()
        );
        assert_eq!(
            state.expire_due(shown + Duration::from_millis(50)),
            vec![id]
        );
        assert!(state.expire(shown + Duration::from_millis(50)).is_empty());
        assert!(state.visible.is_empty());
        assert!(state.notice(id).is_some());
        // Still open: dismissing it from history closes it.
        assert!(state.close(id));
    }

    #[test]
    fn an_expired_transient_toast_is_closed() {
        let mut state = NotifyState::new();
        let mut passing = notice(0, "volume");
        passing.expire_ms = Some(50);
        passing.transient = true;
        state.ingest(passing, &left_bar(), &[]);
        let id = state.visible[0];
        let later = state.shown_at(id).unwrap() + Duration::from_millis(50);
        assert_eq!(state.expire(later), vec![id]);
        assert!(state.history.is_empty());
        assert!(state.expire(later).is_empty());
    }

    #[test]
    fn hide_toasts_keeps_history_open() {
        let mut state = NotifyState::new();
        state.ingest(notice(0, "hi"), &left_bar(), &[]);
        let id = state.visible[0];
        state.hide_toasts();
        assert!(state.visible.is_empty());
        assert!(state.notice(id).is_some());
        assert!(state.close(id));
    }

    #[test]
    fn toasts_sit_in_the_bottom_corner_on_the_dock_side() {
        let left = toast_geometry(Side::Left, 2, 44);
        assert_eq!(left.anchor, ToastAnchor::BottomLeft);
        // The pile keeps the dock's margin from the edges, the shadow room
        // on the inner sides.
        assert_eq!(
            left.padding,
            (TOAST_SHADOW, TOAST_SHADOW, TOAST_EDGE, TOAST_EDGE)
        );
        assert_eq!(
            left.pile,
            (TOAST_EDGE, TOAST_SHADOW, TOAST_WIDTH, 44 * 2 + TOAST_GAP)
        );
        assert_eq!(left.width, TOAST_EDGE + TOAST_WIDTH + TOAST_SHADOW);
        assert_eq!(left.height, TOAST_SHADOW + 96 + TOAST_EDGE);

        let right = toast_geometry(Side::Right, 1, 44);
        assert_eq!(right.anchor, ToastAnchor::BottomRight);
        assert_eq!(
            right.padding,
            (TOAST_SHADOW, TOAST_EDGE, TOAST_EDGE, TOAST_SHADOW)
        );
        assert_eq!(right.pile.0, TOAST_SHADOW);

        let capped = toast_geometry(Side::Right, 9, 44);
        assert_eq!(capped, toast_geometry(Side::Right, MAX_VISIBLE, 44));
    }

    #[test]
    fn toast_surface_plan_opens_resizes_relocates_and_closes() {
        let one = toast_geometry(Side::Left, 1, 44);
        let two = toast_geometry(Side::Left, 2, 44);
        let mirrored = toast_geometry(Side::Right, 1, 44);
        let left = OutputRole::Left;
        assert_eq!(toast_surface_plan(None, None), ToastSurfacePlan::Keep);
        assert_eq!(
            toast_surface_plan(None, Some((left, one))),
            ToastSurfacePlan::Open
        );
        assert_eq!(
            toast_surface_plan(Some((left, one)), None),
            ToastSurfacePlan::Close
        );
        assert_eq!(
            toast_surface_plan(Some((left, one)), Some((left, two))),
            ToastSurfacePlan::Resize {
                size: (two.width, two.height)
            }
        );
        assert_eq!(
            toast_surface_plan(Some((left, one)), Some((OutputRole::Right, one))),
            ToastSurfacePlan::Relocate
        );
        assert_eq!(
            toast_surface_plan(Some((left, one)), Some((left, mirrored))),
            ToastSurfacePlan::Relocate
        );
        assert_eq!(
            toast_surface_plan(Some((left, one)), Some((left, one))),
            ToastSurfacePlan::Keep
        );
    }

    #[test]
    fn plain_text_strips_markup() {
        assert_eq!(plain_text("<b>ok</b> &amp; <i>and</i>"), "ok & and");
        assert_eq!(
            plain_text("j&#39;arrive &#x2014;&#xFFFFFFF; ok"),
            "j'arrive — ok"
        );
        assert_eq!(plain_text(&sanitize_markup("l'appli")), "l'appli");
    }

    #[test]
    fn ingest_precomputes_plain_body() {
        let mut state = NotifyState::new();
        let mut incoming = notice(0, "hello");
        incoming.body = "<b>Salut</b> &amp; <i>bienvenue</i>".into();
        state.ingest(incoming, &left_bar(), &[]);
        assert_eq!(state.history[0].plain_body, "Salut & bienvenue");
    }

    #[test]
    fn unread_tracking_tracks_ingest_read_close_and_clear() {
        let mut state = NotifyState::new();
        let bars = left_bar();
        state.ingest(notice(10, "first"), &bars, &[]);
        state.ingest(notice(11, "second"), &bars, &[]);

        assert!(state.is_unread(10));
        assert!(state.is_unread(11));
        assert_eq!(state.unread_count(), 2);
        assert_eq!(state.visible_unread_count(false), 2);
        assert_eq!(state.visible_unread_count(true), 0);

        assert!(state.mark_read(10));
        assert!(!state.mark_read(10));
        assert!(!state.is_unread(10));
        assert_eq!(state.unread_count(), 1);

        // Replacing a read notice marks it unread again.
        state.ingest(notice(10, "first updated"), &bars, &[]);
        assert!(state.is_unread(10));
        assert_eq!(state.unread_count(), 2);

        // Closing removes from unread.
        assert!(state.close(10));
        assert!(!state.is_unread(10));
        assert_eq!(state.unread_count(), 1);

        // DND suppresses visible_unread_count.
        state.user_dnd = true;
        assert_eq!(state.unread_count(), 1);
        assert_eq!(state.visible_unread_count(false), 0);
        state.user_dnd = false;

        // Clear empties unread.
        state.clear();
        assert_eq!(state.unread_count(), 0);
        assert!(!state.is_unread(11));
    }

    #[test]
    fn unread_for_app_and_mark_app_read_match_case_insensitively() {
        let mut state = NotifyState::new();
        let bars = left_bar();

        let mut discord = notice(1, "msg");
        discord.app = "Discord".into();
        discord.desktop_entry = Some("com.discordapp.Discord".into());

        let mut firefox = notice(2, "dl");
        firefox.app = "Firefox".into();
        firefox.desktop_entry = Some("org.mozilla.firefox".into());

        let mut discord2 = notice(3, "ping");
        discord2.app = "discord".into();

        state.ingest(discord, &bars, &[]);
        state.ingest(firefox, &bars, &[]);
        state.ingest(discord2, &bars, &[]);

        let discord_names = vec!["discord".to_owned()];
        let firefox_names = vec!["firefox".to_owned()];

        assert_eq!(state.unread_for_app(&discord_names, false), 2);
        assert_eq!(state.unread_for_app(&discord_names, true), 0);
        assert_eq!(state.unread_for_app(&firefox_names, false), 1);

        assert_eq!(state.mark_app_read(&discord_names), 2);
        assert_eq!(state.mark_app_read(&discord_names), 0);
        assert_eq!(state.unread_for_app(&discord_names, false), 0);
        assert_eq!(state.unread_for_app(&firefox_names, false), 1);
        assert_eq!(state.unread_count(), 1);
    }

    #[test]
    fn critical_bypasses_user_dnd_but_not_anchored_screen() {
        let mut state = NotifyState::new();
        let bars = vec![
            (OutputRole::Left, Side::Left),
            (OutputRole::Center, Side::Right),
        ];
        state.user_dnd = true;

        let mut crit = notice(0, "Batterie critique");
        crit.critical = true;
        assert_eq!(state.ingest(crit.clone(), &bars, &[]), ToastDecision::Shown);
        assert_eq!(state.visible.len(), 1);

        let normal = notice(0, "Info");
        assert_eq!(state.ingest(normal, &bars, &[]), ToastDecision::HistoryOnly);
        assert_eq!(state.visible.len(), 1);

        // Even while a normal toast was visible before DND, hiding non-critical keeps critical.
        state.user_dnd = false;
        assert_eq!(
            state.ingest(notice(0, "Autre"), &bars, &[]),
            ToastDecision::Shown
        );
        assert_eq!(state.visible.len(), 2);
        state.hide_non_critical_toasts();
        assert_eq!(state.visible.len(), 1);
        assert!(state.notice(state.visible[0]).unwrap().critical);

        // Anchored screen blocks even critical toasts (game takes priority).
        assert_eq!(
            state.ingest(crit, &bars, &[OutputRole::Center]),
            ToastDecision::HistoryOnly
        );
    }

    #[test]
    fn transient_notices_stay_out_of_history_and_unread_when_unshown() {
        let mut state = NotifyState::new();
        let bars = left_bar();
        state.user_dnd = true;
        let mut tr = notice(0, "Volume");
        tr.transient = true;
        assert_eq!(
            state.ingest(tr.clone(), &bars, &[]),
            ToastDecision::HistoryOnly
        );
        assert!(state.history.is_empty());
        assert_eq!(state.unread_count(), 0);

        state.user_dnd = false;
        assert_eq!(state.ingest(tr, &bars, &[]), ToastDecision::Shown);
        assert_eq!(state.unread_count(), 0);
        state.hide_toasts();
        assert!(state.history.is_empty());
    }

    #[test]
    fn allocate_wraps_past_u32_max_skipping_zero_and_live_ids() {
        let mut state = NotifyState::new();
        let bars = left_bar();
        state.ingest(notice(1, "live"), &bars, &[]);
        state.next_id = u32::MAX;
        assert_eq!(state.allocate(), u32::MAX);
        assert_eq!(state.allocate(), 2);
    }

    #[test]
    fn actions_and_icons_are_sanitized_and_downscaled() {
        let mut state = NotifyState::new();
        let mut n = notice(0, "many");
        n.actions = (0..15)
            .map(|i| (format!("k{i}"), format!("l{i}")))
            .collect();
        n.icon = Some(Icon::File("/tmp/bad\0.png".into()));
        n.image = Some(Icon::Named("a".repeat(MAX_ICON_STR + 40)));
        state.ingest(n, &left_bar(), &[]);
        let saved = &state.history[0];
        assert_eq!(saved.actions.len(), MAX_ACTIONS);
        assert!(saved.icon.is_none());
        match saved.image.as_ref().unwrap() {
            Icon::Named(s) => assert_eq!(s.len(), MAX_ICON_STR),
            other => panic!("expected Named icon, got {other:?}"),
        }

        let raw = vec![200u8; 128 * 128 * 4];
        let scaled = pixels_from_image_data(128, 128, 128 * 4, true, 8, 4, &raw).unwrap();
        match scaled {
            Icon::Pixels { width, height, .. } => assert_eq!((width, height), (64, 64)),
            other => panic!("expected Pixels icon, got {other:?}"),
        }
    }
}
