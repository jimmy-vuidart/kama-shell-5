//! Painting title bars and capsules to pixels, with tiny-skia for shapes and
//! cosmic-text for text.

use coquille_model::{Rect, Scale, Size};
use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics as TextMetrics, Shaping,
    SwashCache, Weight, Wrap,
};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint,
    PremultipliedColorU8, Stroke, Transform,
};

use super::capsules::{CapsuleButton, CapsuleCell, GroupLayout};
use super::icons::IconCache;
use super::layout::{TitlebarButton, TitlebarButtons, TitlebarLayout};
use super::switcher::{self, SwitcherLayout};
use crate::theme::{Rgba, Theme, ThemeKind};

const UI_FONT: &str = "Figtree";
const FONT_SIZE: f32 = 13.0;
const LINE_HEIGHT: f32 = 18.0;
/// Space between the title and the subtitle.
const SUBTITLE_GAP: f32 = 10.0;
/// A subtitle squeezed below this width is not worth showing.
const SUBTITLE_MIN_WIDTH: f32 = 24.0;
const BADGE_RADIUS: f32 = 5.0;
const ICON_STROKE: f32 = 1.4;
/// Width of the accent ring around the capsule of the active window.
const RING_WIDTH: f32 = 2.0;

/// Everything a title bar's look depends on: repaint only when it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitlebarSpec {
    pub size: Size,
    pub title: String,
    pub subtitle: String,
    /// The icon of the application, as its desktop entry names it.
    pub icon: Option<String>,
    /// The color that stands for the application when it has no icon.
    pub badge: [u8; 3],
    pub focused: bool,
    pub hovered: Option<TitlebarButton>,
    /// Which buttons the bar shows.
    pub buttons: TitlebarButtons,
    pub theme: ThemeKind,
    pub accent: Rgba,
    pub corner_radius: i32,
    /// The scale of its screen: painted that many times larger.
    pub scale: Scale,
}

/// Everything the look of a group of capsules depends on: repaint only when
/// it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSpec {
    /// Size of the band the group sits in.
    pub size: Size,
    pub capsules: Vec<CapsuleSpec>,
    /// The capsule under the pointer, and its button there if any.
    pub hovered: Option<(usize, Option<CapsuleButton>)>,
    pub theme: ThemeKind,
    pub accent: Rgba,
    /// The group of the maximized windows of a screen: its buttons restore
    /// them instead of maximizing.
    pub maximized: bool,
    /// The box of the group of maximized windows in the same band, relative
    /// to it: this group keeps clear of it.
    pub avoid: Option<Rect>,
    /// The scale of its screen: painted that many times larger.
    pub scale: Scale,
}

/// One window of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapsuleSpec {
    pub label: String,
    pub icon: Option<String>,
    pub badge: [u8; 3],
    /// Its slot shows it.
    pub shown: bool,
    pub focused: bool,
    /// Hidden by the user: shown dimmed, a click brings it back.
    pub minimized: bool,
}

impl CapsuleSpec {
    fn weight(&self) -> Weight {
        if self.shown {
            Weight::SEMIBOLD
        } else {
            Weight::NORMAL
        }
    }
}

/// A group painted to pixels, as large as its band (times the scale), with
/// where its capsules ended up.
pub struct PaintedGroup {
    pub pixmap: Pixmap,
    pub layout: GroupLayout,
}

/// Everything the look of the window switcher depends on: repaint only when
/// it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitcherSpec {
    /// The windows, in the order they were used, the latest first. The one
    /// chosen is not painted: its highlight is drawn by the GPU over the
    /// background ([`switcher_selection`]), so that Tab repaints nothing.
    pub tiles: Vec<SwitcherTile>,
    /// How wide the screen it shows on is: its rows are no wider.
    pub screen_width: i32,
    pub theme: ThemeKind,
    pub accent: Rgba,
    /// The scale of its screen: painted that many times larger.
    pub scale: Scale,
}

/// One window of the switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitcherTile {
    /// The name of its application.
    pub label: String,
    /// The title of the window.
    pub title: String,
    pub icon: Option<String>,
    pub badge: [u8; 3],
    /// Hidden by the user: shown dimmed, the switch brings it back.
    pub minimized: bool,
}

/// The switcher painted to pixels, with its logical size: its background,
/// and what goes over the highlight of the chosen window (icons, names).
pub struct PaintedSwitcher {
    pub background: Pixmap,
    pub foreground: Pixmap,
    pub size: Size,
}

/// The corners of a tile of the switcher.
pub const SWITCHER_TILE_RADIUS: i32 = 10;

/// The highlight of the chosen tile `cell` (switcher coordinates): a tint of
/// the accent and a ring of it, drawn between the background and the
/// foreground, as they were painted before.
pub fn switcher_selection(cell: Rect, accent: Rgba) -> [(Rect, Rgba, i32); 2] {
    [
        (cell, accent.with_alpha(40), 0),
        (cell, accent, RING_WIDTH as i32),
    ]
}

pub struct Painter {
    fonts: FontSystem,
    glyphs: SwashCache,
    has_ui_font: bool,
    icons: IconCache,
    /// Texts cut to fit, with their width: the switcher asks for the same
    /// ones each time it opens.
    fitted: std::collections::HashMap<(String, u16, u32), (String, f32)>,
}

/// More cut texts than this, and they are forgotten.
const FITTED_CACHE: usize = 512;

impl Painter {
    /// Loads the system fonts, which takes a moment: create once.
    pub fn new() -> Self {
        // Read now, while starting, rather than while drawing a title bar:
        // it runs `gsettings` (the icon theme of the system, used without
        // Reversal).
        coquille_apps::icon_theme();
        let mut fonts = FontSystem::new();
        let has_ui_font = fonts
            .db_mut()
            .faces()
            .any(|face| face.families.iter().any(|(name, _)| name == UI_FONT));
        if !has_ui_font {
            tracing::info!("font {UI_FONT} not found, using the system sans-serif");
        }
        Self {
            fonts,
            glyphs: SwashCache::new(),
            has_ui_font,
            icons: IconCache::default(),
            fitted: std::collections::HashMap::new(),
        }
    }

    /// Paints a title bar: rounded top corners, badge, title, subtitle,
    /// buttons. Returns `None` for an empty size.
    pub fn titlebar(&mut self, spec: &TitlebarSpec) -> Option<Pixmap> {
        let theme = Theme::new(spec.theme).with_accent(spec.accent);
        self.icons.follow(spec.theme, spec.accent);
        let (width, height) = (spec.size.w as f32, spec.size.h as f32);
        let s = spec.scale.get() as f32;
        let mut pixmap = canvas(spec.size, spec.scale)?;
        let layout = TitlebarLayout::new(spec.size, spec.buttons);

        let radius = spec.corner_radius as f32;
        let background = rounded_rect(0.0, 0.0, width, height, [radius, radius, 0.0, 0.0])?;
        fill(&mut pixmap, &background, theme.glass, s);
        if let Some(rim) = titlebar_rim(width, height, radius) {
            outline(&mut pixmap, &rim, theme.rim, 1.0, s);
        }
        if let Some(line) = rounded_rect(0.0, height - 1.0, width, 1.0, [0.0; 4]) {
            fill(&mut pixmap, &line, theme.separator, s);
        }
        if let Some(metal) = &theme.metal {
            metal_edge(
                &mut pixmap,
                metal,
                radius,
                0.0,
                width - 2.0 * radius,
                2.0,
                1.0,
                s,
            );
        }

        let place = layout.icon;
        self.app_mark(
            &mut pixmap,
            spec.icon.as_deref(),
            spec.badge,
            place,
            BADGE_RADIUS,
            1.0,
            s,
        );
        self.texts(&mut pixmap, spec, &theme, layout.text, s);

        for (button, cell) in &layout.buttons {
            let hovered = spec.hovered == Some(*button);
            let highlight = match (button, hovered) {
                (TitlebarButton::Close, true) => Some(theme.close_hover),
                (_, true) => Some(theme.hover),
                (_, false) => None,
            };
            let pill = rounded_rect(
                cell.x as f32 + 4.0,
                5.0,
                cell.w as f32 - 8.0,
                height - 10.0,
                [7.0; 4],
            );
            if let (Some(highlight), Some(pill)) = (highlight, pill) {
                fill(&mut pixmap, &pill, highlight, s);
            }
            // White on the colored highlight, the text color otherwise.
            let on_color = hovered && *button == TitlebarButton::Close;
            let color = if on_color { Rgba::WHITE } else { theme.text };
            if let Some(icon) = button_icon(*button, *cell) {
                stroke(&mut pixmap, &icon, color, s);
            }
        }
        Some(pixmap)
    }

    /// Draws what stands for an application in `place`: its icon, or a
    /// rounded square of its color when it has none.
    #[allow(clippy::too_many_arguments)]
    fn app_mark(
        &mut self,
        pixmap: &mut Pixmap,
        icon: Option<&str>,
        badge: [u8; 3],
        place: Rect,
        radius: f32,
        opacity: f32,
        s: f32,
    ) {
        // Icons are drawn at the size of their pixels, never stretched.
        let size = (place.w.min(place.h) as f32 * s).round();
        let size = u32::try_from(size as i64).unwrap_or(0);
        if let Some(icon) = icon.and_then(|name| self.icons.get(name, size)) {
            let paint = PixmapPaint {
                opacity,
                ..PixmapPaint::default()
            };
            pixmap.draw_pixmap(
                (place.x as f32 * s).round() as i32,
                (place.y as f32 * s).round() as i32,
                icon.as_ref(),
                &paint,
                Transform::identity(),
                None,
            );
            return;
        }
        let (x, y, w, h) = (
            place.x as f32,
            place.y as f32,
            place.w as f32,
            place.h as f32,
        );
        if let Some(square) = rounded_rect(x, y, w, h, [radius; 4]) {
            fill(pixmap, &square, Rgba::from_array(badge), s);
        }
    }

    /// Paints the capsules of a slot: a rounded box, and in it one capsule
    /// per window. Returns `None` when there is nothing to show.
    pub fn capsule_group(&mut self, spec: &GroupSpec) -> Option<PaintedGroup> {
        let theme = Theme::new(spec.theme).with_accent(spec.accent);
        self.icons.follow(spec.theme, spec.accent);
        let label_widths: Vec<i32> = spec
            .capsules
            .iter()
            .map(|capsule| self.shaped(&capsule.label, capsule.weight(), 1.0).1.ceil() as i32)
            .collect();
        let layout = match spec.avoid {
            Some(avoid) => GroupLayout::beside(spec.size, &label_widths, avoid),
            None => GroupLayout::new(spec.size, &label_widths),
        };
        if layout.capsules.is_empty() {
            return None;
        }
        let s = spec.scale.get() as f32;
        let mut pixmap = canvas(spec.size, spec.scale)?;

        if let Some(frame_path) = pill(layout.rect, 0.0) {
            fill(&mut pixmap, &frame_path, theme.glass, s);
        }
        if let Some(rim_path) = pill(layout.rect, 0.5) {
            outline(&mut pixmap, &rim_path, theme.rim, 1.0, s);
        }
        if let Some(metal) = &theme.metal {
            let rect = layout.rect;
            let round = rect.h as f32 / 2.0;
            let (x, width) = (rect.x as f32 + round, rect.w as f32 - 2.0 * round);
            metal_edge(&mut pixmap, metal, x, rect.y as f32, width, 1.5, 0.85, s);
        }
        for (index, (capsule, cell)) in spec.capsules.iter().zip(&layout.capsules).enumerate() {
            let hover = spec.hovered.filter(|(under, _)| *under == index);
            self.capsule(
                &mut pixmap,
                capsule,
                cell,
                hover.map(|(_, button)| button),
                spec.maximized,
                &theme,
                s,
            );
        }
        Some(PaintedGroup { pixmap, layout })
    }

    /// Draws one capsule: its icon and its name, on a pill when its slot
    /// shows it, with its buttons when it is shown or under the pointer.
    #[allow(clippy::too_many_arguments)]
    fn capsule(
        &mut self,
        pixmap: &mut Pixmap,
        capsule: &CapsuleSpec,
        cell: &CapsuleCell,
        hover: Option<Option<CapsuleButton>>,
        maximized: bool,
        theme: &Theme,
        s: f32,
    ) {
        // The capsule is under the pointer, on this button of it if any.
        let (hovered, hovered_button) = (hover.is_some(), hover.flatten());
        let background = match (capsule.shown, hovered) {
            (true, _) => Some(theme.glass_strong),
            (false, true) => Some(theme.hover),
            (false, false) => None,
        };
        if let (Some(background), Some(path)) = (background, pill(cell.rect, 0.0)) {
            fill(pixmap, &path, background, s);
        }
        if capsule.shown && capsule.focused {
            // Inside the capsule, so that the box keeps its margin.
            if let Some(path) = pill(cell.rect, RING_WIDTH / 2.0) {
                outline(pixmap, &path, theme.accent, RING_WIDTH, s);
            }
        }

        // A hidden window shows dimmed, its icon with the rest.
        let opacity = if capsule.minimized { 0.45 } else { 1.0 };
        self.app_mark(
            pixmap,
            capsule.icon.as_deref(),
            capsule.badge,
            cell.icon,
            4.0,
            opacity,
            s,
        );

        let room = cell.label;
        let color = match (capsule.minimized, capsule.shown) {
            (true, _) => theme.disabled,
            (false, true) => theme.text,
            (false, false) => theme.text_muted,
        };
        self.text(
            pixmap,
            &capsule.label,
            room.x as f32,
            room.w as f32,
            room,
            capsule.weight(),
            color,
            s,
        );

        if !(capsule.shown || hovered) {
            return;
        }
        for (button, place) in &cell.buttons {
            let under = hovered_button == Some(*button);
            let highlight = match (button, under) {
                (CapsuleButton::Close, true) => Some(theme.close_hover),
                (_, true) => Some(theme.hover),
                (_, false) => None,
            };
            if let (Some(highlight), Some(path)) = (highlight, pill(*place, 0.0)) {
                fill(pixmap, &path, highlight, s);
            }
            // White on the colored highlight, the text color otherwise.
            let on_color = under && *button == CapsuleButton::Close;
            let color = if on_color { Rgba::WHITE } else { theme.text };
            let glyph = match button {
                CapsuleButton::Minimize => Glyph::Dash,
                CapsuleButton::Maximize if maximized => Glyph::Restore,
                CapsuleButton::Maximize => Glyph::Square,
                CapsuleButton::Close => Glyph::Cross,
            };
            if let Some(icon) = line_icon(glyph, *place, 3.5) {
                stroke(pixmap, &icon, color, s);
            }
        }
    }

    /// Paints the window switcher: a panel of glass with one tile per
    /// window, the chosen one ringed with the accent. `None` without window.
    pub fn switcher(&mut self, spec: &SwitcherSpec) -> Option<PaintedSwitcher> {
        const RADIUS: f32 = 14.0;
        if spec.tiles.is_empty() {
            return None;
        }
        let theme = Theme::new(spec.theme).with_accent(spec.accent);
        self.icons.follow(spec.theme, spec.accent);
        let layout = SwitcherLayout::new(spec.tiles.len(), spec.screen_width);
        let s = spec.scale.get() as f32;
        let mut background = canvas(layout.size, spec.scale)?;
        let mut pixmap = canvas(layout.size, spec.scale)?;

        let (w, h) = (layout.size.w as f32, layout.size.h as f32);
        if let Some(bg) = rounded_rect(0.0, 0.0, w, h, [RADIUS; 4]) {
            fill(&mut background, &bg, theme.glass_strong, s);
        }
        if let Some(rim) = rounded_rect(0.5, 0.5, w - 1.0, h - 1.0, [RADIUS - 0.5; 4]) {
            outline(&mut background, &rim, theme.rim, 1.0, s);
        }
        if let Some(metal) = &theme.metal {
            metal_edge(
                &mut background,
                metal,
                RADIUS,
                0.0,
                w - 2.0 * RADIUS,
                2.0,
                1.0,
                s,
            );
        }
        for (tile, cell) in spec.tiles.iter().zip(&layout.tiles) {
            let icon = Rect::new(
                cell.x + (cell.w - switcher::ICON_SIZE) / 2,
                cell.y + switcher::ICON_TOP,
                switcher::ICON_SIZE,
                switcher::ICON_SIZE,
            );
            let opacity = if tile.minimized { 0.45 } else { 1.0 };
            let (icon_name, badge) = (tile.icon.as_deref(), tile.badge);
            self.app_mark(&mut pixmap, icon_name, badge, icon, 12.0, opacity, s);

            let (name_color, title_color) = if tile.minimized {
                (theme.disabled, theme.disabled)
            } else {
                (theme.text, theme.text_muted)
            };
            let lines = [
                (
                    &tile.label,
                    switcher::NAME_TOP,
                    Weight::SEMIBOLD,
                    name_color,
                ),
                (
                    &tile.title,
                    switcher::TITLE_TOP,
                    Weight::NORMAL,
                    title_color,
                ),
            ];
            for (line, top, weight, color) in lines {
                let room = (cell.w - 2 * switcher::TEXT_INSET) as f32;
                let (line, width) = self.fitted(line, weight, room);
                let width = width.min(room);
                let left = cell.x as f32 + (cell.w as f32 - width) / 2.0;
                let area = Rect::new(cell.x, cell.y + top, cell.w, LINE_HEIGHT as i32);
                self.text(&mut pixmap, &line, left, room, area, weight, color, s);
            }
        }
        Some(PaintedSwitcher {
            background,
            foreground: pixmap,
            size: layout.size,
        })
    }

    /// Paints a floating drag-and-drop badge shown next to the pointer while
    /// dragging files across applications.
    pub fn drag_badge(
        &mut self,
        title: &str,
        subtitle: &str,
        is_dir: bool,
        theme: &Theme,
        scale: Scale,
    ) -> Option<(Pixmap, Size)> {
        const MIN_W: f32 = 156.0;
        const MAX_W: f32 = 280.0;
        const HEIGHT: f32 = 44.0;
        const PAD_X: f32 = 12.0;
        const ICON_SIZE: f32 = 16.0;
        const ICON_GAP: f32 = 10.0;
        const RADIUS: f32 = 10.0;

        let max_text_room = MAX_W - PAD_X * 2.0 - ICON_SIZE - ICON_GAP;
        let (title_text, title_w) = self.fitted(title, Weight::SEMIBOLD, max_text_room);
        let (sub_text, sub_w) = self.fitted(subtitle, Weight::NORMAL, max_text_room);
        let content_w = title_w.max(sub_w);
        let logical_w = (PAD_X * 2.0 + ICON_SIZE + ICON_GAP + content_w)
            .clamp(MIN_W, MAX_W)
            .ceil() as i32;
        let size = Size::new(logical_w, HEIGHT as i32);
        let s = scale.get() as f32;
        let mut pixmap = canvas(size, scale)?;

        // Solid-leaning glass fill so the badge remains crisp over bright or dark apps.
        let bg = Rgba {
            a: theme.glass_strong.a.max(238),
            ..theme.glass_strong
        };
        let rect = rounded_rect(0.75, 0.75, size.w as f32 - 1.5, HEIGHT - 1.5, [RADIUS; 4])?;
        fill(&mut pixmap, &rect, bg, s);
        outline(&mut pixmap, &rect, theme.accent, 1.5, s);

        // Simple crisp folder or document icon painted in the accent color.
        let ix = PAD_X;
        let iy = (HEIGHT - ICON_SIZE) / 2.0;
        if let Some(icon_path) = drag_item_icon(ix, iy, ICON_SIZE, is_dir) {
            fill(&mut pixmap, &icon_path, theme.accent, s);
        }

        let text_x = PAD_X + ICON_SIZE + ICON_GAP;
        let text_room = (size.w as f32 - text_x - PAD_X).max(16.0);
        let title_area = Rect::new(text_x as i32, 5, text_room as i32, 18);
        self.text(
            &mut pixmap,
            &title_text,
            text_x,
            text_room,
            title_area,
            Weight::SEMIBOLD,
            theme.text,
            s,
        );
        let sub_area = Rect::new(text_x as i32, 22, text_room as i32, 17);
        self.text(
            &mut pixmap,
            &sub_text,
            text_x,
            text_room,
            sub_area,
            Weight::NORMAL,
            theme.accent,
            s,
        );

        Some((pixmap, size))
    }

    /// `text`, cut with an ellipsis so that it holds in `room` pixels, and
    /// its width. The cut is found by halves (a few shapings, not one per
    /// character), and remembered.
    fn fitted(&mut self, text: &str, weight: Weight, room: f32) -> (String, f32) {
        let key = (text.to_owned(), weight.0, room.to_bits());
        if let Some(known) = self.fitted.get(&key) {
            return known.clone();
        }
        let found = self.fit(text, weight, room);
        if self.fitted.len() >= FITTED_CACHE {
            self.fitted.clear();
        }
        self.fitted.insert(key, found.clone());
        found
    }

    fn fit(&mut self, text: &str, weight: Weight, room: f32) -> (String, f32) {
        let whole = self.shaped(text, weight, 1.0).1;
        if whole <= room {
            return (text.to_owned(), whole);
        }
        let chars: Vec<char> = text.chars().collect();
        let candidate = |painter: &mut Self, kept: usize| {
            let line = format!("{}…", chars[..kept].iter().collect::<String>().trim_end());
            let width = painter.shaped(&line, weight, 1.0).1;
            (line, width)
        };
        // The longest start that fits: wider with each character kept.
        let (mut fits, mut too_long) = (0, chars.len());
        let mut best = candidate(self, 0);
        if best.1 > room {
            return (String::new(), 0.0);
        }
        while too_long - fits > 1 {
            let middle = fits + (too_long - fits) / 2;
            let tried = candidate(self, middle);
            if tried.1 <= room {
                fits = middle;
                best = tried;
            } else {
                too_long = middle;
            }
        }
        best
    }

    fn texts(
        &mut self,
        pixmap: &mut Pixmap,
        spec: &TitlebarSpec,
        theme: &Theme,
        area: Rect,
        s: f32,
    ) {
        let title_color = if spec.focused {
            theme.text
        } else {
            theme.text_muted
        };
        let left = area.x as f32;
        let room = area.w as f32;
        let used = self.text(
            pixmap,
            &spec.title,
            left,
            room,
            area,
            Weight::SEMIBOLD,
            title_color,
            s,
        );

        let rest = room - used - SUBTITLE_GAP;
        if !spec.subtitle.is_empty() && rest >= SUBTITLE_MIN_WIDTH {
            let left = left + used + SUBTITLE_GAP;
            self.text(
                pixmap,
                &spec.subtitle,
                left,
                rest,
                area,
                Weight::NORMAL,
                theme.text_muted,
                s,
            );
        }
    }

    /// Lays out one line of text, `s` times larger, and measures it.
    fn shaped(&mut self, text: &str, weight: Weight, s: f32) -> (Buffer, f32) {
        let family = if self.has_ui_font {
            Family::Name(UI_FONT)
        } else {
            Family::SansSerif
        };
        let attrs = Attrs::new().family(family).weight(weight);

        let metrics = TextMetrics::new(FONT_SIZE * s, LINE_HEIGHT * s);
        let mut buffer = Buffer::new(&mut self.fonts, metrics);
        buffer.set_wrap(Wrap::None);
        buffer.set_size(None, Some(LINE_HEIGHT * s));
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.fonts, false);
        let width = buffer
            .layout_runs()
            .map(|run| run.line_w)
            .fold(0.0, f32::max);
        (buffer, width)
    }

    /// Draws one line of text, cut at `room` pixels (logical, like every
    /// place given), on a pixmap `s` times larger. Returns the width used.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        left: f32,
        room: f32,
        area: Rect,
        weight: Weight,
        color: Rgba,
        s: f32,
    ) -> f32 {
        if text.is_empty() || room <= 0.0 {
            return 0.0;
        }
        let (mut buffer, width) = self.shaped(text, weight, s);
        let width = width / s;

        let origin_x = (left * s).round() as i32;
        let top = area.y as f32 + ((area.h as f32 - LINE_HEIGHT) / 2.0).round();
        let origin_y = (top * s).round() as i32;
        let clip_right = ((left + room) * s).floor() as i32;
        let pixmap_width = pixmap.width() as i32;
        let pixmap_height = pixmap.height() as i32;
        let ink = TextColor::rgba(color.r, color.g, color.b, color.a);
        buffer.draw(
            &mut self.fonts,
            &mut self.glyphs,
            ink,
            |x, y, w, h, color| {
                let [r, g, b, a] = color.as_rgba();
                if a == 0 {
                    return;
                }
                for dy in 0..h as i32 {
                    for dx in 0..w as i32 {
                        let (px, py) = (origin_x + x + dx, origin_y + y + dy);
                        let inside = px >= 0 && px < pixmap_width.min(clip_right);
                        if inside && py >= 0 && py < pixmap_height {
                            let index = (py * pixmap_width + px) as usize;
                            blend(&mut pixmap.pixels_mut()[index], [r, g, b, a]);
                        }
                    }
                }
            },
        );
        width.min(room)
    }
}

/// Source-over of a straight color onto a premultiplied pixel.
fn blend(pixel: &mut PremultipliedColorU8, [r, g, b, a]: [u8; 4]) {
    let alpha = u32::from(a);
    let over = |source: u8, under: u8| {
        ((u32::from(source) * alpha + u32::from(under) * (255 - alpha) + 127) / 255) as u8
    };
    let blended = PremultipliedColorU8::from_rgba(
        over(r, pixel.red()),
        over(g, pixel.green()),
        over(b, pixel.blue()),
        over(255, pixel.alpha()),
    );
    // Each channel is at most the new alpha, so the color is always valid.
    if let Some(blended) = blended {
        *pixel = blended;
    }
}

/// Where the light of a metallic theme rests along an edge (`coquille_ui`
/// moves it under the pointer; painted pixmaps keep it there).
const SHINE_REST: f32 = 0.24;
/// How far the bright part of an edge spreads on each side of the light.
const SHINE_SPREAD: f32 = 0.22;

/// The lit edge of a metallic theme, `height` high, along `x..x + width`
/// at `y`: dim at both ends, bright around the light, its peak at rest.
#[allow(clippy::too_many_arguments)]
fn metal_edge(
    pixmap: &mut Pixmap,
    metal: &coquille_theme::Metal,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    opacity: f32,
    s: f32,
) {
    use tiny_skia::{GradientStop, LinearGradient, Point, Rect as SkiaRect, SpreadMode};

    if width <= 0.0 {
        return;
    }
    let color = |color: Rgba| {
        let alpha = (f32::from(color.a) * opacity).round() as u8;
        Color::from_rgba8(color.r, color.g, color.b, alpha)
    };
    let stops = vec![
        GradientStop::new(0.0, color(metal.border_dim)),
        GradientStop::new(SHINE_REST - SHINE_SPREAD, color(metal.border_mid)),
        GradientStop::new(SHINE_REST, color(metal.shine_peak)),
        GradientStop::new(SHINE_REST + SHINE_SPREAD, color(metal.border_mid)),
        GradientStop::new(1.0, color(metal.border_dim)),
    ];
    let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + width, y),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let Some(rect) = SkiaRect::from_xywh(x, y, width, height) else {
        return;
    };
    let mut paint = Paint {
        shader,
        ..Paint::default()
    };
    paint.anti_alias = true;
    pixmap.fill_rect(rect, &paint, Transform::from_scale(s, s), None);
}

fn paint(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(color.r, color.g, color.b, color.a));
    paint.anti_alias = true;
    paint
}

/// A transparent pixmap for something of logical `size`: as many pixels as
/// its screen shows it with. Everything is then drawn in logical units,
/// `s` times larger (`fill`, `stroke`, `outline`, `text`).
fn canvas(size: Size, scale: Scale) -> Option<Pixmap> {
    let pixels = scale.physical(size);
    Pixmap::new(pixels.w.try_into().ok()?, pixels.h.try_into().ok()?)
}

fn fill(pixmap: &mut Pixmap, path: &Path, color: Rgba, s: f32) {
    pixmap.fill_path(
        path,
        &paint(color),
        FillRule::Winding,
        Transform::from_scale(s, s),
        None,
    );
}

fn stroke(pixmap: &mut Pixmap, path: &Path, color: Rgba, s: f32) {
    outline(pixmap, path, color, ICON_STROKE, s);
}

fn outline(pixmap: &mut Pixmap, path: &Path, color: Rgba, width: f32, s: f32) {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(
        path,
        &paint(color),
        &stroke,
        Transform::from_scale(s, s),
        None,
    );
}

/// Small folder or document glyph inside the floating drag-and-drop badge.
fn drag_item_icon(x: f32, y: f32, size: f32, is_dir: bool) -> Option<Path> {
    let mut pb = PathBuilder::new();
    if is_dir {
        let top = y + size * 0.14;
        let tab_r = x + size * 0.44;
        let step_y = y + size * 0.30;
        let right = x + size;
        let bottom = y + size * 0.88;
        pb.move_to(x + 1.5, top);
        pb.line_to(tab_r, top);
        pb.line_to(tab_r + 2.0, step_y);
        pb.line_to(right - 1.5, step_y);
        pb.line_to(right, step_y + 1.5);
        pb.line_to(right, bottom - 1.5);
        pb.line_to(right - 1.5, bottom);
        pb.line_to(x + 1.5, bottom);
        pb.line_to(x, bottom - 1.5);
        pb.line_to(x, top + 1.5);
        pb.close();
    } else {
        let left = x + size * 0.14;
        let right = x + size * 0.86;
        let top = y + size * 0.06;
        let bottom = y + size * 0.94;
        let fold = size * 0.28;
        pb.move_to(left, top);
        pb.line_to(right - fold, top);
        pb.line_to(right, top + fold);
        pb.line_to(right, bottom);
        pb.line_to(left, bottom);
        pb.close();
    }
    pb.finish()
}

/// A rectangle with fully rounded ends, drawn `inset` pixels inside `rect`.
fn pill(rect: Rect, inset: f32) -> Option<Path> {
    let (w, h) = (rect.w as f32 - 2.0 * inset, rect.h as f32 - 2.0 * inset);
    let (x, y) = (rect.x as f32 + inset, rect.y as f32 + inset);
    rounded_rect(x, y, w, h, [h / 2.0; 4])
}

/// A rectangle with one radius per corner: top-left, top-right, bottom-right,
/// bottom-left.
fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radii: [f32; 4]) -> Option<Path> {
    // Control-point distance that makes a cubic Bézier look like a quarter circle.
    const KAPPA: f32 = 0.552_284_8;
    let limit = (w.min(h) / 2.0).max(0.0);
    let [tl, tr, br, bl] = radii.map(|radius| radius.clamp(0.0, limit));
    let (right, bottom) = (x + w, y + h);

    let mut path = PathBuilder::new();
    path.move_to(x + tl, y);
    path.line_to(right - tr, y);
    path.cubic_to(
        right - tr + tr * KAPPA,
        y,
        right,
        y + tr - tr * KAPPA,
        right,
        y + tr,
    );
    path.line_to(right, bottom - br);
    path.cubic_to(
        right,
        bottom - br + br * KAPPA,
        right - br + br * KAPPA,
        bottom,
        right - br,
        bottom,
    );
    path.line_to(x + bl, bottom);
    path.cubic_to(
        x + bl - bl * KAPPA,
        bottom,
        x,
        bottom - bl + bl * KAPPA,
        x,
        bottom - bl,
    );
    path.line_to(x, y + tl);
    path.cubic_to(x, y + tl - tl * KAPPA, x + tl - tl * KAPPA, y, x + tl, y);
    path.close();
    path.finish()
}

/// An open path tracing the top edge of a titlebar and its rounded corners.
fn titlebar_rim(w: f32, _h: f32, radius: f32) -> Option<Path> {
    const KAPPA: f32 = 0.552_284_8;
    let r = radius.clamp(0.0, w / 2.0);
    let mut builder = PathBuilder::new();
    let y = 0.5;
    builder.move_to(0.5, r);
    builder.cubic_to(0.5, r - r * KAPPA, r - r * KAPPA, y, r, y);
    builder.line_to(w - 0.5 - r, y);
    builder.cubic_to(
        w - 0.5 - r + r * KAPPA,
        y,
        w - 0.5,
        r - r * KAPPA,
        w - 0.5,
        r,
    );
    builder.finish()
}

/// The line icon of a title bar button, centered in its cell.
fn button_icon(button: TitlebarButton, cell: Rect) -> Option<Path> {
    let glyph = match button {
        TitlebarButton::Minimize => Glyph::Dash,
        TitlebarButton::Maximize => Glyph::Square,
        TitlebarButton::Close => Glyph::Cross,
    };
    line_icon(glyph, cell, 5.0)
}

/// What a button shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Glyph {
    /// Minimize.
    Dash,
    /// Maximize.
    Square,
    /// Put a maximized window back: two squares, one behind the other.
    Restore,
    /// Close.
    Cross,
}

/// The line drawing of `glyph`, `reach` pixels around the center of `cell`.
fn line_icon(glyph: Glyph, cell: Rect, reach: f32) -> Option<Path> {
    let cx = cell.x as f32 + cell.w as f32 / 2.0;
    let cy = cell.y as f32 + cell.h as f32 / 2.0;
    let mut path = PathBuilder::new();
    let mut lines = |points: &[(f32, f32)]| {
        for (index, (x, y)) in points.iter().enumerate() {
            if index == 0 {
                path.move_to(cx + x, cy + y);
            } else {
                path.line_to(cx + x, cy + y);
            }
        }
    };
    let r = reach;
    match glyph {
        Glyph::Dash => lines(&[(-r - 0.5, 0.0), (r + 0.5, 0.0)]),
        Glyph::Cross => {
            lines(&[(-r, -r), (r, r)]);
            lines(&[(r, -r), (-r, r)]);
        }
        Glyph::Square => lines(&[(-r, -r), (r, -r), (r, r), (-r, r), (-r, -r)]),
        Glyph::Restore => {
            // The front square, low on the left, and what shows of the one
            // behind it, high on the right.
            let s = (r * 0.5).round();
            lines(&[
                (-r, -r + s),
                (r - s, -r + s),
                (r - s, r),
                (-r, r),
                (-r, -r + s),
            ]);
            lines(&[
                (-r + s, -r + s),
                (-r + s, -r),
                (r, -r),
                (r, r - s),
                (r - s, r - s),
            ]);
        }
    }
    path.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(pixmap: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let color = pixmap.pixel(x, y).unwrap();
        [color.red(), color.green(), color.blue(), color.alpha()]
    }

    #[test]
    fn the_top_corners_are_cut_and_the_bottom_ones_are_square() {
        let path = rounded_rect(0.0, 0.0, 100.0, 38.0, [12.0, 12.0, 0.0, 0.0]).unwrap();
        let mut pixmap = Pixmap::new(100, 38).unwrap();

        fill(&mut pixmap, &path, Rgba::WHITE, 1.0);

        assert_eq!(pixel(&pixmap, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixmap, 99, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&pixmap, 0, 37), [255, 255, 255, 255]);
        assert_eq!(pixel(&pixmap, 99, 37), [255, 255, 255, 255]);
        assert_eq!(pixel(&pixmap, 50, 0), [255, 255, 255, 255]);
    }

    #[test]
    fn a_metal_edge_is_brightest_where_the_light_rests() {
        let metal = coquille_theme::Metal::GOLD;
        let mut pixmap = Pixmap::new(200, 4).unwrap();

        metal_edge(&mut pixmap, &metal, 0.0, 0.0, 200.0, 2.0, 1.0, 1.0);

        let light = pixel(&pixmap, 48, 0);
        let end = pixel(&pixmap, 199, 0);
        assert!(light[3] > end[3], "{light:?} vs {end:?}");
        assert!(light[0] > 200, "{light:?}");
        // Only the top edge is lit.
        assert_eq!(pixel(&pixmap, 48, 3), [0, 0, 0, 0]);
    }

    #[test]
    fn a_radius_larger_than_the_shape_is_reduced_to_fit() {
        let path = rounded_rect(0.0, 0.0, 10.0, 10.0, [50.0; 4]).unwrap();

        let bounds = path.bounds();
        assert_eq!((bounds.width(), bounds.height()), (10.0, 10.0));
    }

    #[test]
    fn blending_an_opaque_color_replaces_the_pixel() {
        let mut pixel = PremultipliedColorU8::from_rgba(10, 20, 30, 255).unwrap();

        blend(&mut pixel, [200, 100, 50, 255]);

        assert_eq!(
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()],
            [200, 100, 50, 255]
        );
    }

    #[test]
    fn blending_a_transparent_color_keeps_the_pixel() {
        let mut pixel = PremultipliedColorU8::from_rgba(10, 20, 30, 255).unwrap();

        blend(&mut pixel, [200, 100, 50, 0]);

        assert_eq!(
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()],
            [10, 20, 30, 255]
        );
    }

    #[test]
    fn blending_half_way_mixes_both_colors() {
        let mut pixel = PremultipliedColorU8::from_rgba(0, 0, 0, 255).unwrap();

        blend(&mut pixel, [255, 255, 255, 128]);

        assert_eq!(
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()],
            [128, 128, 128, 255]
        );
    }

    #[test]
    fn every_button_has_an_icon_inside_its_cell() {
        let cell = Rect::new(100, 0, 38, 38);
        for button in [
            TitlebarButton::Minimize,
            TitlebarButton::Maximize,
            TitlebarButton::Close,
        ] {
            let bounds = button_icon(button, cell).unwrap().bounds();

            assert!(
                bounds.left() >= 100.0 && bounds.right() <= 138.0,
                "{button:?}"
            );
            assert!(bounds.top() >= 0.0 && bounds.bottom() <= 38.0, "{button:?}");
        }
    }

    fn group(capsules: Vec<CapsuleSpec>) -> GroupSpec {
        GroupSpec {
            size: Size::new(600, 32),
            capsules,
            hovered: None,
            theme: ThemeKind::Light,
            accent: Theme::new(ThemeKind::Light).accent,
            maximized: false,
            avoid: None,
            scale: Scale::ONE,
        }
    }

    fn capsule(label: &str, shown: bool) -> CapsuleSpec {
        CapsuleSpec {
            label: label.to_owned(),
            icon: None,
            badge: [0x2f, 0x6f, 0xed],
            shown,
            focused: false,
            minimized: false,
        }
    }

    #[test]
    fn a_group_is_painted_as_large_as_its_band_and_clear_around_its_box() {
        let spec = group(vec![capsule("kitty", true), capsule("Discord", false)]);

        let painted = Painter::new().capsule_group(&spec).unwrap();

        assert_eq!((painted.pixmap.width(), painted.pixmap.height()), (600, 32));
        assert_eq!(painted.layout.capsules.len(), 2);
        assert_eq!(pixel(&painted.pixmap, 2, 16), [0, 0, 0, 0]);
        let middle = painted.layout.rect.x + painted.layout.rect.w / 2;
        assert_ne!(pixel(&painted.pixmap, middle as u32, 1)[3], 0);
    }

    #[test]
    fn the_capsule_of_the_active_window_is_ringed_with_the_accent() {
        let mut spec = group(vec![capsule("kitty", true)]);
        spec.capsules[0].focused = true;

        let painted = Painter::new().capsule_group(&spec).unwrap();

        let cell = painted.layout.capsules[0].rect;
        let top = pixel(&painted.pixmap, (cell.x + cell.w / 2) as u32, cell.y as u32);
        assert_eq!(&top[..3], &[0x5b, 0x63, 0xe6]);
    }

    #[test]
    fn at_twice_the_scale_a_group_has_twice_the_pixels_and_the_same_layout() {
        let spec = group(vec![capsule("kitty", true), capsule("Discord", false)]);
        let doubled = GroupSpec {
            scale: Scale::new(2.0),
            ..spec.clone()
        };
        let mut painter = Painter::new();

        let single = painter.capsule_group(&spec).unwrap();
        let double = painter.capsule_group(&doubled).unwrap();

        assert_eq!((double.pixmap.width(), double.pixmap.height()), (1200, 64));
        assert_eq!(double.layout, single.layout);
        let middle = single.layout.rect.x + single.layout.rect.w / 2;
        assert_ne!(pixel(&double.pixmap, middle as u32 * 2, 2)[3], 0);
        assert_eq!(pixel(&double.pixmap, 4, 32), [0, 0, 0, 0]);
    }

    fn switcher_spec(count: usize, scale: Scale) -> SwitcherSpec {
        let tile = |index: usize| SwitcherTile {
            label: format!("Appli {index}"),
            title: "Une fenêtre au titre bien trop long pour sa tuile".into(),
            icon: None,
            badge: [90, 120, 200],
            minimized: index == 2,
        };
        SwitcherSpec {
            tiles: (0..count).map(tile).collect(),
            screen_width: 3440,
            theme: ThemeKind::Light,
            accent: Theme::new(ThemeKind::Light).accent,
            scale,
        }
    }

    #[test]
    fn the_switcher_is_as_large_as_its_layout_at_any_scale() {
        let mut painter = Painter::new();

        let single = painter.switcher(&switcher_spec(3, Scale::ONE)).unwrap();
        let double = painter
            .switcher(&switcher_spec(3, Scale::new(2.0)))
            .unwrap();

        assert_eq!(single.size, SwitcherLayout::new(3, 3440).size);
        assert_eq!(double.size, single.size);
        assert_eq!(double.foreground.width(), 2 * single.foreground.width());
        assert_eq!(double.background.width(), double.foreground.width());
    }

    #[test]
    fn no_tile_is_ringed_in_the_painting() {
        let spec = switcher_spec(3, Scale::ONE);
        let painted = Painter::new().switcher(&spec).unwrap();
        let layout = SwitcherLayout::new(3, 3440);
        let accent = spec.accent;
        // On the left edge of a tile, half way down.
        let ring_of = |pixmap: &Pixmap, tile: Rect| {
            let at = pixel(pixmap, tile.x as u32 + 1, (tile.y + tile.h / 2) as u32);
            at[2].abs_diff(accent.b) < 40 && at[0].abs_diff(accent.r) < 40
        };
        for tile in &layout.tiles {
            assert!(!ring_of(&painted.foreground, *tile));
            assert!(!ring_of(&painted.background, *tile));
        }
        // The background is under the tiles, the foreground clear there.
        let middle = |pixmap: &Pixmap| pixel(pixmap, 4, (layout.size.h / 2) as u32)[3];
        assert_ne!(middle(&painted.background), 0);
        assert_eq!(middle(&painted.foreground), 0);
    }

    #[test]
    fn the_chosen_window_is_tinted_and_ringed_with_the_accent() {
        let accent = Theme::new(ThemeKind::Light).accent;
        let cell = Rect::new(16, 16, 160, 120);
        let [(tint_cell, tint, fill), (ring_cell, ring, border)] = switcher_selection(cell, accent);
        assert_eq!((tint_cell, ring_cell), (cell, cell));
        assert_eq!((tint, fill), (accent.with_alpha(40), 0));
        assert_eq!((ring, border), (accent, 2));
    }

    #[test]
    fn a_long_title_is_cut_with_an_ellipsis() {
        let mut painter = Painter::new();

        let (fitted, width) =
            painter.fitted("Une fenêtre au titre bien trop long", Weight::NORMAL, 80.0);

        assert!(fitted.ends_with('…'), "{fitted}");
        assert!(width <= 80.0);
        assert_eq!(painter.shaped(&fitted, Weight::NORMAL, 1.0).1, width);
        assert_eq!(painter.fitted("Kitty", Weight::NORMAL, 80.0).0, "Kitty");
    }

    #[test]
    fn the_cut_found_by_halves_is_the_longest_that_fits() {
        let mut painter = Painter::new();
        let text = "Une fenêtre au titre bien trop long pour sa tuile, vraiment";
        for room in [12.0, 40.0, 80.0, 133.0, 200.0] {
            let (found, _) = painter.fitted(text, Weight::NORMAL, room);
            // One character at a time, as it was done before.
            let mut kept: Vec<char> = text.chars().collect();
            let mut expected = String::new();
            while !kept.is_empty() {
                kept.pop();
                let candidate = format!("{}…", kept.iter().collect::<String>().trim_end());
                if painter.shaped(&candidate, Weight::NORMAL, 1.0).1 <= room {
                    expected = candidate;
                    break;
                }
            }
            assert_eq!(found, expected, "room {room}");
        }
        // Not even the ellipsis holds.
        assert_eq!(painter.fitted(text, Weight::NORMAL, 2.0).0, "");
    }

    #[test]
    fn a_switcher_without_window_is_not_painted() {
        assert!(
            Painter::new()
                .switcher(&switcher_spec(0, Scale::ONE))
                .is_none()
        );
    }

    #[test]
    fn a_group_without_capsule_is_not_painted() {
        assert!(Painter::new().capsule_group(&group(Vec::new())).is_none());
    }
}
