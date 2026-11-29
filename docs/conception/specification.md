# Spécification : modèle « Centre + compagnons » et apparence

Fait référence pour le comportement attendu ; à tenir à jour quand une décision change. Le matériel visé est dans [`materiel.md`](materiel.md).

## Mes usages (ils guident toutes les décisions)

Je mélange les activités sans prévenir. Exemples réels :

| Situation | Gauche (16:9) | Centre (21:9) | Droite (16:9) |
|---|---|---|---|
| Raid MMO | Discord | Jeu plein écran | Guide web + notes, côte à côte |
| Jeu tranquille | Vidéo (YouTube, TV) | Jeu plein écran | Pages web ou Discord (en onglets) |
| Dev web avec IA | Claude Code (terminal) | Produit web (navigateur) | Éditeur de code |
| Mix | Agent IA + produit web, côte à côte | Jeu plein écran | Discord |

Et parfois des choses inhabituelles (un logiciel de retouche une seule fois, une appli à plusieurs fenêtres…). Le système ne doit jamais m'enfermer.

## Le modèle « Centre + compagnons »

**Le centre, c'est ce que je fais. Les côtés, ce qui m'accompagne.**

### Dispositions par écran

Chaque écran a une disposition parmi quatre, choisie dans « Paramètres » (page Écrans), écrite dans `config.toml` (section `[layout]`) et appliquée à chaud. Une disposition donne le **nombre maximal de colonnes** :

- `full` (« Plein écran ») : une colonne ; les fenêtres rangées sont les onglets d'une même pile.
- `two-columns` (« 2 colonnes ») : jusqu'à deux colonnes, 50/50 par défaut. **Par défaut sur les écrans latéraux.**
- `three-columns` (« 3 colonnes ») : jusqu'à trois colonnes, un tiers chacune par défaut.
- `main-side` (« Maître / esclave ») : une colonne maître à gauche (2/3) et une esclave (1/3).

Le centre est en `full` par défaut. **Les colonnes sont adaptatives** : seules existent celles qui ont des fenêtres (réduites comprises). Une fenêtre rangée seule prend tout l'écran, deux se le partagent, et ainsi de suite jusqu'au maximum ; au-delà, elles s'empilent en onglets. Une colonne qui se vide disparaît, les autres s'élargissent. En `Super + glisser`, un écran qui a encore de la place montre ses colonnes telles qu'elles seraient avec **une de plus, à droite** (libre) ; les colonnes existantes reçoivent la fenêtre en onglet. Changer de disposition ne déplace rien, sauf quand l'écran perd des colonnes : celles en trop rejoignent la dernière, en onglets.

Toutes les séparations se règlent (`Super + glisser` sur la séparation ; chaque colonne garde au moins 20 %). Les largeurs sont gardées **par écran, par disposition et par nombre de colonnes affichées**, d'une session à l'autre (`~/.local/state/coquille/proportions.json`).

« Haut / bas », « Écran libre » et « Deux tiers + un tiers », comme les raccourcis `Super+1` à `5`, ont été retirés : les fenêtres flottantes restent possibles sur tous les écrans.

**Fenêtres maximisées** : chaque écran a aussi une pile « maximisée », posée par-dessus ses colonnes (une colonne pleine, offerte aux écrans partagés sans défaire leur partage). Une fenêtre qui se maximise (double-clic sur sa barre, son bouton « agrandir », celui de sa capsule ou de la barre du shell, demande xdg-shell ou `_NET_WM_STATE` X11) quitte son emplacement et couvre l'écran ; ses capsules forment un groupe en haut au centre, ceux des emplacements restent à leur place, atténués. Cliquer une capsule d'emplacement ramène l'écran partagé (la fenêtre maximisée reste dans son groupe, atténuée) ; cliquer la sienne recouvre l'écran. Réduire la fenêtre maximisée montre la suivante de son groupe, ou l'écran partagé s'il n'y en a plus. Restaurée, elle retourne où elle était (sa colonne, rouverte à sa place si elle s'était fermée et qu'il reste de la place, sinon en onglet ; ou flottante à son rectangle d'avant). Les flottantes restent au-dessus. **Une fenêtre dans la seule colonne de son écran** (quelle que soit la disposition, onglets compris, tant qu'aucune fenêtre n'y est maximisée) a déjà tout l'écran : elle **compte comme maximisée**. Son groupe de capsules est en haut au centre, avec « restaurer », et l'appli se sait maximisée (état xdg-shell ou `_NET_WM_STATE`). Restaurée, elle quitte sa colonne et flotte, à la taille d'une fenêtre qui s'ouvre (imposée : laissée libre, l'appli garderait celle de l'écran), et l'habitude de l'appli s'efface. Dès qu'une deuxième colonne s'ouvre, elle redevient rangée.

### Règles de placement

1. **Une appli jamais rangée s'ouvre en flottant**, sur l'écran où se trouve le curseur, sans déplacer les autres fenêtres, et y reste tant que je ne la range pas (`Super + glisser`). La petite barre qui proposait de la ranger (« barre de rangement ») a été retirée, jugée peu utile à l'usage. Une fenêtre qui s'ouvre là où une autre flotte déjà (centre à moins de 16 px) est décalée de 32 px vers le bas et la droite, pour ne jamais la cacher. **Un dialogue** (fenêtre xdg-shell qui a un parent, fenêtre X11 transitoire) ne suit pas l'habitude de son appli : il flotte, centré sur sa fenêtre.
2. **Glisser une fenêtre par sa barre de titre la déplace** : elle flotte et suit le curseur (une fenêtre rangée ou maximisée quitte son emplacement, mais seulement au-delà de 32 px : un clic qui glisse ne la décroche pas). `Échap` pendant le glisser la remet où elle était, avec l'habitude de son appli ; `Super` pendant le glisser l'arrête et affiche les emplacements. **`Super + glisser`**, n'importe où sur la fenêtre, affiche les emplacements possibles sur les trois écrans ; relâcher la place.
3. **Un écran n'est jamais plein** : déposer sur un emplacement occupé empile la fenêtre **en onglet** avec celle qui s'y trouve.
4. **Mémoire par application** : une appli que j'ai rangée moi-même rouvre au même écran / emplacement (clé : `app_id` Wayland ou `WM_CLASS` X11) : dans une colonne rouverte à sa place s'il reste de la place (à côté d'une autre fenêtre de la même appli si elle occupe déjà cette colonne), sinon en onglet dans sa colonne (ou la plus proche). **Les fenêtres laissées flottantes ne créent aucune habitude.** Maximiser est un rangement : l'appli rouvre maximisée sur cet écran, et restaurée elle retourne dans l'emplacement qu'elle avait (ou flotte, et l'habitude s'efface). Ce qu'une appli redemande d'elle-même en s'ouvrant (avant de dessiner ou dans la seconde qui suit : kitty, les applis GTK se souviennent d'avoir été fermées maximisées) est ignoré : c'est la mémoire du shell qui décide.
5. *Supprimée* : l'échange avec le centre (bouton ⇄, `Mod+C`), jugé inutile à l'usage. « Au centre », qui en restait dans la barre de rangement, est parti avec elle.
6. **Instantanés optionnels** : mémoriser la disposition actuelle des trois écrans, la restaurer. Rien n'oblige à préparer quoi que ce soit. *Concept conservé, pas encore réalisé : sa forme reste à définir.*
7. Si je lance une appli alors qu'un jeu est ancré au centre, elle s'ouvre en flottant sur **l'écran latéral utilisé en dernier**, jamais devant le jeu.

### Mode jeu (« écran ancré »)

Quand une fenêtre passe en plein écran (xdg-shell **ou** XWayland) sur un écran, cet écran est **ancré** :

- aucun geste du shell ne s'y applique, aucune décoration, aucun emplacement de dépôt ;
- **affichage direct** (direct scanout sur un plan DRM) quand c'est possible ;
- **VRR** activé si l'écran le supporte ;
- support des protocoles **pointer-constraints** et **relative-pointer** (indispensables aux jeux) ;
- **bords collants** : pour sortir de l'écran du jeu, il faut pousser le curseur contre le bord pendant un court délai (configurable, ~300 ms) ;
- **ne pas déranger** automatique pendant le jeu : aucune bulle de notification tant qu'un écran est ancré ; les notifications attendent dans la section Notifications du lanceur.

L'idée première, rediriger les bulles vers un écran latéral pendant le jeu, a cédé la place au « ne pas déranger » automatique.

Sortie : `Super` libère le pointeur (et ouvre le tiroir du dock) ; `Super + Échap` remet le jeu en fenêtre.

Précisions décidées en phase 3 (à revoir si elles gênent) :

- **Quel écran ?** Celui que l'appli nomme (xdg-shell), sinon celui où se trouve sa fenêtre. Une fenêtre X11 qui démarre en plein écran en couvrant exactement un écran va sur celui-là ; le centre est annoncé à X11 comme écran principal (RandR), ce qui y envoie les jeux Wine/Proton. Un jeu lancé avec le pointeur sur un écran latéral et qui ne dit rien s'ouvre donc là : le ranger une fois au centre suffit, la mémoire par appli fait le reste.
- **`Super` seul** (appuyé puis relâché sans autre touche ni clic) ouvre ou ferme le tiroir du dock, et libère au passage le pointeur du jeu qui le retient, jusqu'au prochain clic dans le jeu. Tant qu'il est libéré, les bords ne collent plus.
- **Aucun panneau sur un écran ancré** : si un jeu prend l'écran gauche, le dock et le tiroir disparaissent, et reviennent quand l'écran est libéré. **Sauf quand des jeux tiennent tous les écrans** (le portable) : `Super` ouvre alors le tiroir par-dessus le jeu, avec les panneaux de cet écran, faute d'ailleurs. Une fenêtre ouverte pendant le jeu reste cachée derrière lui ; lancée depuis le tiroir alors qu'elle est ouverte (ou activée depuis le dock), elle vient **par-dessus le jeu**, qui reste en plein écran ; un clic dans le jeu le remet devant (modèle : `Desk::bring`). Une **demande de mot de passe polkit** pendant un jeu s'ouvre sur l'écran latéral utilisé en dernier (règle 7, `Desk::opening_screen`), avec le clavier : elle se remplit sans quitter le jeu. Elle ne vient par-dessus le jeu que si des jeux tiennent tous les écrans, comme le tiroir.
- **Bords collants seulement quand le jeu a le focus** : traverser l'écran d'un jeu laissé de côté (focus sur Discord) ne retient pas le curseur. Entrer sur l'écran du jeu n'est jamais retenu. Un glisser du shell n'est jamais retenu.
- **Une fenêtre qui s'ouvre pendant que le jeu a le focus ne lui prend pas le clavier** : elle apparaît sur l'écran latéral (règle 7), sans le focus ; un clic dessus le lui donne.
- `Super + Échap` vise le jeu qui a le focus, sinon celui de l'écran du pointeur, sinon le seul jeu ancré.

### Règle d'or de la souris

**Sans la touche Super, la souris ne fait jamais rien d'autre que ce que fait l'application.** Dans un jeu ancré, tous les boutons appartiennent au jeu.

- `Super + glisser` : ranger une fenêtre (même hors barre de titre) : les emplacements s'affichent, relâcher la place.
- `Super + glisser sur une séparation` : ajuster la largeur des deux colonnes qu'elle sépare.
- **Secouer la souris** : halo autour du curseur pour le retrouver (pas encore réalisé, ticket 27).

## Apparence (référence : maquettes)

Les maquettes sont dans `docs/maquettes/` (les ouvrir avant de toucher au rendu) ; son `README.md` dit ce que chacune montre encore de juste. Celles d'origine (`docs/maquettes/origine/`) font référence pour les fenêtres et le rangement ; **plus pour les barres latérales, le lanceur, les onglets ni les boutons de la barre de titre**.

- Style proche de Windows 11 / Fluent : coins arrondis, surfaces translucides en **verre liquide** flouté, sobre.
- Thèmes **clair** et **sombre** (anthracite translucide).
- Fenêtres : rayon **12 px**, espacement **8 px** entre emplacements et avec les bords.
- **Règle cardinale de la refonte** : aucune disposition, métrique, taille ou espacement ne change. Seules les matières (surfaces translucides, flou, liserés rim et ombres douces) changent.
- **Décorations côté serveur** (dessinées par le compositeur, via `xdg-decoration`) :
  - barre de titre **38 px** : verre (`palette.glass`) avec liseré clair (`palette.rim`), floutée par le compositeur, icône et nom de l'appli (ceux de son fichier `.desktop` ; à défaut un carré de couleur et un nom tiré de son identifiant), sous-titre atténué ;
  - boutons à droite, pour une fenêtre flottante seulement : réduire, agrandir, fermer (une fenêtre rangée ou maximisée les a sur sa capsule) ;
  - un double-clic sur la barre maximise la fenêtre, un autre la restaure.
- **Pas de double barre** : une fenêtre qui dessine déjà sa barre de titre (applis GTK comme Nautilus, qui ne demandent pas `xdg-decoration` ; applis Electron comme Discord ou Claude Desktop, qui demandent par `xdg-decoration` à se décorer elles-mêmes, et sont alors prises au mot ; applis X11 qui refusent la décoration par leurs indications Motif, comme Steam) ne reçoit jamais celle du shell, même dans un emplacement partagé. Glisser sa propre barre vaut glisser celle du shell (la fenêtre flotte et suit le curseur).
- **Capsules** : les onglets ne sont plus dans les barres de titre. Chaque emplacement occupé porte au-dessus de lui (bande de **32 px**, puis 8 px) un groupe de capsules centré, une par fenêtre de sa pile, même s'il n'y en a qu'une : icône et nom de l'appli. La capsule de la fenêtre affichée est pleine (`palette.glass_strong` avec liseré `palette.rim`) et montre réduire, agrandir (« restaurer », deux carrés, dans le groupe des fenêtres maximisées) et fermer ; les autres les montrent au survol, à une place réservée (survoler ne déplace rien). Fenêtre réduite : capsule grisée, qui reste même si tout l'emplacement est réduit. Capsule de la fenêtre active : anneau d'accent. Quand la place manque, les plus larges rétrécissent d'abord, jusqu'à l'icône seule. Les fenêtres maximisées ont leur groupe en haut au centre de l'écran (dans la moitié centrale de la bande) ; un groupe d'emplacement qui le toucherait s'écarte du côté de son milieu (à gauche s'ils partagent le même). Ni capsule pour une fenêtre flottante, ni sur un écran ancré. Spécification : `docs/conception/capsules.md`.
- Fenêtre active : **anneau d'accent de 2 px**, d'une couleur unie. Accent par défaut : pervenche `#5b63e6` (clair), `#8f97ff` (sombre), réglable (`accent`, page Apparence de « Paramètres »).
- **Ombres douces** : seules les fenêtres flottantes et le sélecteur de fenêtres (Alt+Tab) projettent une ombre douce teintée (`palette.shadow`), dessinée par le shader `shadow` (`render/shadow.rs`). Une fenêtre rangée n'en a pas : à 8 px, elle salirait sa voisine et les capsules. L'ombre est évidée sous la fenêtre qui la projette, pour qu'une barre de titre translucide montre ce qui est derrière, pas l'ombre.
- **Flou d'arrière-plan** : le compositeur calcule un vrai flou d'arrière-plan (« framebuffer effects » de Smithay, Dual Kawase : passes de réduction puis d'agrandissement, shaders `blur_down` et `blur_up`, puis `glass` qui applique le masque) derrière ses décorations et derrière les programmes du shell (panneaux `coquille-*`, fenêtre `coquille-settings`). Le verre d'une barre de titre est sous la fenêtre : il floute ce qui est derrière elle, jamais son contenu. Coupé en mode jeu (écran ancré).
- **Règle des alphas** : derrière nos programmes, le flou prend la forme de leurs pixels assez opaques (couverture `smoothstep(0.2, 0.4, alpha)`). Les surfaces de verre ont donc un alpha > 0.45, le voile/scrim et les ombres restent sous 0.18 (vérifié par un test de `crates/theme`). Le fond de fenêtre (`surface`), visible là où une appli n'a pas encore dessiné, reste opaque.
- **Verre liquide** (barres du dock et notifications, à la manière d'Apple) : le dock dit au compositeur où sont ses vitres (commande `set_glass` : des rectangles arrondis, par panneau et par écran, renvoyés quand ils changent). Le compositeur y dessine, au lieu du verre pris à l'alpha, un verre qui **réfracte** : bord bombé en squircle convexe, réfraction de Snell (indice 1,5) qui grossit ce qui est derrière près du bord, légère dispersion des couleurs, saturation 1,45, liseré spéculaire éclairé du haut à gauche (`liquid_glass` dans `glass.frag`, réglages dans `liquid_uniform`). Le dock ne pose dessus qu'un voile très léger (`glass_clear`). Ses icônes ont un gabarit commun (`icons::tile`), dans les deux sens de barre : toutes sont dessinées comme celles de Reversal (leur carré arrondi couvre la tuile), quel que soit leur thème, avec une ombre discrète.
- **Piège : l'alpha à 2 bits.** Sous Mesa, iced prenait pour ses surfaces `Rgb10a2Unorm`, dont l'alpha n'a que quatre niveaux : un voile ou une ombre translucide y perd son alpha mais garde ses couleurs (prémultipliées), et le compositeur les **ajoute** à ce qui est derrière. C'est ce qui rendait le dock blanc et son ombre en halo tramé. `vendor/iced_wgpu` choisit un format à 8 bits d'alpha.
- **Animations** (à la manière de macOS et de GNOME, `animation.rs` pour les courbes, `animate.rs` pour ce qui s'anime) : une fenêtre qui s'ouvre grandit de 90 % à 100 % en devenant opaque (260 ms) ; fermée, elle rétrécit un peu et s'efface (200 ms), avec ce que son client montrait en dernier ; déplacée par le modèle (rangée, maximisée, restaurée, colonnes qui s'élargissent, `Échap` d'un glisser), elle va à sa place par un ressort amorti (320 ms), son contenu étiré en route ; réduite, elle file vers la barre du dock de son écran, à sa hauteur (vers le bas de l'écran sans dock), et en revient. L'anneau d'accent s'allume et s'éteint en fondu, le sélecteur Alt+Tab et les zones de dépôt apparaissent en fondu. Les panneaux du shell (`coquille-*`) arrivent du bord qu'ils tiennent, ou du côté de la barre du dock (notifications), et repartent par là. Le tiroir s'anime lui-même, dans le dock (`Arrival::Own` côté compositeur ; `model/motion.rs` et le widget `ui/shift.rs` du dock) : il sort de derrière sa barre (vers la droite, la gauche ou le haut, 280 ms ; il y retourne en 200 ms, sa surface fermée une fois rentrée), le voile s'assombrit d'autant, la copie de la barre reste en place sur un verre qui s'opacifie. Dans la barre, l'icône d'une appli lancée saute hors d'une barre horizontale (bat dans une verticale, qui la rognerait) jusqu'à sa première fenêtre (5 s au plus, en finissant son saut) ; la tuile d'une appli qui s'ouvre grandit un peu au-delà de sa taille, puis s'y pose ; le mixeur du tiroir monte en grandissant. **Jamais d'animation** pour ce que la souris tient (glisser une barre de titre, redimensionner, régler une séparation), pour une flottante qui change de taille d'elle-même, ni sur l'écran d'un jeu (affichage direct). `[animations] enabled = false` (page Apparence de « Paramètres ») les coupe, à chaud.
- **Un accent or métallique posé sur les thèmes clair et sombre a été essayé, puis abandonné** : dégradés, lingots, filets et gris chauds n'étaient pas jolis à l'usage (commits `18374c1` à `1ad7eaa`, annulés). Ne pas le remettre sur ces thèmes. **Un thème `gold` à part entière (« Or métallique »), lui, est demandé** (novembre 2026) : spécification dans `docs/nouveau_design/`, plan dans `docs/nouveau_design/plan-theme-or.md`.
- Les barres latérales des maquettes d'origine sont abandonnées. Le **dock** (maquettes `docs/maquettes/dock/`, conception `docs/conception/dock.md`) a une taille d'icônes configurable (`[dock]` `icon_size`, défaut 24 px ; barre verticale de 44 px à 8 px du bord et zone réservée de 60 px par défaut, qui s'ajustent à la taille choisie ; la barre horizontale suit un seul rythme, un quart de tuile au-dessus, au-dessous, entre les tuiles et aux bouts : 36 px et zone de 52 px par défaut). Chaque écran peut avoir la sienne (`[dock.screens]`), dans un sens ou dans l'autre : **verticale** sur le bord gauche ou sur le bord droit (elle se déploie au survol, lanceur en tiroir du même côté ; à droite, tout est en miroir), ou **horizontale** sur le bord bas (étiquette au survol, lanceur en tiroir de toute la largeur, qui monte du bord bas). Par défaut : une barre verticale sur l'écran gauche ; **un écran seul a toujours la sienne** (règle `docks_for` de `crates/config`, partagée par le dock et « Paramètres » : quand le fichier ne dit rien des écrans branchés et qu'aucun n'aurait de dock, le premier, le centre d'abord, en reçoit un ; un écran que le fichier nomme est pris au mot).
- **Batterie** (portable) : au-dessus de l'heure de la barre, avec le temps restant au survol et dans le centre de contrôle ; alertes à 10 % et 5 % (notifications du dock).
- **Notifications** : des capsules comme la barre du dock (même verre, même épaisseur, même arrondi), dans le coin bas de l'écran du dock, à sa marge : sous une barre verticale, à droite d'une barre horizontale. Leur historique a sa section dans le lanceur, à gauche du centre de contrôle (pied du tiroir vertical en deux moitiés, avant-dernière colonne du lanceur horizontal) ; le centre de contrôle a le même aspect dans les deux. Détail : `crates/dock/README.md`.
- Police d'interface : Figtree (repli : police système sans-serif).
- **Icônes des applis : thème Reversal**, carrés arrondis comme sous macOS, sans détourner les marques (paquet AUR `reversal-icon-theme-git`, qui n'installe que la variante par défaut, `Reversal` et `Reversal-dark`). Le dock et le compositeur prennent la variante claire ou sombre selon le thème, et la couleur la plus proche de l'accent si sa variante est installée (`Reversal-purple-dark`…), sinon la variante par défaut ; sans Reversal, le thème d'icônes de GNOME (`gsettings`). Le choix (`crates/apps/src/reversal.rs`) suit les changements de thème et d'accent en cours de session. Les applis lancées, elles, gardent le thème d'icônes du système, dont seule la luminosité suit le thème quand il existe en deux variantes (`Reversal` / `Reversal-dark`, `breeze` / `breeze-dark`).

