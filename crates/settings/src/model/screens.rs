//! The screens as the settings show them: their names and roles, the
//! scale and connector choices, the drawing of their arrangement, and the
//! delay before they sleep.

use super::*;

/// The user-visible name of a screen.
pub fn screen_name(role: OutputRole) -> &'static str {
    match role {
        OutputRole::Left => "Écran gauche",
        OutputRole::Center => "Écran central",
        OutputRole::Right => "Écran droit",
    }
}

/// The name of a screen on the page: a lone screen (a laptop) is simply
/// « Écran ».
pub fn screen_title(role: OutputRole, shown: usize) -> &'static str {
    if shown == 1 {
        "Écran"
    } else {
        screen_name(role)
    }
}

/// The screens the page shows: the ones the compositor has, else (outside
/// of coquille, to set the file for the next start) all three.
pub fn shown_roles(snapshot: Option<&Snapshot>) -> Vec<OutputRole> {
    let live = snapshot.map(|snapshot| &snapshot.screens);
    match live.filter(|screens| !screens.is_empty()) {
        Some(screens) => PerScreen::<()>::ROLES
            .into_iter()
            .filter(|role| screens.iter().any(|screen| screen.role == *role))
            .collect(),
        None => PerScreen::<()>::ROLES.to_vec(),
    }
}

/// The page shows the touchpad's settings: there is one, or this does not
/// run inside coquille (the file is set for the next start).
pub fn shows_touchpad(snapshot: Option<&Snapshot>) -> bool {
    snapshot.is_none_or(|snapshot| snapshot.touchpad)
}

/// The scales offered, from 100 % to 300 %.
pub fn scale_choices() -> Vec<Choice> {
    Scale::ALL
        .iter()
        .map(|scale| Choice::new(&scale.get().to_string(), scale.label()))
        .collect()
}

/// The scale a line of [`scale_choices`] stands for.
pub fn scale_of(choice: &Choice) -> Scale {
    let value = choice.value.as_deref().and_then(|value| value.parse().ok());
    Scale::new(value.unwrap_or(1.0))
}

/// The line of [`scale_choices`] for `scale`.
pub fn scale_choice(scale: Scale) -> Option<Choice> {
    chosen(&scale_choices(), Some(&scale.get().to_string()))
}

/// Preset inactivity delays before powering screens off, in seconds (`0` = never).
pub const IDLE_SCREEN_OFF_PRESETS: [(u64, &str); 5] = [
    (0, "Jamais"),
    (300, "5 min"),
    (600, "10 min"),
    (900, "15 min"),
    (1800, "30 min"),
];

/// Choices for automatic DPMS screen-off. A custom value already set in the
/// configuration file is kept in the list so it is never hidden.
pub fn idle_screen_off_choices(current: u64) -> Vec<Choice> {
    let mut choices: Vec<Choice> = IDLE_SCREEN_OFF_PRESETS
        .iter()
        .map(|(secs, label)| Choice::new(&secs.to_string(), *label))
        .collect();
    if !IDLE_SCREEN_OFF_PRESETS
        .iter()
        .any(|(secs, _)| *secs == current)
    {
        choices.push(Choice::new(
            &current.to_string(),
            format_idle_delay(current),
        ));
    }
    choices
}

/// The line of [`idle_screen_off_choices`] matching `current`.
pub fn idle_screen_off_choice(choices: &[Choice], current: u64) -> Option<Choice> {
    chosen(choices, Some(&current.to_string()))
}

/// The delay in seconds a line of [`idle_screen_off_choices`] stands for.
pub fn idle_screen_off_of(choice: &Choice) -> u64 {
    choice
        .value
        .as_deref()
        .and_then(|value| value.parse().ok())
        .unwrap_or(Settings::DEFAULT_IDLE_SCREEN_OFF_SECS)
}

pub(super) fn format_idle_delay(secs: u64) -> String {
    if secs == 0 {
        "Jamais".to_owned()
    } else if secs.is_multiple_of(60) {
        format!("{} min", secs / 60)
    } else {
        format!("{secs} s")
    }
}

/// A screen as the page draws and names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenCard {
    pub role: OutputRole,
    /// The connector the screen is on, or will be.
    pub connector: Option<String>,
    /// In pixels, when known for `connector` (or the simulated screen).
    pub size: Option<(i32, i32)>,
    /// What the compositor draws it at.
    pub scale: Option<Scale>,
    /// Whether `connector` is currently plugged in (`true` when simulated
    /// or outside coquille).
    pub plugged: bool,
    /// When `connector` is unplugged while another screen currently holds
    /// `role`, that live screen's name and pixel size.
    pub actual: Option<(String, (i32, i32))>,
}

pub(super) fn pixel_size(screen: &coquille_ipc::Screen) -> (i32, i32) {
    // Older compositors only said the logical size.
    if screen.pixel_width > 0 && screen.pixel_height > 0 {
        (screen.pixel_width, screen.pixel_height)
    } else {
        (screen.width, screen.height)
    }
}

impl ScreenCard {
    /// `HDMI-A-1 · 1920 × 1080`, and its scale when it is not 100 %.
    pub fn detail(&self) -> String {
        if !self.plugged
            && let Some(connector) = &self.connector
        {
            return match &self.actual {
                Some((actual, (width, height))) => format!(
                    "{connector} · non branché (actuellement {actual} · {width} × {height})"
                ),
                None => format!("{connector} · non branché"),
            };
        }
        let scale = self.scale.filter(|scale| *scale != Scale::ONE);
        let size = self.size.map(|(width, height)| match scale {
            Some(scale) => format!("{width} × {height} · {}", scale.label()),
            None => format!("{width} × {height}"),
        });
        match (&self.connector, size) {
            (Some(connector), Some(size)) => format!("{connector} · {size}"),
            (Some(connector), None) => connector.clone(),
            (None, Some(size)) => size,
            (None, None) => "Non branché".to_owned(),
        }
    }
}

/// The three screens: their connectors as the file names them, else as the
/// compositor found them, and the pixel size of each connector.
pub fn screens(settings: &Settings, snapshot: Option<&Snapshot>) -> PerScreen<ScreenCard> {
    let real_snapshot = snapshot.filter(|snapshot| !snapshot.simulated);
    let card = |role: OutputRole| {
        let live_role =
            snapshot.and_then(|snapshot| snapshot.screens.iter().find(|s| s.role == role));
        let configured = settings.outputs.get(role).clone();
        if let Some(real) = real_snapshot {
            let connector = configured.or_else(|| live_role.map(|screen| screen.name.clone()));
            let by_name = connector
                .as_deref()
                .and_then(|name| real.screens.iter().find(|screen| screen.name == name));
            let plugged = connector.is_none() || by_name.is_some();
            let actual = (!plugged)
                .then(|| live_role.map(|screen| (screen.name.clone(), pixel_size(screen))))
                .flatten();
            ScreenCard {
                role,
                connector,
                size: by_name.map(pixel_size),
                scale: live_role.map(|screen| screen.scale),
                plugged,
                actual,
            }
        } else {
            // Made-up screens have made-up names: only the file names connectors.
            ScreenCard {
                role,
                connector: configured,
                size: live_role.map(pixel_size),
                scale: live_role.map(|screen| screen.scale),
                plugged: true,
                actual: None,
            }
        }
    };
    PerScreen {
        left: card(OutputRole::Left),
        center: card(OutputRole::Center),
        right: card(OutputRole::Right),
    }
}

/// The connector of each screen, as [`screens`] shows them.
pub fn connectors(cards: &PerScreen<ScreenCard>) -> PerScreen<Option<String>> {
    PerScreen {
        left: cards.left.connector.clone(),
        center: cards.center.connector.clone(),
        right: cards.right.connector.clone(),
    }
}

/// The connectors a screen can be given: the ones of the screens plugged
/// in (with their resolution), then any configured ones that are unplugged.
pub fn connector_choices(settings: &Settings, snapshot: Option<&Snapshot>) -> Vec<Choice> {
    if let Some(real) = snapshot.filter(|snapshot| !snapshot.simulated) {
        let mut plugged: Vec<&coquille_ipc::Screen> = real.screens.iter().collect();
        plugged.sort_by(|a, b| a.name.cmp(&b.name));
        let mut choices: Vec<Choice> = plugged
            .iter()
            .map(|screen| {
                let (width, height) = pixel_size(screen);
                Choice::new(
                    &screen.name,
                    format!("{} · {width} × {height}", screen.name),
                )
            })
            .collect();
        let mut extra: Vec<String> = PerScreen::<()>::ROLES
            .into_iter()
            .filter_map(|role| settings.outputs.get(role).clone())
            .filter(|name| !plugged.iter().any(|screen| screen.name == *name))
            .collect();
        extra.sort();
        extra.dedup();
        for name in extra {
            choices.push(Choice::new(&name, format!("{name} · non branché")));
        }
        choices
    } else {
        let mut names: Vec<String> = PerScreen::<()>::ROLES
            .into_iter()
            .filter_map(|role| settings.outputs.get(role).clone())
            .collect();
        names.sort();
        names.dedup();
        names.iter().map(|name| Choice::new(name, name)).collect()
    }
}

/// The size of each screen on the drawing of the page, `width` wide in all
/// without the gaps (half of it for a lone screen, which would be drawn too
/// large). A screen of unknown size is drawn as the real setup has it: 21:9
/// in the center, 16:9 on the sides. A screen not `shown` is not drawn.
pub fn drawing(
    cards: &PerScreen<ScreenCard>,
    shown: &[OutputRole],
    width: f32,
) -> PerScreen<(f32, f32)> {
    let size = |card: &ScreenCard| {
        if !shown.contains(&card.role) {
            return (0.0, 0.0);
        }
        let usual = match card.role {
            OutputRole::Center => (3440, 1440),
            OutputRole::Left | OutputRole::Right => (1920, 1080),
        };
        let (w, h) = card
            .size
            .or_else(|| card.actual.as_ref().map(|(_, size)| *size))
            .filter(|(w, h)| *w > 0 && *h > 0)
            .unwrap_or(usual);
        (w as f32, h as f32)
    };
    let sizes = [size(&cards.left), size(&cards.center), size(&cards.right)];
    let width = if shown.len() == 1 { width / 2.0 } else { width };
    let scale = width / sizes.iter().map(|(w, _)| w).sum::<f32>().max(1.0);
    let scaled = |(w, h): (f32, f32)| ((w * scale).round(), (h * scale).round());
    PerScreen {
        left: scaled(sizes[0]),
        center: scaled(sizes[1]),
        right: scaled(sizes[2]),
    }
}
