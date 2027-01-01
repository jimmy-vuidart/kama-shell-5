# Compositeur Wayland

- `compositor` (binaire `coquille`) : Smithay, rendu GLES, entrées, décorations, mode jeu. Les décisions pures du mode jeu sont dans `game.rs`, testées.
- Les API de Smithay et des crates Wayland changent vite : **vérifier la documentation de la version réellement utilisée** (`cargo doc -p smithay`, exemples `anvil`/`smallvil` dans `~/.cargo/git/checkouts/smithay-*/`), jamais de mémoire.
- **GL brut dans le rendu** : ne jamais rebrancher le framebuffer 0 (il n'existe pas sur GBM). Lire la cible courante au début et tout remettre à la fin. Placer d'après `gl_FragCoord` et la projection, jamais en devinant le sens vertical. Donner `TEXTURE_MIN_FILTER` à toute texture créée.
- **Caches de rendu par vue** (`render/per_view.rs`) : sur le matériel, chaque écran est dessiné à part.
- **Smithay** : ne jamais appeler `pointer.unset_grab` depuis un gestionnaire de requête client ni depuis le gestionnaire `lock` (le compositeur se bloque ; différer avec `insert_idle`). Après `set_randr_primary_output`, envoyer tout de suite une autre requête X11 (voir `xwayland_ready`).
- **Thème des applis et appels D-Bus** : jamais sur le fil du compositeur (`gsettings` peut bloquer).
- **Je ne peux pas tester le backend matériel** : la session en cours possède les écrans. Sans l'utilisateur, seuls le mode imbriqué et `--probe` (à lancer après tout changement du backend matériel) sont vérifiables. Le dire quand une modification n'a pas pu être exercée.
