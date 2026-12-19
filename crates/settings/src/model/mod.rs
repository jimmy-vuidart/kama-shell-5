//! What the settings screen offers and shows, without the interface: the
//! pages, the choices of each list, the drawing of the three screens. The
//! screens, layouts, pointer, audio and shortcuts have their own modules.

mod audio;
mod layouts;
mod pointer;
mod screens;
mod shortcuts;

pub use audio::*;
pub use layouts::*;
pub use pointer::*;
pub use screens::*;
pub use shortcuts::*;

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;

use coquille_config::{PerScreen, Settings};
use coquille_ipc::Snapshot;
use coquille_model::{OutputRole, Scale};

/// A page of the settings screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Page {
    #[default]
    Appearance,
    Wallpaper,
    Screens,
    Audio,
    Game,
    Mouse,
    Shortcuts,
    DefaultApps,
    Startup,
    ExternalServices,
    System,
}

impl Page {
    pub const ALL: [Self; 11] = [
        Self::Appearance,
        Self::Wallpaper,
        Self::Screens,
        Self::Audio,
        Self::Game,
        Self::Mouse,
        Self::Shortcuts,
        Self::DefaultApps,
        Self::Startup,
        Self::ExternalServices,
        Self::System,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Appearance => "Apparence",
            Self::Wallpaper => "Fond d'écran",
            Self::Screens => "Écrans",
            Self::Audio => "Son",
            Self::Game => "Mode jeu",
            Self::Mouse => "Souris et pavé",
            Self::Shortcuts => "Raccourcis clavier",
            Self::DefaultApps => "Applications par défaut",
            Self::Startup => "Démarrage",
            Self::ExternalServices => "Services externes",
            Self::System => "Système",
        }
    }

    /// Whether the page has something to show on this system.
    pub fn available(self) -> bool {
        // Autostart entries and systemd units.
        self != Self::Startup || cfg!(target_os = "linux")
    }

    /// What the page is about, under its name.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Appearance => {
                "Le thème, la couleur d'accent, les animations et la barre latérale."
            }
            Self::Wallpaper => "L'image derrière les fenêtres, et sa définition.",
            Self::Screens => "Quel écran est lequel, et sa mise à l'échelle.",
            Self::Audio => {
                "Les périphériques de sortie, leurs surnoms et leur présence dans le lanceur."
            }
            Self::Game => "Ce qui se passe sur l'écran d'un jeu en plein écran.",
            Self::Mouse => {
                "La vitesse du pointeur, le profil d'accélération, le défilement et le pavé \
                 tactile."
            }
            Self::Shortcuts => "Les raccourcis clavier et gestes du shell, en lecture seule.",
            Self::DefaultApps => {
                "Les applications ouvertes automatiquement pour les dossiers, liens et fichiers."
            }
            Self::Startup => "Les applications et services lancés d'eux-mêmes, en lecture seule.",
            Self::ExternalServices => {
                "Les clés d'accès aux services externes utilisés par le bureau."
            }
            Self::System => {
                "Le clavier, la veille des écrans, le terminal et les applications X11."
            }
        }
    }
}

/// A line of a list: what it says, and what choosing it writes. `None` is
/// the choice that leaves the setting to its default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub value: Option<String>,
    pub label: String,
}

impl Choice {
    pub fn new(value: &str, label: impl Into<String>) -> Self {
        Self {
            value: Some(value.to_owned()),
            label: label.into(),
        }
    }

    fn default(label: impl Into<String>) -> Self {
        Self {
            value: None,
            label: label.into(),
        }
    }
}

impl fmt::Display for Choice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.label)
    }
}

/// The line of `choices` that stands for `value`.
pub fn chosen(choices: &[Choice], value: Option<&str>) -> Option<Choice> {
    let found = choices
        .iter()
        .find(|choice| choice.value.as_deref() == value);
    found.cloned()
}

/// The accents offered besides the one of the theme, as `#rrggbb`.
pub const ACCENTS: [&str; 9] = [
    "#5b63e6", "#2f6fed", "#7c5cf5", "#c6409f", "#e5484d", "#f08a24", "#c99a06", "#2f9e63",
    "#0f9aa8",
];

/// A path as the user writes it: `~` for the home directory.
pub fn short_path(path: &Path, home: Option<&OsStr>) -> String {
    let inside = home.and_then(|home| path.strip_prefix(home).ok());
    match inside {
        Some(inside) => format!("~/{}", inside.display()),
        None => path.display().to_string(),
    }
}

/// One parsed `pactl` audio output, kept independent of `config.toml` so
/// matching with updated settings never re-parses the raw JSON output.
pub use coquille_ui::audio::Sink as ParsedSink;

#[cfg(test)]
mod tests {
    use coquille_ipc::Screen;

    use super::*;

    const LIST: &str = "! model\n  pc104           Generic 104-key PC\n\n! layout\n  us              English (US)\n  fr              French\n  de              German\n\n! variant\n  bepo            fr: French (BEPO)\n  azerty          fr: French (AZERTY)\n  neo             de: German (Neo 2)\n\n! option\n  grp             Switching to another layout\n";

    fn labels(choices: &[Choice]) -> Vec<&str> {
        choices.iter().map(|choice| choice.label.as_str()).collect()
    }

    fn snapshot(simulated: bool) -> Snapshot {
        let screen = |name: &str, role, width, height| Screen {
            name: name.to_owned(),
            role,
            x: 0,
            y: 0,
            width,
            height,
            anchored: false,
            scale: Default::default(),
            pixel_width: width,
            pixel_height: height,
        };
        Snapshot {
            simulated,
            screens: vec![
                screen("HDMI-A-1", OutputRole::Left, 1920, 1080),
                screen("DP-2", OutputRole::Center, 3440, 1440),
                screen("DP-1", OutputRole::Right, 1920, 1080),
            ],
            ..Snapshot::default()
        }
    }

    #[test]
    fn layouts_are_listed_by_name_after_the_one_of_the_system() {
        let layouts = Layouts::parse(LIST);

        assert_eq!(
            labels(&layouts.layouts(None)),
            [
                "Celle du système",
                "de — German",
                "fr — French",
                "us — English (US)"
            ]
        );
    }

    #[test]
    fn a_layout_has_its_own_variants_only() {
        let layouts = Layouts::parse(LIST);

        assert_eq!(
            labels(&layouts.variants("fr", None)),
            [
                "Par défaut",
                "bepo — French (BEPO)",
                "azerty — French (AZERTY)"
            ]
        );
        assert_eq!(labels(&layouts.variants("us", None)), ["Par défaut"]);
    }

    #[test]
    fn what_the_file_names_is_listed_even_when_xkb_does_not_know_it() {
        let layouts = Layouts::parse(LIST);

        let choices = layouts.layouts(Some("xx"));

        assert_eq!(chosen(&choices, Some("xx")).unwrap().label, "xx");
        assert_eq!(layouts.layouts(Some("fr")).len(), 4);
        assert_eq!(
            labels(&layouts.variants("fr", Some("oss"))).last(),
            Some(&"oss")
        );
    }

    #[test]
    fn the_real_list_of_the_system_is_understood() {
        let layouts = Layouts::load();

        // Not every machine that runs the tests has XKB data.
        if layouts.layouts.is_empty() {
            return;
        }
        assert!(chosen(&layouts.layouts(None), Some("fr")).is_some());
        assert!(layouts.variants("fr", None).len() > 1);
    }

    #[test]
    fn the_automatic_terminal_says_which_one_it_is() {
        let choices = terminals(|name| matches!(name, "foot" | "konsole"), None);

        assert_eq!(labels(&choices), ["Automatique (foot)", "foot", "konsole"]);
        assert_eq!(chosen(&choices, None).unwrap().label, "Automatique (foot)");
    }

    #[test]
    fn a_command_of_the_file_that_is_no_known_terminal_is_listed() {
        let choices = terminals(|name| name == "kitty", Some("kitty --single-instance"));

        assert_eq!(
            labels(&choices),
            ["Automatique (kitty)", "kitty", "kitty --single-instance"]
        );
        assert_eq!(labels(&terminals(|_| false, None)), ["Automatique (kitty)"]);
    }

    #[test]
    fn screens_are_named_by_the_file_then_by_the_compositor() {
        let settings = Settings::parse("[outputs]\nleft = \"DP-2\"\n");

        let cards = screens(&settings, Some(&snapshot(false)));

        // DP-2 is 3440x1440 in snapshot: size follows the connector, not the old role.
        assert_eq!(cards.left.detail(), "DP-2 · 3440 × 1440");
        assert_eq!(cards.center.detail(), "DP-2 · 3440 × 1440");
        assert_eq!(cards.right.detail(), "DP-1 · 1920 × 1080");
        let choices = connector_choices(&settings, Some(&snapshot(false)));
        let values: Vec<_> = choices.iter().filter_map(|c| c.value.as_deref()).collect();
        assert_eq!(values, ["DP-1", "DP-2", "HDMI-A-1"]);
        assert_eq!(
            labels(&choices),
            [
                "DP-1 · 1920 × 1080",
                "DP-2 · 3440 × 1440",
                "HDMI-A-1 · 1920 × 1080",
            ]
        );
    }

    #[test]
    fn unplugged_configured_connector_is_flagged_with_live_fallback() {
        let settings = Settings::parse("[outputs]\nleft = \"DP-3\"\nright = \"HDMI-A-9\"\n");
        let mut snap = snapshot(false);
        snap.screens[0].name = "DP-3".into();
        snap.screens[0].width = 3440;
        snap.screens[0].height = 1440;
        snap.screens[0].pixel_width = 3440;
        snap.screens[0].pixel_height = 1440;
        snap.screens[1].name = "DP-2".into();
        snap.screens[1].width = 1920;
        snap.screens[1].height = 1080;
        snap.screens[1].pixel_width = 1920;
        snap.screens[1].pixel_height = 1080;

        let cards = screens(&settings, Some(&snap));
        assert_eq!(cards.left.detail(), "DP-3 · 3440 × 1440");
        assert_eq!(cards.center.detail(), "DP-2 · 1920 × 1080");
        assert!(!cards.right.plugged);
        assert_eq!(
            cards.right.detail(),
            "HDMI-A-9 · non branché (actuellement DP-1 · 1920 × 1080)"
        );
        let choices = connector_choices(&settings, Some(&snap));
        assert_eq!(
            labels(&choices),
            [
                "DP-1 · 1920 × 1080",
                "DP-2 · 1920 × 1080",
                "DP-3 · 3440 × 1440",
                "HDMI-A-9 · non branché",
            ]
        );

        // Assigning DP-3 to Center updates the drawing proportions immediately.
        let swapped = Settings::parse("[outputs]\nleft = \"DP-2\"\ncenter = \"DP-3\"\n");
        let swapped_cards = screens(&swapped, Some(&snap));
        let drawn = drawing(&swapped_cards, &PerScreen::<()>::ROLES, 364.0);
        assert_eq!(drawn.left, (96.0, 54.0));
        assert_eq!(drawn.center, (172.0, 72.0));
    }

    #[test]
    fn made_up_screens_lend_their_size_not_their_name() {
        let settings = Settings::parse("[outputs]\ncenter = \"DP-2\"\n");

        let cards = screens(&settings, Some(&snapshot(true)));

        assert_eq!(cards.left.detail(), "1920 × 1080");
        assert_eq!(cards.center.detail(), "DP-2 · 3440 × 1440");
        assert_eq!(connector_choices(&settings, Some(&snapshot(true))).len(), 1);
    }

    #[test]
    fn without_a_compositor_only_the_file_speaks() {
        let cards = screens(&Settings::default(), None);

        assert_eq!(cards.right.detail(), "Non branché");
        assert_eq!(connectors(&cards), PerScreen::default());
    }

    #[test]
    fn the_drawing_keeps_the_proportions_of_the_screens() {
        let cards = screens(&Settings::default(), Some(&snapshot(false)));

        let all = PerScreen::<()>::ROLES;
        let drawn = drawing(&cards, &all, 364.0);

        assert_eq!(drawn.left, (96.0, 54.0));
        assert_eq!(drawn.center, (172.0, 72.0));
        assert_eq!(drawn.right, (96.0, 54.0));
        // Unknown sizes are drawn as the real setup.
        assert_eq!(
            drawing(&screens(&Settings::default(), None), &all, 364.0),
            drawn
        );
    }

    #[test]
    fn a_laptop_shows_one_screen_with_its_pixels_and_its_scale() {
        let mut laptop = snapshot(false);
        laptop.screens = vec![coquille_ipc::Screen {
            name: "eDP-1".into(),
            role: OutputRole::Center,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            anchored: false,
            scale: Scale::new(2.0),
            pixel_width: 3840,
            pixel_height: 2160,
        }];

        let shown = shown_roles(Some(&laptop));
        let cards = screens(&Settings::default(), Some(&laptop));

        assert_eq!(shown, [OutputRole::Center]);
        assert_eq!(screen_title(OutputRole::Center, shown.len()), "Écran");
        assert_eq!(cards.center.detail(), "eDP-1 · 3840 × 2160 · 200\u{202f}%");
        let drawn = drawing(&cards, &shown, 364.0);
        assert_eq!(drawn.center, (182.0, 102.0));
        assert_eq!(drawn.left, (0.0, 0.0));
        assert_eq!(shown_roles(None).len(), 3);
    }

    #[test]
    fn every_scale_is_offered_and_read_back() {
        let choices = scale_choices();

        assert_eq!(choices.len(), 9);
        assert_eq!(choices[4].label, "200\u{202f}%");
        assert_eq!(scale_of(&choices[4]), Scale::new(2.0));
        assert_eq!(scale_choice(Scale::new(1.25)), Some(choices[1].clone()));
    }

    #[test]
    fn the_home_directory_is_written_as_a_tilde() {
        let home = Some(OsStr::new("/home/jimmy"));
        let inside = Path::new("/home/jimmy/.config/coquille/config.toml");

        assert_eq!(short_path(inside, home), "~/.config/coquille/config.toml");
        assert_eq!(
            short_path(Path::new("/etc/config.toml"), home),
            "/etc/config.toml"
        );
        assert_eq!(
            short_path(inside, None),
            "/home/jimmy/.config/coquille/config.toml"
        );
    }

    #[test]
    fn mouse_speed_slider_conversions() {
        assert_eq!(speed_to_slider(0.0), 0);
        assert_eq!(speed_to_slider(0.5), 50);
        assert_eq!(speed_to_slider(-0.75), -75);
        assert_eq!(speed_to_slider(1.5), 100);
        assert_eq!(speed_to_slider(-2.0), -100);

        assert_eq!(slider_to_speed(0), 0.0);
        assert_eq!(slider_to_speed(50), 0.5);
        assert_eq!(slider_to_speed(-75), -0.75);
        assert_eq!(slider_to_speed(120), 1.0);
        assert_eq!(slider_to_speed(-150), -1.0);
    }

    #[test]
    fn dock_icon_size_slider_snaps_and_clamps() {
        assert_eq!(dock_icon_size_on_slider(24), 24);
        assert_eq!(dock_icon_size_on_slider(16), 16);
        assert_eq!(dock_icon_size_on_slider(64), 64);
        assert_eq!(dock_icon_size_on_slider(10), 16);
        assert_eq!(dock_icon_size_on_slider(70), 64);
        assert_eq!(dock_icon_size_on_slider(25), 24);
        assert_eq!(dock_icon_size_on_slider(27), 28);
    }

    #[test]
    fn every_page_has_a_name_and_summary() {
        for page in Page::ALL {
            assert!(!page.name().is_empty());
            assert!(!page.summary().is_empty());
        }
    }

    #[test]
    fn every_shortcut_group_and_entry_is_complete() {
        assert!(!SHORTCUT_GROUPS.is_empty());
        for group in SHORTCUT_GROUPS {
            assert!(!group.title.is_empty());
            assert!(!group.entries.is_empty());
            for entry in group.entries {
                assert!(!entry.title.is_empty());
                assert!(!entry.detail.is_empty());
                assert!(!entry.keys.is_empty());
                assert!(entry.keys.iter().all(|key| !key.is_empty()));
            }
        }
    }

    #[test]
    fn audio_sinks_are_parsed_and_configured() {
        let json = r#"[
            {
                "name": "alsa_output.pci-0000_01_00.1.hdmi-stereo",
                "description": "HDA NVidia Digital Stereo (HDMI)",
                "properties": { "node.nick": "HDMI Audio" }
            },
            {
                "name": "alsa_output.usb-SteelSeries_Arctis_Nova_Pro-00.analog-stereo",
                "description": "SteelSeries Arctis Nova Pro Wireless",
                "properties": { "node.nick": "Arctis Nova Pro" }
            }
        ]"#;

        let config = r#"
[audio]
hidden = ["alsa_output.pci-0000_01_00.1.hdmi-stereo"]

[audio.nicks]
"alsa_output.usb-SteelSeries_Arctis_Nova_Pro-00.analog-stereo" = "Casque gaming"
"#;
        let settings = Settings::parse(config);
        let sinks = parse_audio_sinks(
            json,
            "",
            Some("alsa_output.usb-SteelSeries_Arctis_Nova_Pro-00.analog-stereo"),
            &settings,
        );

        assert_eq!(sinks.len(), 2);

        assert_eq!(sinks[0].name, "alsa_output.pci-0000_01_00.1.hdmi-stereo");
        assert_eq!(sinks[0].description, "HDA NVidia Digital Stereo (HDMI)");
        assert_eq!(sinks[0].nick, None);
        assert!(!sinks[0].visible);
        assert!(!sinks[0].active);

        assert_eq!(
            sinks[1].name,
            "alsa_output.usb-SteelSeries_Arctis_Nova_Pro-00.analog-stereo"
        );
        assert_eq!(sinks[1].description, "SteelSeries Arctis Nova Pro Wireless");
        assert_eq!(sinks[1].nick.as_deref(), Some("Casque gaming"));
        assert!(sinks[1].visible);
        assert!(sinks[1].active);
    }

    #[test]
    fn idle_screen_off_presets_and_custom_values_roundtrip() {
        let presets = idle_screen_off_choices(600);
        assert_eq!(presets.len(), IDLE_SCREEN_OFF_PRESETS.len());
        let ten_min = idle_screen_off_choice(&presets, 600).unwrap();
        assert_eq!(ten_min.label, "10 min");
        assert_eq!(idle_screen_off_of(&ten_min), 600);

        let never = idle_screen_off_choice(&presets, 0).unwrap();
        assert_eq!(never.label, "Jamais");
        assert_eq!(idle_screen_off_of(&never), 0);

        let custom_min = idle_screen_off_choices(120);
        assert_eq!(custom_min.len(), IDLE_SCREEN_OFF_PRESETS.len() + 1);
        let two_min = idle_screen_off_choice(&custom_min, 120).unwrap();
        assert_eq!(two_min.label, "2 min");
        assert_eq!(idle_screen_off_of(&two_min), 120);

        let custom_sec = idle_screen_off_choices(45);
        let forty_five = idle_screen_off_choice(&custom_sec, 45).unwrap();
        assert_eq!(forty_five.label, "45 s");
        assert_eq!(idle_screen_off_of(&forty_five), 45);
    }
}
