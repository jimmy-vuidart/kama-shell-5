# Portage Windows

coquille est d'abord un compositeur Wayland pour Linux, mais son **compagnon Windows 11** est maintenu en parallèle dans le même workspace Cargo. Il réutilise la logique pure (`coquille-model`), le protocole IPC (`coquille-ipc`), la configuration (`coquille-config`), les jetons visuels (`coquille-theme`), le dock (`coquille-dock`), les paramètres (`coquille-settings`) et la résolution d'applications (`coquille-apps`).

## Crates et binaires Windows

- **`crates/win`** (compilé en stubs sous Linux) : remplace le compositeur Wayland par un gestionnaire de fenêtres Win32.
  - `coquille-win` (`src/main.rs`) : serveur IPC sur pipe nommé (`\\.\pipe\coquille`), suivi des moniteurs et AppBars (`monitors.rs`, `appbar.rs`), gestion des fenêtres (`manager.rs`, `win32.rs`), bascule `Super` (`keyboard.rs`), masquage/restauration de la barre des tâches Windows (`taskbar.rs`), reconnaissance des jeux Steam (`steam.rs`, sur `coquille_apps::steam`).
  - `coquille-win-supervisor` (`src/bin/supervisor.rs`) : supervise le lancement et veille à restaurer la barre des tâches Windows en cas de chute.
  - `coquille-win-glass` (`src/bin/glass_poc.rs`) : prototype expérimental de transparence / verre.
- **`crates/dock`** : remplace `iced_layershell` par une façade de surfaces Win32 (`src/surfaces.rs`) et utilise les backends Windows (`audio_win.rs`, `services_win.rs`, etc.).
- **`crates/settings`** : compile sans dépendance Wayland/GUI de connexion grâce à l'extraction de **`crates/login-core`** (qui ne tire ni `iced_layershell`, ni `zbus`, ni `tokio::net::UnixStream`).
- **`crates/apps`** : découverte des applications et extraction d'icônes Win32 (`src/windows_apps.rs`), ouverture d'URL autorisant aussi `ms-settings:` (pour le lien audio Windows).
- **`crates/config`** : chemins adaptés à la plateforme (`src/paths.rs`) :
  - configuration : `%APPDATA%\coquille\config.toml` ;
  - état, journaux et données : `%LOCALAPPDATA%\coquille\`.

## Correctif `vendor/iced_wgpu` (DX12)

Sous Windows, `wgpu` choisit par défaut `DxgiFromHwnd` pour les swapchains DX12, ce qui ignore l'alpha par pixel. `vendor/iced_wgpu/src/window/compositor.rs` applique un correctif marqué `coquille:` (documenté dans [`../vendor/README.md`](../vendor/README.md)) pour sélectionner `Dx12SwapchainKind::DxgiFromVisual` (DirectComposition, surclassable par `WGPU_DX12_PRESENTATION_SYSTEM`) avec composition `PreMultiplied`, afin que les surfaces transparentes d'iced se composent correctement au-dessus d'Acrylic/DWM.

## Compiler sous Windows

```powershell
cargo build --release --locked -p coquille-win -p coquille-dock -p coquille-settings
```

Les crates Linux uniquement (`compositor`, `files`, `keyring`, `polkit`, `login`) ne sont pas ciblées sous Windows.

## Jetons et secrets

Sous Windows, les jetons API des cartes du lanceur (`[spatial] tasks_token` et `foundry_token`) restent stockés dans `%APPDATA%\coquille\config.toml` (masqués dans les `Debug` de `coquille-config` et `coquille-dock`), en attendant un raccordement testé au Gestionnaire d'informations d'identification Windows (DPAPI / Credential Manager). Sous Linux, ils vivent dans `coquille-keyring`.

## Limites connues et restes à faire

Les éléments suivants ont été relevés lors de l'audit technique (voir [`audit-technique.md`](audit-technique.md)) :

- **Validation native** : le poste de développement principal tourne sous Linux sans cible `x86_64-pc-windows-*` installée ; toute modification Windows doit être compilée et vérifiée directement sur Windows.
- **Surfaces dock (`dock/src/surfaces.rs`)** : `WM_DOCK_APPBAR` n'est pas sous-classé (la barre peut rester au-dessus d'un jeu plein écran), le calcul d'origine DPI mixte reste approximatif, `open_popup` ignore la position demandée, `icon_size` n'est pas appliqué et l'OSD intercepte les clics.
- **IPC et gestionnaire (`crates/win`)** : le pipe nommé `\\.\pipe\coquille` n'a pas de DACL ni d'isolation par session, `lines()`/`mpsc` ne sont pas bornés, `SetWinEventHook(EVENT_MIN, EVENT_MAX)` est global, `SuperTap` (qui s'appuie désormais sur `ModTap`) n'est pas encore « dérangé » par un clic souris en jeu, et `glass_poc.rs` reste déclaré comme binaire de la crate. *(Lot 4 : `mgr.snapshot()` indexe l'arrangement une fois — plus de O(W²) — et `TaskbarState::save_to` passe par `coquille_config::write_atomic`.)*
- **Factorisation** : reste à partager la gestion `monitors`/`appbar` entre `win` et `dock`, et à sortir `taskbar.rs` dans un `src/lib.rs` de `crates/win` (il est encore compilé deux fois, par `coquille-win` et `coquille-win-supervisor`). *(Lot 4 : `ModTap` vit dans `coquille-model` et `SuperTap` l'enveloppe ; la lecture des bibliothèques Steam est dans `coquille_apps::steam`, partagée avec le dock ; `encode_state` n'a pas été créé : les deux `snapshot()` lisent des sources différentes — Smithay et Win32 — et l'encodage passe déjà par `coquille_ipc::encode`.)*
