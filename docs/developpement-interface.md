# Consignes pour le rendu et les vérifications visuelles

- **Apparence** : Fluent / verre liquide, rayon 12 px, espacement 8 px. Une refonte change les matières, **jamais les dispositions ni les métriques**. Les maquettes de `docs/maquettes/` sont à ouvrir avant de toucher au rendu (leur `README.md` dit ce qui y est encore vrai). Un troisième thème, **`gold` (« Or métallique »)**, est voulu et implémenté : y travailler est autorisé (spec `docs/nouveau_design/specification_design_coquille.md`, comportement dans `docs/conception/specification.md`, « Apparence »). Il ne reprend que les matières du nouveau design, pas sa §5 (dispositions). Seul l'ancien accent or posé sur les thèmes clair et sombre (commits `18374c1` à `1ad7eaa`) reste abandonné.
- **Alphas** : surfaces de verre au-dessus de 0,45, voiles et ombres en dessous de 0,18 (testé dans `theme`).
- Imbriqué : `scripts/debug.sh` (`left` pour un seul écran, `--mock` pour un dock simulé, `-- <options>` pour le reste). En imbriqué, **`Alt` remplace `Super`**.
- Vérifier sans regarder : `--screenshot f.png --screenshot-delay 3000`, `--debug-input "…"` pour rejouer des entrées (syntaxe dans `crates/compositor/src/debug.rs`), `--animation-slowdown N`. Relire les captures.
- Journaux de session : `~/.local/state/coquille/*.log`.
- Tout le détail (options, raccourcis, clients de test, installation) : `docs/developpement.md` et `crates/*/README.md`.
