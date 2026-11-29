# État d'avancement

Instantané sorti de `CLAUDE.md` le 29 novembre 2026, **peut être obsolète** : le code et `docs/tickets/` font foi.

## Matériel et environnement

- Distribution : **CachyOS** (base Arch Linux), gestionnaire de paquets `pacman`/`paru`.
- Trois écrans, **tous en paysage** :
  - gauche : 16:9
  - centre : **21:9 ultra-large** (l'écran principal)
  - droite : 16:9
- Souris avec **boutons latéraux** (avant / arrière). Usage majoritairement souris, pas d'un workflow clavier.
- Carte graphique : **NVIDIA RTX 4070 Ti SUPER**, pilote propriétaire (`nvidia_drm modeset=Y`). Les trois écrans y sont branchés : DP-1 (1920×1080), DP-2 (3440×1440, centre), HDMI-A-1 (1920×1080). Un iGPU AMD Radeon 610M existe aussi, sans écran. Conséquences :
  - backend udev : prendre la NVIDIA comme GPU principal, ignorer l'iGPU ;
  - synchronisation explicite (`linux-drm-syncobj`) indispensable ;
  - direct scanout sur plans overlay plus restreint que sur AMD/Intel : à valider, pas acquis ;
  - VRR : d'après `--probe`, seul le centre (DP-2) se dit capable (`vrr_capable`), et le pilote expose l'interrupteur `VRR_ENABLED`.
- Beaucoup de jeux tournent via **Proton / XWayland** : le support XWayland n'est pas optionnel.
- **Second poste : un portable à écran 4K, un seul écran** (connecteur `eDP`), avec pavé tactile, rétroéclairage et batterie. Son écran unique prend le rôle **centre** ; il se règle à 200 % (`[scale]`). Un seul GPU, **Intel** (pas d'hybride, pas de PRIME) : coquille prend celui du démarrage, sans rien à choisir. Contrairement à la NVIDIA, ses plans overlay ne sont pas écartés (`light` dans `backend/udev.rs`) : le compositeur DRM de Smithay peut y poser des éléments, chemin jamais essayé.


### État de la phase 2

Terminée : trois écrans réels, flottant par défaut à la taille choisie par l'appli, glisser-déposer vers les emplacements, onglets (depuis en capsules au-dessus des emplacements), mémoire par appli, écran libre, barre de rangement (retirée depuis), redimensionnement des flottantes, ratio à la souris, bouton « réduire ». L'échange avec le centre (⇄), la disposition « Onglets », puis l'écran libre et les raccourcis `Mod+1` à `5` ont été retirés depuis (dispositions adaptatives, voir plus bas).

La disposition d'un écran se change dans « Paramètres ».

### État de la phase 3

Fait, **vérifié en imbriqué** (essais scriptés, captures relues) et par tests unitaires :

- plein écran = écran ancré, pour xdg-shell et X11 (demande avant ou après l'ouverture, sortie par l'appli, par `Mod+Échap`, ou parce que la fenêtre disparaît) ; règle 7 ; pas de décoration, de geste ni d'emplacement sur l'écran ancré ;
- pointer-constraints (verrouillage et confinement) et relative-pointer, avec un client SDL Wayland et un client SDL X11 ; `Mod` seul libère le pointeur, un clic le rend ;
- bords collants (essayés avec `rel`) ;
- XWayland : fenêtres X11 gérées comme les autres (flottantes à la taille demandée, barre de titre, emplacements, onglets, mémoire par `WM_CLASS`, fermeture), menus et infobulles (fenêtres « override-redirect ») affichés et cliquables, presse-papiers partagé dans les deux sens, résolutions émulées (viewporter).

Fait mais **jamais exécuté** (backend matériel seulement, relu et compilé) :

- mouvement relatif venant de libinput (deltas accélérés et bruts) et bords collants sur le vrai mouvement : le code est celui qu'exerce `rel`, seule la source des événements diffère ;
- **affichage direct** : sur un écran ancré seulement, plan principal seulement. L'image du jeu part telle quelle tant que rien d'autre n'est sur son écran (le pointeur reste dessiné par le compositeur : dès qu'il est visible sur le jeu, l'image est composée). Un échec fait redessiner l'image composée et coupe l'affichage direct de cet écran jusqu'à la fin de la session ;
- **VRR** : activé quand un jeu prend l'écran, coupé quand il le quitte, là où le connecteur l'annonce utilisable sans changement de mode (le centre). Un refus du pilote ou une image qui échoue le coupe pour de bon ;
- **flou et ombres en matériel (verre liquide)** : coût du flou sur les trois écrans réels (notamment le 3440×1440 ultra-large au centre) ; affichage direct toujours obtenu en jeu (`direct scanout: the buffer of the game is shown as it is` dans `session.log`). Une première version perdait des images sur le matériel (`BlitFramebuffer error` dans `session.log`, le 16 octobre) ; corrigée, vérifiée en imbriqué et par le chemin de capture hors écran, pas encore sur les vrais écrans : le journal ne doit plus contenir ni `BlitFramebuffer error` ni `glass: GL error`. `--probe` compile les shaders du verre sans erreur sur la RTX 4070 Ti SUPER ;
- le journal dit, pour chaque écran allumé, ce qu'il sait faire (`vrr=…`), puis `variable refresh rate switched`, et une fois par jeu `direct scanout: the buffer of the game is shown as it is` ou `direct scanout not possible for this frame: composited`. Pour les raisons détaillées du pilote, lancer depuis un TTY avec `RUST_LOG=info,smithay::backend::drm::compositor=trace` (très bavard : avec `--exit-after`).

Limites connues :

- une appli qui dessine sa propre barre peut être glissée par elle (demande de déplacement xdg-shell ou `_NET_WM_MOVERESIZE`), mais ses demandes de redimensionnement sont ignorées : une fenêtre flottante se redimensionne par les bords du shell ;
- ne jamais appeler `pointer.unset_grab` depuis un gestionnaire de requête client (`move_request`…) : le compositeur se bloque ;
- une fenêtre X11 sans décoration qui couvre l'écran sans demander le plein écran (`_NET_WM_STATE_FULLSCREEN`) n'est pas reconnue comme un jeu ;
- pas de sélection primaire (clic du milieu) ni de glisser-déposer entre X11 et Wayland ; pas de `xwayland-keyboard-grab` ;
- pas de retour dmabuf « scanout » par surface : l'affichage direct dépend de ce que le jeu alloue de lui-même ;
- avec le VRR, un pointeur visible qui bouge fait remonter la fréquence (il n'est pas sur un plan matériel) ;
- bords collants inopérants en imbriqué avec la vraie souris : l'hôte possède le pointeur, rien ne peut le retenir ;

### État de la phase 4 (dock)

Fait, **vérifié en imbriqué** (essais scriptés, captures relues) et par tests unitaires :

- panneaux layer-shell dans le compositeur : zone réservée, menus (popups), clavier à la demande, retrait sur un écran ancré ;
- canal du shell : état poussé, commandes (activer, fermer, ouvrir sur un écran, oublier une place, basculer le tiroir, changer de thème, quitter) ;
- règles du modèle : ouvrir une fois sur un écran sans toucher à la mémoire, oublier une place, jeux au centre (classe `steam_app_*`) ;
- dock par écran, vertical (bord gauche ou droit) ou horizontal ; `Super` ouvre le lanceur sur l'écran du pointeur ;
- dock : barre (favoris, puis toutes les applis ouvertes des trois écrans, indicateurs, heure), déploiement au survol, clics, menu contextuel, réordonnancement ; tiroir (recherche, épinglées, applications paginées, jeux Steam) ; centre de contrôle et mixeur ; favoris et thème réécrits dans `config.toml`.

Fait mais **jamais exercé pour de vrai** : couper le réseau ou le Bluetooth depuis le centre de contrôle (les états sont lus, les bascules n'ont pas été actionnées), la luminosité (`ddcutil` n'est pas installé), Redémarrer et Éteindre (seule la déconnexion a été essayée, en imbriqué).

Intégration à la session : écrite, **essayée en imbriqué et dans un dossier d'essai seulement** (`scripts/install.sh` avec `PREFIX`, `SESSIONS_DIR` et les dossiers XDG redirigés ; `coquille-dock-watch` relance bien un dock tué et s'arrête avec le compositeur). Jamais lancée depuis l'écran de connexion. Si le dock ne s'affiche pas sur le matériel (il dessine avec le GPU, par wgpu), `ICED_BACKEND=tiny-skia` le fait dessiner sans.

Pas fait : les messages non lus réels ; glisser une icône du tiroir vers un écran (ticket 28). Limites du dock : `crates/dock/README.md`.

### État de l'écran « Paramètres »

Fait, **vérifié en imbriqué** (essais scriptés, captures relues en clair et en sombre) et par tests unitaires : cinq pages (Apparence, Écrans et dock, Mode jeu, Souris, Système) ; chaque changement est écrit aussitôt dans `config.toml` et appliqué à chaud (thème, accent, disposition et sens du dock par écran, vitesse du pointeur, profil d'accélération, défilement naturel, inversion des boutons, disposition du clavier) ; le thème changé depuis le dock se reflète dans la fenêtre ; hors de coquille, la fenêtre règle le fichier pour le prochain démarrage.

Fait mais **jamais exécuté** (backend matériel) : le choix du connecteur de chaque écran (en imbriqué les écrans sont simulés, la liste est remplacée par « Écrans simulés » ; l'échange de deux connecteurs a été essayé sans compositeur et par tests) ; l'affichage direct et le VRR coupés ou remis en cours de session (`Udev::set_game`) ; les réglages libinput appliqués aux périphériques pointeur (`Udev::set_mouse`).

Limites connues :

- pas de réglage pour les favoris du dock, les épinglées et la taille du lanceur : ils se règlent à la souris dans le dock ;
- les dispositions du clavier portent leur nom anglais (celui de XKB) ;
- la disposition donnée par `--keyboard-layout` l'emporte sur le fichier : la changer dans l'écran est alors sans effet jusqu'au prochain démarrage sans l'option ;

### État des capsules

Fait, **vérifié en imbriqué** (essais scriptés, captures relues en clair et en sombre) et par tests unitaires : groupes par emplacement, clic, survol, réduire, restaurer, fermer une fenêtre affichée ou non, glisser une capsule vers un autre emplacement, groupes qui suivent le ratio, disparition sur un écran ancré, « Au centre ». Jamais vu sur les trois vrais écrans.

Limites connues :

- deux fenêtres de la même appli dans un emplacement ont des capsules identiques (le nom de l'appli, pas le titre de la fenêtre) ;
- pas de réordonnancement des capsules à la souris ;
- au-delà de ce que la bande peut montrer en icônes seules, les dernières capsules sont coupées.

### État des fenêtres maximisées

Fait, **vérifié en imbriqué** (essais scriptés, captures relues en clair et en sombre) et par tests unitaires (modèle : pile maximisée, recouvrement, retour à la place d'avant, mémoire ; compositeur : géométrie des capsules et de l'écart entre groupes, double-clic) : demande xdg-shell (double-clic et bouton d'une appli GTK), demande X11 (bouton d'une appli GTK sous XWayland), double-clic sur la barre du shell, boutons « agrandir » de la barre d'une flottante et des capsules, retour au partage par une capsule d'emplacement, recouvrement par la capsule maximisée, restauration dans la colonne, réouverture maximisée par la mémoire, demandes faites à l'ouverture ignorées (kitty, éditeur GTK), groupe d'emplacement écarté du groupe maximisé en `Full`. Jamais vu sur les trois vrais écrans.

Limites connues :

- pas de raccourci clavier ni de zone de dépôt « maximisée » : on maximise depuis la fenêtre ou sa capsule ;
- une appli qui redemande son état d'avant plus d'une seconde après avoir dessiné est prise au mot ;
- le canal du shell ne dit pas qu'une fenêtre ou une habitude est maximisée (le dock n'en a pas l'usage).

### État des dispositions adaptatives

Fait, **vérifié en imbriqué** (essais scriptés, captures relues) et par tests unitaires : quatre dispositions par écran, choisies dans « Paramètres » et relues à chaud (passer de 3 à 2 colonnes empile la troisième en onglet dans la deuxième) ; 1, 2, 3 fenêtres rangées → tout l'écran, moitiés, tiers, la suivante en onglet ; colonne fermée → les autres s'élargissent ; zones de dépôt avec la nouvelle colonne à droite ; séparations des 3 colonnes réglées à la souris et retrouvées à la session suivante. Jamais vu sur les trois vrais écrans.

Limites connues :

- les colonnes d'un écran se renumérotent quand l'une se ferme : une appli mémorisée « colonne 3 » rouvre dans la plus proche disponible ;
- une nouvelle colonne s'ouvre toujours à droite en `Super + glisser` (la mémoire, elle, rouvre une colonne à sa place) : pour réordonner, on déplace une fenêtre ;
- la colonne maître est toujours à gauche.

### État du trousseau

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

### État de l'agent polkit

Fait, **vérifié dans la vraie session coquille** avec Jimmy (bus système, polkit 128, agent lancé à la main, `setsid pkexec true` sans terminal) : bon mot de passe (`pkexec` rend 0), mauvais (erreur, nouvel essai), « Annuler » (`Request dismissed`, et rien de compté par faillock), demande annulée quand l'appli abandonne, deux demandes à la fois montrées l'une après l'autre. **En imbriqué** (`--demo`, captures relues) : mauvais mot de passe (erreur, champ qui reprend le clavier), « Vérification… », `Échap`, choix du compte ; demande sur l'écran latéral pendant un jeu au centre, par-dessus le jeu sur un écran seul. Tests unitaires : la logique de l'agent, le protocole de l'assistant, les comptes.

Pas fait : lancé par `coquille-session` depuis l'écran de connexion ; une action d'udisks depuis le gestionnaire de fichiers.

Limites connues :

- chaque mauvais mot de passe compte pour `pam_faillock` (trois de suite verrouillent le compte, `sudo` compris, dix minutes) ; une demande annulée pendant la vérification aussi ;
- un lecteur d'empreintes n'est pas pris en charge : l'assistant ne démarre qu'au mot de passe validé ;
- un agent qui tombe n'est pas relancé ; ni icône de l'action ni détails dépliables.

### État des animations

Fait, **vérifié en imbriqué** (captures ralenties par `--animation-slowdown`, relues) et par tests unitaires (courbes, ressort qui ne dépasse jamais, reprise d'un mouvement en cours, zone du dock) : ouverture, fermeture, réduction vers la barre du dock, maximiser, ranger par `Mod+glisser`, zones de dépôt et Alt+Tab en fondu, barre du dock qui glisse depuis son bord au démarrage ; dans le dock, tiroir qui sort de derrière une barre verticale et monte de derrière une barre horizontale, puis y rentre, icône qui saute au lancement, tuile qui grandit à l'ouverture d'une appli. Jamais vu sur les trois vrais écrans.

Limites connues :

- le contenu d'une fenêtre qui change de taille est étiré pendant le mouvement (l'appli dessine déjà à sa nouvelle taille) ;
- changer d'onglet, couvrir l'écran par un jeu et les capsules ne sont pas animés ;
- une fenêtre fermée en plein mouvement s'efface depuis sa place d'arrivée ; une qui n'a jamais été vue immobile (fermée pendant qu'elle s'ouvrait) disparaît d'un coup ;
- iced ne sait pas rendre un élément translucide : le contenu du tiroir glisse sans s'effacer, et une tuile qui disparaît de la barre part d'un coup (les voisines aussi se décalent d'un coup) ;
- le tiroir qui rentre garde le clavier et les clics jusqu'à ce qu'il soit fermé (200 ms) ;
- pendant une animation, tous les écrans sont redessinés à chaque image, même ceux où rien ne bouge (images vides, peu coûteuses).

### État du portable (mise à l'échelle, écran unique)

Fait, **vérifié en imbriqué** (essais scriptés, captures relues) et par tests unitaires :

- mise à l'échelle à 125, 150, 175 et 200 % : décorations, capsules, anneau, verre, curseur et texte nets, aux mêmes proportions qu'à 100 % ; kitty et le dock nets (échelle fractionnaire côté client) ; 100 % inchangé sur les trois écrans simulés ;
- échelle changée à chaud depuis le fichier (et la page « Écrans », qui ne montre que les écrans présents, un seul s'appelant « Écran ») ;
- écran unique : dock automatique, lanceur, centre de contrôle ; en jeu, tiroir par-dessus le jeu et fenêtre amenée par-dessus depuis le tiroir ;
- batterie simulée (`--mock`) : barre, centre de contrôle ; règles d'alerte et lecture d'`upower` par tests ; réglages du pavé tactile écrits et relus (page « Souris et pavé », visible hors de coquille ou avec un pavé).

Fait mais **jamais exécuté sur le portable** : le connecteur `eDP` et son mode à l'échelle (backend matériel), X11 en natif à 200 % (seulement à 100 % en imbriqué, puisque la fenêtre imbriquée a une seule échelle et que XWayland prend la plus grande au démarrage), les réglages libinput d'un vrai pavé, le rétroéclairage (`busctl` vers logind, signature vérifiée sur ce poste), les touches de luminosité, `upower` sur une vraie batterie, la veille par le capot (logind) et l'image redessinée à l'ouverture, le bouton « Mettre en veille ».

Limites connues :

- un écran à une échelle et un autre à une autre : X11 prend la plus grande (les applis X11 sont petites sur l'écran à 100 %) ;
- capot fermé avec un écran externe : rien n'est fait (branchement d'un nouvel écran, ticket 32) ;
- pas de gestes du pavé (balayage à trois doigts).

### État de la session autonome (phase 5, étapes 3, 4 et 7)

Fait le 29 novembre 2026 (tickets 03, 22, 23 et 35, détail et vérifications restantes dans chacun), **vérifié par tests et en imbriqué seulement** :

- **Session systemd** (`session.rs`) : avec `--export-environment`, le compositeur exporte l'environnement puis démarre `coquille-session.target` (`graphical-session.target`, démarrage automatique XDG) ; à la sortie, même sur panique, il l'arrête et retire ses variables de `systemd --user`. `coquille-clip-persist.service` si `wl-clip-persist` est installé ;
- **Écran rallumé** (`backend/hotplug.rs`) : surface DRM rendue au débranchement, réglage de mode refait au retour (trois essais) ; fenêtres et modèle intacts ;
- **Veille des écrans** (`idle.rs`) : `ext-idle-notify-v1`, `idle-inhibit` (vidéo, jeu ancré), extinction DPMS après `[idle] screen_off_secs` ; l'entrée qui réveille n'atteint pas les applis ; au réveil, les connecteurs sont relus ;
- **Verrouillage** (`lock.rs`) : `ext-session-lock-v1` avec un locker externe (`lock_command`, sinon hyprlock puis swaylock, **aucun n'est installé ici**) ; rien du bureau n'est dessiné ni ne reçoit d'entrée ; un locker mort laisse la session verrouillée, `Mod+L` en relance un. Ne jamais démonter les saisies (`unset_grab`) dans le gestionnaire `lock` : c'est différé (`insert_idle`) ;
- **Touches multimédia** : transmises au dock (`Event::Media`), qui pilote `pactl` et `playerctl` et affiche la pastille `coquille-osd` ; volume et luminosité se répètent quand on tient la touche (minuteur du compositeur, 400 puis 80 ms).

### État du mode spatial

Mode alternatif activé au démarrage par `mode = "spatial"` dans `config.toml` (ou `--spatial` passé au compositeur ; sélecteur dans « Paramètres » → *Écrans et dock*, avec mention « Au prochain démarrage » ; le mode classique reste le défaut et inchangé).

Fait, **vérifié en imbriqué** (essais scriptés, captures relues en clair/sombre, gauche/droite) et par tests unitaires :

- **Modèle et compositeur** : toutes les fenêtres normales s'ouvrent maximisées bord à bord (0 px d'écart, 0 bande de capsules) ; les dialogues (`parent` / transitoires) restent flottants et centrés ; mode jeu et règle 7 préservés ; téléportation entre écrans (`MoveToScreen`) et réduction (`Minimize`) via IPC ; glisser-déposer d'une fenêtre maximisée par sa barre de titre (SSD ou CSD) vers un autre écran non ancré avec zones de dépôt floutées et annulation par `Échap` ; barres de titre SSD avec Réduire + Fermer uniquement ; gestes de redimensionnement/séparations neutralisés hors dialogues flottants ; panneaux `coquille-home` (`Layer::Bottom`) et `coquille-controls` (`Layer::Overlay`) pris en charge.
- **Barre latérale permanente (56 px)** : bord à bord sur toute la hauteur à gauche ou à droite (en miroir), sans dépliage (infobulles au survol) ; bouton Accueil, heure + date courte, barre des tâches avec indicateurs spatiaux (barre active, point ici, anneau ailleurs, non-lus), clic milieu pour fermer, menu contextuel complet (sans « Oublier sa place »), zone de notification compacte SNI/XEmbed et pilule scindée en bas (cloche → Notifications seules, reste → Centre de contrôle + mixeur par appli).
- **Lanceur spatial permanent** : `coquille-home` en permanence sur tout écran sans fenêtre visible ; `coquille-drawer` en surimpression plein écran floutée (Dual Kawase) par-dessus une fenêtre maximisée via `Super` ou le bouton Accueil ; recherche centrée, 4 cartes en verre liquide (« Vie quotidienne » connectée en `GET` à l'API `https://home.vuidart.com/api/kama/public/tasks` avec token `[spatial] tasks_token` configuré dans Paramètres, « Tâches des projets », « Jeux » avec ludothèque Steam + temps de jeu `localconfig.vdf` + commentaires persistés dans `game_notes.json`, « Agenda · 7 jours ») et grille flottante d'applications.

Limites connues :

- changer entre `classic` et `spatial` prend effet au prochain démarrage de la session ;
- les cartes « Tâches des projets » et « Agenda · 7 jours » affichent des données simulées en attente de sources réelles (« Vie quotidienne » est en lecture seule tant que l'API ne propose que `GET`) ;
- jamais encore exécuté sur les trois écrans réels ni sur le portable.

### Backend matériel : ce qui est fait et ce qui ne l'est pas

- Un seul GPU : celui du démarrage (la NVIDIA). Écrans et rôles fixés **au démarrage** : un écran connu qui s'éteint et se rallume (DisplayPort) est retrouvé (`backend/hotplug.rs`, ticket 03), un nouvel écran est ignoré (ticket 32).
- Rôles des écrans : `[outputs]` du fichier de configuration, sinon le plus large au centre (un écran seul est le centre). Placés côte à côte selon leur taille logique (à leur échelle), alignés en haut. Le pointeur passe d'un écran à son voisin à la même proportion de la hauteur (`outputs::cross`) : le bas du centre (1440 px) mène au bas d'un écran latéral (1080 px), sans mur. Le chemin n'a jamais été essayé sur les vrais écrans : en imbriqué, ils ont tous la même hauteur.
- Tout est composé par le GPU, sauf l'écran d'un jeu (affichage direct et VRR, voir l'état de la phase 3). Pas de plan matériel pour le curseur, pas de plans overlay. Synchronisation explicite activée quand le pilote la propose.
- Je (Claude) ne peux pas tester ce backend moi-même : la session en cours possède les écrans. Seuls `--probe` et le mode imbriqué sont vérifiables sans l'utilisateur.

### Références à étudier avant de coder

- **anvil**, le compositeur d'exemple du dépôt Smithay : structure de base, backends winit et udev.
- **niri** (Rust, Smithay) : multi-écrans, direct scanout, VRR, XWayland, finitions.
- **cosmic-comp** (Rust, Smithay) : tiling et gestion de plusieurs écrans.

## Feuille de route

On avance **par phases**, en s'arrêtant à la fin de chacune pour que je teste.

- **Phase 0 — Socle** : workspace, crate `model` avec types et tests (dispositions, emplacements, placement, onglets, mémoire), CI locale (`fmt`, `clippy`, `test`).
- **Phase 1 — Compositeur imbriqué** : backend **winit** (fenêtre dans ma session actuelle), xdg-shell, une sortie simulée, dispositions `Full` / `Columns`, décorations serveur, focus et anneau d'accent. Test avec `foot` ou `alacritty`.
- **Phase 2 — Trois écrans réels** : backend **udev** (DRM/KMS, GBM, libinput, libseat), trois sorties dont le 21:9 central, glisser-déposer vers les emplacements, flottant par défaut, onglets, ⇄, mémoire par appli, `Free`.
- **Phase 3 — Jeu** : XWayland, détection du plein écran, écran ancré, direct scanout, VRR, pointer-constraints, relative-pointer, bords collants.
- **Phase 4 — Shell** : le **dock** (barre, tiroir, centre de contrôle, mixeur), son intégration à la session et l'écran « Paramètres ». Terminée ; ses restes sont des tickets (26 à 29), les notifications passent à la phase 5. Abandonnés : les barres latérales et le lanceur des maquettes d'origine, le saut de curseur au bouton latéral.
- **Phase 5 — Session autonome** : coquille sera le seul bureau installé. Reconstruire ce que Plasma ou GNOME fournissent encore : notifications, agent polkit, portails et démarrage automatique, veille et verrouillage, capture pour le partage d'écran, thème des applis, touches multimédia, écran de connexion, pont des icônes X11. Détail et ordre dans `docs/phase-5.md`.
- **Plus tard** : calque par-dessus le jeu (performances, son par appli, capture), vignettes vivantes.

