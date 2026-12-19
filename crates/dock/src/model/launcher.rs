//! The launcher: always there on a screen without window, over the
//! window of its screen when asked for. How it lays out its cards and its
//! grid of applications, and how the applications are sorted, paged and
//! searched.

use coquille_apps::App;
use coquille_ipc::{Snapshot, Window};
use coquille_model::OutputRole;

pub const MAX_CONTENT_WIDTH: f32 = 1440.0;
pub const MAX_APPS_WIDTH: f32 = 1140.0;
pub const SEARCH_MAX_WIDTH: f32 = 460.0;
/// Fixed height of one application tile in the grid.
pub const APP_TILE_HEIGHT: f32 = 104.0;
/// Vertical gap between application grid rows.
pub const APP_ROW_GAP: f32 = 10.0;

/// Responsive column/row counts and horizontal padding of the launcher.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub two_columns: bool,
    pub game_columns: usize,
    pub calendar_columns: usize,
    pub app_columns: usize,
    pub app_rows: usize,
    pub padding_x: f32,
}

impl Layout {
    pub fn for_size(usable_width: f32, usable_height: f32) -> Self {
        let two_columns = usable_width >= 1080.0;
        let overhead = if two_columns { 668.0 } else { 980.0 };
        let avail = (usable_height - overhead).max(0.0);
        let rows = if avail >= APP_TILE_HEIGHT {
            1 + ((avail - APP_TILE_HEIGHT) / (APP_TILE_HEIGHT + APP_ROW_GAP)).floor() as usize
        } else {
            1
        };
        Self {
            two_columns,
            game_columns: if usable_width >= 720.0 { 3 } else { 1 },
            calendar_columns: if usable_width >= 720.0 { 2 } else { 1 },
            app_columns: if usable_width >= 1120.0 {
                8
            } else if usable_width >= 740.0 {
                6
            } else {
                4
            },
            app_rows: rows.clamp(1, 5),
            padding_x: if usable_width >= 1200.0 { 40.0 } else { 20.0 },
        }
    }

    /// Number of application tiles displayed on a single page.
    pub fn page_size(&self) -> usize {
        self.app_columns.max(1) * self.app_rows.max(1)
    }
}

/// Returns `true` iff `screen` has at least one non-minimized window.
pub fn screen_has_visible_window(windows: &[Window], screen: OutputRole) -> bool {
    windows
        .iter()
        .any(|window| window.screen == screen && !window.minimized)
}

/// Whether `screen` shows the launcher always there: nothing covers it (no window
/// that is not minimized) and no game holds it. Elsewhere its surface is
/// closed, and opened again when the screen empties.
pub fn shows_home(snapshot: &Snapshot, screen: OutputRole) -> bool {
    let held = snapshot
        .screens
        .iter()
        .any(|known| known.role == screen && known.anchored);
    !held && !screen_has_visible_window(&snapshot.windows, screen)
}

/// A text as it is compared: without case nor accents, so that "editeur"
/// finds "Éditeur".
pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for character in text.chars().flat_map(char::to_lowercase) {
        let plain = match character {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a",
            'ç' => "c",
            'è' | 'é' | 'ê' | 'ë' => "e",
            'ì' | 'í' | 'î' | 'ï' => "i",
            'ñ' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => "o",
            'ù' | 'ú' | 'û' | 'ü' => "u",
            'ý' | 'ÿ' => "y",
            'œ' => "oe",
            'æ' => "ae",
            'ß' => "ss",
            other => {
                folded.push(other);
                continue;
            }
        };
        folded.push_str(plain);
    }
    folded
}

/// From A to Z, whatever the case and the accents.
pub fn sort_by_name<T>(items: &mut [T], name: impl Fn(&T) -> &str) {
    items.sort_by(|a, b| {
        let folded = fold(name(a)).cmp(&fold(name(b)));
        folded.then_with(|| name(a).cmp(name(b)))
    });
}

/// How many pages `count` applications take, `size` to a page; an empty
/// launcher still has one.
pub fn page_count(count: usize, size: usize) -> usize {
    count.div_ceil(size.max(1)).max(1)
}

/// How many page buttons the pager shows at most.
pub const PAGE_BUTTONS: usize = 5;

/// The pages that have a button: all of them when they are few, else the
/// ones around `page`, as many on each side when the ends allow.
pub fn page_buttons(page: usize, pages: usize) -> std::ops::Range<usize> {
    if pages <= PAGE_BUTTONS {
        return 0..pages;
    }
    let first = page
        .saturating_sub(PAGE_BUTTONS / 2)
        .min(pages - PAGE_BUTTONS);
    first..first + PAGE_BUTTONS
}

/// The applications of a page, numbered from 0, `size` to a page. A page
/// past the last one is the last one.
pub fn page<T>(items: &[T], page: usize, size: usize) -> &[T] {
    let size = size.max(1);
    let page = page.min(page_count(items.len(), size) - 1);
    let start = page * size;
    &items[start.min(items.len())..(start + size).min(items.len())]
}

/// The page shown after a notch of the wheel, or a swipe.
pub fn turn_page(current: usize, count: usize, size: usize, forward: bool) -> usize {
    let last = page_count(count, size) - 1;
    if forward {
        (current + 1).min(last)
    } else {
        current.min(last).saturating_sub(1)
    }
}

/// How far a notch of the wheel scrolls, in logical pixels.
const WHEEL_NOTCH: f32 = 15.0;

/// What a scroll event says, up when positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scroll {
    /// Whole notches of a wheel.
    Notches(f32),
    /// Logical pixels: a touchpad, a fraction of a notch, or the distance
    /// of notches already told.
    Pixels(f32),
}

/// Turns scroll events into pages, one for each notch.
///
/// `layershellev` does not group the events of a `wl_pointer.frame`: a
/// single notch comes as an empty scroll (its source), then the notch, then
/// the same distance in pixels. Only one of them may turn the page.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Wheel {
    /// The pixels scrolled since the last page turned.
    travel: f32,
    /// The distance of the notch just told is still to come.
    distance_due: bool,
}

impl Wheel {
    /// Whether this event turns the page: forward (`true`) or backward.
    pub fn turn(&mut self, scroll: Scroll) -> Option<bool> {
        match scroll {
            Scroll::Notches(y) if y != 0.0 => {
                self.travel = 0.0;
                self.distance_due = true;
                Some(y < 0.0)
            }
            Scroll::Pixels(y) if y != 0.0 => {
                if std::mem::take(&mut self.distance_due) {
                    return None;
                }
                if self.travel * y < 0.0 {
                    self.travel = 0.0;
                }
                self.travel += y;
                if self.travel.abs() < WHEEL_NOTCH {
                    return None;
                }
                self.travel %= WHEEL_NOTCH;
                Some(y < 0.0)
            }
            _ => None,
        }
    }
}

/// The line under the title of the grid: "47 · de A à Z · page 1 sur 3".
pub fn summary(count: usize, page: usize, size: usize) -> String {
    let pages = page_count(count, size);
    let page = page.min(pages - 1) + 1;
    format!("{count} · de A à Z · page {page} sur {pages}")
}

/// Pre-folds the searchable fields of each application (`name`,
/// `generic_name`, `keywords`, `id`), separated by `'\0'` so queries never
/// match across field boundaries.
pub fn fold_apps(apps: &[App]) -> Vec<String> {
    apps.iter().map(fold_app).collect()
}

fn fold_app(app: &App) -> String {
    let mut joined = fold(&app.name);
    if let Some(generic) = app.generic_name.as_deref() {
        joined.push('\0');
        joined.push_str(&fold(generic));
    }
    for keyword in &app.keywords {
        joined.push('\0');
        joined.push_str(&fold(keyword));
    }
    joined.push('\0');
    joined.push_str(&fold(&app.id));
    joined
}

/// Filters applications using accent-insensitive, case-insensitive matching
/// against `name`, `generic_name`, `keywords`, and `id`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn filter_apps<'a>(apps: &'a [App], query: &str) -> Vec<&'a App> {
    let folded = fold_apps(apps);
    filter_apps_indexed(apps, &folded, query)
}

/// Same as [`filter_apps`], reusing the slice produced by [`fold_apps`] so
/// rendering the launcher does not re-fold every application on each frame.
pub fn filter_apps_indexed<'a>(apps: &'a [App], folded: &[String], query: &str) -> Vec<&'a App> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return apps.iter().collect();
    }
    let needle = fold(trimmed);
    if needle.contains('\0') {
        return Vec::new();
    }
    apps.iter()
        .zip(folded)
        .filter(|(_, haystack)| haystack.contains(&needle))
        .map(|(app, _)| app)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, name: &str, generic: Option<&str>, keywords: &[&str]) -> App {
        App {
            id: id.into(),
            name: name.into(),
            generic_name: generic.map(str::to_owned),
            keywords: keywords.iter().map(|s| (*s).to_owned()).collect(),
            ..App::default()
        }
    }

    fn window(id: u64, screen: OutputRole, minimized: bool) -> Window {
        Window {
            id,
            app: "app".into(),
            title: String::new(),
            screen,
            active: false,
            minimized,
        }
    }

    const PAGE: usize = 18;

    fn names(count: usize) -> Vec<String> {
        (0..count).map(|index| format!("app {index:02}")).collect()
    }

    #[test]
    fn the_pager_shows_the_pages_around_the_current_one() {
        assert_eq!(page_buttons(0, 3), 0..3);
        assert_eq!(page_buttons(0, 18), 0..5);
        assert_eq!(page_buttons(1, 18), 0..5);
        assert_eq!(page_buttons(7, 18), 5..10);
        assert_eq!(page_buttons(17, 18), 13..18);
    }

    #[test]
    fn folding_drops_case_and_accents() {
        assert_eq!(fold("Éditeur de code"), "editeur de code");
        assert_eq!(fold("ÇA Où Œuvre"), "ca ou oeuvre");
        assert_eq!(fold("Straße"), "strasse");
    }

    #[test]
    fn applications_are_sorted_as_a_dictionary_would() {
        let mut apps = vec!["navigateur", "Éditeur", "agenda", "Zoom", "editeur"];

        sort_by_name(&mut apps, |name| name);

        assert_eq!(apps, ["agenda", "editeur", "Éditeur", "navigateur", "Zoom"]);
    }

    #[test]
    fn forty_seven_applications_take_three_pages() {
        let apps = names(47);

        assert_eq!(page_count(apps.len(), PAGE), 3);
        assert_eq!(page(&apps, 0, PAGE).len(), 18);
        assert_eq!(page(&apps, 1, PAGE).first().unwrap(), "app 18");
        assert_eq!(page(&apps, 2, PAGE).len(), 11);
        assert_eq!(page(&apps, 2, PAGE).last().unwrap(), "app 46");
    }

    #[test]
    fn a_full_last_page_does_not_add_an_empty_one() {
        assert_eq!(page_count(36, PAGE), 2);
        assert_eq!(page_count(37, PAGE), 3);
    }

    #[test]
    fn an_empty_launcher_has_one_empty_page() {
        let apps = names(0);

        assert_eq!(page_count(0, PAGE), 1);
        assert!(page(&apps, 0, PAGE).is_empty());
    }

    #[test]
    fn a_page_past_the_end_is_the_last_one() {
        let apps = names(20);

        assert_eq!(page(&apps, 7, PAGE), ["app 18", "app 19"]);
    }

    #[test]
    fn the_wheel_turns_pages_and_stops_at_both_ends() {
        assert_eq!(turn_page(0, 47, PAGE, true), 1);
        assert_eq!(turn_page(2, 47, PAGE, true), 2);
        assert_eq!(turn_page(1, 47, PAGE, false), 0);
        assert_eq!(turn_page(0, 47, PAGE, false), 0);
        assert_eq!(turn_page(9, 47, PAGE, false), 1);
    }

    #[test]
    fn a_notch_told_in_several_events_turns_one_page() {
        let mut wheel = Wheel::default();
        for (y, forward) in [(-1.0, true), (-1.0, true), (1.0, false)] {
            assert_eq!(wheel.turn(Scroll::Pixels(-0.0)), None);
            assert_eq!(wheel.turn(Scroll::Notches(y)), Some(forward));
            assert_eq!(wheel.turn(Scroll::Pixels(y * 15.0)), None);
        }
    }

    #[test]
    fn small_scrolls_add_up_to_a_notch() {
        let mut wheel = Wheel::default();
        let mut turn = |y| wheel.turn(Scroll::Pixels(y));
        assert_eq!(turn(-7.5), None);
        assert_eq!(turn(-7.5), Some(true));
        assert_eq!(turn(-10.0), None);
        // Turning back starts over.
        assert_eq!(turn(10.0), None);
        assert_eq!(turn(5.0), Some(false));
    }

    #[test]
    fn the_summary_counts_applications_and_pages() {
        assert_eq!(summary(47, 0, PAGE), "47 · de A à Z · page 1 sur 3");
        assert_eq!(summary(47, 2, PAGE), "47 · de A à Z · page 3 sur 3");
        assert_eq!(summary(0, 0, PAGE), "0 · de A à Z · page 1 sur 1");
    }

    #[test]
    fn the_home_shows_only_on_empty_screens_without_a_game() {
        let mut snapshot = Snapshot {
            windows: vec![
                window(1, OutputRole::Center, false),
                window(2, OutputRole::Left, true),
            ],
            ..Snapshot::default()
        };
        assert!(shows_home(&snapshot, OutputRole::Left));
        assert!(!shows_home(&snapshot, OutputRole::Center));
        assert!(shows_home(&snapshot, OutputRole::Right));

        // The last window minimized: the home comes back.
        snapshot.windows[0].minimized = true;
        assert!(shows_home(&snapshot, OutputRole::Center));

        // A game holds the right screen.
        snapshot.screens.push(coquille_ipc::Screen {
            name: "DP-1".into(),
            role: OutputRole::Right,
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            anchored: true,
            scale: coquille_model::Scale::ONE,
            pixel_width: 1920,
            pixel_height: 1080,
        });
        assert!(!shows_home(&snapshot, OutputRole::Right));
    }

    #[test]
    fn the_layout_adapts_to_screen_widths() {
        let ultrawide = Layout::for_size(3440.0, 1080.0);
        assert!(ultrawide.two_columns);
        assert_eq!(ultrawide.game_columns, 3);
        assert_eq!(ultrawide.calendar_columns, 2);
        assert_eq!(ultrawide.app_columns, 8);
        assert_eq!(ultrawide.padding_x, 40.0);

        let full_hd = Layout::for_size(1920.0, 1080.0);
        assert_eq!(full_hd, ultrawide);

        let laptop = Layout::for_size(1280.0, 1080.0);
        assert!(laptop.two_columns);
        assert_eq!(laptop.game_columns, 3);
        assert_eq!(laptop.calendar_columns, 2);
        assert_eq!(laptop.app_columns, 8);
        assert_eq!(laptop.padding_x, 40.0);

        let medium = Layout::for_size(960.0, 1080.0);
        assert!(!medium.two_columns);
        assert_eq!(medium.game_columns, 3);
        assert_eq!(medium.calendar_columns, 2);
        assert_eq!(medium.app_columns, 6);
        assert_eq!(medium.padding_x, 20.0);

        let narrow = Layout::for_size(640.0, 1080.0);
        assert!(!narrow.two_columns);
        assert_eq!(narrow.game_columns, 1);
        assert_eq!(narrow.calendar_columns, 1);
        assert_eq!(narrow.app_columns, 4);
        assert_eq!(narrow.padding_x, 20.0);

        assert_eq!(Layout::for_size(1600.0, 900.0).app_rows, 2);
        assert_eq!(Layout::for_size(1920.0, 1080.0).app_rows, 3);
        assert_eq!(Layout::for_size(3440.0, 1440.0).app_rows, 5);
        assert_eq!(Layout::for_size(1280.0, 720.0).app_rows, 1);
    }

    #[test]
    fn screen_has_visible_window_ignores_minimized() {
        let windows = [
            window(1, OutputRole::Left, true),
            window(2, OutputRole::Center, false),
        ];
        assert!(!screen_has_visible_window(&windows, OutputRole::Left));
        assert!(screen_has_visible_window(&windows, OutputRole::Center));
        assert!(!screen_has_visible_window(&windows, OutputRole::Right));
    }

    #[test]
    fn filter_apps_matches_accents_case_keywords_and_id() {
        let apps = [
            app(
                "org.gnome.Nautilus",
                "Fichiers",
                Some("Gestionnaire de fichiers"),
                &["dossier"],
            ),
            app(
                "code-oss",
                "Éditeur de code",
                Some("Développement"),
                &["ide", "rust"],
            ),
            app("firefox", "Firefox", Some("Navigateur web"), &["internet"]),
        ];

        assert_eq!(filter_apps(&apps, "").len(), 3);
        assert_eq!(filter_apps(&apps, "editeur")[0].id, "code-oss");
        assert_eq!(filter_apps(&apps, "RUST")[0].id, "code-oss");
        assert_eq!(filter_apps(&apps, "nautilus")[0].id, "org.gnome.Nautilus");
        assert_eq!(filter_apps(&apps, "navigateur")[0].id, "firefox");
        assert!(filter_apps(&apps, "inconnu").is_empty());
    }
}
