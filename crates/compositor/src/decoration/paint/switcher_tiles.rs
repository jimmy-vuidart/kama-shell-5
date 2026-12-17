//! Painting the window switcher: a tile per window with its icon and
//! title, the chosen one tinted and ringed with the accent.

use super::*;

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
    pub font: UiFont,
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

impl Painter {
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
}
