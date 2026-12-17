//! The keyboard layouts XKB knows, and the terminals that can be chosen.

use super::*;

/// The keyboard layouts XKB knows, and the variants of each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layouts {
    /// Name (`fr`) and description (`French`).
    pub(super) layouts: Vec<(String, String)>,
    /// Layout, name (`bepo`) and description (`French (BEPO)`).
    pub(super) variants: Vec<(String, String, String)>,
}

impl Layouts {
    /// Where XKB lists them.
    pub const LIST: &str = "/usr/share/X11/xkb/rules/evdev.lst";

    pub fn load() -> Self {
        Self::parse(&std::fs::read_to_string(Self::LIST).unwrap_or_default())
    }

    /// Reads the list of XKB: sections opened by `! name`, then one line
    /// for each entry, a name and its description.
    pub fn parse(list: &str) -> Self {
        let mut found = Self::default();
        let mut section = "";
        for line in list.lines() {
            if let Some(name) = line.strip_prefix('!') {
                section = name.trim();
                continue;
            }
            let Some((name, description)) = line.trim().split_once(char::is_whitespace) else {
                continue;
            };
            let description = description.trim();
            match section {
                "layout" => found
                    .layouts
                    .push((name.to_owned(), description.to_owned())),
                "variant" => {
                    // `fr: French (BEPO)`.
                    if let Some((layout, description)) = description.split_once(": ") {
                        let variant = (layout.to_owned(), name.to_owned(), description.to_owned());
                        found.variants.push(variant);
                    }
                }
                _ => {}
            }
        }
        // By name: `fr` is easier to find than "French" in a long list.
        found.layouts.sort();
        found
    }

    /// The layouts to choose from; a layout the file names and XKB does not
    /// list is still shown, so that the list never hides what is set.
    pub fn layouts(&self, configured: Option<&str>) -> Vec<Choice> {
        let mut choices = vec![Choice::default("Celle du système")];
        let known = self.layouts.iter();
        choices.extend(known.map(|(name, text)| Choice::new(name, format!("{name} — {text}"))));
        if let Some(name) = configured.filter(|name| chosen(&choices, Some(name)).is_none()) {
            choices.push(Choice::new(name, name));
        }
        choices
    }

    /// The variants of a layout to choose from.
    pub fn variants(&self, layout: &str, configured: Option<&str>) -> Vec<Choice> {
        let mut choices = vec![Choice::default("Par défaut")];
        let own = self.variants.iter().filter(|(of, ..)| of == layout);
        choices.extend(own.map(|(_, name, text)| Choice::new(name, format!("{name} — {text}"))));
        if let Some(name) = configured.filter(|name| chosen(&choices, Some(name)).is_none()) {
            choices.push(Choice::new(name, name));
        }
        choices
    }
}

/// The terminals looked for, in the order the compositor prefers them: it
/// opens the first of the first three when the file names none.
pub(super) const TERMINALS: [&str; 10] = [
    "kitty",
    "alacritty",
    "foot",
    "ghostty",
    "wezterm",
    "konsole",
    "ptyxis",
    "kgx",
    "gnome-terminal",
    "xterm",
];

/// Whether a program is in the `PATH`.
pub fn installed(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| directory.join(name).is_file())
    })
}

/// The terminals found on the system.
pub fn installed_terminals() -> Vec<&'static str> {
    let found = TERMINALS.into_iter().filter(|name| installed(name));
    found.collect()
}

/// The terminals to choose from: the automatic choice, saying which one it
/// is, then the installed ones, then the command the file names if it is
/// none of them.
pub fn terminals(installed: impl Fn(&str) -> bool, configured: Option<&str>) -> Vec<Choice> {
    let automatic = TERMINALS[..3].iter().find(|name| installed(name));
    let automatic = automatic.copied().unwrap_or(TERMINALS[0]);
    let mut choices = vec![Choice::default(format!("Automatique ({automatic})"))];
    let found = TERMINALS.iter().filter(|name| installed(name));
    choices.extend(found.map(|name| Choice::new(name, *name)));
    if let Some(command) = configured.filter(|name| chosen(&choices, Some(name)).is_none()) {
        choices.push(Choice::new(command, command));
    }
    choices
}
