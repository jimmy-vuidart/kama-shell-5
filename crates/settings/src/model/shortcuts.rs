//! The keyboard shortcuts listed on their page.

/// A group of keyboard shortcuts shown on the shortcuts page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutGroup {
    pub title: &'static str,
    pub entries: &'static [ShortcutEntry],
}

/// A single keyboard shortcut and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutEntry {
    pub title: &'static str,
    pub detail: &'static str,
    /// The keys or chord to press, shown as keycaps separated by `+`.
    pub keys: &'static [&'static str],
}

/// The keyboard shortcuts and modifier gestures of the shell, grouped by section.
pub const SHORTCUT_GROUPS: [ShortcutGroup; 4] = [
    ShortcutGroup {
        title: "Lanceur et applications",
        entries: &[
            ShortcutEntry {
                title: "Lanceur",
                detail: "Ouvre ou ferme le lanceur par-dessus la fenêtre de l'écran (Page suiv./préc. pour tourner les pages, Échap pour fermer).",
                keys: &["Super"],
            },
            ShortcutEntry {
                title: "Terminal",
                detail: "Ouvre le terminal choisi dans la page Système.",
                keys: &["Super", "Entrée"],
            },
            ShortcutEntry {
                title: "Paramètres",
                detail: "Ouvre cette fenêtre de paramètres.",
                keys: &["Super", "S"],
            },
            ShortcutEntry {
                title: "Capture d'écran",
                detail: "Sélectionne une région de l'écran à capturer (Échap pour annuler).",
                keys: &["Impr. écran"],
            },
        ],
    },
    ShortcutGroup {
        title: "Fenêtres et navigation",
        entries: &[
            ShortcutEntry {
                title: "Fenêtre suivante",
                detail: "Ouvre le sélecteur de fenêtres dans l'ordre d'utilisation (flèches pour choisir, Échap pour annuler).",
                keys: &["Alt", "Tab"],
            },
            ShortcutEntry {
                title: "Fenêtre précédente",
                detail: "Recule dans le sélecteur de fenêtres.",
                keys: &["Alt", "Maj", "Tab"],
            },
            ShortcutEntry {
                title: "Restaurer une fenêtre réduite",
                detail: "Ramène la dernière fenêtre qui a été réduite.",
                keys: &["Super", "R"],
            },
        ],
    },
    ShortcutGroup {
        title: "Mode jeu",
        entries: &[
            ShortcutEntry {
                title: "Quitter le plein écran",
                detail: "Remet le jeu ancré en fenêtre.",
                keys: &["Super", "Échap"],
            },
            ShortcutEntry {
                title: "Libérer le pointeur",
                detail: "Libère le curseur retenu par le jeu et ouvre le lanceur jusqu'au prochain clic dans le jeu.",
                keys: &["Super"],
            },
        ],
    },
    ShortcutGroup {
        title: "Matériel et session",
        entries: &[
            ShortcutEntry {
                title: "Luminosité de l'écran",
                detail: "Augmente ou diminue la luminosité sur un portable, même en jeu.",
                keys: &["Luminosité −/+"],
            },
            ShortcutEntry {
                title: "Volume",
                detail: "Monte ou baisse le son de 5 %, même en jeu ; maintenir la touche répète.",
                keys: &["Volume −/+"],
            },
            ShortcutEntry {
                title: "Couper le son",
                detail: "Coupe ou rétablit le son de la sortie audio.",
                keys: &["Muet"],
            },
            ShortcutEntry {
                title: "Couper le micro",
                detail: "Coupe ou rétablit le microphone par défaut.",
                keys: &["Micro muet"],
            },
            ShortcutEntry {
                title: "Lecture / pause",
                detail: "Lance ou met en pause le lecteur en cours (musique, vidéo).",
                keys: &["Lecture/Pause"],
            },
            ShortcutEntry {
                title: "Piste suivante ou précédente",
                detail: "Passe à la piste suivante ou revient à la précédente.",
                keys: &["Préc./Suiv."],
            },
            ShortcutEntry {
                title: "Arrêter la lecture",
                detail: "Arrête le lecteur en cours.",
                keys: &["Stop"],
            },
            ShortcutEntry {
                title: "Verrouiller la session",
                detail: "Lance l'écran de verrouillage configuré (hyprlock ou swaylock par défaut).",
                keys: &["Super", "L"],
            },
            ShortcutEntry {
                title: "Quitter la session",
                detail: "Ferme coquille et met fin à la session graphique.",
                keys: &["Super", "Maj", "E"],
            },
            ShortcutEntry {
                title: "Quitter la session (secours)",
                detail: "Arrête coquille même si la touche Super ne répond pas.",
                keys: &["Ctrl", "Alt", "Retour arrière"],
            },
            ShortcutEntry {
                title: "Changer de console virtuelle",
                detail: "Bascule vers un autre terminal système (VT 1 à 12).",
                keys: &["Ctrl", "Alt", "F1…F12"],
            },
        ],
    },
];
