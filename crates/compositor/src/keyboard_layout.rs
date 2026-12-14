//! Which keyboard layout to use.
//!
//! Nested, the host only hands over key positions, so the compositor needs
//! its own layout. Without one, XKB falls back to QWERTY.

use std::fs;

const XORG_KEYBOARD_CONF: &str = "/etc/X11/xorg.conf.d/00-keyboard.conf";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyboardLayout {
    pub layout: String,
    pub variant: String,
    pub options: Option<String>,
}

/// Reads the layout that `localectl` writes for X11.
pub fn parse_xorg_conf(text: &str) -> Option<KeyboardLayout> {
    let mut found = KeyboardLayout::default();
    for line in text.lines().map(str::trim) {
        // Lines look like: Option "XkbLayout" "fr"
        let mut quoted = line.split('"').skip(1).step_by(2);
        if !line.starts_with("Option") {
            continue;
        }
        let (Some(name), Some(value)) = (quoted.next(), quoted.next()) else {
            continue;
        };
        match name {
            "XkbLayout" => found.layout = value.to_owned(),
            "XkbVariant" => found.variant = value.to_owned(),
            "XkbOptions" => found.options = Some(value.to_owned()),
            _ => {}
        }
    }
    (!found.layout.is_empty()).then_some(found)
}

/// The layout given on the command line, else `XKB_DEFAULT_LAYOUT` (handled
/// by XKB itself when the layout is empty), else the system's X11 layout.
pub fn detect(requested: Option<&str>, variant: Option<&str>) -> KeyboardLayout {
    if let Some(layout) = requested {
        return KeyboardLayout {
            layout: layout.to_owned(),
            variant: variant.unwrap_or_default().to_owned(),
            options: None,
        };
    }
    if std::env::var_os("XKB_DEFAULT_LAYOUT").is_some() {
        return KeyboardLayout::default();
    }
    fs::read_to_string(XORG_KEYBOARD_CONF)
        .ok()
        .and_then(|text| parse_xorg_conf(&text))
        .unwrap_or_default()
}

/// The layout to use: the usual one, or plain US QWERTY (keeping the
/// options, such as Caps Lock as Escape) while QWERTY is forced.
pub fn effective(base: &KeyboardLayout, qwerty: bool) -> KeyboardLayout {
    if !qwerty {
        return base.clone();
    }
    KeyboardLayout {
        layout: "us".to_owned(),
        variant: String::new(),
        options: base.options.clone(),
    }
}

/// A key of the Alt + Shift chord that switches the layout, as on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordKey {
    Alt,
    Shift,
}

/// Tells the Alt + Shift chord (both held, then both let go, with nothing
/// else in between) from their use in a shortcut or in a game.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LayoutChord {
    alt: bool,
    shift: bool,
    armed: bool,
}

impl LayoutChord {
    /// A key went down: `key` when it is Alt or Shift, and `others` when Ctrl
    /// or Super is held.
    pub fn key_pressed(&mut self, key: Option<ChordKey>, others: bool) {
        match key {
            Some(ChordKey::Alt) => self.alt = true,
            Some(ChordKey::Shift) => self.shift = true,
            None => {
                self.armed = false;
                return;
            }
        }
        if others {
            self.armed = false;
        } else if self.alt && self.shift {
            self.armed = true;
        }
    }

    /// A key went up. Returns whether this completes the chord: the last of
    /// Alt and Shift let go.
    pub fn key_released(&mut self, key: Option<ChordKey>) -> bool {
        match key {
            Some(ChordKey::Alt) => self.alt = false,
            Some(ChordKey::Shift) => self.shift = false,
            None => return false,
        }
        !self.alt && !self.shift && std::mem::take(&mut self.armed)
    }

    /// A mouse button while the chord is held: it is no longer the chord.
    pub fn disturb(&mut self) {
        self.armed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRENCH: &str = r#"
# Written by systemd-localed(8), read by systemd-localed and Xorg.
Section "InputClass"
        Identifier "system-keyboard"
        MatchIsKeyboard "on"
        Option "XkbLayout" "fr"
EndSection
"#;

    #[test]
    fn the_layout_is_read_from_the_xorg_conf() {
        assert_eq!(
            parse_xorg_conf(FRENCH),
            Some(KeyboardLayout {
                layout: "fr".into(),
                variant: String::new(),
                options: None,
            })
        );
    }

    #[test]
    fn variant_and_options_are_read_too() {
        let conf = r#"
            Option "XkbLayout" "us"
            Option "XkbVariant" "intl"
            Option "XkbOptions" "caps:escape,compose:ralt"
        "#;

        assert_eq!(
            parse_xorg_conf(conf),
            Some(KeyboardLayout {
                layout: "us".into(),
                variant: "intl".into(),
                options: Some("caps:escape,compose:ralt".into()),
            })
        );
    }

    #[test]
    fn a_conf_without_layout_gives_nothing() {
        assert_eq!(
            parse_xorg_conf("Section \"InputClass\"\nEndSection\n"),
            None
        );
    }

    #[test]
    fn commented_lines_are_ignored() {
        let conf = "# Option \"XkbLayout\" \"de\"\nOption \"XkbLayout\" \"fr\"\n";

        assert_eq!(parse_xorg_conf(conf).unwrap().layout, "fr");
    }

    #[test]
    fn forced_qwerty_is_plain_us_with_the_same_options() {
        let base = KeyboardLayout {
            layout: "fr".into(),
            variant: "bepo".into(),
            options: Some("caps:escape".into()),
        };

        assert_eq!(effective(&base, false), base);
        let qwerty = effective(&base, true);
        assert_eq!(qwerty.layout, "us");
        assert_eq!(qwerty.variant, "");
        assert_eq!(qwerty.options.as_deref(), Some("caps:escape"));
    }

    use ChordKey::{Alt, Shift};

    #[test]
    fn alt_then_shift_let_go_switches_once() {
        let mut chord = LayoutChord::default();
        chord.key_pressed(Some(Alt), false);
        chord.key_pressed(Some(Shift), false);
        assert!(!chord.key_released(Some(Shift)));
        assert!(chord.key_released(Some(Alt)));
        chord.key_pressed(Some(Alt), false);
        assert!(!chord.key_released(Some(Alt)));
    }

    #[test]
    fn a_shortcut_with_alt_and_shift_is_not_the_chord() {
        let mut chord = LayoutChord::default();
        chord.key_pressed(Some(Shift), false);
        chord.key_pressed(Some(Alt), false);
        chord.key_pressed(None, false); // Alt+Shift+E
        chord.key_released(None);
        assert!(!chord.key_released(Some(Alt)));
        assert!(!chord.key_released(Some(Shift)));
    }

    #[test]
    fn ctrl_or_a_click_spoils_the_chord() {
        let mut chord = LayoutChord::default();
        chord.key_pressed(Some(Alt), true);
        chord.key_pressed(Some(Shift), true);
        chord.key_released(Some(Shift));
        assert!(!chord.key_released(Some(Alt)));

        chord.key_pressed(Some(Alt), false);
        chord.key_pressed(Some(Shift), false);
        chord.disturb();
        chord.key_released(Some(Shift));
        assert!(!chord.key_released(Some(Alt)));
    }
}
