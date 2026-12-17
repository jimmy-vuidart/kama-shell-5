//! Colors, fonts and the few shapes every view of the shell shares.

pub use coquille_theme::ThemeKind;
use std::sync::atomic::{AtomicU8, Ordering};

use iced::font::{Family, Weight};
use iced::gradient::Linear;
use iced::overlay::menu;
use iced::widget::{button, container, pick_list, slider, text_input};
use iced::{Background, Border, Color, Font, Gradient, Radians, Shadow, Vector};

pub use coquille_theme::UiFont;

/// The font chosen in the settings, as the index of [`UiFont::ALL`].
static FONT: AtomicU8 = AtomicU8::new(0);

/// Writes every text in another font from the next drawing on. Texts drawn
/// in the default font of the program keep the one it started with.
pub fn set_font(font: UiFont) {
    let index = UiFont::ALL.iter().position(|known| *known == font);
    FONT.store(index.unwrap_or_default() as u8, Ordering::Relaxed);
}

/// The font chosen in the settings.
pub fn font() -> UiFont {
    let index = usize::from(FONT.load(Ordering::Relaxed));
    UiFont::ALL.get(index).copied().unwrap_or_default()
}

pub fn regular() -> Font {
    weighted(Weight::Normal)
}

pub fn medium() -> Font {
    weighted(Weight::Medium)
}

pub fn semibold() -> Font {
    weighted(Weight::Semibold)
}

pub fn bold() -> Font {
    weighted(Weight::Bold)
}

fn weighted(weight: Weight) -> Font {
    Font {
        family: Family::Name(font().family()),
        weight,
        ..Font::DEFAULT
    }
}

/// Unread counts, the close line of the menu, the power button.
pub const DANGER: Color = Color::from_rgb8(0xe5, 0x48, 0x4d);
/// The live level of a stream in the mixer.
pub const LEVEL: Color = Color::from_rgb8(0x3f, 0xb9, 0x50);

/// The colors of a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub kind: coquille_theme::ThemeKind,
    /// Whether the theme is dark (dark or gold).
    pub dark: bool,
    pub accent: Color,
    /// The bar and its menu.
    pub bar: Color,
    pub bar_border: Color,
    /// The launcher and the mixer.
    pub panel: Color,
    /// The control center.
    pub block: Color,
    /// Tiles and buttons that stand out of a block.
    pub card: Color,
    pub hover: Color,
    pub separator: Color,
    pub text: Color,
    pub muted: Color,
    /// What dims the rest of the screen behind a popover.
    pub scrim: Color,
    pub glass: Color,
    pub glass_strong: Color,
    /// The veil over the liquid glass of the dock and its notifications,
    /// and the bright edge of what sits on it.
    pub glass_clear: Color,
    pub rim: Color,
    pub rim_bright: Color,
    pub shadow: Color,
    /// Text and icons on an accent fill.
    ink: Color,
    /// Secondary text: between `text` and `muted`.
    pub text_secondary: Color,
    /// The brushed metal of the gold theme (`docs/nouveau_design/`).
    pub metal: Option<Metal>,
}

/// The metal of a theme, in iced colors (see `coquille_theme::Metal`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metal {
    pub border_dim: Color,
    pub border_mid: Color,
    pub shine_peak: Color,
    pub btn_shine_edge: Color,
    pub btn_shine_core: Color,
    pub active_shine_core: Color,
    pub active_base: [Color; 5],
    pub active_text: Color,
    pub active_sub: Color,
    pub active_border: Color,
    pub accent_soft: Color,
}

fn to_iced(c: coquille_theme::Color) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, f32::from(c.a) / 255.0)
}

impl From<coquille_theme::Metal> for Metal {
    fn from(metal: coquille_theme::Metal) -> Self {
        Self {
            border_dim: to_iced(metal.border_dim),
            border_mid: to_iced(metal.border_mid),
            shine_peak: to_iced(metal.shine_peak),
            btn_shine_edge: to_iced(metal.btn_shine_edge),
            btn_shine_core: to_iced(metal.btn_shine_core),
            active_shine_core: to_iced(metal.active_shine_core),
            active_base: metal.active_base.map(to_iced),
            active_text: to_iced(metal.active_text),
            active_sub: to_iced(metal.active_sub),
            active_border: to_iced(metal.active_border),
            accent_soft: to_iced(metal.accent_soft),
        }
    }
}

impl Palette {
    /// The colors of `theme`, with the accent the user chose (ignored by
    /// the gold theme, which imposes its own).
    pub fn new(kind: ThemeKind, accent: Option<Color>) -> Self {
        let tokens = coquille_theme::Tokens::new(kind);
        let accent = match kind {
            coquille_theme::ThemeKind::Gold => None,
            _ => accent,
        };
        let glass = to_iced(tokens.glass);
        let glass_strong = to_iced(tokens.glass_strong);
        let rim = to_iced(tokens.rim);
        let glass_clear = to_iced(tokens.glass_clear);
        let rim_bright = to_iced(tokens.rim_bright);
        let card = to_iced(tokens.card);
        let hover = to_iced(tokens.hover);
        let separator = to_iced(tokens.separator);
        let text = to_iced(tokens.text);
        let muted = to_iced(tokens.muted);
        let scrim = to_iced(tokens.scrim);
        let shadow = to_iced(tokens.shadow);
        Self {
            kind,
            dark: kind.is_dark(),
            accent: accent.unwrap_or_else(|| to_iced(tokens.accent)),
            bar: glass,
            bar_border: rim,
            panel: glass,
            block: card,
            card,
            hover,
            separator,
            text,
            muted,
            scrim,
            glass,
            glass_strong,
            glass_clear,
            rim,
            rim_bright,
            shadow,
            ink: to_iced(tokens.on_accent),
            text_secondary: tokens
                .metal
                .map_or(text, |metal| to_iced(metal.text_secondary)),
            metal: tokens.metal.map(Metal::from),
        }
    }

    /// The soft shadow of what floats above the windows; the light theme
    /// needs it more than the dark one.
    pub fn shadow(&self) -> Shadow {
        Shadow {
            color: self.shadow,
            offset: Vector::new(0.0, 4.0),
            blur_radius: 22.0,
        }
    }

    /// The wider shadow of the dock, lying on the bottom edge.
    pub fn dock_shadow(&self) -> Shadow {
        Shadow {
            color: self.shadow,
            offset: Vector::new(0.0, 6.0),
            blur_radius: 28.0,
        }
    }

    /// The faint shadow of an app tile sitting on a glass dock.
    pub fn tile_shadow(&self) -> Shadow {
        Shadow {
            color: if self.dark {
                Color::from_rgba8(0, 0, 0, 0.22)
            } else {
                Color::from_rgba8(50, 40, 95, 0.12)
            },
            offset: Vector::new(0.0, 1.5),
            blur_radius: 6.0,
        }
    }

    /// The shadow of a tile under the pointer: it rises a little.
    pub fn tile_shadow_lifted(&self) -> Shadow {
        Shadow {
            offset: Vector::new(0.0, 3.0),
            blur_radius: 10.0,
            ..self.tile_shadow()
        }
    }

    /// A color the accent can be read on.
    pub fn on_accent(&self) -> Color {
        self.ink
    }

    /// What fills an active or chosen element: polished gold in a metallic
    /// theme (kama-foundry's primary button; its moving beam comes from
    /// `crate::shine`), the accent elsewhere.
    pub fn active_fill(&self) -> Background {
        match self.metal {
            Some(metal) => brushed(metal),
            None => Background::Color(self.accent),
        }
    }

    /// The edge of an active element: a light rim on metal, none elsewhere.
    pub fn active_border(&self, radius: f32) -> Border {
        Border {
            color: self
                .metal
                .map_or(Color::TRANSPARENT, |metal| metal.active_border),
            width: if self.metal.is_some() { 1.0 } else { 0.0 },
            radius: radius.into(),
        }
    }

    /// Text on an active element (see `active_fill`).
    pub fn active_text(&self) -> Color {
        self.metal.map_or(self.ink, |metal| metal.active_text)
    }

    /// Secondary text on an active element.
    pub fn active_sub(&self) -> Color {
        self.metal
            .map_or(alpha(self.ink, 0.8), |metal| metal.active_sub)
    }

    /// The halo of a focused field: `accent_soft` on metal.
    pub fn focus_halo(&self) -> Color {
        self.metal
            .map_or(alpha(self.accent, 0.35), |metal| metal.accent_soft)
    }
}

/// Polished metal: the 135° gradient of kama-foundry's gold buttons.
fn brushed(metal: Metal) -> Background {
    let linear = coquille_theme::Metal::ACTIVE_STOPS
        .into_iter()
        .zip(metal.active_base)
        .fold(
            Linear::new(Radians(135f32.to_radians())),
            |linear, (offset, color)| linear.add_stop(offset, color),
        );
    Background::Gradient(Gradient::Linear(linear))
}

/// A container filled like an active element (see `Palette::active_fill`).
pub fn active(palette: Palette, radius: f32) -> container::Style {
    container::Style {
        background: Some(palette.active_fill()),
        border: palette.active_border(radius),
        text_color: Some(palette.active_text()),
        ..container::Style::default()
    }
}

/// A button filled like an active element, a little lighter under the
/// pointer.
pub fn active_button(
    palette: Palette,
    radius: f32,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = match (palette.metal, hovered) {
            (Some(_), _) => palette.active_fill(),
            (None, true) => Background::Color(mix(palette.accent, Color::WHITE, 0.12)),
            (None, false) => Background::Color(palette.accent),
        };
        button::Style {
            background: Some(background),
            border: palette.active_border(radius),
            text_color: palette.active_text(),
            ..button::Style::default()
        }
    }
}

/// `#rrggbb` as a color.
pub fn parse_color(text: &str) -> Option<Color> {
    coquille_theme::Color::parse(text).map(|c| Color::from_rgb8(c.r, c.g, c.b))
}

/// A filled rounded rectangle.
pub fn fill(color: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            radius: radius.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// A filled rounded rectangle with a hairline around it.
pub fn outlined(color: Color, line: Color, radius: f32) -> container::Style {
    container::Style {
        border: Border {
            color: line,
            width: 1.0,
            radius: radius.into(),
        },
        ..fill(color, radius)
    }
}

/// The veil over liquid glass: the compositor bends and lights what is
/// behind (`Command::SetGlass`), the panel only tints it a little.
pub fn liquid_glass(palette: Palette, radius: f32) -> container::Style {
    container::Style {
        shadow: palette.dock_shadow(),
        ..fill(palette.glass_clear, radius)
    }
}

/// A tactile tile with soft drop shadow for icons on glass.
pub fn tile_card(palette: Palette, hovered: bool, radius: f32) -> container::Style {
    if hovered {
        container::Style {
            background: Some(Background::Color(palette.hover)),
            border: Border {
                color: Color::from_rgba8(255, 255, 255, if palette.dark { 0.20 } else { 0.50 }),
                width: 0.5,
                radius: radius.into(),
            },
            shadow: palette.tile_shadow(),
            ..container::Style::default()
        }
    } else {
        container::Style {
            background: Some(Background::Color(Color::TRANSPARENT)),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..container::Style::default()
        }
    }
}

/// A button without a look of its own: its content decides, and its
/// background shows only under the pointer.
pub fn flat(hover: Color, radius: f32) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    tinted(Color::TRANSPARENT, hover, radius)
}

/// A button filled with `idle`, and with `hover` under the pointer.
pub fn tinted(
    idle: Color,
    hover: Color,
    radius: f32,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let color = match status {
            button::Status::Hovered | button::Status::Pressed => hover,
            button::Status::Active | button::Status::Disabled => idle,
        };
        button::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: radius.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

/// A slider filled with the accent up to its round handle.
pub fn slider_style(palette: Palette) -> slider::Style {
    let knob_bg = if palette.dark {
        palette.glass_strong
    } else {
        Color::WHITE
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (palette.accent.into(), palette.separator.into()),
            width: 4.0,
            border: Border {
                radius: 2.0.into(),
                ..Border::default()
            },
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius: 7.0 },
            background: knob_bg.into(),
            border_width: 1.0,
            border_color: palette.rim,
        },
    }
}

/// A list that unfolds, on a card: outlined with `idle` at rest, with the
/// accent when hovered or open.
pub fn pick_list_style(
    palette: Palette,
    status: pick_list::Status,
    idle: Color,
) -> pick_list::Style {
    let line = match status {
        pick_list::Status::Active => idle,
        pick_list::Status::Hovered | pick_list::Status::Opened { .. } => palette.accent,
    };
    pick_list::Style {
        text_color: palette.text,
        placeholder_color: palette.muted,
        handle_color: palette.muted,
        background: palette.card.into(),
        border: Border {
            color: line,
            width: 1.0,
            radius: 8.0.into(),
        },
    }
}

/// The menu a pick list unfolds: strong glass, the choice in the accent
/// (so it is never light on a dark or gold theme).
pub fn menu_style(palette: Palette) -> menu::Style {
    menu::Style {
        background: palette.glass_strong.into(),
        border: Border {
            color: palette.rim,
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: palette.text,
        selected_text_color: palette.on_accent(),
        selected_background: palette.accent.into(),
        shadow: palette.shadow(),
    }
}

/// A text field on a card, outlined with `line` (`width` thick, rounded by
/// `radius`); the selection is a veil of the accent.
pub fn field(palette: Palette, line: Color, width: f32, radius: f32) -> text_input::Style {
    text_input::Style {
        background: palette.card.into(),
        border: Border {
            color: line,
            width,
            radius: radius.into(),
        },
        icon: palette.muted,
        placeholder: palette.muted,
        value: palette.text,
        selection: alpha(palette.accent, 0.35),
    }
}

/// The outline of a field: the accent while it has the focus, `idle` else.
pub fn field_line(palette: Palette, status: text_input::Status, idle: Color) -> Color {
    match status {
        text_input::Status::Focused { .. } => palette.accent,
        _ => idle,
    }
}

/// `color` with another opacity.
pub fn alpha(color: Color, opacity: f32) -> Color {
    Color {
        a: opacity,
        ..color
    }
}

/// `over` laid on `under` with some opacity: a hover on a colored tile.
pub fn mix(under: Color, over: Color, opacity: f32) -> Color {
    let blend = |a: f32, b: f32| a + (b - a) * opacity;
    Color {
        r: blend(under.r, over.r),
        g: blend(under.g, over.g),
        b: blend(under.b, over.b),
        a: under.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_match_the_design() {
        let dark = Palette::new(ThemeKind::Dark, None);
        let light = Palette::new(ThemeKind::Light, None);

        assert_eq!(dark.accent, Color::from_rgb8(0x8f, 0x97, 0xff));
        assert_eq!(light.accent, Color::from_rgb8(0x5b, 0x63, 0xe6));
    }

    #[test]
    fn the_accent_of_the_configuration_replaces_the_one_of_the_theme() {
        let accent = parse_color("#ff8800");

        let palette = Palette::new(ThemeKind::Dark, accent);

        assert_eq!(palette.accent, Color::from_rgb8(0xff, 0x88, 0x00));
    }

    #[test]
    fn the_gold_theme_keeps_its_gold_and_writes_dark_on_it() {
        let gold = Palette::new(ThemeKind::Gold, parse_color("#ff8800"));

        assert!(gold.dark);
        assert_eq!(gold.accent, Color::from_rgb8(0xf5, 0xc9, 0x6a));
        assert_eq!(gold.on_accent(), Color::from_rgb8(0x14, 0x10, 0x09));
        assert_eq!(gold.active_text(), Color::from_rgb8(0x14, 0x10, 0x09));
        assert!(matches!(gold.active_fill(), Background::Gradient(_)));
        assert!(gold.metal.is_some());
    }

    #[test]
    fn the_plain_themes_fill_active_elements_with_the_accent() {
        let dark = Palette::new(ThemeKind::Dark, None);

        assert_eq!(dark.active_fill(), Background::Color(dark.accent));
        assert_eq!(dark.active_text(), dark.on_accent());
        assert_eq!(dark.on_accent(), Color::from_rgb8(0x0f, 0x12, 0x18));
        assert_eq!(
            Palette::new(ThemeKind::Light, None).on_accent(),
            Color::WHITE
        );
        assert!(dark.metal.is_none());
    }

    #[test]
    fn only_six_hexadecimal_digits_make_a_color() {
        assert_eq!(
            parse_color("#7aa7ff"),
            Some(Color::from_rgb8(0x7a, 0xa7, 0xff))
        );
        for text in ["7aa7ff", "#7aa7f", "#7aa7ffff", "#zzzzzz", ""] {
            assert_eq!(parse_color(text), None, "{text}");
        }
    }
}
