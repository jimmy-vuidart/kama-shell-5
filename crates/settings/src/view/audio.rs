//! The « Son » page: the outputs, their nicknames and visibility.

use super::*;
use iced::widget::column;

pub(super) fn audio<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let mut content: Column<'_, Message> = column![].spacing(18);

    if app.audio_sinks.is_empty() {
        let empty = card(
            vec![
                words(
                    "Aucun périphérique de sortie audio détecté",
                    "Vérifiez que PipeWire ou le serveur audio est actif.",
                    palette,
                )
                .into(),
            ],
            palette,
        );
        content = content.push(empty);
        return content.into();
    }

    for sink in &app.audio_sinks {
        let is_headphones = sink.description.to_lowercase().contains("headphone")
            || sink.description.to_lowercase().contains("casque");
        let icon = if is_headphones {
            Glyph::Headphones
        } else {
            Glyph::Volume
        };

        let display_name = sink.nick.as_deref().unwrap_or(&sink.description);

        let mut title_items: Row<'_, Message> = row![
            glyph(
                icon,
                16.0,
                if sink.active {
                    palette.accent
                } else {
                    palette.muted
                }
            ),
            text(display_name)
                .size(14)
                .font(style::semibold())
                .color(palette.text),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if sink.active {
            let active_pill = container(
                text("Actif")
                    .size(11)
                    .font(style::semibold())
                    .color(palette.active_text()),
            )
            .padding(Padding::from([2.0, 7.0]))
            .style(move |_| style::fill(palette.accent, 6.0));

            title_items = title_items.push(active_pill);
        }

        let subtitle: Element<'a, Message> = match &sink.nick {
            Some(_) => text(format!("{} — {}", sink.description, sink.name))
                .size(11)
                .color(palette.muted)
                .into(),
            None => text(&sink.name).size(11).color(palette.muted).into(),
        };

        let title_block = column![title_items, row![space().width(24), subtitle]].spacing(2);

        let visibility = setting(
            "Visible dans le sélecteur rapide",
            "Affiche ce périphérique dans la liste du volume du lanceur.",
            None,
            switch(
                sink.visible,
                {
                    let device = sink.name.clone();
                    move |on| Message::AudioVisibility(device.clone(), on)
                },
                palette,
            ),
            palette,
        );

        let current_input = app
            .audio_nick_inputs
            .get(&sink.name)
            .map(String::as_str)
            .unwrap_or("");
        let saved_nick = sink.nick.as_deref().unwrap_or("");
        let is_dirty = current_input != saved_nick;

        let field = text_input("Ex : Casque, Enceintes…", current_input)
            .on_input({
                let device = sink.name.clone();
                move |text| Message::AudioNickChanged(device.clone(), text)
            })
            .on_submit(Message::AudioNickSubmit(sink.name.clone()))
            .size(13)
            .font(style::medium())
            .width(200)
            .padding(Padding::from([7.0, 10.0]))
            .style(move |_, status| {
                let line = style::field_line(palette, status, palette.rim);
                style::field(palette, line, 1.0, 8.0)
            });

        let mut control = row![field].spacing(8).align_y(Alignment::Center);
        if is_dirty {
            let save_btn = button(
                text("Enregistrer")
                    .size(12)
                    .font(style::medium())
                    .color(palette.active_text()),
            )
            .padding(Padding::from([6.0, 12.0]))
            .on_press(Message::AudioNickSubmit(sink.name.clone()))
            .style(style::tinted(palette.accent, palette.accent, 6.0));
            let save_btn = if palette.metal.is_some() {
                save_btn.style(style::active_button(palette, 6.0))
            } else {
                save_btn
            };
            control = control.push(shine::button(save_btn, palette, 6.0, true));
        } else if !saved_nick.is_empty() {
            let reset_btn = button(
                text("Effacer")
                    .size(12)
                    .font(style::medium())
                    .color(palette.muted),
            )
            .padding(Padding::from([6.0, 10.0]))
            .on_press(Message::Change(Change::AudioNick {
                device: sink.name.clone(),
                nick: None,
            }))
            .style(style::tinted(palette.card, palette.hover, 6.0));
            control = control.push(reset_btn);
        }

        let nick_setting = setting(
            "Surnom personnalisé",
            "Nom court affiché dans le sélecteur rapide (Appuyer sur Entrée pour valider).",
            None,
            control,
            palette,
        );

        let rows = vec![visibility, nick_setting];
        content = content.push(column![title_block, card(rows, palette)].spacing(8));
    }

    content.into()
}
