//! Top Nautilus-inspired toolbar (Back/Forward, interactive breadcrumb pill +
//! editable path `Ctrl+L`, Grouping chip, List/Grid toggle, View menu), auto-
//! hidden tab bar, and inline search bar.

use coquille_ui::glyph::{Glyph, glyph};
use coquille_ui::style::{self, Palette};
use iced::widget::{Row, button, container, mouse_area, row, scrollable, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::{App, DropTarget, Message};
use crate::model::entry::ViewMode;
use crate::model::tab::Location;
use crate::view::pad;

pub fn view<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let tab = app.tabs.active();
    let fv = app.current_folder_view();

    let back = nav_btn(
        Glyph::ChevronLeft,
        tab.can_go_back(),
        palette,
        Message::Back,
    );
    let forward = nav_btn(
        Glyph::ChevronRight,
        tab.can_go_forward(),
        palette,
        Message::Forward,
    );

    let path_widget: Element<'_, Message> = if app.editing_path {
        text_input("/chemin/du/dossier", &app.path_input)
            .id(super::PATH_INPUT)
            .on_input(Message::PathInputChanged)
            .on_submit(Message::PathInputSubmit)
            .size(12.5)
            .padding(Padding::from([5.0, 8.0]))
            .width(Length::Fill)
            .into()
    } else {
        let crumbs = tab.location.breadcrumbs(app.home.as_deref());
        let len = crumbs.len();
        let mut crumb_row: Row<'_, Message> = row![].spacing(2).align_y(Alignment::Center);
        for (idx, (label, target)) in crumbs.into_iter().enumerate() {
            if idx > 0 {
                crumb_row = crumb_row.push(text("/").size(12).color(palette.muted));
            }
            let is_last = idx + 1 == len;
            let txt_color = if is_last { palette.text } else { palette.muted };
            let font = if is_last {
                style::semibold()
            } else {
                style::regular()
            };
            let mut inner = row![].spacing(5).align_y(Alignment::Center);
            if idx == 0
                && matches!(&target, Location::Directory(p) if app.home.as_deref() == Some(p.as_path()))
            {
                inner = inner.push(glyph(Glyph::Home, 13.0, txt_color));
            }
            inner = inner.push(text(label).size(12.5).font(font).color(txt_color));

            let mid_target = target.clone();
            let drop_target = target
                .as_dir()
                .map(|d| DropTarget::Directory(d.to_path_buf()));
            let drop_lit = drop_target
                .as_ref()
                .is_some_and(|dt| app.is_drop_hovered(dt));
            let idle_bg = if drop_lit {
                style::alpha(palette.accent, 0.24)
            } else {
                Color::TRANSPARENT
            };
            let btn = button(inner)
                .padding(Padding::from([3.0, 7.0]))
                .on_press(Message::Navigate(target))
                .style(style::tinted(idle_bg, palette.hover, 6.0));
            let mut area = mouse_area(btn).on_middle_press(Message::OpenTab(mid_target));
            if let Some(dt) = drop_target {
                area = area
                    .on_enter(Message::DragEnter(dt.clone()))
                    .on_exit(Message::DragExit(dt));
            }
            crumb_row = crumb_row.push(area);
        }
        scrollable(crumb_row)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(0).scroller_width(0),
            ))
            .width(Length::Fill)
            .into()
    };

    let edit_btn = button(
        container(glyph(Glyph::Edit, 13.0, palette.muted))
            .width(24)
            .height(24)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .padding(0)
    .on_press(Message::TogglePathEdit)
    .style(style::flat(palette.hover, 6.0));

    let pill = container(
        row![path_widget, edit_btn]
            .spacing(4)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .max_width(680)
    .height(32)
    .padding(pad(0.0, 5.0, 0.0, 8.0))
    .align_y(Alignment::Center)
    .style(move |_| style::outlined(palette.card, palette.separator, 9.0));

    let centered_pill = mouse_area(
        container(pill)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .on_press(Message::WindowDrag)
    .on_double_click(Message::WindowToggleMaximize);

    // Grouping quick chip (Windows Explorer / Dolphin highlight)
    let group_chip = button(
        container(
            row![
                glyph(Glyph::Layers, 13.0, palette.muted),
                text("Grouper :").size(12).color(palette.muted),
                text(fv.group_by.short_label())
                    .size(12)
                    .font(style::semibold())
                    .color(palette.accent),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .height(30)
        .padding(Padding::from([0.0, 10.0]))
        .align_y(Alignment::Center),
    )
    .padding(0)
    .on_press(Message::ToggleViewMenu)
    .style(style::tinted(palette.card, palette.hover, 8.0));

    let view_icon = match fv.view {
        ViewMode::List => Glyph::Grid,
        ViewMode::Grid => Glyph::List,
    };
    let toggle_view = tool_icon(view_icon, false, palette, Message::ToggleViewMode);
    let view_menu = tool_icon(
        Glyph::ChevronDown,
        app.view_menu_open,
        palette,
        Message::ToggleViewMenu,
    );

    let win_sep =
        container(space().width(1).height(18)).style(move |_| style::fill(palette.separator, 0.0));
    let minimize_btn = tool_icon(Glyph::Minimize, false, palette, Message::WindowMinimize);
    let close_btn = button(
        container(glyph(Glyph::Close, 14.0, palette.muted))
            .width(30)
            .height(30)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .padding(0)
    .on_press(Message::WindowClose)
    .style(style::tinted(
        Color::TRANSPARENT,
        style::alpha(style::DANGER, 0.85),
        8.0,
    ));

    let bar = row![
        row![back, forward].spacing(2),
        space().width(6),
        centered_pill,
        space().width(6),
        row![
            group_chip,
            toggle_view,
            view_menu,
            container(win_sep).padding(Padding::from([0.0, 4.0])),
            minimize_btn,
            close_btn,
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    ]
    .align_y(Alignment::Center);

    container(bar)
        .width(Length::Fill)
        .height(48)
        .padding(Padding::from([0.0, 12.0]))
        .align_y(Alignment::Center)
        .into()
}

/// Auto-hidden tab bar (rendered only when 2+ tabs are open).
pub fn tabs_bar<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let mut tabs_row: Row<'_, Message> = row![].spacing(4).align_y(Alignment::Center);
    for tab in &app.tabs.tabs {
        let active = tab.id == app.tabs.active_id;
        let title = tab.location.title(app.home.as_deref());
        let color = if active { palette.text } else { palette.muted };
        let font = if active {
            style::semibold()
        } else {
            style::medium()
        };
        let bg = if active {
            palette.card
        } else {
            Color::TRANSPARENT
        };

        let close_btn = button(
            container(glyph(Glyph::Close, 11.0, palette.muted))
                .width(18)
                .height(18)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .padding(0)
        .on_press(Message::CloseTab(tab.id))
        .style(style::flat(palette.hover, 4.0));

        let label_btn = button(text(title).size(12).font(font).color(color))
            .padding(Padding::from([3.0, 6.0]))
            .on_press(Message::SelectTab(tab.id))
            .style(style::flat(Color::TRANSPARENT, 6.0));

        let drop_target = tab
            .location
            .as_dir()
            .map(|d| DropTarget::Directory(d.to_path_buf()));
        let drop_lit = drop_target
            .as_ref()
            .is_some_and(|dt| app.is_drop_hovered(dt));

        let pill = container(
            row![label_btn, close_btn]
                .spacing(2)
                .align_y(Alignment::Center),
        )
        .padding(Padding::from([2.0, 4.0]))
        .style(move |_| {
            if drop_lit {
                style::outlined(style::alpha(palette.accent, 0.24), palette.accent, 7.0)
            } else if active {
                style::outlined(bg, palette.rim, 7.0)
            } else {
                style::fill(bg, 7.0)
            }
        });

        let mut tab_area = mouse_area(pill);
        if let Some(dt) = drop_target {
            tab_area = tab_area
                .on_enter(Message::DragEnter(dt.clone()))
                .on_exit(Message::DragExit(dt));
        }

        tabs_row = tabs_row.push(tab_area);
    }

    let add = tool_icon(
        Glyph::Plus,
        false,
        palette,
        Message::OpenTab(app.tabs.active().location.clone()),
    );
    tabs_row = tabs_row.push(add);

    container(tabs_row)
        .width(Length::Fill)
        .height(36)
        .padding(Padding::from([0.0, 10.0]))
        .align_y(Alignment::Center)
        .into()
}

pub fn search_bar<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let input = text_input(
        "Filtrer dans ce dossier (Entrée = recherche récursive)…",
        &app.search_query,
    )
    .id(super::SEARCH_INPUT)
    .on_input(Message::SearchChanged)
    .on_submit(Message::SearchRecursiveSubmit)
    .size(12.5)
    .padding(Padding::from([5.0, 8.0]))
    .width(Length::Fill);

    let deep_btn = button(text("Sous-dossiers").size(12).color(palette.text))
        .padding(Padding::from([5.0, 10.0]))
        .on_press(Message::SearchRecursiveSubmit)
        .style(style::tinted(palette.card, palette.hover, 7.0));

    let close = tool_icon(Glyph::Close, false, palette, Message::ToggleSearch);

    let bar = row![
        glyph(Glyph::Search, 14.0, palette.muted),
        input,
        deep_btn,
        close,
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    container(bar)
        .width(Length::Fill)
        .padding(Padding::from([6.0, 12.0]))
        .style(move |_| style::fill(palette.card, 0.0))
        .into()
}

fn nav_btn<'a>(icon: Glyph, enabled: bool, palette: Palette, msg: Message) -> Element<'a, Message> {
    let color = if enabled {
        palette.text
    } else {
        style::alpha(palette.muted, 0.35)
    };
    let mut b = button(
        container(glyph(icon, 16.0, color))
            .width(30)
            .height(30)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .padding(0)
    .style(style::flat(palette.hover, 8.0));
    if enabled {
        b = b.on_press(msg);
    }
    b.into()
}

fn tool_icon<'a>(
    icon: Glyph,
    active: bool,
    palette: Palette,
    msg: Message,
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
    .on_press(msg)
    .style(style::tinted(idle, palette.hover, 8.0))
    .into()
}
