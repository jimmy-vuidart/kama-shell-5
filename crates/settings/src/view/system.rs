//! The « Applications par défaut », « Système » and « Écran de connexion »
//! pages.

use super::*;
use iced::widget::column;

pub(super) fn default_apps<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let build_rows = |categories: &[DefaultCategory]| -> Vec<Element<'a, Message>> {
        categories
            .iter()
            .map(|&cat| {
                let choices = app.default_apps.choices(cat);
                let chosen = app.default_apps.selected(cat);
                let control: Element<'a, Message> = if choices.is_empty() {
                    text("Aucune application détectée")
                        .size(12.5)
                        .color(palette.muted)
                        .into()
                } else {
                    picker(
                        choices,
                        chosen,
                        move |choice| Message::DefaultApp(cat, choice),
                        280.0,
                        palette,
                    )
                };
                setting(cat.label(), cat.detail(), None, control, palette)
            })
            .collect()
    };

    let mut desktop_rows = build_rows(&DefaultCategory::DESKTOP);
    let installed = |name: &str| app.terminals.contains(&name);
    let terminals = model::terminals(installed, app.file.terminal.as_deref());
    let terminal = model::chosen(&terminals, app.file.terminal.as_deref());
    desktop_rows.push(setting(
        "Terminal",
        "Ouvert par Super+Entrée et depuis « Ouvrir dans le terminal ».",
        None,
        picker(terminals, terminal, Message::Terminal, 280.0, palette),
        palette,
    ));

    let media_rows = build_rows(&DefaultCategory::MEDIA);
    let mimeapps = defaults::short_mimeapps_path(&app.default_apps.mimeapps_path);
    let note = text(format!(
        "Les associations d'applications sont enregistrées aussitôt dans {mimeapps}."
    ))
    .size(12)
    .color(palette.muted);

    column![
        section("Bureau et web", card(desktop_rows, palette), palette),
        section("Médias et documents", card(media_rows, palette), palette),
        note,
    ]
    .spacing(18)
    .into()
}

pub(super) fn system<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let file = &app.file;
    let layouts = app.layouts.layouts(file.keyboard_layout.as_deref());
    let layout = model::chosen(&layouts, file.keyboard_layout.as_deref());
    let mut keyboard = vec![setting(
        "Disposition",
        "Sans choix, celle que le système donne au clavier.",
        None,
        picker(layouts, layout, Message::Layout, 280.0, palette),
        palette,
    )];
    if let Some(name) = &file.keyboard_layout {
        let variants = app.layouts.variants(name, file.keyboard_variant.as_deref());
        let variant = model::chosen(&variants, file.keyboard_variant.as_deref());
        keyboard.push(setting(
            "Variante",
            "",
            None,
            picker(variants, variant, Message::Variant, 280.0, palette),
            palette,
        ));
    }

    let idle_secs = file.idle_screen_off_secs();
    let idle_choices = model::idle_screen_off_choices(idle_secs);
    let idle_choice = model::idle_screen_off_choice(&idle_choices, idle_secs);
    let mut power = vec![
        setting(
            "Extinction des écrans",
            "Éteint les écrans après une période d'inactivité (une vidéo ou un jeu ancré empêche \
             leur extinction).",
            None,
            picker(
                idle_choices,
                idle_choice,
                Message::IdleScreenOff,
                200.0,
                palette,
            ),
            palette,
        ),
        setting(
            "Réveil au mouvement de la souris",
            "Rallume les écrans dès que la souris bouge ; désactivé, seuls le clavier, les clics \
             et la molette les réveillent.",
            None,
            switch(
                file.idle_wake_on_motion(),
                |on| Message::Change(Change::IdleWakeOnMotion(on)),
                palette,
            ),
            palette,
        ),
    ];

    if !cfg!(windows) {
        let status = match app.snapshot.as_ref() {
            Some(snapshot) => snapshot.locker.as_deref().map_or_else(
                || {
                    "Aucun verrouilleur détecté. Installez swaylock ou configurez lock_command."
                        .to_owned()
                },
                |locker| format!("Commande sélectionnée : {locker}"),
            ),
            None => "Connectez-vous à une session Coquille pour vérifier la commande.".to_owned(),
        };
        power.push(setting(
            "Verrouillage de la session",
            "Super+L, le bouton Verrouiller et la veille de la machine utilisent cette commande.",
            None,
            text(status).size(12.5).color(palette.muted),
            palette,
        ));
    }

    let installed = |name: &str| app.terminals.contains(&name);
    let terminals = model::terminals(installed, file.terminal.as_deref());
    let terminal = model::chosen(&terminals, file.terminal.as_deref());
    let applications = vec![
        setting(
            "Terminal",
            "Celui qu'ouvre Super+Entrée.",
            None,
            picker(terminals, terminal, Message::Terminal, 280.0, palette),
            palette,
        ),
        setting(
            "Applications X11 (XWayland)",
            "Beaucoup de jeux en ont besoin, par Steam et Proton.",
            Some("Au prochain démarrage"),
            switch(
                file.xwayland(),
                |on| Message::Change(Change::Xwayland(on)),
                palette,
            ),
            palette,
        ),
    ];

    let path = model::short_path(&app.options.config, std::env::var_os("HOME").as_deref());
    let file_note = column![
        text(format!("Ces réglages sont enregistrés dans {path}"))
            .size(12)
            .color(palette.muted),
        text(
            "Les favoris du dock et la taille de son lanceur se règlent à la souris, dans le dock."
        )
        .size(12)
        .color(palette.muted)
    ]
    .spacing(4);
    column![
        section("Clavier", card(keyboard, palette), palette),
        section("Écran de connexion", login_screen(app, palette), palette),
        section("Énergie", card(power, palette), palette),
        section("Applications", card(applications, palette), palette),
        file_note
    ]
    .spacing(18)
    .into()
}

/// The automatic login of the login screen of coquille (greetd).
pub(super) fn login_screen<'a>(app: &'a App, palette: Palette) -> Element<'a, Message> {
    let login = &app.login;
    if !login.installed {
        let note = text(
            "L'écran de connexion de coquille (greetd) n'est pas installé : \
             scripts/install.sh --greeter.",
        )
        .size(13)
        .color(palette.muted);
        return card(vec![note.into()], palette);
    }
    let on = login.on_for(&crate::login::user());
    // A second change waits for the first: `App::set_autologin`.
    let toggle = switch(on, Message::Autologin, palette);
    let mut rows = vec![setting(
        "Connexion automatique",
        "Ouvre la session au démarrage, sans demander le mot de passe. Le changer demande \
         celui d'un administrateur.",
        None,
        toggle,
        palette,
    )];
    if on {
        let choices: Vec<Choice> = login
            .sessions
            .iter()
            .map(|session| Choice::new(&session.id, session.label(&login.sessions)))
            .collect();
        let chosen = model::chosen(&choices, login.session().map(|s| s.id.as_str()));
        rows.push(setting(
            "Session ouverte",
            "",
            None,
            picker(choices, chosen, Message::AutologinSession, 280.0, palette),
            palette,
        ));
    }
    if let Some(error) = &app.login_error {
        rows.push(text(error.as_str()).size(13).color(style::DANGER).into());
    }
    card(rows, palette)
}
