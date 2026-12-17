# coquille — compositeur Wayland en Rust

Compositeur Wayland construit sur **Smithay**, avec son shell (barre latérale et lanceur, paramètres, fichiers, trousseau, agent polkit, écran de connexion). Il vise un PC de bureau à trois écrans (centre ultra-large, NVIDIA) et un portable 4K à un écran (Intel). On l'utilise **à la souris**, pour **jouer** et **développer**.

Ce fichier ne contient que des consignes stables. Pour le reste :

- comportement attendu (une fenêtre par écran, mode jeu, apparence) : `docs/conception/specification.md`, plus `dock.md` ;
- pourquoi le code est comme il est : `docs/conception/decisions-techniques.md` ; les machines visées : `docs/conception/materiel.md` ;
- lancer, vérifier, installer : `docs/developpement.md` ;
- ce qui reste à faire : `docs/tickets/README.md`, `docs/phase-5.md`, `docs/performance/audit.md`, `docs/audit-technique.md` ;
- portage Windows : `docs/windows.md` ;
- ce qui est fait : **lire le code**. `docs/etat.md` est un instantané qui peut être faux.

## Langue et conventions

- Me parler en **français**. Code, identifiants, noms de crates et messages de commit en **anglais**. Textes visibles par l'utilisateur en **français**.
- Rust stable (MSRV 1.89). `cargo fmt` et `cargo clippy --workspace --all-targets -- -D warnings` doivent passer sans rien signaler. Logs avec `tracing`.
- Pas de `unsafe`, sauf nécessité expliquée par un commentaire sur le bloc.
- Chaque fichier commence par un commentaire `//!` qui dit son rôle (la recherche du graphe s'en sert).
- CI locale : `scripts/ci.sh` (fmt, clippy, tests).
- **Tâche finie et CI verte : commiter sur `main`** sans attendre qu'on le demande. Ne pas pousser sans demande.
- **En fin de tâche qui touche des binaires ou des scripts : relancer `scripts/install.sh`**, et `scripts/install.sh --greeter` si le compositeur ou l'écran de connexion a changé.
- Les API de Smithay et des crates Wayland changent vite : **vérifier la documentation de la version réellement utilisée** (`cargo doc -p smithay`, exemples `anvil`/`smallvil` dans `~/.cargo/git/checkouts/smithay-*/`), jamais de mémoire.
- Un ticket terminé est supprimé dans le commit qui le règle, et sa ligne est retirée de `docs/tickets/README.md`.
- Quand une décision de comportement change, mettre à jour `docs/conception/specification.md`, pas ce fichier.

## Principes qui guident les décisions

- **Le centre, c'est ce que je fais ; les côtés, ce qui m'accompagne.** Chaque fenêtre occupe tout son écran, bord à bord ; la barre des tâches de la barre latérale choisit celle qui est affichée. Le système ne m'enferme jamais : une fenêtre peut toujours changer d'écran (barre latérale, glisser sa barre de titre), sauf un jeu. Les dialogues flottent au-dessus de leur fenêtre.
- **Chaque écran a sa barre latérale**, à gauche ou à droite, sauf pendant qu'un jeu le tient.
- **Règle d'or de la souris** : sur une application, la souris ne fait que ce que fait l'application ; le shell n'agit que par ses propres surfaces (barre latérale, lanceur, barres de titre). Dans un jeu ancré, tous les boutons appartiennent au jeu.
- **Le jeu passe avant tout** : un écran en plein écran est ancré (aucun geste ni décor du shell, affichage direct, VRR, ne pas déranger). Rien ne s'ouvre devant le jeu ni ne lui vole le clavier.
- **Rien n'est mémorisé à mon insu** : une appli s'ouvre sur l'écran du pointeur, ou à côté du jeu en cours.
- **Cadre du projet** : projet personnel et privé, **non prévu pour être publié**, pensé pour un **seul utilisateur** (pas de multi-utilisateur simultané). Le portage Windows (`crates/win`, `dock`, `settings`, `apps`) est maintenu en parallèle de Linux (`docs/windows.md`). Les URL des services externes (`home.vuidart.com`, `foundry.vuidart.com`) sont volontairement fixes ; leurs jetons vivent dans `coquille-keyring` sous Linux (via `coquille-ui`, feature `secrets`) et dans `config.toml` sous Windows.
- **Apparence** : Fluent / verre liquide, rayon 12 px, espacement 8 px. Une refonte change les matières, **jamais les dispositions ni les métriques**. Les maquettes de `docs/maquettes/` sont à ouvrir avant de toucher au rendu (leur `README.md` dit ce qui y est encore vrai). Un troisième thème, **`gold` (« Or métallique »)**, est voulu et implémenté : y travailler est autorisé (spec `docs/nouveau_design/specification_design_coquille.md`, comportement dans `docs/conception/specification.md`, « Apparence »). Il ne reprend que les matières du nouveau design, pas sa §5 (dispositions). Seul l'ancien accent or posé sur les thèmes clair et sombre (commits `18374c1` à `1ad7eaa`) reste abandonné.

## Architecture

Workspace Cargo, 15 crates dans `crates/` :

- `model` : **toute règle de placement vit ici et y est testée**, sans aucune dépendance Wayland. Le compositeur ne fait qu'appliquer ses décisions.
- `compositor` (binaire `coquille`) : Smithay, rendu GLES, entrées, décorations, mode jeu. Les décisions pures du mode jeu sont dans `game.rs`, testées.
- `win` (binaire `coquille-win` et compagnons) : gestionnaire de fenêtres Windows 11 (stubs sous Linux). Voir `docs/windows.md`.
- programmes du shell, écrits avec **iced** et reliés au compositeur par le socket de la crate `ipc` (JSON par lignes, état complet poussé à chaque changement) : `dock` (barre latérale de chaque écran, lanceur, notifications, centre de contrôle), `settings`, `files` (gestionnaire et portail `FileChooser`), `polkit`, `login` (écran de connexion, greeter de greetd, sans socket du shell).
- `keyring` (binaire `coquille-keyring`) : démon D-Bus sans interface graphique (`org.freedesktop.secrets` et portail `Secret`).
- crates partagées : `ipc`, `config` (**seul endroit qui écrit `config.toml`**, via `toml_edit`, commentaires conservés, écriture atomique et verrou), `theme` (jetons purs), `ui` (commun aux programmes iced : styles, icônes, journalisation ; `secrets` et `audio` derrière les features du même nom), `apps` (fichiers `.desktop`, Steam, icônes, découverte Windows), `login-core` (comptes, sessions, connexion automatique et binaire `coquille-login-config`, sans GUI ni Wayland).
- `vendor/` : code tiers modifié (`smithay`, `iced_wgpu`, `iced_exdevtools`). Voir `vendor/README.md` avant d'y toucher ou de changer de version.

Le compositeur lit `config.toml` strictement (`deny_unknown_fields`) : tout réglage écrit par `settings` doit être accepté (un test le vérifie). Le modèle commenté est `config/config.toml`.

### Trouver son chemin

**Interroger le graphe du code avant de lire les crates fichier par fichier** (questions en anglais) :

```
scripts/codegraph.sh explore "how a setting is reloaded while running"
scripts/codegraph.sh callers apply_arrangement
scripts/codegraph.sh impact Ratio
```

Même chose par l'outil MCP `codegraph_explore`. Le graphe s'arrête au dépôt : les gestionnaires appelés par Smithay y apparaissent sans appelant, et `vendor/` n'y est pas.

`AGENTS.md` est un lien vers ce fichier : ne modifier que `CLAUDE.md`.

## Pièges permanents

- **GL brut dans le rendu** : ne jamais rebrancher le framebuffer 0 (il n'existe pas sur GBM). Lire la cible courante au début et tout remettre à la fin. Placer d'après `gl_FragCoord` et la projection, jamais en devinant le sens vertical. Donner `TEXTURE_MIN_FILTER` à toute texture créée.
- **Caches de rendu par vue** (`render/per_view.rs`) : sur le matériel, chaque écran est dessiné à part.
- **Smithay** : ne jamais appeler `pointer.unset_grab` depuis un gestionnaire de requête client ni depuis le gestionnaire `lock` (le compositeur se bloque ; différer avec `insert_idle`). Après `set_randr_primary_output`, envoyer tout de suite une autre requête X11 (voir `xwayland_ready`).
- **Unités** : le modèle, la saisie et l'IPC travaillent en pixels logiques ; le rendu peint en pixels physiques.
- **Alphas** : surfaces de verre au-dessus de 0,45, voiles et ombres en dessous de 0,18 (testé dans `theme`).
- **Thème des applis et appels D-Bus** : jamais sur le fil du compositeur (`gsettings` peut bloquer).
- **polkit** : ne démarrer l'assistant qu'à la validation du mot de passe (une conversation annulée compte pour `pam_faillock`). Ne jamais journaliser le mot de passe.
- **Trousseau** : un trousseau illisible n'est jamais remplacé par un trousseau vide.

## Lancer et vérifier

- **Je ne peux pas tester le backend matériel** : la session en cours possède les écrans. Sans l'utilisateur, seuls le mode imbriqué et `--probe` (à lancer après tout changement du backend matériel) sont vérifiables. Le dire quand une modification n'a pas pu être exercée.
- Imbriqué : `scripts/debug.sh` (`left` pour un seul écran, `--mock` pour un dock simulé, `-- <options>` pour le reste). En imbriqué, **`Alt` remplace `Super`**.
- Vérifier sans regarder : `--screenshot f.png --screenshot-delay 3000`, `--debug-input "…"` pour rejouer des entrées (syntaxe dans `crates/compositor/src/debug.rs`), `--animation-slowdown N`. Relire les captures.
- Journaux de session : `~/.local/state/coquille/*.log`.
- Tout le détail (options, raccourcis, clients de test, installation) : `docs/developpement.md` et `crates/*/README.md`.

## Sécurité

- Tout développer et tester d'abord en **mode imbriqué**.
- Ne jamais remplacer ma session par défaut ni toucher au gestionnaire de connexion sans me le demander.
- Pour un essai sur TTY : prévoir une sortie sûre (`Ctrl+Alt+Retour arrière`, `--exit-after`) et rappeler de garder un autre TTY ou un accès SSH.
- Ne pas installer de paquets système sans m'avoir montré la commande.
- **`sudo` est disponible sans mot de passe** (`NOPASSWD`) sur le PC de bureau : l'utiliser pour ce que la tâche demande (`scripts/install.sh --session`, `scripts/install.sh --greeter` après un changement du compositeur, de l'écran de connexion ou de leurs fichiers système, réglages dans `/etc`). Les règles ci-dessus restent : ne pas installer de paquet sans montrer la commande, ne pas changer de gestionnaire de connexion ni de session par défaut sans accord, et dire ce qui a été écrit en root.
