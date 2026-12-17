# État d'avancement

Instantané au 17 décembre 2026, **peut être obsolète** : le code et [`tickets/`](tickets/README.md) font foi. coquille tourne désormais en session réelle sur le PC de bureau ; chaque section précise néanmoins ce qui reste à vérifier sur le matériel (ou sur le portable). Corriger ou supprimer une section dès qu'elle est fausse.

## État des fenêtres

Chaque fenêtre normale occupe tout son écran, bord à bord, à côté de la barre latérale ; celle qui s'affiche est la dernière choisie sur cet écran (barre des tâches, `Alt+Tab`, clic). Les dialogues (fenêtres avec un parent, transitoires X11) flottent, centrés sur leur parent. Une fenêtre change d'écran par le menu de la barre latérale, par un clic sur son application dans la barre d'un autre écran, ou en glissant sa barre de titre (zones de dépôt floutées sur les autres écrans, `Échap` renonce). Barres de titre : « réduire » et « fermer » ; les demandes d'agrandissement des applis sont ignorées. Une appli s'ouvre sur l'écran du pointeur, ou à côté du jeu en cours ; un jeu Steam, au centre ; rien n'est mémorisé.

Vérifié par tests unitaires (modèle et compositeur). Les essais scriptés en imbriqué de ce fonctionnement datent d'avant la simplification du 30 novembre 2026 : à refaire, et jamais vu sur les trois vrais écrans ni sur le portable.

## État de la phase 3

Fait, **vérifié en imbriqué** (essais scriptés, captures relues) et par tests unitaires :

- plein écran = écran ancré, pour xdg-shell et X11 (demande avant ou après l'ouverture, sortie par l'appli, par `Mod+Échap`, ou parce que la fenêtre disparaît) ; règle 7 ; pas de décoration, de geste ni de barre latérale sur l'écran ancré ;
- pointer-constraints (verrouillage et confinement) et relative-pointer, avec un client SDL Wayland et un client SDL X11 ; `Mod` seul libère le pointeur, un clic le rend ;
- XWayland : fenêtres X11 gérées comme les autres (sur tout l'écran, dialogues flottants, barre de titre, changement d'écran, fermeture), menus et infobulles (fenêtres « override-redirect ») affichés et cliquables, presse-papiers partagé dans les deux sens, résolutions émulées (viewporter).

Fait mais **jamais exécuté** (backend matériel seulement, relu et compilé) :

- mouvement relatif venant de libinput (deltas accélérés et bruts) : le code est celui qu'exerce `rel`, seule la source des événements diffère ;
- **affichage direct et plan curseur** : sur un écran ancré (`ALLOW_PRIMARY_PLANE_SCANOUT | _ANY`), et plan matériel curseur (`ALLOW_CURSOR_PLANE_SCANOUT`) partout (sorties sans rotation), avec tranche dmabuf `TrancheFlags::Scanout` envoyée par feedback par surface au seul jeu ancré. Un échec fait redessiner l'image composée et coupe le raccourci concerné sur cet écran jusqu'à la fin de la session (voir audit `#14`) ;
- **VRR** : activé quand un jeu prend l'écran, coupé quand il le quitte, là où le connecteur l'annonce utilisable sans changement de mode (le centre). Un refus du pilote ou une image qui échoue le coupe pour de bon ;
- **flou et ombres en matériel (verre liquide)** : coût du flou sur les trois écrans réels (notamment le 3440×1440 ultra-large au centre) ; affichage direct toujours obtenu en jeu (`direct scanout: the buffer of the game is shown as it is` dans `session.log`). Une première version perdait des images sur le matériel (`BlitFramebuffer error` dans `session.log`, le 16 octobre) ; corrigée, vérifiée en imbriqué et par le chemin de capture hors écran, pas encore sur les vrais écrans : le journal ne doit plus contenir ni `BlitFramebuffer error` ni `glass: GL error`. `--probe` compile les shaders du verre sans erreur sur la RTX 4070 Ti SUPER ;
- le journal dit, pour chaque écran allumé, ce qu'il sait faire (`vrr=…`), puis `variable refresh rate switched`, et une fois par jeu `direct scanout: the buffer of the game is shown as it is` ou `direct scanout not possible for this frame: composited`. Pour les raisons détaillées du pilote, lancer depuis un TTY avec `RUST_LOG=info,smithay::backend::drm::compositor=trace` (très bavard : avec `--exit-after`).

Limites connues :

- une appli qui dessine sa propre barre peut être glissée par elle (demande de déplacement xdg-shell ou `_NET_WM_MOVERESIZE`), mais ses demandes de redimensionnement sont ignorées : un dialogue se redimensionne par les bords du shell ;
- ne jamais appeler `pointer.unset_grab` depuis un gestionnaire de requête client (`move_request`…) : le compositeur se bloque ;
- une fenêtre X11 sans décoration qui couvre l'écran sans demander le plein écran (`_NET_WM_STATE_FULLSCREEN`) n'est pas reconnue comme un jeu ;
- pas de sélection primaire (clic du milieu) ni de glisser-déposer entre X11 et Wayland ; pas de `xwayland-keyboard-grab` ;

## État de la phase 4 (dock)

Fait, **vérifié en imbriqué** (essais scriptés, captures relues) et par tests unitaires :

- panneaux layer-shell dans le compositeur : zone réservée, menus (popups), clavier à la demande, retrait sur un écran ancré ;
- canal du shell : état poussé, commandes (activer, fermer, réduire, ouvrir ou envoyer sur un écran, basculer le lanceur, changer de thème, quitter) ;
- règles du modèle : ouvrir sur un écran donné, jeux au centre (classe `steam_app_*`) ;
- une barre latérale par écran, à gauche ou à droite (en miroir) ; `Super` ouvre le lanceur sur l'écran du pointeur ;
- barre latérale : bouton du lanceur, heure et date, barre des tâches (favoris, puis toutes les applis ouvertes des trois écrans, marques ici / ailleurs / affichée / non-lus), clics, clic milieu, menu contextuel, réordonnancement des favoris, zone de notification, pilule notifications / centre de contrôle ; lanceur (`coquille-home` sur un écran sans fenêtre, `coquille-launcher` par-dessus une fenêtre : recherche, quatre cartes, grille paginée) ; centre de contrôle et mixeur ; favoris et thème réécrits dans `config.toml`.

Fait mais **jamais exercé pour de vrai** : couper le réseau ou le Bluetooth depuis le centre de contrôle (les états sont lus, les bascules n'ont pas été actionnées), la luminosité (`ddcutil` n'est pas installé), Redémarrer et Éteindre (seule la déconnexion a été essayée, en imbriqué).

Intégration à la session : écrite, **essayée en imbriqué et dans un dossier d'essai seulement** (`scripts/install.sh` avec `PREFIX`, `SESSIONS_DIR` et les dossiers XDG redirigés ; `coquille-dock-watch` relance bien un dock tué et s'arrête avec le compositeur). Jamais lancée depuis l'écran de connexion. Si le dock ne s'affiche pas sur le matériel (il dessine avec le GPU, par wgpu), `ICED_BACKEND=tiny-skia` le fait dessiner sans.

Pas fait : les messages non lus réels ; glisser une icône du lanceur vers un écran (ticket 28). Limites du dock : `crates/dock/README.md`.

## État de l'écran « Paramètres »

Fait, **vérifié en imbriqué** et par tests unitaires : dix pages (Apparence, Fond d'écran, Écrans, Audio, Mode jeu, Souris et pavé, Raccourcis clavier, Applications par défaut, Services externes, Système) ; chaque changement est écrit aussitôt dans `config.toml` (écriture atomique en `0600` avec verrou, via `coquille-config`) et appliqué à chaud (sauf XWayland et l'échelle X11, au prochain démarrage) ; le thème changé depuis le dock se reflète dans la fenêtre ; hors de coquille, la fenêtre règle le fichier pour le prochain démarrage. Les jetons API de « Services externes » sont enregistrés dans `coquille-keyring` sous Linux (et dans `config.toml` sous Windows), via `coquille-ui` (`secrets`).

Fait mais **jamais exécuté** (backend matériel) : le choix du connecteur de chaque écran (en imbriqué les écrans sont simulés, la liste est remplacée par « Écrans simulés » ; l'échange de deux connecteurs a été essayé sans compositeur et par tests) ; l'affichage direct et le VRR coupés ou remis en cours de session (`Udev::set_game`) ; les réglages libinput appliqués aux périphériques pointeur (`Udev::set_mouse`).

Limites connues :

- pas de réglage pour les favoris du dock : ils se règlent à la souris dans la barre latérale ;
- les dispositions du clavier portent leur nom anglais (celui de XKB) ;
- la disposition donnée par `--keyboard-layout` l'emporte sur le fichier : la changer dans l'écran est alors sans effet jusqu'au prochain démarrage sans l'option ;

## État du trousseau

Fait, **vérifié sur un bus D-Bus isolé** (`dbus-run-session`, rien ne touche au trousseau de la session) et par tests unitaires :

- avec `secret-tool` (libsecret, session chiffrée DH) : enregistrer, remplacer, chercher, lire, effacer, collection `session` oubliée au redémarrage, secrets retrouvés après redémarrage ;
- clé scellée par `systemd-creds --user` puis descellée au redémarrage ;
- mauvaise clé : refus de démarrer, fichier intact ; `--until` : arrêt avec le processus suivi ;
- portail : 64 octets par appli, les mêmes d'une demande à l'autre, distincts d'une appli à l'autre ;
- Electron 43 : `basic_text` sans la variable, `gnome_libsecret` avec, et sa clé « Chromium Safe Storage » rangée chez nous.

Pas fait : la session réelle depuis l'écran de connexion (arrêt de gnome-keyring, applis qui gardent leur connexion d'une session à l'autre), et un vrai Flatpak.

Limites connues :

- **on est reparti de zéro** : rien n'est repris de gnome-keyring ni de KWallet. Sous coquille, chaque appli demande une reconnexion une fois, et Chrome n'y retrouve pas les mots de passe qu'il gardait ;
- **Plasma garde ses trousseaux** (gnome-keyring pour Chrome, KWallet pour Electron) : ces applis chiffrent leurs données avec une clé différente selon la session, et peuvent se déconnecter à chaque passage de l'une à l'autre ;
- qui ouvre la session ouvre les secrets (pas de verrouillage) ; root sur cette machine, avec le TPM, peut desceller la clé ;
- si gnome-keyring prend le nom avant lui (activé par D-Bus entre son arrêt et le démarrage du trousseau), le trousseau attend son tour (`waiting for it to leave` dans `keyring.log`) ;
- ni agent SSH, ni interfaces propres à gnome-keyring (Seahorse).

## État de l'agent polkit

Fait, **vérifié dans la vraie session coquille** avec Jimmy (bus système, polkit 128, agent lancé à la main, `setsid pkexec true` sans terminal) : bon mot de passe (`pkexec` rend 0), mauvais (erreur, nouvel essai), « Annuler » (`Request dismissed`, et rien de compté par faillock), demande annulée quand l'appli abandonne, deux demandes à la fois montrées l'une après l'autre. **En imbriqué** (`--demo`, captures relues) : mauvais mot de passe (erreur, champ qui reprend le clavier), « Vérification… », `Échap`, choix du compte ; demande sur l'écran latéral pendant un jeu au centre, par-dessus le jeu sur un écran seul. Tests unitaires : la logique de l'agent, le protocole de l'assistant, les comptes.

Pas fait : lancé par `coquille-session` depuis l'écran de connexion ; une action d'udisks depuis le gestionnaire de fichiers.

Limites connues :

- chaque mauvais mot de passe compte pour `pam_faillock` (trois de suite verrouillent le compte, `sudo` compris, dix minutes) ; une demande annulée pendant la vérification aussi ;
- un lecteur d'empreintes n'est pas pris en charge : l'assistant ne démarre qu'au mot de passe validé ;
- un agent qui tombe n'est pas relancé ; ni icône de l'action ni détails dépliables.

## État des animations

Fait, **vérifié en imbriqué** (captures ralenties par `--animation-slowdown`, relues) et par tests unitaires (courbes, ressort qui ne dépasse jamais, reprise d'un mouvement en cours) : ouverture, fermeture, réduction vers la barre latérale, retour d'une fenêtre réduite, zones de dépôt et Alt+Tab en fondu, panneaux du dock qui glissent depuis leur bord ou s'ouvrent en fondu. Jamais vu sur les trois vrais écrans.

Limites connues :

- le contenu d'une fenêtre qui change de taille est étiré pendant le mouvement (l'appli dessine déjà à sa nouvelle taille) ;
- changer la fenêtre affichée d'un écran et couvrir l'écran par un jeu ne sont pas animés ;
- une fenêtre fermée en plein mouvement s'efface depuis sa place d'arrivée ; une qui n'a jamais été vue immobile (fermée pendant qu'elle s'ouvrait) disparaît d'un coup ;
- pendant une animation, tous les écrans sont redessinés à chaque image, même ceux où rien ne bouge (images vides, peu coûteuses).

## État du portable (mise à l'échelle, écran unique)

Fait, **vérifié en imbriqué** (essais scriptés, captures relues) et par tests unitaires :

- mise à l'échelle à 125, 150, 175 et 200 % : décorations, verre, curseur et texte nets, aux mêmes proportions qu'à 100 % ; kitty et le dock nets (échelle fractionnaire côté client) ; 100 % inchangé sur les trois écrans simulés ;
- échelle changée à chaud depuis le fichier (et la page « Écrans », qui ne montre que les écrans présents, un seul s'appelant « Écran ») ;
- écran unique : barre latérale, lanceur, centre de contrôle ; en jeu, lanceur par-dessus le jeu et fenêtre amenée par-dessus depuis la barre ;
- batterie simulée (`--mock`) : barre, centre de contrôle ; règles d'alerte et lecture d'`upower` par tests ; réglages du pavé tactile écrits et relus (page « Souris et pavé », visible hors de coquille ou avec un pavé).

Fait mais **jamais exécuté sur le portable** : le connecteur `eDP` et son mode à l'échelle (backend matériel), X11 en natif à 200 % (seulement à 100 % en imbriqué, puisque la fenêtre imbriquée a une seule échelle et que XWayland prend la plus grande au démarrage), les réglages libinput d'un vrai pavé, le rétroéclairage (`busctl` vers logind, signature vérifiée sur ce poste), les touches de luminosité, `upower` sur une vraie batterie, la veille par le capot (logind) et l'image redessinée à l'ouverture, le bouton « Mettre en veille ».

Limites connues :

- un écran à une échelle et un autre à une autre : X11 prend la plus grande (les applis X11 sont petites sur l'écran à 100 %) ;
- capot fermé avec un écran externe : rien n'est fait (branchement d'un nouvel écran, ticket 32) ;
- pas de gestes du pavé (balayage à trois doigts).

## État de la session autonome (phase 5, étapes 3, 4 et 7)

Fait le 29 novembre 2026 (tickets 03, 22, 23 et 35, détail et vérifications restantes dans chacun), **vérifié par tests et en imbriqué seulement** :

- **Session systemd** (`session.rs`) : avec `--export-environment`, le compositeur exporte l'environnement puis démarre `coquille-session.target` (`graphical-session.target`, démarrage automatique XDG) ; à la sortie, même sur panique, il l'arrête et retire ses variables de `systemd --user`. `coquille-clip-persist.service` si `wl-clip-persist` est installé ;
- **Écran rallumé** (`backend/hotplug.rs`) : surface DRM rendue au débranchement, réglage de mode refait au retour (trois essais) ; fenêtres et modèle intacts ;
- **Veille des écrans** (`idle.rs`) : `ext-idle-notify-v1`, `idle-inhibit` (vidéo, jeu ancré), extinction DPMS après `[idle] screen_off_secs` ; l'entrée qui réveille n'atteint pas les applis ; au réveil, les connecteurs sont relus ;
- **Verrouillage** (`lock.rs`) : `ext-session-lock-v1` avec un locker externe (`lock_command`, sinon hyprlock puis swaylock, **aucun n'est installé ici**) ; rien du bureau n'est dessiné ni ne reçoit d'entrée ; un locker mort laisse la session verrouillée, `Mod+L` en relance un. Ne jamais démonter les saisies (`unset_grab`) dans le gestionnaire `lock` : c'est différé (`insert_idle`) ;
- **Touches multimédia** : transmises au dock (`Event::Media`), qui pilote `pactl` et `playerctl` et affiche la pastille `coquille-osd` ; volume et luminosité se répètent quand on tient la touche (minuteur du compositeur, 400 puis 80 ms).

## État du gestionnaire de fichiers (`coquille-files`)

Fait (`crates/files`, détail dans `crates/files/README.md`) : gestionnaire natif en Rust pur (`iced` + `zbus`, sans GTK/Qt/GVfs) et portail XDG `FileChooser` (`--portal`, `OpenFile`/`SaveFile`/`SaveFiles`). Navigation, onglets, recherche récursive, groupement (date, type, nom, taille, extension), volumes locaux/réseau/cloud (`fstab`, `mountinfo`, UDisks2), glisser-déposer bidirectionnel, corbeille, compression/extraction (`bsdtar`). Reste à faire : virtualisation pour les très gros dossiers et remplacement du polling 5 s par `inotify` (voir [`audit-technique.md`](audit-technique.md)).

## État de l'écran de connexion (`coquille-login`)

Fait (`crates/login` et `crates/login-core`, détail dans `crates/login/README.md`, à vérifier sur le matériel : ticket 39) : greeter `greetd` dans le thème de la session, `coquille --greeter` (sans XWayland, sans splash, sans canal du shell, globals privilégiés filtrés), copie d'apparence nettoyée dans `/var/lib/coquille-login/appearance/<compte>.toml`, connexion automatique via `pkexec coquille-login-config`, drop-ins empêchant PipeWire/WirePlumber sous `greeter`.

## État du portage Windows

Maintenu en parallèle (`crates/win`, `dock`, `settings`, `apps`, `coquille-login-core`, correctif DX12 dans `vendor/iced_wgpu`). Détail et limites dans [`windows.md`](windows.md).

## État du lanceur

Fait, **vérifié en imbriqué** et par tests unitaires : recherche, quatre cartes de verre liquide (« Vie quotidienne » lue sur l'API `home.vuidart.com`, « Tâches des projets » lue sur l'API `foundry.vuidart.com` — jetons stockés dans `coquille-keyring` sous Linux, ou `[spatial]` dans `config.toml` sous Windows —, « Jeux » avec la ludothèque Steam, le temps de jeu de `localconfig.vdf` et des notes gardées dans `game_notes.json`, « Agenda · 7 jours »), grille paginée des applications.

Limites connues :

- la carte « Agenda · 7 jours » (et le calendrier du dock) montre encore des données simulées en attendant une vraie source (« Vie quotidienne » et « Tâches des projets » sont branchées sur leurs API) ;

## Backend matériel : ce qui est fait et ce qui ne l'est pas

- Un seul GPU : celui du démarrage (la NVIDIA). Écrans et rôles fixés **au démarrage** : un écran connu qui s'éteint et se rallume (DisplayPort) est retrouvé (`backend/hotplug.rs`, ticket 03), un nouvel écran est ignoré (ticket 32).
- Rôles des écrans : `[outputs]` du fichier de configuration, sinon le plus large au centre (un écran seul est le centre). Placés côte à côte selon leur taille logique (à leur échelle), alignés en haut. Le pointeur passe d'un écran à son voisin à la même proportion de la hauteur (`outputs::cross`) : le bas du centre (1440 px) mène au bas d'un écran latéral (1080 px), sans mur. Le chemin n'a jamais été essayé sur les vrais écrans : en imbriqué, ils ont tous la même hauteur.
- Tout est composé par le GPU, sauf l'écran d'un jeu (affichage direct et VRR, voir l'état de la phase 3) et le curseur (plan matériel curseur activé quand le pilote l'accepte). Pas de plans overlay. Synchronisation explicite activée quand le pilote la propose.
- Un agent exécuté dans la session graphique en cours ne peut pas tester le backend matériel directement (elle possède les écrans) : seuls `--probe` et le mode imbriqué sont vérifiables sans intervention manuelle.

## Références à étudier avant de coder
