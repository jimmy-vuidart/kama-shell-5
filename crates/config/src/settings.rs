//! Every setting of the file a settings screen shows, read leniently (what
//! is missing or means nothing is simply not set), and how each is written
//! back.

use std::collections::BTreeMap;

use coquille_ipc::ThemeName;
use coquille_model::{LayoutKind, OutputRole, Scale};
use toml_edit::{DocumentMut, Item, Value};

use crate::edit::{with_value, without};

/// One thing for each of the three screens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PerScreen<T> {
    pub left: T,
    pub center: T,
    pub right: T,
}

impl<T> PerScreen<T> {
    pub const ROLES: [OutputRole; 3] = [OutputRole::Left, OutputRole::Center, OutputRole::Right];

    pub fn get(&self, role: OutputRole) -> &T {
        match role {
            OutputRole::Left => &self.left,
            OutputRole::Center => &self.center,
            OutputRole::Right => &self.right,
        }
    }

    pub fn get_mut(&mut self, role: OutputRole) -> &mut T {
        match role {
            OutputRole::Left => &mut self.left,
            OutputRole::Center => &mut self.center,
            OutputRole::Right => &mut self.right,
        }
    }

    pub fn from_roles(of: impl Fn(OutputRole) -> T) -> Self {
        Self {
            left: of(OutputRole::Left),
            center: of(OutputRole::Center),
            right: of(OutputRole::Right),
        }
    }
}

/// The name of a screen in the file.
fn role_name(role: OutputRole) -> &'static str {
    match role {
        OutputRole::Left => "left",
        OutputRole::Center => "center",
        OutputRole::Right => "right",
    }
}

/// Whether a screen has a dock, and which way it lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockPlace {
    /// A column on the left edge.
    Vertical,
    /// A column on the right edge.
    VerticalRight,
    /// A row on the bottom edge.
    Horizontal,
    Off,
}

impl DockPlace {
    pub const ALL: [Self; 4] = [
        Self::Vertical,
        Self::VerticalRight,
        Self::Horizontal,
        Self::Off,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Vertical => "vertical",
            Self::VerticalRight => "vertical-right",
            Self::Horizontal => "horizontal",
            Self::Off => "off",
        }
    }

    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|place| place.name() == name)
    }

    /// What a screen has when the file says nothing of it: a dock on the
    /// left screen, upright on its left edge, none elsewhere.
    pub fn usual(role: OutputRole) -> Self {
        match role {
            OutputRole::Left => Self::Vertical,
            OutputRole::Center | OutputRole::Right => Self::Off,
        }
    }
}

/// The dock of each screen, given what the file says of each (`None`
/// where it says nothing) and which screens are `present`. A screen the file
/// says nothing of has its usual dock (one on the left screen). When the
/// file says nothing of any present screen and none of them would have a
/// dock (a laptop: its lone screen is the center), the first present screen
/// (the center first) gets an upright dock on its left edge. Once the file
/// names a present screen, it is taken at its word. With no screen known,
/// every screen counts as present.
pub fn docks_for(
    said: &PerScreen<Option<DockPlace>>,
    present: &[OutputRole],
) -> PerScreen<DockPlace> {
    docks_for_mode(said, present, ShellMode::Classic)
}

/// The dock of each screen, taking `mode` into account.
///
/// In [`ShellMode::Classic`], follows the classic default (left screen only,
/// with a lone-screen fallback). In [`ShellMode::Spatial`], every screen
/// defaults to a permanent vertical sidebar on its left edge unless explicitly
/// set in `said`, and [`DockPlace::Horizontal`] falls back to
/// [`DockPlace::Vertical`].
pub fn docks_for_mode(
    said: &PerScreen<Option<DockPlace>>,
    present: &[OutputRole],
    mode: ShellMode,
) -> PerScreen<DockPlace> {
    if mode == ShellMode::Spatial {
        return PerScreen::from_roles(|role| match said.get(role) {
            Some(place) => effective_dock_place(*place, ShellMode::Spatial),
            None => DockPlace::Vertical,
        });
    }
    let mut docks = PerScreen::from_roles(|role| said.get(role).unwrap_or(DockPlace::usual(role)));
    let present: Vec<OutputRole> = if present.is_empty() {
        PerScreen::<()>::ROLES.to_vec()
    } else {
        present.to_vec()
    };
    let has_one = present
        .iter()
        .any(|role| *docks.get(*role) != DockPlace::Off);
    let unsaid = present.iter().all(|role| said.get(*role).is_none());
    if !has_one && unsaid {
        let order = [OutputRole::Center, OutputRole::Left, OutputRole::Right];
        if let Some(role) = order.into_iter().find(|role| present.contains(role)) {
            *docks.get_mut(role) = DockPlace::Vertical;
        }
    }
    docks
}

/// A mouse pointer acceleration profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAccelProfile {
    Adaptive,
    Flat,
}

impl MouseAccelProfile {
    pub const ALL: [Self; 2] = [Self::Adaptive, Self::Flat];

    pub fn name(self) -> &'static str {
        match self {
            Self::Adaptive => "adaptive",
            Self::Flat => "flat",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|profile| profile.name() == name)
    }
}

/// What makes a touchpad right-click: two fingers anywhere, or a press in
/// its bottom right corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchpadClick {
    Fingers,
    Areas,
}

impl TouchpadClick {
    pub const ALL: [Self; 2] = [Self::Fingers, Self::Areas];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fingers => "clickfinger",
            Self::Areas => "areas",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|click| click.name() == name)
    }
}

/// How a wallpaper image is scaled or fitted to the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WallpaperMode {
    #[default]
    Fill,
    Fit,
    Center,
    Tile,
}

impl WallpaperMode {
    pub const ALL: [Self; 4] = [Self::Fill, Self::Fit, Self::Center, Self::Tile];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Fit => "fit",
            Self::Center => "center",
            Self::Tile => "tile",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }
}

/// Which version of the default « glass » wallpaper a 16:9 screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WallpaperDefinition {
    /// The one that suits the definition of the screen.
    #[default]
    Auto,
    /// 1920 × 1080.
    Hd,
    /// 3840 × 2160.
    Uhd,
}

impl WallpaperDefinition {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Hd, Self::Uhd];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Hd => "1080p",
            Self::Uhd => "4k",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|definition| definition.name() == name)
    }
}

/// Which shell experience coquille runs: classic columns + floating dock,
/// or spatial maximized windows + permanent vertical sidebar + spatial launcher.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ShellMode {
    #[default]
    Classic,
    Spatial,
}

impl ShellMode {
    pub const ALL: [Self; 2] = [Self::Classic, Self::Spatial];

    pub fn name(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Spatial => "spatial",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classique",
            Self::Spatial => "Spatial",
        }
    }
}

/// Effective dock placement for a given shell mode: in Spatial mode, a
/// horizontal bottom dock gracefully maps to a left vertical sidebar
/// without modifying the user's configuration file.
pub fn effective_dock_place(place: DockPlace, mode: ShellMode) -> DockPlace {
    match (mode, place) {
        (ShellMode::Spatial, DockPlace::Horizontal) => DockPlace::Vertical,
        (_, place) => place,
    }
}

/// What the file says. `None` is a setting left to its default.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    pub theme: Option<ThemeName>,
    /// `#rrggbb`.
    pub accent: Option<String>,
    pub terminal: Option<String>,
    pub xwayland: Option<bool>,
    pub mode: Option<ShellMode>,
    /// The connector of each screen.
    pub outputs: PerScreen<Option<String>>,
    pub keyboard_layout: Option<String>,
    pub keyboard_variant: Option<String>,
    pub sticky_edges_ms: Option<u64>,
    pub direct_scanout: Option<bool>,
    pub vrr: Option<bool>,
    /// Seconds of inactivity before powering screens off via DPMS (0 = never).
    pub idle_screen_off_secs: Option<u64>,
    /// Whether pointer motion wakes screens from DPMS off.
    pub idle_wake_on_motion: Option<bool>,
    /// Windows and panels ease from one place to the next.
    pub animations: Option<bool>,
    pub docks: PerScreen<Option<DockPlace>>,
    /// How each screen arranges the windows tidied into it.
    pub layouts: PerScreen<Option<LayoutKind>>,
    /// How much bigger each screen draws everything.
    pub scales: PerScreen<Option<Scale>>,
    pub dock_icon_size: Option<u32>,
    pub mouse_accel_speed: Option<f64>,
    pub mouse_accel_profile: Option<MouseAccelProfile>,
    pub mouse_natural_scroll: Option<bool>,
    pub mouse_left_handed: Option<bool>,
    pub touchpad_tap: Option<bool>,
    pub touchpad_tap_drag: Option<bool>,
    pub touchpad_disable_while_typing: Option<bool>,
    pub touchpad_natural_scroll: Option<bool>,
    pub touchpad_accel_speed: Option<f64>,
    pub touchpad_click: Option<TouchpadClick>,
    pub wallpaper_path: Option<String>,
    pub wallpapers: PerScreen<Option<String>>,
    pub wallpaper_mode: Option<WallpaperMode>,
    pub wallpaper_definition: Option<WallpaperDefinition>,
    pub audio_hidden: Vec<String>,
    pub audio_nicks: BTreeMap<String, String>,
    /// API token for the spatial launcher's daily tasks card (`[spatial] tasks_token`).
    pub tasks_token: Option<String>,
    /// API token for Kama-Foundry project tickets (`[spatial] foundry_token`).
    pub foundry_token: Option<String>,
}

impl Settings {
    pub const DEFAULT_STICKY_EDGES_MS: u64 = 300;
    pub const DEFAULT_DOCK_ICON_SIZE: u32 = 24;
    pub const DEFAULT_IDLE_SCREEN_OFF_SECS: u64 = 600;

    /// Reads the file. One that is not valid TOML says nothing.
    pub fn parse(text: &str) -> Self {
        let Ok(document) = text.parse::<DocumentMut>() else {
            return Self::default();
        };
        let item = |path: &[&str]| {
            let mut item = Some(document.as_item());
            for name in path {
                item = item.and_then(|item| item.get(name));
            }
            item
        };
        let text_of = |path: &[&str]| item(path).and_then(Item::as_str).map(str::to_owned);
        // An empty name is no name: `variant = ""` asks for the plain layout.
        let name_of = |path: &[&str]| text_of(path).filter(|name| !name.is_empty());
        let switch = |path: &[&str]| item(path).and_then(Item::as_bool);
        let float_of = |path: &[&str]| {
            item(path).and_then(|item| {
                item.as_float()
                    .or_else(|| item.as_integer().map(|i| i as f64))
            })
        };
        let audio_hidden = item(&["audio", "hidden"])
            .and_then(Item::as_array)
            .map(|array| {
                array
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let audio_nicks = item(&["audio", "nicks"])
            .and_then(Item::as_table)
            .map(|table| {
                table
                    .iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.to_owned(), s.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            theme: text_of(&["theme"])
                .as_deref()
                .and_then(ThemeName::from_name),
            accent: text_of(&["accent"]).filter(|accent| is_color(accent)),
            terminal: name_of(&["terminal"]),
            xwayland: switch(&["xwayland"]),
            mode: text_of(&["mode"]).as_deref().and_then(ShellMode::named),
            outputs: PerScreen::from_roles(|role| name_of(&["outputs", role_name(role)])),
            keyboard_layout: name_of(&["keyboard", "layout"]),
            keyboard_variant: name_of(&["keyboard", "variant"]),
            sticky_edges_ms: item(&["game", "sticky_edges_ms"])
                .and_then(Item::as_integer)
                .and_then(|delay| u64::try_from(delay).ok()),
            direct_scanout: switch(&["game", "direct_scanout"]),
            vrr: switch(&["game", "vrr"]),
            idle_screen_off_secs: item(&["idle", "screen_off_secs"])
                .and_then(Item::as_integer)
                .and_then(|secs| u64::try_from(secs).ok()),
            idle_wake_on_motion: switch(&["idle", "wake_on_motion"]),
            animations: switch(&["animations", "enabled"]),
            docks: PerScreen::from_roles(|role| {
                let said = text_of(&["dock", "screens", role_name(role)])?;
                DockPlace::named(&said)
            }),
            layouts: PerScreen::from_roles(|role| {
                let said = text_of(&["layout", role_name(role)])?;
                LayoutKind::named(&said)
            }),
            scales: PerScreen::from_roles(|role| {
                float_of(&["scale", role_name(role)]).map(Scale::new)
            }),
            dock_icon_size: item(&["dock", "icon_size"])
                .and_then(Item::as_integer)
                .and_then(|size| u32::try_from(size).ok()),
            mouse_accel_speed: float_of(&["mouse", "accel_speed"]),
            mouse_accel_profile: text_of(&["mouse", "accel_profile"])
                .as_deref()
                .and_then(MouseAccelProfile::named),
            mouse_natural_scroll: switch(&["mouse", "natural_scroll"]),
            mouse_left_handed: switch(&["mouse", "left_handed"]),
            touchpad_tap: switch(&["touchpad", "tap"]),
            touchpad_tap_drag: switch(&["touchpad", "tap_drag"]),
            touchpad_disable_while_typing: switch(&["touchpad", "disable_while_typing"]),
            touchpad_natural_scroll: switch(&["touchpad", "natural_scroll"]),
            touchpad_accel_speed: float_of(&["touchpad", "accel_speed"]),
            touchpad_click: text_of(&["touchpad", "click_method"])
                .as_deref()
                .and_then(TouchpadClick::named),
            wallpaper_path: name_of(&["wallpaper", "path"]),
            wallpapers: PerScreen::from_roles(|role| name_of(&["wallpaper", role_name(role)])),
            wallpaper_mode: text_of(&["wallpaper", "mode"])
                .as_deref()
                .and_then(WallpaperMode::named),
            wallpaper_definition: text_of(&["wallpaper", "definition"])
                .as_deref()
                .and_then(WallpaperDefinition::named),
            audio_hidden,
            audio_nicks,
            tasks_token: name_of(&["spatial", "tasks_token"]),
            foundry_token: name_of(&["spatial", "foundry_token"]),
        }
    }

    pub fn theme(&self) -> ThemeName {
        self.theme.unwrap_or_default()
    }

    pub fn xwayland(&self) -> bool {
        self.xwayland.unwrap_or(true)
    }

    pub fn shell_mode(&self) -> ShellMode {
        self.mode.unwrap_or_default()
    }

    pub fn sticky_edges_ms(&self) -> u64 {
        self.sticky_edges_ms
            .unwrap_or(Self::DEFAULT_STICKY_EDGES_MS)
    }

    pub fn direct_scanout(&self) -> bool {
        self.direct_scanout.unwrap_or(true)
    }

    pub fn vrr(&self) -> bool {
        self.vrr.unwrap_or(true)
    }

    pub fn idle_screen_off_secs(&self) -> u64 {
        self.idle_screen_off_secs
            .unwrap_or(Self::DEFAULT_IDLE_SCREEN_OFF_SECS)
    }

    pub fn idle_wake_on_motion(&self) -> bool {
        self.idle_wake_on_motion.unwrap_or(true)
    }

    pub fn animations(&self) -> bool {
        self.animations.unwrap_or(true)
    }

    pub fn dock(&self, role: OutputRole) -> DockPlace {
        self.docks.get(role).unwrap_or(DockPlace::usual(role))
    }

    /// The dock each screen has when these screens are `present` (see
    /// [`docks_for_mode`]).
    pub fn docks_on(&self, present: &[OutputRole]) -> PerScreen<DockPlace> {
        docks_for_mode(&self.docks, present, self.mode.unwrap_or_default())
    }

    pub fn layout(&self, role: OutputRole) -> LayoutKind {
        self.layouts
            .get(role)
            .unwrap_or(LayoutKind::default_for(role))
    }

    pub fn scale(&self, role: OutputRole) -> Scale {
        self.scales.get(role).unwrap_or_default()
    }

    pub fn dock_icon_size(&self) -> u32 {
        self.dock_icon_size.unwrap_or(Self::DEFAULT_DOCK_ICON_SIZE)
    }

    pub fn wallpaper(&self, role: OutputRole) -> Option<&str> {
        self.wallpapers
            .get(role)
            .as_deref()
            .or(self.wallpaper_path.as_deref())
    }

    pub fn wallpaper_mode(&self) -> WallpaperMode {
        self.wallpaper_mode.unwrap_or_default()
    }

    pub fn wallpaper_definition(&self) -> WallpaperDefinition {
        self.wallpaper_definition.unwrap_or_default()
    }

    pub fn mouse_accel_speed(&self) -> f64 {
        self.mouse_accel_speed.unwrap_or(0.0)
    }

    pub fn mouse_accel_profile(&self) -> MouseAccelProfile {
        self.mouse_accel_profile
            .unwrap_or(MouseAccelProfile::Adaptive)
    }

    pub fn mouse_natural_scroll(&self) -> bool {
        self.mouse_natural_scroll.unwrap_or(false)
    }

    pub fn mouse_left_handed(&self) -> bool {
        self.mouse_left_handed.unwrap_or(false)
    }

    /// A tap is a click, unless the file says otherwise.
    pub fn touchpad_tap(&self) -> bool {
        self.touchpad_tap.unwrap_or(true)
    }

    pub fn touchpad_tap_drag(&self) -> bool {
        self.touchpad_tap_drag.unwrap_or(true)
    }

    pub fn touchpad_disable_while_typing(&self) -> bool {
        self.touchpad_disable_while_typing.unwrap_or(true)
    }

    /// The content follows the fingers, as on a phone, unless the file says
    /// otherwise.
    pub fn touchpad_natural_scroll(&self) -> bool {
        self.touchpad_natural_scroll.unwrap_or(true)
    }

    pub fn touchpad_accel_speed(&self) -> f64 {
        self.touchpad_accel_speed.unwrap_or(0.0)
    }

    pub fn touchpad_click(&self) -> TouchpadClick {
        self.touchpad_click.unwrap_or(TouchpadClick::Fingers)
    }

    pub fn is_audio_sink_visible(&self, name: &str) -> bool {
        !self.audio_hidden.iter().any(|h| h == name)
    }

    pub fn audio_sink_nick<'a>(&'a self, name: &str) -> Option<&'a str> {
        self.audio_nicks.get(name).map(String::as_str)
    }

    pub fn audio_sink_display_name<'a>(&'a self, name: &str, fallback: &'a str) -> &'a str {
        self.audio_sink_nick(name).unwrap_or(fallback)
    }
}

/// Whether a text is a color as the file writes them: `#rrggbb`.
pub(crate) fn is_color(text: &str) -> bool {
    let digits = text.strip_prefix('#').unwrap_or_default();
    digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
}

/// Something the user changed on the settings screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Theme(ThemeName),
    /// `None` goes back to the accent of the theme.
    Accent(Option<String>),
    /// `None` goes back to the first terminal found.
    Terminal(Option<String>),
    Xwayland(bool),
    ShellMode(ShellMode),
    /// The connector of each screen.
    Outputs(PerScreen<Option<String>>),
    /// `None` goes back to the layout of the system.
    Keyboard {
        layout: Option<String>,
        variant: Option<String>,
    },
    /// In milliseconds; 0 turns sticky edges off.
    StickyEdges(u64),
    DirectScanout(bool),
    Vrr(bool),
    /// In seconds; 0 disables automatic DPMS screen-off.
    IdleScreenOff(u64),
    /// Whether pointer motion wakes screens from DPMS off.
    IdleWakeOnMotion(bool),
    Animations(bool),
    Dock(OutputRole, DockPlace),
    Layout(OutputRole, LayoutKind),
    Scale(OutputRole, Scale),
    DockIconSize(u32),
    MouseAccelSpeed(f64),
    MouseAccelProfile(MouseAccelProfile),
    MouseNaturalScroll(bool),
    MouseLeftHanded(bool),
    TouchpadTap(bool),
    TouchpadTapDrag(bool),
    TouchpadDisableWhileTyping(bool),
    TouchpadNaturalScroll(bool),
    TouchpadAccelSpeed(f64),
    TouchpadClick(TouchpadClick),
    WallpaperPath(Option<String>),
    Wallpaper(OutputRole, Option<String>),
    WallpaperMode(WallpaperMode),
    /// `Auto` removes the line.
    WallpaperDefinition(WallpaperDefinition),
    AudioNick {
        device: String,
        nick: Option<String>,
    },
    AudioVisibility {
        device: String,
        visible: bool,
    },
    TasksToken(Option<String>),
    FoundryToken(Option<String>),
}

/// The file with a change made. `None` when the file is not valid TOML: it
/// is then left alone.
pub fn apply(text: &str, change: &Change) -> Option<String> {
    let text_or_nothing = |text: &str, path: &[&str], value: &Option<String>| match value {
        Some(value) => with_value(text, path, Value::from(value.as_str())),
        None => without(text, path),
    };
    match change {
        Change::Theme(theme) => with_value(text, &["theme"], theme.as_str().into()),
        Change::Accent(accent) => {
            let accent = accent.clone().filter(|accent| is_color(accent));
            text_or_nothing(
                text,
                &["accent"],
                &accent.map(|accent| accent.to_lowercase()),
            )
        }
        Change::Terminal(terminal) => text_or_nothing(text, &["terminal"], terminal),
        Change::Xwayland(on) => with_value(text, &["xwayland"], (*on).into()),
        Change::ShellMode(mode) => with_value(text, &["mode"], mode.name().into()),
        Change::Outputs(outputs) => {
            let mut text = text.to_owned();
            for role in PerScreen::<()>::ROLES {
                let path = ["outputs", role_name(role)];
                text = text_or_nothing(&text, &path, outputs.get(role))?;
            }
            Some(text)
        }
        Change::Keyboard { layout, variant } => {
            let text = text_or_nothing(text, &["keyboard", "layout"], layout)?;
            // A variant belongs to its layout: none without one.
            let variant = variant.clone().filter(|_| layout.is_some());
            text_or_nothing(&text, &["keyboard", "variant"], &variant)
        }
        Change::StickyEdges(delay) => {
            let delay = i64::try_from(*delay).unwrap_or(i64::MAX);
            with_value(text, &["game", "sticky_edges_ms"], delay.into())
        }
        Change::DirectScanout(on) => with_value(text, &["game", "direct_scanout"], (*on).into()),
        Change::Vrr(on) => with_value(text, &["game", "vrr"], (*on).into()),
        Change::IdleScreenOff(secs) => {
            let secs = i64::try_from(*secs).unwrap_or(i64::MAX);
            with_value(text, &["idle", "screen_off_secs"], secs.into())
        }
        Change::IdleWakeOnMotion(on) => with_value(text, &["idle", "wake_on_motion"], (*on).into()),
        Change::Animations(on) => with_value(text, &["animations", "enabled"], (*on).into()),
        Change::Dock(role, place) => {
            let path = ["dock", "screens", role_name(*role)];
            with_value(text, &path, place.name().into())
        }
        Change::Layout(role, kind) => {
            let path = ["layout", role_name(*role)];
            with_value(text, &path, kind.name().into())
        }
        Change::Scale(role, scale) => {
            let path = ["scale", role_name(*role)];
            with_value(text, &path, scale.get().into())
        }
        Change::DockIconSize(size) => {
            let path = ["dock", "icon_size"];
            with_value(text, &path, i64::from(*size).into())
        }
        Change::MouseAccelSpeed(speed) => {
            let speed = (speed * 100.0).round() / 100.0;
            with_value(text, &["mouse", "accel_speed"], speed.into())
        }
        Change::MouseAccelProfile(profile) => {
            with_value(text, &["mouse", "accel_profile"], profile.name().into())
        }
        Change::MouseNaturalScroll(on) => {
            with_value(text, &["mouse", "natural_scroll"], (*on).into())
        }
        Change::MouseLeftHanded(on) => with_value(text, &["mouse", "left_handed"], (*on).into()),
        Change::TouchpadTap(on) => with_value(text, &["touchpad", "tap"], (*on).into()),
        Change::TouchpadTapDrag(on) => with_value(text, &["touchpad", "tap_drag"], (*on).into()),
        Change::TouchpadDisableWhileTyping(on) => {
            with_value(text, &["touchpad", "disable_while_typing"], (*on).into())
        }
        Change::TouchpadNaturalScroll(on) => {
            with_value(text, &["touchpad", "natural_scroll"], (*on).into())
        }
        Change::TouchpadAccelSpeed(speed) => {
            let speed = (speed * 100.0).round() / 100.0;
            with_value(text, &["touchpad", "accel_speed"], speed.into())
        }
        Change::TouchpadClick(click) => {
            with_value(text, &["touchpad", "click_method"], click.name().into())
        }
        Change::WallpaperPath(path) => text_or_nothing(text, &["wallpaper", "path"], path),
        Change::Wallpaper(role, path) => {
            let path_key = ["wallpaper", role_name(*role)];
            text_or_nothing(text, &path_key, path)
        }
        Change::WallpaperMode(mode) => with_value(text, &["wallpaper", "mode"], mode.name().into()),
        Change::WallpaperDefinition(WallpaperDefinition::Auto) => {
            without(text, &["wallpaper", "definition"])
        }
        Change::WallpaperDefinition(definition) => {
            with_value(text, &["wallpaper", "definition"], definition.name().into())
        }
        Change::AudioNick { device, nick } => {
            let nick = nick.as_deref().map(str::trim).filter(|n| !n.is_empty());
            match nick {
                Some(nick) => with_value(text, &["audio", "nicks", device], Value::from(nick)),
                None => without(text, &["audio", "nicks", device]),
            }
        }
        Change::AudioVisibility { device, visible } => {
            let current = Settings::parse(text).audio_hidden;
            let mut updated: Vec<String> = current.into_iter().filter(|d| d != device).collect();
            if !*visible {
                updated.push(device.clone());
            }
            if updated.is_empty() {
                without(text, &["audio", "hidden"])
            } else {
                let array: toml_edit::Array = updated.iter().map(String::as_str).collect();
                with_value(text, &["audio", "hidden"], Value::Array(array))
            }
        }
        Change::TasksToken(token) | Change::FoundryToken(token) => {
            let key = match change {
                Change::TasksToken(_) => "tasks_token",
                Change::FoundryToken(_) => "foundry_token",
                _ => unreachable!(),
            };
            let token = token
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned);
            text_or_nothing(text, &["spatial", key], &token)
        }
    }
}

/// The connectors of the screens once `connector` is given to `role`. The
/// screen that had it takes the one `role` had: two screens never share a
/// connector.
pub fn assign(
    outputs: &PerScreen<Option<String>>,
    role: OutputRole,
    connector: &str,
) -> PerScreen<Option<String>> {
    let mut assigned = outputs.clone();
    let previous = assigned.get_mut(role).replace(connector.to_owned());
    for other in PerScreen::<()>::ROLES {
        if other != role && assigned.get(other).as_deref() == Some(connector) {
            *assigned.get_mut(other) = previous.clone();
        }
    }
    assigned
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file installed for the user.
    const SAMPLE: &str = include_str!("../../../config/config.toml");

    fn screens(left: &str, center: &str, right: &str) -> PerScreen<Option<String>> {
        let name = |name: &str| (!name.is_empty()).then(|| name.to_owned());
        PerScreen {
            left: name(left),
            center: name(center),
            right: name(right),
        }
    }

    #[test]
    fn an_empty_file_leaves_everything_to_its_default() {
        let settings = Settings::parse("");

        assert_eq!(settings, Settings::default());
        assert_eq!(settings.theme(), ThemeName::Light);
        assert!(settings.xwayland() && settings.direct_scanout() && settings.vrr());
        assert!(settings.animations());
        assert_eq!(settings.sticky_edges_ms(), 300);
        assert_eq!(settings.dock(OutputRole::Left), DockPlace::Vertical);
        assert_eq!(settings.dock(OutputRole::Center), DockPlace::Off);
        assert_eq!(settings.dock(OutputRole::Right), DockPlace::Off);
        assert_eq!(settings.mouse_accel_speed(), 0.0);
        assert_eq!(settings.mouse_accel_profile(), MouseAccelProfile::Adaptive);
        assert!(!settings.mouse_natural_scroll() && !settings.mouse_left_handed());
    }

    #[test]
    fn every_setting_is_read() {
        let settings = Settings::parse(
            r##"
            theme = "dark"
            accent = "#FF8800"
            terminal = "foot"
            xwayland = false

            [outputs]
            left = "HDMI-A-1"
            center = "DP-2"

            [keyboard]
            layout = "fr"
            variant = "bepo"

            [game]
            sticky_edges_ms = 0
            direct_scanout = false
            vrr = false

            [dock.screens]
            left = "off"
            center = "vertical-right"
            right = "horizontal"

            [mouse]
            accel_speed = 0.2
            accel_profile = "flat"
            natural_scroll = true
            left_handed = true
            "##,
        );

        assert_eq!(settings.theme, Some(ThemeName::Dark));
        assert_eq!(settings.accent.as_deref(), Some("#FF8800"));
        assert_eq!(settings.terminal.as_deref(), Some("foot"));
        assert!(!settings.xwayland());
        assert_eq!(settings.outputs, screens("HDMI-A-1", "DP-2", ""));
        assert_eq!(settings.keyboard_layout.as_deref(), Some("fr"));
        assert_eq!(settings.keyboard_variant.as_deref(), Some("bepo"));
        assert_eq!(settings.sticky_edges_ms(), 0);
        assert!(!settings.direct_scanout() && !settings.vrr());
        assert_eq!(settings.dock(OutputRole::Left), DockPlace::Off);
        assert_eq!(settings.dock(OutputRole::Center), DockPlace::VerticalRight);
        assert_eq!(settings.dock(OutputRole::Right), DockPlace::Horizontal);
        assert_eq!(settings.mouse_accel_speed, Some(0.2));
        assert_eq!(settings.mouse_accel_profile, Some(MouseAccelProfile::Flat));
        assert!(settings.mouse_natural_scroll() && settings.mouse_left_handed());
    }

    #[test]
    fn what_means_nothing_is_not_set() {
        let settings = Settings::parse(
            "theme = 3\naccent = \"blue\"\nxwayland = \"no\"\n[game]\nsticky_edges_ms = -5\n\
             [keyboard]\nvariant = \"\"\n[dock.screens]\nleft = \"diagonal\"\n\
             [mouse]\naccel_profile = \"diagonal\"\n",
        );

        assert_eq!(settings, Settings::default());
        assert_eq!(Settings::parse("theme = \n[dock"), Settings::default());
    }

    #[test]
    fn the_sample_file_names_the_screens_and_nothing_else() {
        let settings = Settings::parse(SAMPLE);

        let expected = Settings {
            outputs: screens("HDMI-A-1", "DP-2", "DP-1"),
            ..Settings::default()
        };
        assert_eq!(settings, expected);
    }

    #[test]
    fn every_change_is_read_back_from_the_sample_file() {
        let changes = [
            Change::Theme(ThemeName::Dark),
            Change::Accent(Some("#ff8800".into())),
            Change::Terminal(Some("foot".into())),
            Change::Xwayland(false),
            Change::ShellMode(ShellMode::Spatial),
            Change::Outputs(screens("DP-1", "DP-2", "HDMI-A-1")),
            Change::Keyboard {
                layout: Some("fr".into()),
                variant: Some("bepo".into()),
            },
            Change::StickyEdges(450),
            Change::DirectScanout(false),
            Change::Vrr(false),
            Change::Animations(false),
            Change::Dock(OutputRole::Left, DockPlace::Off),
            Change::Dock(OutputRole::Center, DockPlace::VerticalRight),
            Change::Dock(OutputRole::Right, DockPlace::Horizontal),
            Change::Layout(OutputRole::Right, LayoutKind::MainSide),
            Change::Scale(OutputRole::Center, Scale::new(2.0)),
            Change::MouseAccelSpeed(0.5),
            Change::MouseAccelProfile(MouseAccelProfile::Flat),
            Change::MouseNaturalScroll(true),
            Change::MouseLeftHanded(true),
            Change::TouchpadTap(false),
            Change::TouchpadNaturalScroll(false),
            Change::TouchpadAccelSpeed(0.25),
            Change::TouchpadClick(TouchpadClick::Areas),
            Change::WallpaperPath(Some("/home/user/wallpaper.png".into())),
            Change::WallpaperMode(WallpaperMode::Fit),
            Change::WallpaperDefinition(WallpaperDefinition::Uhd),
            Change::AudioNick {
                device: "alsa_output.headphones".into(),
                nick: Some("Mon Casque".into()),
            },
            Change::AudioVisibility {
                device: "alsa_output.hdmi".into(),
                visible: false,
            },
            Change::IdleScreenOff(900),
            Change::IdleWakeOnMotion(false),
        ];

        let mut text = SAMPLE.to_owned();
        for change in &changes {
            text = apply(&text, change).unwrap();
        }

        let expected = Settings {
            theme: Some(ThemeName::Dark),
            accent: Some("#ff8800".into()),
            terminal: Some("foot".into()),
            xwayland: Some(false),
            mode: Some(ShellMode::Spatial),
            outputs: screens("DP-1", "DP-2", "HDMI-A-1"),
            keyboard_layout: Some("fr".into()),
            keyboard_variant: Some("bepo".into()),
            sticky_edges_ms: Some(450),
            direct_scanout: Some(false),
            vrr: Some(false),
            idle_screen_off_secs: Some(900),
            idle_wake_on_motion: Some(false),
            animations: Some(false),
            docks: PerScreen {
                left: Some(DockPlace::Off),
                center: Some(DockPlace::VerticalRight),
                right: Some(DockPlace::Horizontal),
            },
            layouts: PerScreen {
                right: Some(LayoutKind::MainSide),
                ..PerScreen::default()
            },
            scales: PerScreen {
                center: Some(Scale::new(2.0)),
                ..PerScreen::default()
            },
            dock_icon_size: None,
            mouse_accel_speed: Some(0.5),
            mouse_accel_profile: Some(MouseAccelProfile::Flat),
            mouse_natural_scroll: Some(true),
            mouse_left_handed: Some(true),
            touchpad_tap: Some(false),
            touchpad_tap_drag: None,
            touchpad_disable_while_typing: None,
            touchpad_natural_scroll: Some(false),
            touchpad_accel_speed: Some(0.25),
            touchpad_click: Some(TouchpadClick::Areas),
            wallpaper_path: Some("/home/user/wallpaper.png".into()),
            wallpapers: PerScreen::default(),
            wallpaper_mode: Some(WallpaperMode::Fit),
            wallpaper_definition: Some(WallpaperDefinition::Uhd),
            audio_hidden: vec!["alsa_output.hdmi".into()],
            audio_nicks: BTreeMap::from([("alsa_output.headphones".into(), "Mon Casque".into())]),
            tasks_token: None,
            foundry_token: None,
        };
        assert_eq!(Settings::parse(&text), expected);
        // The favorites of the dock, which no change is about, are still there.
        assert!(
            text.contains(
                "favorites = [\"firefox\", \"discord\", \"kitty\", \"code\", \"obsidian\"]"
            )
        );
    }

    #[test]
    fn the_sample_file_keeps_each_setting_under_its_explanation() {
        let text = apply(SAMPLE, &Change::Theme(ThemeName::Dark)).unwrap();
        let text = apply(&text, &Change::Vrr(false)).unwrap();
        let text = apply(
            &text,
            &Change::Dock(OutputRole::Center, DockPlace::Horizontal),
        )
        .unwrap();

        assert!(text.contains("réécrit cette ligne.\ntheme = \"dark\"\n"));
        assert!(text.contains("En cas de scintillement, mettre `false`.\nvrr = false\n"));
        assert!(
            text.contains("# left = \"vertical\"\ncenter = \"horizontal\"\n# right = \"off\"\n")
        );
        assert!(text.starts_with("# Configuration de coquille"));
    }

    #[test]
    fn every_theme_is_written_then_read_back() {
        for theme in ThemeName::ALL {
            let text = apply(SAMPLE, &Change::Theme(theme)).unwrap();
            assert_eq!(Settings::parse(&text).theme, Some(theme), "{theme:?}");
        }
    }

    #[test]
    fn going_back_to_a_default_removes_the_line() {
        let text = "accent = \"#ff8800\"\nterminal = \"foot\"\n\n[keyboard]\nlayout = \"fr\"\nvariant = \"bepo\"\n";

        let text = apply(text, &Change::Accent(None)).unwrap();
        let text = apply(&text, &Change::Terminal(None)).unwrap();
        let keyboard = Change::Keyboard {
            layout: None,
            variant: Some("bepo".into()),
        };
        let text = apply(&text, &keyboard).unwrap();

        assert_eq!(Settings::parse(&text), Settings::default());
    }

    #[test]
    fn an_accent_that_is_not_a_color_is_never_written() {
        let text = apply(
            "accent = \"#ff8800\"\n",
            &Change::Accent(Some("orange".into())),
        );

        assert_eq!(Settings::parse(&text.unwrap()).accent, None);
        let text = apply("", &Change::Accent(Some("#FF8800".into()))).unwrap();
        assert_eq!(text, "accent = \"#ff8800\"\n");
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        assert_eq!(apply("theme = \n[dock", &Change::Vrr(false)), None);
    }

    #[test]
    fn giving_a_screen_the_connector_of_another_swaps_them() {
        let outputs = screens("HDMI-A-1", "DP-2", "DP-1");

        let swapped = assign(&outputs, OutputRole::Left, "DP-1");

        assert_eq!(swapped, screens("DP-1", "DP-2", "HDMI-A-1"));
        assert_eq!(assign(&outputs, OutputRole::Left, "HDMI-A-1"), outputs);
    }

    #[test]
    fn a_connector_nobody_had_is_simply_given() {
        let outputs = screens("", "DP-2", "");

        assert_eq!(
            assign(&outputs, OutputRole::Left, "DP-3"),
            screens("DP-3", "DP-2", "")
        );
        // The screen that had the connector gets nothing in exchange.
        assert_eq!(
            assign(&outputs, OutputRole::Right, "DP-2"),
            screens("", "", "DP-2")
        );
    }

    #[test]
    fn wallpaper_settings_can_be_parsed_and_changed() {
        let text = "[wallpaper]\npath = \"/usr/share/bg.png\"\nleft = \"/usr/share/left.png\"\nmode = \"fit\"\n";
        let settings = Settings::parse(text);
        assert_eq!(
            settings.wallpaper_path.as_deref(),
            Some("/usr/share/bg.png")
        );
        assert_eq!(
            settings.wallpaper(OutputRole::Left),
            Some("/usr/share/left.png")
        );
        assert_eq!(
            settings.wallpaper(OutputRole::Center),
            Some("/usr/share/bg.png")
        );
        assert_eq!(settings.wallpaper_mode(), WallpaperMode::Fit);

        let text = apply(text, &Change::WallpaperMode(WallpaperMode::Fill)).unwrap();
        let text = apply(
            &text,
            &Change::Wallpaper(OutputRole::Right, Some("/usr/share/right.png".into())),
        )
        .unwrap();
        let settings = Settings::parse(&text);
        assert_eq!(settings.wallpaper_mode(), WallpaperMode::Fill);
        assert_eq!(
            settings.wallpaper(OutputRole::Right),
            Some("/usr/share/right.png")
        );

        let text = apply(&text, &Change::Wallpaper(OutputRole::Right, None)).unwrap();
        let settings = Settings::parse(&text);
        assert_eq!(settings.wallpapers.right, None);
    }

    #[test]
    fn the_wallpaper_definition_goes_back_to_automatic_by_removing_its_line() {
        let text = "[wallpaper]\nmode = \"fit\"\n";
        assert_eq!(
            Settings::parse(text).wallpaper_definition(),
            WallpaperDefinition::Auto
        );

        let text = apply(text, &Change::WallpaperDefinition(WallpaperDefinition::Hd)).unwrap();
        assert!(text.contains("definition = \"1080p\""));
        assert_eq!(
            Settings::parse(&text).wallpaper_definition(),
            WallpaperDefinition::Hd
        );

        let text = apply(
            &text,
            &Change::WallpaperDefinition(WallpaperDefinition::Auto),
        )
        .unwrap();
        assert!(!text.contains("definition"));
        assert!(text.contains("mode = \"fit\""));
    }

    #[test]
    fn layouts_are_read_and_written_under_their_explanation() {
        let settings = Settings::parse(SAMPLE);
        assert_eq!(settings.layout(OutputRole::Left), LayoutKind::TwoColumns);
        assert_eq!(settings.layout(OutputRole::Center), LayoutKind::Full);

        let changed = apply(
            SAMPLE,
            &Change::Layout(OutputRole::Center, LayoutKind::ThreeColumns),
        )
        .unwrap();

        let settings = Settings::parse(&changed);
        assert_eq!(
            settings.layout(OutputRole::Center),
            LayoutKind::ThreeColumns
        );
        assert_eq!(settings.layouts.left, None);
        assert!(changed.contains("center = \"three-columns\""));
        // Switched on where the file suggested it, not added again.
        assert_eq!(
            changed.matches("center = ").count(),
            SAMPLE.matches("center = ").count()
        );
        assert_eq!(
            Settings::parse("[layout]\nleft = \"rows\"\n").layouts.left,
            None
        );
    }

    #[test]
    fn scales_are_read_and_written_under_their_explanation() {
        let settings = Settings::parse(SAMPLE);
        assert_eq!(settings.scale(OutputRole::Center), Scale::ONE);

        let changed = apply(SAMPLE, &Change::Scale(OutputRole::Center, Scale::new(1.75))).unwrap();

        let settings = Settings::parse(&changed);
        assert_eq!(settings.scale(OutputRole::Center).get(), 1.75);
        assert_eq!(settings.scales.left, None);
        assert!(changed.contains("[scale]\n# left = 1.0\ncenter = 1.75\n"));
        assert_eq!(
            Settings::parse("[scale]\nleft = 2\n")
                .scale(OutputRole::Left)
                .get(),
            2.0
        );
        assert_eq!(
            Settings::parse("[scale]\nleft = 9.0\n")
                .scale(OutputRole::Left)
                .get(),
            3.0
        );
    }

    #[test]
    fn a_lone_screen_always_has_a_dock_unless_turned_off() {
        let nothing = PerScreen::default();
        let center = [OutputRole::Center];

        // The usual dock is on the left screen, which a laptop does not have.
        assert_eq!(docks_for(&nothing, &center).center, DockPlace::Vertical);
        // One the user chose stays as chosen.
        let horizontal = PerScreen {
            center: Some(DockPlace::Horizontal),
            ..PerScreen::default()
        };
        assert_eq!(
            docks_for(&horizontal, &center).center,
            DockPlace::Horizontal
        );
        // Turned off on purpose: off.
        let off = PerScreen {
            center: Some(DockPlace::Off),
            ..PerScreen::default()
        };
        assert_eq!(docks_for(&off, &center).center, DockPlace::Off);
    }

    #[test]
    fn three_screens_keep_the_usual_dock_on_the_left() {
        let all = PerScreen::<()>::ROLES;
        let docks = docks_for(&PerScreen::default(), &all);

        assert_eq!(docks.left, DockPlace::Vertical);
        assert_eq!(
            (docks.center, docks.right),
            (DockPlace::Off, DockPlace::Off)
        );
        assert_eq!(docks_for(&PerScreen::default(), &[]), docks);
        // Two screens without the left one: the center gets it.
        let two = docks_for(
            &PerScreen::default(),
            &[OutputRole::Center, OutputRole::Right],
        );
        assert_eq!(
            (two.center, two.right),
            (DockPlace::Vertical, DockPlace::Off)
        );
        // The left one turned off on purpose: no dock anywhere.
        let off = PerScreen {
            left: Some(DockPlace::Off),
            ..PerScreen::default()
        };
        let none = docks_for(&off, &all);
        assert_eq!(none, PerScreen::from_roles(|_| DockPlace::Off));
    }

    #[test]
    fn dock_icon_size_can_be_parsed_and_changed() {
        assert_eq!(Settings::parse("").dock_icon_size(), 24);
        assert_eq!(Settings::parse("").dock_icon_size, None);

        let text = "[dock]\nicon_size = 32\n";
        let settings = Settings::parse(text);
        assert_eq!(settings.dock_icon_size, Some(32));
        assert_eq!(settings.dock_icon_size(), 32);

        let changed = apply(text, &Change::DockIconSize(28)).unwrap();
        let settings = Settings::parse(&changed);
        assert_eq!(settings.dock_icon_size, Some(28));
        assert_eq!(settings.dock_icon_size(), 28);
    }

    #[test]
    fn audio_settings_can_be_parsed_and_changed() {
        let text = r#"
        [audio]
        hidden = ["alsa_output.hdmi"]

        [audio.nicks]
        "alsa_output.usb-headset" = "Casque"
        "#;
        let settings = Settings::parse(text);
        assert!(!settings.is_audio_sink_visible("alsa_output.hdmi"));
        assert!(settings.is_audio_sink_visible("alsa_output.usb-headset"));
        assert_eq!(
            settings.audio_sink_nick("alsa_output.usb-headset"),
            Some("Casque")
        );
        assert_eq!(
            settings.audio_sink_display_name("alsa_output.usb-headset", "USB Headset"),
            "Casque"
        );
        assert_eq!(
            settings.audio_sink_display_name("alsa_output.hdmi", "HDMI Screen"),
            "HDMI Screen"
        );

        let text = apply(
            text,
            &Change::AudioNick {
                device: "alsa_output.hdmi".into(),
                nick: Some("Écran TV".into()),
            },
        )
        .unwrap();
        let settings = Settings::parse(&text);
        assert_eq!(
            settings.audio_sink_nick("alsa_output.hdmi"),
            Some("Écran TV")
        );

        let text = apply(
            &text,
            &Change::AudioNick {
                device: "alsa_output.hdmi".into(),
                nick: None,
            },
        )
        .unwrap();
        let settings = Settings::parse(&text);
        assert_eq!(settings.audio_sink_nick("alsa_output.hdmi"), None);

        let text = apply(
            &text,
            &Change::AudioVisibility {
                device: "alsa_output.hdmi".into(),
                visible: true,
            },
        )
        .unwrap();
        let settings = Settings::parse(&text);
        assert!(settings.is_audio_sink_visible("alsa_output.hdmi"));

        let text = apply(
            &text,
            &Change::AudioVisibility {
                device: "alsa_output.speaker".into(),
                visible: false,
            },
        )
        .unwrap();
        let settings = Settings::parse(&text);
        assert!(!settings.is_audio_sink_visible("alsa_output.speaker"));
    }

    #[test]
    fn shell_mode_defaults_to_classic_and_parses_values() {
        let empty = Settings::parse("");
        assert_eq!(empty.mode, None);
        assert_eq!(empty.shell_mode(), ShellMode::Classic);

        let spatial = Settings::parse("mode = \"spatial\"\n");
        assert_eq!(spatial.mode, Some(ShellMode::Spatial));
        assert_eq!(spatial.shell_mode(), ShellMode::Spatial);

        let classic = Settings::parse("mode = \"classic\"\n");
        assert_eq!(classic.mode, Some(ShellMode::Classic));
        assert_eq!(classic.shell_mode(), ShellMode::Classic);

        let unknown = Settings::parse("mode = \"floating\"\n");
        assert_eq!(unknown.mode, None);
        assert_eq!(unknown.shell_mode(), ShellMode::Classic);
    }

    #[test]
    fn shell_mode_apply_writes_before_outputs_and_preserves_comments() {
        let text = "# Header comment\n\n[outputs]\nleft = \"HDMI-A-1\"\n";
        let changed = apply(text, &Change::ShellMode(ShellMode::Spatial)).unwrap();
        let mode_pos = changed.find("mode = \"spatial\"").unwrap();
        let outputs_pos = changed.find("[outputs]").unwrap();
        assert!(mode_pos < outputs_pos);
        assert!(changed.contains("# Header comment"));
        assert_eq!(Settings::parse(&changed).shell_mode(), ShellMode::Spatial);

        let sample_changed = apply(SAMPLE, &Change::ShellMode(ShellMode::Spatial)).unwrap();
        let sample_mode_pos = sample_changed.find("mode = \"spatial\"").unwrap();
        let sample_outputs_pos = sample_changed.find("\n[outputs]").unwrap();
        assert!(sample_mode_pos < sample_outputs_pos);
        assert!(sample_changed.contains("# Mode de bureau"));
        assert_eq!(
            Settings::parse(&sample_changed).shell_mode(),
            ShellMode::Spatial
        );
    }

    #[test]
    fn effective_dock_place_maps_horizontal_in_spatial_mode() {
        assert_eq!(
            effective_dock_place(DockPlace::Horizontal, ShellMode::Spatial),
            DockPlace::Vertical
        );
        assert_eq!(
            effective_dock_place(DockPlace::Vertical, ShellMode::Spatial),
            DockPlace::Vertical
        );
        assert_eq!(
            effective_dock_place(DockPlace::VerticalRight, ShellMode::Spatial),
            DockPlace::VerticalRight
        );
        assert_eq!(
            effective_dock_place(DockPlace::Off, ShellMode::Spatial),
            DockPlace::Off
        );

        for place in DockPlace::ALL {
            assert_eq!(effective_dock_place(place, ShellMode::Classic), place);
        }
    }

    #[test]
    fn spatial_mode_places_a_vertical_sidebar_on_every_screen_by_default() {
        let all = [OutputRole::Left, OutputRole::Center, OutputRole::Right];
        let defaults = docks_for_mode(&PerScreen::default(), &all, ShellMode::Spatial);
        assert_eq!(defaults.left, DockPlace::Vertical);
        assert_eq!(defaults.center, DockPlace::Vertical);
        assert_eq!(defaults.right, DockPlace::Vertical);

        let custom = PerScreen {
            left: Some(DockPlace::Horizontal),
            center: Some(DockPlace::Off),
            right: Some(DockPlace::VerticalRight),
        };
        let resolved = docks_for_mode(&custom, &all, ShellMode::Spatial);
        assert_eq!(resolved.left, DockPlace::Vertical);
        assert_eq!(resolved.center, DockPlace::Off);
        assert_eq!(resolved.right, DockPlace::VerticalRight);
    }

    #[test]
    fn tasks_token_roundtrips_and_clears_when_empty() {
        let parsed = Settings::parse("[spatial]\ntasks_token = \"kama_abc\"\n");
        assert_eq!(parsed.tasks_token.as_deref(), Some("kama_abc"));

        let empty = Settings::parse("[spatial]\ntasks_token = \"\"\n");
        assert_eq!(empty.tasks_token, None);

        let updated = apply(
            "[outputs]\ncenter = \"DP-2\"\n",
            &Change::TasksToken(Some("  kama_123  ".into())),
        )
        .unwrap();
        assert_eq!(
            Settings::parse(&updated).tasks_token.as_deref(),
            Some("kama_123")
        );

        let cleared = apply(&updated, &Change::TasksToken(Some("   ".into()))).unwrap();
        assert_eq!(Settings::parse(&cleared).tasks_token, None);

        let removed = apply(&updated, &Change::TasksToken(None)).unwrap();
        assert_eq!(Settings::parse(&removed).tasks_token, None);
    }

    #[test]
    fn foundry_token_roundtrips_and_clears_when_empty() {
        let parsed = Settings::parse("[spatial]\nfoundry_token = \"kma_abc\"\n");
        assert_eq!(parsed.foundry_token.as_deref(), Some("kma_abc"));

        let empty = Settings::parse("[spatial]\nfoundry_token = \"\"\n");
        assert_eq!(empty.foundry_token, None);

        let updated = apply(
            "[outputs]\ncenter = \"DP-2\"\n",
            &Change::FoundryToken(Some("  kma_123  ".into())),
        )
        .unwrap();
        assert_eq!(
            Settings::parse(&updated).foundry_token.as_deref(),
            Some("kma_123")
        );

        let cleared = apply(&updated, &Change::FoundryToken(Some("   ".into()))).unwrap();
        assert_eq!(Settings::parse(&cleared).foundry_token, None);

        let removed = apply(&updated, &Change::FoundryToken(None)).unwrap();
        assert_eq!(Settings::parse(&removed).foundry_token, None);
    }

    #[test]
    fn idle_settings_default_and_roundtrip() {
        let defaults = Settings::parse("");
        assert_eq!(defaults.idle_screen_off_secs, None);
        assert_eq!(
            defaults.idle_screen_off_secs(),
            Settings::DEFAULT_IDLE_SCREEN_OFF_SECS
        );
        assert!(defaults.idle_wake_on_motion());

        let base = "# [idle]\n# screen_off_secs = 600\n# wake_on_motion = true\n";
        let changed = apply(base, &Change::IdleScreenOff(900)).unwrap();
        let changed = apply(&changed, &Change::IdleWakeOnMotion(false)).unwrap();
        let parsed = Settings::parse(&changed);
        assert_eq!(parsed.idle_screen_off_secs, Some(900));
        assert_eq!(parsed.idle_screen_off_secs(), 900);
        assert_eq!(parsed.idle_wake_on_motion, Some(false));
        assert!(!parsed.idle_wake_on_motion());

        let disabled = apply(&changed, &Change::IdleScreenOff(0)).unwrap();
        assert_eq!(Settings::parse(&disabled).idle_screen_off_secs(), 0);
    }
}
