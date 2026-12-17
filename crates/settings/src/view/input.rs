//! The pages of the input devices and games: « Jeu », « Souris »,
//! « Pavé tactile » and the shortcuts.

use super::*;
use iced::widget::column;

pub(super) fn game<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let display = vec![
        setting(
            "Affichage direct",
            "L'image du jeu part telle quelle à l'écran, sans être redessinée. À couper en cas \
             de souci d'affichage en jeu.",
            None,
            switch(
                app.file.direct_scanout(),
                |on| Message::Change(Change::DirectScanout(on)),
                palette,
            ),
            palette,
        ),
        setting(
            "Fréquence variable (VRR)",
            "G-Sync ou FreeSync sur l'écran du jeu, si l'écran et le pilote le proposent. À \
             couper en cas de scintillement.",
            None,
            switch(
                app.file.vrr(),
                |on| Message::Change(Change::Vrr(on)),
                palette,
            ),
            palette,
        ),
    ];
    section("Affichage", card(display, palette), palette)
}

pub(super) fn mouse<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let speed_label = match app.mouse_speed {
        0 => "Par défaut".to_string(),
        val if val > 0 => format!("+{val}"),
        val => format!("{val}"),
    };
    let speed = row![
        text("Lente").size(12).color(palette.muted),
        slider(
            model::MOUSE_SPEED_RANGE,
            app.mouse_speed,
            Message::MouseSpeed,
        )
        .step(model::MOUSE_SPEED_STEP)
        .on_release(Message::MouseSpeedReleased)
        .width(180)
        .style(move |_, _| style::slider_style(palette)),
        text("Rapide").size(12).color(palette.muted),
        text(speed_label)
            .size(13)
            .font(style::medium())
            .color(palette.text)
            .width(78)
            .align_x(Alignment::End),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let profiles = [
        (MouseAccelProfile::Adaptive, "Adaptatif"),
        (MouseAccelProfile::Flat, "Plat"),
    ];
    let profile = segmented(
        &profiles,
        app.file.mouse_accel_profile(),
        |profile| Message::Change(Change::MouseAccelProfile(profile)),
        palette,
    );

    let pointer = vec![
        setting(
            "Vitesse du pointeur",
            "La vitesse de déplacement du curseur à l'écran.",
            None,
            speed,
            palette,
        ),
        setting(
            "Profil d'accélération",
            "L'accélération adaptative ajuste la vitesse au geste ; le profil plat garde une \
             vitesse constante.",
            None,
            profile,
            palette,
        ),
    ];

    let buttons_and_scroll = vec![
        setting(
            "Défilement naturel",
            "Le contenu suit la direction des doigts sur la molette.",
            None,
            switch(
                app.file.mouse_natural_scroll(),
                |on| Message::Change(Change::MouseNaturalScroll(on)),
                palette,
            ),
            palette,
        ),
        setting(
            "Inverser les boutons",
            "Permute le clic gauche et le clic droit pour les gauchers.",
            None,
            switch(
                app.file.mouse_left_handed(),
                |on| Message::Change(Change::MouseLeftHanded(on)),
                palette,
            ),
            palette,
        ),
    ];

    let mut page = column![
        section("Pointeur", card(pointer, palette), palette),
        section(
            "Boutons et défilement",
            card(buttons_and_scroll, palette),
            palette
        ),
    ]
    .spacing(18);
    if model::shows_touchpad(app.snapshot.as_ref()) {
        page = page.push(section("Pavé tactile", touchpad(app, palette), palette));
    }
    page.into()
}

/// The settings of a laptop's touchpad.
pub(super) fn touchpad<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let file = &app.file;
    let speed_label = match app.touchpad_speed {
        0 => "Par défaut".to_string(),
        val if val > 0 => format!("+{val}"),
        val => format!("{val}"),
    };
    let speed = row![
        text("Lente").size(12).color(palette.muted),
        slider(
            model::MOUSE_SPEED_RANGE,
            app.touchpad_speed,
            Message::TouchpadSpeed,
        )
        .step(model::MOUSE_SPEED_STEP)
        .on_release(Message::TouchpadSpeedReleased)
        .width(180)
        .style(move |_, _| style::slider_style(palette)),
        text("Rapide").size(12).color(palette.muted),
        text(speed_label)
            .size(13)
            .font(style::medium())
            .color(palette.text)
            .width(78)
            .align_x(Alignment::End),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    let clicks = [
        (TouchpadClick::Fingers, "Deux doigts"),
        (TouchpadClick::Areas, "Coin bas droit"),
    ];
    let click = segmented(
        &clicks,
        file.touchpad_click(),
        |click| Message::Change(Change::TouchpadClick(click)),
        palette,
    );
    let rows = vec![
        setting(
            "Toucher pour cliquer",
            "Un toucher léger vaut un clic, sans appuyer sur le pavé.",
            None,
            switch(
                file.touchpad_tap(),
                |on| Message::Change(Change::TouchpadTap(on)),
                palette,
            ),
            palette,
        ),
        setting(
            "Toucher puis glisser",
            "Toucher deux fois et garder le doigt posé saisit ce qui est dessous.",
            None,
            switch(
                file.touchpad_tap_drag(),
                |on| Message::Change(Change::TouchpadTapDrag(on)),
                palette,
            ),
            palette,
        ),
        setting(
            "Clic droit",
            "Un clic à deux doigts, ou un appui dans le coin bas droit du pavé.",
            None,
            click,
            palette,
        ),
        setting(
            "Défilement naturel",
            "Le contenu suit les deux doigts, comme sur un téléphone.",
            None,
            switch(
                file.touchpad_natural_scroll(),
                |on| Message::Change(Change::TouchpadNaturalScroll(on)),
                palette,
            ),
            palette,
        ),
        setting(
            "Couper pendant la frappe",
            "Le pavé ignore la paume tant que le clavier sert.",
            None,
            switch(
                file.touchpad_disable_while_typing(),
                |on| Message::Change(Change::TouchpadDisableWhileTyping(on)),
                palette,
            ),
            palette,
        ),
        setting(
            "Vitesse",
            "La vitesse du curseur sous les doigts.",
            None,
            speed,
            palette,
        ),
    ];
    card(rows, palette)
}

pub(super) fn shortcuts<'a>(palette: Palette) -> Element<'a, Message> {
    let mut content: Column<'_, Message> = column![].spacing(18);
    for group in model::SHORTCUT_GROUPS {
        let rows = group
            .entries
            .iter()
            .map(|entry| {
                setting(
                    entry.title,
                    entry.detail,
                    None,
                    keycaps(entry.keys, palette),
                    palette,
                )
            })
            .collect();
        content = content.push(section(group.title, card(rows, palette), palette));
    }
    let notes = column![
        text("Ces raccourcis sont pour le moment en lecture seule.")
            .size(12)
            .color(palette.muted),
        text("En session imbriquée (écrans simulés), la touche Alt remplace Super.")
            .size(12)
            .color(palette.muted),
    ]
    .spacing(4);
    content.push(notes).into()
}

/// Keycap badges joined by `+`.
pub(super) fn keycaps<'a>(keys: &'static [&'static str], palette: Palette) -> Element<'a, Message> {
    let mut line: Row<'_, Message> = row![].spacing(6).align_y(Alignment::Center);
    for (index, key) in keys.iter().enumerate() {
        if index > 0 {
            line = line.push(
                text("+")
                    .size(12)
                    .font(style::medium())
                    .color(palette.muted),
            );
        }
        let cap = container(
            text(*key)
                .size(12)
                .font(style::semibold())
                .color(palette.text),
        )
        .padding(Padding::from([5.0, 10.0]))
        .style(move |_| style::outlined(palette.card, palette.rim, 6.0));
        line = line.push(cap);
    }
    line.into()
}
