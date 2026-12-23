# Dock

Un seul programme (`coquille-dock`), plusieurs surfaces layer-shell, un seul
état : la **barre latérale** de chaque écran, le **lanceur**, les
**popovers** des notifications et du centre de contrôle (avec le **mixeur**
par application), les **notifications** et l'indicateur des touches du
matériel.

Ce que fait le dock aujourd'hui, ses options et ses limites sont dans
`crates/dock/README.md` ; les règles d'apparence communes (verre, liserés,
ombres, alphas) dans `specification.md`. **Le code fait foi** pour les
mesures (`ui/sidebar.rs`, `model/launcher.rs`).

## Barre latérale

- **Une sur chaque écran**, toujours, sur toute la hauteur, collée au bord
  gauche ou au bord droit (`[dock.screens]`) ; à droite, tout est en miroir.
  Elle garde son bord (zone exclusive) : les fenêtres et les lanceurs
  s'ouvrent à côté d'elle.
- **Largeur** : la taille des icônes plus 24 px (`[dock] icon_size`, 24 par
  défaut : 48 px ; 56 px à 32). Surface plus large que la barre pour les
  infobulles, qui ne prennent pas la souris.
- **Verre dépoli** : le flou pris à l'alpha de ses pixels (`palette.glass`),
  un seul liseré intérieur ; jamais repliée ni dépliée.
- **De haut en bas** :
  - le bouton du **lanceur** (en accent quand le lanceur se montre sur cet
    écran) ;
  - l'**heure** et la date courte (`VEN 27`) ;
  - un séparateur, puis la **barre des tâches** : les favoris dans l'ordre
    de la configuration, un séparateur, les autres applications ouvertes sur
    un des écrans, par nom. Marques : barre d'accent contre le bord pour la
    fenêtre qui a le focus (sur la barre de son écran), point plein pour
    une application ouverte ici, anneau creux pour une application ouverte seulement ailleurs,
    pastille rouge des non-lus ;
  - la **zone de notification** : icônes SNI et XEmbed, deux par ligne ;
  - une **pilule** en deux : la cloche (avec le nombre de non-lus) ouvre
    les Notifications ; le reste (réseau, son, Syncthing, Google Drive, batterie) ouvre
    le centre de contrôle.
- **Clic** sur une application : fermée, elle se lance sur cet écran ;
  ouverte ici, sa fenêtre s'affiche et prend le focus (la suivante quand
  elle l'a déjà, ou le lanceur par-dessus s'il n'y en a qu'une) ; ouverte ailleurs,
  sa fenêtre vient ici. **Clic milieu** : ferme sa dernière fenêtre.
  **Glisser** un favori le déplace dans la liste.
- **Menu** (clic droit, ~240 px, à côté de la barre) : « OUVRIR SUR »
  Gauche / Centre / Droite (une appli ouverte y vient, une appli fermée
  s'y lance), Nouvelle fenêtre, les actions de son fichier `.desktop` (cinq
  au plus), Épingler ou Retirer des favoris, Fermer la fenêtre (en rouge).
  Le même menu s'ouvre au clic droit sur une application de la grille du
  lanceur.

## Lanceur

- **Toujours là** sur un écran qu'aucune fenêtre ne couvre (`coquille-home`,
  calque du bas) : fermer ou réduire la dernière fenêtre d'un écran le
  montre. Ailleurs, `Super` ou le bouton de la barre l'ouvre **par-dessus la
  fenêtre**, sur du verre flouté (`coquille-launcher`, calque du dessus,
  clavier exclusif ; `Échap` ou un clic sur un autre écran le ferme). Il ne
  s'ouvre jamais sur l'écran d'un jeu, sauf si des jeux tiennent tous les écrans.
- **Recherche** au centre, en haut (insensible à la casse et aux accents :
  nom, nom générique, mots-clés, identifiant ; Entrée lance le premier).
- **Quatre cartes** de verre liquide, sur deux colonnes quand l'écran est
  assez large : « Vie quotidienne » (tâches de l'API `home.vuidart.com`),
  « Tâches des projets » (tickets Kama-Foundry sur `foundry.vuidart.com`) — leurs
  jetons sont réglés dans Paramètres → Services externes et stockés dans
  `coquille-keyring` sous Linux (ou `[spatial]` dans `config.toml` sous Windows) —,
  « Jeux » (ludothèque Steam,
  temps de jeu lu dans `localconfig.vdf`, notes éditables gardées dans
  `~/.local/state/coquille/game_notes.json`), « Agenda · 7 jours » (événements
  de l'API `home.vuidart.com`, même jeton Kama-Home que « Vie quotidienne »,
  partagés avec le calendrier du mois ouvert depuis l'horloge).
- **Grille des applications**, de A à Z, paginée (pas de défilement) : 4, 6
  ou 8 colonnes et 1 à 5 lignes selon la place ; boutons de pages,
  molette et `Page préc. / suiv.`.

## Popovers

À côté de la barre, sur tout l'écran derrière un voile (`coquille-controls`,
clavier exclusif) ; un clic à côté, sur un autre écran ou `Échap` les ferme.

- **Notifications** : une carte par notification encore ouverte, la plus
  récente en haut (icône, résumé, application et ancienneté, deux lignes du
  corps, actions, croix), « Tout effacer », défilement ; une cloche quand il
  n'y en a pas.
- **Centre de contrôle**, dans une carte : bascules deux par deux (Réseau,
  Bluetooth, Ne pas déranger, Éclairage nocturne, Syncthing, Google Drive ; activée = fond
  d'accent ; erreur Google Drive = teinte rouge ; clic Google Drive : monte le point de montage fstab ou l'ouvre dans Fichiers ; le thème se choisit dans « Paramètres »), curseurs Volume (une
  flèche ouvre le mixeur) et Luminosité l'un sous l'autre, puis
  l'utilisateur (avatar, nom, batterie) sur sa ligne, et dessous Capture,
  Paramètres, Verrouiller, Se déconnecter, Veille, Redémarrer, Éteindre (en
  rouge), chacun confirmé d'un second clic.

## Mixeur

À côté du centre de contrôle, du côté opposé à la barre : sortie audio
(seul endroit où la choisir), volume général, une ligne par appli (icône,
nom, état, curseur, niveau en direct en vert, bouton « couper » rouge quand
le son est coupé), note sur la mémorisation des volumes. Chaque appli
retrouve son volume à sa prochaine ouverture.

## Notifications

Des capsules de verre liquide (`set_glass`) dans le coin bas de l'écran,
à côté de la barre latérale, trois au plus, la plus récente dans le coin.
Elles vont sur la barre du premier écran libre (gauche, puis centre, puis
droite) ; aucune pendant un jeu ancré, ni quand un lanceur ou un popover
est ouvert. Leur épaisseur et leur arrondi suivent la taille des icônes.
