# Spécification : les fenêtres, le mode jeu et l'apparence

Fait référence pour le comportement attendu ; à tenir à jour quand une décision change. Le matériel visé est dans [`materiel.md`](materiel.md).

## Mes usages (ils guident toutes les décisions)

Je mélange les activités sans prévenir. Exemples réels :

| Situation | Gauche (16:9) | Centre (21:9) | Droite (16:9) |
|---|---|---|---|
| Raid MMO | Discord | Jeu plein écran | Guide web + notes, côte à côte |
| Jeu tranquille | Vidéo (YouTube, TV) | Jeu plein écran | Pages web ou Discord, tour à tour |
| Dev web avec IA | Claude Code (terminal) | Produit web (navigateur) | Éditeur de code |
| Mix | Agent IA + produit web, côte à côte | Jeu plein écran | Discord |

Et parfois des choses inhabituelles (un logiciel de retouche une seule fois, une appli à plusieurs fenêtres…). Le système ne doit jamais m'enfermer.

Quand deux choses partagent un écran dans ce tableau, elles sont deux fenêtres de cet écran, choisies tour à tour par sa barre latérale.

## Une fenêtre par écran

**Le centre, c'est ce que je fais. Les côtés, ce qui m'accompagne.** Chaque écran montre une chose à la fois, en grand, et sa barre latérale dit tout ce qui tourne.

### Brancher et débrancher des écrans

- Une coupure de liaison retire immédiatement l'écran des cibles du pointeur, du clavier, du lanceur et du dock. Les écrans accessibles restent côte à côte. Si son écran reste accessible, le pointeur garde sa position sur celui-ci.
- Pendant trois secondes, la sortie interrompue garde son rôle, ses fenêtres et son éventuel plein écran. À son retour, le compositeur relit les modes du connecteur et rétablit le bureau sur cette sortie. Un jeu en cours sur un autre écran garde le clavier. L'extinction des écrans par la veille conserve la disposition et les liaisons sont vérifiées au réveil.
- Lors d'un retrait durable, les fenêtres rejoignent un écran accessible. Le centre libre est prioritaire, puis le dernier côté libre utilisé. Un jeu perd le plein écran de la sortie retirée. Les dialogues restent flottants et suivent leur parent lorsqu'il part avec eux. Si tous les écrans disparaissent, les fenêtres attendent hors écran et retrouvent une place dès qu'un écran s'allume.
- Un nouveau connecteur peut remplacer une sortie retirée ou compléter le bureau jusqu'à trois écrans. Les noms configurés priment pour l'attribution des rôles et chaque rôle garde son réglage d'échelle. XWayland suit l'écran principal disponible et garde l'échelle choisie à son démarrage.

### Les fenêtres

- **Chaque fenêtre occupe tout son écran**, bord à bord, à côté de la barre latérale (sa zone utile). Sa barre de titre est en haut ; ni coins arrondis, ni ombre.
- **Plusieurs fenêtres sur un écran** : une seule s'affiche, celle qui y a été activée en dernier. La **barre des tâches** de la barre latérale choisit celle qui s'affiche (voir « Barre latérale »), Alt+Tab aussi. Il n'y a ni pile ni onglets.
- **Fermer ou réduire la fenêtre affichée** montre celle activée avant elle sur le même écran, qui prend le focus ; s'il n'y en a plus, l'écran montre le **lanceur toujours là**. `Super+R` ramène la dernière fenêtre réduite.
- **Une fenêtre s'ouvre sur l'écran du pointeur** et s'y affiche, sans rien déplacer ailleurs. Un jeu s'ouvre au centre. Rien n'est mémorisé à mon insu : l'écran d'ouverture ne dépend pas de la dernière fois.
- **« Ouvrir sur »** (menu d'une appli de la barre) : une appli ouverte vient sur cet écran, une appli fermée s'y lance.
- **Les demandes de maximisation des applications sont ignorées** (xdg-shell, `_NET_WM_STATE`) : le compositeur leur redit leur état. Une fenêtre est toujours « maximisée », un dialogue jamais.

### Les dialogues

Un **dialogue** (fenêtre xdg-shell qui a un parent, fenêtre X11 transitoire ou de type dialogue, écran de démarrage, boîte à outils) **flotte**, centré sur sa fenêtre (sur son écran si sa fenêtre est ailleurs). Plusieurs dialogues ouverts au même endroit se décalent de 32 px vers le bas et la droite pour ne pas se cacher. Il prend la taille que son application choisit, sans dépasser l'écran. Glisser sa barre de titre le déplace (`Échap` pendant le glisser le remet où il était) ; tirer un bord ou un coin le redimensionne. Sa barre de titre a **réduire** et **fermer**.

### Changer une fenêtre d'écran

**Une fenêtre peut toujours changer d'écran** (le système ne m'enferme jamais) :

- par la **barre latérale** de l'écran voulu : un clic sur une appli ouverte ailleurs l'amène ici (téléportation) ;
- par sa **barre de titre** : la glisser (au-delà de 32 px) montre les autres écrans comme zones de dépôt floutées ; la relâcher sur l'un l'y emmène ; `Échap` annule. Une appli qui dessine sa propre barre se glisse de la même façon ;
- un dialogue téléporté reste flottant, à sa place.

**Un jeu ne change jamais d'écran par un geste du shell** : ni téléportation, ni dépôt de la barre de titre sur un autre écran, qu'il soit ancré ou fenêtré (Steam, FFXIV, Factorio et jeux déclarés dans `game.extra_games`). Seul le jeu lui-même peut demander un autre écran pour son plein écran (modèle : `Desk::move_to_screen`, `Desk::screen_drop_zones`).

### Règle 7 : jamais devant un jeu

Si je lance une appli alors qu'un jeu est ancré au centre (ou sur l'écran du pointeur), elle s'ouvre sur **l'écran latéral utilisé en dernier**, jamais devant le jeu, et **sans prendre le clavier** au jeu : elle s'y affiche, et un clic dessus lui donne le focus.
**Exception : une fenêtre que le jeu ouvre lui-même** (même application que la fenêtre ancrée, ou dialogue rattaché à elle : page web d'un gacha, actualités d'un lanceur) fait partie du jeu : elle s'ouvre en flottant **par-dessus le jeu, sur son écran**, avec le clavier, et y **reste tant qu'elle est ouverte**, même quand le jeu reprend le focus ou redemande le plein écran : le jeu attend souvent qu'on la ferme (modèle : `Desk::open_window`). Si elle demande le plein écran, elle ne prend pas l'écran au jeu, qui reste ancré : elle reste flottante (`Desk::set_fullscreen`).

### Mode jeu (« écran ancré »)

Quand une fenêtre passe en plein écran (xdg-shell **ou** XWayland) sur un écran, cet écran est **ancré** :

- aucun geste du shell ne s'y applique, aucune décoration, aucune zone de dépôt ;
- **affichage direct** (direct scanout sur un plan DRM) quand c'est possible ;
- **VRR** activé si l'écran le supporte ;
- support des protocoles **pointer-constraints** et **relative-pointer** (indispensables aux jeux) ;
- **pas de bords collants** : le shell ne retient jamais le curseur au bord de l'écran du jeu. Un jeu qui veut garder la souris la verrouille ou la confine lui-même (pointer-constraints) ;
- **ne pas déranger** automatique pendant le jeu : aucune bulle de notification tant qu'un écran est ancré ; les notifications attendent dans le panneau Notifications de la barre latérale.

L'idée première, rediriger les bulles vers un écran latéral pendant le jeu, a cédé la place au « ne pas déranger » automatique.

Sortie : `Super` libère le pointeur (et ouvre le lanceur) ; `Super + Échap` remet le jeu en fenêtre.

Précisions décidées en phase 3 (à revoir si elles gênent) :

- **Quel écran ?** Celui que l'appli nomme (xdg-shell), sinon celui où se trouve sa fenêtre. Une fenêtre X11 qui démarre en plein écran en couvrant exactement un écran va sur celui-là ; le centre est annoncé à X11 comme écran principal (RandR), ce qui y envoie les jeux Wine/Proton. Les jeux Steam (`steam_app_*`), FFXIV (`ffxiv_dx11.exe`) et les jeux déclarés dans `[game]` avec `extra_games = ["example.exe", "org.example.Game"]` s'ouvrent au centre quel que soit le pointeur, sauf destination explicitement demandée ou écran déjà ancré. La liste se recharge avec la configuration. Indiquer l’identifiant exact du jeu (classe X11, deuxième valeur de `xprop WM_CLASS`, ou `app_id` Wayland), sans tenir compte de la casse ASCII. Éviter les identifiants de lanceurs partagés. Une fenêtre qui passe en plein écran sur un autre écran y reste ensuite, comme elle était (sur tout l'écran, ou flottante).
- **`Super` seul** (appuyé puis relâché sans autre touche ni clic) ouvre ou ferme le lanceur, et libère au passage le pointeur du jeu qui le retient, jusqu'au prochain clic dans le jeu.
- **Aucun panneau sur un écran ancré** : si un jeu prend un écran, sa barre latérale et le lanceur disparaissent, et reviennent quand l'écran est libéré. **Sauf quand des jeux tiennent tous les écrans** (le portable) : `Super` ouvre alors le lanceur par-dessus le jeu, faute d'ailleurs. Une fenêtre ouverte pendant le jeu reste cachée derrière lui ; lancée depuis le lanceur alors qu'elle est ouverte (ou activée depuis le dock), elle vient **par-dessus le jeu**, qui reste en plein écran ; un clic dans le jeu le remet devant (modèle : `Desk::bring`). Une **demande de mot de passe polkit** pendant un jeu s'ouvre sur l'écran latéral utilisé en dernier (règle 7, `Desk::opening_screen`), avec le clavier : elle se remplit sans quitter le jeu. Elle ne vient par-dessus le jeu que si des jeux tiennent tous les écrans, comme le lanceur.
- **Une fenêtre qui s'ouvre pendant que le jeu a le focus ne lui prend pas le clavier** : elle apparaît sur l'écran latéral (règle 7), sans le focus ; un clic dessus le lui donne. Fermé, le jeu laisse le focus à la dernière fenêtre ouverte pendant la partie.
- `Super + Échap` vise le jeu qui a le focus, sinon celui de l'écran du pointeur, sinon le seul jeu ancré.

### Règle d'or de la souris

**Sur une application, la souris ne fait jamais rien d'autre que ce que fait l'application.** Le shell n'agit que par ses propres surfaces : barre latérale, lanceur, popovers, barres de titre (glisser, réduire, fermer). Dans un jeu ancré, tous les boutons appartiennent au jeu.

- **Secouer la souris** : halo autour du curseur pour le retrouver (pas encore réalisé, ticket 27).

## Verrouillage et veille sous Linux

- **Super+L** et le bouton **Verrouiller** ouvrent le client `ext-session-lock-v1` choisi par `lock_command`. Avec la configuration par défaut, Coquille cherche `hyprlock`, puis `swaylock`, et indique la commande retenue dans **Paramètres → Système**. Un verrouilleur absent, un échec au démarrage, un arrêt prématuré ou une confirmation qui tarde plus de huit secondes donne un message en français.
- **Mettre en veille** dans le dock demande à Coquille de verrouiller la session. Coquille appelle logind quand chaque sortie visible a présenté une image protégée et qu'un verrouilleur vivant a ouvert une surface. Un échec annule la demande de veille. Les sorties éteintes ou débranchées n'ont aucune image à effacer.
- Pour la veille demandée ailleurs, la fermeture du capot suit la politique de logind. Coquille masque le bureau dès l'annonce de la veille. Il garde l'inhibiteur de délai jusqu'au verrouillage confirmé, dans la limite accordée par logind. Si le verrouilleur tarde, manque ou s'arrête, le bureau et ses entrées restent inaccessibles à la reprise. **Super+L** permet de relancer le verrouilleur sur l'écran protégé.
- L'extinction des écrans après inactivité règle uniquement l'éclairage des écrans. La veille de la machine utilise le verrouillage de session.

## Partage d’écran sous Linux

- Quand une application demande un partage via le portail ScreenCast, Coquille propose **Partager cet écran** en haut de chaque écran disponible. Le bouton **Annuler** ferme la demande. Le partage porte sur un seul écran et chaque demande expire après une minute.
- L’écran choisi porte un témoin et un bouton **Arrêter le partage** pendant toute la session. Ces commandes appartiennent au compositeur et restent locales. L’application reçoit le flux vidéo PipeWire avec le curseur masqué ou incrusté selon sa demande.
- La demande de verrouillage, la perte de l’écran ou le changement de sa géométrie, le passage en jeu plein écran sur cet écran et la fin de la session de l’application arrêtent le flux. Un nouveau partage demande un nouveau clic. Les écrans ancrés restent réservés aux jeux.

## Opérations dans Fichiers

- Le portail de sélection de fichiers suit la session Coquille. Quand le compositeur, le bus D-Bus ou le nom du portail disparaît, le service ferme les dialogues ouverts et efface leurs fichiers temporaires.
- Renommer refuse un nom occupé, y compris par un lien symbolique dont la cible manque. Une copie, un déplacement ou une restauration choisit un nom suffixé si la destination existe déjà.
- Une copie conserve les droits Unix des dossiers. Elle apparaît sous son nom final une fois terminée. Un déplacement entre volumes supprime la source après cette publication. L’annulation interrompt l’élément en cours avant sa publication et les éléments déjà terminés restent disponibles.
- Vider la corbeille signale les erreurs rencontrées et conserve la fiche de restauration des éléments dont la suppression échoue.

## Apparence (référence : maquettes)

Les maquettes et captures de référence sont dans `docs/maquettes/` (les ouvrir avant de toucher au rendu) ; son `README.md` dit ce que chacune montre. Elles font référence pour les matières ; les dispositions sont celles de ce document et du code.

- Style proche de Windows 11 / Fluent : coins arrondis, surfaces translucides en **verre liquide** flouté, sobre.
- Thèmes **clair**, **sombre** (anthracite translucide) et **or métallique** (`gold`). Le thème se choisit dans « Paramètres » (page Apparence) ; le centre de contrôle n'a plus de bascule.
- **Or métallique** (`theme = "gold"`, matières de `docs/nouveau_design/`) : obsidienne chaude, verre fumé (`glass` 0,74, `glass_strong` 0,92), liserés or (`rim`), texte ivoire, accent or `#f5c96a` **imposé** (le choix d'accent de « Paramètres » est grisé et `accent` ignoré tant que ce thème est actif). Ses jetons propres (`Tokens::metal`, `coquille_theme::Metal`) n'existent que pour lui : clair et sombre ne changent pas.
  - **Surfaces actives** (tuile allumée, page choisie, bouton principal, choix pris d'un sélecteur, interrupteur allumé, case cochée, avatar) : or brossé uni, dégradé 135° `#b5852a → #cf9f3e → #b5852a`, texte `#141009` ; les tickets « Attente » et le prochain événement de l'agenda ressortent en or.
  - **Brillance spéculaire** (`coquille_ui::shine`) : un liseré or le long du haut des panneaux (2 px), des sections (2 px, un peu plus sombre) et des boutons (1,5 px, avec un reflet diagonal à 108°) ; un **seul** faisceau sur une surface active, jamais deux brillances. Au repos la lumière est à 24 % de la largeur ; sous le pointeur, elle le suit (bornée à 4–96 %), lissée de 16 % par image à 60 Hz rapporté au temps, et revient à 24 % quand il part. Elle est dessinée par-dessus les fonds, sous le texte et les icônes. `[animations] enabled = false` la laisse au repos.
  - Le compositeur peint le même liseré, fixe à 24 %, en haut des barres de titre et du sélecteur Alt+Tab ; le bord du verre liquide des notifications devient or, sa lumière suit le pointeur au-dessus d'une vitre (`liquid_tint`, `liquid_peak` dans `glass.frag`).
  - Fond d'écran `gold-*` : la scène des fonds clair et sombre (les grandes plaques arrondies qui montent), mais en **plaques d'or** opaques sur l'obsidienne du design, dans la **matière des boutons actifs** : or satiné en dégradé à 135° (`#b5852a → #cf9f3e`), fines stries horizontales d'un pixel, liseré clair, et pour seul reflet le faisceau à 108° des boutons (il penche comme le leur), peint puisqu'un fond n'est éclairé par rien. Les plaques du fond sont plus sombres, le bas et le côté opposé à la lumière tirent vers un bronze rouge (jamais olive), l'ombre portée est chaude (`scripts/wallpaper.py`, `render_gold`). Fixe : pas d'animation qui redessinerait l'écran sans fin.
  - Pour les applis, c'est un thème **sombre** (`color-scheme` sombre, icônes `Reversal-*-dark`) avec son propre thème GTK teinté or et obsidienne : bloc sombre du CSS GTK 4 / libadwaita aux couleurs or, thème GTK 3 `Coquille-Gold` (généré par la session sur `adw-gtk3-dark`, ou l'Adwaita de GTK), que Qt suit par gtk3. Hors session coquille, le garde de démarrage remet un thème GTK sombre.
  - Écarts assumés à la maquette : ombres plafonnées à 0,18 (règle des alphas), ni halo radial ni stries du métal brossé (presque invisibles, hors de portée d'iced), liseré en retrait des coins arrondis.
- Fenêtres : une fenêtre sur tout son écran a des coins carrés et touche les bords ; un dialogue a un rayon de **12 px** et reste à **8 px** au moins des bords de l'écran.
- **Règle cardinale de la refonte** : aucune disposition, métrique, taille ou espacement ne change. Seules les matières (surfaces translucides, flou, liserés rim et ombres douces) changent.
- **Décorations côté serveur** (dessinées par le compositeur, via `xdg-decoration`) :
  - barre de titre **38 px** : verre (`palette.glass`) avec liseré clair (`palette.rim`), floutée par le compositeur, icône et nom de l'appli (ceux de son fichier `.desktop` ; à défaut un carré de couleur et un nom tiré de son identifiant), sous-titre atténué ;
  - boutons à droite : réduire et fermer, sur toutes les fenêtres, dialogues compris.
- **Pas de double barre** : une fenêtre qui dessine déjà sa barre de titre (applis GTK comme Nautilus, qui ne demandent pas `xdg-decoration` ; applis Electron comme Discord ou Claude Desktop, qui demandent par `xdg-decoration` à se décorer elles-mêmes, et sont alors prises au mot ; applis X11 qui refusent la décoration par leurs indications Motif, comme Steam) ne reçoit jamais celle du shell. Glisser sa propre barre vaut glisser celle du shell (un dialogue suit le curseur, une autre fenêtre montre les écrans où la déposer).
- Accent par défaut : pervenche `#5b63e6` (clair), `#8f97ff` (sombre), réglable (`accent`, page Apparence de « Paramètres »). Il marque la fenêtre qui a le focus dans la barre latérale, le bouton du lanceur, les choix pris.
- **Ombres douces** : seuls les dialogues et le sélecteur de fenêtres (Alt+Tab) projettent une ombre douce teintée (`palette.shadow`), dessinée par le shader `shadow` (`render/shadow.rs`). Une fenêtre sur tout son écran n'en a pas : elle n'a rien à côté d'elle. L'ombre est évidée sous la fenêtre qui la projette, pour qu'une barre de titre translucide montre ce qui est derrière, pas l'ombre.
- **Flou d'arrière-plan** : le compositeur calcule un vrai flou d'arrière-plan (« framebuffer effects » de Smithay, Dual Kawase : passes de réduction puis d'agrandissement, shaders `blur_down` et `blur_up`, puis `glass` qui applique le masque) derrière ses décorations et derrière les programmes du shell (panneaux `coquille-*`, fenêtre `coquille-settings`). Le verre d'une barre de titre est sous la fenêtre : il floute ce qui est derrière elle, jamais son contenu. Coupé en mode jeu (écran ancré).
- **Règle des alphas** : derrière nos programmes, le flou prend la forme de leurs pixels assez opaques (couverture `smoothstep(0.2, 0.4, alpha)`). Les surfaces de verre ont donc un alpha > 0.45, le voile/scrim et les ombres restent sous 0.18 (vérifié par un test de `crates/theme`). Le fond de fenêtre (`surface`), visible là où une appli n'a pas encore dessiné, reste opaque.
- **Verre liquide** (notifications, à la manière d'Apple) : le dock dit au compositeur où sont ses vitres (commande `set_glass` : des rectangles arrondis, par panneau et par écran, renvoyés quand ils changent). Le compositeur y dessine, au lieu du verre pris à l'alpha, un verre qui **réfracte** : bord bombé en squircle convexe, réfraction de Snell (indice 1,5) qui grossit ce qui est derrière près du bord, légère dispersion des couleurs, saturation 1,45, liseré spéculaire éclairé du haut à gauche (`liquid_glass` dans `glass.frag`, réglages dans `liquid_uniform`). Le dock ne pose dessus qu'un voile très léger (`glass_clear`). La barre latérale, elle, est du verre dépoli : le flou pris à l'alpha de ses pixels, avec un liseré intérieur. Les icônes du dock ont un gabarit commun (`icons::tile`) : toutes sont dessinées comme celles de Reversal (leur carré arrondi couvre la tuile), quel que soit leur thème, avec une ombre discrète.
- **Piège : l'alpha à 2 bits.** Sous Mesa, iced prenait pour ses surfaces `Rgb10a2Unorm`, dont l'alpha n'a que quatre niveaux : un voile ou une ombre translucide y perd son alpha mais garde ses couleurs (prémultipliées), et le compositeur les **ajoute** à ce qui est derrière. C'est ce qui rendait les panneaux du dock blancs et leurs ombres en halos tramés. `vendor/iced_wgpu` choisit un format à 8 bits d'alpha.
- **Animations** (à la manière de macOS et de GNOME, `animation.rs` pour les courbes, `animate.rs` pour ce qui s'anime) : une fenêtre qui s'ouvre grandit de 90 % à 100 % en devenant opaque (260 ms) ; fermée, elle rétrécit un peu et s'efface (200 ms), avec ce que son client montrait en dernier ; déplacée par le modèle (vers un autre écran, de retour du plein écran, `Échap` d'un glisser), elle va à sa place par un ressort amorti (320 ms), son contenu étiré en route ; une fenêtre qui en couvre une autre, celle-ci reste dessinée dessous jusqu'à ce qu'elle soit là ; réduite, elle file vers la barre latérale de son écran, à sa hauteur, et en revient. Le sélecteur Alt+Tab et les zones de dépôt apparaissent en fondu. Les panneaux du shell (`coquille-*`) arrivent du bord qu'ils tiennent, ou du côté de la barre latérale (notifications), et repartent par là ; le centre de contrôle et les notifications de la barre apparaissent en fondu ; les lanceurs s'affichent d'un coup (`Arrival::Own`). **Jamais d'animation** pour ce que la souris tient (glisser une barre de titre, redimensionner un dialogue), pour un dialogue qui change de taille de lui-même, ni sur l'écran d'un jeu (affichage direct). `[animations] enabled = false` (page Apparence de « Paramètres ») les coupe, à chaud.
- **Démarrage « Éveil »** (tous les thèmes, maquette `docs/maquettes/demarrage/eveil-or.html` pour l'Or ; logique et couleurs `splash.rs`, dessin `render/splash.rs` et `shaders/splash.frag`). Les thèmes clair et sombre reprennent le même déroulé avec leurs matières : leur fond (lavande pâle ou nuit violette) au lieu de l'obsidienne, leur accent au lieu de l'or pour les halos, le coquillage, le mot et l'onde, la lumière blanche au lieu de l'ivoire. Ce qui suit décrit le thème Or : au lancement du compositeur, la première image est noire, comme ce que laisse GDM, puis le fond du thème apparaît en fondu (450 ms). Ce fond est fait du dégradé d'obsidienne, de la micro-grille et de quatre halos or qui dérivent dans l'espace global, d'un écran à l'autre. Sur l'écran central, un point de lumière dessine un coquillage Saint-Jacques (contour de 300 à 1 200 ms, nervures de 1 150 à 1 550 ms), et le mot « coquille » apparaît dessous en resserrant ses lettres ; une bande de brillance le traverse toutes les 2,4 s. Quand le shell est prêt, un cercle de lumière part de la charnière et révèle le bureau en 950 ms : d'abord l'écran central, puis les écrans latéraux. Le bureau est voilé près du bord du cercle, qui porte un liseré ivoire sur une lueur or, et le coquillage grossit de 8 % en s'effaçant. Chaque panneau du shell n'arrive, par son animation habituelle, que quand le cercle l'atteint ; le pointeur n'apparaît qu'à la fin.
  - **Prêt** : sur chaque écran, la barre (`coquille-dock`) et le lanceur (`coquille-home`) ou une fenêtre. La révélation ne part jamais avant la fin du tracé (1 550 ms), et au plus tard à 5 s, avec un avertissement dans le journal qui dit ce qui manquait.
  - Pendant le splash, clics, molette et touches sont avalés, sauf `Ctrl+Alt+F*` et `Ctrl+Alt+Retour arrière`. Un jeu plein écran ou l'écran de verrouillage l'arrêtent net.
  - `[animations] enabled = false` : le fond et le coquillage entier restent fixes jusqu'à ce que tout soit prêt, puis s'effacent en 150 ms. `--animation-slowdown` le ralentit comme le reste ; `--no-splash` s'en passe.
  - Écarts assumés à la maquette : le bureau sous le bord du cercle est voilé par le fond plutôt que flouté ; le coquillage et le mot sont repeints à chaque image tant qu'ils bougent (environ 1 ms à l'échelle 1, 3 ms à l'échelle 2, pendant 1,8 s), sur l'écran central seulement.
- **Un accent or métallique posé sur les thèmes clair et sombre a été essayé, puis abandonné** : dégradés, lingots, filets et gris chauds n'étaient pas jolis à l'usage (commits `18374c1` à `1ad7eaa`, annulés). Ne pas le remettre sur ces thèmes : l'or vit dans le thème `gold` (ci-dessus).
- **Barre latérale** (conception `docs/conception/dock.md`, détail `crates/dock/README.md`) : **une sur chaque écran**, toujours, sur toute la hauteur, au bord gauche ou au bord droit (`[dock.screens]`, page Apparence de « Paramètres » ; à droite, tout est en miroir), jamais repliée : des infobulles nomment ce qui est sous le pointeur. Sa largeur suit la taille des icônes (`[dock] icon_size`, défaut 24 px : 48 px de large ; 56 px à 32 px) ; elle garde son bord (zone exclusive). De haut en bas : le bouton du lanceur, l'heure et la date courte (un clic ouvre, en haut à côté de la barre, le **calendrier du mois** : la date du jour, le mois navigable, les jours qui ont un événement marqués d'un point, et à sa droite, s'il y en a, les événements à venir de ce mois, de la même source que la carte « Agenda » du lanceur ; un clic sur la date du jour revient au mois courant), la barre des tâches (les favoris d'abord, puis les autres applis ouvertes ; marque d'accent pour la fenêtre qui a le focus, sur la barre de son écran ; point plein pour une appli ouverte ici, anneau creux pour une appli ouverte ailleurs, pastille de non-lus ; clic : lancer, afficher, amener d'un autre écran, ou ouvrir le lanceur sur la fenêtre qui a déjà le focus ; clic milieu : fermer ; clic droit : le menu de l'appli ; glisser un favori le déplace), la zone de notification (icônes SNI et XEmbed, deux par ligne), le **bouton de disposition du clavier** (le nom de la disposition habituelle, `FR` ; un clic force le **QWERTY US** pour les jeux, en gardant les options XKB, et le bouton affiche `US` en accent ; un second clic rend la disposition habituelle ; **`Alt`+`Maj`** pressés ensemble puis relâchés, sans autre touche ni clic entre-temps, font de même, comme sous Windows, y compris pendant un jeu ; rien n'est enregistré, un redémarrage rend la disposition habituelle ; absent si la disposition habituelle est déjà `us`), et une pilule en deux : la cloche ouvre les **Notifications**, le reste (réseau, son, Syncthing, Google Drive, batterie) le **centre de contrôle** et son mixeur par application, dans un popover à côté de la barre (`coquille-controls`). Elle disparaît sur l'écran d'un jeu ancré.
- **Lanceur** : **toujours là** sur un écran sans fenêtre affichée (`coquille-home`, calque du bas) ; ailleurs, `Super` ou le bouton de la barre l'ouvre **par-dessus la fenêtre**, sur du verre flouté (`coquille-launcher`, calque du dessus). Il rassemble la recherche, au centre, quatre cartes (« Vie quotidienne », « Tâches des projets », « Jeux » avec la ludothèque Steam, le temps de jeu et des notes éditables, « Agenda · 7 jours ») et la grille des applications, paginée, qui s'adapte à la taille de l'écran. Lancer une appli depuis le lanceur d'un écran l'ouvre sur cet écran (ou l'y amène si elle est ouverte ailleurs).
- **Batterie** (portable) : dans la pilule de la barre, avec le temps restant au survol et dans le centre de contrôle ; alertes à 10 % et 5 % (notifications du dock).
- **Notifications** : des capsules de verre liquide dans le coin bas de l'écran de la première barre libre (gauche, puis centre, puis droite), à côté de la barre latérale, trois au plus. Leur historique est dans le popover des Notifications. Détail : `crates/dock/README.md`.
- Police d'interface : au choix, page Apparence de « Paramètres » (`font` dans `config.toml`) : **Adwaita** (Adwaita Sans, par défaut) ou **Windows** (Segoe UI, à installer ; repli : police système sans-serif). Elle vaut pour tout coquille : barres de titre et sélecteur de fenêtres du compositeur, dock, lanceur, Paramètres, Fichiers, agent polkit. Les textes qui portent une graisse suivent le changement aussitôt ; le reste au prochain démarrage du programme. Les applis GTK gardent leur police.
- **Icônes des applis : thème Reversal**, carrés arrondis comme sous macOS, sans détourner les marques (paquet AUR `reversal-icon-theme-git`, qui n'installe que la variante par défaut, `Reversal` et `Reversal-dark`). Le dock et le compositeur prennent la variante claire ou sombre selon le thème, et la couleur la plus proche de l'accent si sa variante est installée (`Reversal-purple-dark`…), sinon la variante par défaut ; sans Reversal, le thème d'icônes de GNOME (`gsettings`). Le choix (`crates/apps/src/reversal.rs`) suit les changements de thème et d'accent en cours de session. Les applis lancées, elles, gardent le thème d'icônes du système, dont seule la luminosité suit le thème quand il existe en deux variantes (`Reversal` / `Reversal-dark`, `breeze` / `breeze-dark`).


## Écran de connexion

L'écran de connexion est celui de coquille (`coquille-login`, greeter de greetd ; maquette `docs/maquettes/connexion/ecran-de-connexion.html`). Il suit le thème, l'accent, la police, les écrans et le clavier de la session, et parle français.

- **Disposition** : les écrans latéraux ne montrent que le fond du thème. L'écran central porte l'heure et la date, puis une carte de verre : initiale du compte, son nom, le mot de passe et sa flèche, une ligne d'état dessous. En bas à gauche, le choix de session et la disposition du clavier ; en bas à droite, « Redémarrer » et « Éteindre ». Rayon 12, espacement 8.
- **Un seul compte**, jamais de liste : celui dont la session a laissé son apparence à l'écran de connexion, sinon la première personne du système.
- **Choix de session** : coquille d'abord, puis les sessions installées (GNOME, Plasma…), lues dans `/usr/share/wayland-sessions` et `/usr/share/xsessions`. **Le dernier choix est retenu** et présélectionné à la connexion suivante ; il reste affiché sur le bouton, donc rien n'est retenu à mon insu. Il n'est écrit qu'après une connexion réussie ; une session désinstallée fait revenir à coquille.
- **Le mot de passe n'est vérifié qu'à la validation** (`Entrée` ou la flèche) : PAM ne commence rien avant. Erreurs : « Mot de passe incorrect », « Trop d'essais : réessayez dans N min » quand `pam_faillock` bloque le compte.
- **« Redémarrer » et « Éteindre »** demandent un second clic dans les 5 s (« Cliquez à nouveau sur… »). `Échap` annule, et referme le menu des sessions.
- **Aucun programme ne se lance depuis l'écran de connexion** : ni terminal, ni lanceur, ni Paramètres ; seul le changement de terminal virtuel (`Ctrl+Alt+F*`) reste, avec `Ctrl+Alt+Retour arrière`.
- **Passage à la session** : l'écran de connexion utilise les modes d'écran de la session, qui les garde : aucun changement de mode, aucun noir entre les deux.
- **Connexion automatique**, réglée dans « Paramètres », page Système, « Écran de connexion » : un interrupteur et la session ouverte. Le changer demande le mot de passe d'un administrateur. L'interrupteur montre l'état réel de la configuration de greetd, relu après chaque changement.
