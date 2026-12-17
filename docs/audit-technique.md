# Audit technique — décembre 2026

Synthèse de l'audit statique complet mené le 17 décembre 2026 sur la révision `d07c131` (100 % des fichiers `.rs` et `.frag`, `scripts/`, `config/`, correctifs `vendor/`, manifestes Cargo et documentation), et suivi de ce qui a été corrigé vs ce qui reste ouvert. Les points de performance détaillés sont suivis dans [`performance/audit.md`](performance/audit.md).

## Décisions de cadrage

Les arbitrages retenus pour traiter l'audit :

1. **Secrets** : les jetons API des cartes du lanceur (`tasks_token`, `foundry_token`) migrent dans `coquille-keyring` sous Linux (via `coquille-ui`, feature `secrets`) et restent dans `config.toml` sous Windows. Les URL (`home.vuidart.com`, `foundry.vuidart.com`) restent fixes et ne sont pas rendues configurables.
2. **Windows** : le portage Windows est maintenu (`crates/win`, `dock`/`settings`/`apps`, `coquille-login-core`, correctif DX12 dans `vendor/iced_wgpu`). Voir [`windows.md`](windows.md).
3. **Distribution** : projet privé, **non prévu pour être publié** (pas de paquet AUR — ancien ticket 25 supprimé — ni de refonte de licence pour les icônes SVG embarquées).
4. **Modèle de menace** : **pas de multi-utilisateur simultané prévu**. On protège l'utilisateur unique contre les corruptions, fuites dans les journaux et clients locaux/sandboxés, sans sur-ingénierie multi-utilisateurs (`PKEXEC_UID`, déplacement de `coquille-session` hors de `~/.local/bin`, ou base de confiance de clients Wayland en session normale).

## Cartographie du workspace (15 crates)

L'audit initial portait sur 14 crates (~82 440 LOC `.rs`/`.frag`, 930 tests). L'extraction de `coquille-login-core` porte le workspace à **15 crates** (942 tests après le lot 1) :

- **Noyau** : `model` (règles pures sans Wayland), `compositor` (`coquille`, Smithay + GLES), `win` (gestionnaire Win32 pour Windows 11).
- **Shell et services Linux** : `dock`, `settings`, `files` (gestionnaire + portail `FileChooser`), `keyring` (démon D-Bus Secret Service + portail), `polkit` (agent d'authentification), `login` (greeter greetd).
- **Crates partagées** : `ipc`, `config`, `theme`, `ui`, `apps`, `login-core` (comptes, sessions, connexion automatique et binaire `coquille-login-config`, sans GUI ni Wayland).

## État des 12 constats critiques

| ID | Zone | Constat | Statut |
|---|---|---|---|
| **C1** | `config`, `settings` | `Change` journalisait `TasksToken`/`FoundryToken` en clair (`info!(?change)`). | **Fait** (`c13f192`, `9f0cee3`) |
| **C2** | `config` | `update()` écrasait `config.toml` sur erreur, `.tmp` fixe, sans `flock`/`sync_all`, en `0644`. | **Fait** (`c13f192`) |
| **C3** | `compositor` | `lock_frame_presented` appelé sans vérifier qu'une trame verrouillée avait bien été présentée (y compris `Defunct`). | **Fait** (`c13f192`) *(à valider sur matériel)* |
| **C4** | `files` | `bsdtar` appelé sans `--` ni `./` dans `compress_entries` (injection d'options). | **Fait** (`c13f192`) |
| **C5** | `files` | `FileChooser` écrivait req/res prévisibles dans `/tmp` sans `O_EXCL`. | **Fait** (`c13f192`) |
| **C6** | `files` | `SaveFile`/`SaveFiles` et `parse_trashinfo` acceptaient `/`, `..`, `%00` et chemins relatifs. | **Fait** (`c13f192`) |
| **C7** | `polkit` | `Action` sans génération/cookie et `self.password` conservé entre deux requêtes. | **Fait** (`c13f192`) |
| **C8** | `keyring` | `Session.owner` et appelant `org.freedesktop.portal.Desktop` non vérifiés. | **Fait** (`c13f192`) *(padding CBC temps constant reste mineur)* |
| **C9** | `keyring` | Pas de verrou `flock` entre instances concurrentes ; course sur `keyring.key.tmp`. | **Fait** (`c13f192`) |
| **C10** | `keyring` | Mutations RAM appliquées avant `Vault::save()` sans rollback. | **Fait** (`c13f192`) |
| **C11** | `files` | Pas de virtualisation + `CursorMoved` réveillant `view()` à chaque survol + `groups()` recalculé + `stat()` en drag. | **Partiel** (`a866422` : survol filtré, `groups()` caché, `has_dir` précalculé ; virtualisation en Lot 3) |
| **C12** | `dock` | `image::Handle::from_rgba` appelé dans `view()` (`Id::unique()` → thrashing atlas GPU, `#18`). | **Fait** (`a866422`) |

## Ce qui a été appliqué (17 décembre 2026)

1. **Lot 0 — Sécurité, intégrité et hygiène (`c13f192`)** :
   - `coquille-config` : `write_atomic` (`create_new`, mode explicite, `sync_all`, `fsync` parent, préservation de symlink) et `lock_sibling` (`File::lock()`, `rust-version = "1.89"`) ; `Debug` masqué sur `Settings`/`Change` ; `login.rs` valide `user`, retire commentaires/trailing et `glass.*` hors `blur`/`strength`, écrit en `0644` ; `paths.rs` rejette les variables vides ou relatives (Unix).
   - `compositor` : confirmation de trame verrouillée (`C3`), `Drop for Udev` appelant `leave_screens()`, gestionnaire self-pipe `SIGTERM`/`SIGINT`, échec propre si `--greeter` n'a aucun enfant, `checked_add` sur `idle.rs`, `xdg_activation` `retain_tokens()` + rejet en `--greeter`, filtrage de `wlr_data_control`/`ext_data_control`/`session_lock_state` en `--greeter`, validation `USER` et erreur de lecture dans `share_appearance`, garde `--log-file` sans dossier parent.
   - `ipc`, `apps`, `dock`, `files`, `polkit`, `keyring`, `login` : `LineBuffer` avec mode `discarding` + contrôle `MAX_LINE` avant émission + `shrink_to(8192)` ; validation de schéma `open_url` (`http(s)://`, plus `ms-settings:` sous Windows) et écriture atomique dans `appearance.rs` ; `ureq::Agent` partagé (`LazyLock`) avec `https_only(true)` et `max_redirects(0)` (`tasks`, `foundry`), `proxy(None)` en loopback et contrôle loopback strict (`gdrive`, `syncthing`) ; `C4`–`C10`, `zeroize` sur `keyring` (`aes`, `aes-gcm`, `cbc`, clés/plaintexts/DH) et `SecretText` dans `login`, validation taille `peer` DH, écriture fd portail hors fil async avec timeout 5 s, rollback atomique + saut d'écriture disque sur mutations `session` uniquement ; rejet `\n`/`\r`/`\0` et `--` dans `polkit`/`login`, pas d'envoi auto sur prompt visible/`echo`.
   - Hygiène : lien symbolique `AGENTS.md` restauré, `.pyc` retiré et ignoré, ancien ticket 09 supprimé.
2. **Migration des jetons API dans `coquille-keyring` (`9f0cee3`)** :
   - Module `coquille_ui::secrets` (feature `secrets`) : sous Linux, stockage dans `org.freedesktop.secrets` (`application = "coquille"`, `service = "tasks" | "foundry"`), migration aller simple au chargement depuis `[spatial]` (suppression dans `config.toml` uniquement après succès du trousseau ; repli lecture mémoire avec avertissement si le trousseau est injoignable ; erreur explicite à l'écriture sans repli en clair). Sous Windows, lecture/écriture dans `config.toml`.
   - Câblé dans `settings` (masquage automatique à la validation/sortie de page, `Debug` masqué sur `Message`, `ReloadConfig` sur succès) et `dock` (rechargement asynchrone, `--mock` n'accède ni au trousseau ni au réseau).
3. **Windows, `coquille-login-core` et `install.sh` (`7dece8b`)** :
   - Restauration du correctif DX12 dans `vendor/iced_wgpu/src/window/compositor.rs` (supprimé en `d957b75`).
   - Extraction de `crates/login-core` (`account`, `autologin`, `sessions`, `coquille-login-config`) ; `settings` ne dépend plus de `coquille-login` ni d'`iced_layershell` ; `coquille-login` ré-exporte ces modules.
   - Corrections Windows (non compilées sous Linux) : `windows_apps.rs` (`checked_mul`, borne 4096, contrôle `GetDIBits`), `win/appbar.rs` (`Box::into_raw`/`Box::from_raw`), `win/main.rs` (`GetMessageW(...).0 > 0`), `win/ipc_server.rs` (`first = false` après `create`), `SAFETY:` et `IsWindow`/`SWP_ASYNCWINDOWPOS`.
   - `scripts/install.sh` : boucle `while` de parsing CLI, rejet des options inconnues et de `--uninstall` combiné à `--session`/`--greeter`, refus de `--uninstall` si `greetd` référence encore `coquille-greeter`, `trap` de nettoyage `mktemp -d`, création `config.toml` en `0600`.
4. **Lot 1 — Gains rapides performance, VRAM et stabilité (`a866422`)** :
   - Cargo : `iced` `image` → `image-without-codecs` (supprime `rav1e`/codecs inutiles), `iced_layershell` `default-features = false` dans `dock`/`login`/`polkit` (supprime `mundy`/`async-io`), nettoyage de dépendances inutilisées (`serde_json` dans `compositor`, `coquille-theme`/`thiserror` dans `files`, `tokio/signal` dans `login`/`polkit`), ajout explicite de `tokio/rt-multi-thread` dans `files`.
   - `vendor/iced_wgpu` : éviction 90 s réparée (`last_trim` plafonné à toutes les 5 s tant que le cache n'est pas vide).
   - `compositor` : `idle.rs` limité à 500 ms éveillé ; `pow(x, 2.0)` → `dx * dx` (`glass.frag`) ; purge `PanelMotion::lights` hors `gold` ; `SplashArt` paresseux et libéré ; `Fourcc::Argb8888` (`cursor.rs`) ; `stop_key_repeat()`, enregistrement `released` avant retours anticipés, garde `!greeter` sur `Alt+Shift`, remise à zéro `qwerty` au verrouillage.
   - `apps`/`ui` : retrait de `.with_cache()` (`icons.rs`), cache `OnceLock` de `Glyph::handle()`.
   - `dock`/`files`/`settings`/`login` : `TrayPixmap`/`Icon` mettent en cache leur `image::Handle` (`C12`/`#18`) ; filtrage des événements fenêtre et clavier du dock ; `MissedTickBehavior::Delay` ; `files` ne réveille plus `update()`/`view()` sur survol hors drag, met en cache `groups()`, précalcule `DragState::has_dir` et ne relit `config.toml` que sur `ConfigChanged` ; `settings` charge `DefaultApps` en `spawn_blocking`, garde les sinks `pactl` pré-parsés et ne relit `config.toml` sur `Event::State` que si thème/accent changent ; `login` nettoie `confirming` à expiration et remet `requests = None` sur `Update::Lost` / échec d'envoi.

## Restes à faire (Lots 2 à 4)

### Lot 2 — Robustesse runtime et UX

- **`dock`** :
  - préserver l'alerte batterie critique (5 %) en mode DND (champ `critical` sur `Notice`) ;
  - ajouter un timeout sur `closing_popups` ;
  - `audio.rs` : `LC_ALL=C`, écouter `"source"`, reconnexion PipeWire (ticket 07), éviter zombies `parec` et lecture PCM impaire ;
  - `gdrive.rs` : protéger le pool `spawn_blocking` contre un montage FUSE bloqué en état `D` ;
  - `tray.rs` : `checked_mul` + borne dans `parse_pixmap`, `else => break` dans `tokio::select!`, timeout D-Bus, rejeter traversée de chemin sur `icon_name` ;
  - `notify.rs` : corriger `allocate()` à `u32::MAX`, borner `actions.len()` et `Icon::Named`/`File`, redimensionner `Icon::Pixels` à l'ingestion, exclure `transient` de l'historique ;
  - `xembed.rs` : nettoyage sur `SelectionClear`, vérification des cookies, remise à zéro de `Redirect::MANUAL` ;
  - UI : débordement `compact_tray`, `tray_menu_rect` (batterie), `menu::height`/`tray_menu::height`, `GAME_NOTE_INPUT` par écran, `.menu_style` sur `output_picker`, couper `use_mock_fallback = true` en production dans `games_card`, filtrer/trier `calendar_card`.
- **`files`** :
  - passer `dnd::listen` en `unsafe fn` (`NonNull`) avec arrêt/join des threads avant destruction de `wl_display`, et déplacer `offer.finish()` après transfert ;
  - `ops.rs` : repli `rename` → copie+suppression uniquement sur `EXDEV`, propager les erreurs `read_dir`, gérer les FIFO, corriger `unique_destination` au-delà de 10 000 collisions ;
  - séquencer les réponses asynchrones (`SearchLoaded`, `FreeSpaceLoaded`, `SidebarLoaded`, etc.) et respecter `event::Status` dans `listen_with` ;
  - UI/modèle : absorber les clics sur le fond des modales/menus (`overlays.rs`), thème `gold` et `max_y`, IDs stables dans `drop_zone.rs`, confirmation sur `EmptyTrash`, `FilterRule::Mime("*/*")`, classement `.epub`, préserver les signets GTK non-`file://`.
- **`compositor`** :
  - budget par tour sur `accept`/`read` IPC, borner `SetGlass`, bloquer `SetGlass`/`ReloadConfig` session verrouillée ;
  - timeout/annulation dans `AppTheme::drop` et appel à `forget_gold_gtk_theme()` ;
  - `VertexAttribDivisor(0)` + garde GLES 3.0+ dans `glass.rs`/`shaders.rs` ; damage de `ClippedSurface` quand `clip`/`radii` changent sans commit ;
  - `scale.rs` remonter `get_parent` (subsurfaces/popups) ; `follow_client_size` respecter `user_sized` ; `OVER_GAME` filtrer par namespace ; `TitlebarSpec` inclure `UiFont` ;
  - `screenshot_mode` bloquer `PointerAxis` et annuler gestes/grabs/switcher ; `dnd.rs` éviter `is_dir()` sync sur le fil principal et borner les threads MIME ;
  - `lock.rs` éviter la race `insert_idle(tear_down_for_lock)` avec `get_lock_surface` ; `idle.rs`/`udev.rs` empêcher un inhibiteur caché de rallumer un écran verrouillé ou en DPMS off, préserver les LED clavier lors de `apply_keyboard_layout` (ticket 11) ;
  - `session.rs` éviter le blocage `systemctl stop` (utiliser `--no-block`).
- **`model`** :
  - `forget_over_game()` dans `set_fullscreen` ; imposer `w/h >= 1` et arithmétique saturante dans `Rect::clamped_to` ; vérifier l'unicité `OutputId`/`OutputRole` ; ajouter `add_output`/`remove_output` (ticket 32).
- **`polkit` et `login`** :
  - `polkit` : éviter la perte de `CancelAuthentication` pendant `users_of()`, gérer les cookies dupliqués, reconnexion/relance si `polkitd` absent au boot, timeout helper/`getent`, refuser mot de passe vide ;
  - `login` : ne pas exécuter `systemctl` en `--demo`, `--` sur `env`/`startx`, `CancelSession` sur `SIGTERM`, `style::set_font` avant `default_font`, `shine::set_motion`.

### Lot 3 — Performance avancée et autonomie

Détail des points numérotés dans [`performance/audit.md`](performance/audit.md) :

- **`compositor`** : lot GPU `glass.rs` (`#10`–`#12`, demi-résolution, pool `down[]`, `discard` anticipé, `glTexParameteri` une fois), dispatch exclusif `commit` (`#15`), sortir `refresh_chrome`/`panels`/`keep_animating` de la boucle par écran (`#23`), décodage fond d'écran et encodage PNG capture en threads séparés (`#17`).
- **`files`** : virtualisation de `content.rs` (fin de `C11`) ; remplacer le poll 5 s + `df` + `child_count` récursif par `inotify` + `statvfs` + comptage différé ; réutiliser `zbus::Connection::system()`.
- **`dock`** : remplacer `nmcli`/`bluetoothctl`/`upower`/`busctl` par des abonnements `zbus` et `installed.rs` (3 s) par `inotify` (`#19`) ; indexer `Catalog` et `Steam` en `HashMap` et pré-calculer `Identity`/`plain_text` (`#21`) ; suspendre le polling HTTPS quand aucun lanceur n'est visible ou pendant un jeu ; charger `Dock::new` de façon asynchrone.
- **`build`** : évaluer `lto = "thin"` et `strip` dans `[profile.release]`.

### Lot 4 — Factorisation, découpage et tests

- **Factorisations prioritaires** : généraliser `coquille_config::{paths, write_atomic}` (remplacer les écritures directes `Volumes::save`, `FilesState::save`, `defaults.rs`, `TaskbarState`, `remember_session`), unifier les schémas/défauts de configuration (`dock.favorites` dans `Settings` pour retirer `toml_edit` de `dock`), feature `serde` sur `coquille-theme` (supprimer `ThemeName` et `compositor::theme::ThemeKind`), partager l'init `tracing_subscriber`, le parseur `.desktop` (`coquille-apps`), le client Steam/VDF (`coquille-apps`), le helper `pactl` (sans imposer `serde_json` à `coquille-ui`), `unescape_octal`, `ModTap` (`coquille-model`), `encode_state` (`coquille-ipc`) et les styles iced dupliqués (`slider`, `pick_list`, `text_input`, rendu icône SVG/PNG) dans `coquille-ui`.
- **Découpage des monolithes** : `dock/src/app.rs`, `compositor/src/state.rs` (regrouper les ~92 champs en sous-structs), `compositor/src/backend/udev.rs` (et ticket 20), `compositor/src/input.rs`, `settings/src/{view,model}.rs`, `files/src/app.rs`, `compositor/src/render/scene.rs`, `compositor/src/decoration/paint.rs`.
- **Qualité et tests** : ajouter `//!` aux 4 fichiers manquants (`handlers/{compositor,layer_shell,xdg_shell}.rs`, `model/src/desk/tests.rs`), retirer les champs/`#[allow(dead_code)]` inutiles, activer `clippy::undocumented_unsafe_blocks`, retirer les bits `+x` parasites, et renforcer la couverture de tests sur `files`, `udev.rs`, `win` et `model`.
