# 36 — Supprimer le mode classique : le mode spatial devient le seul

- **Priorité :** chantier, décidé le 30 novembre 2026 (mode classique jugé obsolète)
- **Nature :** dette, simplification
- **Zone :** toutes les crates sauf `files`, `keyring`, `polkit`, `apps`, `theme` ; toute la documentation ; `CLAUDE.md`
- **Se vérifie :** par tests et en imbriqué à la fin du chantier ; puis par Jimmy sur une machine de test avant la livraison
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

## But et règle générale

Un seul fonctionnement, celui d'aujourd'hui en spatial, sans aucune des
fonctionnalités dont seul le classique se servait :

- **chaque fenêtre normale est maximisée sur son écran** ;
- **la fenêtre affichée se choisit par la barre des tâches de la barre
  latérale** (et par Alt+Tab, le lanceur, la téléportation) : un écran n'a
  ni pile, ni onglets, ni geste pour passer d'une fenêtre à l'autre ;
- les dialogues gardent leur comportement actuel.

**Aucune trace** (consigne de Jimmy) : à la fin, il ne reste rien du mode
classique, ni dans le code (types, branches, options, tests, commentaires,
messages de journal) ni dans la documentation (spécification, conception,
état, tickets, audit, maquettes, `README.md` des crates, `CLAUDE.md`,
modèle `config/config.toml`). Le dépôt doit se lire **comme si le
fonctionnement actuel avait toujours été le seul possible** : pas de
« mode », pas de « spatial » opposé à autre chose, pas de « autrefois »,
« retiré », « abandonné » au sujet du classique. Seul l'historique git en
garde la trace. Ce ticket lui-même est supprimé dans le dernier commit du
chantier.

## Décisions prises (30 novembre 2026)

1. **Habitudes par application : supprimées.** Une appli s'ouvre sur
   l'écran du pointeur, ou sur l'écran latéral utilisé en dernier pendant
   un jeu (règle 7). Plus de `memory.json`, de `Habit`, de
   `Command::Forget`, de « Oublier sa place ».
2. **Anciens réglages : effacés du code, sans compatibilité.** `mode`,
   `[layout]`, `[drawer]` (s'il n'est plus lu, voir étape 4) et les
   valeurs `horizontal`, `off`, `vertical` et `vertical-right` de
   `[dock.screens]` (décision 11) disparaissent de `Config`, de
   `crates/config`, de « Paramètres » et de `config/config.toml`, sans
   `Ignored` ni avertissement. Jimmy les retire lui-même de son fichier.
   Comme le compositeur lit strictement (`deny_unknown_fields`), **lui
   donner la liste exacte des clés à retirer avant `scripts/install.sh`**,
   sinon son fichier entier serait refusé. `memory.json` et
   `proportions.json` restent sur le disque (plus lus), à supprimer à la
   main.
3. **Dialogues : comportement actuel conservé.** Flottants, centrés sur
   leur fenêtre, déplaçables par leur barre de titre, redimensionnables par
   leurs bords, avec réduire et fermer. Confirmé par Jimmy : le bouton
   « agrandir », qui ne fait rien aujourd'hui (`toggle_maximized` est sans
   effet), disparaît ; une demande de maximisation d'un dialogue
   (`maximize_request`, `_NET_WM_STATE`) est ignorée (aujourd'hui elle le
   maximise sans retour possible). Les fenêtres normales répondent
   toujours « maximisée » à ces demandes.
4. **Anneau d'accent : supprimé** (déjà à 0 px pour toutes les fenêtres,
   `render/scene.rs`), avec `Metrics::ring_width` et son fondu.
5. **`Super + glisser` : supprimé**, sur une fenêtre comme sur une
   séparation. `Super` seul (ouvrir le lanceur, libérer le pointeur d'un
   jeu) reste.
6. **Noms** : renommer tout ce qui porte « spatial ». **Exception : la
   section `[spatial]` de `config.toml`** (`tasks_token`, `foundry_token`)
   garde son nom, pour ne pas déplacer les jetons.
7. **`CLAUDE.md` : mis à jour** dans ce chantier (proposition plus bas).
8. **Pile et onglets : supprimés.** Chaque écran garde l'ensemble de ses
   fenêtres ; celle qui est affichée est la dernière activée sur cet écran
   (ordre de `focus_order`), hors réduites. Fermer ou réduire la fenêtre
   affichée montre celle activée avant elle sur le même écran, ou le
   lanceur permanent s'il n'y en a plus. `TabStack`, `cycle_tab`,
   `activate_tab` et `Super + Page préc. / suiv.` disparaissent.
9. **CI à la fin seulement** : `scripts/ci.sh` est lancé une fois, à la
   fin du chantier, pas entre les étapes. Les étapes peuvent laisser le
   code ne pas compiler en cours de route ; elles peuvent aussi être
   regroupées en moins de commits.
10. **Vérification finale par Jimmy** sur une machine de test, avant la
    livraison (installation sur son poste et sur le portable).
11. **Une barre latérale sur chaque écran, toujours.** Elle ne se
    désactive plus : la valeur `off` de `[dock.screens]` disparaît, comme
    `horizontal`. Il ne reste qu'un choix par écran, le côté : gauche ou
    droite. Les valeurs deviennent `left` et `right` (`vertical` et
    `vertical-right` n'ont plus de sens sans barre horizontale) ; par
    défaut, à gauche. `docks_for` (et sa règle « un écran seul a toujours
    la sienne ») se réduit à « chaque écran branché a la sienne ».
    Exception inchangée : sur un écran ancré par un jeu, la barre se
    cache, et revient quand l'écran est libéré (« Le jeu passe avant
    tout »).

## Ce qui reste (ne pas supprimer)

Lu dans le code, ce que le fonctionnement actuel utilise réellement :

- **Modèle** (`crates/model`) : `Desk` avec, par écran, ses fenêtres
  normales (aujourd'hui la pile « maximisée », réduite à un ensemble), ses
  flottantes (dialogues, fenêtres amenées par-dessus un jeu), son ancrage ;
  `minimized` / `restore_last`, `focus_order`, `asked` (`open_next_on`,
  menu « Ouvrir sur »), `last_side` et la règle 7, `over_game` / `bring`,
  `activate`, `opening_screen`, `game_to_release`, `move_to_screen`,
  `screen_drop_zones`, `set_floating_rect` (redimensionner un dialogue),
  `set_own_titlebar`, `Scale`, `OutputInfo`.
- **Compositeur** : barres de titre SSD (réduire + fermer), glisser la
  barre de titre vers un autre écran (`Gesture::MovingScreen`), zones de
  dépôt d'écran floutées et `Échap`, déplacement et redimensionnement des
  dialogues, mode jeu entier, Alt+Tab (`switcher.rs`), animations
  d'ouverture / fermeture / réduction / déplacement, panneaux
  `coquille-home` (`Layer::Bottom`) et `coquille-controls`, verre liquide,
  ombres des flottantes.
- **Dock** : `ui/spatial/*`, `model/spatial.rs`, `model/widgets.rs`,
  `backend/tasks.rs` et `backend/foundry.rs`, `ui/controls.rs`,
  `ui/menu.rs`, `ui/tray_menu.rs`, `ui/toasts.rs`, `ui/osd.rs`,
  `ui/opaque.rs`, `ui/icons.rs` ; de `model/drawer.rs` : `fold`,
  `sort_by_name`, `page_count`, `page`, `page_buttons`, `turn_page`,
  `summary`, `search*` ; de `model/bar.rs` : `entries`, `Entry`,
  `launcher_screen`, `menu` / `MenuAction` (sans `Forget`), `reorder`,
  `pin`, `unpin`, `spatial_indicator`, `spatial_left_click` ; de
  `ui/bar.rs` : `MAX_ICON_SIZE`, `MIN_ICON_SIZE`, `tray_icon_element` (à
  déplacer). `Page préc. / suiv.` du lanceur (pages d'applications) reste.
- **Réglages** : favoris, `icon_size`, `[dock.screens]` (réduit au côté,
  `left` ou `right`, décision 11), `[spatial] tasks_token` /
  `foundry_token`, échelle et connecteur par écran.

## Ce qui part

### Modèle (`crates/model`)

| Quoi | Où |
|---|---|
| Dispositions, colonnes, proportions | `layout.rs` (`LayoutKind`, `Split`, `SlotId`, `StackId`), `proportions.rs`, `Screen::{layout, split, splits, slots, has_room, columns, slot_*, separators, split_at, whole_column}`, `Desk::{set_layout, move_separator, separators, proportions, with_proportions}` |
| Pile et onglets | `stack.rs` (`TabStack`), `Desk::{cycle_tab, activate_tab}`, `Screen::maximized{,_mut}` remplacé par l'ensemble des fenêtres de l'écran, `Placement::{Slot, Maximized}` réduit |
| Rangement par glisser | `Desk::{move_to_slot, drop_zones, lift, put_down}`, `DropZone`, `Lifted` (vérifier que l'`Échap` de `MovingScreen` ne s'en sert pas) |
| Capsules | `Desk::capsule_groups`, `CapsuleGroup`, `Metrics::capsule_height`, `Screen::maximized_parts` |
| Habitudes | `memory.rs` (`AppMemory`, `RememberedPlace`), `Desk::{with_memory, memory, forget_app, remember, remembered_target, put_back}`, `Target` |
| Maximiser / restaurer | `Desk::{maximize, unmaximize, toggle_maximized}`, `restore`, `Origin`, `Screen::covered` |
| Anneau | `Metrics::ring_width` |
| Le drapeau | `Desk::{with_spatial, is_spatial}`, champ `spatial` |

Ce qui reste de `Screen` : l'écran, ses fenêtres normales, ses flottantes,
son ancrage. La fenêtre affichée se déduit de `focus_order` et de
`minimized` (décision 8) ; `settle` et `show_focused` se simplifient
d'autant. `Metrics` garde `titlebar_height`, `corner_radius`, `gap` (marge
des flottantes et des zones de dépôt d'écran).

`desk/tests.rs` (3 087 lignes) : les règles qui restent (règle 7, fenêtre
ouverte par le jeu, `bring`, `opening_screen`, `game_to_release`,
réduction et fenêtre montrée ensuite, fermeture et fenêtre montrée
ensuite, activation par la barre, téléportation, zones de dépôt d'écran,
dialogues centrés, demande de maximisation ignorée) gardent chacune un
test, réécrit sans `with_spatial(true)` ; tous les autres partent avec
leur code.

### Compositeur (`crates/compositor`)

| Quoi | Où |
|---|---|
| Capsules | `decoration/capsules.rs` (entier), leur peinture dans `decoration/paint.rs`, `CapsuleGroupView` et leur survol dans `shell.rs`, leurs éléments dans `render/scene.rs`, leurs fondus dans `animate.rs` / `animation.rs`, `Gesture::CapsulePressed`, `CapsuleHit`, `activate_tab` (`input.rs`) |
| Onglets | `Action::CycleTab` et `Super + Page préc. / suiv.` (`shortcuts.rs`, `input.rs`) |
| Emplacements et `Super + glisser` | `Drag::Place`, `Gesture::{Placing, Splitting}`, la branche `mod_held` de l'appui sur une fenêtre, zones de dépôt d'emplacement et séparations dans `render/scene.rs`, curseurs associés |
| Maximiser | double-clic sur la barre de titre (`BarPress`, `last_bar_press`), `toggle_maximized`, `set_maximized`, `TitlebarButton::Maximize` |
| Boutons de barre de titre | `TitlebarButtons::{None, Floating, Spatial}` : un seul jeu, réduire + fermer, pour les fenêtres normales comme pour les dialogues (décision 3) |
| Anneau d'accent | son dessin dans `render/scene.rs`, son fondu |
| Persistance | `persist.rs` (`memory.json`, `proportions.json`), `saved_proportions` dans `state.rs` et `reload.rs` |
| Configuration | `ShellMode`, `Config::{mode, layout, is_spatial}`, `LayoutConfig`, `set_layouts` (`reload.rs`), `--spatial` (`main.rs`), `State::spatial` |
| Branches `is_spatial()` | `input.rs`, `shell.rs`, `render/scene.rs`, `ipc.rs` : garder la branche actuelle, supprimer l'autre |

### Canal du shell (`crates/ipc`)

`Snapshot::{spatial, habits}`, `Habit`, `Screen::layout`, `Window::slot`,
`Command::Forget` : supprimés. `OpenOn`, `Activate`, `MoveToScreen`,
`Minimize` restent. Changement incompatible du canal : compositeur, dock
et paramètres s'installent ensemble (`scripts/install.sh`), le ticket 16
n'est pas un préalable.

### Dock (`crates/dock`)

| Quoi | Où |
|---|---|
| Barre repliable et horizontale | `ui/bar.rs` (sauf les éléments partagés), `unfold_target`, `BarState::unfold`, `Indicator`, `Click`, `left_click`, `Orientation::Horizontal` |
| Tiroir | `ui/drawer.rs`, `ui/grip.rs`, `model/drawer.rs::{width, height, LyingLayout, lying_layout, Place, place}`, `Step` / `step` si le lanceur ne s'en sert pas (flèches), `Drawer::{width, height, resizing}`, `Request::Levels` du mixeur toujours affiché |
| Animations du tiroir | `model/motion.rs`, `ui/shift.rs`, `Drawer::{reveal, mixer_reveal}`, le saut d'icône, `Arrival::Own` côté compositeur : **à vérifier une par une**, la vue du lanceur ne lit aucun `reveal` |
| Habitudes | `Entry::habit`, `World::habits`, `MenuAction::Forget` et son filtre dans `ui/menu.rs` |
| Configuration | `Config::{mode, drawer_width, drawer_height}`, `pinned` / `[drawer]` si le lanceur ne le lit pas, `DockPlace::{Horizontal, Off}` (`DockPlace` devient le côté, `Side`), `Orientation` réduit à `Side`, `--spatial` |
| Écran sans barre | tout ce qui gère un écran sans barre : `launcher_screen` (repli vers un autre écran), lanceur ouvert faute de barre, toasts et OSD placés sans barre, animation de réduction « vers le bas de l'écran sans dock » côté compositeur ; garder le cas de l'écran ancré par un jeu |
| Branches `is_spatial()` | `app.rs` (≈ 60) |
| Simulation | `backend/mock.rs` : un monde sans emplacements ni habitudes |

`spatial_left_click` : vérifier que le cas « plusieurs fenêtres de l'appli
sur cet écran » (activer la suivante) reste juste sans onglets côté modèle.

### Paramètres (`crates/settings`) et `crates/config`

- page *Écrans et dock* : sélecteur de mode, mention « Au prochain
  démarrage », disposition par écran, colonnes du schéma des écrans
  (`model::drawing`) ; le choix de la barre ne propose plus que gauche ou
  droite (ni « horizontal », ni « aucune ») ;
- page *Raccourcis* : les deux `Super + Glisser`, `Super + Page préc. /
  suiv.` ; relire les autres libellés (« tiroir », « ranger ») ;
- `crates/config` : `ShellMode`, `Change::{ShellMode, Layout}`,
  `docks_for_mode` / `effective_dock_place` / `docks_for` fondus en
  « chaque écran a sa barre, du côté choisi » (décision 11),
  `DockPlace::{Horizontal, Off}` et les noms `vertical` / `vertical-right`,
  dépendance à `LayoutKind`, lecture de `[drawer]` si plus lu ;
- le test « tout réglage écrit par `settings` est accepté par le
  compositeur » continue de passer.

### Documentation

| Fichier | Sort |
|---|---|
| `docs/conception/specification.md` | réécrit (étape 0) |
| `docs/conception/capsules.md` | supprimé |
| `docs/conception/dock.md` | réécrit : la barre latérale, le lanceur, les popovers |
| `docs/maquettes/origine/`, `docs/maquettes/dock/` | supprimés : ils montrent des emplacements, des capsules, la barre repliable et le tiroir |
| `docs/maquettes/verre/` | supprimer `bureau_*`, `dock_*`, `tiroir_*` et leur recette dans son `README.md` (qui écrit un `memory.json`) ; garder `mixeur_*`, `parametres_*`, `references/` si le mixeur montré est bien celui des popovers, sinon le retirer aussi |
| `docs/maquettes/README.md` | réécrit : ce qui reste fait référence pour les matières ; les dispositions viennent de la spécification et du code |
| `docs/etat.md` | « État du mode spatial » fondu dans l'état général, tout le reste relu |
| `docs/developpement.md`, `docs/README.md`, `docs/feuille-de-route.md`, `docs/phase-5.md`, `docs/conception/decisions-techniques.md`, `docs/conception/materiel.md` | relus et corrigés |
| `docs/performance/audit.md` | lignes qui citent du code supprimé : retirées ou réécrites |
| `docs/nouveau_design/plan-theme-or.md` | retirer ce qui vise les capsules, la barre repliable, le tiroir |
| `crates/*/README.md` | relus |
| `config/config.toml` | sans `mode`, `[layout]`, `[drawer]` ; `[dock.screens]` en `left` / `right` |
| tickets | 15 supprimé ; 05, 06, 13, 14, 26, 28 réécrits ou supprimés s'ils n'ont plus d'objet ; 02, 08, 18, 29, 30, 31, 33 relus ; `README.md` des tickets |

### `CLAUDE.md` (proposition)

- en tête : « Compositeur Wayland construit sur Smithay, avec son shell
  (barre latérale et lanceur, paramètres, fichiers, trousseau, agent
  polkit) » ;
- **Principes**, à la place des trois premiers points :
  - « **Le centre, c'est ce que je fais ; les côtés, ce qui
    m'accompagne.** Chaque fenêtre occupe tout son écran, bord à bord ; la
    barre des tâches de la barre latérale choisit celle qui est affichée.
    Le système ne m'enferme jamais : une fenêtre peut toujours changer
    d'écran (barre latérale, glisser sa barre de titre), sauf un jeu. Les
    dialogues flottent au-dessus de leur fenêtre. »
  - « **Règle d'or de la souris** : sur une application, la souris ne fait
    que ce que fait l'application ; le shell n'agit que par ses propres
    surfaces (barre latérale, lanceur, barres de titre). Dans un jeu
    ancré, tous les boutons appartiennent au jeu. »
  - « **Rien n'est mémorisé à mon insu** : une appli s'ouvre sur l'écran
    du pointeur, ou à côté du jeu en cours. »
  - « **Chaque écran a sa barre latérale**, à gauche ou à droite, sauf
    pendant qu'un jeu le tient. »
- **Apparence** : « rayon 12 px, espacement 8 px » à vérifier (l'espacement
  ne vaut plus que pour les flottantes et les zones de dépôt) ; la phrase
  sur les maquettes renvoie au nouveau `docs/maquettes/README.md` ;
- **Architecture** : `model` (« toute règle de placement vit ici ») reste ;
  `dock` décrit comme barre latérale et lanceur ;
- **Lancer et vérifier** : `scripts/debug.sh` sans option de mode ;
- la consigne « Tâche finie et CI verte : commiter » ne change pas ; ce
  chantier ne lance la CI qu'à la fin (décision 9) ;
- les autres consignes (langue, pièges, sécurité) ne bougent pas.

## Étapes

L'ordre va des feuilles vers le cœur ; le code peut ne pas compiler entre
deux étapes (décision 9). Les messages de commit peuvent nommer le mode
classique : ils sont l'historique, pas la documentation.

### Étape 0 — Spécification d'abord

Réécrire `docs/conception/specification.md` comme la description du seul
fonctionnement : usages ; le modèle (chaque fenêtre maximisée bord à bord
sur son écran, la fenêtre affichée choisie par la barre des tâches, la
fenêtre montrée après une fermeture ou une réduction, les dialogues, la
téléportation par la barre latérale ou par la barre de titre et ses zones
de dépôt, l'ouverture sur l'écran du pointeur) ; la règle 7 et le mode jeu
tels quels ; la règle d'or ; l'apparence sans capsules, sans anneau, sans
dispositions, avec la barre latérale, le lanceur permanent ou en
surimpression, les popovers. Les décisions ci-dessus y sont écrites comme
des faits. Ce document sert de référence aux étapes suivantes.

### Étape 1 — Modèle

Supprimer `layout.rs`, `proportions.rs`, `memory.rs`, `stack.rs`, les
emplacements et la pile de `Screen`, les capsules, `drop_zones`,
`move_to_slot`, `lift` / `put_down`, maximiser et restaurer, les onglets,
`covered`, `capsule_height`, `ring_width`, le drapeau. `open_window`
place toute fenêtre normale sur son écran et la montre, tout dialogue en
flottant. `arrangement` ne connaît plus que les fenêtres de l'écran (une
seule visible), les flottantes et l'ancrage. Réécrire `desk/tests.rs`.

### Étape 2 — Compositeur

Capsules, onglets (`CycleTab`), `Super + glisser` (`Placing`,
`Splitting`), double-clic de barre de titre, zones de dépôt d'emplacement,
séparations, anneau d'accent, boutons de barre de titre (décision 3),
demandes de maximisation, persistance (`persist.rs` entier si rien
d'autre n'y vit), `set_layouts`, `ShellMode`, `[layout]`, `--spatial`,
branches `is_spatial()` résolues.

### Étape 3 — Canal du shell

`ipc` : `Snapshot::{spatial, habits}`, `Habit`, `Screen::layout`,
`Window::slot`, `Command::Forget`.

### Étape 4 — Dock, paramètres, configuration

- dock : barre repliable et horizontale, tiroir, poignée, animations du
  tiroir non utilisées, `Indicator` / `Click`, habitudes,
  `DockPlace::{Horizontal, Off}`, cas « écran sans barre » (décision 11),
  `[drawer]`, `--spatial`, monde simulé, branches `is_spatial()` ;
- paramètres : sélecteur de mode, dispositions, schéma des écrans sans
  colonnes, choix de barre réduit à gauche / droite, raccourcis ;
- `crates/config` : `ShellMode`, `Change::{ShellMode, Layout}`, `docks_for`,
  `[dock.screens]` en `left` / `right`, `[drawer]` ;
- `config/config.toml`.

### Étape 5 — Renommer

Sans changement de comportement : `ui/spatial/` → `ui/sidebar.rs`,
`ui/launcher/`, `ui/popover.rs` ; `model/spatial.rs` →
`model/launcher.rs` ; `SpatialHome` → `Home`, `SpatialPopover` →
`Popover`, `SpatialClick` / `SpatialIndicator` → `Click` / `Indicator`,
`spatial_metrics`, `Message::Spatial*`, `SPATIAL_REFRESH` ; `Drawer` →
`Launcher` et le panneau `coquille-drawer` → `coquille-launcher`
(compositeur compris : `panels.rs`, animations, flou), l'option `--drawer`
du dock → `--launcher` ; `TitlebarButtons`. Commentaires `//!` à jour (le
graphe du code s'en sert). Seule `[spatial]` de `config.toml` garde son nom
(décision 6).

### Étape 6 — Documentation, tickets, `CLAUDE.md`

Tout le tableau « Documentation » ci-dessus, puis `CLAUDE.md`.

### Étape 7 — Balayage « aucune trace »

Chercher, dans tout le dépôt hors `vendor/` et `.git`, et justifier chaque
occurrence restante :

```
rg -i 'classi(c|que)|spatial|is_spatial|capsule|emplacement|slot|layoutkind|disposition|colonne|proportion|habit(ude)?|memory\.json|ranger|rangé|tiroir|drawer|horizontal|unfold|déplie|onglet|tabstack|cycle_?tab|super ?\+ ?glisser|centre \+ compagnons|ring_width|anneau|maximi[sz]'
```

Occurrences légitimes attendues : `[spatial]` de `config.toml` ; « slot »
au sens DRM ou Wayland ; `[keyboard] layout` ; « maximisée » pour décrire
l'état des fenêtres (xdg-shell, `_NET_WM_STATE`) ; Alt+Tab ; l'animation de
réduction vers la barre. Tout le reste est corrigé. Puis supprimer ce
ticket et sa ligne du `README.md` des tickets.

### Étape 8 — Vérification, puis commit

- `scripts/ci.sh` (fmt, clippy, tests), une seule fois, ici ;
- imbriqué, captures relues : un écran et trois écrans ; barre à gauche et
  à droite ; thèmes clair, sombre et or ; ouvrir deux fenêtres sur un
  écran et passer de l'une à l'autre par la barre ; fermer et réduire la
  fenêtre affichée (la précédente revient, puis le lanceur) ; téléporter
  par la barre latérale et par la barre de titre, `Échap` pendant un
  glisser ; un dialogue (centré, déplaçable, redimensionnable, réduire et
  fermer) et sa demande de maximisation ignorée ; Alt+Tab ;
  `Super + glisser` et `Super + Page` sans effet ; une barre sur chaque
  écran, même sans `[dock.screens]` ; un jeu simulé en plein écran (règle
  7, fenêtre ouverte par le jeu, barre cachée puis revenue) ; `--mock` ;
- `--probe` ;
- commit, puis `scripts/install.sh`, **après** avoir donné à Jimmy la
  liste des clés à retirer de son `config.toml` (décision 2).

**Puis Jimmy** essaie le résultat sur une machine de test avant la
livraison finale (décision 10) : les trois écrans réels et le portable,
où ce fonctionnement n'a jamais tourné (`docs/etat.md`).

## Risques

- **Rien à quoi revenir** : le code classique est supprimé dans le même
  chantier, sans étape intermédiaire essayée sur le matériel. Le filet est
  l'essai de Jimmy sur une machine de test avant livraison, et
  l'historique git.
- **`config.toml` refusé** si Jimmy n'a pas retiré `mode`, `[layout]`,
  `[drawer]` ni remplacé les valeurs de `[dock.screens]` avant
  d'installer : la session démarrerait avec la configuration par défaut
  (décision 2). Le dock lit plus souplement ; à vérifier ce qu'il fait
  d'une valeur inconnue.
- **CI seulement à la fin** : les erreurs de compilation et de clippy
  s'accumulent sur tout le chantier ; prévoir du temps pour les régler, et
  relire les tests réécrits avant de les croire.
- **Plus d'onglets** : avec plusieurs fenêtres sur un écran, seule la barre
  des tâches (et Alt+Tab) permet d'atteindre celles qui sont cachées ;
  c'est pourquoi chaque écran a toujours sa barre (décision 11). Sur
  l'écran d'un jeu ancré, la barre est cachée : la fenêtre amenée
  par-dessus le jeu se choisit depuis la barre d'un autre écran, comme
  aujourd'hui.
- **Taille du chantier** : de l'ordre de 8 000 à 10 000 lignes supprimées
  (dont `ui/bar.rs` 1 810, `ui/drawer.rs` 747, `decoration/capsules.rs`
  401, `layout.rs` 448, `stack.rs` 244, la plus grande part de
  `desk/tests.rs`). Les tickets 05 et 06 deviennent plus simples après
  coup : ne pas les faire avant.
