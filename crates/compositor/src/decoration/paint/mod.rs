//! Painting title bars and the window switcher to pixels, with tiny-skia
//! for shapes and cosmic-text for text. The switcher, the drag badge, the
//! splash letters and the drawing primitives have their own modules.

mod badge;
mod letters;
mod shapes;
mod switcher_tiles;

pub use letters::Letter;
use shapes::{
    blend, button_icon, canvas, fill, metal_edge, outline, rounded_rect, stroke, titlebar_rim,
};
pub use switcher_tiles::{SWITCHER_TILE_RADIUS, SwitcherSpec, SwitcherTile, switcher_selection};

use coquille_model::{Rect, Scale, Size};
use coquille_theme::UiFont;
use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics as TextMetrics, Shaping,
    SwashCache, Weight, Wrap,
};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint,
    PremultipliedColorU8, Stroke, Transform,
};

use super::icons::IconCache;
use super::layout::{TitlebarButton, TitlebarLayout};
use super::switcher::{self, SwitcherLayout};
use crate::theme::{Rgba, Theme, ThemeKind};

const FONT_SIZE: f32 = 13.0;

const LINE_HEIGHT: f32 = 18.0;

/// Space between the title and the subtitle.
const SUBTITLE_GAP: f32 = 10.0;

/// A subtitle squeezed below this width is not worth showing.
const SUBTITLE_MIN_WIDTH: f32 = 24.0;

const BADGE_RADIUS: f32 = 5.0;

const ICON_STROKE: f32 = 1.4;

/// Width of the accent ring around the chosen tile of the switcher.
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
    pub theme: ThemeKind,
    pub accent: Rgba,
    pub font: UiFont,
    pub corner_radius: i32,
    /// The scale of its screen: painted that many times larger.
    pub scale: Scale,
}

pub struct Painter {
    fonts: FontSystem,
    glyphs: SwashCache,
    /// The configured UI font family choice.
    font: UiFont,
    /// The family titles are written in; `None` while it is not installed.
    family: Option<&'static str>,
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
        let mut painter = Self {
            fonts: FontSystem::new(),
            glyphs: SwashCache::new(),
            font: UiFont::default(),
            family: None,
            icons: IconCache::default(),
            fitted: std::collections::HashMap::new(),
        };
        painter.set_font(UiFont::default());
        painter
    }

    /// The currently configured UI font.
    pub fn font(&self) -> UiFont {
        self.font
    }

    /// Writes titles in another font, or in the system sans-serif when it
    /// is not installed.
    pub fn set_font(&mut self, font: UiFont) {
        self.font = font;
        let wanted = font.family();
        let installed = self
            .fonts
            .db_mut()
            .faces()
            .any(|face| face.families.iter().any(|(name, _)| name == wanted));
        if !installed {
            tracing::info!("font {wanted} not found, using the system sans-serif");
        }
        let family = installed.then_some(wanted);
        if family != self.family {
            self.family = family;
            self.fitted.clear();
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
        let layout = TitlebarLayout::new(spec.size);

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

    pub fn screencast_card(
        &mut self,
        title: &str,
        app: &str,
        active: bool,
        theme: &Theme,
    ) -> Option<Pixmap> {
        use crate::screencast::{ACCEPT_BUTTON, CANCEL_BUTTON, PANEL_SIZE, STOP_BUTTON};

        let mut pixmap = canvas(PANEL_SIZE, Scale::ONE)?;
        let card = rounded_rect(
            0.0,
            0.0,
            PANEL_SIZE.w as f32,
            PANEL_SIZE.h as f32,
            [12.0; 4],
        )?;
        fill(&mut pixmap, &card, theme.backdrop, 1.0);
        outline(&mut pixmap, &card, theme.rim, 1.0, 1.0);
        let red = Rgba::rgb(0xd0_32_3f);
        let title_left = if active {
            let dot = rounded_rect(12.0, 16.0, 10.0, 10.0, [5.0; 4])?;
            fill(&mut pixmap, &dot, red, 1.0);
            30
        } else {
            12
        };
        for (text, rect, weight, color) in [
            (
                title,
                Rect::new(title_left, 8, PANEL_SIZE.w - title_left - 12, 24),
                Weight::SEMIBOLD,
                theme.text,
            ),
            (
                app,
                Rect::new(12, 32, PANEL_SIZE.w - 24, 20),
                Weight::NORMAL,
                theme.text_muted,
            ),
        ] {
            let (line, _) = self.fitted(text, weight, rect.w as f32);
            self.text(
                &mut pixmap,
                &line,
                rect.x as f32,
                rect.w as f32,
                rect,
                weight,
                color,
                1.0,
            );
        }
        let buttons: &[(Rect, &str, Rgba, Rgba)] = if active {
            &[(
                STOP_BUTTON,
                "Arrêter le partage",
                red,
                Rgba::rgb(0xff_ff_ff),
            )]
        } else {
            &[
                (CANCEL_BUTTON, "Annuler", theme.surface, theme.text),
                (
                    ACCEPT_BUTTON,
                    "Partager cet écran",
                    theme.glass_strong,
                    theme.text,
                ),
            ]
        };
        for &(rect, text, background, ink) in buttons {
            let shape = rounded_rect(
                rect.x as f32,
                rect.y as f32,
                rect.w as f32,
                rect.h as f32,
                [12.0; 4],
            )?;
            fill(&mut pixmap, &shape, background, 1.0);
            outline(&mut pixmap, &shape, theme.rim, 1.0, 1.0);
            let weight = Weight::SEMIBOLD;
            let (_, width) = self.shaped(text, weight, 1.0);
            let left = rect.x as f32 + (rect.w as f32 - width) / 2.0;
            self.text(&mut pixmap, text, left, width + 1.0, rect, weight, ink, 1.0);
        }
        Some(pixmap)
    }

    pub fn session_feedback(&mut self, reason: &str, hint: &str) -> Option<Pixmap> {
        let size = crate::lock::FEEDBACK_SIZE;
        let mut pixmap = canvas(size, Scale::ONE)?;
        let card = rounded_rect(0.0, 0.0, size.w as f32, size.h as f32, [12.0; 4])?;
        let theme = Theme::new(ThemeKind::Dark);
        fill(&mut pixmap, &card, theme.backdrop, 1.0);
        outline(&mut pixmap, &card, theme.rim, 1.0, 1.0);
        let width = size.w - 24;
        let mut lines = [String::new(), String::new()];
        let mut line = 0;
        for word in reason.split_whitespace() {
            let candidate = if lines[line].is_empty() {
                word.to_owned()
            } else {
                format!("{} {word}", lines[line])
            };
            if line == 0 && self.shaped(&candidate, Weight::SEMIBOLD, 1.0).1 > width as f32 {
                line = 1;
                lines[line] = word.to_owned();
            } else {
                lines[line] = candidate;
            }
        }
        for (text, top, weight) in [
            (lines[0].as_str(), 8, Weight::SEMIBOLD),
            (lines[1].as_str(), 30, Weight::SEMIBOLD),
            (hint, 60, Weight::NORMAL),
        ] {
            let area = Rect::new(12, top, width, 22);
            self.text(
                &mut pixmap,
                text,
                12.0,
                width as f32,
                area,
                weight,
                theme.text,
                1.0,
            );
        }
        Some(pixmap)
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
        let family = self.family.map_or(Family::SansSerif, Family::Name);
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
        for button in [TitlebarButton::Minimize, TitlebarButton::Close] {
            let bounds = button_icon(button, cell).unwrap().bounds();

            assert!(
                bounds.left() >= 100.0 && bounds.right() <= 138.0,
                "{button:?}"
            );
            assert!(bounds.top() >= 0.0 && bounds.bottom() <= 38.0, "{button:?}");
        }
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
            font: UiFont::default(),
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
}
