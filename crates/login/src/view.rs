//! What the login screen looks like (`docs/maquettes/connexion/`): the
//! time above a card of glass (initial, name, password, a line under it);
//! at the bottom left the session and the keyboard, at the bottom right
//! « Redémarrer » and « Éteindre ». Radius 12, spacing 8.

use coquille_login::flow::{Note, Phase};
use coquille_ui::glyph::{Glyph, glyph};
use coquille_ui::shine;
use coquille_ui::style::{self, Palette};
use iced::widget::{Column, button, column, container, row, space, stack, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding};

use crate::app::{FIELD, Login, Message, Power};

const RADIUS: f32 = 12.0;
const CARD_WIDTH: f32 = 400.0;
const AVATAR: f32 = 96.0;
const FIELD_HEIGHT: f32 = 40.0;
const MARGIN: f32 = 32.0;

pub fn screen(login: &Login) -> Element<'_, Message> {
    let palette = login.palette();
    let main = column![
        space().height(Length::FillPortion(2)),
        clock(login, palette),
        space().height(48),
        card(login, palette),
        space().height(Length::FillPortion(3)),
        bottom(login, palette),
    ]
    .align_x(Alignment::Center)
    .padding(MARGIN)
    .width(Length::Fill)
    .height(Length::Fill);

    let mut layers = stack![main];
    if login.sessions_open {
        layers = layers.push(sessions_menu(login, palette));
    }
    layers.into()
}

fn clock(login: &Login, palette: Palette) -> Element<'_, Message> {
    let time = text(login.now.format("%H:%M").to_string())
        .size(96)
        .font(style::regular())
        .color(palette.text);
    let date = text(coquille_login::words::date(login.now.date_naive()))
        .size(18)
        .color(palette.muted);
    column![time, date]
        .spacing(4)
        .align_x(Alignment::Center)
        .into()
}

fn card(login: &Login, palette: Palette) -> Element<'_, Message> {
    let (initial, name) = match &login.account {
        Some(account) => (account.initial(), account.name.clone()),
        None => ("?".to_owned(), "Aucun compte".to_owned()),
    };
    let badge_text = text(initial)
        .size(38)
        .font(style::semibold())
        .color(palette.active_text());
    let badge = container(badge_text).center(AVATAR).style(move |_| {
        let mut look = if palette.metal.is_some() {
            style::active(palette, AVATAR / 2.0)
        } else {
            style::fill(palette.accent, AVATAR / 2.0)
        };
        look.border = Border {
            color: palette.rim,
            width: 3.0,
            radius: (AVATAR / 2.0).into(),
        };
        look
    });
    let name = text(name)
        .size(20)
        .font(style::semibold())
        .color(palette.text);

    let mut body = Column::new()
        .push(badge)
        .push(name)
        .push(field(login, palette))
        .spacing(16)
        .align_x(Alignment::Center);
    let (line, color) = note(login, palette);
    body = body.push(
        container(text(line).size(13).color(color))
            .height(18)
            .center_x(Length::Fill),
    );

    shine::panel(
        container(body)
            .width(CARD_WIDTH)
            .padding(MARGIN)
            .style(move |_| container::Style {
                shadow: palette.shadow(),
                ..style::outlined(palette.glass_strong, palette.rim, RADIUS)
            }),
        palette,
        RADIUS,
    )
    .into()
}

/// The line under the field: what greetd said, else what is going on.
fn note(login: &Login, palette: Palette) -> (String, Color) {
    if let Some(power) = login.confirming() {
        let line = match power {
            Power::Restart => "Cliquez à nouveau sur « Redémarrer » pour confirmer",
            Power::PowerOff => "Cliquez à nouveau sur « Éteindre » pour confirmer",
        };
        return (line.to_owned(), palette.accent);
    }
    match (login.phase(), login.flow().note()) {
        (Phase::Checking, _) => ("Vérification…".to_owned(), palette.muted),
        (Phase::Starting | Phase::Done, _) => {
            ("Ouverture de la session…".to_owned(), palette.muted)
        }
        (Phase::Idle, Some(Note::Error(line))) => (line.clone(), style::DANGER),
        (Phase::Idle, Some(Note::Info(line))) => (line.clone(), palette.muted),
        (Phase::Idle, None) => (String::new(), palette.muted),
    }
}

fn field(login: &Login, palette: Palette) -> Element<'_, Message> {
    let idle = login.phase() == Phase::Idle && login.account.is_some();
    let failed = matches!(login.flow().note(), Some(Note::Error(_)));
    let input = text_input("Mot de passe", login.password())
        .id(FIELD)
        .secure(true)
        .on_input_maybe(idle.then_some(Message::Typed))
        .on_submit(Message::Submit)
        .size(15)
        .padding(Padding::from([10.0, 14.0]))
        .width(Length::Fill)
        .style(move |_, status| text_input::Style {
            background: palette.card.into(),
            border: Border {
                color: match status {
                    text_input::Status::Focused { .. } => palette.accent,
                    _ if failed => style::DANGER,
                    _ => palette.separator,
                },
                width: 1.5,
                radius: RADIUS.into(),
            },
            icon: palette.muted,
            placeholder: palette.muted,
            value: palette.text,
            selection: style::alpha(palette.accent, 0.35),
        });

    let arrow = glyph(Glyph::ChevronRight, 18.0, palette.active_text());
    let go = button(container(arrow).center(FIELD_HEIGHT))
        .padding(0)
        .width(FIELD_HEIGHT)
        .height(FIELD_HEIGHT)
        .on_press_maybe((idle && !login.password().is_empty()).then_some(Message::Submit));
    let go = if palette.metal.is_some() {
        go.style(style::active_button(palette, RADIUS))
    } else {
        let accent = palette.accent;
        go.style(style::tinted(
            accent,
            style::mix(accent, Color::BLACK, 0.12),
            RADIUS,
        ))
    };
    let go = shine::button(go, palette, RADIUS, true);
    row![input, go].spacing(8).align_y(Alignment::Center).into()
}

fn bottom(login: &Login, palette: Palette) -> Element<'_, Message> {
    let session = login.session().map_or_else(
        || "Aucune session".to_owned(),
        |session| format!("Session : {}", session.label(&login.sessions)),
    );
    let picker = pill_button(
        row![
            glyph(Glyph::Layers, 14.0, palette.text),
            text(session).size(13).color(palette.text),
            glyph(Glyph::ChevronUp, 12.0, palette.muted),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        (login.sessions.len() > 1).then_some(Message::ToggleSessions),
        palette,
        login.sessions_open,
    );
    let keyboard = container(
        row![
            glyph(Glyph::Keyboard, 14.0, palette.muted),
            text(login.layout.clone()).size(13).color(palette.text),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([6.0, 12.0]));
    let left = pill(
        row![picker, keyboard].spacing(4).align_y(Alignment::Center),
        palette,
    );

    let confirming = login.confirming();
    let power = |label: &'static str, icon: Glyph, which: Power| {
        let chosen = confirming == Some(which);
        let color = if chosen { palette.accent } else { palette.text };
        pill_button(
            row![glyph(icon, 14.0, color), text(label).size(13).color(color)]
                .spacing(8)
                .align_y(Alignment::Center),
            Some(Message::Power(which)),
            palette,
            chosen,
        )
    };
    let right = pill(
        row![
            power("Redémarrer", Glyph::Restart, Power::Restart),
            power("Éteindre", Glyph::Power, Power::PowerOff),
        ]
        .spacing(4),
        palette,
    );
    row![left, space().width(Length::Fill), right]
        .align_y(Alignment::End)
        .width(Length::Fill)
        .into()
}

/// The glass that holds the buttons of a corner.
fn pill<'a>(content: impl Into<Element<'a, Message>>, palette: Palette) -> Element<'a, Message> {
    shine::panel(
        container(content)
            .padding(4)
            .style(move |_| style::outlined(palette.glass, palette.rim, RADIUS)),
        palette,
        RADIUS,
    )
    .into()
}

fn pill_button<'a>(
    content: impl Into<Element<'a, Message>>,
    on_press: Option<Message>,
    palette: Palette,
    active: bool,
) -> Element<'a, Message> {
    let idle = if active {
        palette.card
    } else {
        Color::TRANSPARENT
    };
    button(content)
        .padding(Padding::from([6.0, 12.0]))
        .on_press_maybe(on_press)
        .style(style::tinted(idle, palette.hover, RADIUS - 4.0))
        .into()
}

/// The sessions, above their button at the bottom left.
fn sessions_menu(login: &Login, palette: Palette) -> Element<'_, Message> {
    let items = login.sessions.iter().enumerate().map(|(index, session)| {
        let chosen = index == login.chosen;
        let mark = if chosen {
            glyph(Glyph::Check, 14.0, palette.accent)
        } else {
            space().width(14).into()
        };
        let color = if chosen { palette.accent } else { palette.text };
        let line = row![
            mark,
            text(session.label(&login.sessions)).size(13).color(color)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let idle = if chosen {
            palette.card
        } else {
            Color::TRANSPARENT
        };
        button(line)
            .width(Length::Fill)
            .padding(Padding::from([8.0, 12.0]))
            .on_press(Message::Choose(index))
            .style(style::tinted(idle, palette.hover, RADIUS - 4.0))
            .into()
    });
    let menu = shine::panel(
        container(Column::with_children(items).spacing(2))
            .width(260)
            .padding(4)
            .style(move |_| container::Style {
                shadow: palette.shadow(),
                ..style::outlined(palette.glass_strong, palette.rim, RADIUS)
            }),
        palette,
        RADIUS,
    );
    // Above the bottom left corner: the pill is 8 + 2 × 6 + its line high.
    container(menu)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_left(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(Padding {
            top: 0.0,
            right: 0.0,
            bottom: MARGIN + 48.0,
            left: MARGIN,
        })
        .into()
}
