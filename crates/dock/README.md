# coquille-dock

Le shell de chaque écran : la **barre latérale**, le **lanceur**, les
notifications, le centre de contrôle et son mixeur par application. Un seul
programme, plusieurs surfaces layer-shell, un seul état. Ce qu'il doit faire
est dans `docs/conception/dock.md` ; ici, comment le lancer et comment il est
fait.

- **Barre latérale** : une sur chaque écran, sur toute la hauteur, contre le
  bord gauche ou le bord droit (en miroir). En haut, le bouton du lanceur,
  l'heure et la date courte (`VEN 27`) ; puis la barre des tâches (barre
  d'accent pour la fenêtre qui a le focus, sur son écran ; point plein pour une
  appli ouverte ici, anneau creux pour une appli ouverte ailleurs, pastille
  des non-lus) ; en bas, la zone de notification (icônes SNI et XEmbed, deux
  par ligne) au-dessus d'une pilule en deux : la **cloche** ouvre les
  notifications, le **reste** (réseau, son, Syncthing, Google Drive, batterie) le centre
  de contrôle et son mixeur (`coquille-controls`).
- **Lanceur** : sur chaque écran sans fenêtre affichée, en permanence
  (`coquille-home`, calque `Bottom`) ; sur un écran qui en montre une,
  `Super` ou le bouton de la barre l'ouvre par-dessus, sur du verre flouté
  (`coquille-launcher`, calque `Overlay`). La recherche est centrée en haut
  et la grille paginée des applications occupe le reste de la surface.
- **Calendrier** : le mois et ses événements Kama-Home s’ouvrent depuis
  l’horloge. Les événements sont chargés à l’ouverture, puis actualisés
  pendant l’affichage lorsqu’aucun écran n’est ancré par un jeu.

Il tourne **dans coquille** : il lui faut le protocole layer-shell et, pour
montrer les vraies fenêtres, le socket du compositeur (`COQUILLE_SOCKET`,
transmis aux programmes que coquille lance).

## Lancer

Tout simulé, dans coquille imbriqué (rien n'est lu ni modifié sur le système,
hors le catalogue des applications et les métadonnées des jeux Steam) :

```bash
cargo build -p coquille -p coquille-dock
```

```bash
target/debug/coquille --role left --spawn "$PWD/target/debug/coquille-dock --mock"
```

Avec les vraies fenêtres et les vrais services (son, réseau, Bluetooth,
luminosité), toujours en imbriqué :

```bash
target/debug/coquille --three-screens --spawn kitty --spawn "$PWD/target/debug/coquille-dock"
```

## Dans la session

`scripts/install.sh` installe `coquille-dock` à côté de `coquille`, et
`coquille-session` le lance avec le compositeur par `coquille-dock-watch`,
qui le relance s'il tombe (cinq chutes d'affilée et il renonce).

- Journal : `~/.local/state/coquille/dock.log`, celui de la session d'avant
  dans `dock.previous.log`.
- `COQUILLE_DOCK_ARGS` passe des options au dock ; `COQUILLE_NO_DOCK=1`
  démarre la session sans lui.
- Le dock dessine avec le GPU. S'il ne s'affiche pas, `ICED_BACKEND=tiny-skia`
  le fait dessiner sans.

## Options

| Option | Effet |
|---|---|
| `--mock` | Simule tout : fenêtres, son, réseau, Bluetooth, luminosité, batterie, session. Désactive aussi l'accès au trousseau et les requêtes HTTPS du calendrier. |
| `--backends a,b,…` | Les services réels à utiliser, les autres étant simulés : `compositor`, `audio`, `network`, `bluetooth`, `brightness`, `session`, `tray`, `notifications`, `battery`, `syncthing`, `gdrive`. Sans l'option : tous. |
| `--output NOM` | L'écran où s'afficher. Par défaut, celui que le compositeur désigne comme écran gauche. |
| `--config FICHIER` | Fichier de configuration (défaut : `~/.config/coquille/config.toml`). |
| `--state-dir DOSSIER` | Où garder les volumes par application (défaut : `~/.local/state/coquille`, et un dossier temporaire avec `--mock`). |
| `--launcher` | Ouvre le lanceur dès le démarrage (pour une capture). |
| `--mixer` | Ouvre le centre de contrôle et son mixeur dès le démarrage (pour une capture). |

`RUST_LOG=coquille_dock=debug` détaille ce que fait le dock.

**Session.** Se déconnecter, Mettre en veille, Redémarrer et Éteindre
demandent toujours une confirmation. La déconnexion demande au compositeur
de quitter. Sous Linux, le compositeur attend la confirmation du verrouillage
avant de demander la veille à logind. Le redémarrage et l'extinction passent
par `systemctl reboot` et `systemctl poweroff`. La raison d'un refus s'affiche
sous le nom de l'utilisateur. `--mock` ou une liste `--backends` sans `session`
simule ces actions. **En imbriqué avec le service `session` actif, Redémarrer
redémarre vraiment la machine.**

## Configuration

Dans `~/.config/coquille/config.toml`, partagé avec le compositeur (modèle :
`config/config.toml`) :

```toml
theme = "dark"
accent = "#7aa7ff"

[dock]
favorites = ["firefox", "discord", "kitty", "code", "obsidian"]
icon_size = 24         # de 16 à 64 ; la barre fait 24 px de plus

[dock.screens]
left = "left"          # "left" ou "right" : le bord de la barre de cet écran
center = "left"
right = "right"
```

La clé Kama-Home (`tasks_token`) pour le calendrier et les tâches de Vie quotidienne,
et la clé Kama-Foundry (`foundry_token`) pour les tickets se règlent dans **Paramètres →
Services externes** : sous Linux elles sont enregistrées dans `coquille-keyring`
(toute ancienne valeur encore présente dans `[spatial]` de `config.toml` est
migrée automatiquement puis retirée du fichier) ; sous Windows elles restent dans
la section `[spatial]` de `config.toml`.

Chaque écran a sa barre, à gauche sauf si le fichier dit `right` ; une valeur
inconnue compte pour `left`. La règle est dans `coquille-config`
(`docks_for`), partagée avec l'écran « Paramètres ». Toutes les barres
montrent les mêmes applis. Avec un seul écran, le menu n'offre pas « Ouvrir
sur ». La touche `Super` ouvre le lanceur sur l'écran du pointeur.

**En jeu sur un seul écran**, aucun écran n'est libre : `Super` ouvre le
lanceur par-dessus le jeu (le compositeur y montre alors les panneaux de cet
écran). Une appli déjà ouverte qu'on y lance vient par-dessus le jeu au lieu
de démarrer une seconde fois ; un clic dans le jeu le remet devant.

Un nom est celui d'un fichier `.desktop` (sans l'extension), sa dernière
partie (`nautilus` pour `org.gnome.Nautilus`), le programme qu'il lance, ou
ce que les fenêtres annoncent (`app_id`, `WM_CLASS`).

L'écran « Paramètres » écrit dans le même fichier (`theme`, `accent`,
`[dock.screens]`, ainsi que `[spatial]` sous Windows ; sous Linux les jetons
passent par `coquille-keyring`) ; le dock relit la configuration et recharge les
jetons quand le compositeur l'en prévient.

Le dock **réécrit ce fichier** quand on change les favoris à la souris
(épingler, retirer, réordonner) : seule la ligne concernée change, les
commentaires restent. Un fichier qui n'est pas du TOML valide n'est jamais
réécrit.

## Ce que fait la souris

- **Barre des tâches** : les favoris, puis toutes les autres applis
  ouvertes, quel que soit leur écran. Clic gauche : fermée, l'appli se lance
  sur cet écran ; ouverte ici, sa dernière fenêtre s'affiche (un nouveau
  clic passe à la suivante, ou ouvre le lanceur par-dessus s'il n'y en a
  qu'une ; une fenêtre réduite revient) ; ouverte seulement ailleurs, sa
  fenêtre vient sur cet écran. Clic milieu : ferme sa dernière fenêtre.
  Clic droit : le menu (« Ouvrir sur » un autre écran, nouvelle fenêtre, les
  actions du fichier `.desktop` de l'appli, cinq au plus — « Nouvelle
  fenêtre de navigation privée » —, épingler ou retirer, fermer). Glisser un
  favori le déplace.
- **Lanceur** : la saisie filtre aussitôt, sur le nom des applis puis sur ce
  qu'elles sont et leurs mots-clés (`GenericName` et `Keywords` de leur
  fichier `.desktop`, dans la langue de la session : « navigateur » trouve
  Firefox, « terminal » kitty), `Entrée` ouvre la première, `Échap` ferme
  le lanceur posé par-dessus une fenêtre. La grille se tourne par ses
  boutons de pages, la molette, `Page préc.` et `Page suiv.`. Ce qui lance
  ou montre une appli ferme le lanceur ; les menus s'ouvrent par-dessus lui.
- **Centre de contrôle** : bascules, volume et luminosité (molette sur un
  curseur pour le régler ; les touches de luminosité d'un portable la font
  aussi varier de 5 %, même en jeu) ; sur un portable, la batterie sous le
  nom de l'utilisateur ; la flèche au bout du volume ouvre le mixeur, à côté
  du centre de contrôle, seul endroit où choisir la sortie audio. Le bouton
  aux curseurs, à côté de la déconnexion, ouvre l'écran « Paramètres »
  (`coquille-settings`, voir `crates/settings/README.md`) : c'est là que se
  règle le côté de la barre sur chaque écran, que les barres suivent
  aussitôt.

## Comment c'est fait

- `model/` : toutes les règles (barre des tâches, lanceur, mixeur,
  notifications), sans interface, testées. La crate `coquille-apps` lit les
  fichiers `.desktop` et trouve les icônes, dans le thème Reversal qui va
  avec le thème et l'accent (le compositeur s'en sert aussi, pour ses barres
  de titre). `coquille-apps::steam` lit les noms et couvertures des jeux pour
  les fenêtres et favoris Steam. `config.rs` lit et réécrit la
  configuration. Applis et jeux sont relus quand on en installe ou en retire
  (`backend/installed.rs` : une empreinte des dossiers toutes les 3 s, la
  relecture une fois qu'elle ne bouge plus) ; le compositeur relit les siens
  quand s'ouvre la fenêtre d'une appli qu'il ne connaît pas.
- `ui/` : les vues, avec [iced](https://iced.rs) et `iced_layershell`
  (`sidebar.rs`, `launcher.rs`, `popover.rs`, `calendar.rs` et `controls.rs`,
  `toasts.rs`).
- `backend/` : le lien avec le compositeur (crate `coquille-ipc`) et les
  services. Le son passe par `pactl` et `parec` (l'interface PulseAudio de
  PipeWire), le réseau par `nmcli`, le Bluetooth par `bluetoothctl`, la
  luminosité par le rétroéclairage d'un portable (`backend/backlight.rs` :
  lu dans `/sys/class/backlight`, réglé par logind avec `busctl`, relu toutes
  les deux secondes) sinon par `ddcutil`, la batterie par `upower`
  (`backend/battery.rs` : relue à chaque ligne de `upower --monitor` et
  chaque minute). Un outil absent laisse sa commande grisée.
- `coquille-services` contient les clients HTTP et modèles de données des
  événements, des tâches de Vie quotidienne et des tickets Kama-Foundry.
  Le dock appelle uniquement le client d’événements pour le calendrier.
- **Batterie** (portable seulement) : dans la pilule de la barre et dans le
  centre de contrôle, avec le temps restant. À 10 % puis 5 % sur batterie,
  une notification du dock lui-même prévient ; la dernière passe « Ne pas
  déranger » (pas un écran ancré : pendant un jeu, elle attend dans
  l'historique).
- Couleurs, symboles, lien au compositeur et police (Adwaita Sans ou
  Segoe UI, polices du système, `font` dans `config.toml`) viennent de la crate `coquille-ui`, partagée
  avec l'écran « Paramètres ».
- Les panneaux retiennent les clics avec leur propre `opaque`
  (`ui/opaque.rs`) : celui d'iced demande le curseur `Idle`, dont
  `iced_layershell` 0.19.1 fait le curseur d'attente.
- **Animations** : c'est le compositeur qui fait glisser ou apparaître en
  fondu les panneaux du dock (`Arrival`), sauf les lanceurs, qui
  s'affichent tels quels (`Arrival::Own`) ; `[animations] enabled = false`
  les coupe.

## Notifications

Le dock sert `org.freedesktop.Notifications` sur le bus de session
(`backend/notify.rs`) ; les règles sont dans `model/notify.rs`, testées.

- **Bulles** : des capsules de verre liquide (`ui/toasts.rs`), dans une
  surface layer-shell à part (`coquille-toasts`, calque `Overlay`), dont
  l'épaisseur et l'arrondi suivent la taille des icônes. Elles se posent
  dans le coin bas de l'écran de la première barre libre (gauche, puis
  centre, puis droite), à côté de la barre (coin gauche, ou droit pour une
  barre à droite). Elles s'empilent vers le haut, la plus récente dans le
  coin ; trois au plus. Icône (image de la notification, sinon son icône,
  sinon celle de l'appli), résumé, une ligne du corps sans balises, deux
  boutons d'action au plus, croix. Seules les capsules prennent le pointeur,
  pas l'ombre autour.

- **Délai** : celui de l'appli, 5 s par défaut ; `0` ou l'urgence critique
  la gardent jusqu'à ce qu'on s'en occupe. Une bulle qui expire disparaît
  mais **la notification reste ouverte**, dans l'historique (le serveur
  annonce `persistence`) ; seule une notification `transient` est fermée
  avec elle.
- **Historique** : la cloche de la pilule ouvre les notifications encore
  ouvertes, à côté de la barre : une carte
  par notification, la plus récente en haut (icône, résumé, appli et
  ancienneté, deux lignes du corps, deux actions au plus, croix), le reste
  en défilement ; une cloche et « Aucune notification » quand il n'y en a
  pas. Un clic sur une
  carte ou sur une bulle déclenche son action `default` s'il y en a une et
  amène la fenêtre de l'appli (trouvée par `desktop-entry`, sinon par le nom
  de l'appli), puis la ferme. La croix la ferme, « Tout effacer » les ferme
  toutes. Une appli qui ferme sa notification la retire aussi. Rien n'est
  gardé d'une session à l'autre.
- **Ne pas déranger** : la bascule du centre de contrôle retire les bulles,
  et un écran ancré par un jeu fait de même ; les notifications arrivent
  quand même dans l'historique. Les bulles se retirent aussi tant qu'un
  lanceur ou un popover est ouvert.
- **Nom de bus** : dans une session coquille (`XDG_CURRENT_DESKTOP`), le
  dock prend le nom, quitte à passer devant un serveur resté là s'il le
  permet, ou à attendre son tour. Imbriqué dans un autre bureau, il ne prend
  qu'un nom libre : les notifications de l'hôte ne sont jamais détournées.
  Pour essayer en imbriqué, lancer coquille sous `dbus-run-session` avec
  `--backends compositor,notifications` pour le dock, puis `notify-send`
  (ou `gdbus call`, qui n'attend pas les actions).

## Limites

- **Avec `--mock`**, une seule barre s'affiche (celle du premier écran
  configuré) : les écrans simulés n'existent pas pour de vrai.

- **Luminosité** : sur un PC fixe, il faut `ddcutil` et l'accès aux bus
  `i2c` des écrans ; sans eux le curseur est remplacé par « indisponible ».
  Sur un portable, seul l'écran intégré est réglé (pas un écran externe).
- **Éclairage nocturne** retient sa position mais n'a pas d'effet : il n'y a
  pas encore d'éclairage nocturne.
- **Notifications** : ni son, ni réponse dans la bulle, ni jeton
  d'activation (`ActivationToken`) : le dock amène lui-même la fenêtre de
  l'appli, ce qui suffit tant qu'elle en a une ouverte. Une bulle ne montre
  qu'une ligne du corps. Avec
  `--mock`, pas de notifications.
- **Icônes X11 de la zone de notification** (Wine, Proton : Ubisoft
  Connect…) : le dock est la zone de notification XEmbed du serveur X
  (`backend/xembed.rs`). Elles n'ont pas d'info-bulle (Wine n'en dit rien
  à X11). Les clics sont rejoués directement sur la fenêtre de l'icône :
  une icône GTK sous X11, qui ne croit que les clics venus du serveur, ne
  réagit pas. Si le dock tombe, Wine replie ses icônes dans sa petite
  fenêtre, puis les redonne au dock relancé mais laisse cette fenêtre
  affichée, vide (défaut de Wine) : la fermer suffit.
- **Messages non lus** : seule la simulation en montre.
- **Jeux** : le dock reconnaît les fenêtres Steam par leur classe
  (`steam_app_…`) et conserve leurs noms et couvertures dans la barre. Les
  raccourcis de jeux créés par Steam sont exclus de la grille du lanceur.
- **Niveaux du mixeur** : un petit `parec` par application tant que le mixeur
  est ouvert ; rien ne tourne quand il est fermé.
- Le son d'un jeu lancé par Proton porte le nom de son exécutable, pas
  toujours celui du jeu.
- Glisser une icône du lanceur vers un écran n'est pas réalisé (le menu
  « Ouvrir sur » de la barre le remplace).
- Les textes sont plus grands que sur les maquettes, où ils feraient 8 à
  10 px à l'échelle réelle : les noms longs sont coupés dans la grille.
