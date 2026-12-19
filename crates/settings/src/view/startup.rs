//! The « Démarrage » page: what starts by itself with the session and with
//! the machine, read only for now.

use super::*;
use crate::startup::{Entry, State, Unit};
use iced::widget::column;

pub(super) fn startup<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let Some(startup) = &app.startup else {
        return text("Lecture en cours…")
            .size(13)
            .color(palette.muted)
            .into();
    };
    let mut content: Column<'_, Message> = column![].spacing(18);

    let apps = startup.apps.iter().map(|entry| app_row(entry, palette));
    content = content.push(section(
        "Applications",
        rows(apps.collect(), "Aucune application.", palette),
        palette,
    ));
    if !startup.shell.is_empty() {
        let parts = startup.shell.iter();
        let parts = parts.map(|(name, role)| words(name, role, palette).into());
        content = content.push(section(
            "Composants de coquille",
            card(parts.collect(), palette),
            palette,
        ));
    }
    for (title, units) in [
        ("Services de la session", &startup.user_units),
        ("Services du système", &startup.system_units),
    ] {
        let list = match units {
            Ok(units) => rows(
                units.iter().map(|unit| unit_row(unit, palette)).collect(),
                "Aucun service.",
                palette,
            ),
            Err(error) => card(
                vec![words("Impossible d'interroger systemd", error, palette).into()],
                palette,
            ),
        };
        content = content.push(section(title, list, palette));
    }
    let note = text(
        "Liste en lecture seule. Les services que le système lance sans réglage, et les \
         applications réservées à d'autres bureaux, n'y sont pas.",
    )
    .size(12)
    .color(palette.muted);
    content.push(note).into()
}

/// A card of `rows`, or of one line saying there is none.
fn rows<'a>(
    rows: Vec<Element<'a, Message>>,
    none: &'a str,
    palette: Palette,
) -> Element<'a, Message> {
    if rows.is_empty() {
        card(vec![words(none, "", palette).into()], palette)
    } else {
        card(rows, palette)
    }
}

fn app_row<'a>(entry: &'a Entry, palette: Palette) -> Element<'a, Message> {
    let comment = entry.comment.as_deref().unwrap_or_default();
    let words = words(&entry.name, comment, palette)
        .push(text(&entry.command).size(11).color(palette.muted));
    let (label, color) = if entry.disabled {
        ("Désactivée", palette.muted)
    } else {
        ("Activée", palette.text)
    };
    line(words, label, color, palette)
}

fn unit_row<'a>(unit: &'a Unit, palette: Palette) -> Element<'a, Message> {
    let color = match unit.state {
        State::Failed => style::DANGER,
        State::Inactive => palette.muted,
        State::Running | State::Waiting | State::Scheduled => palette.text,
    };
    line(
        words(&unit.description, &unit.id, palette),
        unit.state.label(),
        color,
        palette,
    )
}

/// Words on the left, a state on the right.
fn line<'a>(
    words: Column<'a, Message>,
    state: &'a str,
    color: Color,
    palette: Palette,
) -> Element<'a, Message> {
    let state = container(text(state).size(11).font(style::medium()).color(color))
        .padding(Padding::from([2.0, 7.0]))
        .style(move |_| style::fill(palette.card, 6.0));
    row![words.width(Length::Fill), state]
        .spacing(18)
        .align_y(Alignment::Center)
        .into()
}
