//! The month calendar beside the side bar, opened from its clock: the month
//! on the left, the events of the agenda still to come in it on the right.

use chrono::{Datelike, NaiveDate};
use iced::widget::{Column, Row, button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Padding};

use super::icons::{self, Glyph};
use super::style::{self, Palette};
use crate::app::{Dock, Message};
use crate::model::calendar::{
    self, WEEKDAY_INITIALS, event_days, month_grid, month_name, upcoming_in_month, weekday_name,
};
use coquille_services::events::CalendarEvent;

use crate::model::calendar::CalendarStatus;

/// Side of a day cell of the grid.
const CELL: f32 = 36.0;
/// Width of the list of events.
const EVENTS_WIDTH: f32 = 264.0;
/// Height of the grid side, which the list of events matches.
const GRID_HEIGHT: f32 = 6.0 * CELL;

/// The calendar showing the month that begins on `month`.
pub fn calendar<'a>(dock: &'a Dock, month: NaiveDate, palette: Palette) -> Element<'a, Message> {
    let today = dock.now.date_naive();
    let events = dock.events_for_month(month);
    let upcoming = upcoming_in_month(events, dock.now, month);
    let month_view = month_block(today, month, events, palette);
    if upcoming.is_empty() {
        if events.is_empty()
            && let CalendarStatus::Error(err) = &dock.calendar_status
        {
            return column![
                month_view,
                container(text(err).size(11.5).color(palette.muted))
                    .width(7.0 * CELL)
                    .padding(Padding::from([0.0, 4.0])),
            ]
            .spacing(8)
            .into();
        }
        return month_view;
    }
    let divider = container(space().width(1).height(Length::Fill))
        .style(move |_| style::fill(palette.separator, 0.0));
    row![month_view, divider, events_block(&upcoming, today, palette)]
        .spacing(14)
        .height(Length::Shrink)
        .into()
}

fn month_block<'a>(
    today: NaiveDate,
    month: NaiveDate,
    events: &[CalendarEvent],
    palette: Palette,
) -> Element<'a, Message> {
    // Today, in full; a click brings the calendar back to its month.
    let title = column![
        text(weekday_name(today))
            .size(12)
            .font(style::semibold())
            .color(palette.muted),
        text(format!(
            "{} {} {}",
            today.day(),
            month_name(today.month()),
            today.year()
        ))
        .size(20)
        .font(style::semibold())
        .color(palette.text),
    ]
    .spacing(1);
    let title = button(title)
        .padding(Padding::from([2.0, 6.0]))
        .on_press(Message::CalendarMonth(0))
        .style(style::flat(palette.hover, 8.0));

    let arrow = |glyph, delta| {
        button(container(icons::glyph(glyph, 13.0, palette.text)).center(Length::Fill))
            .width(28)
            .height(28)
            .padding(0)
            .on_press(Message::CalendarMonth(delta))
            .style(style::flat(palette.hover, 8.0))
    };
    let label = if month.year() == today.year() {
        month_name(month.month()).to_owned()
    } else {
        format!("{} {}", month_name(month.month()), month.year())
    };
    let nav = row![
        arrow(Glyph::ChevronLeft, -1),
        container(
            text(label)
                .size(14)
                .font(style::semibold())
                .color(palette.text)
        )
        .center_x(Length::Fill),
        arrow(Glyph::ChevronRight, 1),
    ]
    .align_y(Alignment::Center)
    .width(7.0 * CELL);

    let initials = Row::with_children(WEEKDAY_INITIALS.iter().map(|initial| {
        container(
            text(*initial)
                .size(11.5)
                .font(style::semibold())
                .color(palette.muted),
        )
        .center_x(CELL)
        .into()
    }));

    let marked = event_days(events, month);
    let days = month_grid(month);
    let mut grid = Column::new();
    for week in days.chunks(7) {
        grid = grid
            .push(Row::with_children(week.iter().map(|day| {
                day_cell(*day, today, month, marked.contains(day), palette)
            })));
    }

    column![title, nav, column![initials, grid].spacing(4)]
        .spacing(10)
        .width(7.0 * CELL)
        .into()
}

/// A day of the grid: today on the active fill, the days with an event in
/// bold with a dot, the days of the months around faded.
fn day_cell<'a>(
    day: NaiveDate,
    today: NaiveDate,
    month: NaiveDate,
    has_event: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let in_month = calendar::month_start(day) == month;
    let is_today = day == today;
    let color = if is_today {
        palette.active_text()
    } else if !in_month {
        style::alpha(palette.muted, 0.5)
    } else if has_event {
        palette.text
    } else {
        style::alpha(palette.text, 0.82)
    };
    let font = if has_event || is_today {
        style::bold()
    } else {
        style::regular()
    };
    let number = text(format!("{:02}", day.day()))
        .size(13)
        .font(font)
        .color(color);
    let dot_color = if is_today {
        palette.active_text()
    } else if in_month {
        palette.accent
    } else {
        style::alpha(palette.muted, 0.5)
    };
    let dot = container(space().width(4).height(4)).style(move |_| {
        style::fill(
            if has_event {
                dot_color
            } else {
                iced::Color::TRANSPARENT
            },
            2.0,
        )
    });
    let face = container(column![number, dot].spacing(2).align_x(Alignment::Center))
        .width(CELL - 4.0)
        .height(CELL - 4.0)
        .padding(Padding {
            top: 6.0,
            ..Padding::ZERO
        })
        .align_x(Alignment::Center);
    let face = if is_today {
        face.style(move |_| style::active(palette, (CELL - 4.0) / 2.0))
    } else {
        face
    };
    container(face).center(CELL).into()
}

fn events_block<'a>(
    upcoming: &[(NaiveDate, &'a CalendarEvent)],
    today: NaiveDate,
    palette: Palette,
) -> Element<'a, Message> {
    let count = upcoming.len();
    let detail = if count == 1 {
        "1 événement".to_owned()
    } else {
        format!("{count} événements")
    };
    let heading = super::controls::heading("À venir", detail, palette);
    let list = Column::with_children(
        upcoming
            .iter()
            .enumerate()
            .map(|(index, (day, event))| event_line(*day, event, today, index == 0, palette)),
    )
    .spacing(6);
    column![heading, scrollable(list).height(Length::Fill).spacing(4)]
        .spacing(12)
        .width(EVENTS_WIDTH)
        .height(GRID_HEIGHT + 108.0)
        .into()
}

/// An event: its colored stripe, its day and time, its title. `next`: the
/// next to come, outlined in the accent.
fn event_line<'a>(
    day: NaiveDate,
    event: &'a CalendarEvent,
    today: NaiveDate,
    next: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let stripe_color = style::parse_color(&event.accent_hex).unwrap_or(palette.accent);
    let stripe =
        container(space().width(3.5).height(30)).style(move |_| style::fill(stripe_color, 2.0));
    let when = if day == today {
        "Aujourd'hui".to_owned()
    } else {
        format!("{} {}", weekday_name(day), day.day())
    };
    let day_color = if day == today {
        palette.accent
    } else {
        palette.muted
    };
    let top = row![
        text(when).size(11).font(style::semibold()).color(day_color),
        space().width(Length::Fill),
        text(event.time_label(day)).size(11).color(palette.muted),
    ]
    .align_y(Alignment::Center);
    let title = text(&event.title)
        .size(12.5)
        .font(style::semibold())
        .color(palette.text);
    let border = if next {
        style::alpha(palette.accent, 0.45)
    } else {
        palette.separator
    };
    container(
        row![stripe, column![top, title].spacing(2).width(Length::Fill)]
            .spacing(10)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([9.0, 11.0]))
    .style(move |_| style::outlined(palette.card, border, 12.0))
    .into()
}
