# Étude : porter coquille sous Windows 11

*Étude du 30 novembre 2026, refaite sur le commit `d348f68` après le ticket 36 (suppression du mode classique, commit `0e1c814`). Aucun code n'a été écrit : ce document dit ce qu'il faudrait faire, dans quel ordre, et à quel prix.*

## Périmètre retenu

Les décisions suivantes ont été validées après la cartographie :

- **Comportement cible : la gestion des fenêtres de coquille, telle qu'elle est codée.** Depuis le ticket 36, c'est la seule : toute fenêtre couvre la zone utile de son écran, **une seule s'affiche par écran** (celle activée en dernier), la barre latérale choisit laquelle, les dialogues flottent (`docs/conception/specification.md`, « Une fenêtre par écran »). L'ancien mode classique (colonnes, onglets, habitudes) n'existe plus.
- **Thèmes : `light`, `dark` et `gold`** seulement. Ni Hyperdrive, ni sélecteur d'espaces (ils n'existent que dans la maquette HTML).
- **Programmes portés : le dock** (barres latérales, lanceur, cartes, centre de contrôle, mixeur, notifications, zone de notification) **et Paramètres**. `files`, `keyring` et `polkit` restent sous Linux : Windows a l'Explorateur, le Gestionnaire d'identification et l'UAC.

Les crates sont nommées par leur dossier (`crates/model`…). Les numéros de ligne sont ceux du commit `d348f68`.

## En bref

1. **Le cœur se porte encore mieux qu'avant le ticket 36.** Les règles de placement (`crates/model`, 3 519 lignes dont 1 710 de tests) ne dépendent que de `serde` et `thiserror`. Elles ne décrivent plus qu'une chose : une fenêtre par écran, des dialogues flottants, le mode jeu. La partie pure du dock (`crates/dock/src/model/`), le protocole IPC, la configuration et les jetons du thème suivent aussi.
2. **Le compositeur ne se porte pas, mais il n'en a pas besoin.** Sous Windows, DWM compose. Il faut un **gestionnaire de fenêtres externe** (`coquille-win`) qui écoute les fenêtres (`SetWinEventHook`) et les place (`ShowWindow` / `SetWindowPos`). Il appliquerait les décisions du même `Desk`. Les rares politiques restées dans le compositeur (reconnaître un dialogue, refuser une maximisation, plein écran) remontent dans un cœur commun.
3. **Le modèle colle à Windows.** Une fenêtre « toujours maximisée », c'est la maximisation native de Windows. Celle-ci remplit exactement la zone de travail laissée par une AppBar, sans coins arrondis ni ombre, comme le demande la spec. Rien n'est à masquer : la fenêtre affichée cache les autres par l'ordre d'empilement, et la réduction native suffit pour le reste.
4. **L'interface iced peut être gardée.** iced 0.14 tourne sous Windows (winit + wgpu). Il faut remplacer les 30 usages d'`iced_layershell` (27 dans `crates/dock/src/app.rs`, 3 dans `ui/opaque.rs`) par une façade « surfaces » : AppBar pour les barres latérales, fenêtre au fond pour le lanceur toujours là, fenêtres au premier plan pour le reste.
5. **Le verre est le vrai point dur.** Sous Linux, c'est le compositeur qui floute ce qui est derrière les programmes du shell : verre dépoli pour les barres et le lanceur, verre liquide qui réfracte pour les notifications (`Command::SetGlass`). Sous Windows, il y a deux voies :
   - le fond Acrylic de DWM : une approximation, sur une fenêtre entière, sans réfraction ;
   - un flou maison à partir d'une capture d'écran : fidèle, mais coûteux.

   **Une preuve de concept doit trancher avant d'engager l'interface.**
6. **Données système** : presque tout se remplace par des API Win32/WinRT documentées (Core Audio, WLAN, Radios, Monitor Configuration, batterie). Deux exceptions :
   - **lire les notifications** exige une identité de paquet (MSIX ou paquet « à emplacement externe ») et le consentement de l'utilisateur ;
   - **héberger la zone de notification** des autres applications exige d'imiter `Shell_TrayWnd`, ce qui est fragile.
7. **Effort estimé** pour les phases 0 à 5 (tout sauf le remplacement d'Explorer) : **≈ 16 à 26 semaines-personne**. Le remplacement complet du shell et le verre « maison » ajoutent chacun 2 à 5 semaines.

---

## 1. Cartographie du code

### 1.1 Crates : rôle, portabilité, effort

L'effort est donné en jours-personne (j) ou semaines (sem.), pour quelqu'un qui connaît le code. Ce sont des ordres de grandeur.

| Crate (lignes) | Rôle | Portabilité | Effort pour la rendre portable |
|---|---|---|---|
| `crates/model` (3 519) | Règles de placement : `Desk`, `Screen`, dialogues, mode jeu | **Portable telle quelle** (`serde`, `thiserror`) | ≈ 0. À revoir : `AppKey` (`ids.rs:16-43`, pensée pour `app_id`/`WM_CLASS`, `is_game()` = préfixe `steam_app_`), les trois rôles fixes Gauche/Centre/Droite (`output.rs:9-15`) |
| `crates/ipc` (560) | Protocole entre le compositeur et les programmes : `Snapshot`, `Event`, `Command`, JSON par lignes | **Mixte** : les types sont portables. `socket_path` (`lib.rs:279`) suppose `XDG_RUNTIME_DIR` + `WAYLAND_DISPLAY`. `Screen.name` est un connecteur DRM, `x11_scale` est propre à X11 | 1-2 j |
| `crates/config` (1 612) | Lecture souple et écriture de `config.toml` (`toml_edit`) | **Presque portable**. Chemins tirés de `HOME`/`XDG_CONFIG_HOME` (`edit.rs`). Sections propres à Linux : `[touchpad]`, `[keyboard]`, `[idle]`, `[outputs]` (noms DRM) | 1-2 j |
| `crates/theme` (1 455) | Jetons purs (`lib.rs`), brillance (`shine.rs`), CSS GTK (`gtk4.rs`) | **Portable**. `gtk4.rs` compile partout mais ne sert pas sous Windows | ≈ 0 |
| `crates/ui` (1 474) | Styles, glyphes, brillance iced ; lien vers le compositeur | **Mixte** : `compositor.rs:11,33` utilise `tokio::net::UnixStream` | 1 j |
| `crates/apps` (1 521) | Catalogue des `.desktop` (`catalog.rs:180-235`), icônes freedesktop et `gsettings` (`icons.rs:22`), thème d'icônes Reversal, apparence GTK/Qt (`appearance.rs:405-415`) | **Dépend de Linux** | 1,5-2 sem. |
| `crates/compositor` (23 264) | Compositeur Smithay : rendu, entrées, décorations, mode jeu, XWayland, verrouillage, veille, serveur IPC | **Dépend de Smithay**. Environ 4 500 lignes sans Smithay (§1.1 bis) | Reste sous Linux. Extraire ce qui sert aux deux : 1-1,5 sem. |
| `crates/dock` (17 910) | Barres latérales, lanceur, cartes, centre de contrôle, mixeur, notifications, zone de notification | **Mixte**. `model/*` est pur, `ui/*` est en iced, `app.rs` (3 262 lignes) est lié à `iced_layershell`, `backend/*` est presque tout Linux | Interface : 3-5 sem. Données : 5-8 sem. |
| `crates/settings` (3 917) | Écran Paramètres : fenêtre iced ordinaire | **Presque portable**. `defaults.rs` gère `mimeapps.list`, plusieurs pages règlent des choses de Linux | 1 sem. |
| `crates/files`, `crates/keyring`, `crates/polkit` | Gestionnaire de fichiers, Secret Service, agent polkit | **Linux seulement** | **Hors périmètre** |

#### 1.1 bis Fichiers du compositeur sans Smithay

Ces fichiers ne mentionnent pas `smithay` :

- `game.rs` (359 lignes) : `ModTap` (le tap de Super, l.8-30), `confine` (l.37), `Boost` (affichage direct et VRR, l.83). Les bords collants ont été retirés (commit `a3e44be`) ;
- `animation.rs` (837) ;
- `decoration/*` (`paint.rs` 1 028 avec tiny-skia + cosmic-text, `layout.rs`, `switcher.rs`, `naming.rs`, `icons.rs`) ;
- `config.rs` (803, lecture stricte, `deny_unknown_fields`) ;
- `outputs.rs`, `redraw.rs`, `theme.rs`, `render/clip.rs`, `render/per_view.rs`, `backend/hotplug.rs`, `debug.rs` ;
- `wallpaper.rs` : sa partie tiny-skia (4 mentions de Smithay, seulement pour la texture finale).

`persist.rs` (mémoire par appli, largeurs de colonnes) a disparu avec le ticket 36. Sans Smithay mais propres à Linux : `session.rs` (systemd), `keyboard_layout.rs` (xkb), `app_theme.rs` (gsettings).

### 1.2 Comment l'interface est dessinée

Le dessin se fait en trois couches.

1. **Le compositeur dessine lui-même**, avec le `GlesRenderer` de Smithay et des shaders GLES maison (`render/shaders.rs`), assemblés dans `render/scene.rs`. Il dessine :
   - les fonds d'écran (`wallpaper.rs`, tiny-skia), dont les plaques d'or du thème `gold` ;
   - les barres de titre côté serveur de 38 px (`decoration/paint.rs`, tiny-skia + cosmic-text + resvg → `MemoryRenderBuffer`, `shell.rs:327`), avec **Réduire et Fermer seulement** (`decoration/layout.rs:16-19`), et le sélecteur Alt+Tab (`switcher.rs`) ;
   - les ombres des dialogues et du sélecteur (`render/shadow.rs`) et les coins de 12 px des dialogues (`render/clipped.rs`). Une fenêtre sur tout son écran a des coins carrés et pas d'ombre ;
   - **deux sortes de verre** (`render/glass.rs:1-12`) :
     - le **verre dépoli** : un flou Dual Kawase de ce qui est derrière, pris à la forme des pixels assez opaques d'une surface (`smoothstep(0.2, 0.4, alpha)`). Il est derrière les barres de titre, les barres latérales, le lanceur, les popovers et la fenêtre Paramètres ;
     - le **verre liquide** qui réfracte (squircle, Snell, dispersion), seulement pour les capsules de notification, aux formes que le dock envoie par `Command::SetGlass` ;
   - les zones de dépôt (`input.rs:1153`), les animations, la sélection des captures d'écran.
2. **Les programmes du shell sont des clients Wayland séparés**, écrits en **iced 0.14** (rendu wgpu 27 dans `Cargo.lock`, `iced_wgpu` modifié dans `vendor/`).
   - Le dock et polkit passent par **`iced_layershell` 0.19.1** (wlr-layer-shell). Namespaces du dock (`dock/src/app.rs:88-93`) :
     - `coquille-dock` : **une barre latérale par écran**, `Layer::Top`, ancrée haut, bas et un côté, zone exclusive (`app.rs:866-878`). Sa largeur suit `[dock] icon_size` (48 px par défaut) ;
     - `coquille-home` : le lanceur toujours là sur un écran sans fenêtre affichée, `Layer::Bottom`, ancré aux quatre bords (`app.rs:946-957`) ;
     - `coquille-launcher` : le lanceur par-dessus une fenêtre, `Layer::Overlay` (`app.rs:1555-1565`) ;
     - `coquille-controls` : popovers Notifications et centre de contrôle (`app.rs:1012-1022`) ;
     - `coquille-osd` (`app.rs:1745`) et `coquille-toasts` (`app.rs:1810`) ;
     - les menus contextuels passent par `IcedNewPopupSettings`.
   - Paramètres est une fenêtre xdg-toplevel ordinaire.
   - **Le fond des surfaces iced est translucide ; le flou est peint par le compositeur derrière elles.** Pour le verre liquide, le dock envoie ses formes (`app.rs:1970-2027` : les capsules des toasts seulement).
3. **Le lien entre les deux** : un socket Unix `$XDG_RUNTIME_DIR/coquille-$WAYLAND_DISPLAY.sock`.
   - Le compositeur pousse un `Snapshot` complet à chaque changement (`compositor/src/ipc.rs:331-400`).
   - Les programmes envoient des `Command` (`Activate`, `Close`, `OpenOn`, `ToggleLauncher`, `SetTheme`, `ReloadConfig`, `Screenshot`, `Quit`, `Lock`, `SetGlass`, `MoveToScreen`, `Minimize`, `StartFileDrag`), interprétées dans `ipc.rs:402-515`.

### 1.3 La règle « une fenêtre par écran » : où elle vit

**Dans le modèle pur** (`crates/model/src/desk.rs`, 1 056 lignes) :

- `Placement` (l.34) : `Maximized(output)` ou `Floating` (dialogue, ou fenêtre amenée par-dessus un jeu) ;
- `OpenRequest` (l.43-84) : `with_parent` et **`as_dialog`** (un dialogue sans fenêtre connue, un écran de démarrage, une boîte à outils) ;
- `open_window` (l.272) :
  - l'écran visé est celui demandé par « Ouvrir sur », sinon le centre pour un jeu, sinon celui du curseur, sinon l'écran latéral utilisé en dernier si un jeu est ancré (règle 7, `opening_screen_index` l.878) ;
  - une fenêtre normale rejoint les fenêtres de l'écran ; un dialogue flotte, centré, décalé de 32 px s'il en recouvre un autre (`opening_rect_over`, l.913-921) ;
  - une fenêtre ouverte par le jeu ancré flotte par-dessus lui (`of_game`, l.168) ;
- `shown` (l.222) : l'écran montre sa fenêtre activée en dernier, ni réduite ni sous un jeu ;
- `move_to_screen` (l.554), `minimize` (l.582), `restore_last` (l.596) ;
- mode jeu : `set_anchored` (l.605), `set_fullscreen` (l.633), `game_in_play` (l.699) ;
- `screen_drop_zones` (l.713) : les autres écrans libres, pour le glisser par la barre de titre ;
- `arrangement` (l.742) : les fenêtres normales prennent `usable()` (l.760), c'est-à-dire l'écran moins la barre latérale, sans écart ;
- tests : `desk/tests.rs` (1 710 lignes).

**Dans le compositeur**, quelques **politiques d'adaptation**, qu'il faudra réécrire pour Win32 ou, mieux, remonter dans un cœur commun (§2) :

| Politique | Où | Équivalent Windows |
|---|---|---|
| Dialogue = toplevel avec parent ; en X11, transitoire ou de type autre que `Normal` | `shell.rs:379-413` (`map_window`), `xwayland.rs:34-37` (`is_dialog`), `shell.rs:417-452` (`manage` → `with_parent` / `as_dialog`) | fenêtre possédée, classe `#32770`, `WS_POPUP` sans barre, §3.3 |
| Un dialogue n'est pas une fenêtre de son appli (ni « Ouvrir sur », ni jeu) | `shell.rs:439-441` | idem |
| Barre de titre propre ou non, taille demandée + barre | `shell.rs:417-460`, `handlers/mod.rs:330` | toujours « barre propre » sous Windows |
| **Les demandes de maximisation sont refusées**, l'état est redit au client | `handlers/xdg_shell.rs:63-69,169` (`refuse_maximize`), `xwayland.rs:486-490,301` | remaximiser une fenêtre que l'utilisateur restaure, §3.4 |
| Plein écran → écran ancré | `handlers/xdg_shell.rs:36-60`, `xwayland.rs:40,472` | détection §3.4 et §4.2 |
| Fenêtre qui refuse la taille donnée (`oversized`) | `shell.rs:64,822-875` (`follow_client_size`) | §4.3 |
| Traduction en états xdg et configures X11 | `shell.rs:625-785` (`apply_arrangement`), `shell.rs:967` (`configure_x11`) | `ShowWindow` / `SetWindowPos`, §3.4 |
| Zone réservée = zones exclusives du layer-shell | `panels.rs:290` → `desk.set_reserved` | AppBar → `rcWork`, §3.1 |
| Glisser vers un autre écran | `shell.rs:786` (`drag_from_client`), `input.rs:1074` (`drop_on_screen`) | `EVENT_SYSTEM_MOVESIZEEND`, §3.4 |
| `Super` seul : lanceur, clavier vers le lanceur toujours là | `ipc.rs:517` (`toggle_launcher`) | crochet clavier, §3.6 |
| Panneaux admis par-dessus un jeu | `panels.rs:138` (`OVER_GAME`) | §3.1, `ABN_FULLSCREENAPP` |

### 1.4 Sources de données

| Donnée | Fichier | Mécanisme actuel | Lié à Linux ? |
|---|---|---|---|
| Jeux Steam + temps de jeu | `dock/src/steam.rs` | `~/.local/share/Steam` ou `~/.steam/steam` (l.94-96), `libraryfolders.vdf`, `appmanifest_*.acf` (`parse_manifest` l.55), `userdata/*/config/localconfig.vdf` (l.331-342) ; lancement `steam steam://rungameid/N` | Formats portables, chemins Linux |
| Notes de jeux | `dock/src/model/widgets.rs` | `game_notes.json` | Le chemin |
| « Vie quotidienne » | `dock/src/backend/tasks.rs`, appel `app.rs:1313` | HTTP (`ureq`), jeton `[spatial] tasks_token` | Non |
| « Tâches des projets » (Kama-Foundry) | `dock/src/backend/foundry.rs`, appel `app.rs:1367` | HTTP (`ureq`), `[spatial] foundry_token` | Non |
| « Agenda · 7 jours » | `model/widgets.rs` (`mock_default`) | **Simulé**, aucune source réelle | — |
| Recherche d'applis | `apps/src/catalog.rs` ; recherche pure `dock/src/model/launcher.rs:81-163` (`fold`, `filter_apps`) ; surveillance `backend/installed.rs` (empreinte toutes les 3 s) | fichiers `.desktop` XDG | Catalogue : oui. Recherche : non |
| Notifications | `backend/notify.rs` (zbus) ; file d'attente pure `model/notify.rs` | le dock **est** le serveur `org.freedesktop.Notifications` | Oui |
| Réseau | `backend/services.rs` | `nmcli` : marche/arrêt + nom de la connexion (pas de liste Wi-Fi) | Oui |
| Bluetooth | `services.rs` | `bluetoothctl` | Oui |
| Volume, mixeur, vumètres | `backend/audio.rs` | `pactl`/`parec` ; `playerctl` pour les touches multimédia | Oui |
| Luminosité | `backend/backlight.rs`, `services.rs` | `/sys/class/backlight`, `ddcutil` | Oui |
| Batterie | `backend/battery.rs` | `upower` | Oui |
| Zone de notification | `backend/tray.rs` (SNI), `backend/xembed.rs` (X11) | D-Bus + X11 | Oui |
| Syncthing | `backend/syncthing.rs` | REST local + `config.xml` | Le chemin |
| Session | `ipc/src/lib.rs` (`SessionAction::command`) | `systemctl` ; déconnexion = `Quit` du compositeur | Oui |
| Horloge | `backend/clock.rs` | chrono | Non |
| Nom de l'utilisateur | `dock/src/app.rs:3225` | `/etc/passwd` | Oui |
| Lancement d'applis | `dock/src/app.rs:3212` (`spawn`) | `sh -c "… &"` | Oui |

Chaque service du dock a déjà une version simulée (`backend/mock.rs`, options `--mock` et `--backends`). C'est l'abstraction dont on partira.

### 1.5 Entrées et raccourcis

- **Compositeur** :
  - `input.rs` (1 811 lignes, `InputBackend` de Smithay) : test de survol (l.1560), glisser par la barre de titre, redimensionnement des dialogues, contraintes du pointeur, double-clic ;
  - `shortcuts.rs:119` `action_for` : décision pure, mais typée en `Keysym` xkb ;
  - `game.rs` : tap de `Super` seul.
- **Raccourcis** (`shortcuts.rs:45-180`) : `Super+Entrée`, `Super+S`, `Super+L`, `Super+R`, `Super+Échap`, `Super+Maj+E` / `Ctrl+Alt+Retour arrière`, `Alt+Tab`, `Impr`, touches multimédia et de luminosité (renvoyées au dock par `Event::Media` / `Event::Brightness`), `Ctrl+Alt+F1-12`. **`Super` seul ouvre le lanceur** (`ipc.rs:517`). En imbriqué, `Alt` remplace `Super` (`ModKey`, l.10).
- **Souris** : `Super+glisser` n'existe plus. La règle d'or est désormais : sur une application, la souris ne fait que ce que fait l'application ; le shell n'agit que par ses surfaces (spec, « Règle d'or de la souris »).
- **Dock** : le clic sur une appli de la barre est une décision pure (`model/bar.rs:94-160` : `indicator`, `left_click`, `launcher_screen`), tout comme le menu (`menu`, l.194) et le rangement des favoris (`reorder`, `pin`, `unpin`).

### 1.6 Écarts relevés pendant la cartographie

- La règle « une ou deux fenêtres par écran » de la demande initiale n'existe pas : **une** fenêtre affichée par écran. La spec le dit maintenant en toutes lettres : deux choses sur un écran sont « deux fenêtres choisies tour à tour par sa barre latérale ».
- Le sélecteur « 1 · Hyperdrive / 2 · Or Métallique » n'existe que dans `docs/nouveau_design/coquille_desktop_shell.html:1866-1867`. Le code a les thèmes `light`, `dark` et `gold`. Il n'a aucun espace de travail.
- Le « Wi-Fi » du code est un interrupteur réseau `nmcli`.
- `docs/etat.md:140` n'est toujours pas à jour : « Tâches des projets » y est dit simulé, alors que l'API Foundry est branchée (`app.rs:1367`). Seul l'Agenda est simulé.
- La section de configuration des jetons s'appelle encore `[spatial]` (`config/config.toml:160`), un nom hérité du mode disparu. C'est à garder en tête si le schéma est partagé avec Windows.
- **Le dépôt n'a pas de fichier de licence** (aucun `LICENSE`, aucun champ `license` dans les `Cargo.toml`). Cela compte pour §4.6.

---

## 2. Architecture cible

### 2.1 Principe : un cœur sans effets, des backends qui appliquent

Le code suit déjà la règle « le modèle décide, le compositeur applique » (`crates/model/src/lib.rs:1-8`). On l'étend d'un cran :

- **cœur commun** : il reçoit des **événements** neutres (une fenêtre apparaît, un écran change, l'utilisateur a lâché une fenêtre ici). Il fait les opérations sur `Desk` et rend des **effets** (placer, montrer, donner le focus, réduire, pousser le `Snapshot`). Il ne fait aucune I/O, il est testable comme le modèle ;
- **backend Smithay** (le compositeur) : il traduit les rappels Smithay en événements et les effets en configures xdg / X11 ;
- **backend Win32** (`coquille-win`) : il traduit les WinEvents en événements et les effets en appels `ShowWindow` / `SetWindowPos`.

Le format « événements → effets » vaut mieux qu'un trait à rappels pour le cœur. Il garde le cœur sans état système, il se teste sans fenêtre, et Smithay comme Win32 ont des contraintes de fil différentes (boucle calloop d'un côté, pompe de messages de l'autre). Le **trait `Platform`** demandé existe, mais **côté backend** : c'est l'interface que le pilote d'effets utilise.

### 2.2 Le trait `Platform` et les événements

Esquisse (noms en anglais, comme le code) :

```rust
//! crates/wm-core/src/platform.rs: what the shell core needs from a window system.

/// A screen as the window system describes it.
pub struct ScreenDesc {
    pub id: OutputId,              // stable for the session (not an HMONITOR)
    pub name: String,              // DRM connector, or Windows monitor device path
    pub rect: Rect,                // global layout, logical pixels
    pub scale: Scale,
    pub work_area: Insets,         // what the system itself keeps (Explorer's taskbar...)
}

pub enum WindowKind { Normal, Dialog { parent: Option<WindowId> } }

pub struct NewWindow {
    pub id: WindowId,
    pub app: Option<AppKey>,       // app_id / WM_CLASS / AUMID / exe
    pub title: String,
    pub kind: WindowKind,          // -> OpenRequest::with_parent / as_dialog
    pub preferred_size: Option<Size>,
    pub fullscreen: Option<OutputId>,
    pub own_titlebar: bool,        // always true on Windows
}

/// What happens, as the core hears it.
pub enum PlatformEvent {
    ScreensChanged(Vec<ScreenDesc>),
    WindowAppeared(NewWindow),
    WindowGone(WindowId),
    TitleChanged { id: WindowId, title: String },
    /// The user (or the app) gave the focus elsewhere: the core follows.
    Focused(Option<WindowId>),
    FullscreenChanged { id: WindowId, on: bool, output: Option<OutputId> },
    /// The app asked to be maximized or restored: refused, state told again.
    MaximizeAsked { id: WindowId },
    Minimized { id: WindowId, on: bool },
    /// The app asks to be shown (tray icon, second launch): `Desk::activate`.
    ActivationAsked { id: WindowId },
    /// The user moved a window by its own title bar and let go.
    MovedByUser { id: WindowId, cursor: Point, output: OutputId },
    /// The window refused the size it was given.
    SizeRefused { id: WindowId, actual: Rect },
    Shortcut(Action),
    ModifierTap,
}

/// What a backend can do. The core asks through effects; a driver calls this.
pub trait Platform {
    fn screens(&self) -> Vec<ScreenDesc>;
    /// Keeps a band along an edge of a screen (the side bar): AppBar on
    /// Windows, layer-shell exclusive zone on Linux. Returns the new usable area.
    fn reserve(&mut self, screen: OutputId, edge: Edge, thickness: i32) -> Result<Rect>;
    /// Size, position, maximized/fullscreen state, stacking.
    fn place(&mut self, id: WindowId, geometry: &WindowGeometry) -> Result<()>;
    fn focus(&mut self, id: WindowId) -> Result<()>;
    fn set_minimized(&mut self, id: WindowId, minimized: bool) -> Result<()>;
    /// Asks politely (xdg close / WM_CLOSE), never kills.
    fn close(&mut self, id: WindowId) -> Result<()>;
    fn launch(&mut self, app: &LaunchSpec) -> Result<()>;
}

/// The core: pure, owns the `Desk`.
pub struct ShellCore { desk: Desk, /* ids, the launcher's screen, ... */ }
impl ShellCore {
    pub fn handle(&mut self, now: Instant, event: PlatformEvent) -> Vec<Effect>;
    pub fn command(&mut self, now: Instant, command: coquille_ipc::Command) -> Vec<Effect>;
    pub fn snapshot(&self) -> coquille_ipc::Snapshot;
}
pub enum Effect { Place(WindowGeometry), Focus(WindowId), Minimize(WindowId, bool),
                  Close(WindowId), Launch(LaunchSpec), Broadcast(coquille_ipc::Event) }
```

Il n'y a plus de `set_visible` (masquer sans réduire) : le modèle n'en a pas besoin (§3.5).

**État du système** (son, réseau…) : le trait existe déjà sous la forme des énumérations `backend::Update` et `backend::Request` du dock (`dock/src/backend/mod.rs:102-200`). On les garde. Chaque service reçoit un module par système :

```
dock/src/backend/
  mod.rs            (Backend, Update, Request: unchanged, shared)
  mock.rs           (shared)
  linux/{audio,services,notify,tray,xembed,battery,backlight}.rs
  windows/{audio,network,radios,brightness,battery,notify,tray,session}.rs
```

Le choix se fait par `#[cfg(target_os = …)]`, pas à l'exécution. Le catalogue d'applis suit le même schéma (§2.4).

### 2.3 Qui va où

| Élément | Cœur commun | Backend Smithay (Linux) | Backend Win32 |
|---|---|---|---|
| Règles de placement, dialogues, mode jeu (décisions) | `crates/model` (tel quel) | — | — |
| Politiques d'adaptation (dialogue → `as_dialog`, refus de maximiser, écran visé par un plein écran, rôles des écrans par défaut, taille refusée) | nouvelle crate `crates/wm-core` (extraites de `shell.rs`, `ipc.rs`, `main.rs`) | appelle `wm-core` | appelle `wm-core` |
| Construction du `Snapshot`, interprétation des `Command` | `wm-core` (extraites de `ipc.rs:356-515`) | transport : socket Unix | transport : tube nommé |
| Décision des raccourcis (`action_for`) | `wm-core`, retypée sur une touche neutre | traduction des `Keysym` | traduction des `VK_*` |
| `ModTap` (décision) | `wm-core` (`game.rs:8-30`) | `input.rs` | crochet bas niveau (§3.6) |
| Fond d'écran procédural (gold) | crate `wallpaper` (partie tiny-skia de `wallpaper.rs`) | texture GLES | PNG + `IDesktopWallpaper` |
| Rendu de la scène, verre, ombres, coins, décorations, Alt+Tab | — | `compositor` (inchangé) | DWM (Acrylic, coins et ombres natifs) ou verre maison (§2.5) ; Alt+Tab de Windows |
| Protocole IPC (types) | `crates/ipc` | — | — |
| Configuration | `crates/config` + schéma strict de `compositor/src/config.rs` remonté dans `wm-core` | sections Linux | sections Windows (`[outputs]` en noms Windows) |
| Interface du dock et de Paramètres | `crates/dock` (`model/`, `ui/`), `crates/ui`, `crates/settings` | surfaces `iced_layershell` | surfaces iced/winit + Win32 (§2.5) |
| Services système | `Update`/`Request`, `model/*` | `backend/linux/*` | `backend/windows/*` |
| Catalogue d'applis, icônes, lancement | trait `AppCatalog` dans `crates/apps` | `.desktop` (actuel) | `shell:AppsFolder`, §2.4 |
| Steam | `dock/src/steam.rs` (formats VDF) | chemins `~/.local/share/Steam` | chemin du registre `SteamPath` |

**Organisation du workspace** :

- nouvelles crates `crates/wm-core` (pure) et `crates/win` (binaire `coquille-win`, `#![cfg(windows)]`, dépend de `windows` 0.62) ;
- `compositor`, `files`, `keyring` et `polkit` restent membres. Leurs dépendances Linux passent sous `[target.'cfg(target_os = "linux")'.dependencies]`, et leur `main` ne compile que sous Linux (un `main` vide ailleurs). Ainsi `cargo build` à la racine marche sur les deux systèmes ;
- dans le dock, `iced_layershell`, `zbus`, `system-tray` et `x11rb` passent sous `cfg(target_os = "linux")`.

La contrainte de version entre `iced_layershell` et Smithay (`vendor/README.md` : `winit-core` 0.31.0-beta.3) ne concerne pas Windows.

### 2.4 Catalogue d'applications

`crates/apps` devient un trait, avec deux mises en œuvre :

```rust
pub trait AppCatalog {
    fn load(&self, languages: &[String]) -> Vec<App>;      // App stays as it is
    fn fingerprint(&self) -> u64;                           // for backend/installed.rs
    fn icon(&self, app: &App, size: u32) -> Option<Rgba8>;  // decoded pixels
    fn launch(&self, app: &App, action: Option<&AppAction>) -> io::Result<()>;
}
```

`App.command` (une ligne pour `sh`) ne convient pas à Windows. Il faut ajouter un `LaunchSpec` (`Exec { argv }`, `ShellItem { parsing_name }`, `Aumid(String)`, `Url(String)`). Sous Linux, `LaunchSpec::Exec` garde le comportement actuel de `spawn` (`app.rs:3212`).

Sous Windows, on énumère `FOLDERID_AppsFolder` (`SHGetKnownFolderItem` puis `IEnumShellItems`). C'est la liste du menu Démarrer, applis UWP comprises, avec AUMID et nom affiché. Icônes : `IShellItemImageFactory::GetImage`. Lancement : `ShellExecuteExW` sur `shell:AppsFolder\<AUMID>`, ou `IApplicationActivationManager::ActivateApplication` pour une appli UWP.

### 2.5 Stratégies pour l'interface

Il s'agit d'afficher les barres latérales, le lanceur, les cartes, les popovers et les toasts avec le même rendu.

| | **A. iced commun, surfaces par système** (recommandée) | **B. Réécrire l'interface dans un toolkit qui a déjà les deux** (Tauri/web comme Seelen UI, ou Slint) | **C. A + verre maison par capture d'écran** |
|---|---|---|---|
| Principe | `ui/*` et `model/*` du dock restent tels quels. Une façade `Surfaces` remplace les usages d'`iced_layershell` (`layershell_open`, `NewLayerShellSettings`, `#[to_layer_message]`) : sous Linux elle les appelle, sous Windows elle ouvre des fenêtres iced (`iced::daemon`, multi-fenêtres) et règle leur `HWND` | Une interface HTML/CSS (le prototype `coquille_desktop_shell.html` existe déjà) ou Slint. AppBar et fenêtres Win32 côté natif, layer-shell côté Linux (gtk-layer-shell + WebKitGTK pour Tauri) | Comme A. Le fond flouté vient d'une capture de l'écran (Windows.Graphics.Capture) **sans nos fenêtres** (`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`), floutée par un shader wgpu (Dual Kawase et `liquid_glass` portés en WGSL) dans un widget `shader` d'iced |
| Verre dépoli (barres, lanceur, popovers) | DWM : `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW` (Acrylic), via `window-vibrancy` 0.8.1 ou un appel direct. Il couvre **une fenêtre entière**, et ne suit pas la forme des pixels | Acrylic ou Mica de la même façon (Tauri s'appuie sur `window-vibrancy`) | Forme des pixels, comme sous Linux : rendu **fidèle** |
| Verre liquide (toasts) | aucun équivalent : de l'Acrylic sur chaque capsule (une fenêtre par toast) | idem, ou un faux verre en CSS | réfraction identique |
| Réutilisation | dock ≈ 17 900 lignes gardées, sauf `app.rs` (façade) et `backend/` | `model/*` gardé (exposé à l'interface), **toute la vue est à refaire** | comme A |
| Effort | 3-5 sem. (façade + fenêtres Windows) | 3-5 mois | A + 2-3 sem. |
| Avantages | même code, même rendu hors verre ; Linux inchangé | transparence et flou bien maîtrisés sous Windows (WebView2) ; maquette HTML réutilisable | fidélité visuelle totale |
| Inconvénients | **transparence wgpu sous Windows à prouver** (ci-dessous) ; verre approximatif | deux piles d'interface pendant la transition ; WebView2 lourd en mémoire par fenêtre ; s'éloigne du choix iced documenté | coût GPU de la capture ; capture par écran ; cadre jaune de capture à retirer (`IsBorderRequired`, Windows 11) ; délai d'une image ; contenus protégés capturés en noir |

**La transparence de wgpu sous Windows est le point à vérifier en premier.**

- Avec une chaîne d'échange DXGI liée directement au `HWND`, l'alpha est ignoré.
- Il faut une présentation par DirectComposition. wgpu la propose côté D3D12 (`Dx12SwapchainKind::DxgiFromVisual`, option `presentation_system`), mais iced 0.14 ne l'expose pas. Il faudra sans doute l'activer dans la copie `vendor/iced_wgpu`, qui existe déjà.
- Des retours signalent des fonds blancs avec les fenêtres décorées ([wgpu-py #775](https://github.com/pygfx/wgpu-py/pull/775)) et des modes alpha refusés selon le GPU ([wgpu #5661](https://github.com/gfx-rs/wgpu/issues/5661)).
- Le dépôt est en wgpu 27, la version actuelle est la 30 (crates.io, 12 novembre 2026).
- Le moteur tiny-skia d'iced (softbuffer, GDI) n'a pas d'alpha par pixel sous Windows.

**Recommandation : A**, avec un verre DWM Acrylic en v1. C devient une phase optionnelle si l'écart visuel gêne. La façade `Surfaces` décrit chaque surface par son **rôle** :

```rust
pub enum SurfaceRole { SideBar, Home, Launcher, Controls, Osd, Toasts, Popup { parent } }
pub struct SurfaceSpec {
    pub role: SurfaceRole, pub screen: OutputRole,
    pub anchor: Anchors, pub size: Option<(u32, u32)>,
    pub exclusive: Option<i32>, pub keyboard: Keyboard, pub glass: Vec<GlassShape>,
}
```

| Rôle | Sous Linux (actuel) | Sous Windows |
|---|---|---|
| `SideBar` (`coquille-dock`) | `Layer::Top`, zone exclusive, une par écran | AppBar par écran (§3.1), `WS_EX_TOOLWINDOW`, sans décoration, toujours au-dessus |
| `Home` (`coquille-home`) | `Layer::Bottom`, quatre bords | fenêtre posée sur `rcWork`, maintenue au fond (`HWND_BOTTOM`, voir §3.5) |
| `Launcher`, `Controls`, `Osd`, `Toasts` | `Layer::Overlay` | fenêtres `WS_EX_TOOLWINDOW` au-dessus. **Jamais aux dimensions exactes du moniteur** : Windows les prendrait pour une appli plein écran (§3.1, `ABN_FULLSCREENAPP`). Elles prennent `rcWork` |
| `Popup` | popup layer-shell | fenêtre `WS_POPUP` possédée par la surface mère |
| `glass` | `Command::SetGlass` au compositeur | backdrop DWM de la fenêtre (A) ou entrée du shader de flou (C) |

L'accès au `HWND` d'une fenêtre iced passe par `raw-window-handle` (0.6). **À vérifier dans iced 0.14** : quelle fonction de `iced::window` l'expose, et ce que `PlatformSpecific` propose sous Windows (barre des tâches, coins, ombre).

### 2.6 Ordre de refactorisation sans jamais casser Linux

À chaque étape :

- `scripts/ci.sh` passe ;
- une session imbriquée (`scripts/debug.sh -- --screenshot …`) donne la même capture qu'avant ;
- le comportement sous Linux ne change pas.

0. **Garde-fou** : ajouter à `scripts/ci.sh` un `cargo check --target x86_64-pc-windows-gnu` limité aux crates censées être portables (`model`, `ipc`, `config`, `theme`, puis `wm-core`, `ui`, `dock`, `settings` au fur et à mesure). Le `check` n'a pas besoin d'éditeur de liens. Une régression de portabilité se voit alors tout de suite.
1. **Chemins** : un module `paths` dans `crates/config` (dossiers de configuration, d'état, d'exécution) remplace les lectures directes de `HOME`/`XDG_*`. Sous Linux, mêmes valeurs ; un test le vérifie.
2. **Transport IPC** : `coquille_ipc::transport` (connexion, écoute) avec l'implémentation Unix actuelle. Le format ne change pas.
3. **`wm-core`** : y déplacer la construction du `Snapshot` et l'interprétation des `Command` (`ipc.rs:356-515`), puis les politiques de `manage` / `map_window` (`is_dialog` compris), et la partie pure de `game.rs` et `shortcuts.rs`. Le compositeur les appelle. Les tests suivent leur code.
4. **Catalogue d'applis** : le trait `AppCatalog` avec l'implémentation freedesktop actuelle ; `LaunchSpec` à côté de `command`.
5. **Dock, façade `Surfaces`** : remplacer les 30 usages directs d'`iced_layershell` (`app.rs`, `ui/opaque.rs`). C'est l'étape la plus risquée pour Linux : à faire surface par surface, avec une capture comparée à chaque fois. Le ticket 36 a déjà ramené les surfaces à six rôles stables, ce qui facilite le travail.
6. **Dock, `backend/linux/`** : déplacement pur des modules, sous `cfg`.
7. **Steam** : racine Steam passée en paramètre (registre sous Windows).

Ensuite seulement, on écrit le code Windows (`crates/win`, `backend/windows/`, surfaces Windows), sans toucher aux chemins Linux.

---

## 3. Correspondance sous Windows, fonctionnalité par fonctionnalité

### 3.0 Crates et versions (vérifiées sur crates.io le 30 novembre 2026)

| Crate | Version actuelle | Usage |
|---|---|---|
| `windows` (windows-rs) | **0.62.2** (6 octobre 2025, toujours la dernière publiée) | Win32 + WinRT, COM, `implement` pour les rappels |
| `windows-sys` | 0.61.2 | variante sans COM ni WinRT, plus légère, si `coquille-win` n'a besoin que de Win32 |
| `windows-registry` | (famille windows-rs) | lecture de `SteamPath`, `AppsUseLightTheme` |
| `iced` | 0.14.0 (le dépôt l'utilise) | interface |
| `wgpu` | 30.0.2 (le dépôt est en 27.0.1, imposé par iced 0.14) | rendu ; DirectComposition |
| `winit` | 0.30.13 | fenêtres iced |
| `window-vibrancy` | 0.8.1 | Acrylic/Mica sur nos fenêtres |
| `global-hotkey` | 0.10.0 | enveloppe `RegisterHotKey` ; ne gère pas `Super` seul |
| `tray-icon` | 0.27.0 | **crée** une icône de zone de notification ; ne sert pas à **héberger** celles des autres |
| `windows-capture` | 2.0.1 | enveloppe Windows.Graphics.Capture (option C) |
| `tokio` | (workspace, `net`) | `tokio::net::windows::named_pipe` pour l'IPC |

Fonctionnalités `windows` à activer (noms à confirmer dans la doc 0.62) : `Win32_UI_WindowsAndMessaging`, `Win32_UI_Accessibility` (`SetWinEventHook`), `Win32_UI_Shell`, `Win32_Graphics_Dwm`, `Win32_Graphics_Gdi`, `Win32_UI_HiDpi`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_System_Threading`, `Win32_System_Com`, `Win32_UI_Shell_PropertiesSystem`, `Win32_Media_Audio`, `Win32_Media_Audio_Endpoints`, `Win32_NetworkManagement_WiFi`, `Win32_Devices_Display`, `Win32_System_Power`, `Win32_System_Shutdown`, `UI_Notifications_Management`, `Devices_Radios`, `Devices_Bluetooth`, `Media_Control`.

Règles générales pour `coquille-win` :

- **déclarer la DPI par moniteur v2** dans le manifeste. Toutes les coordonnées Win32 sont alors physiques, et le modèle reste en logique. On convertit par écran : `physique = origine_physique_du_moniteur + rect × échelle`, l'échelle venant de `GetDpiForMonitor` ;
- **un fil Win32 dédié** avec sa pompe de messages, pour les crochets et les fenêtres invisibles. Le cœur tourne sur ce fil ou reçoit des messages par canal. Rien de bloquant n'y passe (même règle que « D-Bus jamais sur le fil du compositeur », `CLAUDE.md`).

### 3.1 Barres latérales en AppBar

**Ce qu'elles remplacent** : les surfaces `coquille-dock` (`Layer::Top`, zone exclusive, une par écran) et `desk.set_reserved` (`panels.rs:290`).

**Mise en œuvre** :

- `SHAppBarMessage` : `ABM_NEW` avec un `uCallbackMessage`, puis la négociation `ABM_QUERYPOS` → ajustement → `ABM_SETPOS`, avec `uEdge = ABE_LEFT` ou `ABE_RIGHT` (selon `[dock.screens]`), sur le rectangle **du moniteur visé** ;
- on recommence sur `ABN_POSCHANGED` ;
- `ABM_ACTIVATE` sur `WM_ACTIVATE`, `ABM_WINDOWPOSCHANGED` sur `WM_WINDOWPOSCHANGED`, `ABM_REMOVE` à la fermeture.

Une AppBar par écran, de la largeur de la barre (48 px par défaut, `[dock] icon_size` + 24). Explorer recalcule alors le `rcWork` de chaque moniteur (`GetMonitorInfoW`). **C'est exactement le `usable()` du modèle** (`desk.rs:760`) : `reserve()` relit `rcWork` et appelle `desk.set_reserved`.

**Limites** :

- **c'est Explorer qui gère les AppBars** (le message va à `Shell_TrayWnd`). Sans Explorer (§3.11), il faut fixer la zone de travail soi-même avec `SystemParametersInfoW(SPI_SETWORKAREA)` par moniteur ;
- **`ABN_FULLSCREENAPP`** prévient l'AppBar qu'une appli plein écran occupe son moniteur. La barre doit alors disparaître : c'est la règle « elle disparaît sur l'écran d'un jeu ancré » de la spec. À brancher sur l'état ancré du `Desk`, qui reste la référence ;
- les AppBars sur des moniteurs secondaires à DPI différentes sont peu documentées : le rectangle est en pixels physiques pour un processus DPI v2. **À vérifier sur les trois écrans** ;
- une AppBar qui meurt sans `ABM_REMOVE` peut laisser la zone réservée jusqu'à ce qu'Explorer s'en aperçoive. Le superviseur s'en charge (§4.5).

### 3.2 Suivi des fenêtres

**Ce qu'il remplace** : les rappels Smithay `new_toplevel`, `map`/`unmap`, titre, plein écran, maximisation, xdg-activation, et les rappels de l'XWM.

**Mise en œuvre** : `SetWinEventHook(min, max, None, proc, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)`, sur le fil qui a une pompe de messages. En dehors du contexte, aucune DLL n'est injectée, et les événements des processus élevés arrivent aussi. On ne garde que `idObject == OBJID_WINDOW && idChild == CHILDID_SELF`.

| Événement | Usage |
|---|---|
| `EVENT_OBJECT_SHOW` / `EVENT_OBJECT_UNCLOAKED` | apparition → filtre (§3.3) → `WindowAppeared`. Les applis UWP apparaissent par *uncloak* |
| `EVENT_OBJECT_DESTROY` / `EVENT_OBJECT_HIDE` / `EVENT_OBJECT_CLOAKED` | disparition (attention : `HIDE` peut être temporaire) |
| `EVENT_SYSTEM_FOREGROUND` | `Focused`, ou `ActivationAsked` quand l'appli s'est mise elle-même devant (équivalent de xdg-activation, `Desk::activate`) |
| `EVENT_SYSTEM_MINIMIZESTART` / `MINIMIZEEND` | `Minimized` |
| `EVENT_SYSTEM_MOVESIZESTART` / `MOVESIZEEND` | glisser par la barre de titre (zones de dépôt, puis `MovedByUser`) |
| `EVENT_OBJECT_NAMECHANGE` | `TitleChanged` |
| `EVENT_OBJECT_LOCATIONCHANGE` | plein écran, restauration par l'appli (`MaximizeAsked`, §3.4), taille refusée. **Très bavard** : filtrer par fenêtre gérée et regrouper par image |

Au démarrage, `EnumWindows` passe aussi les fenêtres déjà ouvertes au filtre.

**Identifiants** : `WindowId` vient d'un compteur avec une table `HWND ↔ WindowId`. Un `HWND` peut être réutilisé après destruction. `OutputId` vient aussi d'un compteur, associé au chemin du moniteur (`QueryDisplayConfig` + `DisplayConfigGetDeviceInfo`, `monitorDevicePath`), pas au `HMONITOR`, qui change à chaque reconfiguration.

**`AppKey`**, dans cet ordre :

1. l'AUMID (`SHGetPropertyStoreForWindow` → `PKEY_AppUserModel_ID`), sinon celui du processus ;
2. pour un jeu Steam : `steam_app_<id>`, retrouvé en comparant le chemin de l'exécutable aux dossiers `steamapps/common/<installdir>` des `appmanifest` (à ajouter à `parse_manifest`, qui ne lit pas encore `installdir`, `steam.rs:55`). Ainsi `AppKey::is_game()` (`ids.rs:38`), donc « un jeu s'ouvre au centre et ne change jamais d'écran », marche sans changement ;
3. sinon, le nom de l'exécutable (`QueryFullProcessImageNameW`) en minuscules.

**Limite** : les WinEvents sont asynchrones. Une fenêtre est **déjà visible** quand on l'apprend, et elle peut s'afficher une image à sa place d'origine avant d'être maximisée (§4.3).

### 3.3 Filtrer les vraies fenêtres d'application

Le filtre reprend les critères de la liste Alt+Tab, plus ceux de komorebi et de Seelen UI (décrits publiquement, voir §4.6). Une fenêtre est **gérée** si :

- `IsWindowVisible` et ni `WS_CHILD` ni `WS_DISABLED` ;
- elle **n'est pas masquée par le système** : `DwmGetWindowAttribute(DWMWA_CLOAKED)` vaut 0. `DWM_CLOAKED_SHELL` : autre bureau virtuel, appli UWP suspendue. `DWM_CLOAKED_APP` : l'appli se cache elle-même ;
- `WS_EX_TOOLWINDOW` est absent, sauf si `WS_EX_APPWINDOW` est présent, et `WS_EX_NOACTIVATE` est absent ;
- sa classe n'est pas sur une liste d'exclusion : `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`, `Progman`, `WorkerW`, `Windows.UI.Core.CoreWindow` en premier niveau, `XamlExplorerHostIslandWindow`, nos propres fenêtres (`WINEVENT_SKIPOWNPROCESS` aide), plus une liste configurable ;
- **le type de fenêtre** se lit comme `is_dialog` le fait pour X11 (`xwayland.rs:34-37`) :
  - un **propriétaire** géré (`GetWindow(GW_OWNER)`) → `OpenRequest::with_parent` : le dialogue flotte, centré sur sa fenêtre ;
  - pas de propriétaire, mais la classe `#32770`, `WS_EX_DLGMODALFRAME`, ou `WS_POPUP` sans `WS_CAPTION` (écran de démarrage, assistant) → **`OpenRequest::as_dialog`**, qui existe déjà (`desk.rs:79-83`) ;
  - sinon → fenêtre normale, qui couvre son écran. Le modèle n'a rien à changer ;
- **UWP** : la fenêtre visible est `ApplicationFrameWindow` (processus `ApplicationFrameHost.exe`). L'identité vient de la `Windows.UI.Core.CoreWindow` enfant, du processus de l'appli, ou de l'AUMID de la fenêtre-cadre ;
- **ignorées et laissées libres** : les fenêtres d'un processus élevé (§4.1) et celles des règles d'exclusion de jeux (§4.2).

### 3.4 Placement (`SetWindowPos`, `rcWork`, bordures invisibles)

Une fenêtre normale prend `usable()`, c'est-à-dire `rcWork` quand la barre est une AppBar. Deux façons de l'appliquer :

1. **Maximisation native (recommandée par défaut)** : `ShowWindow(hwnd, SW_MAXIMIZE)` quand la fenêtre a `WS_MAXIMIZEBOX`.
   - Windows maximise sur le `rcWork` **de son moniteur**. L'appli **se sait maximisée** : c'est l'équivalent de `ToplevelState::Maximized` (`shell.rs:707`).
   - Windows 11 ne donne à une fenêtre maximisée **ni coins arrondis ni ombre**, ce qui est exactement la spec (« une fenêtre sur tout son écran a des coins carrés et touche les bords »).
   - Il n'y a pas de bordure invisible à corriger.
   - Pour changer d'écran : `SW_RESTORE`, puis `SetWindowPos` dans `rcWork` de l'écran cible, puis `SW_MAXIMIZE`.
2. **`SetWindowPos` sur `rcWork`, corrigé des bordures invisibles**, pour les fenêtres sans bouton agrandir ou qui refusent la maximisation.
   - Sous Windows 10 et 11, `GetWindowRect` inclut une bordure de redimensionnement invisible (environ 7 px à 100 % à gauche, à droite et en bas). On lit `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`. On en déduit `marge = WindowRect − ExtendedFrameBounds` sur chaque côté, et on place `rcWork` élargi de cette marge.
   - Toujours avec `SWP_NOACTIVATE | SWP_NOZORDER` (l'ordre est réglé à part) et **`SWP_ASYNCWINDOWPOS` pour toute fenêtre d'un autre fil**. Sinon une appli figée (`IsHungAppWindow`) bloque notre fil.
   - Relire ensuite le résultat. Une fenêtre qui garde une autre taille donne `SizeRefused` (§4.3).

**Refuser la maximisation, version Windows.** La spec ignore les demandes de maximisation des applis et leur redit leur état (`refuse_maximize`, `xdg_shell.rs:169`). Sous Windows, l'utilisateur peut **restaurer** une fenêtre par le bouton de sa barre ou par un double-clic. On l'observe par `LOCATIONCHANGE` avec `IsZoomed() == false`, et on la remaximise. On ne retire pas `WS_MAXIMIZEBOX` du style des fenêtres des autres (`SetWindowLongPtr` d'un autre processus) : certaines applis le remettent ou le comprennent mal.

**Dialogues** : `SetWindowPos(SWP_NOSIZE)` au rectangle centré que donne le modèle (à 8 px au moins des bords). On ne touche jamais à leur taille. Ils gardent les coins de 8 px et l'ombre de DWM, au lieu des 12 px de la spec.

**Ordre d'empilement** : la fenêtre affichée de chaque écran (`Desk::shown`) passe au-dessus (`hWndInsertAfter = HWND_TOP`). Les dialogues et les fenêtres « par-dessus le jeu » (`over_game`, `of_game`) restent au-dessus de leur parent ou du jeu.

**Focus** : `SetForegroundWindow` n'aboutit que sous conditions (verrou de premier plan) : le processus doit avoir reçu la dernière entrée, ou être au premier plan. Le clic dans la barre (notre fenêtre) donne ce droit au dock, pas à `coquille-win`. Solutions :

- `AllowSetForegroundWindow` du dock vers `coquille-win` sur chaque commande `Activate` ;
- en dernier recours, l'astuce d'une touche `Alt` simulée par `SendInput`, que les gestionnaires de fenêtres connus utilisent. Elle est fragile.

**Glisser vers un autre écran** : la spec prévoit des zones de dépôt floutées au-delà de 32 px, et `Échap` pour annuler.

- **Windows ne laisse pas glisser une fenêtre maximisée** : il la restaure d'abord, et c'est la restauration qu'on observe (`MOVESIZESTART` suivi de `LOCATIONCHANGE`).
- Pendant le glisser, on affiche les zones de dépôt (des fenêtres de nos surfaces).
- Sur `MOVESIZEEND`, on prend l'écran sous le curseur (`GetCursorPos`, `MonitorFromPoint`) et on appelle `desk.move_to_screen`, qui remaximise. Sur le même écran, on remaximise simplement.
- Snap gêne ici : le désactiver (`SPI_SETWINARRANGING`), réglage global à remettre en sortie. **À prototyper.**

**DPI** : une fenêtre déplacée vers un écran d'une autre DPI reçoit `WM_DPICHANGED` et se redimensionne elle-même. On replace après `EVENT_OBJECT_LOCATIONCHANGE` (un second passage, comme `follow_client_size`, `shell.rs:822`).

### 3.5 Espaces de travail maison et multi-écran

**Il n'y a pas d'espace à masquer.**

- Chaque écran montre **une** fenêtre maximisée, celle que `Desk::shown` désigne. Les autres fenêtres de l'écran sont **sous elle** dans l'ordre d'empilement : Windows ne les montre pas, sans aucun masquage.
- La réduction native (`SW_MINIMIZE`) couvre « Réduire » (`Command::Minimize`, bouton des barres de titre) et l'affichage du lanceur toujours là. `shows_home` (`dock/src/model/launcher.rs:71`) l'affiche quand aucune fenêtre non réduite n'est sur l'écran.
- Le multi-écran est natif : chaque écran garde ses fenêtres, `move_to_screen` déplace.

Masquer resterait utile pour les bureaux virtuels de Windows (déconseillés : un seul bureau). Pour mémoire, les trois techniques et leurs défauts :

| Technique | Défauts |
|---|---|
| `ShowWindow(SW_HIDE)` | le bouton de la barre des tâches disparaît ; certaines applis se croient fermées ; **une fenêtre cachée reste invisible si le gestionnaire plante** |
| `SW_MINIMIZE` | animation ; certains jeux et lecteurs se mettent en pause |
| `DWMWA_CLOAK` | des développeurs observent `E_ACCESSDENIED` sur la fenêtre d'un autre processus (non documenté officiellement) ; les gestionnaires qui l'utilisent passeraient par des interfaces COM non documentées du shell |

**Le lanceur toujours là (`Layer::Bottom`)** : une fenêtre `WS_EX_TOOLWINDOW` sur `rcWork`, placée en `HWND_BOTTOM`. Elle force `hwndInsertAfter = HWND_BOTTOM` dans `WM_WINDOWPOSCHANGING`, pour rester au fond même quand on la clique. Elle peut prendre le clavier (la recherche) sans remonter. Il n'y a pas besoin de l'astuce `WorkerW` (fenêtre derrière les icônes du bureau). Il faut en revanche une fenêtre **sous toutes les applis mais au-dessus du bureau**.

### 3.6 Raccourcis

| Besoin | Moyen | Limites |
|---|---|---|
| Combinaisons libres (`Ctrl+Alt+Retour arrière`, `Super+Maj+E`, `Super+Échap`, `Super+R`) | `RegisterHotKey` (ou `global-hotkey` 0.10) avec `MOD_NOREPEAT` | Échoue si Explorer a déjà la combinaison : `Super+S`, `Super+R`, `Super+E`… sont prises tant qu'Explorer tourne. **`Super+L` est réservé au système** : on ne peut pas le prendre, et le verrouillage Windows (`LockWorkStation`) est de toute façon l'équivalent |
| **`Super` seul** (ouvre le lanceur) | crochet `WH_KEYBOARD_LL` + la décision pure `ModTap` (`game.rs:8-30`) | Il faut **empêcher l'ouverture du menu Démarrer** : on injecte une touche neutre entre l'appui et le relâchement de `LWin` (technique « mask key » d'AutoHotkey, VK `0xE8` non attribué) |
| `Super+Entrée`, `Super+S` (Paramètres), `Super+R` au lieu des raccourcis d'Explorer | même crochet : avaler la combinaison | Le crochet doit répondre vite : au-delà de `LowLevelHooksTimeout`, Windows le retire **sans prévenir** (depuis Windows 7). Donc aucun travail dans le crochet, juste poster un message |
| `Alt+Tab` | **laisser celui de Windows** | Celui de coquille (`switcher.rs`) est dessiné par le compositeur. Le refaire demande d'avaler `Alt+Tab` dans le crochet et de dessiner un sélecteur : hors v1 |
| Touches multimédia, luminosité | **laisser Windows** (il affiche sa propre pastille) | L'OSD de coquille (`dock/src/ui/osd.rs`) ne sert plus. Masquer la pastille de Windows passe par des procédés non documentés |
| `Impr` | outil Capture de Windows | — |

**UIPI** : les crochets bas niveau et `SendInput` ne s'appliquent pas aux fenêtres de niveau d'intégrité supérieur (§4.1).

`action_for` (`shortcuts.rs:119`) devient pure sur une touche neutre (`enum Key { Char(char), Return, Escape, Tab, … }`). Chaque backend traduit ses touches vers ce type.

### 3.7 Wi-Fi (API WLAN) et volume (Core Audio)

**Réseau**, qui remplace `nmcli` (`backend/services.rs`) :

- le code actuel ne montre qu'un interrupteur et le nom de la connexion. **Équivalent minimal** : `Windows.Networking.Connectivity.NetworkInformation.GetInternetConnectionProfile()` (nom, type, niveau de connexion) et son événement `NetworkStatusChanged` ;
- pour couper le Wi-Fi : `Windows.Devices.Radios.Radio.GetRadiosAsync()` → `SetStateAsync(Off/On)` après `Radio.RequestAccessAsync()`. Le réseau entier (`nmcli networking off`) n'a pas d'équivalent simple : on coupe les radios ;
- API WLAN si on veut plus (liste, force du signal, connexion) : `WlanOpenHandle`, `WlanEnumInterfaces`, `WlanQueryInterface(wlan_intf_opcode_current_connection)`, `WlanScan`, `WlanGetAvailableNetworkList`, `WlanConnect`, `WlanRegisterNotification` ;
- **limite importante** : depuis Windows 11 24H2, `WlanGetAvailableNetworkList`, `WlanGetNetworkBssList`, `WlanScan` et `WlanQueryInterface` renvoient « accès refusé » **sans le consentement de localisation** (« Autoriser les applications de bureau à accéder à votre position »). Microsoft conseille `WlanConnectionProfileDetails.GetConnectedSsid` pour le seul SSID connecté ([doc Microsoft](https://learn.microsoft.com/en-us/windows/win32/nativewifi/wi-fi-access-location-changes)). C'est une raison de plus de garder le comportement minimal actuel.

**Son**, qui remplace `pactl`/`parec` (`audio.rs`) :

- volume et sourdine de la sortie : `IMMDeviceEnumerator::GetDefaultAudioEndpoint(eRender, eMultimedia)` → `IAudioEndpointVolume` (`SetMasterVolumeLevelScalar`, `SetMute`), avec les notifications `IAudioEndpointVolumeCallback` ;
- microphone : même chose sur `eCapture` ;
- **mixeur par appli** (`model/mixer.rs`) : `IAudioSessionManager2` → `IAudioSessionEnumerator` → `IAudioSessionControl2` (PID, nom affiché) + `ISimpleAudioVolume`, et `IAudioSessionNotification` pour les nouvelles sessions ;
- **vumètres** (`Request::Levels`) : `IAudioMeterInformation::GetPeakValue` par session, lu seulement quand le mixeur est ouvert (comme aujourd'hui) ;
- périphériques : `IMMDeviceEnumerator::EnumAudioEndpoints` et `IMMNotificationClient` ;
- **changer la sortie par défaut (`SelectOutput`) n'a pas d'API publique.** Les outils connus utilisent l'interface COM non documentée `IPolicyConfig`. Il faut l'accepter (risque de casse à une mise à jour) ou ouvrir la page Son de Paramètres (`ms-settings:sound`) ;
- touches multimédia vers les lecteurs (`playerctl`) : `Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager` (WinRT), ou plus simplement `SendInput(VK_MEDIA_PLAY_PAUSE…)`. Windows les gère déjà nativement (§3.6).

Les objets COM vivent sur le fil où ils sont créés : un fil MTA dédié aux services. Les rappels COM s'écrivent avec `#[implement]` de windows-rs.

### 3.8 Notifications (`UserNotificationListener`)

**Ce qui change en profondeur** : sous Linux, le dock **est** le serveur de notifications. Sous Windows, c'est le système qui les reçoit et les affiche. Le dock ne peut que les **lire**.

- API : `Windows.UI.Notifications.Management.UserNotificationListener.Current`, `RequestAccessAsync()` (sur le fil de l'interface, avec consentement de l'utilisateur), `GetNotificationsAsync(NotificationKinds::Toast)`, l'événement `NotificationChanged`, et `RemoveNotification(id)` pour fermer une notification ;
- **contraintes d'empaquetage** :
  - la capacité `userNotificationListener` se déclare **dans un manifeste de paquet** ;
  - un exécutable classique doit donc obtenir une **identité de paquet** : soit un MSIX complet, soit un **paquet à emplacement externe** (« sparse package »), enregistré par `PackageManager.AddPackageByUriAsync` (Windows 10 2004 et plus) ;
  - les deux demandent un **certificat de signature** que la machine approuve ;
  - sans identité, les appels échouent (`APPMODEL_ERROR_NO_PACKAGE` / `E_ILLEGAL_METHOD_CALL`, selon Microsoft pour les API qui exigent une identité). **À confirmer précisément pour `UserNotificationListener` par un essai sans paquet** : la page de référence ne le dit pas noir sur blanc ;
- **limites** :
  - on ne peut **pas empêcher** Windows d'afficher ses propres toasts. Les capsules de coquille (`coquille-toasts`) feraient double emploi : soit on ne montre que l'historique (popover Notifications), soit on coupe les bannières de Windows (« Ne pas déranger ») pendant que coquille tourne ;
  - la règle « ne pas déranger pendant le jeu » s'obtient par le réglage natif « Ne pas déranger automatiquement pendant un jeu » de Windows 11 ;
  - les actions d'une notification ne se déclenchent pas toutes de l'extérieur ;
  - un ancien retour signale que `NotificationChanged` ne se déclenchait pas toujours au premier plan (2016, peut-être corrigé). Prévoir de relire la liste à intervalle régulier.
- `model/notify.rs` (historique, file, « ne pas déranger », toasts) reste utile : on l'alimente par `Update::Notify` comme aujourd'hui. Les alertes de batterie, émises par le dock lui-même, restent des toasts de coquille.

### 3.9 Zone de notification (`Shell_TrayWnd`)

**Ce qu'elle remplace** : `backend/tray.rs` (SNI) et `backend/xembed.rs`, affichés deux par ligne dans la barre latérale.

- **Le protocole Windows** : chaque appli appelle `Shell_NotifyIconW`, qui envoie un `WM_COPYDATA` à la fenêtre de classe `Shell_TrayWnd`, avec une structure `NOTIFYICONDATA` : `hWnd`, `uID`, `uCallbackMessage`, `hIcon`, info-bulle, version. Pour un clic, on poste `uCallbackMessage` à la fenêtre de l'appli (en sémantique `NOTIFYICON_VERSION_4`, les coordonnées vont dans `wParam`). Les applis se réenregistrent quand on diffuse le message `RegisterWindowMessage("TaskbarCreated")`.
- **Pour héberger les icônes, il faut être `Shell_TrayWnd`** :
  - **sans Explorer** (§3.11) : on crée la fenêtre, on répond aux `WM_COPYDATA`, on diffuse `TaskbarCreated`. C'est le plus propre ;
  - **avec Explorer** : `FindWindow` trouve la première `Shell_TrayWnd` dans l'ordre d'empilement. Des projets créent une seconde `Shell_TrayWnd` au premier plan et **retransmettent** chaque message à celle d'Explorer, pour qu'il continue de fonctionner. C'est observé dans les projets cités, **non documenté et fragile**. Lire le contenu de la zone d'Explorer (anciennes méthodes `TB_GETBUTTON`) ne marche plus avec la barre des tâches XAML de Windows 11 ;
- `hIcon` est un objet utilisateur partagé : on le lit avec `GetIconInfo` + `GetDIBits`, puis on le passe en RGBA pour iced ;
- le menu contextuel est dessiné par l'appli elle-même (le cas `TrayContextMenu`, `dock/src/backend/mod.rs`). Il n'y a pas de DBusMenu : `ui/tray_menu.rs` ne sert pas ;
- **recommandation** : ne pas faire de zone de notification en v1 si la barre des tâches de Windows reste là (masquée automatiquement) ; la faire avec le remplacement du shell.

### 3.10 Masquer la barre des tâches de Windows

- `FindWindowW("Shell_TrayWnd")` (et chaque `Shell_SecondaryTrayWnd` des autres écrans) → `ShowWindow(SW_HIDE)` ;
- **et** `SHAppBarMessage(ABM_SETSTATE, ABS_AUTOHIDE)` : sinon `rcWork` garde la place de la barre cachée ;
- **limites** :
  - Explorer la réaffiche dans plusieurs cas : redémarrage d'Explorer, touche Windows, menu Démarrer, changement d'écrans. Il faut la recacher sur `TaskbarCreated` et sur `WM_DISPLAYCHANGE` ;
  - c'est un état global : **le remettre en sortie et en cas de plainte du superviseur** (§4.5) ;
  - masquer reste un procédé non documenté.

### 3.11 Lancer l'interface : au-dessus d'Explorer, ou à sa place

| | **Au-dessus d'Explorer** (recommandé jusqu'à la phase 5) | **À la place d'Explorer** (clé `Shell` de Winlogon, HKCU) |
|---|---|---|
| Mise en place | démarrage à l'ouverture de session : une tâche planifiée « à l'ouverture de session » (permet aussi « exécuter avec les privilèges les plus élevés », §4.1) ou la clé `Run` de HKCU | `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell` = chemin du superviseur. `userinit` lance ce programme au lieu d'`explorer.exe`. **Cette valeur par utilisateur est largement utilisée mais peu documentée** : à vérifier sur la version de Windows visée. Le « Shell Launcher » officiel n'existe que dans les éditions Entreprise / Éducation / IoT |
| Ce qu'on garde | Démarrer, Paramètres rapides, centre de notifications, toasts, `Alt+Tab`, zone de notification d'Explorer, bureau | — |
| Ce qu'on perd | — | barre des tâches, Démarrer, **toasts et centre de notifications** (affichés par l'interface du shell), `Alt+Tab` (fourni par Explorer dans Windows 10/11), `Win+X`, Paramètres rapides, gestion des AppBars et du `rcWork`. **À vérifier** : comportement d'`explorer.exe <dossier>` lancé à la main quand il n'est pas le shell (il devrait n'ouvrir qu'une fenêtre de fichiers) |
| À ajouter | rien | zone de travail (`SPI_SETWORKAREA`), zone de notification (§3.9), `Alt+Tab` maison, commande « revenir à Explorer » (supprime la valeur et relance la session), sortie de secours documentée (`Ctrl+Alt+Suppr` → Gestionnaire des tâches → `explorer.exe`) |
| Plantage | les fenêtres restent maximisées ; on relance (superviseur) ; la barre masquée revient (§4.5) | Winlogon relance le shell si `AutoRestartShell` (HKLM) vaut 1. Notre superviseur fait mieux : après N échecs, il lance `explorer.exe` |

---

## 4. Risques et cas limites

### 4.1 UIPI : les fenêtres lancées en administrateur

**Le problème** : un processus de niveau d'intégrité moyen **ne peut pas** déplacer (`SetWindowPos`), activer ni envoyer d'entrées (`SendInput`, crochets bas niveau) à une fenêtre élevée. On reçoit pourtant ses WinEvents.

**Les options** :

1. **ignorer les fenêtres élevées** : elles restent libres, journalisées une fois (`OpenProcessToken` → `TokenElevation` pour les reconnaître). Simple et sûr ;
2. **lancer `coquille-win` élevé** (tâche planifiée « privilèges les plus élevés ») : tout est gérable, mais tout le gestionnaire tourne en administrateur, et une faille y devient grave ;
3. **`uiAccess="true"`** dans le manifeste : franchit l'UIPI sans être administrateur, mais exige un binaire **signé** installé dans un dossier sûr (`Program Files`, `System32`).

**Recommandation** : 1 en v1, 3 si le besoin se confirme. Le jeu ne doit jamais être lancé en administrateur.

### 4.2 Jeux plein écran à exclure

Sous Linux, un jeu se reconnaît par sa classe `steam_app_N` (`ids.rs:38`) et par sa demande de plein écran (xdg ou XWayland), ce qui **ancre** l'écran. Sous Windows :

- **Détection de l'état plein écran** :
  - exclusif : `SHQueryUserNotificationState` = `QUNS_RUNNING_D3D_FULL_SCREEN`, et `ABN_FULLSCREENAPP` reçu par l'AppBar ;
  - sans bordure : fenêtre sans `WS_CAPTION` / `WS_THICKFRAME` dont le rectangle **égale celui du moniteur** ;
  - → `FullscreenChanged { on: true }` → `set_fullscreen` → écran ancré. On ne place plus la fenêtre, la barre se retire, rien ne s'ouvre devant (règle 7, `desk.rs:272`, `opening_screen_index` l.878). Une fenêtre ouverte par le jeu reste par-dessus lui (`of_game`).
- **Règles d'exclusion par appli** (nouvelle section `[game] exclude` ou `[windows] unmanaged`), car plusieurs jeux passent d'abord par un lanceur fenêtré. La plupart des jeux Steam seront reconnus par `steam_app_<id>` (§3.2) :

| Jeu | Particularité connue | Règle proposée |
|---|---|---|
| Anno 117 | Lanceur Ubisoft Connect, puis le jeu | exclure le jeu par exécutable ; le lanceur suit la règle normale |
| FFXIV | lanceur `ffxivboot.exe` / `ffxivlauncher64.exe`, puis `ffxiv_dx11.exe` ; Steam ou autonome | exclure `ffxiv_dx11.exe` ; le lanceur est une fenêtre ouverte par le jeu, qui flotte |
| Factorio | fenêtré ou plein écran selon ses réglages | ancrage par détection du plein écran ; sinon maximisé comme une appli |
| Satisfactory | Unreal Engine, plein écran fenêtré par défaut | idem |
| EVE Online | lanceur, puis souvent **plusieurs clients** (`exefile.exe`) | exclure les clients du placement automatique : plusieurs clients sur un même écran contredisent « une fenêtre affichée » |

  Les noms d'exécutables ci-dessus viennent de l'usage courant, **pas du code** : à confirmer sur la machine.
- **Ce que Windows fait de lui-même** : affichage direct, VRR (« Optimisations pour les jeux fenêtrés »), pas de toasts en jeu. Le compositeur n'a rien à porter pour cela (`Boost`, `game.rs:83`, n'a pas d'équivalent à écrire).
- **Ce qui manque** :
  - la libération du pointeur par `Super` (`ModTap`) : les jeux font leur propre `ClipCursor`. On peut l'annuler (`ClipCursor(NULL)`) depuis le crochet, sans garantie que le jeu ne le remette pas ;
  - **une fenêtre qui s'ouvre devant un jeu en plein écran exclusif peut le faire basculer** (perte du mode exclusif). On ne peut la déplacer qu'après son apparition (§3.2).

### 4.3 Fenêtres de taille fixe ou avec taille minimale

- Une fenêtre sans `WS_THICKFRAME` ni `WS_MAXIMIZEBOX` ne se maximise pas, et `SetWindowPos` peut être annulé par l'appli. Une taille minimale (`WM_GETMINMAXINFO`) peut dépasser `rcWork` sur un petit écran.
- **Comportement proposé** : relire la taille obtenue (`SizeRefused`) et **centrer** la fenêtre dans `usable()` sans la redimensionner. C'est l'équivalent de `oversized` (`shell.rs:64`, `shell.rs:861-875`), à exprimer dans `wm-core` pour les deux systèmes.
- Les assistants d'installation et les écrans de démarrage sont souvent `WS_POPUP` sans propriétaire : ils passent par `as_dialog` (§3.3) et flottent.
- Une appli qui restaure sa propre position au démarrage est simplement remaximisée : le refus de maximiser (§3.4) couvre ce cas.

### 4.4 Applis UWP et fenêtres masquées par le système

- Fenêtre-cadre `ApplicationFrameWindow`, contenu dans `Windows.UI.Core.CoreWindow` d'un autre processus. L'identité passe par l'AUMID (§3.2).
- Une appli UWP fermée reste souvent en vie, **masquée** (`DWM_CLOAKED_*`). Au lancement, elle est d'abord masquée puis montrée : c'est `EVENT_OBJECT_UNCLOAKED` qui compte, pas `SHOW`.
- Fenêtres d'autres bureaux virtuels : masquées par le shell, donc ignorées. Recommandation : **un seul bureau virtuel**.
- Fenêtres « fantômes » d'Explorer et de l'interface système (`Windows.UI.Core.CoreWindow` de premier niveau, `XamlExplorerHostIslandWindow`) : sur la liste d'exclusion.

### 4.5 Performances et plantages

**Performances** :

- les crochets WinEvent hors contexte coûtent peu, sauf `LOCATIONCHANGE` (filtrer et regrouper) ;
- **ne jamais appeler une fenêtre d'un autre processus de façon synchrone** : `SWP_ASYNCWINDOWPOS`, `SendMessageTimeout`, et `IsHungAppWindow` avant d'agir ;
- iced : chaque fenêtre a sa surface wgpu (D3D12). Avec trois écrans, cela fait au moins trois barres et un ou trois lanceurs toujours là. La copie `vendor/iced_wgpu` partage déjà le cache d'images. Créer les autres surfaces à la demande, comme aujourd'hui ;
- l'option C (capture) coûte une capture par écran tant qu'une surface vitrée est visible. La limiter aux images où le fond change ;
- objectif : **moins de 0,5 % de CPU au repos** pour `coquille-win` (à mesurer pendant la preuve de concept).

**Plantages** : un petit **superviseur** (`coquille-win-supervisor`, quelques centaines de lignes) :

- il lance `coquille-win` et le dock, et les relance (comme `scripts/coquille-dock-watch`) ;
- il tient à jour un fichier d'état (barre des tâches masquée ou non, AppBars posées, réglage Snap modifié) ;
- après N échecs rapprochés, ou à la sortie, il **remet tout** : `ShowWindow(Shell_TrayWnd, SW_SHOW)`, `ABS_AUTOHIDE` retiré, `SPI_SETWINARRANGING` d'origine, `explorer.exe` lancé si on l'avait remplacé ;
- les fenêtres des applis ne sont jamais cachées (§3.5) : un plantage les laisse simplement maximisées.

C'est la traduction de la règle « prévoir une sortie sûre » de `CLAUDE.md`. On ajoute un raccourci de sortie d'urgence (`RegisterHotKey`, `Ctrl+Alt+Maj+Échap`) qui quitte proprement.

### 4.6 Licences des projets de référence

- **komorebi** : licence « Komorebi License 2.0.0 », dérivée de PolyForm Strict 1.0.0. Usage personnel permis, **pas de redistribution ni de projet dérivé, pas d'usage commercial** sans licence payante ([page licence](https://komorebi.lgug2z.com/about/licensing/)). → **Lire pour comprendre, ne rien copier**, pas même des extraits.
- **Seelen UI** : AGPL-3.0 d'après les listes publiques. **À confirmer dans le fichier `LICENSE` du dépôt** ([github.com/eythaann/Seelen-UI](https://github.com/eythaann/Seelen-UI)). Copier du code imposerait l'AGPL à coquille, au moins aux parties dérivées. → S'inspirer des approches (filtre des fenêtres, imitation de `Shell_TrayWnd`), réécrire.
- **coquille n'a pas de licence déclarée** (§1.6) : à décider avant d'emprunter du code sous licence permissive (MIT/Apache, comme windows-rs ou `window-vibrancy`), dont il faut garder les avis.
- Les API Win32 et WinRT sont documentées par Microsoft. Les techniques non documentées citées ici (`IPolicyConfig`, double `Shell_TrayWnd`, « mask key ») sont des savoirs publics. Leur code doit être écrit à neuf.

---

## 5. Plan

### 5.1 Phases

Estimations pour une personne, en semaines de travail (sem.), avec les mêmes outils (Claude). La fourchette dépend surtout de ce que révèlent les preuves de concept.

| Phase | Contenu | Effort | Sortie vérifiable |
|---|---|---|---|
| **0. Socle de portabilité** | `cargo check` Windows dans la CI (§2.6, étape 0) ; module `paths` ; transport IPC (socket Unix / tube nommé) ; dépendances Linux sous `cfg` | 1-1,5 sem. | CI verte sur les deux cibles ; Linux identique (captures comparées) |
| **1. Cœur commun** | crate `wm-core` (`Snapshot`, `Command`, politiques de `manage`, refus de maximiser, taille refusée, `action_for` neutre, `ModTap`) ; trait `AppCatalog` + `LaunchSpec` | 1,5-2,5 sem. | tests déplacés et verts ; compositeur inchangé à l'usage |
| **2. Preuve de concept Win32** | `coquille-win` (§5.2) | 2-3 sem. | critères du §5.2 sur la machine Windows |
| **3. Interface** | façade `Surfaces` dans le dock (Linux d'abord), puis surfaces Windows ; **preuve de concept de la transparence wgpu/DirectComposition** en premier ; verre Acrylic ; DPI ; Paramètres adapté | 3-5 sem. | dock lancé sous Windows en `--mock`, captures relues en `light`/`dark`/`gold` |
| **4. Données système** | catalogue `shell:AppsFolder` + icônes + lancement ; Steam (registre) ; Core Audio + mixeur ; réseau/radios ; Bluetooth ; luminosité (`SetMonitorBrightness`, WMI sur portable) ; batterie (`GetSystemPowerStatus` / `Windows.Devices.Power`) ; session (`ExitWindowsEx`, `SetSuspendState`, `LockWorkStation`) ; thème des applis (`AppsUseLightTheme` + `WM_SETTINGCHANGE`) ; fond d'écran (`IDesktopWallpaper`) ; notifications (avec identité de paquet) | 5-8 sem. | chaque `Backend` réel sous Windows, la version simulée restant disponible |
| **5. Finitions et mode jeu** | crochet clavier (`Super` seul, masque du menu Démarrer) ; règle 7 et « par-dessus le jeu » ; exclusions de jeux ; glisser vers un autre écran avec zones de dépôt ; barre des tâches masquée ; superviseur ; installation (tâche planifiée) | 2-3 sem. | une semaine d'usage réel sans retour à Explorer forcé |
| *6. (option) Remplacement du shell* | clé Winlogon, `SPI_SETWORKAREA`, imitation de `Shell_TrayWnd`, `Alt+Tab` maison, sortie de secours | 3-5 sem. | session sans Explorer, retour en un clic |
| *C. (option) Verre maison* | Windows.Graphics.Capture + flou et réfraction WGSL dans un widget `shader` | 2-3 sem. | captures comparées à celles de Linux |

**Total phases 0 à 5 : ≈ 14,5 à 23 sem.**, à porter à 16-26 sem. avec les imprévus de l'intégration. Il faut ajouter 5 à 8 sem. pour les deux options. Le ticket 36 a fait gagner environ une semaine : il n'y a plus de mémoire par appli, de colonnes ni de « réglage du premier instant » à porter, et la reconnaissance des dialogues existe déjà dans le modèle.

L'ordre garantit que Linux ne casse jamais : les phases 0, 1 et le début de 3 ne touchent le code Linux que par des déplacements testés. Tout le code propre à Windows vit dans `crates/win` et `backend/windows/`.

### 5.2 La plus petite preuve de concept utile

**But** : prouver, avant toute refactorisation de l'interface, que « une fenêtre par écran » tient sous Windows 11, avec le `Desk` réel.

**Contenu** : un binaire `coquille-win` (crate `crates/win`, `#![cfg(windows)]`). Dépendances : `coquille-model`, `windows` 0.62.2, `tracing`. Il ne dépend **pas encore** de `wm-core` : la preuve de concept dit ce qu'il doit contenir.

1. **Écrans** :
   - `EnumDisplayMonitors` + `GetMonitorInfoW` (`rcMonitor`, `rcWork`) + `GetDpiForMonitor` ;
   - rôles par la règle de Linux : le plus large au centre, les autres à gauche ou à droite selon leur `x`. Un écran seul est le centre ;
   - `Desk::new(outputs, Metrics::default())`, avec `set_reserved` déduit de `rcMonitor − rcWork`.
2. **Barre factice** : une fenêtre Win32 pure de 48 px par écran, enregistrée en AppBar (§3.1), sans iced. Elle sert à valider `rcWork` et `ABN_FULLSCREENAPP`.
3. **Fenêtres** :
   - `EnumWindows` au démarrage, puis `SetWinEventHook` (événements du §3.2) ;
   - filtre du §3.3 ;
   - `desk.open_window(id, app, OpenRequest::at(écran_du_curseur))`, avec `with_parent` pour une fenêtre possédée, `as_dialog` pour un dialogue sans propriétaire.
4. **Placement** : à chaque changement, parcourir `desk.arrangement()` :
   - fenêtre normale → maximisation native, sinon `SetWindowPos` corrigé (§3.4) ;
   - restaurée par l'utilisateur → remaximisée ;
   - dialogue → position seule ;
   - `minimized` → `SW_MINIMIZE` ;
   - ordre d'empilement : `Desk::shown` de chaque écran au-dessus.
5. **Changer d'écran** : la fenêtre glissée par sa barre de titre puis lâchée sur un autre écran → `desk.move_to_screen`.
6. **Jeux** :
   - plein écran détecté → `set_fullscreen` → écran ancré, la fenêtre n'est plus touchée ;
   - liste d'exclusion par exécutable ;
   - `steam_app_<id>` par chemin d'exécutable (lecture de `libraryfolders.vdf` et des `appmanifest`).
7. **Commandes** :
   - `Ctrl+Alt+Maj+Échap` (`RegisterHotKey`) quitte en restaurant chaque fenêtre (`SW_RESTORE`) et retire les AppBars ;
   - journal `tracing` dans `%LOCALAPPDATA%\coquille\win.log`.

**Critères de réussite** (à cocher sur la machine Windows) :

- [ ] toute nouvelle fenêtre d'appli s'ouvre maximisée dans la zone utile de l'écran du curseur. Écart ≤ 1 px aux bords, à 100 % comme à 150/200 %, et sur trois écrans de DPI différentes si la machine les a ;
- [ ] une seule fenêtre affichée par écran ; activer une autre fenêtre du même écran la met devant ; fermer ou réduire la fenêtre affichée montre celle activée avant elle ;
- [ ] restaurer une fenêtre (bouton ou double-clic) la remaximise aussitôt ;
- [ ] un dialogue (Enregistrer sous, Propriétés) et un écran de démarrage restent flottants et centrés ;
- [ ] glisser une fenêtre maximisée vers un autre écran la remaximise là-bas ; un jeu Steam fenêtré, lui, ne change pas d'écran ;
- [ ] un jeu Steam en plein écran n'est ni déplacé ni recouvert par la barre ; une appli lancée pendant le jeu s'ouvre sur l'écran latéral utilisé en dernier, sans voler le clavier ;
- [ ] une fenêtre élevée (Gestionnaire des tâches en administrateur) est ignorée sans erreur répétée ;
- [ ] les applis UWP (Paramètres, Calculatrice) et une appli Electron sont gérées comme les autres ;
- [ ] quitter rend un bureau intact ; tuer le processus ne laisse aucune fenêtre invisible ;
- [ ] CPU au repos < 0,5 %, pas de blocage avec une appli figée.

**Hors de la preuve de concept** : iced, verre, dock, données système, crochet clavier, zone de notification.

**Effort : 2-3 semaines**, dont une bonne part à observer le comportement réel des applis.

Une **deuxième micro-preuve** est à faire au début de la phase 3, en 2-3 jours : une fenêtre iced 0.14 transparente sous Windows 11 avec fond Acrylic (§2.5), sur la carte NVIDIA et sur l'Intel. Elle décide de la suite.

### 5.3 Questions ouvertes (à décider)

1. **Cible finale** : rester au-dessus d'Explorer avec sa barre des tâches masquée (recommandé), ou aller jusqu'au remplacement du shell (phase 6) ? Cela décide si la zone de notification, `Alt+Tab` et le `rcWork` sont à refaire.
2. **Barres de titre** : sous Windows, les applis gardent **leur** barre (trois boutons, dont « agrandir », aspect Windows 11). On ne peut pas dessiner la barre « Réduire + Fermer » de 38 px de coquille sur les fenêtres des autres sans fenêtres superposées. Cet écart est-il accepté ? (Les fenêtres maximisées ont, elles, les coins carrés et l'absence d'ombre de la spec.)
3. **Verre** : l'Acrylic de DWM (fenêtres entières, sans réfraction pour les notifications) suffit-il en v1, ou le rendu doit-il être identique (option C, + 2-3 sem.) ?
4. **Notifications** : accepte-t-on un certificat de signature et une identité de paquet (MSIX ou paquet à emplacement externe) pour lire les notifications ? Sinon, le popover Notifications ne montre que les alertes du dock. Et faut-il couper les bannières de Windows au profit des capsules de coquille ?
5. **Zone de notification** : la faire seulement avec le remplacement du shell, ou tenter le double `Shell_TrayWnd` au-dessus d'Explorer ?
6. **Fenêtres élevées** : les ignorer (recommandé), lancer `coquille-win` élevé, ou signer un binaire `uiAccess` ?
7. **Machine et version** : quelle machine sous Windows (le PC à trois écrans en double démarrage ? le portable ?), quelle édition et quelle version de Windows 11 (24H2, 25H2…) ? `docs/conception/materiel.md` ne parle que de CachyOS : l'information n'est pas dans le dépôt.
8. **Touche Windows** : `Super` seul doit-il ouvrir le lanceur de coquille au lieu du menu Démarrer ? Garde-t-on l'`Alt+Tab` de Windows ?
9. **Réseau** : garder le simple interrupteur de Linux, ou proposer la liste des réseaux Wi-Fi (exige le consentement de localisation sous 24H2) ?
10. **Sortie audio** : accepter l'interface non documentée `IPolicyConfig` pour choisir la sortie par défaut, ou renvoyer vers les Paramètres de Windows ?
11. **Licence de coquille** : laquelle, avant d'emprunter du code tiers, même permissif ?
12. **Chaîne de compilation** : `x86_64-pc-windows-msvc` (recommandé pour windows-rs et WinRT) compilé sur la machine Windows, ou compilation croisée depuis Linux (`-gnu`) pour la CI seulement ?
13. **Configuration** : un même `config.toml` partagé par les deux systèmes (sections `[outputs]` propres à chacun), ou deux fichiers ? Emplacement proposé : `%APPDATA%\coquille\config.toml`. Faut-il en profiter pour renommer la section `[spatial]` des jetons ?

---

## Annexe A : points à vérifier par l'expérience

Ces points ne sont ni dans le code ni établis par une source sûre. La preuve de concept doit les trancher.

- Transparence d'une fenêtre iced 0.14 / wgpu sous Windows (DirectComposition, `DxgiFromVisual`) ; quelle fonction d'`iced::window` donne le `HWND`.
- `UserNotificationListener` sans identité de paquet : refus net ou non ?
- `DWMWA_CLOAK` et `DWMWA_WINDOW_CORNER_PREFERENCE` sur la fenêtre d'un autre processus.
- AppBars sur des moniteurs de DPI différentes.
- Glisser une fenêtre maximisée : quelle séquence de WinEvents, et quelle interaction avec Snap.
- Remaximiser une fenêtre restaurée sans boucle avec les applis qui se restaurent elles-mêmes.
- `RegisterHotKey` et crochets bas niveau quand une fenêtre élevée a le focus.
- La valeur `Shell` de Winlogon dans HKCU sur la version de Windows 11 visée ; le comportement d'`explorer.exe` lancé à la main sans être le shell.
- Les noms d'exécutables des jeux cités (§4.2).
- Les noms exacts des fonctionnalités de la crate `windows` 0.62.

## Annexe B : sources

- Versions des crates : API de crates.io, consultée le 30 novembre 2026 (`windows` 0.62.2, `windows-sys` 0.61.2, `iced` 0.14.0, `wgpu` 30.0.2, `winit` 0.30.13, `window-vibrancy` 0.8.1, `global-hotkey` 0.10.0, `tray-icon` 0.27.0, `windows-capture` 2.0.1).
- Wi-Fi et localisation : [Microsoft, « Wi-Fi access and location changes »](https://learn.microsoft.com/en-us/windows/win32/nativewifi/wi-fi-access-location-changes).
- Notifications : [Microsoft, « Notification listener »](https://learn.microsoft.com/en-us/windows/apps/develop/notifications/app-notifications/notification-listener), [`UserNotificationListener`](https://learn.microsoft.com/en-us/uwp/api/Windows.UI.Notifications.Management.UserNotificationListener), [identité pour les applis non empaquetées](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/grant-identity-to-nonpackaged-apps).
- DWM : [`DwmSetWindowAttribute`](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/nf-dwmapi-dwmsetwindowattribute), [`DWMWINDOWATTRIBUTE`](https://learn.microsoft.com/en-ca/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute).
- Transparence wgpu : [wgpu-py #775](https://github.com/pygfx/wgpu-py/pull/775), [wgpu #5661](https://github.com/gfx-rs/wgpu/issues/5661), [`CompositeAlphaMode`](https://wgpu.rs/doc/wgpu_types/enum.CompositeAlphaMode.html).
- Licences : [komorebi](https://komorebi.lgug2z.com/about/licensing/), [Seelen UI](https://github.com/eythaann/Seelen-UI).
