//! Unit tests of the desk placement rules (outputs, windows, games, floating dialogs).
use super::*;
use crate::geometry::{Insets, Point};

const LEFT: OutputId = OutputId(1);
const CENTER: OutputId = OutputId(2);
const RIGHT: OutputId = OutputId(3);

const SIDE_SIZE: Size = Size::new(1920, 1080);
const CENTER_SIZE: Size = Size::new(3440, 1440);

fn outputs() -> Vec<OutputInfo> {
    vec![
        OutputInfo::new(LEFT, OutputRole::Left, SIDE_SIZE),
        OutputInfo::new(CENTER, OutputRole::Center, CENTER_SIZE),
        OutputInfo::new(RIGHT, OutputRole::Right, SIDE_SIZE),
    ]
}

/// Left and right 16:9, center 21:9.
fn desk() -> Desk {
    Desk::new(outputs(), Metrics::default())
}

fn open(desk: &mut Desk, id: u64, app: &str, cursor: OutputId) -> Placement {
    desk.open_window(
        WindowId(id),
        Some(AppKey::new(app)),
        OpenRequest::at(cursor),
    )
    .unwrap()
}

/// Opens a dialog of `parent`, of `size`, with the cursor on `cursor`.
fn open_dialog(desk: &mut Desk, id: u64, parent: u64, size: Size, cursor: OutputId) -> Rect {
    let request = OpenRequest::at(cursor)
        .with_size(size)
        .with_parent(WindowId(parent));
    match desk.open_window(WindowId(id), None, request).unwrap() {
        Placement::Floating { rect, .. } => rect,
        other => panic!("expected a floating dialog, got {other:?}"),
    }
}

fn place(desk: &Desk, id: u64) -> Placement {
    desk.placement(WindowId(id)).unwrap()
}

fn geo(desk: &Desk, id: u64) -> WindowGeometry {
    desk.arrangement()
        .into_iter()
        .find(|geometry| geometry.id == WindowId(id))
        .unwrap()
}

fn floating_output(placement: Placement) -> OutputId {
    match placement {
        Placement::Floating { output, .. } => output,
        other => panic!("expected a floating window, got {other:?}"),
    }
}

fn usable(desk: &Desk, output: OutputId) -> Rect {
    desk.screen(output).unwrap().info().usable()
}

/// A game anchored on the center screen.
fn anchor_game(desk: &mut Desk, id: u64) {
    open(desk, id, "game", CENTER);
    desk.set_anchored(WindowId(id), true).unwrap();
}

// A window covers the screen it opens on.

#[test]
fn a_window_opens_over_the_whole_screen_of_the_cursor() {
    let mut desk = desk();

    let placement = desk
        .open_window(
            WindowId(1),
            Some(AppKey::new("kitty")),
            OpenRequest::at(LEFT).with_size(Size::new(600, 400)),
        )
        .unwrap();

    assert_eq!(placement, Placement::Maximized(LEFT));
    let window = geo(&desk, 1);
    assert_eq!(window.frame, usable(&desk, LEFT));
    assert!(window.maximized);
    assert!(!window.floating);
    assert!(window.visible);
    desk.check_invariants().unwrap();
}

#[test]
fn a_window_has_a_title_bar_above_its_client_area() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);

    let window = geo(&desk, 1);

    assert_eq!(window.titlebar, Some(Rect::new(0, 0, 1920, 38)));
    assert_eq!(window.client, Rect::new(0, 38, 1920, 1042));
}

#[test]
fn the_window_opened_last_on_a_screen_is_the_one_it_shows() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);
    open(&mut desk, 2, "browser", LEFT);

    assert!(geo(&desk, 2).visible);
    assert!(!geo(&desk, 1).visible);
    assert_eq!(desk.shown(LEFT), Some(WindowId(2)));
    assert_eq!(desk.shown(RIGHT), None);
}

#[test]
fn opening_a_window_does_not_move_those_of_other_screens() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);
    let before = geo(&desk, 1);

    open(&mut desk, 2, "browser", RIGHT);

    assert_eq!(geo(&desk, 1).frame, before.frame);
    assert!(geo(&desk, 1).visible);
}

#[test]
fn opening_a_window_focuses_it() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);

    open(&mut desk, 2, "gimp", RIGHT);

    assert_eq!(desk.focused(), Some(WindowId(2)));
}

#[test]
fn opening_the_same_window_twice_is_refused() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);

    let result = desk.open_window(WindowId(1), None, OpenRequest::at(LEFT));

    assert_eq!(result, Err(ModelError::DuplicateWindow(WindowId(1))));
}

#[test]
fn opening_on_an_unknown_output_is_refused() {
    let mut desk = desk();

    let result = desk.open_window(WindowId(1), None, OpenRequest::at(OutputId(99)));

    assert_eq!(result, Err(ModelError::UnknownOutput(OutputId(99))));
    assert_eq!(desk.placement(WindowId(1)), None);
}

// Dialogs float over their window.

#[test]
fn a_dialog_opens_centered_over_its_window() {
    let mut desk = desk();
    open(&mut desk, 1, "nautilus", RIGHT);
    let parent = geo(&desk, 1).frame;

    let dialog = open_dialog(&mut desk, 2, 1, Size::new(400, 300), RIGHT);

    assert_eq!(dialog, Rect::centered(Size::new(400, 300), parent));
    assert!(geo(&desk, 2).floating);
    assert!(!geo(&desk, 2).maximized);
    assert_eq!(place(&desk, 1), Placement::Maximized(RIGHT));
    assert_eq!(desk.focused(), Some(WindowId(2)));
    // Its window still shows under it.
    assert!(geo(&desk, 1).visible);
}

#[test]
fn a_dialog_whose_window_is_elsewhere_opens_centered_on_its_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "nautilus", LEFT);

    let dialog = open_dialog(&mut desk, 2, 1, Size::new(800, 600), RIGHT);

    assert_eq!(dialog, Rect::new(560, 240, 800, 600));
}

#[test]
fn dialogs_of_the_same_window_do_not_hide_each_other() {
    let mut desk = desk();
    open(&mut desk, 1, "nautilus", RIGHT);

    let first = open_dialog(&mut desk, 2, 1, Size::new(400, 300), RIGHT);
    let second = open_dialog(&mut desk, 3, 1, Size::new(400, 300), RIGHT);
    let third = open_dialog(&mut desk, 4, 1, Size::new(400, 300), RIGHT);

    assert_eq!(second, first.translated(Point::new(32, 32)));
    assert_eq!(third, first.translated(Point::new(64, 64)));
}

#[test]
fn a_dialog_opens_centered_again_once_the_place_is_free() {
    let mut desk = desk();
    open(&mut desk, 1, "nautilus", RIGHT);
    let first = open_dialog(&mut desk, 2, 1, Size::new(800, 600), RIGHT);

    desk.close_window(WindowId(2)).unwrap();

    assert_eq!(
        open_dialog(&mut desk, 3, 1, Size::new(800, 600), RIGHT),
        first
    );
}

#[test]
fn a_dialog_that_chose_its_size_still_counts_where_it_is_centered() {
    let mut desk = desk();
    open(&mut desk, 1, "nautilus", RIGHT);
    open_dialog(&mut desk, 2, 1, Size::new(800, 600), RIGHT);
    // Its client chose a smaller size: centered where it opened.
    let rect = Rect::centered(Size::new(700, 500), geo(&desk, 2).frame);
    desk.set_floating_rect(WindowId(2), rect).unwrap();

    let second = open_dialog(&mut desk, 3, 1, Size::new(800, 600), RIGHT);

    let center = |rect: Rect| (rect.x + rect.w / 2, rect.y + rect.h / 2);
    let ((x1, y1), (x2, y2)) = (center(rect), center(second));
    assert_eq!((x2 - x1, y2 - y1), (32, 32));
}

#[test]
fn the_cascade_stops_at_the_edge_of_the_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "nautilus", LEFT);

    let first = open_dialog(&mut desk, 2, 1, Size::new(1900, 1060), LEFT);
    let second = open_dialog(&mut desk, 3, 1, Size::new(1900, 1060), LEFT);

    assert_eq!(second, first);
}

#[test]
fn a_dialog_over_a_dialog_near_the_edge_stays_on_the_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", RIGHT);
    open_dialog(&mut desk, 2, 1, Size::new(300, 200), RIGHT);
    desk.float_window(WindowId(2), RIGHT, Rect::new(8, 8, 300, 200))
        .unwrap();

    let dialog = open_dialog(&mut desk, 3, 2, Size::new(800, 600), RIGHT);

    assert_eq!(dialog, Rect::new(8, 8, 800, 600));
}

#[test]
fn a_dialog_larger_than_the_screen_is_shrunk() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);

    let dialog = open_dialog(&mut desk, 2, 1, Size::new(5000, 5000), LEFT);

    assert_eq!(dialog, Rect::new(8, 8, 1904, 1064));
}

#[test]
fn a_dialog_without_preferred_size_fits_in_the_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    let request = OpenRequest::at(LEFT).with_parent(WindowId(1));

    let Placement::Floating { rect, .. } = desk.open_window(WindowId(2), None, request).unwrap()
    else {
        panic!("expected a floating dialog");
    };

    assert!(!rect.is_empty());
    assert_eq!(rect, rect.clamped_to(Rect::new(8, 8, 1904, 1064)));
}

#[test]
fn a_dialog_whose_window_is_not_known_floats_centered_on_its_screen() {
    let mut desk = desk();
    let request = OpenRequest::at(RIGHT)
        .with_size(Size::new(600, 400))
        .as_dialog();

    let placement = desk.open_window(WindowId(1), None, request).unwrap();

    assert_eq!(
        placement,
        Placement::Floating {
            output: RIGHT,
            rect: Rect::new(660, 340, 600, 400),
        }
    );
}

#[test]
fn floating_windows_come_above_the_one_the_screen_shows() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);

    let order: Vec<_> = desk.arrangement().iter().map(|g| g.id.0).collect();

    assert_eq!(order, [1, 2]);
}

#[test]
fn a_dialog_moves_freely_but_the_window_under_it_does_not() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", CENTER);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), CENTER);

    let moved = Rect::new(100, 100, 400, 300);
    desk.float_window(WindowId(2), CENTER, moved).unwrap();

    assert_eq!(
        place(&desk, 2),
        Placement::Floating {
            output: CENTER,
            rect: moved,
        }
    );
    assert_eq!(
        desk.float_window(WindowId(1), CENTER, moved),
        Err(ModelError::NotFloating(WindowId(1)))
    );
    assert_eq!(place(&desk, 1), Placement::Maximized(CENTER));
}

#[test]
fn focusing_a_floating_window_raises_it() {
    let mut desk = desk();
    open(&mut desk, 1, "blender", LEFT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);
    open_dialog(&mut desk, 3, 1, Size::new(400, 300), LEFT);

    desk.focus(WindowId(2)).unwrap();

    let order: Vec<_> = desk.arrangement().iter().map(|g| g.id.0).collect();
    assert_eq!(order, [1, 3, 2]);
}

// A floating window takes the size its client chooses.

#[test]
fn a_floating_window_follows_its_client_without_taking_the_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);
    open(&mut desk, 3, "notes", RIGHT);
    let rect = Rect::new(300, 200, 640, 480);

    desk.set_floating_rect(WindowId(2), rect).unwrap();

    assert_eq!(place(&desk, 2), Placement::Floating { output: LEFT, rect });
    assert_eq!(desk.focused(), Some(WindowId(3)));
}

#[test]
fn a_floating_window_is_kept_inside_its_screen_when_its_client_resizes() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);

    desk.set_floating_rect(WindowId(2), Rect::new(1500, 900, 4000, 400))
        .unwrap();

    assert_eq!(
        place(&desk, 2),
        Placement::Floating {
            output: LEFT,
            rect: Rect::new(8, 672, 1904, 400),
        }
    );
}

#[test]
fn only_floating_windows_follow_their_client() {
    let mut desk = desk();
    open(&mut desk, 1, "guide", RIGHT);

    assert_eq!(
        desk.set_floating_rect(WindowId(1), Rect::new(0, 0, 100, 100)),
        Err(ModelError::NotFloating(WindowId(1)))
    );
    assert_eq!(
        desk.set_floating_rect(WindowId(7), Rect::new(0, 0, 100, 100)),
        Err(ModelError::UnknownWindow(WindowId(7)))
    );
}

// Changing one's mind while dragging a dialog: it goes back where it was.

#[test]
fn a_dialog_put_down_goes_back_to_where_it_floated() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", RIGHT);
    let rect = open_dialog(&mut desk, 2, 1, Size::new(400, 300), RIGHT);

    let lifted = desk.lift(WindowId(2)).unwrap();
    desk.float_window(WindowId(2), LEFT, Rect::new(100, 100, 800, 600))
        .unwrap();
    desk.put_down(lifted).unwrap();

    assert_eq!(lifted.window(), WindowId(2));
    assert_eq!(
        place(&desk, 2),
        Placement::Floating {
            output: RIGHT,
            rect
        }
    );
}

#[test]
fn a_window_over_its_whole_screen_is_never_lifted() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", RIGHT);

    assert_eq!(desk.lift(WindowId(1)), None);
    assert_eq!(desk.lift(WindowId(9)), None);
}

// Rule 7: never in front of an anchored game.

#[test]
fn with_a_game_anchored_a_window_opens_on_the_last_used_side_screen() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);
    desk.note_output_used(RIGHT);

    assert_eq!(
        open(&mut desk, 2, "gimp", CENTER),
        Placement::Maximized(RIGHT)
    );
}

#[test]
fn the_last_used_side_screen_follows_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "guide", RIGHT);
    open(&mut desk, 2, "discord", LEFT);
    anchor_game(&mut desk, 3);
    desk.focus(WindowId(1)).unwrap();
    desk.focus(WindowId(3)).unwrap();

    assert_eq!(
        open(&mut desk, 4, "gimp", CENTER),
        Placement::Maximized(RIGHT)
    );
}

#[test]
fn with_no_side_screen_used_yet_the_first_one_is_chosen() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);

    assert_eq!(
        open(&mut desk, 2, "gimp", CENTER),
        Placement::Maximized(LEFT)
    );
}

#[test]
fn a_panel_opens_where_the_pointer_is_without_a_game() {
    let desk = desk();

    assert_eq!(desk.opening_screen(CENTER), Ok(CENTER));
    assert_eq!(desk.opening_screen(RIGHT), Ok(RIGHT));
}

#[test]
fn with_a_game_anchored_a_panel_opens_on_the_last_used_side_screen() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);
    desk.note_output_used(RIGHT);

    assert_eq!(desk.opening_screen(CENTER), Ok(RIGHT));
}

#[test]
fn when_games_hold_every_screen_a_panel_opens_over_the_one_of_the_pointer() {
    let only_center = vec![OutputInfo::new(CENTER, OutputRole::Center, CENTER_SIZE)];
    let mut desk = Desk::new(only_center, Metrics::default());
    anchor_game(&mut desk, 1);

    assert_eq!(desk.opening_screen(CENTER), Ok(CENTER));
}

#[test]
fn a_window_opening_while_a_game_is_played_leaves_the_focus_to_the_game() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);

    let placement = open(&mut desk, 2, "chat", CENTER);

    assert_eq!(placement, Placement::Maximized(LEFT));
    assert_eq!(desk.focused(), Some(WindowId(1)));
    assert!(geo(&desk, 1).anchored);
    assert!(geo(&desk, 2).visible);
    assert!(!geo(&desk, 2).focused);
    desk.check_invariants().unwrap();
}

#[test]
fn a_window_opening_during_a_game_shows_over_the_others_of_its_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "notes", LEFT);
    anchor_game(&mut desk, 2);

    open(&mut desk, 3, "discord", CENTER);

    assert!(geo(&desk, 3).visible);
    assert!(!geo(&desk, 1).visible);
    assert_eq!(desk.focused(), Some(WindowId(2)));
}

#[test]
fn the_window_opened_during_a_game_is_next_in_line_for_the_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", RIGHT);
    anchor_game(&mut desk, 2);
    open(&mut desk, 3, "chat", CENTER);

    desk.close_window(WindowId(2)).unwrap();

    assert_eq!(desk.focused(), Some(WindowId(3)));
}

#[test]
fn a_window_opening_while_the_game_is_left_aside_takes_the_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", RIGHT);
    anchor_game(&mut desk, 2);
    desk.focus(WindowId(1)).unwrap();

    open(&mut desk, 3, "chat", RIGHT);

    assert_eq!(desk.focused(), Some(WindowId(3)));
}

#[test]
fn a_window_the_anchored_game_opens_floats_over_it() {
    let mut desk = desk();
    open(&mut desk, 1, "steam_app_123", LEFT);
    desk.set_anchored(WindowId(1), true).unwrap();

    // A web page the gacha opens, with no parent: it stays with the game.
    let page = open(&mut desk, 2, "steam_app_123", CENTER);
    assert_eq!(floating_output(page), CENTER);
    assert!(desk.is_over_game(WindowId(2)));
    assert_eq!(desk.focused(), Some(WindowId(2)));
    assert!(geo(&desk, 2).visible);
    assert!(geo(&desk, 1).anchored);

    // Closing it gives the focus back to the game.
    desk.close_window(WindowId(2)).unwrap();
    assert_eq!(desk.focused(), Some(WindowId(1)));
    desk.check_invariants().unwrap();
}

#[test]
fn another_app_still_goes_to_a_side_screen_while_a_game_is_anchored() {
    let mut desk = desk();
    open(&mut desk, 1, "steam_app_123", LEFT);
    desk.set_anchored(WindowId(1), true).unwrap();

    assert_eq!(
        open(&mut desk, 2, "discord", CENTER),
        Placement::Maximized(LEFT)
    );
    assert!(!desk.is_over_game(WindowId(2)));
}

// Anchored screen (game mode).

#[test]
fn an_anchored_window_covers_the_whole_output_without_decoration() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);

    let game = geo(&desk, 1);

    assert_eq!(game.frame, Rect::from_size(CENTER_SIZE));
    assert_eq!(game.client, game.frame);
    assert_eq!(game.titlebar, None);
    assert!(game.anchored);
    assert!(!game.maximized);
    assert!(game.visible);
}

#[test]
fn anchoring_focuses_the_game() {
    let mut desk = desk();
    open(&mut desk, 1, "game", CENTER);
    open(&mut desk, 2, "discord", LEFT);

    desk.set_anchored(WindowId(1), true).unwrap();

    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn other_windows_of_an_anchored_screen_are_hidden() {
    let mut desk = desk();
    open(&mut desk, 1, "notes", CENTER);
    anchor_game(&mut desk, 2);

    assert!(!geo(&desk, 1).visible);
}

#[test]
fn shell_gestures_are_refused_on_an_anchored_screen() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);
    open(&mut desk, 2, "gimp", LEFT);
    open_dialog(&mut desk, 3, 2, Size::new(400, 300), LEFT);

    assert_eq!(
        desk.float_window(WindowId(3), CENTER, Rect::new(0, 0, 400, 300)),
        Err(ModelError::Anchored(CENTER))
    );
    assert_eq!(
        desk.move_to_screen(WindowId(2), CENTER),
        Err(ModelError::Anchored(CENTER))
    );
    assert_eq!(place(&desk, 2), Placement::Maximized(LEFT));
}

#[test]
fn releasing_the_anchor_puts_the_window_back_over_its_screen() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);

    desk.set_anchored(WindowId(1), false).unwrap();

    let game = geo(&desk, 1);
    assert!(!game.anchored);
    assert_eq!(game.frame, usable(&desk, CENTER));
    assert!(game.titlebar.is_some());
    assert_eq!(desk.screen(CENTER).unwrap().anchored(), None);
}

#[test]
fn closing_the_anchored_window_releases_the_screen() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);

    desk.close_window(WindowId(1)).unwrap();

    assert_eq!(desk.screen(CENTER).unwrap().anchored(), None);
}

#[test]
fn going_fullscreen_on_another_screen_moves_the_window_there() {
    let mut desk = desk();
    open(&mut desk, 1, "video", LEFT);

    desk.set_fullscreen(WindowId(1), Some(CENTER)).unwrap();

    let video = geo(&desk, 1);
    assert_eq!(video.output, CENTER);
    assert!(video.anchored);
    assert_eq!(video.frame, Rect::from_size(CENTER_SIZE));
    assert_eq!(desk.screen(CENTER).unwrap().anchored(), Some(WindowId(1)));
    assert_eq!(desk.screen(LEFT).unwrap().anchored(), None);
    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn going_fullscreen_without_naming_a_screen_anchors_the_window_where_it_is() {
    let mut desk = desk();
    open(&mut desk, 1, "video", LEFT);

    desk.set_fullscreen(WindowId(1), None).unwrap();

    assert_eq!(geo(&desk, 1).frame, Rect::from_size(SIDE_SIZE));
    assert_eq!(place(&desk, 1), Placement::Maximized(LEFT));
}

#[test]
fn a_window_sent_fullscreen_to_another_screen_stays_there_afterwards() {
    let mut desk = desk();
    open(&mut desk, 1, "video", LEFT);

    desk.set_fullscreen(WindowId(1), Some(RIGHT)).unwrap();
    desk.set_anchored(WindowId(1), false).unwrap();

    assert_eq!(place(&desk, 1), Placement::Maximized(RIGHT));
    assert!(geo(&desk, 1).visible);
}

#[test]
fn a_dialog_sent_fullscreen_to_another_screen_floats_there_afterwards() {
    let mut desk = desk();
    open(&mut desk, 1, "player", LEFT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);

    desk.set_fullscreen(WindowId(2), Some(RIGHT)).unwrap();
    desk.set_anchored(WindowId(2), false).unwrap();

    assert_eq!(floating_output(place(&desk, 2)), RIGHT);
    desk.check_invariants().unwrap();
}

#[test]
fn going_fullscreen_on_an_unknown_screen_is_refused() {
    let mut desk = desk();
    open(&mut desk, 1, "video", LEFT);

    assert_eq!(
        desk.set_fullscreen(WindowId(1), Some(OutputId(99))),
        Err(ModelError::UnknownOutput(OutputId(99)))
    );
    assert!(!geo(&desk, 1).anchored);
}

#[test]
fn a_second_fullscreen_window_takes_the_screen_from_the_first() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);
    open(&mut desk, 2, "video", LEFT);

    desk.set_fullscreen(WindowId(2), Some(CENTER)).unwrap();

    assert!(geo(&desk, 2).anchored);
    assert!(!geo(&desk, 1).anchored);
    assert!(!geo(&desk, 1).visible);
}

#[test]
fn the_anchored_window_leaving_for_another_screen_releases_the_first() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);
    open(&mut desk, 2, "notes", CENTER);

    desk.set_fullscreen(WindowId(1), Some(LEFT)).unwrap();

    assert_eq!(desk.screen(CENTER).unwrap().anchored(), None);
    assert_eq!(desk.screen(LEFT).unwrap().anchored(), Some(WindowId(1)));
}

#[test]
fn the_focus_never_goes_to_a_window_hidden_under_a_game() {
    let mut desk = desk();
    open(&mut desk, 1, "notes", CENTER);
    desk.minimize(WindowId(1)).unwrap();
    anchor_game(&mut desk, 2);

    // Restoring a window of the anchored screen cannot show it.
    desk.restore_last();

    assert_eq!(desk.focused(), Some(WindowId(2)));
    assert!(geo(&desk, 2).focused);
    assert!(!geo(&desk, 1).focused);
}

#[test]
fn a_window_hidden_under_a_game_gets_the_focus_back_when_the_game_leaves() {
    let mut desk = desk();
    open(&mut desk, 1, "notes", CENTER);
    anchor_game(&mut desk, 2);
    desk.focus(WindowId(1)).unwrap();
    assert_eq!(desk.focused(), Some(WindowId(2)));

    desk.close_window(WindowId(2)).unwrap();

    assert_eq!(desk.focused(), Some(WindowId(1)));
    assert!(geo(&desk, 1).visible);
}

#[test]
fn a_game_is_in_play_while_it_has_the_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);
    assert_eq!(desk.game_in_play(), None);

    anchor_game(&mut desk, 2);
    assert_eq!(desk.game_in_play(), Some(CENTER));

    desk.focus(WindowId(1)).unwrap();
    assert_eq!(desk.game_in_play(), None);

    desk.focus(WindowId(2)).unwrap();
    assert_eq!(desk.game_in_play(), Some(CENTER));
}

// Mod+Escape: which game goes back into a window.

#[test]
fn the_focused_game_is_the_one_put_back_in_a_window() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);
    open(&mut desk, 2, "video", LEFT);
    desk.set_anchored(WindowId(2), true).unwrap();

    assert_eq!(desk.game_to_release(CENTER), Some(WindowId(2)));
}

#[test]
fn without_a_focused_game_the_one_under_the_pointer_is_put_back_in_a_window() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);
    open(&mut desk, 2, "video", LEFT);
    desk.set_anchored(WindowId(2), true).unwrap();
    open(&mut desk, 3, "discord", RIGHT);
    desk.focus(WindowId(3)).unwrap();

    assert_eq!(desk.game_to_release(CENTER), Some(WindowId(1)));
    assert_eq!(desk.game_to_release(LEFT), Some(WindowId(2)));
}

#[test]
fn from_a_side_screen_the_only_game_is_put_back_in_a_window() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);
    open(&mut desk, 2, "discord", RIGHT);

    assert_eq!(desk.game_to_release(RIGHT), Some(WindowId(1)));
}

#[test]
fn without_any_game_nothing_is_put_back_in_a_window() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", RIGHT);

    assert_eq!(desk.game_to_release(RIGHT), None);
}

// Focus: the bar of the dock chooses the window a screen shows.

#[test]
fn exactly_one_window_is_focused() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);
    open(&mut desk, 2, "product", CENTER);
    open(&mut desk, 3, "gimp", RIGHT);

    desk.focus(WindowId(2)).unwrap();

    let focused: Vec<_> = desk
        .arrangement()
        .into_iter()
        .filter(|geometry| geometry.focused)
        .map(|geometry| geometry.id)
        .collect();
    assert_eq!(focused, [WindowId(2)]);
}

#[test]
fn focusing_a_hidden_window_shows_it_instead_of_the_other() {
    let mut desk = desk();
    open(&mut desk, 1, "guide", RIGHT);
    open(&mut desk, 2, "browser", RIGHT);

    desk.focus(WindowId(1)).unwrap();

    assert!(geo(&desk, 1).visible);
    assert!(!geo(&desk, 2).visible);
    assert_eq!(desk.shown(RIGHT), Some(WindowId(1)));
}

#[test]
fn a_screen_keeps_showing_its_window_while_another_screen_has_the_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "guide", RIGHT);
    open(&mut desk, 2, "browser", RIGHT);
    open(&mut desk, 3, "product", CENTER);
    desk.focus(WindowId(1)).unwrap();

    desk.focus(WindowId(3)).unwrap();

    assert!(geo(&desk, 1).visible);
    assert!(!geo(&desk, 2).visible);
}

#[test]
fn focusing_an_unknown_window_is_refused() {
    let mut desk = desk();

    assert_eq!(
        desk.focus(WindowId(9)),
        Err(ModelError::UnknownWindow(WindowId(9)))
    );
}

#[test]
fn closing_the_shown_window_shows_and_focuses_the_one_before_on_its_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "guide", RIGHT);
    open(&mut desk, 2, "browser", RIGHT);
    open(&mut desk, 3, "product", CENTER);
    desk.focus(WindowId(2)).unwrap();

    desk.close_window(WindowId(2)).unwrap();

    assert!(geo(&desk, 1).visible);
    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn closing_a_screen_s_last_window_focuses_the_one_focused_before() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);
    open(&mut desk, 2, "product", CENTER);
    open(&mut desk, 3, "guide", RIGHT);
    desk.focus(WindowId(1)).unwrap();
    desk.focus(WindowId(3)).unwrap();

    desk.close_window(WindowId(3)).unwrap();

    assert_eq!(desk.focused(), Some(WindowId(1)));
    assert_eq!(desk.shown(RIGHT), None);
}

#[test]
fn closing_a_dialog_gives_the_focus_back_to_its_window() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);

    desk.close_window(WindowId(2)).unwrap();

    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn closing_the_last_window_leaves_nothing_focused() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);

    desk.close_window(WindowId(1)).unwrap();

    assert_eq!(desk.focused(), None);
    assert!(desk.arrangement().is_empty());
    assert_eq!(desk.window(WindowId(1)), None);
}

#[test]
fn closing_an_unfocused_window_keeps_the_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    open(&mut desk, 2, "notes", RIGHT);

    desk.close_window(WindowId(1)).unwrap();

    assert_eq!(desk.focused(), Some(WindowId(2)));
}

#[test]
fn a_title_can_be_set_and_read_back() {
    let mut desk = desk();
    open(&mut desk, 1, "code", LEFT);

    desk.set_title(WindowId(1), "Newsletter.tsx").unwrap();

    let record = desk.window(WindowId(1)).unwrap();
    assert_eq!(record.title, "Newsletter.tsx");
    assert_eq!(record.app, Some(AppKey::new("code")));
}

#[test]
fn windows_are_listed_from_the_one_focused_last() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", LEFT);
    open(&mut desk, 2, "firefox", LEFT);
    open(&mut desk, 3, "discord", RIGHT);
    desk.focus(WindowId(1)).unwrap();

    let recent: Vec<u64> = desk.recent_windows().map(|id| id.0).collect();

    assert_eq!(recent, [1, 3, 2]);
}

// The zone kept for the side bar.

#[test]
fn windows_stay_clear_of_the_reserved_zone() {
    let mut desk = desk();
    let reserved = Insets {
        left: 56,
        ..Insets::ZERO
    };
    desk.set_reserved(LEFT, reserved).unwrap();

    open(&mut desk, 1, "discord", LEFT);

    assert_eq!(geo(&desk, 1).frame, Rect::new(56, 0, 1864, 1080));
}

#[test]
fn reserving_a_zone_moves_windows_out_of_it() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);
    desk.float_window(WindowId(2), LEFT, Rect::new(8, 8, 400, 300))
        .unwrap();

    let reserved = Insets {
        left: 56,
        ..Insets::ZERO
    };
    desk.set_reserved(LEFT, reserved).unwrap();

    assert_eq!(geo(&desk, 1).frame, Rect::new(56, 0, 1864, 1080));
    assert_eq!(geo(&desk, 2).frame, Rect::new(64, 8, 400, 300));

    desk.set_reserved(LEFT, Insets::ZERO).unwrap();
    assert_eq!(geo(&desk, 1).frame, Rect::from_size(SIDE_SIZE));
}

#[test]
fn a_zone_cannot_be_reserved_on_an_unknown_output() {
    let mut desk = desk();

    assert_eq!(
        desk.set_reserved(OutputId(9), Insets::ZERO),
        Err(ModelError::UnknownOutput(OutputId(9)))
    );
}

#[test]
fn resizing_an_output_resizes_its_windows_and_keeps_floating_ones_inside() {
    let mut desk = desk();
    open(&mut desk, 1, "notes", LEFT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);
    desk.float_window(WindowId(2), LEFT, Rect::new(1500, 700, 400, 300))
        .unwrap();

    desk.set_output_size(LEFT, Size::new(1280, 720)).unwrap();

    assert_eq!(geo(&desk, 1).frame, Rect::new(0, 0, 1280, 720));
    assert_eq!(geo(&desk, 2).frame, Rect::new(872, 412, 400, 300));
}

// Asked by the dock: a screen for the next window.

#[test]
fn an_application_asked_on_a_screen_opens_there_once() {
    let mut desk = desk();
    desk.open_next_on(vec![AppKey::new("firefox")], RIGHT)
        .unwrap();

    let first = open(&mut desk, 1, "firefox", LEFT);
    let second = open(&mut desk, 2, "firefox", LEFT);

    assert_eq!(first, Placement::Maximized(RIGHT));
    assert_eq!(second, Placement::Maximized(LEFT));
}

#[test]
fn a_screen_asked_for_an_application_does_not_move_the_others() {
    let mut desk = desk();
    desk.open_next_on(vec![AppKey::new("firefox")], RIGHT)
        .unwrap();

    assert_eq!(
        open(&mut desk, 1, "kitty", LEFT),
        Placement::Maximized(LEFT)
    );
    assert_eq!(
        open(&mut desk, 2, "firefox", LEFT),
        Placement::Maximized(RIGHT)
    );
}

#[test]
fn a_screen_held_by_a_game_cannot_be_asked_for() {
    let mut desk = desk();
    open(&mut desk, 1, "steam_app_7", CENTER);
    desk.set_fullscreen(WindowId(1), None).unwrap();
    desk.note_output_used(RIGHT);
    desk.open_next_on(vec![AppKey::new("firefox")], CENTER)
        .unwrap();

    assert_eq!(
        open(&mut desk, 2, "firefox", LEFT),
        Placement::Maximized(RIGHT)
    );
}

#[test]
fn an_application_asked_for_under_several_names_opens_there_once() {
    let mut desk = desk();
    let names = vec![AppKey::new("code-oss"), AppKey::new("Code")];
    desk.open_next_on(names, RIGHT).unwrap();

    let first = open(&mut desk, 1, "code", LEFT);
    let second = open(&mut desk, 2, "code-oss", LEFT);

    assert_eq!(first, Placement::Maximized(RIGHT));
    assert_eq!(second, Placement::Maximized(LEFT));
}

#[test]
fn asking_again_for_an_application_replaces_the_screen_asked_before() {
    let mut desk = desk();
    desk.open_next_on(vec![AppKey::new("firefox")], RIGHT)
        .unwrap();
    desk.open_next_on(vec![AppKey::new("Firefox")], CENTER)
        .unwrap();

    let first = open(&mut desk, 1, "firefox", LEFT);
    let second = open(&mut desk, 2, "firefox", LEFT);

    assert_eq!(first, Placement::Maximized(CENTER));
    assert_eq!(second, Placement::Maximized(LEFT));
}

#[test]
fn asking_for_an_unknown_screen_is_refused() {
    let mut desk = desk();

    let result = desk.open_next_on(vec![AppKey::new("firefox")], OutputId(9));

    assert_eq!(result, Err(ModelError::UnknownOutput(OutputId(9))));
}

#[test]
fn a_game_opens_at_the_center_wherever_the_pointer_is() {
    let mut desk = desk();

    assert_eq!(
        open(&mut desk, 1, "steam_app_1245620", LEFT),
        Placement::Maximized(CENTER)
    );
}

#[test]
fn ffxiv_stays_at_the_center_when_wine_requests_fullscreen_without_an_output() {
    let mut desk = desk();
    assert_eq!(
        open(&mut desk, 1, "XIVLauncher", RIGHT),
        Placement::Maximized(RIGHT)
    );
    assert_eq!(
        open(&mut desk, 2, "ffxiv_dx11.exe", RIGHT),
        Placement::Maximized(CENTER)
    );
    desk.set_fullscreen(WindowId(2), None).unwrap();
    assert_eq!(desk.game_in_play(), Some(CENTER));
}

#[test]
fn extra_games_match_exact_names_ignoring_case_and_can_be_reloaded() {
    let mut desk = desk();
    desk.set_extra_games(vec![AppKey::new("Example.exe")]);
    assert_eq!(
        open(&mut desk, 1, "example.exe.helper", RIGHT),
        Placement::Maximized(RIGHT)
    );
    assert_eq!(
        open(&mut desk, 2, "example.exe", RIGHT),
        Placement::Maximized(CENTER)
    );
    assert!(desk.move_to_screen(WindowId(2), RIGHT).is_err());
    desk.set_extra_games(vec![]);
    assert_eq!(
        open(&mut desk, 3, "example.exe", RIGHT),
        Placement::Maximized(RIGHT)
    );
}

#[test]
fn a_second_game_opens_beside_the_one_being_played() {
    let mut desk = desk();
    open(&mut desk, 1, "steam_app_7", CENTER);
    desk.set_fullscreen(WindowId(1), None).unwrap();
    desk.note_output_used(LEFT);

    assert_eq!(
        open(&mut desk, 2, "steam_app_8", RIGHT),
        Placement::Maximized(LEFT)
    );
}

// Minimized windows.

#[test]
fn minimizing_the_shown_window_shows_and_focuses_the_one_before_on_its_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "guide", RIGHT);
    open(&mut desk, 2, "notes", RIGHT);
    open(&mut desk, 3, "discord", LEFT);
    desk.focus(WindowId(2)).unwrap();

    desk.minimize(WindowId(2)).unwrap();

    assert!(!geo(&desk, 2).visible);
    assert!(geo(&desk, 2).minimized);
    assert!(geo(&desk, 1).visible);
    assert_eq!(desk.focused(), Some(WindowId(1)));
    assert_eq!(place(&desk, 2), Placement::Maximized(RIGHT));
}

#[test]
fn minimizing_a_screen_s_only_window_focuses_the_one_focused_before() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);
    open(&mut desk, 2, "guide", RIGHT);

    desk.minimize(WindowId(2)).unwrap();

    assert_eq!(desk.shown(RIGHT), None);
    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn minimizing_the_only_window_leaves_nothing_focused() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);

    desk.minimize(WindowId(1)).unwrap();

    assert_eq!(desk.focused(), None);
    assert!(!geo(&desk, 1).visible);
}

#[test]
fn the_window_minimized_last_is_restored_first() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", LEFT);
    open(&mut desk, 2, "guide", RIGHT);
    open(&mut desk, 3, "product", CENTER);
    desk.minimize(WindowId(1)).unwrap();
    desk.minimize(WindowId(2)).unwrap();

    assert_eq!(desk.restore_last(), Some(WindowId(2)));

    assert!(geo(&desk, 2).visible);
    assert!(!geo(&desk, 2).minimized);
    assert_eq!(desk.focused(), Some(WindowId(2)));
    assert_eq!(desk.restore_last(), Some(WindowId(1)));
    assert_eq!(desk.restore_last(), None);
}

#[test]
fn closing_a_minimized_window_forgets_it() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    open(&mut desk, 2, "notes", RIGHT);
    desk.minimize(WindowId(1)).unwrap();

    desk.close_window(WindowId(1)).unwrap();

    assert_eq!(desk.restore_last(), None);
    assert_eq!(desk.focused(), Some(WindowId(2)));
}

#[test]
fn a_fullscreen_window_cannot_be_minimized_by_the_shell() {
    let mut desk = desk();
    anchor_game(&mut desk, 1);

    assert_eq!(
        desk.minimize(WindowId(1)),
        Err(ModelError::Anchored(CENTER))
    );
    assert_eq!(
        desk.minimize(WindowId(9)),
        Err(ModelError::UnknownWindow(WindowId(9)))
    );
}

// An application asks to come forward (xdg-activation).

#[test]
fn an_activated_window_comes_back_from_minimized_with_the_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", RIGHT);
    open(&mut desk, 2, "claude", LEFT);
    desk.minimize(WindowId(2)).unwrap();

    desk.activate(WindowId(2)).unwrap();

    assert!(geo(&desk, 2).visible);
    assert!(!geo(&desk, 2).minimized);
    assert_eq!(desk.focused(), Some(WindowId(2)));
}

#[test]
fn an_activated_window_is_shown_on_its_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "guide", RIGHT);
    open(&mut desk, 2, "notes", RIGHT);

    desk.activate(WindowId(1)).unwrap();

    assert_eq!(desk.shown(RIGHT), Some(WindowId(1)));
    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn an_activated_window_shows_but_the_game_being_played_keeps_the_focus() {
    let mut desk = desk();
    open(&mut desk, 1, "discord", RIGHT);
    desk.minimize(WindowId(1)).unwrap();
    anchor_game(&mut desk, 2);

    desk.activate(WindowId(1)).unwrap();

    assert!(geo(&desk, 1).visible);
    assert_eq!(desk.focused(), Some(WindowId(2)));
    // Next in line: it has the focus once the game is gone.
    desk.close_window(WindowId(2)).unwrap();
    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn activating_an_unknown_window_is_refused() {
    let mut desk = desk();

    assert!(desk.activate(WindowId(9)).is_err());
}

// Windows that draw their own title bar.

#[test]
fn a_window_with_its_own_title_bar_gets_none_from_the_shell() {
    let mut desk = desk();
    open(&mut desk, 1, "nautilus", LEFT);

    desk.set_own_titlebar(WindowId(1), true).unwrap();

    let window = geo(&desk, 1);
    assert_eq!(window.titlebar, None);
    assert_eq!(window.client, window.frame);
    assert_eq!(window.frame, Rect::from_size(SIDE_SIZE));
}

#[test]
fn a_floating_window_with_its_own_title_bar_is_all_client() {
    let mut desk = desk();
    open(&mut desk, 1, "steam", RIGHT);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), RIGHT);
    desk.set_own_titlebar(WindowId(2), true).unwrap();

    desk.float_window(WindowId(2), RIGHT, Rect::new(100, 100, 800, 600))
        .unwrap();

    let window = geo(&desk, 2);
    assert_eq!(window.titlebar, None);
    assert_eq!(window.client, Rect::new(100, 100, 800, 600));
}

#[test]
fn giving_the_bar_back_to_the_shell_restores_it() {
    let mut desk = desk();
    open(&mut desk, 1, "nautilus", LEFT);
    desk.set_own_titlebar(WindowId(1), true).unwrap();

    desk.set_own_titlebar(WindowId(1), false).unwrap();

    assert!(geo(&desk, 1).titlebar.is_some());
    assert_eq!(
        desk.set_own_titlebar(WindowId(9), true),
        Err(ModelError::UnknownWindow(WindowId(9)))
    );
}

// Teleportation: a window moves to another screen, from the dock or by its
// title bar.

#[test]
fn a_window_moved_to_another_screen_shows_there_and_reveals_the_one_before() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", LEFT);
    open(&mut desk, 2, "firefox", LEFT);

    desk.move_to_screen(WindowId(2), CENTER).unwrap();

    assert_eq!(place(&desk, 2), Placement::Maximized(CENTER));
    assert_eq!(geo(&desk, 2).frame, usable(&desk, CENTER));
    assert_eq!(desk.focused(), Some(WindowId(2)));
    assert!(geo(&desk, 1).visible);
    assert!(geo(&desk, 2).visible);
    desk.check_invariants().unwrap();
}

#[test]
fn moving_a_window_to_its_own_screen_brings_it_back() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", CENTER);
    desk.minimize(WindowId(1)).unwrap();

    desk.move_to_screen(WindowId(1), CENTER).unwrap();

    assert!(!geo(&desk, 1).minimized);
    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn a_screen_left_without_window_shows_none() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", LEFT);

    desk.move_to_screen(WindowId(1), CENTER).unwrap();

    assert!(desk.screen(LEFT).unwrap().windows().is_empty());
    assert_eq!(desk.shown(LEFT), None);
}

#[test]
fn a_dialog_moved_to_another_screen_keeps_floating() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", LEFT);
    let rect = open_dialog(&mut desk, 2, 1, Size::new(400, 300), LEFT);

    desk.move_to_screen(WindowId(2), RIGHT).unwrap();

    assert_eq!(
        place(&desk, 2),
        Placement::Floating {
            output: RIGHT,
            rect
        }
    );
}

#[test]
fn a_window_cannot_be_moved_onto_a_screen_a_game_holds() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", LEFT);
    anchor_game(&mut desk, 2);

    assert_eq!(
        desk.move_to_screen(WindowId(1), CENTER),
        Err(ModelError::Anchored(CENTER))
    );
    assert_eq!(place(&desk, 1), Placement::Maximized(LEFT));
    desk.check_invariants().unwrap();
}

#[test]
fn a_game_is_never_moved_to_another_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "steam_app_123", LEFT);
    assert_eq!(place(&desk, 1), Placement::Maximized(CENTER));

    // Windowed: neither teleported nor offered screens to drop on.
    assert!(desk.screen_drop_zones(WindowId(1)).is_empty());
    assert_eq!(
        desk.move_to_screen(WindowId(1), LEFT),
        Err(ModelError::Game(WindowId(1)))
    );
    // Anchored, whatever its application.
    open(&mut desk, 2, "mpv", RIGHT);
    desk.set_anchored(WindowId(2), true).unwrap();
    assert_eq!(
        desk.move_to_screen(WindowId(2), LEFT),
        Err(ModelError::Game(WindowId(2)))
    );
    assert_eq!(place(&desk, 1), Placement::Maximized(CENTER));
    assert_eq!(place(&desk, 2), Placement::Maximized(RIGHT));
    desk.check_invariants().unwrap();
}

#[test]
fn a_window_dragged_by_its_title_bar_can_drop_on_every_other_free_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", LEFT);
    open(&mut desk, 2, "video", CENTER);

    let zones = desk.screen_drop_zones(WindowId(1));
    assert_eq!(zones.len(), 2);
    assert_eq!(zones[0].output, CENTER);
    assert_eq!(zones[0].rect, usable(&desk, CENTER));
    assert_eq!(zones[1].output, RIGHT);
    assert_eq!(zones[1].rect, usable(&desk, RIGHT));

    // An anchored screen is excluded from drop targets.
    desk.set_anchored(WindowId(2), true).unwrap();
    let zones = desk.screen_drop_zones(WindowId(1));
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].output, RIGHT);

    // An anchored window itself offers no screen drop zones.
    assert!(desk.screen_drop_zones(WindowId(2)).is_empty());
}

#[test]
fn dialogs_and_lone_screens_offer_no_screen_to_drop_on() {
    let mut desk = desk();
    open(&mut desk, 1, "gimp", CENTER);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), CENTER);
    assert!(desk.screen_drop_zones(WindowId(2)).is_empty());

    let single_output = OutputInfo::new(CENTER, OutputRole::Center, Size::new(1920, 1080));
    let mut single = Desk::new(vec![single_output], Metrics::default());
    open(&mut single, 1, "kitty", CENTER);
    assert!(single.screen_drop_zones(WindowId(1)).is_empty());
}

#[test]
fn set_output_roles_reassigns_roles_keeping_windows() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", LEFT);
    open(&mut desk, 2, "firefox", CENTER);
    desk.note_output_used(LEFT);

    desk.set_output_roles(&[
        (LEFT, OutputRole::Center),
        (CENTER, OutputRole::Left),
        (RIGHT, OutputRole::Right),
    ])
    .unwrap();

    assert_eq!(desk.screen(LEFT).unwrap().role(), OutputRole::Center);
    assert_eq!(desk.screen(CENTER).unwrap().role(), OutputRole::Left);
    assert_eq!(place(&desk, 1), Placement::Maximized(LEFT));
    assert_eq!(place(&desk, 2), Placement::Maximized(CENTER));
    assert_eq!(
        desk.set_output_roles(&[(OutputId(9), OutputRole::Left)]),
        Err(ModelError::UnknownOutput(OutputId(9)))
    );
    desk.check_invariants().unwrap();
}

// A laptop: one screen, a game on it.

fn laptop() -> Desk {
    let screen = OutputInfo::new(CENTER, OutputRole::Center, Size::new(1920, 1080));
    Desk::new(vec![screen], Metrics::default())
}

/// A game holds the lone screen, and Discord opens while it is played.
fn playing_with_discord() -> Desk {
    let mut desk = laptop();
    open(&mut desk, 1, "steam_app_1", CENTER);
    desk.set_anchored(WindowId(1), true).unwrap();
    open(&mut desk, 2, "discord", CENTER);
    desk
}

#[test]
fn a_window_opened_during_a_game_on_a_lone_screen_stays_behind_it() {
    let desk = playing_with_discord();

    assert!(!geo(&desk, 2).visible);
    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn a_window_brought_from_the_dock_comes_over_the_game() {
    let mut desk = playing_with_discord();

    desk.bring(WindowId(2)).unwrap();

    assert!(geo(&desk, 2).visible);
    assert_eq!(desk.focused(), Some(WindowId(2)));
    // Still fullscreen, under the window brought over it.
    assert!(geo(&desk, 1).anchored && geo(&desk, 1).visible);
    let order: Vec<WindowId> = desk
        .arrangement()
        .iter()
        .map(|geometry| geometry.id)
        .collect();
    assert_eq!(order, [WindowId(1), WindowId(2)]);
}

#[test]
fn clicking_the_game_puts_it_back_in_front() {
    let mut desk = playing_with_discord();
    desk.bring(WindowId(2)).unwrap();

    desk.focus(WindowId(1)).unwrap();

    assert!(!geo(&desk, 2).visible);
    assert!(!desk.is_over_game(WindowId(2)));
    assert_eq!(desk.focused(), Some(WindowId(1)));
}

#[test]
fn once_the_game_is_over_nothing_is_over_it() {
    let mut desk = playing_with_discord();
    desk.bring(WindowId(2)).unwrap();

    desk.set_anchored(WindowId(1), false).unwrap();

    assert!(!desk.is_over_game(WindowId(2)));
    assert!(geo(&desk, 2).visible);
    // Played again: Discord does not come back over it by itself.
    desk.set_anchored(WindowId(1), true).unwrap();
    assert!(!geo(&desk, 2).visible);
}

#[test]
fn bringing_a_window_no_game_hides_only_focuses_it() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", LEFT);
    open(&mut desk, 2, "discord", LEFT);

    desk.bring(WindowId(1)).unwrap();

    assert_eq!(desk.focused(), Some(WindowId(1)));
    assert!(geo(&desk, 1).visible);
    assert!(!desk.is_over_game(WindowId(1)));
    assert_eq!(
        desk.bring(WindowId(9)),
        Err(ModelError::UnknownWindow(WindowId(9)))
    );
}

// Invariants under arbitrary sequences of operations.

/// Small deterministic generator: enough to explore, and failures reproduce.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % bound
    }
}

#[test]
fn any_sequence_of_operations_keeps_the_desk_consistent() {
    const OUTPUTS: [OutputId; 3] = [LEFT, CENTER, RIGHT];
    const APPS: [&str; 4] = ["discord", "browser", "code", "steam_app_9"];

    for seed in 1..=8 {
        let mut rng = Lcg(seed);
        let mut desk = desk();
        let mut next_id = 0;

        for step in 0..1500 {
            let output = OUTPUTS[rng.next(3) as usize];
            let window = WindowId(rng.next(next_id + 1));
            let index = rng.next(3) as usize;

            // Refusals are part of the contract; only consistency matters here.
            let _outcome: Result<(), ModelError> = match rng.next(17) {
                0 | 1 => {
                    next_id += 1;
                    let app = AppKey::new(APPS[rng.next(4) as usize]);
                    desk.open_window(WindowId(next_id), Some(app), OpenRequest::at(output))
                        .map(drop)
                }
                2 => desk.close_window(window),
                3 => desk.move_to_screen(window, output),
                4 => {
                    let x = rng.next(4000) as i32 - 500;
                    let rect = Rect::new(x, x / 2, 300 + x.abs(), 200 + x.abs() / 2);
                    desk.float_window(window, output, rect)
                }
                5 => match desk.lift(window) {
                    Some(lifted) => {
                        let _ = desk.float_window(window, output, Rect::new(40, 40, 500, 400));
                        desk.put_down(lifted)
                    }
                    None => Ok(()),
                },
                6 => desk.bring(window),
                7 => desk.activate(window),
                8 => desk.focus(window),
                9 => desk.set_anchored(window, rng.next(2) == 0),
                10 => {
                    next_id += 1;
                    let app = AppKey::new(APPS[rng.next(4) as usize]);
                    let request = OpenRequest::at(output).with_parent(window);
                    desk.open_window(WindowId(next_id), Some(app), request)
                        .map(drop)
                }
                11 => {
                    let x = rng.next(3000) as i32 - 400;
                    desk.set_floating_rect(window, Rect::new(x, x / 3, 200 + x.abs(), 150))
                }
                12 => desk.minimize(window),
                13 => {
                    desk.restore_last();
                    Ok(())
                }
                14 => desk.set_fullscreen(window, (index < 2).then_some(output)),
                15 => {
                    if let Some(game) = desk.game_to_release(output) {
                        assert!(desk.set_anchored(game, false).is_ok());
                    }
                    Ok(())
                }
                _ => desk.set_own_titlebar(window, rng.next(2) == 0),
            };

            if let Err(problem) = desk.check_invariants() {
                panic!("seed {seed}, step {step}: {problem}");
            }
        }
    }
}

#[test]
fn a_window_of_the_game_asking_fullscreen_leaves_the_game_anchored() {
    let mut desk = desk();
    open(&mut desk, 1, "steam_app_123", LEFT);
    desk.set_anchored(WindowId(1), true).unwrap();
    open(&mut desk, 2, "steam_app_123", CENTER);

    assert_eq!(
        desk.set_fullscreen(WindowId(2), None),
        Err(ModelError::Anchored(CENTER))
    );
    // Leaving the fullscreen it never had releases nothing.
    desk.set_anchored(WindowId(2), false).unwrap();
    assert_eq!(desk.screen(CENTER).unwrap().anchored(), Some(WindowId(1)));
    assert!(geo(&desk, 1).anchored);
    assert!(geo(&desk, 2).visible);
    desk.check_invariants().unwrap();
}

#[test]
fn a_dialog_of_the_anchored_game_stays_over_it() {
    let mut desk = desk();
    open(&mut desk, 1, "steam_app_123", LEFT);
    desk.set_anchored(WindowId(1), true).unwrap();

    // The news page, a dialog of the game (`WM_TRANSIENT_FOR`).
    let page = desk
        .open_window(
            WindowId(2),
            Some(AppKey::new("steam_app_123")),
            OpenRequest::at(CENTER).with_parent(WindowId(1)),
        )
        .unwrap();
    assert_eq!(floating_output(page), CENTER);
    assert!(desk.is_over_game(WindowId(2)));

    // It may not take the screen, and the game asking fullscreen again, or
    // being clicked, leaves it shown.
    assert!(desk.set_fullscreen(WindowId(2), None).is_err());
    desk.set_fullscreen(WindowId(1), None).unwrap();
    desk.focus(WindowId(1)).unwrap();
    assert!(geo(&desk, 2).visible);
    assert!(geo(&desk, 1).anchored);

    // Left fullscreen and back: the page comes back over the game.
    desk.set_anchored(WindowId(1), false).unwrap();
    desk.set_anchored(WindowId(1), true).unwrap();
    assert!(desk.is_over_game(WindowId(2)));
    desk.check_invariants().unwrap();
}

#[test]
fn set_fullscreen_moving_screens_clears_over_game_on_old_screen() {
    let mut desk = desk();
    open(&mut desk, 1, "steam_app_1", CENTER);
    open(&mut desk, 2, "discord", CENTER);
    desk.set_anchored(WindowId(1), true).unwrap();
    desk.bring(WindowId(2)).unwrap();
    assert!(desk.is_over_game(WindowId(2)));

    desk.set_fullscreen(WindowId(1), Some(LEFT)).unwrap();
    assert!(!desk.is_over_game(WindowId(2)));
    assert_eq!(desk.screen(CENTER).unwrap().anchored(), None);
    assert_eq!(desk.screen(LEFT).unwrap().anchored(), Some(WindowId(1)));
    desk.check_invariants().unwrap();
}

#[test]
fn floating_operations_reject_empty_rectangles() {
    let mut desk = desk();
    open(&mut desk, 1, "kitty", CENTER);
    open_dialog(&mut desk, 2, 1, Size::new(400, 300), CENTER);
    let before = place(&desk, 2);

    assert_eq!(
        desk.float_window(WindowId(2), LEFT, Rect::new(0, 0, 0, 200)),
        Err(ModelError::InvalidSize)
    );
    assert_eq!(
        desk.float_window(WindowId(2), LEFT, Rect::new(0, 0, 200, -10)),
        Err(ModelError::InvalidSize)
    );
    assert_eq!(
        desk.set_floating_rect(WindowId(2), Rect::new(0, 0, 0, 0)),
        Err(ModelError::InvalidSize)
    );
    assert_eq!(place(&desk, 2), before);
    desk.check_invariants().unwrap();
}

#[test]
fn try_new_and_set_output_roles_reject_duplicates_atomically() {
    let dup_id = vec![
        OutputInfo::new(LEFT, OutputRole::Left, Size::new(1920, 1080)),
        OutputInfo::new(LEFT, OutputRole::Center, Size::new(1920, 1080)),
    ];
    assert_eq!(
        Desk::try_new(dup_id, Metrics::default()).unwrap_err(),
        ModelError::DuplicateOutput(LEFT)
    );

    let dup_role = vec![
        OutputInfo::new(LEFT, OutputRole::Left, Size::new(1920, 1080)),
        OutputInfo::new(RIGHT, OutputRole::Left, Size::new(1920, 1080)),
    ];
    assert_eq!(
        Desk::try_new(dup_role, Metrics::default()).unwrap_err(),
        ModelError::DuplicateRole(OutputRole::Left)
    );

    let mut desk = desk();
    assert_eq!(
        desk.set_output_roles(&[(LEFT, OutputRole::Center)]),
        Err(ModelError::DuplicateRole(OutputRole::Center))
    );
    assert_eq!(
        desk.set_output_roles(&[(LEFT, OutputRole::Left), (LEFT, OutputRole::Right)]),
        Err(ModelError::DuplicateOutput(LEFT))
    );
    assert_eq!(desk.screen(LEFT).unwrap().role(), OutputRole::Left);
    assert_eq!(desk.screen(CENTER).unwrap().role(), OutputRole::Center);
    desk.check_invariants().unwrap();
}

#[test]
fn add_and_remove_output_migrate_windows_and_keep_invariants() {
    let mut desk = laptop();
    open(&mut desk, 1, "kitty", CENTER);

    assert_eq!(
        desk.add_output(OutputInfo::new(
            LEFT,
            OutputRole::Center,
            Size::new(1920, 1080)
        )),
        Err(ModelError::DuplicateRole(OutputRole::Center))
    );
    assert_eq!(
        desk.add_output(OutputInfo::new(
            CENTER,
            OutputRole::Left,
            Size::new(1920, 1080)
        )),
        Err(ModelError::DuplicateOutput(CENTER))
    );
    assert_eq!(
        desk.add_output(OutputInfo::new(LEFT, OutputRole::Left, Size::new(0, 1080))),
        Err(ModelError::InvalidSize)
    );

    desk.add_output(OutputInfo::new(
        RIGHT,
        OutputRole::Right,
        Size::new(1920, 1080),
    ))
    .unwrap();
    open(&mut desk, 2, "steam_app_7", CENTER);
    desk.move_to_screen(WindowId(1), RIGHT).unwrap();
    open_dialog(&mut desk, 3, 1, Size::new(400, 300), RIGHT);
    desk.set_fullscreen(WindowId(2), Some(RIGHT)).unwrap();
    desk.bring(WindowId(1)).unwrap();
    assert!(desk.is_over_game(WindowId(1)));
    desk.note_output_used(RIGHT);
    desk.open_next_on(vec![AppKey::new("firefox")], RIGHT)
        .unwrap();

    let fallback = desk.remove_output(RIGHT).unwrap();
    assert_eq!(fallback, Some(CENTER));
    assert!(desk.screen(RIGHT).is_none());
    assert!(!desk.is_over_game(WindowId(1)));
    assert_eq!(place(&desk, 1), Placement::Maximized(CENTER));
    assert_eq!(place(&desk, 2), Placement::Maximized(CENTER));
    assert_eq!(floating_output(place(&desk, 3)), CENTER);
    assert_eq!(desk.screen(CENTER).unwrap().anchored(), None);
    desk.check_invariants().unwrap();
}

#[test]
fn an_interrupted_screen_keeps_its_windows_but_is_not_a_desktop_target() {
    let mut desk = desk();
    open(&mut desk, 1, "game", CENTER);
    desk.set_fullscreen(WindowId(1), None).unwrap();
    open(&mut desk, 2, "editor", LEFT);
    desk.note_output_used(LEFT);
    desk.open_next_on(vec![AppKey::new("files")], LEFT).unwrap();
    desk.set_output_available(LEFT, false).unwrap();

    assert_eq!(desk.focused(), Some(WindowId(1)));
    assert_eq!(desk.opening_screen(CENTER), Ok(RIGHT));
    assert_eq!(
        desk.bring(WindowId(2)),
        Err(ModelError::UnavailableOutput(LEFT))
    );
    assert_eq!(place(&desk, 2), Placement::Maximized(LEFT));
    assert!(!geo(&desk, 2).visible);
    open(&mut desk, 3, "files", CENTER);
    assert_eq!(place(&desk, 3), Placement::Maximized(RIGHT));

    desk.set_output_available(LEFT, true).unwrap();
    assert!(geo(&desk, 2).visible);
    assert_eq!(desk.focused(), Some(WindowId(1)));
    assert_eq!(desk.game_in_play(), Some(CENTER));
    desk.check_invariants().unwrap();
}

#[test]
fn losing_the_last_output_parks_windows_and_releases_the_game() {
    let mut desk = laptop();
    open(&mut desk, 1, "game", CENTER);
    desk.set_fullscreen(WindowId(1), None).unwrap();
    open_dialog(&mut desk, 2, 1, Size::new(700, 500), CENTER);
    desk.set_output_available(CENTER, false).unwrap();
    assert_eq!(desk.focused(), None);
    assert_eq!(desk.game_to_release(CENTER), None);
    assert!(geo(&desk, 1).anchored);
    assert_eq!(desk.remove_output(CENTER), Ok(None));
    assert!(desk.screens().is_empty());
    assert!(!geo(&desk, 1).anchored);

    desk.open_window(WindowId(3), None, OpenRequest::headless())
        .unwrap();
    assert_eq!(desk.focused(), None);
    assert!(desk.arrangement().iter().all(|window| !window.visible));
    desk.check_invariants().unwrap();

    desk.add_output(OutputInfo::new(
        LEFT,
        OutputRole::Center,
        Size::new(500, 300),
    ))
    .unwrap();
    assert_eq!(place(&desk, 1), Placement::Maximized(LEFT));
    assert_eq!(place(&desk, 3), Placement::Maximized(LEFT));
    let Placement::Floating { output, rect } = place(&desk, 2) else {
        panic!("dialog should still float");
    };
    assert_eq!(output, LEFT);
    assert_eq!(
        rect,
        rect.clamped_to(desk.screen(LEFT).unwrap().floating_area(desk.metrics()))
    );
    assert_eq!(desk.focused(), Some(WindowId(3)));
    desk.check_invariants().unwrap();
}

#[test]
fn a_game_keeps_its_anchor_through_a_brief_loss_of_the_only_output() {
    let mut desk = laptop();
    anchor_game(&mut desk, 1);
    desk.set_output_available(CENTER, false).unwrap();
    desk.open_window(WindowId(2), None, OpenRequest::headless())
        .unwrap();
    assert_eq!(desk.focused(), None);
    assert!(!geo(&desk, 1).visible);
    desk.set_output_available(CENTER, true).unwrap();
    assert_eq!(desk.screen(CENTER).unwrap().anchored(), Some(WindowId(1)));
    assert_eq!(desk.game_in_play(), Some(CENTER));
    assert_eq!(place(&desk, 2), Placement::Maximized(CENTER));
    assert!(!geo(&desk, 2).visible);
    desk.check_invariants().unwrap();
}
