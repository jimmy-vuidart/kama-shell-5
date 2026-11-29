# Documentation

`CLAUDE.md`, à la racine, ne garde que les consignes stables pour les agents.
Tout le reste est ici. **Le code fait foi** : un document qui le contredit est
à corriger.

## Ce que doit faire coquille

| Fichier | Contenu |
|---|---|
| [`conception/specification.md`](conception/specification.md) | Usages, modèle « Centre + compagnons », dispositions, règles de placement, mode jeu, souris, apparence |
| [`conception/capsules.md`](conception/capsules.md) | Les capsules au-dessus des emplacements |
| [`conception/dock.md`](conception/dock.md) | Le dock, le tiroir, le centre de contrôle |
| [`maquettes/`](maquettes/README.md) | Maquettes et captures de référence, et ce qui n'y est plus vrai |
| [`nouveau_design/`](nouveau_design/) | **Futur thème, en préparation** : prototypes HTML et spécification (thèmes Hyperdrive et Or Métallique). Ne s'applique pas tant qu'on n'a pas commencé ce chantier |

## Pourquoi le code est comme il est

| Fichier | Contenu |
|---|---|
| [`conception/decisions-techniques.md`](conception/decisions-techniques.md) | Choix et pièges : Smithay vendorisé, rendu GLES, XWayland, IPC, trousseau, polkit, thème des applis, configuration |
| [`conception/materiel.md`](conception/materiel.md) | Les deux machines visées et ce qu'elles imposent |
| [`developpement.md`](developpement.md) | Lancer en imbriqué, vérifier sans regarder, installer, journaux |

## Où on en est, ce qui reste

| Fichier | Contenu |
|---|---|
| [`feuille-de-route.md`](feuille-de-route.md) | Les phases, de la 0 à « plus tard » |
| [`phase-5.md`](phase-5.md) | La phase en cours : une session qui se passe de Plasma et de GNOME |
| [`tickets/`](tickets/README.md) | Les tâches précises : bugs, dette, évolutions, vérifications sur le matériel |
| [`etat.md`](etat.md) | Instantané de ce qui est fait et vérifié, par fonction (peut être obsolète) |
| [`performance/audit.md`](performance/audit.md) | Audit statique des performances, à cocher au fil des corrections |
| [`performance/benchmark-anno117.md`](performance/benchmark-anno117.md) | Protocole de mesure coquille contre GNOME (scripts dans `scripts/bench/`) |

Ailleurs dans le dépôt : `crates/*/README.md` (lancer, options, limites de
chaque programme), `vendor/README.md` (code tiers), `config/config.toml`
(modèle commenté de la configuration).

## Règles de rangement

- Une phase terminée n'a plus de document : ce qui reste vrai passe dans
  `conception/` ou `etat.md`, ce qui reste à faire devient un ticket.
- Un ticket terminé est supprimé dans le commit qui le règle, et sa ligne
  retirée de `tickets/README.md`.
- Un plan d'implémentation sert le temps de la réalisation, puis est
  supprimé (l'historique git le garde). Seule la spécification, mise à jour,
  rejoint `conception/`.
- Un document décrit l'état actuel, pas l'historique des changements.
- Noms de fichiers en minuscules, sans espaces ni accents.
