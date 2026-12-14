# 38 — Splash « Éveil » au démarrage de la session (thème Or)

- **Priorité :** moyenne (un splash ne peut rien
  afficher avant la fin de l'initialisation d'EGL)
- **Nature :** évolution
- **Zone :** `crates/compositor/src/splash.rs` (nouveau), `render/splash.rs` (nouveau),
  `render/shaders/`, `render/scene.rs`, `animate.rs`, `wallpaper.rs`, `panels.rs`,
  `redraw.rs`, `input.rs`, `theme.rs`
- **Se vérifie :** tests, imbriqué (captures), puis vraie session depuis GDM
- **Maquette :** `docs/maquettes/demarrage/eveil-or.html` (décidée le
  14 décembre 2026 : variante A, tracé complet)

## Pourquoi

Aujourd'hui, le bureau arrive par morceaux : le fond d'écran seul, d'un
coup, puis la barre et le lanceur, d'un coup (vidéo du 14 décembre 2026,
ticket 37, clos). Le compositeur doit dessiner dès sa première image un écran de
démarrage, puis révéler le bureau d'un seul geste, une fois le shell prêt.

## Décidé

- **Thème Or seulement**, pour l'instant. Les thèmes clair et sombre gardent
  le démarrage actuel ; un splash à leurs matières viendra plus tard.
- **Variante A** : coquillage Saint-Jacques et mot « coquille ».
- **On attend la fin du tracé** avant la révélation, même si le shell est
  prêt plus tôt (surcoût d'environ 0,85 s quand le shell est prêt en 0,7 s).

## Ce que montre la maquette

Les valeurs sont celles de la maquette, à vitesse 1.

1. **Première image noire**, pour enchaîner sans saut avec le noir laissé par
   GDM. Le fond du thème Or apparaît en fondu (0 → 450 ms) : dégradé radial
   d'obsidienne (`--bg-grad`), micro-grille de 44 px masquée radialement, et
   quatre halos or (`--orb-*`, alpha ≤ 0,17 pour respecter la règle des
   voiles) qui dérivent lentement **dans l'espace global**, donc d'un écran à
   l'autre.
2. **Sur l'écran central seulement**, un point de lumière naît à la charnière
   du coquillage (120 → 320 ms), fait le tour du contour et revient à la
   charnière (300 → 1 200 ms). Les nervures jaillissent toutes ensemble de la
   charnière (1 150 → 1 550 ms), une perle de lumière reste à la charnière,
   et un léger remplissage or apparaît (alpha 0,07).
   - Le coquillage : sept lobes en éventail et deux oreilles, nervures
     légèrement bombées vers l'extérieur. Il fait environ 390 × 330 px
     logiques, avec un trait de 8 px en or brossé (`#cf9f3e → #f5c96a →
     #cf9f3e`). Le contour est défini en polaire autour de la charnière (le
     plus large des lobes dans chaque direction), et une nervure part de
     chaque point de rebroussement entre deux lobes.
   - Le mot « coquille » (70 px, police d'interface, or brossé) apparaît en
     fondu (700 → 1 250 ms) en resserrant ses lettres. Une seule bande de
     brillance à 108° le traverse en 900 ms, toutes les 2,4 s. Elle est
     peinte sur un calque à part, pour n'éclairer que les lettres.
3. **Révélation** à `max(shell prêt, fin du tracé = 1 550 ms)`, plafonnée
   à 5 s : un cercle part de la perle et grandit dans l'espace global en
   950 ms (courbe en S), donc d'abord sur l'écran central puis sur les deux
   écrans latéraux.
   - Dans le cercle, le fond d'écran arrive flou au bord puis net sur une
     bande de 700 px (fondu depuis une copie floue basse résolution, sans
     nouvelle passe GL), avec une lueur or qui décroît.
   - Le bord du cercle porte un liseré : un trait ivoire de 2,2 px sur une
     lueur or de 26 px.
   - L'emblème grossit de 8 % et s'efface en 380 ms.
   - Chaque barre latérale glisse depuis son bord quand l'onde l'atteint
     (260 ms, `PANEL`). Le lanceur apparaît en fondu, de 97,5 % à 100 %
     (320 ms). L'un comme l'autre n'apparaissent qu'**à l'intérieur du
     cercle**.
   - Le pointeur apparaît à la fin de la révélation.

## Règles

- **Fin de l'attente** : chaque écran a sa barre (`coquille-dock`) et son
  lanceur (`coquille-home`, ou une fenêtre), et le tracé est fini. Au plus
  tard **5 s** après la première image, avec un `warn!` qui dit ce qui
  manquait.
- **Le jeu passe avant tout** : un jeu plein écran qui s'ouvre pendant le
  splash l'arrête net.
- **Entrées** avant la révélation : clics et touches avalés (on ne clique pas
  sur une barre invisible). Restent actifs `Ctrl+Alt+F*` et
  `Ctrl+Alt+Retour arrière`.
- **`[animations] enabled = false`** : le fond reste fixe jusqu'à ce que tout
  soit prêt, puis un fondu de 150 ms. Pas de tracé ni d'onde.
- **Uniquement au lancement du compositeur** : un dock relancé par
  `coquille-dock-watch` ne le rejoue pas, et une session verrouillée passe
  avant lui.
- Une option `--no-splash` pour le débogage. Pas de nouvelle clé dans
  `config.toml`.

## Plan

- `splash.rs` : logique pure, testée comme `game.rs` et `animation.rs`
  (phases, conditions de fin, plafond, `look(maintenant, écran)`, géométrie
  du coquillage, temps d'arrivée de l'onde sur un rectangle).
- `render/splash.rs` et un shader : le fond, les halos, la grille et le
  cercle de révélation dans le shader, placés d'après `gl_FragCoord` et le
  décalage global de l'écran. Le coquillage et le mot sont peints avec
  tiny-skia et cosmic-text, mis en cache par écran (`per_view.rs`), avec
  `TEXTURE_MIN_FILTER` posé. Le tracé partiel change à chaque image : le
  repeindre sur une petite texture (environ 400 × 340 px) suffit.
- `render/scene.rs` : le splash au-dessus de tout sauf le curseur ; le bureau
  découpé par le cercle pendant la révélation.
- `animate.rs` : l'arrivée des barres repoussée au passage de l'onde.
- `wallpaper.rs` : la copie floue, et le décodage **hors du fil principal**
  pour que la première image (le splash) n'attende pas les fonds d'écran
  (environ 0,15 s mesurés sur le matériel).
- `panels.rs` : le signal « prêt » ; `redraw.rs` : des images en continu tant
  que le splash dure ; `input.rs` : les entrées avalées.
- Docs : une section « Démarrage » dans `docs/conception/specification.md`.

## Vérification

- Tests de `splash.rs`.
- En imbriqué, avec `--animation-slowdown 5` et `--screenshot-delay` à 300,
  1 200, 1 600, 2 000 et 3 000 ms, relire chaque phase en la comparant à la
  maquette.
- `--probe`, puis l'essai réel depuis GDM.
