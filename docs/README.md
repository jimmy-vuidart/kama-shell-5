# Documentation

`CLAUDE.md`, à la racine, ne garde que les consignes stables pour les agents.
Tout le reste est ici. **Le code fait foi** : un document qui le contredit est
à corriger.

## Ce que doit faire coquille

| Fichier | Contenu |
|---|---|
| [`conception/specification.md`](conception/specification.md) | Usages, fenêtres et dialogues, changer d'écran, mode jeu, souris, apparence |
| [`conception/dock.md`](conception/dock.md) | La barre latérale, le lanceur, les popovers, le mixeur, les notifications |
| [`maquettes/`](maquettes/README.md) | Images de référence des matières |
| [`nouveau_design/`](nouveau_design/) | Référence de matières (prototype HTML et spécification des thèmes Hyperdrive et Or métallique). Le thème `gold` est implémenté ; son comportement et ses écarts font foi dans `conception/specification.md` |

## Pourquoi le code est comme il est

| Fichier | Contenu |
|---|---|
| [`conception/decisions-techniques.md`](conception/decisions-techniques.md) | Choix et pièges : Smithay vendorisé, rendu GLES, XWayland, IPC, trousseau, polkit, thème des applis, configuration |
| [`conception/materiel.md`](conception/materiel.md) | Les deux machines visées et ce qu'elles imposent |
| [`developpement.md`](developpement.md) | Lancer en imbriqué, vérifier sans regarder, installer, journaux |
| [`windows.md`](windows.md) | État du portage Windows 11 (`crates/win`, `dock`, `settings`, `login-core`, correctif DX12) |

## Où on en est, ce qui reste

| Fichier | Contenu |
|---|---|
| [`feuille-de-route.md`](feuille-de-route.md) | Les phases, de la 0 à « plus tard » |
| [`phase-5.md`](phase-5.md) | La phase en cours : une session qui se passe de Plasma et de GNOME |
| [`tickets/`](tickets/README.md) | Les tâches précises : bugs, dette, évolutions, vérifications sur le matériel |
| [`etat.md`](etat.md) | Instantané de ce qui est fait et vérifié, par fonction (peut être obsolète) |
| [`audit-technique.md`](audit-technique.md) | Synthèse de l'audit technique (décembre 2026), décisions de cadrage, constats réglés et restes (lots 2 à 4) |
| [`performance/audit.md`](performance/audit.md) | Audit statique des performances, à cocher au fil des corrections |
| [`performance/benchmark-anno117.md`](performance/benchmark-anno117.md) | Protocole de mesure coquille contre GNOME (scripts dans `scripts/bench/`) |

Ailleurs dans le dépôt : `crates/*/README.md` (lancer, options, limites de
chaque programme ; voir `windows.md` pour `crates/win` et `crates/login/README.md`
pour `crates/login-core`), `vendor/README.md` (code tiers), `config/config.toml`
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
