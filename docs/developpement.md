# Développement : lancer, vérifier, installer

Options et détails propres à chaque programme : `crates/*/README.md` et `--help`.

## Lancer le compositeur

Deux backends, choisis tout seuls (`--backend auto`) : **imbriqué** (winit) s'il y a déjà une session graphique, **matériel** (udev) sinon.

```
cargo run -p coquille -- --three-screens --spawn kitty      # imbriqué, trois écrans simulés
cargo run -p coquille -- --role left --spawn kitty          # imbriqué, un seul écran
cargo run -p coquille -- --role center --scale 2 --spawn kitty  # imbriqué, un écran à 200 % (le portable)
cargo run -p coquille -- --probe                            # examine GPU et écrans, n'affiche rien
```

- Le plus rapide : `scripts/debug.sh` compile (debug) et lance coquille et le dock en imbriqué. `scripts/debug.sh left` pour un seul écran, `-f` en plein écran, `--mock` pour un dock simulé, `-- <options de coquille>` pour le reste. Les boutons de session du dock y sont simulés.
- Souris : chaque fenêtre occupe tout son écran ; glisser sa barre de titre au-delà de 32 px montre les autres écrans, relâcher dessus l'y envoie (ailleurs, rien ne change). Un dialogue flotte : glisser sa barre de titre le déplace, tirer un bord ou un coin le redimensionne (le compositeur impose alors sa taille). La barre de titre porte « réduire » et « fermer » ; une demande d'agrandissement de l'appli est ignorée.
- Dock : `target/debug/coquille --role left --spawn "$PWD/target/debug/coquille-dock --mock"` (tout simulé) ; sans `--mock`, vraies fenêtres et vrais services. Détail dans `crates/dock/README.md`. Simulé, le dock prend son thème dans `config.toml`, pas dans `--theme` du compositeur : pour le voir en or, `XDG_CONFIG_HOME` vers une copie de la configuration avec `theme = "gold"`.
- Une capture (`--screenshot`) attend une image de la fenêtre imbriquée : si la session hôte la garde cachée (sans rappel d'image), rien ne vient. `--fullscreen` la rend visible.
- Raccourcis (touche Mod = `Super` sur le matériel, `Alt` en imbriqué) : `Mod+Entrée` terminal ; `Mod+S` Paramètres ; `Mod+R` restaure la dernière fenêtre réduite ; `Mod+L` verrouille ; `Mod+Maj+E` quitter. **`Alt+Tab`** (avec `Alt` lui-même, même sur le matériel, et même en jeu) : le sélecteur de fenêtres, au milieu de l'écran du pointeur, une tuile par fenêtre (icône, nom de l'appli, titre), dans l'ordre où elles ont servi ; `Tab` ou les flèches avancent, `Maj+Tab` recule, relâcher `Alt` montre la fenêtre choisie (réduite, elle revient ; cachée par un jeu, elle passe devant lui, comme depuis le dock), `Échap` renonce. Pendant le choix, les autres touches ne vont pas à l'appli (`switcher.rs`, `decoration/switcher.rs`). Sans Mod, même en jeu : les touches de luminosité d'un portable et les touches multimédia (volume, muet, micro, lecture : transmises au dock, qui tient le son et la luminosité et montre une pastille `coquille-osd`) ; `Impr Écran` pour la capture d'écran par région.
- Mode jeu : `Mod+Échap` remet le jeu en fenêtre ; `Mod` seul ouvre le lanceur du dock et libère le pointeur. (En imbriqué, GNOME garde `Alt+Échap` pour lui : ce raccourci ne s'essaie qu'avec `--debug-input`.)
- Thème des applis : `--app-theme` le donne aussi en imbriqué, en réécrivant les réglages GNOME et GTK de la session hôte. Pour essayer sans y toucher : `dbus-run-session` avec `XDG_CONFIG_HOME` et `XDG_RUNTIME_DIR` jetables (dconf y écrit ; `WAYLAND_DISPLAY` en chemin absolu, et un `XDG_RUNTIME_DIR` court, sinon le chemin du socket dépasse la limite).
- Applications X11 : `DISPLAY` est transmis aux programmes lancés par le compositeur (et aux services de la session avec `--export-environment`). `--no-xwayland` ou `xwayland = false` s'en passent.
- Sorties de secours, sans Mod : `Ctrl+Alt+Retour arrière` quitte, `Ctrl+Alt+F1…F12` change de terminal virtuel, `--exit-after <secondes>` quitte tout seul.
- Vérifier le rendu sans regarder l'écran (imbriqué) : `--screenshot fichier.png --screenshot-delay 3000` enregistre la sortie puis quitte ; `--debug-input "2500 move 400 450; 100 click; 300 key alt+1"` rejoue des entrées (syntaxe dans `crates/compositor/src/debug.rs`) et ignore alors la vraie souris. Un glisser s'écrit `down`, `move…`, `up` ; une touche tenue, `press alt` … `release alt` ; `rclick`, `mclick` et `wheel 3` (ou `-1`) rejouent le clic droit, le clic milieu et la molette. Placer le pointeur dès `0 move x y` : une fenêtre s'ouvre sur l'écran où il se trouve à ce moment-là. `rel dx dy` déplace le pointeur comme une vraie souris (chemin du backend matériel : pointeur verrouillé, mouvement relatif), alors que `move` le pose comme le fait la fenêtre hôte. `--animation-slowdown 10` rend les animations dix fois plus lentes, pour les capturer en route.
- Clients de test utiles en imbriqué : `kitty --start-as fullscreen` (plein écran Wayland), `kitty -o linux_display_server=x11` et `glxgears` (X11), `GDK_BACKEND=x11 gnome-calculator` (menus X11). Un client SDL2 (`SDL_VIDEODRIVER=wayland` ou `x11`, `SDL_SetRelativeMouseMode`) verrouille le pointeur ; `libSDL2` est là, quelques lignes de Python `ctypes` suffisent.
- `--probe` exerce sur la vraie carte tout ce qui ne demande pas de posséder les écrans : EGL sur GBM, moteur de rendu, shaders, détection et rôles des écrans, capacité VRR de chacun. À lancer après tout changement du backend matériel.

- Paramètres : le bouton du dock (à côté de la déconnexion) lance `coquille-settings` sur le fichier que lit le dock, `Mod+S` sur celui que lit le compositeur. À la main : `target/debug/coquille-settings --config FICHIER --page screens` (`appearance`, `wallpaper`, `screens`, `game`, `system`). Détail dans `crates/settings/README.md`.

Réglages de `config.toml` (modèle commenté : `config/config.toml` ; les réglages généraux doivent précéder les sections) : `theme` (`"light"`, `"dark"` ou `"gold"`), `accent` (ignoré en `"gold"`), `terminal`, `lock_command` (écran de verrouillage ; par défaut hyprlock puis swaylock), `xwayland`, `[glass]` (`blur` = `true`, `strength` de 1 à 5, défaut `3` ; `apps`, liste facultative d'`app_id` recevant le flou d'arrière-plan, par défaut les applis GNOME hors Showtime/Snapshot), `[wallpaper]` (`path`, `left`, `center`, `right`, `mode` ; `definition` : `"1080p"` ou `"4k"`, version du fond « glass » des écrans 16:9, automatique sans le réglage ; le fond par défaut a sa version de nuit en thème sombre, et le thème or ses plaques d'or brossé `gold-*`), `[outputs]`, `[scale]` (`left`, `center`, `right` : de `1.0` à `3.0` par pas de `0.25`), `[keyboard]` (`layout`, `variant` ; `numlock` : Verr. Num. allumé au démarrage, `true` par défaut, gardé comme Verr. Maj. quand la disposition change à chaud), `[mouse]`, `[touchpad]` (`tap`, `tap_drag`, `disable_while_typing`, `natural_scroll` : `true` par défaut ; `accel_speed` ; `click_method` : `"clickfinger"` ou `"areas"` ; seulement pour les pavés tactiles, la souris gardant `[mouse]`), pour le mode jeu `[game]` : `direct_scanout` (`true`), `vrr` (`true`), `[idle]` (`screen_off_secs` : extinction des écrans après inactivité, 600, 0 désactive ; `wake_on_motion`, `true`) et `[animations]` (`enabled`, `true`). Les sections `[dock]` (`favorites`, `icon_size`) et `[dock.screens]` (`left`, `center`, `right` : `"left"` ou `"right"`, le bord de la barre latérale de chaque écran) sont lues par le dock, qui réécrit `favorites` quand on les change à la souris ; `[spatial]` (`tasks_token`, `foundry_token`) donne leurs jetons aux cartes du lanceur.

## Installer

`scripts/install.sh` compile en release et installe **pour l'utilisateur** : `~/.local/bin/coquille`, `~/.local/bin/coquille-dock`, `~/.local/bin/coquille-keyring` (le trousseau), `~/.local/bin/coquille-polkit` (l'agent polkit) et le choix de portail `~/.config/xdg-desktop-portal/coquille-portals.conf` s'il n'existe pas, `~/.local/bin/coquille-session` (lanceur de session), `~/.local/bin/coquille-dock-watch` (lance le dock et le relance s'il tombe), `~/.local/bin/coquille-settings` et son entrée de menu `coquille-settings.desktop` (qui donne son nom et son icône à la fenêtre), une entrée de menu (imbriqué), les polices Figtree (`~/.local/share/fonts/coquille/`), le thème GTK4 (`~/.local/share/coquille/gtk-4.0/coquille.css`) et son garde-fou d'isolation GNOME/Plasma (`~/.config/autostart/coquille-gtk-cleanup.desktop`), et `~/.config/coquille/config.toml` s'il n'existe pas (modèle : `config/config.toml`). Il vérifie aussi que le thème d'icônes Reversal est là et, sinon, donne la commande pour installer le paquet (`paru -S reversal-icon-theme-git`) sans l'installer lui-même. À terme, coquille s'installera comme paquet AUR qui en dépendra (ticket 25).

Le dock démarre avec le compositeur, dans la session comme depuis l'entrée de menu. Aucun terminal n'est ouvert au démarrage : `Mod+Entrée` en ouvre un. `COQUILLE_NO_DOCK=1` s'en passe ; `COQUILLE_DOCK_ARGS` lui passe des options. Ses boutons Se déconnecter, Redémarrer et Éteindre sont **réels** (après confirmation) partout sauf avec `--mock` : en imbriqué aussi, Redémarrer redémarre la machine.

`scripts/install.sh --session` ajoute en plus deux sessions à l'écran de connexion (`/usr/share/wayland-sessions/`) : « coquille » et « coquille (essai, 60 secondes) », et le portail du trousseau (`/usr/share/xdg-desktop-portal/portals/coquille.portal`) ; ce sont les seuls endroits qui demandent `sudo`. La session par défaut n'est jamais modifiée. `scripts/install.sh --uninstall` retire tout.

### Écran de connexion (greetd)

Essai sans greetd, en imbriqué : `coquille --backend nested --role center --greeter --config <apparence.toml> --spawn "coquille-login --demo --root <dossier>"`. Le faux greetd accepte « coquille » et bloque le compte après trois échecs. `<dossier>/appearance/<compte>.toml` donne le thème (une copie réduite de `config.toml`).

`scripts/install.sh --greeter` installe l'écran de connexion **sans changer de gestionnaire de connexion** (`sudo`) : `coquille`, `coquille-login`, `coquille-login-config` et `coquille-greeter` dans `/usr/local/bin`, les fonds dans `/usr/local/share/coquille/wallpapers`, la règle polkit de la connexion automatique, `/var/lib/coquille-login/` (apparence, dernière session, journaux `log/compositor.log` et `log/login.log`), et `/etc/greetd/config.toml` (l'ancien gardé en `config.toml.orig`). Il faut le paquet `greetd` (`sudo pacman -S greetd`, jamais installé par le script). Relancer `--greeter` après un changement du compositeur ou de l'écran de connexion : les copies de `/usr/local` ne suivent pas `install.sh` seul.

Passer de GDM à greetd, **avec un autre terminal ou SSH ouvert** :

```
sudo systemctl disable gdm && sudo systemctl enable greetd   # puis redémarrer
sudo systemctl disable greetd && sudo systemctl enable gdm   # retour arrière
```

Journaux : `~/.local/state/coquille/session.log` (et `session.previous.log` pour le démarrage d'avant), paniques comprises. Ce que dit le serveur X va à côté, dans `xwayland.log`, ce que dit le dock dans `dock.log` (et `dock.previous.log`), ce que dit le trousseau dans `keyring.log` (et `keyring.previous.log`), et ce que dit l'agent polkit dans `polkit.log` (et `polkit.previous.log`).

## Références à étudier avant de coder

- **niri** (Rust, Smithay) : multi-écrans, direct scanout, VRR, XWayland, finitions.
- **cosmic-comp** (Rust, Smithay) : tiling et gestion de plusieurs écrans.
