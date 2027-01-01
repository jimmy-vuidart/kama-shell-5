//! The « Apparence » page: theme, accent, font and wallpaper, and the API
//! tokens of the external services.

use super::*;
use iced::widget::column;

pub(super) fn appearance<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let custom = app.file.accent.as_deref().and_then(parse_color);
    let current = app.theme();
    let themes = row![
        theme_tile(ThemeKind::Light, "Clair", current, custom, palette),
        theme_tile(ThemeKind::Dark, "Sombre", current, custom, palette),
        theme_tile(ThemeKind::Gold, "Or métallique", current, custom, palette)
    ]
    .spacing(12);
    let theme = column![
        words("Thème", "Celui des fenêtres et du dock.", palette),
        themes
    ]
    .spacing(12);

    // The accent of the theme first, then the ones offered. The gold theme
    // imposes its own: the choice stays, greyed, for the other themes.
    let locked = current == ThemeKind::Gold;
    let usual = Palette::new(current, None).accent;
    let mut swatches: Row<'_, Message> = row![usual_accent(
        usual,
        locked || app.file.accent.is_none(),
        locked,
        palette
    )]
    .spacing(8)
    .align_y(Alignment::Center);
    for accent in model::ACCENTS {
        let chosen = !locked
            && app
                .file
                .accent
                .as_deref()
                .is_some_and(|set| set.eq_ignore_ascii_case(accent));
        let change = (!locked).then(|| Change::Accent(Some(accent.to_owned())));
        if let Some(color) = parse_color(accent) {
            let color = if locked {
                style::alpha(color, 0.3)
            } else {
                color
            };
            swatches = swatches.push(swatch(color, chosen, change, palette));
        }
    }
    let typed = &app.accent_text;
    let wrong = !typed.is_empty() && parse_color(typed).is_none();
    let field = text_input("#rrggbb", typed)
        .on_input_maybe((!locked).then_some(Message::AccentText))
        .size(13)
        .font(style::medium())
        .width(104)
        .padding(Padding::from([7.0, 10.0]))
        .style(move |_, status| {
            let line = if wrong {
                style::DANGER
            } else {
                style::field_line(palette, status, palette.rim)
            };
            style::field(palette, line, 1.0, 8.0)
        });
    let accent = column![
        words(
            "Couleur d'accent",
            if locked {
                "L'or est l'accent de ce thème."
            } else {
                "Les repères de la barre latérale et du lanceur."
            },
            palette
        ),
        row![swatches, space().width(Length::Fill), field].align_y(Alignment::Center)
    ]
    .spacing(12);

    let fonts = UiFont::ALL.map(|font| (font, font.label()));
    let font = setting(
        "Police",
        "Celle de tout coquille : barre latérale, lanceur, barres de titre et \
         paramètres. La police de Windows doit être installée.",
        None,
        segmented(
            &fonts,
            app.file.font(),
            |font| Message::Change(Change::Font(font)),
            palette,
        ),
        palette,
    );

    let effects = vec![setting(
        "Animations",
        "Les fenêtres glissent vers leur écran, grandissent en s'ouvrant et rejoignent la \
         barre latérale quand on les réduit, au lieu d'apparaître d'un coup.",
        None,
        switch(
            app.file.animations(),
            |on| Message::Change(Change::Animations(on)),
            palette,
        ),
        palette,
    )];

    let icon_size = row![
        slider(
            model::DOCK_ICON_SIZE_RANGE,
            app.dock_icon_size,
            Message::DockIconSize,
        )
        .step(model::DOCK_ICON_SIZE_STEP)
        .on_release(Message::DockIconSizeReleased)
        .width(200)
        .style(move |_, _| style::slider_style(palette)),
        text(format!("{} px", app.dock_icon_size))
            .size(13)
            .font(style::medium())
            .color(palette.text)
            .width(52)
            .align_x(Alignment::End),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut dock_rows = vec![setting(
        "Taille des icônes",
        "La taille des icônes de la barre latérale (en pixels).",
        None,
        icon_size,
        palette,
    )];

    let shown = model::shown_roles(app.snapshot.as_ref());
    let places = DockPlace::ALL.map(|place| (place, place.label()));
    for &role in &shown {
        let side = segmented(
            &places,
            app.file.dock(role),
            move |place| Message::Change(Change::Dock(role, place)),
            palette,
        );
        let title = if shown.len() == 1 {
            "Côté"
        } else {
            model::screen_title(role, shown.len())
        };
        dock_rows.push(setting(
            title,
            "Le bord où se tient la barre latérale de cet écran.",
            None,
            side,
            palette,
        ));
    }

    column![
        section(
            "Thème",
            card(vec![theme.into(), accent.into(), font], palette),
            palette,
        ),
        section("Effets", card(effects, palette), palette),
        section("Barre latérale", card(dock_rows, palette), palette),
    ]
    .spacing(18)
    .into()
}

/// The page of the wallpaper: its version, how it fits, the image.
pub(super) fn wallpaper<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let definitions = [
        (WallpaperDefinition::Auto, "Automatique"),
        (WallpaperDefinition::Hd, "1080p"),
        (WallpaperDefinition::Uhd, "4K"),
    ];
    let definition_choice = segmented(
        &definitions,
        app.file.wallpaper_definition(),
        |definition| Message::Change(Change::WallpaperDefinition(definition)),
        palette,
    );

    let wallpaper_modes = [
        (WallpaperMode::Fill, "Remplir"),
        (WallpaperMode::Fit, "Ajuster"),
        (WallpaperMode::Center, "Centrer"),
        (WallpaperMode::Tile, "Mosaïque"),
    ];
    let mode_choice = segmented(
        &wallpaper_modes,
        app.file.wallpaper_mode(),
        |mode| Message::Change(Change::WallpaperMode(mode)),
        palette,
    );

    let image = app.file.wallpaper_path.as_deref().or_else(|| {
        app.file
            .wallpapers
            .center
            .as_deref()
            .or(app.file.wallpapers.left.as_deref())
            .or(app.file.wallpapers.right.as_deref())
    });

    let image_control: Element<'a, Message> = match image {
        Some(path) => {
            let display_path = model::short_path(
                std::path::Path::new(path),
                std::env::var_os("HOME").as_deref(),
            );
            let reset_btn = button(
                text("Rétablir")
                    .size(12)
                    .font(style::medium())
                    .color(palette.text),
            )
            .padding(Padding::from([6.0, 12.0]))
            .on_press(Message::Change(Change::WallpaperPath(None)))
            .style(style::tinted(palette.card, palette.hover, 6.0));

            row![
                text(display_path)
                    .size(13)
                    .color(palette.muted)
                    .width(Length::Fill),
                reset_btn
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        }
        None => text("Panoramique « verre » par défaut")
            .size(13)
            .color(palette.muted)
            .into(),
    };

    let wallpaper = vec![
        setting(
            "Définition",
            "La version du fond « verre » sur les écrans 16:9. Automatique : celle qui \
             convient à l'écran. Sans effet sur une image personnalisée ni sur l'écran 21:9.",
            None,
            definition_choice,
            palette,
        ),
        setting(
            "Mode d'affichage",
            "Comment l'image s'ajuste à la taille de l'écran.",
            None,
            mode_choice,
            palette,
        ),
        setting(
            "Image",
            "Image personnalisée (définie dans config.toml) ou fond par défaut.",
            None,
            image_control,
            palette,
        ),
    ];

    section("Image", card(wallpaper, palette), palette)
}

/// A theme to choose, shown as a small screen in its colors.
pub(super) fn theme_tile<'a>(
    theme: ThemeKind,
    name: &'a str,
    current: ThemeKind,
    accent: Option<Color>,
    palette: Palette,
) -> Element<'a, Message> {
    let look = Palette::new(theme, accent);
    let chosen = theme == current;
    let bar = |width: f32, color: Color| {
        container(space().width(width).height(4)).style(move |_| style::fill(color, 2.0))
    };
    let lines = column![
        bar(44.0, style::alpha(look.text, 0.8)),
        bar(70.0, style::alpha(look.muted, 0.6)),
        bar(56.0, style::alpha(look.muted, 0.6))
    ]
    .spacing(6);
    let pane = container(lines)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(10)
        .style(move |_| container::Style {
            border: Border {
                color: look.accent,
                width: 2.0,
                radius: 6.0.into(),
            },
            ..style::fill(look.card, 6.0)
        });
    let dock = container(space().width(6).height(Length::Fill))
        .style(move |_| style::fill(style::alpha(look.muted, 0.45), 3.0));
    let scene_bg = match look.kind {
        style::ThemeKind::Gold => Color::from_rgb8(0x14, 0x10, 0x0b),
        _ if look.dark => Color::from_rgb8(0x18, 0x18, 0x1c),
        _ => style::alpha(look.block, 1.0),
    };
    let scene = container(row![dock, pane].spacing(6))
        .width(176)
        .height(96)
        .padding(8)
        .style(move |_| style::fill(scene_bg, 8.0));
    let font = if chosen {
        style::semibold()
    } else {
        style::medium()
    };
    let label = text(name).size(13).font(font).color(palette.text);
    let tile = column![scene, label].spacing(8).align_x(Alignment::Center);
    button(tile)
        .padding(8)
        .on_press(Message::Change(Change::Theme(theme)))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (line, width) = match (chosen, hovered) {
                (true, _) => (palette.accent, 2.0),
                (false, true) => (palette.muted, 1.0),
                (false, false) => (palette.rim, 1.0),
            };
            button::Style {
                border: Border {
                    color: line,
                    width,
                    radius: 12.0.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

/// The choice that leaves the accent to the theme.
pub(super) fn usual_accent<'a>(
    color: Color,
    chosen: bool,
    locked: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let dot = container(space().width(14).height(14)).style(move |_| style::fill(color, 7.0));
    let name = text("Celle du thème")
        .size(13)
        .font(style::medium())
        .color(palette.text);
    let line = row![dot, name].spacing(8).align_y(Alignment::Center);
    button(container(line).center_y(Length::Fill))
        .height(30)
        .padding(Padding::from([0.0, 12.0]))
        .on_press_maybe((!locked).then_some(Message::Change(Change::Accent(None))))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let line = match (chosen, hovered) {
                (true, _) => palette.accent,
                (false, true) => palette.muted,
                (false, false) => palette.rim,
            };
            button::Style {
                background: Some(palette.card.into()),
                border: Border {
                    color: line,
                    width: if chosen { 2.0 } else { 1.0 },
                    radius: 15.0.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

/// A color to choose as the accent.
pub(super) fn swatch<'a>(
    color: Color,
    chosen: bool,
    change: Option<Change>,
    palette: Palette,
) -> Element<'a, Message> {
    let mark: Element<'a, Message> = if chosen {
        glyph(Glyph::Check, 16.0, Color::WHITE)
    } else {
        space().into()
    };
    button(container(mark).center(Length::Fill))
        .width(30)
        .height(30)
        .padding(0)
        .on_press_maybe(change.map(Message::Change))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let line = if chosen || hovered {
                palette.text
            } else {
                Color::TRANSPARENT
            };
            button::Style {
                background: Some(color.into()),
                border: Border {
                    color: line,
                    width: 2.0,
                    radius: 15.0.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn api_token_control<'a>(
    placeholder: &'a str,
    input: &'a str,
    saved: &'a str,
    visible: bool,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Message,
    on_toggle_visible: Message,
    clear_message: Message,
    palette: Palette,
) -> Element<'a, Message> {
    let dirty = input.trim() != saved;
    let field = text_input(placeholder, input)
        .on_input(on_input)
        .on_submit(on_submit.clone())
        .secure(!visible)
        .size(13)
        .font(style::medium())
        .width(220)
        .padding(Padding::from([7.0, 10.0]))
        .style(move |_, status| {
            let line = style::field_line(palette, status, palette.rim);
            style::field(palette, line, 1.0, 8.0)
        });
    let reveal_btn = button(
        text(if visible { "Masquer" } else { "Afficher" })
            .size(12)
            .font(style::medium())
            .color(palette.text),
    )
    .padding(Padding::from([6.0, 10.0]))
    .on_press(on_toggle_visible)
    .style(style::tinted(palette.card, palette.hover, 6.0));
    let mut control = row![field, reveal_btn]
        .spacing(6)
        .align_y(Alignment::Center);
    if dirty {
        let save_btn = button(
            text("Enregistrer")
                .size(12)
                .font(style::medium())
                .color(palette.active_text()),
        )
        .padding(Padding::from([6.0, 12.0]))
        .on_press(on_submit)
        .style(style::tinted(palette.accent, palette.accent, 6.0));
        let save_btn = if palette.metal.is_some() {
            save_btn.style(style::active_button(palette, 6.0))
        } else {
            save_btn
        };
        control = control.push(shine::button(save_btn, palette, 6.0, true));
    } else if !saved.is_empty() {
        let clear_btn = button(
            text("Effacer")
                .size(12)
                .font(style::medium())
                .color(palette.muted),
        )
        .padding(Padding::from([6.0, 10.0]))
        .on_press(clear_message)
        .style(style::tinted(palette.card, palette.hover, 6.0));
        control = control.push(clear_btn);
    }
    control.into()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn service_token_section<'a>(
    title: &'static str,
    detail: &'static str,
    placeholder: &'a str,
    input: &'a str,
    saved: &'a str,
    visible: bool,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Message,
    on_toggle_visible: Message,
    clear_message: Message,
    palette: Palette,
) -> Element<'a, Message> {
    let control = api_token_control(
        placeholder,
        input,
        saved,
        visible,
        on_input,
        on_submit,
        on_toggle_visible,
        clear_message,
        palette,
    );
    section(
        title,
        card(
            vec![setting("Clé API", detail, None, control, palette)],
            palette,
        ),
        palette,
    )
}

pub(super) fn external_services<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    use coquille_ui::secrets::Token;

    let home_card = service_token_section(
        "Kama-Home",
        "Clé d’accès au calendrier de l’horloge et aux tâches de Vie quotidienne (Entrée pour valider).",
        "kama_…",
        &app.tasks_token_input,
        app.tokens.as_deref(Token::Tasks).unwrap_or(""),
        app.tasks_token_visible,
        Message::TasksTokenChanged,
        Message::TasksTokenSubmit,
        Message::TasksTokenToggleVisible,
        Message::ClearToken(Token::Tasks),
        palette,
    );
    let foundry_card = service_token_section(
        "Kama-Foundry",
        "Clé d’accès aux tickets des projets (Entrée pour valider).",
        "kma_…",
        &app.foundry_token_input,
        app.tokens.as_deref(Token::Foundry).unwrap_or(""),
        app.foundry_token_visible,
        Message::FoundryTokenChanged,
        Message::FoundryTokenSubmit,
        Message::FoundryTokenToggleVisible,
        Message::ClearToken(Token::Foundry),
        palette,
    );
    let storage_note = if cfg!(target_os = "linux") {
        "Les clés API sont enregistrées chiffrées dans le trousseau de la session \
         (coquille-keyring), et non en clair dans config.toml."
    } else {
        "Sous Windows, les clés API sont enregistrées dans config.toml."
    };
    let note = text(storage_note).size(12).color(palette.muted);
    column![home_card, foundry_card, note].spacing(18).into()
}
