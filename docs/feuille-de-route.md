# Feuille de route

- **Phase 0 — Socle** : workspace, crate `model` avec types et tests (écrans, fenêtres, règles de placement), CI locale (`fmt`, `clippy`, `test`).
- **Phase 1 — Compositeur imbriqué** : backend **winit** (fenêtre dans ma session actuelle), xdg-shell, une sortie simulée, fenêtres sur tout l'écran, décorations serveur, focus. Test avec `foot` ou `alacritty`.
- **Phase 2 — Trois écrans réels** : backend **udev** (DRM/KMS, GBM, libinput, libseat), trois sorties dont le 21:9 central, une fenêtre qui change d'écran (barre latérale, glisser la barre de titre), dialogues flottants.
- **Phase 3 — Jeu** : XWayland, détection du plein écran, écran ancré, direct scanout, VRR, pointer-constraints, relative-pointer.
- **Phase 4 — Shell** : le **dock** (barre latérale de chaque écran, lanceur, centre de contrôle, mixeur), son intégration à la session et l'écran « Paramètres ». Terminée ; ses restes sont des tickets (26 à 29), les notifications passent à la phase 5.
- **Phase 5 — Session autonome** : coquille sera le seul bureau installé. Reconstruire ce que Plasma ou GNOME fournissent encore : notifications, agent polkit, portails et démarrage automatique, veille et verrouillage, capture pour le partage d'écran, thème des applis, touches multimédia, écran de connexion (`coquille-login`), pont des icônes X11, ainsi que le trousseau (`coquille-keyring`) et le gestionnaire/sélecteur de fichiers (`coquille-files`). Détail et ordre dans [`phase-5.md`](phase-5.md).
- **En parallèle — Compagnon Windows** : portage Windows 11 maintenu (`crates/win`, `dock`, `settings`, `apps`, `coquille-login-core`). Voir [`windows.md`](windows.md).
- **Plus tard** : calque par-dessus le jeu (performances, son par appli, capture), vignettes vivantes.

Les restes de chaque phase terminée sont des [tickets](tickets/README.md) ; ce qui est fait, phase par phase, est dans [`etat.md`](etat.md).
