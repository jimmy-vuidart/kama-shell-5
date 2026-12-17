//! Appearance design tokens, palette colors and application fallback badges.
//!
//! Pure data crate without any graphical dependencies (no iced, no Wayland).

pub mod font;
pub mod gtk4;
pub mod shine;

pub use font::UiFont;
pub use gtk4::{Gtk4Options, nearest_gnome_accent_name, render_gtk3_css, render_gtk4_css};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum ThemeKind {
    #[default]
    Light,
    Dark,
    /// « Or métallique »: warm obsidian, smoked glass and brushed gold. A
    /// dark theme for the applications.
    Gold,
}

impl ThemeKind {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::Gold];

    /// The name written in `config.toml` (`theme = "gold"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Gold => "gold",
        }
    }

    /// The theme a name of `config.toml` stands for.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.as_str() == name)
    }

    /// Whether applications, icons and wallpapers take their dark variant.
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::Gold)
    }
}

/// The accent a theme shows: the gold theme imposes its own (the theme *is*
/// the accent); the others take the one the user chose, if any.
pub const fn effective_accent(kind: ThemeKind, chosen: Option<Color>) -> Color {
    match (kind, chosen) {
        (ThemeKind::Gold, _) | (_, None) => Tokens::new(kind).accent,
        (_, Some(chosen)) => chosen,
    }
}

/// WCAG relative luminance of an opaque sRGB color, in `0.0..=1.0`.
pub fn relative_luminance(color: Color) -> f32 {
    let channel = |value: u8| {
        let c = f32::from(value) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// WCAG contrast ratio between two opaque colors, from 1 to 21.
pub fn contrast_ratio(a: Color, b: Color) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// A straight (non-premultiplied) sRGB color with an alpha channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const WHITE: Self = Self::rgb(0xff_ff_ff);
    pub const BLACK: Self = Self::rgb(0x00_00_00);

    /// From `0xRRGGBB`, fully opaque.
    pub const fn rgb(hex: u32) -> Self {
        Self {
            r: (hex >> 16) as u8,
            g: (hex >> 8) as u8,
            b: hex as u8,
            a: 0xff,
        }
    }

    /// From discrete channels, with an alpha.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// From discrete channels, fully opaque.
    pub const fn rgb8(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 0xff }
    }

    /// From `[r, g, b]`, fully opaque.
    pub const fn from_array([r, g, b]: [u8; 3]) -> Self {
        Self { r, g, b, a: 0xff }
    }

    /// From `[r, g, b, a]`.
    pub const fn from_rgba_array([r, g, b, a]: [u8; 4]) -> Self {
        Self { r, g, b, a }
    }

    /// From `#rrggbb`, as written in the configuration.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let hex = u32::from_str_radix(digits, 16).ok()?;
        Some(Self::rgb(hex))
    }

    /// As `#rrggbb`, without the alpha channel.
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// Same color with a different alpha value.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Premultiplied components in `0.0..=1.0`, for GL shaders.
    pub fn premultiplied(self) -> [f32; 4] {
        let alpha = f32::from(self.a) / 255.0;
        let channel = |value: u8| f32::from(value) / 255.0 * alpha;
        [channel(self.r), channel(self.g), channel(self.b), alpha]
    }
}

/// Fixed danger color (power button, unread counts, close button).
pub const DANGER: [u8; 3] = [0xe5, 0x48, 0x4d];

/// Fixed audio level color.
pub const LEVEL: [u8; 3] = [0x3f, 0xb9, 0x50];

/// Eight pleasant colors for application badges without an icon.
pub const BADGE_PALETTE: [[u8; 3]; 8] = [
    [0x7c, 0x3a, 0xed],
    [0x25, 0x63, 0xeb],
    [0x0d, 0x94, 0x88],
    [0xea, 0x58, 0x0c],
    [0xca, 0x8a, 0x04],
    [0x4f, 0x46, 0xe5],
    [0xdc, 0x26, 0x26],
    [0x47, 0x55, 0x69],
];

/// The RGB badge color for an application, stable across runs (FNV-1a hash).
pub fn badge_rgb(key: &str) -> [u8; 3] {
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    BADGE_PALETTE[(hash % BADGE_PALETTE.len() as u64) as usize]
}

/// The badge color for an application, as a `Color`.
pub fn badge_color(key: &str) -> Color {
    Color::from_array(badge_rgb(key))
}

/// Liquid glass appearance tokens for a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tokens {
    pub kind: ThemeKind,
    /// Background behind the wallpaper.
    pub backdrop: Color,
    /// Side bar, launcher, title bars.
    pub glass: Color,
    /// Menus, tooltips, mixer.
    pub glass_strong: Color,
    /// The veil over the liquid glass of the dock and its notifications:
    /// the compositor bends and lights what is behind, this only tints it.
    pub glass_clear: Color,
    /// 1px edge rim.
    pub rim: Color,
    /// The bright edge that draws the clear glass.
    pub rim_bright: Color,
    /// Tile or block on top of glass.
    pub card: Color,
    /// Hover overlay.
    pub hover: Color,
    /// Separator lines and hairpins.
    pub separator: Color,
    /// Primary text.
    pub text: Color,
    /// Muted secondary text.
    pub muted: Color,
    /// Soft shadows.
    pub shadow: Color,
    /// Scrim veil behind a popover.
    pub scrim: Color,
    /// Default periwinkle accent.
    pub accent: Color,
    /// Window background, where a client draws less than its area (while it
    /// resizes, before its first buffer, a fixed-size dialog): opaque, or the
    /// sharp wallpaper would flash through.
    pub surface: Color,
    /// Titlebar fill.
    pub titlebar: Color,
    /// Disabled button icons.
    pub disabled: Color,
    /// Button hover background.
    pub button_hover: Color,
    /// Close button hover background.
    pub close_hover: Color,
    /// Text and icons laid on an accent fill.
    pub on_accent: Color,
    /// The brushed metal of the gold theme; `None` for the plain themes.
    pub metal: Option<Metal>,
}

/// The extra materials of a metallic theme (`docs/nouveau_design/`): edges
/// lit by a specular shine that follows the pointer, active surfaces in
/// brushed metal with dark text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metal {
    /// Secondary text, between `text` and `muted`.
    pub text_secondary: Color,
    /// The ends of a lit edge, far from the shine.
    pub border_dim: Color,
    /// A lit edge around the shine.
    pub border_mid: Color,
    /// The peak of the shine.
    pub shine_peak: Color,
    /// The faint glow under a lit edge.
    pub bloom: Color,
    /// The diagonal sheen of a button: its edges, then its core.
    pub btn_shine_edge: Color,
    pub btn_shine_core: Color,
    /// The single beam across an active surface.
    pub active_shine_core: Color,
    /// An active surface: a 135° gradient through these stops, at
    /// `ACTIVE_STOPS` (the `--gold-metal` of kama-foundry's primary button).
    pub active_base: [Color; 5],
    /// Text and secondary text on an active surface.
    pub active_text: Color,
    pub active_sub: Color,
    /// The edge of an active surface.
    pub active_border: Color,
    /// The halo of a focused field.
    pub accent_soft: Color,
}

impl Metal {
    /// Where the `active_base` stops sit, from 0 to 1.
    pub const ACTIVE_STOPS: [f32; 5] = [0.0, 0.30, 0.50, 0.68, 1.0];

    /// Brushed gold.
    pub const GOLD: Self = Self {
        text_secondary: Color::rgba(244, 234, 214, 219),
        border_dim: Color::rgba(158, 111, 30, 87),
        border_mid: Color::rgba(212, 164, 66, 158),
        shine_peak: Color::rgb(0xff_f8_dc),
        bloom: Color::rgba(245, 201, 106, 8),
        btn_shine_edge: Color::rgba(245, 201, 106, 23),
        btn_shine_core: Color::rgba(255, 248, 220, 61),
        active_shine_core: Color::rgba(255, 250, 224, 189),
        active_base: [
            Color::rgb(0xc9_a4_52),
            Color::rgb(0xdd_bd_6e),
            Color::rgb(0xf3_e3_aa),
            Color::rgb(0xe3_c7_7c),
            Color::rgb(0xcd_a6_56),
        ],
        active_text: Color::rgb(0x14_10_09),
        active_sub: Color::rgba(20, 16, 9, 199),
        active_border: Color::rgb(0xa8_82_2f),
        accent_soft: Color::rgba(245, 201, 106, 51),
    };
}

impl Tokens {
    pub const fn new(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Light => {
                let glass = Color::rgba(255, 255, 255, 118);
                let hover = Color::rgba(255, 255, 255, 89);
                Self {
                    kind,
                    backdrop: Color::rgb(0xe9_e6_f4),
                    glass,
                    glass_strong: Color::rgba(255, 255, 255, 204),
                    glass_clear: Color::rgba(255, 255, 255, 26),
                    rim: Color::rgba(255, 255, 255, 215),
                    rim_bright: Color::rgba(255, 255, 255, 217),
                    card: Color::rgba(255, 255, 255, 153),
                    hover,
                    separator: Color::rgba(30, 34, 60, 20),
                    text: Color::rgb(0x1d_20_33),
                    muted: Color::rgb(0x6b_6f_85),
                    shadow: Color::rgba(65, 50, 135, 38),
                    scrim: Color::rgba(40, 30, 80, 26),
                    accent: Color::rgb(0x5b_63_e6),
                    surface: Color::rgb(0xf6_f5_fb),
                    titlebar: glass,
                    disabled: Color::rgb(0xb3_b9_c5),
                    button_hover: hover,
                    close_hover: Color::rgb(0xe5_48_4d),
                    on_accent: Color::WHITE,
                    metal: None,
                }
            }
            ThemeKind::Dark => {
                let glass = Color::rgba(26, 22, 44, 118);
                let hover = Color::rgba(255, 255, 255, 24);
                Self {
                    kind,
                    backdrop: Color::rgb(0x14_12_1e),
                    glass,
                    glass_strong: Color::rgba(36, 32, 58, 210),
                    glass_clear: Color::rgba(26, 22, 44, 77),
                    rim: Color::rgba(215, 210, 255, 45),
                    rim_bright: Color::rgba(215, 210, 255, 72),
                    card: Color::rgba(255, 255, 255, 18),
                    hover,
                    separator: Color::rgba(255, 255, 255, 18),
                    text: Color::rgb(0xf1_f2_f4),
                    muted: Color::rgb(0x94_98_a4),
                    shadow: Color::rgba(15, 10, 35, 45),
                    scrim: Color::rgba(15, 10, 35, 45),
                    accent: Color::rgb(0x8f_97_ff),
                    surface: Color::rgb(0x1c_1a_26),
                    titlebar: glass,
                    disabled: Color::rgb(0x50_54_60),
                    button_hover: hover,
                    close_hover: Color::rgb(0xe5_48_4d),
                    on_accent: Color::rgb(0x0f_12_18),
                    metal: None,
                }
            }
            ThemeKind::Gold => {
                // `docs/nouveau_design/specification_design_coquille.md`,
                // § 2.2; shadows capped by the alpha rule.
                let glass = Color::rgba(22, 18, 13, 189);
                let hover = Color::rgba(255, 243, 196, 27);
                Self {
                    kind,
                    backdrop: Color::rgb(0x0b_09_07),
                    glass,
                    glass_strong: Color::rgba(22, 18, 13, 235),
                    glass_clear: Color::rgba(22, 18, 13, 77),
                    rim: Color::rgba(212, 164, 66, 71),
                    rim_bright: Color::rgba(212, 164, 66, 158),
                    card: Color::rgba(255, 243, 196, 15),
                    hover,
                    separator: Color::rgba(255, 243, 196, 33),
                    text: Color::rgb(0xfb_f7_ef),
                    muted: Color::rgb(0x96_8a_73),
                    shadow: Color::rgba(0, 0, 0, 45),
                    scrim: Color::rgba(11, 9, 7, 45),
                    accent: Color::rgb(0xf5_c9_6a),
                    surface: Color::rgb(0x16_12_0d),
                    titlebar: glass,
                    disabled: Color::rgb(0x5a_50_40),
                    button_hover: hover,
                    close_hover: Color::rgb(0xe5_48_4d),
                    on_accent: Color::rgb(0x14_10_09),
                    metal: Some(Metal::GOLD),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_accents_match_periwinkle_design() {
        assert_eq!(Tokens::new(ThemeKind::Light).accent, Color::rgb(0x5b_63_e6));
        assert_eq!(Tokens::new(ThemeKind::Dark).accent, Color::rgb(0x8f_97_ff));
    }

    #[test]
    fn gold_is_a_dark_theme_with_its_own_metal() {
        assert!(ThemeKind::Gold.is_dark());
        assert!(ThemeKind::Dark.is_dark());
        assert!(!ThemeKind::Light.is_dark());
        assert_eq!(Tokens::new(ThemeKind::Gold).accent, Color::rgb(0xf5_c9_6a));
        assert_eq!(Tokens::new(ThemeKind::Gold).metal, Some(Metal::GOLD));
        assert_eq!(Tokens::new(ThemeKind::Light).metal, None);
        assert_eq!(Tokens::new(ThemeKind::Dark).metal, None);
    }

    #[test]
    fn gold_imposes_its_accent() {
        let red = Some(Color::rgb(0xff_00_00));
        assert_eq!(
            effective_accent(ThemeKind::Gold, red),
            Color::rgb(0xf5_c9_6a)
        );
        assert_eq!(
            effective_accent(ThemeKind::Dark, red),
            Color::rgb(0xff_00_00)
        );
        assert_eq!(
            effective_accent(ThemeKind::Light, None),
            Color::rgb(0x5b_63_e6)
        );
    }

    #[test]
    fn text_on_gold_is_readable() {
        let metal = Metal::GOLD;
        for base in metal.active_base {
            let ratio = contrast_ratio(metal.active_text, base);
            assert!(ratio >= 4.5, "active text on {base:?}: {ratio}");
        }
        let gold = Tokens::new(ThemeKind::Gold);
        assert!(contrast_ratio(gold.on_accent, gold.accent) >= 7.0);
        assert!(contrast_ratio(gold.text, gold.surface) >= 7.0);
        assert!(contrast_ratio(gold.muted, gold.surface) >= 4.5);
    }

    #[test]
    fn alpha_rule_for_translucent_surfaces() {
        for kind in ThemeKind::ALL {
            let tokens = Tokens::new(kind);
            // Scrim and shadows must stay under 0.18 alpha
            assert!(
                f32::from(tokens.scrim.a) / 255.0 <= 0.18,
                "{kind:?} scrim alpha > 0.18: {}",
                tokens.scrim.a
            );
            assert!(
                f32::from(tokens.shadow.a) / 255.0 <= 0.18,
                "{kind:?} shadow alpha > 0.18: {}",
                tokens.shadow.a
            );
            // Glass surfaces must be at or above 0.45 alpha
            assert!(
                f32::from(tokens.glass.a) / 255.0 >= 0.45,
                "{kind:?} glass alpha < 0.45: {}",
                tokens.glass.a
            );
            assert!(
                f32::from(tokens.glass_strong.a) / 255.0 >= 0.45,
                "{kind:?} glass_strong alpha < 0.45: {}",
                tokens.glass_strong.a
            );
            // What shows where a window has not drawn yet is opaque.
            assert_eq!(tokens.surface.a, 0xff, "{kind:?} window background");
        }
    }

    #[test]
    fn hex_color_parsing_and_formatting() {
        assert_eq!(Color::parse("#5b63e6"), Some(Color::rgb(0x5b_63_e6)));
        assert_eq!(Color::parse("#8F97FF"), Some(Color::rgb(0x8f_97_ff)));
        assert_eq!(Color::rgb(0x5b_63_e6).hex(), "#5b63e6");

        for invalid in ["5b63e6", "#5b63e", "#5b63e6ff", "#xyz123", "", "#"] {
            assert_eq!(Color::parse(invalid), None, "expected {invalid} to fail");
        }
    }

    #[test]
    fn fallback_badge_color_is_deterministic() {
        for key in ["discord", "steam", "kitty", "org.gnome.Nautilus"] {
            assert_eq!(badge_rgb(key), badge_rgb(key));
            assert_eq!(badge_color(key).a, 0xff);
        }
    }

    #[test]
    fn premultiplying_scales_channels_by_alpha() {
        let half_red = Color::rgba(255, 0, 0, 51);
        assert_eq!(half_red.premultiplied(), [0.2, 0.0, 0.0, 0.2]);
    }
}
