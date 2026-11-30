//! The bar: which applications it shows, in what order, with what marks,
//! and what a click on one of them does.

use coquille_ipc::Window;
use coquille_model::OutputRole;

use super::Identity;

/// One application of the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub identity: Identity,
    /// It is one of the favorites; otherwise it is only there because it
    /// has a window open, on whatever screen.
    pub pinned: bool,
    /// Its windows, the one focused last first.
    pub windows: Vec<Window>,
}

/// What the bar needs to know of the world.
pub struct World<'a> {
    pub favorites: &'a [String],
    pub windows: &'a [Window],
}

/// The applications of the bar: the favorites in the order of the
/// configuration, then the other applications open on any screen, by name.
/// Every bar shows the applications of the three screens.
pub fn entries(world: &World<'_>, identify: &dyn Fn(&str) -> Identity) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for favorite in world.favorites {
        let identity = identify(favorite);
        if entries
            .iter()
            .all(|entry| entry.identity.key != identity.key)
        {
            entries.push(blank(identity, true));
        }
    }
    let pinned = entries.len();
    for window in world.windows {
        let identity = identify(&window.app);
        let known = entries
            .iter_mut()
            .find(|entry| entry.identity.key == identity.key);
        match known {
            Some(entry) => entry.windows.push(window.clone()),
            None => {
                let mut entry = blank(identity, false);
                entry.windows.push(window.clone());
                entries.push(entry);
            }
        }
    }
    entries[pinned..].sort_by_key(|entry| super::launcher::fold(&entry.identity.name));
    entries
}

fn blank(identity: Identity, pinned: bool) -> Entry {
    Entry {
        identity,
        pinned,
        windows: Vec::new(),
    }
}

/// The mark of an application on the bar of a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indicator {
    None,
    /// Its window is the one this screen shows, and the launcher does not
    /// cover it.
    ActiveHere,
    /// Open on this screen, but behind another window or minimized.
    Here,
    /// Open only on other screens (hollow ring).
    Elsewhere,
}

/// What a left click on an application does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    Launch,
    /// Bring an inactive or minimized window on THIS screen to the front.
    Activate(u64),
    /// Teleport a window currently on ANOTHER screen to THIS screen.
    Teleport(u64),
    /// Clicked the window this screen already shows: the launcher opens
    /// over it, or closes.
    ToggleLauncher,
}

/// The mark of an entry on the bar of `here`.
pub fn indicator(entry: &Entry, here: OutputRole, launcher_visible: bool) -> Indicator {
    if entry.windows.is_empty() {
        return Indicator::None;
    }
    let has_here = entry.windows.iter().any(|window| window.screen == here);
    if !has_here {
        return Indicator::Elsewhere;
    }
    let active_here = !launcher_visible
        && entry
            .windows
            .iter()
            .any(|window| window.screen == here && window.active && !window.minimized);
    if active_here {
        Indicator::ActiveHere
    } else {
        Indicator::Here
    }
}

/// What a left click on an entry of the bar of `here` does: start it,
/// show its window here (the next one when that one shows already), bring
/// it from another screen, or open the launcher over it.
pub fn left_click(entry: &Entry, here: OutputRole, launcher_visible: bool) -> Click {
    let Some(latest) = entry.windows.first() else {
        return Click::Launch;
    };
    let latest_visible_here = entry
        .windows
        .iter()
        .find(|window| window.screen == here && !window.minimized);
    if let Some(active) = latest_visible_here.filter(|window| window.active && !launcher_visible) {
        if let Some(other) = entry
            .windows
            .iter()
            .rev()
            .find(|window| window.screen == here && window.id != active.id)
        {
            return Click::Activate(other.id);
        }
        return Click::ToggleLauncher;
    }
    if let Some(local) =
        latest_visible_here.or_else(|| entry.windows.iter().find(|window| window.screen == here))
    {
        return Click::Activate(local.id);
    }
    Click::Teleport(latest.id)
}

/// The screen the launcher opens on when its shortcut is pressed: the one
/// the pointer is on if it has a dock, else the first screen that has one.
/// `docks` gives each screen with a dock, and whether a game holds it: no
/// panel shows there, unless games hold `every_screen` (a laptop): the
/// launcher then opens over the game, there being nowhere else.
pub fn launcher_screen(
    docks: &[(OutputRole, bool)],
    pointer: Option<OutputRole>,
    every_screen: bool,
) -> Option<OutputRole> {
    let free =
        |(screen, anchored): &(OutputRole, bool)| (!anchored || every_screen).then_some(*screen);
    let under_pointer = docks
        .iter()
        .filter(|(screen, _)| Some(*screen) == pointer)
        .find_map(free);
    under_pointer.or_else(|| docks.iter().find_map(free))
}

/// A line of the menu opened by a right click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    /// One of the "open on" tiles, one per screen when there are several.
    OpenOn(OutputRole),
    NewWindow,
    /// One of the actions of its desktop entry (« Nouvelle fenêtre de
    /// navigation privée »): its name, and the command that does it.
    Run {
        name: String,
        command: String,
    },
    Pin,
    Unpin,
    /// Close the window used last.
    Close(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub subtitle: String,
    /// The screen that stands out among the "open on" tiles: where the
    /// application is.
    pub current: Option<OutputRole>,
    pub actions: Vec<MenuAction>,
}

/// The menu of an application, according to its state and to the
/// `screens` plugged in (all three when none is known). A lone screen
/// needs no "open on" tile, nor to be named.
pub fn menu(entry: &Entry, screens: &[OutputRole]) -> Menu {
    let all = [OutputRole::Left, OutputRole::Center, OutputRole::Right];
    let screens: Vec<OutputRole> = all
        .into_iter()
        .filter(|role| screens.is_empty() || screens.contains(role))
        .collect();
    let count = entry.windows.len();
    let latest = entry.windows.first();
    let subtitle = match (count, latest) {
        (_, None) => "Fermée".to_owned(),
        (1, Some(_)) if screens.len() == 1 => "1 fenêtre".to_owned(),
        (1, Some(window)) => format!("1 fenêtre · {}", window.screen.label().to_lowercase()),
        (count, Some(_)) => format!("{count} fenêtres"),
    };
    let tiles = screens.iter().copied().filter(|_| screens.len() > 1);
    let mut actions: Vec<MenuAction> = tiles.map(MenuAction::OpenOn).collect();
    if entry.identity.command.is_some() {
        actions.push(MenuAction::NewWindow);
    }
    actions.extend(desktop_actions(entry));
    actions.push(if entry.pinned {
        MenuAction::Unpin
    } else {
        MenuAction::Pin
    });
    if let Some(window) = latest {
        actions.push(MenuAction::Close(window.id));
    }
    Menu {
        title: entry.identity.name.clone(),
        subtitle,
        current: latest.map(|window| window.screen),
        actions,
    }
}

/// The actions of the desktop entry of an application, as lines of its
/// menu: at most [`DESKTOP_ACTIONS`], and not one that only opens a new
/// window, which the menu already offers.
fn desktop_actions(entry: &Entry) -> impl Iterator<Item = MenuAction> + '_ {
    let new_window = |name: &str| {
        let name = crate::model::launcher::fold(name);
        name == "nouvelle fenetre" || name == "new window"
    };
    let offered = entry.identity.command.is_some();
    entry
        .identity
        .actions
        .iter()
        .filter(move |action| !(offered && new_window(&action.name)))
        .take(DESKTOP_ACTIONS)
        .map(|action| MenuAction::Run {
            name: action.name.clone(),
            command: action.command.clone(),
        })
}

/// The most actions of a desktop entry a menu shows (Steam lists a dozen).
pub const DESKTOP_ACTIONS: usize = 5;

/// Moves a favorite to another position, the others closing ranks.
pub fn reorder(favorites: &mut Vec<String>, from: usize, to: usize) {
    if from < favorites.len() && to < favorites.len() && from != to {
        let moved = favorites.remove(from);
        favorites.insert(to, moved);
    }
}

/// Adds an application to the favorites, at the end, unless it is there.
pub fn pin(favorites: &mut Vec<String>, entry: &Entry) {
    if !is_favorite(favorites, entry) {
        favorites.push(entry.identity.key.clone());
    }
}

/// Removes an application from the favorites, under whatever name the
/// configuration had it.
pub fn unpin(favorites: &mut Vec<String>, entry: &Entry, identify: &dyn Fn(&str) -> Identity) {
    favorites.retain(|favorite| identify(favorite).key != entry.identity.key);
}

fn is_favorite(favorites: &[String], entry: &Entry) -> bool {
    let names = &entry.identity.names;
    let named = |favorite: &String| names.iter().any(|name| name.eq_ignore_ascii_case(favorite));
    favorites
        .iter()
        .any(|favorite| *favorite == entry.identity.key || named(favorite))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: OutputRole = OutputRole::Left;

    fn identity(name: &str) -> Identity {
        // "Code" and "code" are the same application, as with a catalog.
        let key = name.to_lowercase();
        Identity {
            name: key.clone(),
            icon: None,
            cover: None,
            command: Some(key.clone()),
            names: vec![key.clone()],
            game: key.starts_with("steam_app_"),
            actions: Vec::new(),
            key,
        }
    }

    fn window(id: u64, app: &str, screen: OutputRole) -> Window {
        Window {
            id,
            app: app.into(),
            title: String::new(),
            screen,
            active: false,
            minimized: false,
        }
    }

    fn bar(favorites: &[&str], windows: &[Window]) -> Vec<Entry> {
        let favorites: Vec<String> = favorites.iter().map(|name| (*name).to_owned()).collect();
        let world = World {
            favorites: &favorites,
            windows,
        };
        entries(&world, &identity)
    }

    fn keys(entries: &[Entry]) -> Vec<&str> {
        entries
            .iter()
            .map(|entry| entry.identity.key.as_str())
            .collect()
    }

    #[test]
    fn favorites_come_first_in_the_order_of_the_configuration() {
        let entries = bar(&["firefox", "discord", "kitty"], &[]);

        assert_eq!(keys(&entries), ["firefox", "discord", "kitty"]);
        assert!(entries.iter().all(|entry| entry.pinned));
    }

    #[test]
    fn a_favorite_written_twice_shows_once() {
        let entries = bar(&["firefox", "Firefox"], &[]);

        assert_eq!(keys(&entries), ["firefox"]);
    }

    #[test]
    fn the_other_applications_open_on_any_screen_follow_by_name() {
        let windows = [
            window(1, "obsidian", HERE),
            window(2, "gimp", OutputRole::Center),
            window(3, "mpv", OutputRole::Right),
        ];

        let entries = bar(&["firefox"], &windows);

        assert_eq!(keys(&entries), ["firefox", "gimp", "mpv", "obsidian"]);
        assert!(entries[1..].iter().all(|entry| !entry.pinned));
    }

    #[test]
    fn windows_and_favorites_meet_whatever_the_case_of_their_names() {
        let entries = bar(&["code"], &[window(1, "Code", HERE)]);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].windows.len(), 1);
    }

    #[test]
    fn the_menu_of_a_closed_favorite_offers_to_open_and_unpin() {
        let entries = bar(&["kitty"], &[]);

        let menu = menu(&entries[0], &[]);

        assert_eq!(menu.subtitle, "Fermée");
        assert_eq!(
            menu.actions,
            [
                MenuAction::OpenOn(OutputRole::Left),
                MenuAction::OpenOn(OutputRole::Center),
                MenuAction::OpenOn(OutputRole::Right),
                MenuAction::NewWindow,
                MenuAction::Unpin,
            ]
        );
        assert_eq!(menu.current, None);
    }

    #[test]
    fn on_a_lone_screen_the_menu_neither_offers_nor_names_screens() {
        let entries = bar(&["kitty"], &[window(4, "kitty", OutputRole::Center)]);

        let menu = menu(&entries[0], &[OutputRole::Center]);

        assert_eq!(menu.subtitle, "1 fenêtre");
        assert!(
            !menu
                .actions
                .iter()
                .any(|action| matches!(action, MenuAction::OpenOn(_)))
        );
    }

    #[test]
    fn the_menu_of_an_open_application_can_close_its_last_window() {
        let windows = [
            window(4, "kitty", HERE),
            window(2, "kitty", OutputRole::Right),
        ];

        let entries = bar(&["kitty"], &windows);
        let menu = menu(&entries[0], &[]);

        assert_eq!(menu.subtitle, "2 fenêtres");
        assert_eq!(menu.actions.last(), Some(&MenuAction::Close(4)));
        assert_eq!(menu.current, Some(HERE));
    }

    #[test]
    fn the_menu_says_where_the_only_window_is() {
        let entries = bar(&["kitty"], &[window(4, "kitty", HERE)]);

        assert_eq!(menu(&entries[0], &[]).subtitle, "1 fenêtre · écran gauche");
    }

    #[test]
    fn the_menu_of_an_application_that_is_not_a_favorite_offers_to_pin_it() {
        let entries = bar(&[], &[window(1, "obsidian", HERE)]);

        let menu = menu(&entries[0], &[]);

        assert!(menu.actions.contains(&MenuAction::Pin));
        assert!(!menu.actions.contains(&MenuAction::Unpin));
    }

    #[test]
    fn the_actions_of_the_desktop_entry_follow_the_new_window() {
        use coquille_apps::AppAction;
        let action = |name: &str, command: &str| AppAction {
            name: name.into(),
            command: command.into(),
        };
        let mut entries = bar(&["firefox"], &[]);
        entries[0].identity.actions = vec![
            action("Nouvelle fenêtre", "firefox --new-window"),
            action("Nouvelle fenêtre privée", "firefox --private-window"),
        ];

        let actions = menu(&entries[0], &[OutputRole::Center]).actions;

        // The new window is already there; the private one comes after it.
        assert_eq!(
            actions[..2],
            [
                MenuAction::NewWindow,
                MenuAction::Run {
                    name: "Nouvelle fenêtre privée".into(),
                    command: "firefox --private-window".into(),
                },
            ]
        );
    }

    #[test]
    fn a_menu_shows_a_few_actions_of_the_desktop_entry_at_most() {
        use coquille_apps::AppAction;
        let mut entries = bar(&["steam"], &[]);
        entries[0].identity.actions = (0..12)
            .map(|index| AppAction {
                name: format!("Page {index}"),
                command: format!("steam steam://open/{index}"),
            })
            .collect();

        let actions = menu(&entries[0], &[OutputRole::Center]).actions;
        let run = |action: &&MenuAction| matches!(action, MenuAction::Run { .. });

        assert_eq!(actions.iter().filter(run).count(), DESKTOP_ACTIONS);
    }

    #[test]
    fn the_launcher_opens_on_the_screen_of_the_pointer_when_it_has_a_dock() {
        let docks = [(OutputRole::Left, false), (OutputRole::Right, false)];

        assert_eq!(
            launcher_screen(&docks, Some(OutputRole::Right), false),
            Some(OutputRole::Right)
        );
    }

    #[test]
    fn the_launcher_falls_back_on_the_first_dock() {
        let docks = [(OutputRole::Left, false), (OutputRole::Right, false)];

        assert_eq!(
            launcher_screen(&docks, Some(OutputRole::Center), false),
            Some(OutputRole::Left)
        );
        assert_eq!(launcher_screen(&docks, None, false), Some(OutputRole::Left));
    }

    #[test]
    fn the_launcher_never_opens_on_a_screen_held_by_a_game() {
        let docks = [(OutputRole::Left, true), (OutputRole::Right, false)];

        assert_eq!(
            launcher_screen(&docks, Some(OutputRole::Left), false),
            Some(OutputRole::Right)
        );
        assert_eq!(
            launcher_screen(&[(OutputRole::Left, true)], None, false),
            None
        );
        assert_eq!(launcher_screen(&[], Some(OutputRole::Left), false), None);
    }

    #[test]
    fn on_a_lone_screen_held_by_a_game_the_launcher_opens_over_it() {
        let docks = [(OutputRole::Center, true)];

        assert_eq!(
            launcher_screen(&docks, Some(OutputRole::Center), true),
            Some(OutputRole::Center)
        );
    }

    #[test]
    fn a_favorite_can_be_moved_up_or_down() {
        let mut favorites: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();

        reorder(&mut favorites, 3, 1);
        assert_eq!(favorites, ["a", "d", "b", "c"]);

        reorder(&mut favorites, 0, 2);
        assert_eq!(favorites, ["d", "b", "a", "c"]);
    }

    #[test]
    fn moving_a_favorite_nowhere_changes_nothing() {
        let mut favorites: Vec<String> = ["a", "b"].map(String::from).to_vec();

        reorder(&mut favorites, 1, 1);
        reorder(&mut favorites, 5, 0);
        reorder(&mut favorites, 0, 5);

        assert_eq!(favorites, ["a", "b"]);
    }

    #[test]
    fn pinning_adds_at_the_end_once() {
        let entries = bar(&[], &[window(1, "obsidian", HERE)]);
        let mut favorites = vec!["firefox".to_owned()];

        pin(&mut favorites, &entries[0]);
        pin(&mut favorites, &entries[0]);

        assert_eq!(favorites, ["firefox", "obsidian"]);
    }

    #[test]
    fn unpinning_removes_the_name_the_configuration_had() {
        let entries = bar(&["Firefox", "kitty"], &[]);
        let mut favorites = vec!["Firefox".to_owned(), "kitty".to_owned()];

        unpin(&mut favorites, &entries[0], &identity);

        assert_eq!(favorites, ["kitty"]);
    }

    #[test]
    fn the_mark_distinguishes_none_active_here_and_elsewhere() {
        let closed = bar(&["kitty"], &[]);
        assert_eq!(indicator(&closed[0], HERE, false), Indicator::None);

        let elsewhere = bar(&["kitty"], &[window(1, "kitty", OutputRole::Right)]);
        assert_eq!(indicator(&elsewhere[0], HERE, false), Indicator::Elsewhere);

        let mut active = window(1, "kitty", HERE);
        active.active = true;
        let active_here = bar(&["kitty"], &[active.clone()]);
        assert_eq!(
            indicator(&active_here[0], HERE, false),
            Indicator::ActiveHere
        );
        assert_eq!(indicator(&active_here[0], HERE, true), Indicator::Here);

        let mut minimized = active;
        minimized.minimized = true;
        let min_here = bar(&["kitty"], &[minimized]);
        assert_eq!(indicator(&min_here[0], HERE, false), Indicator::Here);

        let inactive_here = bar(&["kitty"], &[window(2, "kitty", HERE)]);
        assert_eq!(indicator(&inactive_here[0], HERE, false), Indicator::Here);
    }

    #[test]
    fn a_click_launches_activates_cycles_toggles_or_teleports() {
        let closed = bar(&["kitty"], &[]);
        assert_eq!(left_click(&closed[0], HERE, false), Click::Launch);

        let elsewhere = bar(&["kitty"], &[window(10, "kitty", OutputRole::Right)]);
        assert_eq!(left_click(&elsewhere[0], HERE, false), Click::Teleport(10));

        let inactive_here = bar(
            &["kitty"],
            &[
                window(5, "kitty", HERE),
                window(6, "kitty", OutputRole::Right),
            ],
        );
        assert_eq!(
            left_click(&inactive_here[0], HERE, false),
            Click::Activate(5)
        );

        let mut minimized = window(7, "kitty", HERE);
        minimized.minimized = true;
        minimized.active = true;
        let min_entry = bar(&["kitty"], &[minimized]);
        assert_eq!(left_click(&min_entry[0], HERE, false), Click::Activate(7));

        let mut active = window(8, "kitty", HERE);
        active.active = true;
        let single_active = bar(&["kitty"], &[active.clone()]);
        assert_eq!(
            left_click(&single_active[0], HERE, false),
            Click::ToggleLauncher
        );
        assert_eq!(
            left_click(&single_active[0], HERE, true),
            Click::Activate(8)
        );

        let multi_active = bar(
            &["kitty"],
            &[
                active,
                window(9, "kitty", HERE),
                window(11, "kitty", OutputRole::Right),
            ],
        );
        assert_eq!(
            left_click(&multi_active[0], HERE, false),
            Click::Activate(9)
        );
    }
}
