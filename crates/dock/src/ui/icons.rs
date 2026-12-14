//! Icons: the ones of applications, found in the icon theme of the shell
//! (Reversal, see `coquille_apps::icon_theme_for`). The few symbols the shell
//! draws itself come from `coquille-ui`.

use std::collections::HashMap;
use std::path::Path;

use coquille_ipc::ThemeName;
use coquille_theme::{Color as Rgb, ThemeKind};
pub use coquille_ui::glyph::{Glyph, glyph};
use iced::widget::{container, image, space, stack, svg, text};
use iced::{Color, ContentFit, Element, Length};

use super::style::{self, Palette};
use crate::app::Dock;
use crate::model::Identity;
use crate::model::tray::TrayItem;

/// The image of an icon, ready to be drawn.
#[derive(Debug, Clone)]
pub enum Icon {
    Vector(svg::Handle),
    Raster(image::Handle),
}

impl Icon {
    pub fn from_path(path: &Path) -> Self {
        let is_svg = path.extension().is_some_and(|extension| extension == "svg");
        if is_svg {
            Self::Vector(svg::Handle::from_path(path))
        } else {
            Self::Raster(image::Handle::from_path(path))
        }
    }
}

/// What the icon theme is chosen from: the theme and the accent.
pub type IconStyle = (ThemeKind, Rgb);

/// The style of a theme and an accent as the compositor tells them; an
/// accent that is not a color is the one of the theme.
pub fn style(theme: ThemeName, accent: &str) -> IconStyle {
    let kind = ThemeKind::from(theme);
    (
        kind,
        coquille_theme::effective_accent(kind, Rgb::parse(accent)),
    )
}

/// The icons of applications, found once per theme and accent, and kept.
#[derive(Debug, Clone, Default)]
pub struct Icons {
    /// What they were found for, and the name of the icon theme.
    chosen: Option<(IconStyle, String)>,
    found: HashMap<String, Icon>,
}

impl Icons {
    /// Looks every name up in the icon theme that goes with `style`. This
    /// reads many directories: to do away from the interface.
    pub fn load(names: Vec<String>, style: IconStyle) -> Self {
        // The system's own theme (without Reversal) may have changed with
        // the theme of the shell: read again, here, away from the interface.
        coquille_apps::reread_icon_theme();
        let theme = coquille_apps::icon_theme_for(style.0, style.1);
        tracing::info!(theme, "icon theme");
        let mut found = HashMap::new();
        for name in names {
            if let Some(path) = coquille_apps::find_icon(&name, &theme) {
                found.insert(name, Icon::from_path(&path));
            }
        }
        Self {
            chosen: Some((style, theme)),
            found,
        }
    }

    pub fn get(&self, name: &str) -> Option<&Icon> {
        self.found.get(name)
    }

    pub fn style(&self) -> Option<IconStyle> {
        self.chosen.as_ref().map(|(style, _)| *style)
    }

    /// The name of the icon theme, for icons looked up later.
    pub fn theme(&self) -> &str {
        self.chosen.as_ref().map_or("hicolor", |(_, theme)| theme)
    }
}

/// The icon of an application at `size`: the picture of a game, the icon of
/// the theme, or a colored tile with its initial when it has none.
pub fn app<'a, Message: 'a>(icons: &Icons, identity: &Identity, size: f32) -> Element<'a, Message> {
    if let Some(cover) = &identity.cover {
        return image(image::Handle::from_path(cover))
            .width(size)
            .height(size)
            .content_fit(ContentFit::Cover)
            .border_radius(size * 0.22)
            .into();
    }
    match identity.icon.as_deref().and_then(|name| icons.get(name)) {
        Some(Icon::Vector(handle)) => svg(handle.clone()).width(size).height(size).into(),
        Some(Icon::Raster(handle)) => image(handle.clone())
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .into(),
        None => initial(&identity.name, &identity.key, size),
    }
}

/// The share of the box of an icon that the plate carrying its shadow takes.
const PLATE: f32 = 0.76;

/// The icon of an application on a tile of the dock: a rounded square of
/// `side`, centered in a box of `slot`, with a faint shadow. Every icon is
/// drawn as those of Reversal, whose rounded square fills `side` of a box of
/// `slot`, whatever theme it comes from; the picture of a game fills the
/// tile. `lifted` is the tile under the pointer.
pub fn tile<'a, Message: 'a>(
    icons: &Icons,
    identity: &Identity,
    slot: f32,
    (side, radius): (f32, f32),
    palette: Palette,
    lifted: bool,
) -> Element<'a, Message> {
    let shadow = if lifted {
        palette.tile_shadow_lifted()
    } else {
        palette.tile_shadow()
    };
    let found = identity.icon.as_deref().and_then(|name| icons.get(name));
    // Under the icon, the plate only carries the shadow: without a color of
    // its own, and well inside the rounded square of any icon (Reversal's
    // fills 86 % of its box, the ones made for macOS 80 %), it never shows
    // past one.
    let plate_side = (slot * PLATE).round();
    let plate =
        container(space().width(plate_side).height(plate_side)).style(move |_| container::Style {
            shadow,
            ..style::fill(Color::TRANSPARENT, radius)
        });
    let picture: Element<'a, Message> = if identity.cover.is_none() && found.is_some() {
        app(icons, identity, slot)
    } else {
        app(icons, identity, side)
    };
    let centered = |content: Element<'a, Message>| -> Element<'a, Message> {
        container(content).center_x(slot).center_y(slot).into()
    };
    let mut layers = stack![centered(plate.into()), centered(picture)];
    if lifted {
        let veil = container(space().width(side).height(side))
            .style(move |_| style::fill(style::alpha(Color::WHITE, 0.14), radius));
        layers = layers.push(centered(veil.into()));
    }
    layers.into()
}

/// A rounded tile of a color that depends on the application, with the
/// first letter of its name.
fn initial<'a, Message: 'a>(name: &str, key: &str, size: f32) -> Element<'a, Message> {
    let letter = name
        .chars()
        .next()
        .map_or('?', |letter| letter.to_ascii_uppercase());
    let label = text(letter.to_string())
        .size(size * 0.5)
        .font(style::bold())
        .color(Color::WHITE);
    let color = tile_color(key);
    container(label)
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(move |_| style::fill(color, size * 0.26))
        .into()
}

/// One of a few pleasant colors, always the same for an application.
pub fn tile_color(key: &str) -> Color {
    let [r, g, b] = coquille_theme::badge_rgb(key);
    Color::from_rgb8(r, g, b)
}

/// The icon of a tray item: its own picture, its icon file, its themed
/// icon, else its initial on a tile of its color.
pub fn tray_icon_element<'a, Message: 'a>(
    dock: &'a Dock,
    item: &'a TrayItem,
    size: f32,
) -> Element<'a, Message> {
    if let Some(pixmap) = &item.pixmap {
        return image(image::Handle::from_rgba(
            pixmap.width,
            pixmap.height,
            pixmap.pixels.clone(),
        ))
        .width(size)
        .height(size)
        .content_fit(ContentFit::Contain)
        .into();
    }
    // The item's own folder comes first: Electron names its icons
    // `status_icon_N`, which no theme has.
    if let Some(path) = &item.icon_file {
        if path.extension().is_some_and(|ext| ext == "svg") {
            return svg(svg::Handle::from_path(path))
                .width(size)
                .height(size)
                .into();
        }
        return image(image::Handle::from_path(path))
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .into();
    }
    if let Some(icon_name) = &item.icon_name {
        if let Some(icon) = dock.icons.get(icon_name) {
            return match icon {
                Icon::Vector(handle) => svg(handle.clone()).width(size).height(size).into(),
                Icon::Raster(handle) => image(handle.clone())
                    .width(size)
                    .height(size)
                    .content_fit(ContentFit::Contain)
                    .into(),
            };
        }
        if let Some(path) = coquille_apps::find_icon(icon_name, dock.icons.theme()) {
            let is_svg = path.extension().is_some_and(|ext| ext == "svg");
            if is_svg {
                return svg(svg::Handle::from_path(path))
                    .width(size)
                    .height(size)
                    .into();
            } else {
                return image(image::Handle::from_path(path))
                    .width(size)
                    .height(size)
                    .content_fit(ContentFit::Contain)
                    .into();
            }
        }
    }
    let letter = item
        .title
        .chars()
        .next()
        .or_else(|| item.id.chars().next())
        .map_or('?', |c| c.to_ascii_uppercase());
    let label = text(letter.to_string())
        .size(size * 0.5)
        .font(style::bold())
        .color(Color::WHITE);
    let color = tile_color(&item.id);
    container(label)
        .center_x(Length::Fixed(size))
        .center_y(Length::Fixed(size))
        .style(move |_| style::fill(color, size * 0.26))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icons_follow_the_accent_of_the_theme_when_none_is_set() {
        let dark = style(ThemeName::Dark, "");
        let theirs = coquille_theme::Tokens::new(ThemeKind::Dark).accent;
        assert_eq!(dark, (ThemeKind::Dark, theirs));

        let chosen = style(ThemeName::Light, "#2f6fed");
        assert_eq!(chosen, (ThemeKind::Light, Rgb::rgb(0x2f_6f_ed)));

        // Gold keeps its gold, and takes the dark icons.
        let gold = style(ThemeName::Gold, "#2f6fed");
        assert_eq!(gold, (ThemeKind::Gold, Rgb::rgb(0xf5_c9_6a)));
    }

    #[test]
    fn an_application_always_gets_the_same_color() {
        assert_eq!(tile_color("discord"), tile_color("discord"));
    }

    #[test]
    fn dock_tile_color_matches_theme_badge_rgb() {
        for app in ["discord", "steam", "org.gnome.Nautilus", "kitty"] {
            let [r, g, b] = coquille_theme::badge_rgb(app);
            assert_eq!(tile_color(app), Color::from_rgb8(r, g, b));
        }
    }
}
