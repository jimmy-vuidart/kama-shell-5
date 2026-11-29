//! GTK4 and libadwaita CSS theme generated directly from coquille's design
//! tokens (`Tokens`, `DANGER`, `LEVEL`), and the GTK 3 theme of the gold
//! theme (« Coquille-Gold ») built from the same palette.
//!
//! Libadwaita 1.10+ ignores `gtk-theme-name` and `GTK_THEME`, but always loads
//! `~/.config/gtk-4.0/gtk.css` at user priority on top of its built-in
//! stylesheet, and honors `@media (prefers-color-scheme: dark)` live when
//! `org.gnome.desktop.interface color-scheme` changes.

use std::fmt::Write;

use crate::{Color, DANGER, LEVEL, ThemeKind, Tokens, effective_accent, relative_luminance};

/// Options controlling the generated GTK4 / libadwaita stylesheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gtk4Options {
    /// Custom accent override (`#rrggbb` from `config.toml`); `None` uses each
    /// theme's default periwinkle accent.
    pub accent: Option<Color>,
    /// When `true`, window chrome (sidebar, headerbar, window background) uses
    /// translucent frosted-glass alphas (>= 0.45, matching the compositor's
    /// Dual Kawase alpha mask threshold) so the compositor blurs behind them.
    /// When `false`, all surfaces are composited opaque.
    pub translucent: bool,
    /// The theme of the dark block (`prefers-color-scheme: dark`): `Dark`,
    /// or `Gold` while the gold theme is chosen (obsidian and gold).
    pub dark: ThemeKind,
}

impl Default for Gtk4Options {
    fn default() -> Self {
        Self {
            accent: None,
            translucent: true,
            dark: ThemeKind::Dark,
        }
    }
}

/// Renders a complete GTK4 + libadwaita stylesheet containing both Light
/// (default) and Dark (`@media (prefers-color-scheme: dark)`) palettes derived
/// from [`Tokens`].
pub fn render_gtk4_css(options: Gtk4Options) -> String {
    let light = PaletteCss::new(ThemeKind::Light, options);
    let dark_kind = if options.dark.is_dark() {
        options.dark
    } else {
        ThemeKind::Dark
    };
    let dark = PaletteCss::new(dark_kind, options);

    let mut css = String::with_capacity(8192);
    css.push_str(
        "/* Generated automatically by coquille from crates/theme.\n\
         * Do not edit by hand: changes are overwritten when theme, accent or\n\
         * glass settings change. Put personal rules in ~/.config/gtk-4.0/gtk.css\n\
         * outside the coquille:start / coquille:end markers.\n\
         */\n\n",
    );

    // Light palette (default).
    light.write_define_colors(&mut css, "");
    css.push('\n');
    light.write_root_vars(&mut css, "");
    css.push('\n');

    // Dark palette (live-switched via org.gnome.desktop.interface color-scheme).
    css.push_str("@media (prefers-color-scheme: dark) {\n");
    dark.write_define_colors(&mut css, "  ");
    css.push('\n');
    dark.write_root_vars(&mut css, "  ");
    css.push_str("}\n\n");

    // Structural & component rules shared across both brightnesses.
    css.push_str(COMPONENT_RULES);
    css
}

/// The GTK 3 stylesheet of a theme: `base` (a `url()` target: adw-gtk3-dark,
/// whose colors bear libadwaita's names, or GTK's own Adwaita) imported, then
/// its named colors redefined with the palette of `kind`. With GTK's Adwaita,
/// which paints with literal colors, a few rules repaint the main surfaces.
/// Opaque: GTK 3 windows are not glass.
pub fn render_gtk3_css(kind: ThemeKind, base: &str, adw_gtk3: bool) -> String {
    let palette = PaletteCss::new(
        kind,
        Gtk4Options {
            accent: None,
            translucent: false,
            dark: kind,
        },
    );
    let mut css = String::with_capacity(4096);
    css.push_str(
        "/* Generated automatically by coquille from crates/theme.\n\
         * Do not edit by hand: it is rewritten whenever the theme changes.\n\
         */\n\n",
    );
    let _ = writeln!(css, "@import url(\"{base}\");\n");
    for (name, color) in palette.define_pairs() {
        let _ = writeln!(css, "@define-color {name} {};", fmt_color(color));
    }
    // GTK 3 has no oklab(): the accent as text is the accent itself.
    let _ = writeln!(
        css,
        "@define-color accent_color {};",
        fmt_color(palette.accent_bg)
    );
    let gtk3_names = [
        ("theme_bg_color", palette.window_bg),
        ("theme_fg_color", palette.window_fg),
        ("theme_base_color", palette.view_bg),
        ("theme_text_color", palette.view_fg),
        ("theme_selected_bg_color", palette.accent_bg),
        ("theme_selected_fg_color", palette.accent_fg),
        ("theme_unfocused_bg_color", palette.window_bg),
        ("theme_unfocused_base_color", palette.window_bg),
        ("theme_unfocused_selected_bg_color", palette.accent_bg),
        ("theme_unfocused_selected_fg_color", palette.accent_fg),
        ("borders", palette.rim),
        ("unfocused_borders", palette.separator),
    ];
    for (name, color) in gtk3_names {
        let _ = writeln!(css, "@define-color {name} {};", fmt_color(color));
    }
    if !adw_gtk3 {
        css.push_str(GTK3_ADWAITA_RULES);
    }
    css
}

/// Where GTK's own Adwaita paints with literal colors: its main surfaces,
/// repainted with the named colors.
const GTK3_ADWAITA_RULES: &str = r#"
.background {
  background-color: @window_bg_color;
  color: @window_fg_color;
}

.view,
treeview.view,
textview text,
iconview {
  background-color: @view_bg_color;
  color: @view_fg_color;
}

headerbar,
.titlebar:not(headerbar) {
  background: @headerbar_bg_color;
  color: @headerbar_fg_color;
  border-color: @headerbar_border_color;
  box-shadow: none;
}

.sidebar,
stacksidebar,
placessidebar {
  background-color: @sidebar_bg_color;
  color: @sidebar_fg_color;
}

menu,
.menu,
.context-menu,
popover.background {
  background-color: @popover_bg_color;
  color: @popover_fg_color;
}

*:selected,
selection {
  background-color: @accent_bg_color;
  color: @accent_fg_color;
}

button.suggested-action {
  background: @accent_bg_color;
  color: @accent_fg_color;
  border-color: @accent_bg_color;
}
"#;

/// Closest GNOME `org.gnome.desktop.interface accent-color` enum value for an
/// RGB color (`blue`, `teal`, `green`, `yellow`, `orange`, `red`, `pink`,
/// `purple`, `slate`), used as a best-effort companion for portals/apps that
/// query the GNOME enum directly.
pub fn nearest_gnome_accent_name(color: Color) -> &'static str {
    let (hue, sat, _val) = rgb_to_hsv(color);
    if sat < 0.18 {
        return "slate";
    }
    const HUES: [(&str, f32); 8] = [
        ("red", 355.0),
        ("orange", 24.0),
        ("yellow", 46.0),
        ("green", 132.0),
        ("teal", 190.0),
        ("blue", 215.0),
        ("purple", 282.0),
        ("pink", 330.0),
    ];

    HUES.iter()
        .min_by(|(_, a), (_, b)| {
            hue_distance(hue, *a)
                .partial_cmp(&hue_distance(hue, *b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map_or("blue", |(name, _)| *name)
}

/// High-contrast ink color (`#ffffff` or `#0f1218`) for text/icons placed on
/// top of `accent`, using WCAG relative luminance.
pub fn on_accent(accent: Color) -> Color {
    if relative_luminance(accent) > 0.34 {
        Color::rgb(0x0f_12_18)
    } else {
        Color::WHITE
    }
}

/// Straight-alpha `fg` composited over opaque `bg`.
pub fn blend_over(bg: Color, fg: Color) -> Color {
    let a = f32::from(fg.a) / 255.0;
    let inv = 1.0 - a;
    let mix = |b: u8, f: u8| -> u8 { (f32::from(f) * a + f32::from(b) * inv).round() as u8 };
    Color::rgb8(mix(bg.r, fg.r), mix(bg.g, fg.g), mix(bg.b, fg.b))
}

fn rgb_to_hsv(c: Color) -> (f32, f32, f32) {
    let r = f32::from(c.r) / 255.0;
    let g = f32::from(c.g) / 255.0;
    let b = f32::from(c.b) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if (max - r).abs() < f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() < f32::EPSILON {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let sat = if max == 0.0 { 0.0 } else { delta / max };
    (hue, sat, max)
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(360.0 - d)
}

fn fmt_color(c: Color) -> String {
    if c.a == 0xff {
        c.hex()
    } else {
        format!(
            "rgba({}, {}, {}, {:.3})",
            c.r,
            c.g,
            c.b,
            f32::from(c.a) / 255.0
        )
    }
}

struct PaletteCss {
    window_bg: Color,
    window_fg: Color,
    view_bg: Color,
    view_fg: Color,
    headerbar_bg: Color,
    headerbar_fg: Color,
    headerbar_backdrop: Color,
    headerbar_border: Color,
    headerbar_shade: Color,
    sidebar_bg: Color,
    sidebar_fg: Color,
    sidebar_backdrop: Color,
    sidebar_border: Color,
    sidebar_shade: Color,
    secondary_sidebar_bg: Color,
    secondary_sidebar_backdrop: Color,
    card_bg: Color,
    card_fg: Color,
    card_shade: Color,
    dialog_bg: Color,
    dialog_fg: Color,
    popover_bg: Color,
    popover_fg: Color,
    popover_shade: Color,
    overview_bg: Color,
    thumbnail_bg: Color,
    shade: Color,
    accent_bg: Color,
    accent_fg: Color,
    destructive_bg: Color,
    success_bg: Color,
    warning_bg: Color,
    rim: Color,
    separator: Color,
    hover: Color,
    shadow: Color,
    active_toggle_bg: Color,
    active_toggle_fg: Color,
    muted: Color,
    standalone_oklab: &'static str,
}

impl PaletteCss {
    fn new(kind: ThemeKind, options: Gtk4Options) -> Self {
        let tokens = Tokens::new(kind);
        let accent_bg = effective_accent(kind, options.accent);
        let accent_fg = if tokens.metal.is_some() {
            tokens.on_accent
        } else {
            on_accent(accent_bg)
        };
        let danger = Color::from_array(DANGER);
        let success = Color::from_array(LEVEL);

        // Opaque base tints derived directly from coquille's tokens.
        let glass_opaque = blend_over(tokens.backdrop, tokens.glass);
        let glass_strong_opaque = blend_over(tokens.surface, tokens.glass_strong);

        match kind {
            ThemeKind::Light => {
                let view_opaque = Color::rgb(0xfc_fb_ff);
                let header_opaque = blend_over(tokens.surface, tokens.glass);
                let sec_sidebar_opaque = blend_over(tokens.surface, tokens.glass.with_alpha(90));

                // All translucent alphas stay well above 0.45 (the compositor's
                // glass alpha mask threshold is smoothstep(0.2, 0.4, a)).
                let (
                    window_bg,
                    view_bg,
                    headerbar_bg,
                    headerbar_backdrop,
                    sidebar_bg,
                    sidebar_backdrop,
                    secondary_sidebar_bg,
                    secondary_sidebar_backdrop,
                    overview_bg,
                ) = if options.translucent {
                    (
                        tokens.surface.with_alpha(214),     // ~0.84
                        view_opaque.with_alpha(226),        // ~0.89
                        header_opaque.with_alpha(184),      // ~0.72
                        tokens.surface.with_alpha(206),     // ~0.81
                        glass_opaque.with_alpha(148),       // ~0.58
                        glass_opaque.with_alpha(178),       // ~0.70
                        sec_sidebar_opaque.with_alpha(172), // ~0.67
                        sec_sidebar_opaque.with_alpha(196), // ~0.77
                        tokens.backdrop.with_alpha(224),    // ~0.88
                    )
                } else {
                    (
                        tokens.surface,
                        view_opaque,
                        header_opaque,
                        tokens.surface,
                        glass_opaque,
                        blend_over(tokens.surface, glass_opaque.with_alpha(190)),
                        sec_sidebar_opaque,
                        tokens.surface,
                        tokens.backdrop,
                    )
                };

                Self {
                    window_bg,
                    window_fg: tokens.text,
                    view_bg,
                    view_fg: tokens.text,
                    headerbar_bg,
                    headerbar_fg: tokens.text,
                    headerbar_backdrop,
                    headerbar_border: tokens.separator,
                    headerbar_shade: Color::rgba(30, 34, 60, 22),
                    sidebar_bg,
                    sidebar_fg: tokens.text,
                    sidebar_backdrop,
                    sidebar_border: tokens.separator,
                    sidebar_shade: Color::rgba(30, 34, 60, 16),
                    secondary_sidebar_bg,
                    secondary_sidebar_backdrop,
                    card_bg: Color::rgba(255, 255, 255, 178),
                    card_fg: tokens.text,
                    card_shade: Color::rgba(30, 34, 60, 18),
                    // Popovers and dialogs live on separate surfaces that are
                    // not blurred by `client_glass`: keep them opaque.
                    dialog_bg: tokens.surface,
                    dialog_fg: tokens.text,
                    popover_bg: glass_strong_opaque,
                    popover_fg: tokens.text,
                    popover_shade: Color::rgba(30, 34, 60, 20),
                    overview_bg,
                    thumbnail_bg: Color::WHITE,
                    shade: Color::rgba(30, 34, 60, 18),
                    accent_bg,
                    accent_fg,
                    destructive_bg: danger,
                    success_bg: success,
                    warning_bg: Color::rgb(0xd9_77_06),
                    rim: Color::rgba(30, 34, 60, 26),
                    separator: tokens.separator,
                    hover: Color::rgba(30, 34, 60, 14),
                    shadow: tokens.shadow,
                    active_toggle_bg: Color::WHITE,
                    active_toggle_fg: tokens.text,
                    muted: tokens.muted,
                    standalone_oklab: "min(l, 0.5) a b",
                }
            }
            ThemeKind::Dark | ThemeKind::Gold => {
                let gold = kind == ThemeKind::Gold;
                let view_opaque = if gold {
                    Color::rgb(0x11_0e_0a)
                } else {
                    Color::rgb(0x16_14_20)
                };
                let header_opaque = blend_over(tokens.surface, tokens.glass_strong.with_alpha(96));
                let sec_sidebar_opaque =
                    blend_over(tokens.backdrop, tokens.surface.with_alpha(150));

                let (
                    window_bg,
                    view_bg,
                    headerbar_bg,
                    headerbar_backdrop,
                    sidebar_bg,
                    sidebar_backdrop,
                    secondary_sidebar_bg,
                    secondary_sidebar_backdrop,
                    overview_bg,
                ) = if options.translucent {
                    (
                        tokens.surface.with_alpha(214),     // ~0.84
                        view_opaque.with_alpha(226),        // ~0.89
                        header_opaque.with_alpha(184),      // ~0.72
                        tokens.surface.with_alpha(208),     // ~0.82
                        tokens.glass.with_alpha(144),       // ~0.56 (exact glass RGB)
                        tokens.glass.with_alpha(174),       // ~0.68
                        sec_sidebar_opaque.with_alpha(168), // ~0.66
                        sec_sidebar_opaque.with_alpha(192), // ~0.75
                        tokens.backdrop.with_alpha(226),    // ~0.89
                    )
                } else {
                    (
                        tokens.surface,
                        view_opaque,
                        header_opaque,
                        tokens.surface,
                        glass_opaque,
                        blend_over(tokens.surface, glass_opaque.with_alpha(180)),
                        sec_sidebar_opaque,
                        tokens.surface,
                        tokens.backdrop,
                    )
                };

                Self {
                    window_bg,
                    window_fg: tokens.text,
                    view_bg,
                    view_fg: tokens.text,
                    headerbar_bg,
                    headerbar_fg: tokens.text,
                    headerbar_backdrop,
                    headerbar_border: tokens.separator,
                    headerbar_shade: Color::rgba(0, 0, 8, 72),
                    sidebar_bg,
                    sidebar_fg: tokens.text,
                    sidebar_backdrop,
                    sidebar_border: tokens.separator,
                    sidebar_shade: Color::rgba(0, 0, 8, 56),
                    secondary_sidebar_bg,
                    secondary_sidebar_backdrop,
                    card_bg: tokens.card,
                    card_fg: tokens.text,
                    card_shade: Color::rgba(0, 0, 8, 72),
                    // Separate popup/dialog surfaces stay opaque.
                    dialog_bg: glass_strong_opaque,
                    dialog_fg: tokens.text,
                    popover_bg: glass_strong_opaque,
                    popover_fg: tokens.text,
                    popover_shade: Color::rgba(0, 0, 8, 64),
                    overview_bg,
                    thumbnail_bg: glass_strong_opaque,
                    shade: Color::rgba(0, 0, 8, 64),
                    accent_bg,
                    accent_fg,
                    destructive_bg: danger,
                    success_bg: success,
                    warning_bg: Color::rgb(0xf0_8a_24),
                    rim: tokens.rim,
                    separator: tokens.separator,
                    hover: tokens.hover,
                    shadow: tokens.shadow,
                    active_toggle_bg: if gold {
                        Color::rgba(255, 243, 196, 42)
                    } else {
                        Color::rgba(255, 255, 255, 42)
                    },
                    active_toggle_fg: tokens.text,
                    muted: tokens.muted,
                    standalone_oklab: "max(l, 0.85) a b",
                }
            }
        }
    }

    fn write_define_colors(&self, out: &mut String, indent: &str) {
        for (name, color) in self.define_pairs() {
            let _ = writeln!(out, "{indent}@define-color {name} {};", fmt_color(color));
        }
        let _ = writeln!(
            out,
            "{indent}@define-color accent_color oklab(from @accent_bg_color {});",
            self.standalone_oklab
        );
    }

    /// libadwaita's named colors, as `@define-color` gives them.
    fn define_pairs(&self) -> [(&'static str, Color); 41] {
        [
            ("accent_bg_color", self.accent_bg),
            ("accent_fg_color", self.accent_fg),
            ("destructive_bg_color", self.destructive_bg),
            ("destructive_fg_color", Color::WHITE),
            ("error_bg_color", self.destructive_bg),
            ("error_fg_color", Color::WHITE),
            ("success_bg_color", self.success_bg),
            ("success_fg_color", Color::WHITE),
            ("warning_bg_color", self.warning_bg),
            ("warning_fg_color", Color::rgb(0x0f_12_18)),
            ("window_bg_color", self.window_bg),
            ("window_fg_color", self.window_fg),
            ("view_bg_color", self.view_bg),
            ("view_fg_color", self.view_fg),
            ("headerbar_bg_color", self.headerbar_bg),
            ("headerbar_fg_color", self.headerbar_fg),
            ("headerbar_backdrop_color", self.headerbar_backdrop),
            ("headerbar_border_color", self.headerbar_border),
            ("headerbar_shade_color", self.headerbar_shade),
            ("headerbar_darker_shade_color", self.headerbar_shade),
            ("sidebar_bg_color", self.sidebar_bg),
            ("sidebar_fg_color", self.sidebar_fg),
            ("sidebar_backdrop_color", self.sidebar_backdrop),
            ("sidebar_border_color", self.sidebar_border),
            ("sidebar_shade_color", self.sidebar_shade),
            ("secondary_sidebar_bg_color", self.secondary_sidebar_bg),
            ("secondary_sidebar_fg_color", self.sidebar_fg),
            (
                "secondary_sidebar_backdrop_color",
                self.secondary_sidebar_backdrop,
            ),
            ("secondary_sidebar_border_color", self.sidebar_border),
            ("secondary_sidebar_shade_color", self.sidebar_shade),
            ("card_bg_color", self.card_bg),
            ("card_fg_color", self.card_fg),
            ("card_shade_color", self.card_shade),
            ("dialog_bg_color", self.dialog_bg),
            ("dialog_fg_color", self.dialog_fg),
            ("popover_bg_color", self.popover_bg),
            ("popover_fg_color", self.popover_fg),
            ("popover_shade_color", self.popover_shade),
            ("thumbnail_bg_color", self.thumbnail_bg),
            ("thumbnail_fg_color", self.window_fg),
            ("shade_color", self.shade),
        ]
    }

    fn write_root_vars(&self, out: &mut String, indent: &str) {
        let _ = writeln!(out, "{indent}:root {{");
        let vars = [
            ("--accent-bg-color", fmt_color(self.accent_bg)),
            ("--accent-fg-color", fmt_color(self.accent_fg)),
            ("--destructive-bg-color", fmt_color(self.destructive_bg)),
            ("--destructive-fg-color", fmt_color(Color::WHITE)),
            ("--error-bg-color", fmt_color(self.destructive_bg)),
            ("--error-fg-color", fmt_color(Color::WHITE)),
            ("--success-bg-color", fmt_color(self.success_bg)),
            ("--success-fg-color", fmt_color(Color::WHITE)),
            ("--warning-bg-color", fmt_color(self.warning_bg)),
            ("--warning-fg-color", fmt_color(Color::rgb(0x0f_12_18))),
            ("--window-bg-color", fmt_color(self.window_bg)),
            ("--window-fg-color", fmt_color(self.window_fg)),
            ("--view-bg-color", fmt_color(self.view_bg)),
            ("--view-fg-color", fmt_color(self.view_fg)),
            ("--headerbar-bg-color", fmt_color(self.headerbar_bg)),
            ("--headerbar-fg-color", fmt_color(self.headerbar_fg)),
            (
                "--headerbar-backdrop-color",
                fmt_color(self.headerbar_backdrop),
            ),
            ("--headerbar-border-color", fmt_color(self.headerbar_border)),
            ("--headerbar-shade-color", fmt_color(self.headerbar_shade)),
            (
                "--headerbar-darker-shade-color",
                fmt_color(self.headerbar_shade),
            ),
            ("--sidebar-bg-color", fmt_color(self.sidebar_bg)),
            ("--sidebar-fg-color", fmt_color(self.sidebar_fg)),
            ("--sidebar-backdrop-color", fmt_color(self.sidebar_backdrop)),
            ("--sidebar-border-color", fmt_color(self.sidebar_border)),
            ("--sidebar-shade-color", fmt_color(self.sidebar_shade)),
            (
                "--secondary-sidebar-bg-color",
                fmt_color(self.secondary_sidebar_bg),
            ),
            ("--secondary-sidebar-fg-color", fmt_color(self.sidebar_fg)),
            (
                "--secondary-sidebar-backdrop-color",
                fmt_color(self.secondary_sidebar_backdrop),
            ),
            (
                "--secondary-sidebar-border-color",
                fmt_color(self.sidebar_border),
            ),
            (
                "--secondary-sidebar-shade-color",
                fmt_color(self.sidebar_shade),
            ),
            ("--card-bg-color", fmt_color(self.card_bg)),
            ("--card-fg-color", fmt_color(self.card_fg)),
            ("--card-shade-color", fmt_color(self.card_shade)),
            ("--dialog-bg-color", fmt_color(self.dialog_bg)),
            ("--dialog-fg-color", fmt_color(self.dialog_fg)),
            ("--popover-bg-color", fmt_color(self.popover_bg)),
            ("--popover-fg-color", fmt_color(self.popover_fg)),
            ("--popover-shade-color", fmt_color(self.popover_shade)),
            ("--overview-bg-color", fmt_color(self.overview_bg)),
            ("--overview-fg-color", fmt_color(self.window_fg)),
            ("--thumbnail-bg-color", fmt_color(self.thumbnail_bg)),
            ("--thumbnail-fg-color", fmt_color(self.window_fg)),
            ("--shade-color", fmt_color(self.shade)),
            ("--active-toggle-bg-color", fmt_color(self.active_toggle_bg)),
            ("--active-toggle-fg-color", fmt_color(self.active_toggle_fg)),
            ("--window-radius", "12px".to_owned()),
            ("--coquille-rim", fmt_color(self.rim)),
            ("--coquille-separator", fmt_color(self.separator)),
            ("--coquille-card", fmt_color(self.card_bg)),
            ("--coquille-hover", fmt_color(self.hover)),
            ("--coquille-shadow", fmt_color(self.shadow)),
            ("--coquille-muted", fmt_color(self.muted)),
        ];
        for (name, value) in vars {
            let _ = writeln!(out, "{indent}  {name}: {value};");
        }
        let _ = writeln!(out, "{indent}}}");
    }
}

/// Shared structural styling applied on top of libadwaita 1.10's stylesheet.
/// Deliberately avoids `.osd`, `vte-terminal`, and `textview.sourceview` so
/// media viewers (`loupe`, `showtime`), terminals (`ptyxis`), and code editors
/// (`gnome-text-editor`) keep their native canvases and overlays intact.
const COMPONENT_RULES: &str = r#"/* Typography: Figtree for chrome and UI, preserving monospace widgets. */
window,
popover,
tooltip {
  font-family: "Figtree", "Adwaita Sans", sans-serif;
}

monospace,
.monospace,
vte-terminal,
textview.sourceview {
  font-family: "Adwaita Mono", monospace;
}

/* Window chrome: 12 px radius, rim outline, soft coquille-tinted shadow. */
window.csd {
  border-radius: var(--window-radius);
  outline: 1px solid var(--coquille-rim);
  outline-offset: -1px;
  box-shadow:
    0 10px 28px 2px var(--coquille-shadow),
    0 2px 8px 0 var(--coquille-shadow),
    0 0 0 1px var(--coquille-separator);
}

window.csd:backdrop {
  box-shadow:
    0 6px 18px 0 var(--coquille-shadow),
    0 0 0 1px var(--coquille-separator);
}

window.csd.maximized,
window.csd.fullscreen,
window.csd.tiled,
window.csd.tiled-top,
window.csd.tiled-right,
window.csd.tiled-bottom,
window.csd.tiled-left {
  border-radius: 0;
  outline: none;
  box-shadow: none;
}

/* Window control buttons: subtle 8 px tiles, danger hover on close. */
windowcontrols > button > image {
  border-radius: 8px;
  background-color: transparent;
  transition: background-color 140ms ease, color 140ms ease;
}

windowcontrols > button:hover > image {
  background-color: var(--coquille-hover);
}

windowcontrols > button.close:hover > image {
  background-color: var(--destructive-bg-color);
  color: #ffffff;
}

/* Navigation sidebars: coquille's 3 px left accent mark on selected row. */
.navigation-sidebar > row,
sidebar listview > row {
  border-radius: 8px;
  margin: 1px 6px;
}

.navigation-sidebar > row:selected,
sidebar listview > row:selected {
  background-color: var(--coquille-card);
  box-shadow: inset 3px 0 0 var(--accent-bg-color);
}

/* Cards & boxed lists: 12 px radius with fine rim border. */
list.boxed-list,
.card {
  border-radius: 12px;
  border: 1px solid var(--coquille-rim);
  box-shadow: none;
}

/* Popovers & menus: 12 px radius, rim outline, coquille soft shadow. */
popover > contents {
  border-radius: 12px;
  border: 1px solid var(--coquille-rim);
  box-shadow: 0 8px 24px var(--coquille-shadow);
}

popover > contents modelbutton,
popover > contents row {
  border-radius: 8px;
}

/* Inputs & standard buttons: 8 px radius, accent focus border. */
entry,
spinbutton,
dropdown > button,
button:not(.flat):not(.circular):not(.pill):not(.suggested-action):not(.destructive-action):not(.image-button) {
  border-radius: 8px;
}

entry:focus-within {
  outline-color: color-mix(in srgb, var(--accent-bg-color) 65%, transparent);
}

/* Switches: full pill using coquille accent. */
switch {
  border-radius: 99px;
}

switch:checked {
  background-color: var(--accent-bg-color);
}

/* Headerbar & view separators: clean hairline matching coquille. */
separator {
  background-color: var(--coquille-separator);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_css_has_both_light_and_dark_themes() {
        let css = render_gtk4_css(Gtk4Options::default());
        assert!(css.contains("@define-color accent_bg_color #5b63e6;"));
        assert!(css.contains("@media (prefers-color-scheme: dark)"));
        assert!(css.contains("@define-color accent_bg_color #8f97ff;"));
        assert!(css.contains("--window-radius: 12px;"));
        assert!(css.contains("font-family: \"Figtree\""));
    }

    #[test]
    fn custom_accent_overrides_both_brightnesses() {
        let custom = Color::rgb(0x2f_9e_63);
        let css = render_gtk4_css(Gtk4Options {
            accent: Some(custom),
            translucent: true,
            dark: ThemeKind::Dark,
        });
        assert!(css.contains("--accent-bg-color: #2f9e63;"));
        assert!(!css.contains("#5b63e6"));
        assert!(!css.contains("#8f97ff"));
    }

    #[test]
    fn translucent_mode_respects_compositor_alpha_rule() {
        let css = render_gtk4_css(Gtk4Options {
            accent: None,
            translucent: true,
            dark: ThemeKind::Dark,
        });
        assert!(css.contains("--sidebar-bg-color: rgba("));
        assert!(css.contains("--headerbar-bg-color: rgba("));
        // Popovers are separate surfaces not blurred by client_glass: keep opaque.
        assert!(css.contains("--popover-bg-color: #"));

        let opaque = render_gtk4_css(Gtk4Options {
            accent: None,
            translucent: false,
            dark: ThemeKind::Dark,
        });
        assert!(opaque.contains("--sidebar-bg-color: #"));
        assert!(opaque.contains("--window-bg-color: #"));
    }

    #[test]
    fn the_gold_theme_paints_the_dark_block_in_obsidian_and_gold() {
        let css = render_gtk4_css(Gtk4Options {
            accent: Some(Color::rgb(0x2f_9e_63)),
            translucent: true,
            dark: ThemeKind::Gold,
        });
        let (light, dark) = css
            .split_once("@media (prefers-color-scheme: dark)")
            .unwrap();
        // The light block keeps the accent the user chose; gold imposes its own.
        assert!(light.contains("--accent-bg-color: #2f9e63;"));
        assert!(dark.contains("--accent-bg-color: #f5c96a;"));
        assert!(dark.contains("--accent-fg-color: #141009;"));
        assert!(dark.contains("--view-bg-color: rgba(17, 14, 10"));
        assert!(!dark.contains("#8f97ff"));
    }

    #[test]
    fn the_gold_gtk3_theme_redefines_the_named_colors_over_its_base() {
        let base = "file:///usr/share/themes/adw-gtk3-dark/gtk-3.0/gtk.css";
        let css = render_gtk3_css(ThemeKind::Gold, base, true);
        assert!(css.contains(&format!("@import url(\"{base}\");")));
        for name in [
            "window_bg_color",
            "view_bg_color",
            "headerbar_bg_color",
            "theme_selected_bg_color",
            "borders",
        ] {
            assert!(css.contains(&format!("@define-color {name} ")), "{name}");
        }
        assert!(css.contains("@define-color accent_bg_color #f5c96a;"));
        assert!(css.contains("@define-color accent_fg_color #141009;"));
        // GTK 3 knows neither oklab() nor translucent windows.
        assert!(!css.contains("oklab"));
        assert!(css.contains("@define-color window_bg_color #"));
        assert!(!css.contains(".background {"));

        let fallback = render_gtk3_css(ThemeKind::Gold, "resource:///x.css", false);
        assert!(fallback.contains(".background {"));
    }

    #[test]
    fn on_accent_picks_readable_contrast() {
        assert_eq!(on_accent(Color::rgb(0x5b_63_e6)), Color::WHITE);
        assert_eq!(on_accent(Color::rgb(0x8f_97_ff)), Color::rgb(0x0f_12_18));
        assert_eq!(on_accent(Color::rgb(0xf5_d9_8a)), Color::rgb(0x0f_12_18));
        assert_eq!(on_accent(Color::rgb(0x1d_20_33)), Color::WHITE);
    }

    #[test]
    fn nearest_gnome_accent_maps_reasonably() {
        assert_eq!(nearest_gnome_accent_name(Color::rgb(0x5b_63_e6)), "blue");
        assert_eq!(nearest_gnome_accent_name(Color::rgb(0x7c_5c_f5)), "purple");
        assert_eq!(nearest_gnome_accent_name(Color::rgb(0xe5_48_4d)), "red");
        assert_eq!(nearest_gnome_accent_name(Color::rgb(0xf0_8a_24)), "orange");
        assert_eq!(nearest_gnome_accent_name(Color::rgb(0x2f_9e_63)), "green");
        assert_eq!(nearest_gnome_accent_name(Color::rgb(0x0f_9a_a8)), "teal");
    }

    #[test]
    fn component_rules_never_touch_osd() {
        assert!(!COMPONENT_RULES.contains(".osd"));
    }
}
