//! The part of `~/.config/coquille/config.toml` the dock reads, and what it
//! writes back when the user changes it with the mouse (the favorites). The `coquille-config` crate does the writing,
//! which leaves the rest of the file as it was, comments included.

use std::collections::BTreeMap;
use std::path::Path;

use coquille_config::{Array, DockPlace, PerScreen, Settings, Value, docks_for, with_value};
pub use coquille_config::{default_path, update};
use coquille_ipc::ThemeKind;
use coquille_model::OutputRole;
use toml_edit::{DocumentMut, Item};

use crate::model::Side;

/// What the dock reads from the configuration. Anything else in the file
/// belongs to the compositor and is ignored here.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Config {
    pub theme: Option<ThemeKind>,
    /// `#rrggbb`.
    pub accent: Option<String>,
    /// The font of the whole shell.
    pub font: coquille_config::UiFont,
    /// The applications of the bar, in order.
    pub favorites: Vec<String>,
    /// What the file says of the side bar of each screen; `None` where it
    /// says nothing. [`Config::docks`] tells on which edge each stands.
    pub places: PerScreen<Option<DockPlace>>,
    /// The icon size of the side bars.
    pub icon_size: Option<u32>,
    pub audio_hidden: Vec<String>,
    pub audio_nicks: BTreeMap<String, String>,
    /// Whether the dock moves (`[animations] enabled`), as the compositor.
    pub animations: bool,
    /// API token for the « Vie quotidienne » card (`[spatial] tasks_token`).
    pub tasks_token: Option<String>,
    /// API token for Kama-Foundry project tickets (`[spatial] foundry_token`).
    pub foundry_token: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redact = |v: &Option<String>| {
            if v.is_some() {
                "Some(\"[redacted]\")"
            } else {
                "None"
            }
        };
        f.debug_struct("Config")
            .field("theme", &self.theme)
            .field("accent", &self.accent)
            .field("font", &self.font)
            .field("favorites", &self.favorites)
            .field("places", &self.places)
            .field("icon_size", &self.icon_size)
            .field("audio_hidden", &self.audio_hidden)
            .field("audio_nicks", &self.audio_nicks)
            .field("animations", &self.animations)
            .field(
                "tasks_token",
                &format_args!("{}", redact(&self.tasks_token)),
            )
            .field(
                "foundry_token",
                &format_args!("{}", redact(&self.foundry_token)),
            )
            .finish()
    }
}

impl Config {
    pub fn icon_size(&self) -> u32 {
        self.icon_size
            .unwrap_or(crate::ui::sidebar::DEFAULT_ICON_SIZE)
    }

    pub fn is_audio_sink_visible(&self, name: &str) -> bool {
        !self.audio_hidden.iter().any(|h| h == name)
    }

    pub fn audio_sink_nick<'a>(&'a self, name: &str) -> Option<&'a str> {
        self.audio_nicks.get(name).map(String::as_str)
    }

    /// The screens `present` (all three when none is known yet), each with
    /// the edge its side bar stands on.
    pub fn docks(&self, present: &[OutputRole]) -> Vec<(OutputRole, Side)> {
        let places = docks_for(&self.places);
        PerScreen::<()>::ROLES
            .into_iter()
            .filter(|role| present.is_empty() || present.contains(role))
            .map(|role| {
                let side = match *places.get(role) {
                    DockPlace::Left => Side::Left,
                    DockPlace::Right => Side::Right,
                };
                (role, side)
            })
            .collect()
    }
}

/// Reads the configuration. A file that is not valid TOML gives the
/// defaults: the compositor is the one that reports it.
pub fn parse(text: &str) -> Config {
    let Ok(document) = text.parse::<DocumentMut>() else {
        return Config {
            animations: true,
            ..Config::default()
        };
    };
    let names = |section: &str, key: &str| -> Option<Vec<String>> {
        let array = document.get(section)?.get(key)?.as_array()?;
        let names = array.iter().filter_map(|name| name.as_str());
        Some(names.map(str::to_owned).collect())
    };
    let text_of = |key: &str| document.get(key).and_then(Item::as_str);
    let dock_int = |key: &str| {
        let value = document.get("dock")?.get(key)?.as_integer()?;
        u32::try_from(value).ok()
    };
    let settings = Settings::parse(text);
    let favorites = names("dock", "favorites").unwrap_or_default();
    let audio_hidden = names("audio", "hidden").unwrap_or_default();
    let audio_nicks = document
        .get("audio")
        .and_then(Item::as_table)
        .and_then(|table| table.get("nicks"))
        .and_then(Item::as_table)
        .map(|table| {
            table
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.to_owned(), s.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Config {
        theme: text_of("theme").and_then(ThemeKind::from_name),
        accent: text_of("accent").map(str::to_owned),
        font: settings.font(),
        places: settings.docks,
        icon_size: dock_int("icon_size"),
        favorites,
        audio_hidden,
        audio_nicks,
        animations: settings.animations(),
        tasks_token: settings.tasks_token,
        foundry_token: settings.foundry_token,
    }
}

/// The file with other favorites; everything else is kept as it was.
/// `None` when the file is not valid TOML: it is then left alone.
pub fn with_favorites(text: &str, favorites: &[String]) -> Option<String> {
    let names: Array = favorites.iter().map(String::as_str).collect();
    with_value(text, &["dock", "favorites"], Value::Array(names))
}

/// The file with another icon size for the dock bar.
#[cfg(test)]
pub fn with_icon_size(text: &str, size: u32) -> Option<String> {
    with_value(text, &["dock", "icon_size"], i64::from(size).into())
}

pub fn load(path: &Path) -> Config {
    parse(&std::fs::read_to_string(path).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r##"# Ma configuration.
theme = "dark"          # sombre le soir
accent = "#7aa7ff"

[outputs]
left = "HDMI-A-1"

[dock]
# Mes applis de tous les jours.
favorites = ["firefox", "discord"]
"##;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_settings_of_the_dock_are_read() {
        let config = parse(FILE);

        assert_eq!(config.theme, Some(ThemeKind::Dark));
        assert_eq!(config.accent.as_deref(), Some("#7aa7ff"));
        assert_eq!(config.favorites, ["firefox", "discord"]);
    }

    #[test]
    fn the_sample_file_of_the_project_gives_favorites() {
        let config = parse(include_str!("../../../config/config.toml"));

        assert_eq!(
            config.favorites.first().map(String::as_str),
            Some("firefox")
        );
        assert_eq!(
            config.docks(&[]),
            [
                (OutputRole::Left, Side::Left),
                (OutputRole::Center, Side::Left),
                (OutputRole::Right, Side::Left)
            ]
        );
    }

    #[test]
    fn every_screen_present_has_its_bar_on_the_edge_said() {
        let config = parse("[dock.screens]\ncenter = \"right\"\n");

        assert_eq!(
            config.docks(&[OutputRole::Center, OutputRole::Right]),
            [
                (OutputRole::Center, Side::Right),
                (OutputRole::Right, Side::Left)
            ]
        );
        // A laptop: its lone screen.
        assert_eq!(
            parse("").docks(&[OutputRole::Center]),
            [(OutputRole::Center, Side::Left)]
        );
        // What means nothing is the usual left edge.
        assert_eq!(
            parse("[dock.screens]\nleft = \"off\"\n").docks(&[OutputRole::Left]),
            [(OutputRole::Left, Side::Left)]
        );
    }

    #[test]
    fn an_empty_file_gives_an_empty_dock() {
        let config = parse("");

        assert!(config.favorites.is_empty());
        assert_eq!(config.theme, None);
    }

    #[test]
    fn a_broken_file_gives_the_defaults() {
        assert_eq!(parse("theme = \n[dock"), parse(""));
    }

    #[test]
    fn what_is_not_a_name_is_skipped() {
        let config = parse("theme = 3\n[dock]\nfavorites = [\"kitty\", 4, \"mpv\"]\n");

        assert_eq!(config.theme, None);
        assert_eq!(config.favorites, ["kitty", "mpv"]);
    }

    #[test]
    fn changing_the_favorites_keeps_the_rest_of_the_file() {
        let changed = with_favorites(FILE, &names(&["discord", "kitty", "firefox"])).unwrap();

        assert_eq!(parse(&changed).favorites, ["discord", "kitty", "firefox"]);
        for kept in [
            "# Ma configuration.",
            "# sombre le soir",
            "# Mes applis de tous les jours.",
            "left = \"HDMI-A-1\"",
        ] {
            assert!(changed.contains(kept), "lost `{kept}` in:\n{changed}");
        }
    }

    #[test]
    fn favorites_are_added_to_a_file_that_had_none() {
        let changed = with_favorites("theme = \"light\"\n", &names(&["kitty"])).unwrap();

        assert_eq!(parse(&changed).favorites, ["kitty"]);
        assert_eq!(parse(&changed).theme, Some(ThemeKind::Light));
    }

    #[test]
    fn a_broken_file_is_never_rewritten() {
        assert_eq!(with_favorites("theme = \n[dock", &names(&["kitty"])), None);
    }

    #[test]
    fn the_icon_size_of_the_dock_is_read_and_written() {
        assert_eq!(parse("[dock]\nicon_size = 32\n").icon_size, Some(32));
        assert_eq!(parse("[dock]\nicon_size = 32\n").icon_size(), 32);
        assert_eq!(parse(FILE).icon_size, None);
        assert_eq!(parse(FILE).icon_size(), 24);

        let changed = with_icon_size(FILE, 28).unwrap();
        assert_eq!(parse(&changed).icon_size, Some(28));
        assert_eq!(parse(&changed).icon_size(), 28);
        assert!(changed.contains("# Mes applis de tous les jours."));
    }
}
