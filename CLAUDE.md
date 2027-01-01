# Coquille — compositeur Wayland Rust et shell personnel privé, mono-utilisateur

Me parler en français. Interface en français. Code, identifiants, crates et commits en anglais.

## Travailler avec un contexte court

- Travailler seul par défaut. Déléguer uniquement sur demande explicite. Pour une délégation complète, transmettre un périmètre précis, attendre longtemps entre les vérifications et intervenir en cas de blocage. Éviter la double exploration. Vérifier le résultat final.
- Avant de parcourir les sources, interroger le graphe en anglais avec `scripts/codegraph.sh explore "…"` ou `codegraph_explore`. Cibler ensuite les symboles utiles avec `callers`, `impact` ou `rg`. Le graphe exclut vendor et les appelants externes comme Smithay.
- Lire les extraits utiles et réutiliser les résultats déjà obtenus. Grouper les commandes liées. Viser environ 800 tokens par sortie quand cela suffit. Garder les journaux volumineux dans un fichier temporaire, restituer le bilan ou les erreurs pertinentes.
- Commencer la revue par `git diff --stat`, puis examiner les changements ciblés et les nouveaux fichiers. Éviter les sondages rapprochés. Résumer brièvement les résultats et limites. Ces économies ne réduisent jamais les vérifications nécessaires.

## Consignes à charger selon la tâche

- Avant de modifier une crate, lire son `CLAUDE.md` s’il existe et n’est pas déjà chargé. Les `AGENTS.md` sont des liens vers ces fichiers. Modifier uniquement les sources `CLAUDE.md`.
- Avant de toucher au rendu, lire `docs/developpement-interface.md` et ouvrir les maquettes pertinentes selon `docs/maquettes/README.md`. Conserver les dispositions et métriques lors d’une refonte des matières.
- Pour Smithay ou Wayland, appliquer `crates/compositor/CLAUDE.md` et vérifier la version utilisée. Lire `vendor/README.md` avant tout changement de code tiers ou de version.
- Comportement et décisions dans `docs/conception/` (specification, dock, decisions-techniques, materiel). Vérifier l’état réel dans le code. Pour les travaux restants, consulter `docs/tickets/README.md`, `docs/phase-5.md` et les audits. Commandes dans `docs/developpement.md`.

## Invariants

- Toute règle de placement est testée dans `model`, sans Wayland. Une fenêtre bord à bord par écran, dialogues flottants, barre latérale par écran hors jeu. Une appli s’ouvre sur l’écran du pointeur ou à côté du jeu, sans mémorisation implicite. Seuls les jeux ne peuvent pas changer d’écran par geste du shell.
- La souris appartient à l’application sous le pointeur. Le shell agit uniquement sur ses surfaces. Un jeu ancré garde tous les boutons, le clavier et son écran, sans décor ni interruption. Préserver affichage direct, VRR et mode silencieux.
- **Unités** : le modèle, la saisie et l'IPC travaillent en pixels logiques ; le rendu peint en pixels physiques.
- Maintenir Linux et Windows (`docs/windows.md`). Shell iced et IPC JSON par lignes. Clients HTTP dans `services`. URL fixes home.vuidart.com et foundry.vuidart.com, jetons dans le trousseau via `coquille-ui` sous Linux et dans `config.toml` sous Windows.
- Seule la crate `config` écrit `config.toml` avec `toml_edit`, commentaires préservés, verrou et écriture atomique. Le compositeur doit accepter chaque réglage de `settings` en lecture stricte. Modèle dans `config/config.toml`.

## Développement et livraison

- Rust stable (MSRV 1.89). `cargo fmt` et `cargo clippy --workspace --all-targets -- -D warnings` doivent passer sans rien signaler. Logs avec `tracing`.
- Pas de `unsafe`, sauf nécessité expliquée par un commentaire sur le bloc.
- Chaque fichier commence par un commentaire `//!` qui dit son rôle (la recherche du graphe s'en sert).
- CI locale : `scripts/ci.sh` (fmt, clippy, tests).
- **Tâche finie et CI verte : commiter sur `main`** sans attendre qu'on le demande. Ne pas pousser sans demande.
- **En fin de tâche qui touche des binaires ou des scripts : relancer `scripts/install.sh`** (il installe et met à jour tout, écran de connexion compris).
- Un ticket terminé est supprimé dans le commit qui le règle, et sa ligne est retirée de `docs/tickets/README.md`.
- Quand une décision de comportement change, mettre à jour `docs/conception/specification.md`, pas ce fichier.

## Sécurité

- Tout développer et tester d'abord en **mode imbriqué**.
- Ne jamais remplacer ma session par défaut ni toucher au gestionnaire de connexion sans me le demander.
- Pour un essai sur TTY : prévoir une sortie sûre (`Ctrl+Alt+Retour arrière`, `--exit-after`) et rappeler de garder un autre TTY ou un accès SSH.
- Ne pas installer de paquets système sans m'avoir montré la commande.
- **`sudo` est disponible sans mot de passe** (`NOPASSWD`) sur le PC de bureau : l'utiliser pour ce que la tâche demande (`scripts/install.sh`, réglages dans `/etc`). Les règles ci-dessus restent : ne pas installer de paquet sans montrer la commande, ne pas changer de gestionnaire de connexion ni de session par défaut sans accord, et dire ce qui a été écrit en root.
- La session active détient les écrans. Après modification du backend matériel, lancer `--probe` et signaler les essais impossibles.
- Ne jamais journaliser un mot de passe ni remplacer un trousseau illisible par un trousseau vide.
