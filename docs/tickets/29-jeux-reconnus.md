# 29 — Seuls les jeux Steam sont reconnus comme jeux

- **Priorité :** faible
- **Nature :** évolution
- **Zone :** `crates/model` (règle « jeux au centre »), `crates/dock` et `crates/win` (reconnaissance Steam)
- **Se vérifie :** par tests
- **Certitude :** décision de la phase 4, jugée insuffisante par Jimmy et
  acceptée « pour le moment » (12 octobre 2026)

## Constat

Un jeu Steam dont la fenêtre a la classe `steam_app_*` s’ouvre au centre.
Un jeu natif, Lutris, Heroic ou un exécutable Wine s’ouvre comme une
appli ordinaire, sur
l'écran du pointeur : il faut l'envoyer au centre à la main (barre
latérale, ou en glissant sa barre de titre).

## Piste

À décider avec Jimmy. Indices possibles : la catégorie `Game` du fichier
`.desktop`, les lanceurs connus (Lutris, Heroic, `gamescope`), une fenêtre
qui demande le plein écran dès son ouverture, une liste dans `config.toml`.

## Terminé quand

- Tests du modèle pour chaque indice retenu.
- Un jeu lancé depuis Lutris ou Heroic s'ouvre au centre la première fois.

## Liens

- Aucun.
