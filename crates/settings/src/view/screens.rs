//! The « Écrans » page: the screens drawn as they stand, their roles and
//! scales.

use super::*;
use iced::widget::column;

pub(super) fn screens<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let snapshot = app.snapshot.as_ref();
    let cards = model::screens(&app.file, snapshot);
    let choices = model::connector_choices(&app.file, snapshot);
    let simulated = snapshot.is_some_and(|snapshot| snapshot.simulated);
    let shown = model::shown_roles(snapshot);

    let mut content: Column<'_, Message> =
        column![drawing(app, &cards, &shown, palette)].spacing(18);
    for &role in &shown {
        let screen = cards.get(role);
        let connector: Element<'a, Message> = if simulated {
            text("Écrans simulés").size(13).color(palette.muted).into()
        } else if choices.is_empty() {
            text("Aucun écran connu")
                .size(13)
                .color(palette.muted)
                .into()
        } else {
            let chosen = model::chosen(&choices, screen.connector.as_deref());
            let pick = move |choice| Message::Connector(role, choice);
            picker(choices.clone(), chosen, pick, 230.0, palette)
        };
        let scale = picker(
            model::scale_choices(),
            model::scale_choice(app.file.scale(role)),
            move |choice| Message::Change(Change::Scale(role, model::scale_of(&choice))),
            120.0,
            palette,
        );
        let rows = vec![
            setting(
                "Mise à l'échelle",
                "La taille de tout ce qui s'affiche. Les applis X11 la prennent au prochain démarrage.",
                None,
                scale,
                palette,
            ),
            setting(
                "Connecteur",
                "La prise sur laquelle cet écran est branché.",
                None,
                connector,
                palette,
            ),
        ];
        let title = row![
            text(model::screen_title(role, shown.len()))
                .size(14)
                .font(style::semibold())
                .color(palette.text),
            text(screen.detail()).size(13).color(palette.muted)
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        content = content.push(column![title, card(rows, palette)].spacing(8));
    }

    content.into()
}

/// The three screens side by side, in their proportions, each with its
/// side bar.
pub(super) fn drawing<'a>(
    app: &'a App,
    cards: &PerScreen<ScreenCard>,
    shown: &[OutputRole],
    palette: Palette,
) -> Element<'a, Message> {
    let sizes = model::drawing(cards, shown, DRAWING);
    let mut line: Row<'_, Message> = row![].spacing(8).align_y(Alignment::Start);
    for &role in shown {
        let (width, height) = *sizes.get(role);
        let name = match role {
            _ if shown.len() == 1 => "Écran",
            OutputRole::Left => "Gauche",
            OutputRole::Center => "Centre",
            OutputRole::Right => "Droite",
        };
        let name = container(
            text(name)
                .size(12)
                .font(style::medium())
                .color(palette.muted),
        )
        .center(Length::Fill);
        let tint = Color {
            a: 0.14,
            ..palette.accent
        };
        let window = container(space())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| style::fill(tint, 3.0));
        let label = stack![container(window).padding(2), name];
        let bar = container(space().width(4.0).height(Length::Fill))
            .style(move |_| style::fill(palette.accent, 2.0));
        let inside: Element<'a, Message> = match app.file.dock(role) {
            DockPlace::Left => row![bar, label].into(),
            DockPlace::Right => row![label, bar].into(),
        };
        let screen = container(inside)
            .width(width)
            .height(height)
            .padding(5)
            .style(move |_| style::outlined(palette.card, palette.rim, 6.0));
        line = line.push(screen);
    }
    container(line)
        .center_x(Length::Fill)
        .padding(Padding::from([18.0, 16.0]))
        .style(move |_| style::outlined(palette.card, palette.rim, 10.0))
        .into()
}
