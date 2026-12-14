//! Left glass sidebar: special locations (Home, Recent, Starred, Trash), XDG
//! user dirs & bookmarks, and mountable/mounted volumes with eject buttons.

use coquille_ui::glyph::{Glyph, glyph};
use coquille_ui::style::{self, Palette};
use iced::widget::{Column, button, column, container, mouse_area, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::{App, DropTarget, Message};
use crate::model::places::{Bookmark, PlaceIcon, Volume};
use crate::model::tab::Location;
use crate::view::{SIDEBAR_WIDTH, pad};

pub fn view<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let title_drag = mouse_area(
        container(
            text("Fichiers")
                .size(15)
                .font(style::bold())
                .color(palette.text),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .on_press(Message::WindowDrag)
    .on_double_click(Message::WindowToggleMaximize);

    let header = row![
        icon_button(
            Glyph::Search,
            app.search_open,
            palette,
            Message::ToggleSearch
        ),
        title_drag,
        icon_button(
            Glyph::Plus,
            false,
            palette,
            Message::OpenTab(app.tabs.active().location.clone()),
        ),
    ]
    .align_y(Alignment::Center);

    let header = container(header)
        .width(Length::Fill)
        .height(48)
        .padding(Padding::from([0.0, 10.0]))
        .align_y(Alignment::Center);

    let current = &app.tabs.active().location;
    let home_loc = Location::Directory(
        app.home
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("/")),
    );

    let mut list: Column<'_, Message> = column![].spacing(2);

    // Section 1: Special places
    list = list.push(place_row(
        app,
        "Dossier personnel",
        PlaceIcon::Home,
        *current == home_loc,
        None,
        palette,
        home_loc,
    ));
    list = list.push(place_row(
        app,
        "Récents",
        PlaceIcon::Recent,
        *current == Location::Recent,
        None,
        palette,
        Location::Recent,
    ));
    let starred_count = app.prefs.starred.len();
    list = list.push(place_row(
        app,
        "Favoris",
        PlaceIcon::Starred,
        *current == Location::Starred,
        (starred_count > 0).then_some(starred_count),
        palette,
        Location::Starred,
    ));
    list = list.push(place_row(
        app,
        "Corbeille",
        PlaceIcon::Trash,
        *current == Location::Trash,
        None,
        palette,
        Location::Trash,
    ));

    // Section 2: XDG dirs & bookmarks
    if !app.sidebar.bookmarks.is_empty() {
        list = list.push(separator(palette));
        for bookmark in &app.sidebar.bookmarks {
            list = list.push(bookmark_row(app, bookmark, current, palette));
        }
    }

    // While dragging a folder, show a dedicated "+ Ajouter aux signets" drop zone.
    if app
        .active_drag()
        .is_some_and(|d| d.paths.iter().any(|p| p.is_dir()))
    {
        let lit = app.is_drop_hovered(&DropTarget::Bookmark);
        let zone_bg = if lit {
            style::alpha(palette.accent, 0.22)
        } else {
            palette.card
        };
        let zone_border = if lit { palette.accent } else { palette.rim };
        let zone = container(
            row![
                glyph(Glyph::Bookmark, 14.0, palette.accent),
                text("Déposer ici pour épingler")
                    .size(12)
                    .font(style::medium())
                    .color(palette.text),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([7.0, 10.0]))
        .style(move |_| style::outlined(zone_bg, zone_border, 8.0));

        list = list.push(
            mouse_area(zone)
                .on_enter(Message::DragEnter(DropTarget::Bookmark))
                .on_exit(Message::DragExit(DropTarget::Bookmark)),
        );
    }

    // Section 3: Volumes (fstab + UDisks2)
    if !app.sidebar.volumes.is_empty() {
        list = list.push(separator(palette));
        for volume in &app.sidebar.volumes {
            list = list.push(volume_row(app, volume, current, palette));
        }
    }

    let scroll = scrollable(container(list).padding(pad(4.0, 10.0, 14.0, 10.0)))
        .width(Length::Fill)
        .height(Length::Fill);

    let body = column![header, scroll];

    container(body)
        .width(SIDEBAR_WIDTH)
        .height(Length::Fill)
        .style(move |_| style::fill(palette.glass, 0.0))
        .into()
}

fn separator<'a>(palette: Palette) -> Element<'a, Message> {
    container(
        container(space().width(Length::Fill).height(1))
            .style(move |_| style::fill(palette.separator, 0.0)),
    )
    .padding(Padding::from([7.0, 6.0]))
    .into()
}

fn icon_button<'a>(
    icon: Glyph,
    active: bool,
    palette: Palette,
    on_press: Message,
) -> Element<'a, Message> {
    let color = if active {
        palette.accent
    } else {
        palette.muted
    };
    let idle = if active {
        style::alpha(palette.accent, 0.18)
    } else {
        Color::TRANSPARENT
    };
    button(
        container(glyph(icon, 15.0, color))
            .width(30)
            .height(30)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .padding(0)
    .on_press(on_press)
    .style(style::tinted(idle, palette.hover, 8.0))
    .into()
}

fn place_row<'a>(
    app: &'a App,
    label: &'a str,
    icon: PlaceIcon,
    active: bool,
    badge: Option<usize>,
    palette: Palette,
    target: Location,
) -> Element<'a, Message> {
    let drop_target = match &target {
        Location::Directory(dir) => Some(DropTarget::Directory(dir.clone())),
        Location::Trash => Some(DropTarget::Trash),
        Location::Recent | Location::Starred => None,
    };
    let drop_lit = drop_target
        .as_ref()
        .is_some_and(|dt| app.is_drop_hovered(dt));

    let (color, font) = if active || drop_lit {
        (palette.text, style::semibold())
    } else {
        (palette.muted, style::medium())
    };
    let mark_color = if active || drop_lit {
        palette.accent
    } else {
        Color::TRANSPARENT
    };
    let mark = container(space().width(3).height(16)).style(move |_| style::fill(mark_color, 2.0));

    let mut content = row![
        mark,
        glyph(place_glyph(icon), 16.0, color),
        text(label)
            .size(13)
            .font(font)
            .color(color)
            .width(Length::Fill),
    ]
    .spacing(9)
    .align_y(Alignment::Center);

    if let Some(count) = badge {
        let pill = container(text(count.to_string()).size(11).color(palette.muted))
            .padding(Padding::from([1.0, 6.0]))
            .style(move |_| style::fill(palette.hover, 99.0));
        content = content.push(pill);
    }

    let (idle, hover) = if drop_lit {
        (
            style::alpha(palette.accent, 0.24),
            style::alpha(palette.accent, 0.24),
        )
    } else if active {
        (palette.card, palette.card)
    } else {
        (Color::TRANSPARENT, palette.hover)
    };

    let middle_target = target.clone();
    let btn = button(content)
        .width(Length::Fill)
        .padding(pad(7.0, 8.0, 7.0, 4.0))
        .on_press(Message::Navigate(target))
        .style(style::tinted(idle, hover, 8.0));

    let wrapped: Element<'_, Message> = if drop_lit {
        container(btn)
            .width(Length::Fill)
            .style(move |_| style::outlined(Color::TRANSPARENT, palette.accent, 8.0))
            .into()
    } else {
        btn.into()
    };

    let mut area = mouse_area(wrapped).on_middle_press(Message::OpenTab(middle_target));
    if let Some(dt) = drop_target {
        area = area
            .on_enter(Message::DragEnter(dt.clone()))
            .on_exit(Message::DragExit(dt));
    }
    area.into()
}

fn bookmark_row<'a>(
    app: &'a App,
    bookmark: &'a Bookmark,
    current: &Location,
    palette: Palette,
) -> Element<'a, Message> {
    let target = Location::Directory(bookmark.path.clone());
    let active = *current == target;
    let base = place_row(
        app,
        &bookmark.label,
        bookmark.icon,
        active,
        None,
        palette,
        target,
    );
    if bookmark.user_bookmark {
        mouse_area(base)
            .on_right_press(Message::RightClickBookmark(bookmark.path.clone()))
            .into()
    } else {
        base
    }
}

fn volume_row<'a>(
    app: &'a App,
    volume: &'a Volume,
    current: &Location,
    palette: Palette,
) -> Element<'a, Message> {
    let active = volume
        .mount_point
        .as_ref()
        .is_some_and(|mp| *current == Location::Directory(mp.clone()));
    let mounting = app.mounting_volume.as_deref() == Some(volume.label.as_str());

    let (color, font) = if active {
        (palette.text, style::semibold())
    } else {
        (palette.muted, style::medium())
    };
    let mark_color = if active {
        palette.accent
    } else {
        Color::TRANSPARENT
    };
    let mark = container(space().width(3).height(16)).style(move |_| style::fill(mark_color, 2.0));

    let main_btn = button(
        row![
            mark,
            glyph(place_glyph(volume.icon), 16.0, color),
            text(&volume.label)
                .size(13)
                .font(font)
                .color(color)
                .width(Length::Fill),
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(pad(7.0, 4.0, 7.0, 4.0))
    .on_press(Message::ClickVolume(volume.clone()))
    .style(style::flat(Color::TRANSPARENT, 8.0));

    let mut line = row![main_btn].align_y(Alignment::Center);

    if mounting {
        line = line.push(
            container(text("…").size(12).color(palette.muted)).padding(Padding::from([0.0, 6.0])),
        );
    } else if volume.mounted {
        let eject = button(
            container(glyph(Glyph::Eject, 12.0, palette.muted))
                .width(24)
                .height(24)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .padding(0)
        .on_press(Message::EjectVolume(volume.clone()))
        .style(style::flat(palette.hover, 6.0));
        line = line.push(eject);
    } else {
        let dot = container(space().width(6).height(6))
            .style(move |_| style::fill(style::alpha(palette.muted, 0.35), 99.0));
        line = line.push(container(dot).padding(Padding::from([0.0, 8.0])));
    }

    let drop_target = volume
        .mounted
        .then(|| volume.mount_point.clone())
        .flatten()
        .map(DropTarget::Directory);
    let drop_lit = drop_target
        .as_ref()
        .is_some_and(|dt| app.is_drop_hovered(dt));

    let bg = if drop_lit {
        style::alpha(palette.accent, 0.24)
    } else if active {
        palette.card
    } else {
        Color::TRANSPARENT
    };
    let border = if drop_lit {
        palette.accent
    } else {
        Color::TRANSPARENT
    };

    let box_el = container(line)
        .width(Length::Fill)
        .style(move |_| style::outlined(bg, border, 8.0));

    if let Some(dt) = drop_target {
        mouse_area(box_el)
            .on_enter(Message::DragEnter(dt.clone()))
            .on_exit(Message::DragExit(dt))
            .into()
    } else {
        box_el.into()
    }
}

pub fn place_glyph(icon: PlaceIcon) -> Glyph {
    match icon {
        PlaceIcon::Home => Glyph::Home,
        PlaceIcon::Recent => Glyph::Clock,
        PlaceIcon::Starred => Glyph::Star,
        PlaceIcon::Trash => Glyph::Trash,
        PlaceIcon::Documents => Glyph::FileText,
        PlaceIcon::Music => Glyph::Music,
        PlaceIcon::Pictures => Glyph::Picture,
        PlaceIcon::Videos => Glyph::Video,
        PlaceIcon::Downloads => Glyph::Download,
        PlaceIcon::Folder => Glyph::Folder,
        PlaceIcon::Server => Glyph::Server,
        PlaceIcon::Drive => Glyph::HardDrive,
        PlaceIcon::Cloud => Glyph::Cloud,
    }
}
