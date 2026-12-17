# 05 — `apply_arrangement` retouche toutes les fenêtres

- **Priorité :** moyenne
- **Nature :** dette, performance
- **Zone :** `crates/compositor/src/shell.rs`
- **Se vérifie :** en imbriqué
- **Certitude :** lu dans le code

## Constat

`State::apply_arrangement` (`shell.rs`) est le seul chemin entre le modèle et
Wayland. Depuis l'audit de performance (`docs/performance/audit.md`, #1), il
ne remet plus à zéro les tampons des écrans, sort tout de suite si un
glisser n'a rien bougé et n'envoie les configure qu'une fois par image
pendant un glisser. Les clients n'entendent déjà que ce qui change
(`send_pending_configure` de Smithay et `configure_x11` comparent avec ce
qui a été envoyé). Mais à chaque appel, quel que soit le changement, il :

- reprend toute la géométrie du modèle et retrie les fenêtres ;
- refait, pour chaque fenêtre et chaque écran, l'entrée ou la sortie de
  l'écran, l'échelle et l'état xdg-shell ;
- recalcule le focus du clavier ;
- pousse tout l'état au shell (hors glisser) et redemande une image.

Il est appelé à chaque changement de focus, donc chaque fois qu'on change
la fenêtre affichée d'un écran.

C'est aussi le symptôme d'un `State` trop large : une quarantaine de champs à l'origine (plus de 90 aujourd'hui), des blocs `impl State` dans 18 fichiers.

## Conséquence

- Du travail en O(fenêtres × écrans) pour un changement qui touche deux
  fenêtres ; bénin tant qu'il y a peu de fenêtres.
- Toute nouvelle règle passe par cette fonction, qui grossit.

## Piste

**Dire ce qui a changé.** Comparer l'ancienne et la nouvelle
`WindowGeometry` de chaque fenêtre (la comparaison existe déjà pour les
glisser) : ne retoucher que celles qui ont changé, ne marquer que les
écrans touchés (drapeaux par écran du ticket 01), ne pousser l'état au shell
que si ce qu'il montre a changé.

## Terminé quand

- Un changement de focus ne retouche que les deux fenêtres concernées
  (relecture, ou compteur dans un test).
- Les captures des essais scriptés existants sont identiques avant et après.

## Liens

- Dépend de : 01 (drapeaux par écran).
