# 36 — Supprimer le mode classique : le mode spatial devient le seul

- **Priorité :** chantier, décidé le 30 novembre 2026 (mode classique jugé obsolète)
- **Nature :** dette, simplification
- **Zone :** toutes les crates sauf `files`, `keyring`, `polkit`, `apps`, `theme`
- **Se vérifie :** par tests, en imbriqué (clair, sombre, or ; dock à gauche et à droite ; un et trois écrans), `--probe`
- **Certitude :** inventaire lu dans le code sur le commit `a705341`

## Constat

Deux modes coexistent, choisis au démarrage par `mode` dans `config.toml`
(`--spatial` pour forcer) :

- **classique** (défaut) : « Centre + compagnons », dispositions par écran
  (`full`, `two-columns`, `three-columns`, `main-side`), colonnes adaptatives,
  onglets, capsules, `Super + glisser` vers les emplacements, séparations
  réglables, habitudes par application, barre du dock repliable verticale
  ou horizontale, tiroir redimensionnable ;
- **spatial** : toute fenêtre normale maximisée bord à bord, dialogues
  flottants centrés, téléportation entre écrans (dock ou glisser la barre de
  titre), barre latérale permanente de 56 px, lanceur permanent
  (`coquille-home`) ou en surimpression (`coquille-drawer`).

Le mode spatial est jugé assez avancé : le classique devient obsolète. Il
reste partout dans le code sous forme de branches `is_spatial()` (environ
540 occurrences de `spatial` dans `crates/`) et de modules entiers que le
spatial n'utilise pas. Les deux modes doivent être maintenus ensemble à
chaque changement, et la spécification ne décrit que le classique.

## But

Un seul mode, celui d'aujourd'hui en spatial, **sans changement de
comportement visible** pour qui est déjà en spatial, et sans les
fonctionnalités dont seul le classique se servait. À la fin, le mot
« spatial » disparaît du code (il n'y a plus rien à distinguer).

## Ce que le mode spatial garde (ne pas supprimer)

Lu dans le code, ce que le spatial utilise réellement :

- **Modèle** (`crates/model`) : `Desk` avec, par écran, la pile maximisée
  (`TabStack`, ses onglets parcourus par `Super + Page préc./suiv.`,
  `cycle_tab`), les flottantes (dialogues, fenêtres amenées par-dessus un
  jeu), l'écran ancré, `minimized` / `restore_last`, `focus_order`, `asked`
  (`open_next_on`, menu « Ouvrir sur »), `last_side` et la règle 7,
  `over_game` / `bring`, `opening_screen`, `game_to_release`,
  `move_to_screen`, `screen_drop_zones`, `set_floating_rect` (redimensionner
  un dialogue), `set_own_titlebar`, `Scale`, `OutputInfo`.
- **Compositeur** : barres de titre SSD (réduire + fermer), glisser la
  barre de titre vers un autre écran (`Gesture::MovingScreen`), zones de
  dépôt d'écran floutées et `Échap`, redimensionnement des flottantes, mode
  jeu entier, Alt+Tab (`switcher.rs`), animations d'ouverture / fermeture /
  réduction / déplacement, panneaux `coquille-home` (`Layer::Bottom`) et
  `coquille-controls`, verre liquide, ombres des flottantes.
- **Dock** : `ui/spatial/*`, `model/spatial.rs`, `model/widgets.rs`,
  `backend/tasks.rs` et `backend/foundry.rs`, `ui/controls.rs`,
  `ui/menu.rs`, `ui/tray_menu.rs`, `ui/toasts.rs`, `ui/osd.rs`,
  `ui/opaque.rs`, `ui/icons.rs` ; de `model/drawer.rs` : `fold`,
  `sort_by_name`, `page_count`, `page`, `page_buttons`, `turn_page`,
  `summary`, `search*` ; de `model/bar.rs` : `entries`, `Entry`,
  `launcher_screen`, `menu` / `MenuAction` (sauf `Forget`), `reorder`,
  `pin`, `unpin`, `spatial_indicator`, `spatial_left_click` ; de
  `ui/bar.rs` : `MAX_ICON_SIZE`, `MIN_ICON_SIZE`, `tray_icon_element`.
- **Réglages** : favoris, `icon_size`, `[dock.screens]` (`vertical`,
  `vertical-right`, `off`), `[spatial] tasks_token` / `foundry_token`,
  échelle et connecteur par écran.

## Ce qui part

### Modèle (`crates/model`)

| Quoi | Où | Pourquoi |
|---|---|---|
| Dispositions, colonnes, proportions | `layout.rs` (`LayoutKind`, `Split`, `SlotId`), `proportions.rs`, `Screen::{layout, split, splits, slots, has_room, columns, slot_*, separators, split_at, whole_column}`, `Desk::{set_layout, move_separator, separators, proportions, with_proportions}` | le spatial n'a pas d'emplacements |
| Rangement par glisser | `Desk::{move_to_slot, drop_zones, lift, put_down}`, `DropZone`, `Lifted` | `drop_zones` renvoie vide en spatial ; `lift` / `put_down` ne servent qu'à `Échap` d'un glisser classique (à vérifier pour `MovingScreen`) |
| Capsules | `Desk::capsule_groups`, `CapsuleGroup`, `Metrics::capsule_height`, `Screen::maximized_parts` | vide en spatial |
| Habitudes par application | `memory.rs` (`AppMemory`, `RememberedPlace`), `Desk::{with_memory, memory, forget_app, remember, remembered_target, put_back}`, `Target` | le spatial ne les lit jamais (`!self.spatial` dans `open_window`) — voir décision 1 |
| Maximiser / restaurer | `Desk::{maximize, unmaximize, toggle_maximized}`, `restore`, `Origin`, `Screen::covered` | tout est déjà maximisé ; voir décision 3 pour les dialogues |
| Le drapeau lui-même | `Desk::{with_spatial, is_spatial}`, champ `spatial` | un seul mode |

Ce qui reste de `Screen` : l'écran, sa pile de fenêtres (aujourd'hui
« maximisée », à renommer), ses flottantes, son ancrage. `StackId` se réduit
à l'écran. `Metrics` garde `titlebar_height`, `corner_radius`, `gap` (marge
des flottantes) ; `ring_width` n'est pas utilisé en spatial (décision 4).

`desk/tests.rs` (3 087 lignes) : la plupart des tests portent sur le
classique. Les règles qui survivent (règle 7, fenêtre ouverte par le jeu,
`bring`, `opening_screen`, `game_to_release`, réduction, téléportation,
zones de dépôt d'écran, dialogues centrés) doivent garder un test, réécrit
sans `with_spatial(true)`. Les autres partent avec leur code.

### Compositeur (`crates/compositor`)

| Quoi | Où |
|---|---|
| Capsules | `decoration/capsules.rs` (entier), leur peinture dans `decoration/paint.rs`, `CapsuleGroupView` et le test de survol dans `shell.rs`, leurs éléments dans `render/scene.rs`, leurs fondus dans `animate.rs` / `animation.rs`, `Gesture::CapsulePressed` |
| Emplacements | `Drag::Place`, `Gesture::{Placing, Splitting}`, `Super + glisser`, zones de dépôt d'emplacement et séparations dans `render/scene.rs` |
| Double-clic sur la barre de titre (maximiser / restaurer) | `BarPress`, `last_bar_press`, `toggle_maximized` dans `input.rs` |
| Boutons de barre de titre | `TitlebarButtons::{None, Floating}` et `TitlebarButton::Maximize` si la décision 3 retire « agrandir » des dialogues |
| Persistance | `persist.rs` (`memory.json`, `proportions.json`), `saved_proportions` dans `state.rs` et `reload.rs` |
| Configuration | `ShellMode`, `Config::{mode, layout, is_spatial}`, `LayoutConfig`, `set_layouts` dans `reload.rs`, l'option `--spatial` de `main.rs`, `State::spatial` |
| Anneau d'accent | le code de l'anneau s'il reste toujours à 0 (décision 4) |
| Branches `is_spatial()` | `input.rs`, `shell.rs`, `render/scene.rs`, `ipc.rs` : garder la branche spatiale, supprimer l'autre |

Demandes des clients (`maximize_request` xdg-shell, `_NET_WM_STATE` X11) :
toujours répondues par l'état décidé par le modèle, voir décision 3.

### Canal du shell (`crates/ipc`)

- `Snapshot::spatial`, `Snapshot::habits`, `Habit`, `Screen::layout`,
  `Window::slot` : supprimés ;
- `Command::Forget` : supprimé ; `OpenOn`, `MoveToScreen`, `Minimize`
  restent.

Changement incompatible du canal : dock, paramètres et compositeur doivent
être installés ensemble (c'est déjà le cas avec `scripts/install.sh`). Le
ticket 16 (version du canal) n'est pas un préalable.

### Dock (`crates/dock`)

| Quoi | Où |
|---|---|
| Barre classique (repliable, horizontale) | `ui/bar.rs` sauf les trois éléments partagés (à déplacer), `unfold_target`, `BarState::unfold`, `Indicator`, `Click`, `left_click` |
| Tiroir classique | `ui/drawer.rs`, `ui/grip.rs`, `model/drawer.rs::{width, height, LyingLayout, lying_layout, Place, place, Step, step}` (à vérifier : `step` sert-il aux flèches du lanceur spatial ?), `drawer_width` / `drawer_height` / `resizing` de `Drawer`, `Request::Levels` du mixeur horizontal |
| Animations du tiroir | `model/motion.rs`, `ui/shift.rs`, `Drawer::reveal`, `mixer_reveal`, le saut d'icône : **à vérifier une par une**, le lanceur spatial n'utilise aucun `reveal` dans sa vue |
| Habitudes | `Entry::habit`, `World::habits`, `MenuAction::Forget` et le filtre de `ui/menu.rs` |
| Configuration | `Config::{mode, drawer_width, drawer_height, pinned}` (`[drawer]`, si le lanceur spatial ne lit pas `pinned`), `DockPlace::Horizontal`, l'option `--spatial`, `--drawer` (à adapter) |
| Branches `is_spatial()` | `app.rs` (≈ 60) : garder la branche spatiale |

`backend/mock.rs` : la simulation montre des emplacements et des habitudes,
à remplacer par un monde spatial.

### Paramètres (`crates/settings`) et `crates/config`

- Page *Écrans et dock* : le sélecteur de mode et la mention « Au prochain
  démarrage », le choix de disposition par écran, le dessin des colonnes
  dans le schéma des écrans (`model::drawing`), le choix « horizontal » du
  dock ;
- Page *Raccourcis* : `Super + Glisser` (ranger) et `Super + Glisser` (sur
  une séparation) ;
- `crates/config` : `ShellMode`, `Change::{ShellMode, Layout}`,
  `docks_for_mode` / `effective_dock_place` remplacés par une seule règle
  `docks_for` (une barre latérale sur chaque écran par défaut, comme le
  spatial aujourd'hui), `DockPlace::Horizontal`, la dépendance à
  `LayoutKind` ;
- le test « tout réglage écrit par `settings` est accepté par le
  compositeur » doit continuer de passer.

## Décisions à prendre avant de commencer

Chacune a une recommandation ; à valider par Jimmy.

1. **Habitudes par application.** Le spatial ne s'en sert pas : une appli
   s'ouvre toujours sur l'écran du pointeur (ou l'écran latéral utilisé en
   dernier pendant un jeu). *Recommandé :* les supprimer entièrement
   (`memory.json`, menu « Oublier sa place », `Habit`). Si un « cet écran
   pour cette appli » manque à l'usage, ce sera un ticket à part, pensé
   pour le spatial (clé : écran seulement), et pas la mémoire des
   emplacements.
2. **Anciens réglages dans `config.toml`.** Le compositeur lit le fichier
   strictement (`deny_unknown_fields`) : retirer `mode` et `[layout]` de
   `Config` ferait refuser tout le fichier d'un utilisateur qui les a.
   *Recommandé :* les garder comme `Ignored` avec un `warn!` « réglage
   obsolète » (comme `dock`, `drawer`…), les retirer de
   `config/config.toml`, et que `crates/config` les supprime à la
   prochaine écriture faite par « Paramètres ». `dock.screens = "horizontal"`
   est lu comme `vertical` (c'est déjà ce que fait le spatial).
   `memory.json` et `proportions.json` restent sur le disque, ignorés.
3. **Dialogues et demandes de maximisation.** Aujourd'hui en spatial, un
   dialogue flottant montre « agrandir », qui ne fait rien
   (`toggle_maximized` est sans effet), et une demande `maximize` d'un
   dialogue le maximise sans retour possible (`unmaximize` est sans effet).
   *Recommandé :* une fenêtre normale est toujours maximisée et un dialogue
   toujours flottant ; les demandes de (dé)maximisation sont ignorées et
   l'état du modèle renvoyé au client ; les dialogues n'ont que « fermer »
   (et « réduire » s'il a un sens pour un dialogue, à trancher).
4. **Anneau d'accent.** En spatial, il est à 0 px pour toutes les
   fenêtres, flottantes comprises (`render/scene.rs` : `ring = if spatial
   { 0 }`). *Recommandé :* supprimer le code de l'anneau et
   `Metrics::ring_width` ; le rendre aux seuls dialogues serait une
   évolution à part.
5. **`Super + glisser`.** Sans le classique, il ne fait plus rien. Le
   laisser sans effet (règle d'or respectée), ou en faire « déplacer vers un
   autre écran » depuis n'importe quel point de la fenêtre, utile pour les
   applis qui dessinent leur barre. *Recommandé :* hors de ce ticket ; le
   laisser sans effet ici et ouvrir un ticket s'il manque.
6. **Noms.** *Recommandé :* une fois le classique parti, renommer
   (`ui/spatial/` → `ui/sidebar.rs`, `ui/launcher/`, `ui/popover.rs` ;
   `SpatialHome` → `Home` ; `SpatialClick` → `Click` ; « pile maximisée »
   → pile de l'écran), mais **garder la section `[spatial]` de
   `config.toml`** pour ne pas migrer les jetons (ou la renommer
   `[launcher]` avec lecture de l'ancien nom, à choisir).
7. **Principes de `CLAUDE.md`.** Deux principes ne tiennent plus :
   « une fenêtre peut toujours flotter, et un écran n'est jamais plein
   (dépôt en onglet) » et « seul ce que je range est mémorisé, par
   application ». À reformuler par Jimmy (ce fichier est le sien), par
   exemple : « une fenêtre a toujours un écran où aller (téléportation,
   onglets de l'écran) ; rien n'est mémorisé sans qu'on le demande ».

## Étapes

Chaque étape est un commit (ou une petite série) avec `scripts/ci.sh`
vert ; l'ordre va des feuilles vers le cœur pour que le code ne cesse
jamais de compiler.

### Étape 0 — Spécification d'abord

Réécrire `docs/conception/specification.md` pour le seul mode spatial :
remplacer « Le modèle Centre + compagnons » (dispositions, fenêtres
maximisées, règles 1 à 6) par le modèle spatial (fenêtres maximisées bord à
bord, dialogues, onglets d'un écran, téléportation, réduction, lanceur
permanent, barre latérale), garder la règle 7 et le mode jeu tels quels,
retirer de « Apparence » les capsules, les dispositions et le dock
classique. Les décisions ci-dessus y sont écrites. Ce document sert ensuite
de référence aux étapes suivantes.

### Étape 1 — Le spatial devient le seul mode (comportement)

- compositeur : `Desk` toujours construit en spatial, `mode` et `--spatial`
  ignorés (avec `warn!`), `[layout]` ignoré ;
- dock : `is_spatial()` toujours vrai ; paramètres : sélecteur de mode et
  dispositions retirés de la page *Écrans et dock* ;
- `crates/config` : `docks_for` prend la règle du spatial ;
- `config/config.toml` : `mode` et `[layout]` retirés, le dock décrit en
  barre latérale.

Le code classique est encore là mais inatteignable. C'est le commit à
annuler si quelque chose manque à l'usage.

### Étape 2 — Habitudes (si décision 1 confirmée)

`memory.rs`, la mémoire de `Desk`, `persist.rs` pour `memory.json`,
`Habit` et `Snapshot::habits`, `Command::Forget`, `Entry::habit`,
`MenuAction::Forget`, `drawer::place`. Supprimer le ticket 15.

### Étape 3 — Compositeur : gestes et rendu du classique

Retirer les appelants avant les API du modèle : capsules
(`decoration/capsules.rs`, peinture, scène, survol, fondus,
`CapsulePressed`), `Super + glisser` et `Placing`, `Splitting`, double-clic
de barre de titre, zones de dépôt d'emplacement, séparations, persistance
des proportions, `set_layouts`, décision 3 pour les demandes de
maximisation, branches `is_spatial()` résolues.

### Étape 4 — Modèle

Supprimer `layout.rs`, `proportions.rs`, les emplacements de `Screen`, les
capsules, `drop_zones`, `move_to_slot`, `lift` / `put_down` (si
`MovingScreen` ne s'en sert pas), `maximize` / `unmaximize` /
`toggle_maximized` et `restore`, `covered`, `capsule_height`, le drapeau
`spatial`. `arrangement` ne connaît plus que la pile de l'écran, les
flottantes et l'ancrage. Réécrire `desk/tests.rs` en gardant un test par
règle survivante (liste plus haut).

### Étape 5 — Canal, dock, paramètres

- `ipc` : `Screen::layout`, `Window::slot`, `Snapshot::spatial` ;
- dock : barre et tiroir classiques, `grip`, animations du tiroir non
  utilisées, `Indicator` / `Click` classiques, `DockPlace::Horizontal`,
  `[drawer]`, monde simulé de `--mock` ;
- paramètres : schéma des écrans sans colonnes, choix du dock sans
  « horizontal », raccourcis `Super + Glisser` ;
- `crates/config` : `ShellMode`, `Change::{ShellMode, Layout}`, nettoyage
  des clés obsolètes à l'écriture (décision 2).

### Étape 6 — Renommer (décision 6)

Le mot « spatial » ne désigne plus rien : renommages mécaniques, sans
changement de comportement, en un commit à part pour que le diff reste
lisible. Commentaires `//!` à jour (le graphe du code s'en sert).

### Étape 7 — Documentation et tickets

- `docs/conception/capsules.md` : supprimé ; `docs/conception/dock.md` :
  réécrit pour la barre latérale et le lanceur ;
- `crates/dock/README.md`, `docs/developpement.md` (réglages : `mode`,
  `[layout]`, `[drawer]`, `horizontal`), `docs/etat.md` (« État du mode
  spatial » fondu dans l'état général), `docs/maquettes/README.md` (les
  maquettes `origine/` et `dock/` ne font plus référence pour le
  rangement, les capsules ni le dock), `docs/performance/audit.md` (lignes
  qui citent des fichiers supprimés), `docs/nouveau_design/plan-theme-or.md` ;
- tickets à revoir : 05 et 06 (citent capsules et emplacements), 13 et 14
  (emplacements), 26 (s'appuie sur le bouton « fermer » des capsules), 28
  (glisser une icône vers un écran : à reformuler pour la barre latérale),
  02, 08, 18, 29 à 31, 33 à relire ; 15 supprimé à l'étape 2 ;
- `CLAUDE.md` : principes (décision 7) et liste de l'architecture, avec
  l'accord de Jimmy.

### Étape 8 — Vérification

- `scripts/ci.sh` ;
- imbriqué, captures relues : un écran et trois écrans ; dock à gauche et à
  droite ; thèmes clair, sombre et or ; ouvrir, réduire, téléporter par le
  dock et par la barre de titre, `Échap` pendant un glisser, un dialogue
  (centré, redimensionnable, sans « agrandir »), Alt+Tab, onglets par
  `Super + Page`, un jeu simulé en plein écran (règle 7, fenêtre ouverte
  par le jeu) ; `--mock` ;
- un `config.toml` contenant encore `mode = "classic"`, `[layout]`,
  `[drawer]` et `horizontal` est accepté par le compositeur (test) ;
- `--probe` ;
- `scripts/install.sh`.

**Non vérifiable sans Jimmy** : les trois écrans réels et le portable
(le spatial n'y a jamais tourné, `docs/etat.md`) ; à faire avant de
supprimer le ticket.

## Risques

- **Rien à quoi revenir** : après l'étape 3, le classique n'existe plus. Le
  spatial n'a jamais tourné sur le matériel : faire l'essai sur les trois
  écrans et le portable **après l'étape 1** (bascule seule, réversible) et
  avant l'étape 3.
- **`config.toml` refusé** si la décision 2 est oubliée : la session
  démarrerait avec la configuration par défaut.
- **Taille du chantier** : de l'ordre de 8 000 à 10 000 lignes supprimées
  (dont `ui/bar.rs` 1 810, `ui/drawer.rs` 747, `decoration/capsules.rs`
  401, `layout.rs` 448, une grande partie de `desk/tests.rs`), réparties
  sur une dizaine de commits. Les tickets 05 et 06 deviennent plus simples
  après coup : ne pas les faire avant.
