# Phase 5 — Session autonome

À terme, coquille sera **le seul bureau installé** sur le poste. Le
compositeur et le dock sont déjà indépendants. La session, elle, repose
encore sur des services que fournissent Plasma ou GNOME, ou que personne ne
fournit. La phase 5 les reconstruit, dans l'ordre ci-dessous, pour qu'on
puisse retirer Plasma et GNOME sans rien perdre d'essentiel.

Bilan initial du 18 octobre 2026, mis à jour le 17 décembre 2026. Le partage d'écran (étape 5, ticket 33) reste la seule étape principale non encore implémentée.

## Déjà indépendant

Compositeur, XWayland et gestionnaire de fenêtres X11, décorations, mode
jeu ; dock (barre, lanceur, zone de notification : la crate `system-tray`
tient son propre `StatusNotifierWatcher`, sans `kded6` ; le dock tient
aussi la zone de notification X11 des icônes Wine et Proton, sans
`xembedsniproxy`) ; centre de
contrôle et mixeur (`pactl`, `nmcli`, `bluetoothctl`, `ddcutil`, outils
indépendants de tout bureau) ; écran « Paramètres » ; fond d'écran ;
captures d'écran depuis le centre de contrôle ; déconnexion, redémarrage, extinction
(`systemctl`) ; thème d'icônes Reversal.

## Dépendances directes vers un autre bureau

| Dépendance | Paquet | Gravité |
|---|---|---|
| `gsettings get org.gnome.desktop.interface icon-theme` (`apps/src/icons.rs`) | glib2, gsettings-desktop-schemas | faible : ni l'un ni l'autre n'est un bureau, et ce n'est qu'un repli sans Reversal |
| écran de connexion GDM | **gdm** (GNOME) | haute : remplacé par greetd et `coquille-login`, ticket 39 |

## Étapes

Ordre conseillé : le plus d'effet pour le moins de code d'abord, le plus
gros morceau (la capture pour le partage d'écran) ensuite.

- [x] 1. **Notifications.** Fait le 18 octobre 2026, vérifié en imbriqué
      sur un bus D-Bus isolé. Le dock sert `org.freedesktop.Notifications`
      (`dock/src/backend/notify.rs`) : bulles en layer-shell au bout du dock
      (`dock/src/ui/toasts.rs`), historique des notifications encore
      ouvertes dans le centre de contrôle, « Ne pas déranger » manuel et
      automatique pendant un jeu. Détail dans `crates/dock/README.md`. Pas
      encore vu dans la vraie session (Discord, Steam, Firefox).
- [x] 2. **Agent polkit**. `coquille-polkit` (crate `crates/polkit`), lancé
      par le compositeur depuis `coquille-session` : la demande de mot de
      passe administrateur, dans le style du shell, sur l'écran du pointeur
      ou à côté d'un jeu. Détail dans `crates/polkit/README.md`. Pas encore
      lancé depuis l'écran de connexion.
- [x] 3. **Portails, cible systemd et démarrage automatique.** Fait le
      29 novembre 2026 (ticket 35, à vérifier depuis l'écran de connexion) :
      `coquille-session.target` démarrée par le compositeur après l'export de
      l'environnement et arrêtée avec lui, d'où `graphical-session.target` et
      les entrées de démarrage automatique ; `default=gtk` dans
      `coquille-portals.conf` ; `wl-clip-persist` s'il est installé. Reste :
      relever les entrées d'autostart KDE ou GNOME qui ne devraient pas
      partir ; wlr pour la capture une fois l'étape 5 faite.
- [x] 4. **Veille, extinction des écrans, verrouillage.** Fait le
      29 novembre 2026 (tickets 22 et 23, à vérifier sur le matériel) :
      `ext-idle-notify-v1`, `idle-inhibit-unstable-v1`,
      extinction des écrans après `[idle] screen_off_secs`,
      `ext-session-lock-v1` avec hyprlock ou swaylock (`lock_command`),
      `Mod+L` et bouton « Verrouiller ». Depuis le 27 décembre 2026, la veille
      du dock exige un verrouillage confirmé et Coquille protège le bureau
      lors d'une veille externe via l'inhibiteur « delay » de logind.
- [ ] 5. **Capture d'écran pour le partage** (Discord, navigateur, OBS ;
      ticket 33). Le backend GNOME des portails exige Mutter, celui de KDE
      exige KWin.
      Implémenter `ext-image-copy-capture-v1` et `ext-image-capture-source-v1`
      (voire `wlr-screencopy`, plus répandu) pour `xdg-desktop-portal-wlr`,
      avec sa propre sélection d'écran ou un sélecteur à nous. Le plus gros
      morceau de la phase. Attention aux écrans ancrés : la capture d'un jeu
      ne doit pas casser l'affichage direct ni le VRR.
- [x] 6. **Clair / sombre et thèmes des applis.** Fait le 18 octobre 2026
      (voir « Thème des applis » dans `docs/conception/decisions-techniques.md`) : réglages GNOME
      (`color-scheme`, `gtk-theme`, `icon-theme` s'il a deux variantes),
      `settings.ini` de GTK, portail gtk pour les réglages, Qt par sa
      platform theme `gtk3`. Vérifié en imbriqué sur un bus isolé : Dolphin,
      Calculatrice (libadwaita), pavucontrol (GTK 4), une fenêtre GTK 3,
      au démarrage et à chaud. Restes :
      - sans `~/.config/kdeglobals` (installation qui n'a jamais connu
        Plasma), les applis KDE prennent un style par défaut illisible ;
        avec un `kdeglobals` qui nomme son style (Breeze), tout va bien ;
      - applis Qt 5 (VLC 3) : leur platform theme `gtk3` existe aussi, mais
        rien n'a été essayé avec elles ;
      - Plasma ne réécrit peut-être pas ces réglages en démarrant : après
        une session coquille en clair, une session Plasma en sombre peut
        garder des applis GTK 3 claires jusqu'au premier changement de thème
        (à vérifier).
- [x] 7. **Touches multimédia.** Fait le 29 novembre 2026, vérifié en
      imbriqué : volume, muet, micro muet, lecture / pause / suivant /
      précédent / arrêt, sans `Mod`, même en jeu et sur l'écran verrouillé ;
      transmises au dock (`pactl`, `playerctl`), qui montre une pastille
      `coquille-osd` 1,5 s (volume, micro, luminosité) sur l'écran de son
      dock, jamais sur un jeu. Volume et luminosité se répètent quand la
      touche est tenue. Restes : pastille en verre simple (pas le verre
      liquide), répétition à rythme fixe (pas celui du clavier), jamais
      essayé avec un vrai lecteur.
- [ ] 8. **Écran de connexion.** *(implémenté, en attente de vérification matériel : ticket 39)*
      - Remplacer GDM par greetd et un greeter à nous, `coquille-login`
        (et `coquille-login-core`, maquette `docs/maquettes/connexion/`). Écrit le
        15 décembre 2026, à essayer sur le matériel. Le trousseau n'a plus
        besoin de PAM.
        Ne rien changer sans l'accord de Jimmy (voir « Sécurité » dans
        `AGENTS.md`).
      - [x] Pont des icônes X11 : fait, le dock est la zone de notification
        XEmbed (`dock/src/backend/xembed.rs`), `xembedsniproxy` n'est plus
        lancé.

## Après les étapes

- [x] 9. Trousseau : `coquille-keyring` (`crates/keyring`) remplace
      gnome-keyring et KWallet comme Secret Service (`org.freedesktop.secrets`)
      et portail `Secret` dans la session coquille.
- [ ] 10. Agent Bluetooth dans le dock : jumeler un appareil qui demande une
      confirmation passe aujourd'hui par `bluedevil`.
- [ ] 11. Éclairage nocturne : `wlr-gamma-control-unstable-v1`, puis la
      bascule du dock (gammastep d'abord, ou à nous).
- [x] 12. Presse-papiers persistant : `coquille-clip-persist.service` est
      installé et relié à `coquille-session.target` (étape 3) dès que
      `wl-clip-persist` est présent.
- [ ] 13. Agent de secrets NetworkManager (mot de passe Wi-Fi) : seulement si
      le poste passe un jour au Wi-Fi.

## Protocoles Wayland secondaires

Pas indispensables, mais des applis les attendent : `wp-tearing-control`
(jeux, en complément du VRR), `presentation-time` (ticket 24),
`xdg-foreign` (dialogues des portails rattachés à leur fenêtre),
`keyboard-shortcuts-inhibit` (machines virtuelles, bureau à distance),
`foreign-toplevel`, sélection primaire (limite connue),
`single-pixel-buffer`.

## Paquets

- **À garder** (pas des bureaux) : pipewire et wireplumber, networkmanager,
  bluez, udisks2, upower, power-profiles-daemon, xdg-user-dirs,
  xdg-desktop-portal et xdg-desktop-portal-gtk (pour `Settings` et repli `default=gtk` ; `FileChooser` est assuré par `coquille-files` avec repli `gtk`),
  glib2 et dconf, wl-clipboard, kitty (et `greetd` pour `coquille-login`).
- **À remplacer avant de retirer Plasma et GNOME** : plasma-login-manager,
  le démon de
  notifications de plasmashell. Et les applis du quotidien venues de KDE ou
  GNOME (Dolphin ou Nautilus, Spectacle, Discover…) : elles peuvent rester
  seules, mais tirent une part de leur bureau en dépendance.

## Fin de phase

Une session coquille ouverte depuis l'écran de connexion, Plasma et GNOME
désinstallés (ou leurs services masqués pour l'essai), où : une
notification s'affiche, une demande polkit aboutit, Discord partage un
écran, les écrans s'éteignent puis se verrouillent, Discord et Steam
démarrent seuls, une appli libadwaita suit le thème sombre.
