# Plan : thème « Or métallique » (`gold`)

**État (29 novembre 2026) : réalisé**, étapes 1 à 8. Le comportement fait
foi dans `docs/conception/specification.md` (« Apparence ») ; ce plan reste
pour l'historique de ses choix. Reste à éprouver sur le matériel (session
réelle) : la lumière du verre liquide et le coût du redessin au survol.

Source : `specification_design_coquille.md` (§2.2 jetons, §3 brillance,
§4 ambiance) et le prototype `coquille_desktop_shell.html`.

## Périmètre

- **Dans le périmètre** : un troisième thème `gold` à côté de `light` et
  `dark`, sélectionnable dans « Paramètres » et dans `config.toml`
  (`theme = "gold"`). Pour les applis (GTK, libadwaita, Qt, portails,
  icônes Reversal), c'est un thème **sombre**.
- Les **matières** du design : couleurs, verre fumé, liserés or, brillance
  spéculaire qui suit la souris, surfaces actives en or brossé avec texte
  sombre, fond d'écran obsidienne.
- **Hors périmètre** : la §5 de la spec (barre latérale avec horloge,
  tableau de bord, capsule scindée, popovers, suppression du bloc IA), car
  la règle cardinale l'interdit : une refonte change les matières, jamais
  les dispositions. Le thème `hyperdrive` est hors périmètre aussi, mais la
  structure prévue ci-dessous l'accueillera sans refonte.
- Light et dark ne changent pas du tout : les jetons « métal » sont
  optionnels et absents pour eux. `light` reste le thème par défaut.
- Seul changement de disposition, demandé : la bascule « Thème sombre »
  quitte le centre de contrôle. Le thème se choisit dans « Paramètres »
  uniquement.
- En gold, l'or s'impose : le sélecteur d'accent de « Paramètres » est grisé
  et `accent` (s'il est réglé) est ignoré tant que gold est actif. Il
  s'applique de nouveau en light et en dark.
- Gold a son propre thème GTK (GTK 3, GTK 4 / libadwaita, et Qt par gtk3),
  teinté or et obsidienne.

## Écarts assumés par rapport à la spec

| Spec | Ici | Pourquoi |
|---|---|---|
| `--panel-shadow` à 0,56, `--active-shadow` à 0,28 | plafonnées à 0,18 | règle des alphas (masque du flou `smoothstep(0.2, 0.4)`), testée dans `theme` |
| halo `--bloom-color` en dégradé radial | omis (ou dégradé linéaire vertical s'il manque à l'œil) | iced n'a pas de dégradé radial ; à 0,032 d'alpha, on le voit à peine |
| stries du métal brossé (`repeating-linear-gradient` à 0,028) | omises : seul le dégradé 135° `#b5852a → #cf9f3e → #b5852a` reste | iced n'a pas de dégradé répété ; invisible à cet alpha |
| liseré de 2 px arrondi par `overflow: hidden` | liseré en retrait du rayon à chaque bout | iced ne rogne pas un enfant à un rectangle arrondi ; les bouts sont en `border-dim`, la différence ne se voit pas |
| brillance qui suit la souris sur les barres de titre et les capsules | brillance fixe à 24 % | elles sont peintes par tiny-skia en pixmap : repeindre à chaque mouvement coûterait trop cher |
| orbes animés (24 s, 30 s, 27 s) | fond d'écran fixe | une animation continue redessine l'écran sans fin, à l'opposé du travail de performance (et du jeu) |
| JS `requestAnimationFrame` avec `LERP = 0.16` par image | même lissage, rapporté au temps (`1 - 0.84^(dt·60)`) | sinon il irait 2,4 fois plus vite à 144 Hz qu'à 60 Hz |

`prefers-reduced-motion` devient `[animations] enabled = false` : la
brillance reste alors à 24 %.

## Correspondance des jetons

`Tokens` (crate `theme`) pour `ThemeKind::Gold` :

| Champ `Tokens` | Jeton CSS | Valeur |
|---|---|---|
| `backdrop` | `--bg-base` | `#0b0907` |
| `glass` / `titlebar` | `--panel-bg` | `rgba(22, 18, 13, 0.74)` |
| `glass_strong` | `--popover-bg` | `rgba(22, 18, 13, 0.92)` |
| `glass_clear` | (aucun) | proposition `rgba(22, 18, 13, 0.30)` |
| `rim` | `--border-rest` | `rgba(212, 164, 66, 0.28)` |
| `rim_bright` | `--border-mid` | `rgba(212, 164, 66, 0.62)` |
| `card` | `--tile-bg` | `rgba(255, 243, 196, 0.06)` |
| `hover` / `button_hover` | `--tile-hover-bg` | `rgba(255, 243, 196, 0.105)` |
| `separator` | `--border-soft` | `rgba(255, 243, 196, 0.13)` |
| `text` | `--text-main` | `#fbf7ef` |
| `muted` | `--text-muted` | `rgba(202, 186, 156, 0.70)` |
| `shadow` | (`--panel-shadow` plafonnée) | `rgba(0, 0, 0, 0.18)` |
| `scrim` | (aucun) | `rgba(11, 9, 7, 0.18)` |
| `accent` | `--accent` | `#f5c96a` |
| `surface` | `--panel-bg` aplati, opaque | `#16120d` |
| `disabled` | (aucun) | ~`#5a5040` |
| `close_hover` | `DANGER` | inchangé |

Nouveau : `Tokens::metal: Option<Metal>`, `None` pour light et dark :

```rust
pub struct Metal {
    pub text_secondary: Color,    // --text-secondary
    pub border_dim: Color,        // --border-dim
    pub border_mid: Color,        // --border-mid
    pub shine_peak: Color,        // --shine-peak
    pub bloom: Color,             // --bloom-color
    pub btn_shine_edge: Color,    // --btn-shine-edge
    pub btn_shine_core: Color,    // --btn-shine-core
    pub active_shine_core: Color, // --active-shine-core
    pub active_base: [Color; 2],  // dégradé 135° : bord, milieu
    pub active_text: Color,       // #141009
    pub active_sub: Color,
    pub active_border: Color,
    pub accent_soft: Color,       // halo de focus
}
```

Ajouter aussi `Tokens::on_accent` (texte posé sur l'accent), qui vaut
`WHITE` pour light et dark et `#141009` pour gold.

## Étapes

Chaque étape laisse la CI verte et fait l'objet de son propre commit.

### 1. Fondations : `gold` existe partout et se comporte en thème sombre

À la fin de cette étape, on peut choisir `gold` et tout fonctionne avec des
couleurs plates (sans brillance).

1. `crates/theme` : ajouter `ThemeKind::Gold`, `ThemeKind::is_dark()`
   (vrai pour `Dark` et `Gold`), les jetons gold, `Metal` et `on_accent`.
   Tests :
   - la règle des alphas pour **tous** les thèmes (boucle sur un
     `ThemeKind::ALL`) ;
   - un contraste `active_text` sur `active_base` ≥ 7:1 ;
   - `metal` absent pour light et dark.
2. `crates/ipc` : `ThemeName::Gold` (`"gold"` en JSON) et
   `ThemeName::is_dark()`. Vérifier si le canal porte une version
   (ticket 16) : tous les programmes sont installés ensemble, mais un ancien
   dock ne doit pas planter sur `"gold"`.
3. `crates/config` (`settings.rs`) : lire et écrire `"gold"`. Tests de
   l'aller-retour et du test « tout réglage écrit est accepté par le
   compositeur ».
4. `crates/compositor` :
   - `theme.rs` : `ThemeKind::Gold` (CLI `--theme gold` par `ValueEnum`,
     serde lowercase) ;
   - `config.rs` ;
   - les `From` de `ipc.rs`.
5. **Inventaire des tests clair/sombre** : environ 50 occurrences dans
   22 fichiers (`grep "ThemeKind::Dark\|ThemeName::Dark\|palette.dark"`).
   Tout ce qui demande en fait « sombre ? » passe par `is_dark()`. Les cas
   connus :
   - icônes Reversal (`apps/reversal.rs`, `dock/ui/icons.rs`,
     `decoration/icons.rs`) ;
   - `apps/appearance.rs` (`color-scheme` prefer-dark, `gtk-theme`) et
     `app_theme.rs` ;
   - `iced::Theme::Dark` dans `settings`, `files` et `polkit` ;
   - `render/scene.rs:1134` (force du spéculaire) : une valeur à part pour
     gold ;
   - `wallpaper.rs` : préfixes `gold-`, puis `glass-dark-`, puis `glass-` ;
   - `files/view/overlays.rs` et `dock/ui/controls.rs`.
6. **Retirer la bascule « Thème sombre »** du centre de contrôle :
   - la tuile dans `dock/src/ui/controls.rs:242` (il reste cinq tuiles :
     Réseau, Bluetooth, Ne pas déranger, Éclairage nocturne, Syncthing) ;
   - `Toggle::DarkTheme` et sa branche dans `dock/src/app.rs:3220` ;
   - `dock::config::with_theme` et ses tests, si plus rien ne s'en sert ;
   - `Glyph::Contrast` dans `ui/src/glyph.rs`, s'il n'a plus d'usage ;
   - la ligne correspondante de `docs/conception/dock.md:79` et de
     `crates/dock/README.md` si elle y est.

   Cette étape peut passer en premier, en commit séparé.
7. `settings/src/view.rs` : troisième tuile `theme_tile(ThemeName::Gold,
   "Or métallique", …)` ; son aperçu prend la `Palette` gold. En gold, les
   pastilles d'accent et le champ `#rrggbb` sont grisés, avec un mot qui
   explique pourquoi (« L'or est l'accent de ce thème. »). L'accent enregistré
   n'est pas effacé.
8. Ignorer `accent` en gold partout où il est lu : `Theme::with_accent`
   (compositeur), `Palette::new` (iced), `AppAppearance` (applis),
   choix de la variante Reversal. Le plus simple : une seule fonction pure
   `effective_accent(kind, configured) -> Color` dans `crates/theme`,
   testée.
9. `config/config.toml` : commentaire `theme = "light" | "dark" | "gold"`
   (défaut inchangé : `light`), et note sur `accent` ignoré en gold.

### 2. Palette iced et surfaces actives en or

1. `crates/ui/src/style.rs` : `Palette` reçoit `on_accent`,
   `text_secondary` et `metal: Option<…>`, converti en couleurs iced.
2. Remplacer les 22 `Color::WHITE` posés sur un fond d'accent (dock, files,
   settings, `ui`) par `palette.on_accent`. C'est le contraste `#141009`
   exigé sur l'or.
3. Ajouter des aides communes :
   - `style::active_fill(palette) -> Background` : dégradé linéaire 135° à
     3 arrêts en gold, `accent` plat ailleurs ;
   - `style::active_border(palette)` ;
   - `style::focus_ring(palette)` : `accent_soft`, 3 px.
4. Les brancher là où un élément est « actif » ou « sélectionné » : tuiles
   allumées du centre de contrôle, sortie audio choisie, entrée de
   navigation de « Paramètres », sélection de `files`, boutons principaux de
   `keyring` et `polkit`.

### 3. Widget `ui::shine` : la brillance qui suit la souris

Il est commun à tous les programmes iced. Il enveloppe un contenu et
dessine les couches de la §3.2 par-dessus. Il ne fait rien si
`palette.metal` est `None`.

- **Maths pures** dans un module testé :
  - `target(cursor_x, bounds) = clamp(4, 96, …)`, ou 24 hors du
    rectangle ;
  - `step(current, target, dt)` : lissage rapporté au temps ;
  - `settled(current, target, hovered)` : arrêt à 0,05 près, puis valeur
    exacte.
- **État** dans l'arbre du widget (l'équivalent de la `WeakMap`). Les
  éléments ajoutés ou retirés (notifications, popovers) marchent donc sans
  rien enregistrer.
- **Événements** : le curseur entre ou bouge (cible calculée), le curseur
  sort de la fenêtre ou la fenêtre perd le focus (retour à 24 %).
  `shell.request_redraw()` tant que la valeur bouge, rien une fois posée.
- **Variantes** (`Shine::panel`, `::section`, `::button`, `::active`) :

  | Variante | Liseré du haut | Étalement | Autre couche |
  |---|---|---|---|
  | `panel` | 2 px | ±22 % | aucune |
  | `section` | 2 px, opacité 0,92 | ±24 % | aucune |
  | `button` | 1,5 px, opacité 0,85 | ±26 % | reflet diagonal 108° à 5 arrêts sur tout le corps |
  | `active` | aucun | ±26 % | un **seul** faisceau 108° sur le fond `active_fill`, rien d'autre (aucune double brillance) |

  Chaque couche est un `Gradient::Linear` (≤ 8 arrêts, ici 3 à 5) dans un
  `stack!`, au-dessus du fond et sous le contenu.
- `animations.enabled = false` : la brillance reste fixe à 24 %.

### 4. Application dans les programmes iced

- **dock** :
  - `panel` : tiroir, centre de contrôle, mixeur, menus (`glass_strong`),
    menu de la zone de notification, OSD ;
  - `section` : cartes de notifications (toasts et historique), blocs du
    centre de contrôle ;
  - `button` ou `active` : tuiles et boutons ;
  - mode spatial (`ui/spatial/`) : mêmes règles.

  La barre et les toasts sont en verre liquide : voir l'étape 5.
- **settings** : panneaux de la fenêtre, cartes en `section`, boutons,
  entrée de navigation choisie en `active`.
- **files**, **keyring**, **polkit** : boutons et sélection ; panneaux en
  `panel` seulement s'ils en ont.
- Vérifier, captures à l'appui, que les métriques ne bougent pas : les
  couches sont des superpositions sans taille propre.

### 5. Compositeur

1. `Theme` (compositeur) reçoit `metal` et `on_accent`.
2. `decoration/paint.rs` (tiny-skia) :
   - barre de titre : liseré or de 2 px en haut, dégradé
     `border_dim → border_mid → shine_peak (24 %) → border_mid → border_dim`
     (tiny-skia sait faire les dégradés linéaires) ;
   - capsule affichée : même liseré ;
   - sélection du sélecteur Alt+Tab : `active_base` et texte `on_accent` ;
   - l'anneau d'accent reste uni, 2 px, or.
3. **Verre liquide** (`glass.frag`, `liquid_uniform`) : nouveaux uniformes
   pour la couleur du spéculaire (`shine_peak`, et `border_mid` sur le
   bord) et sa position horizontale (0–1, 0,24 au repos). En gold, la
   position suit le pointeur quand il survole une vitre du dock :
   - l'état vit côté compositeur, lissé dans la boucle d'animation ;
   - on n'endommage que l'élément de verre concerné ;
   - rien sur un écran ancré ;
   - light et dark gardent leur reflet blanc du haut à gauche (couleur
     blanche, position fixe), à l'identique.

   Penser aux caches par vue (`render/per_view.rs`).
4. `--probe` après coup n'est pas nécessaire (aucun changement du backend
   matériel), mais le rendu GL demande les précautions habituelles.

### 6. Thème GTK « Coquille Or » pour les applis tierces

Côté système, gold est sombre : `color-scheme` prefer-dark et icônes
`Reversal-*-dark`, déjà traités par `is_dark()` à l'étape 1. L'accent GNOME
le plus proche de `#f5c96a` (`nearest_gnome_accent_name`, sans doute
`yellow`) et la variante Reversal la plus proche suivent d'eux-mêmes.

Il lui faut en plus son propre thème GTK, teinté or et obsidienne :

- **GTK 4 / libadwaita** (`theme/gtk4.rs`, `apps::sync_gtk4_theme`) : en
  gold, le bloc `@media (prefers-color-scheme: dark)` du CSS généré est
  rendu avec les jetons gold au lieu des jetons dark :
  - fonds obsidienne chauds (`window_bg`, `view_bg`, `headerbar_bg`,
    `sidebar_bg`, `popover_bg`, `card_bg`) ;
  - accent `#f5c96a`, `accent_fg_color` `#141009` (texte sombre sur les
    boutons suggérés et les sélections) ;
  - liserés `border-rest` et séparateurs `border-soft`.

  Pour cela, `Gtk4Options` reçoit le thème sombre voulu (`Dark` ou `Gold`) ;
  le bloc clair ne change pas. Le CSS est régénéré à chaque changement de
  thème, comme il l'est déjà à chaque changement d'accent.
- **GTK 3** : un vrai thème installé par la session,
  `$XDG_DATA_HOME/themes/Coquille-Gold/gtk-3.0/gtk.css`, généré lui aussi
  depuis les jetons (nouveau `theme/gtk3.rs`) :
  - `@import` du thème Adwaita sombre intégré à GTK 3
    (`resource:///org/gtk/libgtk/theme/Adwaita/gtk-contained-dark.css`) ;
  - puis les `@define-color` d'Adwaita redéfinis aux couleurs gold
    (`theme_bg_color`, `theme_fg_color`, `theme_base_color`,
    `theme_selected_bg_color`, `theme_selected_fg_color`, `borders`…).

  En gold, `gtk_theme_for` choisit `Coquille-Gold` (au lieu
  d'`Adwaita-dark`) pour `gtk-theme` et `settings.ini`. Les applis GTK 3 en
  cours suivent le changement.
- **Qt** suit par la plateforme gtk3, qui lit la palette du thème GTK 3.
- **Sortie de session** : le garde de démarrage XDG (`NotShowIn=coquille;`)
  qui retire déjà l'import GTK 4 doit aussi remettre `gtk-theme` à
  `Adwaita-dark` s'il vaut `Coquille-Gold`. Sinon GNOME ou Plasma
  hériteraient du thème or. Le dossier du thème peut rester, il ne gêne pas.
- Tests :
  - le CSS GTK 4 en gold contient l'accent or et `#141009` ;
  - le CSS GTK 3 redéfinit chaque couleur attendue ;
  - `gtk_theme_for` choisit `Coquille-Gold` en gold ;
  - le garde rétablit `Adwaita-dark`.

### 7. Fond d'écran obsidienne

*Remplacé ensuite à ta demande : la scène des fonds clair et sombre, en
plaques d'or brossé (voir la spécification).*

`scripts/wallpaper.py` reçoit une variante `gold` :

- dégradé radial `--bg-grad` ;
- trois orbes (`--orb-1..3`) très floutés à leur position de repos ;
- micro-grille de 44 px (`--grid-color`) sous masque radial.

On produit `assets/wallpapers/gold-{1920x1080,3440x1440,3840x2160}.png`.
La grille est en pixels logiques : à 4K (échelle 2), elle passe à 88 px
physiques. Le fond est fixe.

### 8. Documentation et installation

- `docs/conception/specification.md` (« Apparence ») :
  - un troisième thème ;
  - remplacer la ligne « un accent or métallique a été essayé, puis
    abandonné » par la description du thème gold ;
  - la brillance qui suit la souris.
- `docs/maquettes/README.md` : `nouveau_design/` fait référence pour les
  matières du thème gold, pas pour sa §5.
- `docs/conception/dock.md` : centre de contrôle sans bascule de thème.
- READMEs de `crates/dock` et `crates/settings` si leur texte cite les
  deux thèmes ou la bascule.
- `CLAUDE.md` et la ligne « or abandonné » de la spécification ont déjà été
  mis à jour avec ce plan.
- `scripts/install.sh` en fin de tâche (binaires et fonds d'écran).

## Vérification

- `scripts/ci.sh` à chaque étape. Tests ajoutés : jetons gold (alphas,
  contraste), aller-retour de la config, maths du `shine`, choix du fond
  d'écran gold, choix des icônes sombres pour gold.
- Imbriqué :
  - `scripts/debug.sh --mock -- --theme gold --screenshot or.png
    --screenshot-delay 3000`, puis relire la capture ;
  - avec `--debug-input` pour survoler le tiroir, une tuile et une barre de
    titre (la brillance doit avoir glissé) ;
  - `--animation-slowdown` pour voir le retour à 24 % ;
  - mêmes captures en light et dark pour vérifier qu'ils n'ont pas changé.
- Je ne peux pas tester sur le matériel : la brillance du verre liquide et
  le coût du redessin au survol sont à vérifier par toi sur la vraie
  session.

## Choix faits (29 novembre 2026)

1. **Accent** : en gold, l'or s'impose ; le sélecteur d'accent est grisé et
   `accent` est ignoré (étape 1, points 7 et 8).
2. **Bascule « Thème sombre »** : retirée du centre de contrôle et du dock
   (étape 1, point 6).
3. **Applis** : teinte or et obsidienne, avec un thème GTK propre à gold
   (étape 6).
4. **Défaut** : `light` reste le thème par défaut.
