//! The controls every page is made of: sections, cards, rows with their
//! words, switches, segmented choices and lists that unfold.

use super::*;
use iced::widget::column;

/// A card under its title.
pub(super) fn section<'a>(
    title: &'a str,
    card: Element<'a, Message>,
    palette: Palette,
) -> Element<'a, Message> {
    let title = text(title)
        .size(13)
        .font(style::semibold())
        .color(palette.muted);
    column![title, card].spacing(8).into()
}

/// Settings one under the other, a hairline between them.
pub(super) fn card<'a>(rows: Vec<Element<'a, Message>>, palette: Palette) -> Element<'a, Message> {
    let mut lines: Column<'_, Message> = column![];
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            let rule = container(space().width(Length::Fill).height(1))
                .style(move |_| style::fill(palette.separator, 0.0));
            lines = lines.push(rule);
        }
        lines = lines.push(container(row).padding(Padding::from([14.0, 16.0])));
    }
    shine::section(
        container(lines)
            .width(Length::Fill)
            .style(move |_| style::outlined(palette.card, palette.rim, 10.0)),
        palette,
        10.0,
    )
    .into()
}

/// The name of a setting and what it does.
pub(super) fn words<'a>(title: &'a str, detail: &'a str, palette: Palette) -> Column<'a, Message> {
    let mut words = column![
        text(title)
            .size(14)
            .font(style::medium())
            .color(palette.text)
    ]
    .spacing(3);
    if !detail.is_empty() {
        words = words.push(text(detail).size(12).color(palette.muted));
    }
    words
}

/// A setting: its words on the left, what changes it on the right. `tag`
/// says when the change takes effect, when that is not at once.
pub(super) fn setting<'a>(
    title: &'a str,
    detail: &'a str,
    tag: Option<&'a str>,
    control: impl Into<Element<'a, Message>>,
    palette: Palette,
) -> Element<'a, Message> {
    let mut words = words(title, detail, palette);
    if let Some(tag) = tag {
        let pill = container(
            text(tag)
                .size(11)
                .font(style::medium())
                .color(palette.muted),
        )
        .padding(Padding::from([2.0, 7.0]))
        .style(move |_| style::fill(palette.card, 6.0));
        words = words.push(container(pill).padding(Padding::from([3.0, 0.0])));
    }
    row![words.width(Length::Fill), control.into()]
        .spacing(18)
        .align_y(Alignment::Center)
        .into()
}

pub(super) fn switch<'a>(
    on: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
    palette: Palette,
) -> Element<'a, Message> {
    toggler(on)
        .on_toggle(on_toggle)
        .size(22)
        .style(move |_, status| {
            let (toggled, hovered) = match status {
                toggler::Status::Hovered { is_toggled } => (is_toggled, true),
                toggler::Status::Active { is_toggled }
                | toggler::Status::Disabled { is_toggled } => (is_toggled, false),
            };
            let track = if toggled {
                palette.accent
            } else {
                style::alpha(palette.muted, 0.45)
            };
            // On metal, a switch that is on is in brushed gold.
            let track_fill = match (toggled, palette.metal) {
                (true, Some(_)) => palette.active_fill(),
                _ => track.into(),
            };
            let track_fill = match (hovered, track_fill) {
                (true, iced::Background::Color(track)) => {
                    style::mix(track, palette.text, 0.14).into()
                }
                (_, fill) => fill,
            };
            let (knob, knob_border, knob_border_width) = if toggled {
                (palette.on_accent(), Color::TRANSPARENT, 0.0)
            } else if palette.dark {
                (palette.glass_strong, palette.rim, 1.0)
            } else {
                (Color::WHITE, palette.rim, 1.0)
            };
            toggler::Style {
                background: track_fill,
                background_border_width: 0.0,
                background_border_color: Color::TRANSPARENT,
                foreground: knob.into(),
                foreground_border_width: knob_border_width,
                foreground_border_color: knob_border,
                text_color: None,
                border_radius: None,
                padding_ratio: 0.14,
            }
        })
        .into()
}

/// A few choices side by side, one of them taken.
pub(super) fn segmented<'a, T: Copy + PartialEq>(
    options: &[(T, &'a str)],
    chosen: T,
    on_pick: impl Fn(T) -> Message,
    palette: Palette,
) -> Element<'a, Message> {
    let mut line: Row<'_, Message> = row![].spacing(2);
    for (value, name) in options {
        let taken = *value == chosen;
        let (idle, hover, color) = if taken {
            (palette.accent, palette.accent, palette.active_text())
        } else {
            (Color::TRANSPARENT, palette.hover, palette.text)
        };
        let choice = button(text(*name).size(13).font(style::medium()).color(color))
            .padding(Padding::from([6.0, 12.0]))
            .on_press(on_pick(*value));
        let choice = if taken && palette.metal.is_some() {
            choice.style(style::active_button(palette, 6.0))
        } else {
            choice.style(style::tinted(idle, hover, 6.0))
        };
        line = line.push(shine::button(choice, palette, 6.0, taken));
    }
    container(line)
        .padding(3)
        .style(move |_| style::fill(palette.card, 9.0))
        .into()
}

/// A list that unfolds.
pub(super) fn picker<'a>(
    choices: Vec<Choice>,
    chosen: Option<Choice>,
    on_pick: impl Fn(Choice) -> Message + 'a,
    width: f32,
    palette: Palette,
) -> Element<'a, Message> {
    pick_list(choices, chosen, on_pick)
        .placeholder("Choisir…")
        .width(width)
        .padding(Padding::from([8.0, 12.0]))
        .text_size(13)
        .font(style::medium())
        .style(move |_, status| style::pick_list_style(palette, status, palette.rim))
        .menu_style(move |_| style::menu_style(palette))
        .into()
}
