# 35 — Démarrage de la session : à essayer depuis l'écran de connexion

- **Priorité :** haute
- **Nature :** vérification
- **Zone :** `crates/compositor/src/session.rs`, `scripts/coquille-session`, `config/coquille-session.target`, `config/coquille-portals.conf`, `scripts/install.sh`
- **Se vérifie :** dans la vraie session, ouverte depuis l'écran de connexion

## Fait

- `config/coquille-session.target` (`BindsTo=graphical-session.target`,
  `Wants=xdg-desktop-autostart.target`), installé dans
  `~/.config/systemd/user/` ;
- avec `--export-environment`, le compositeur exporte l'environnement
  (`dbus-update-activation-environment --systemd`, repli sur
  `systemctl --user set-environment`), démarre la cible sans attendre, puis à
  la sortie (même sur panique) l'arrête et retire les variables de la
  session de `systemd --user` (`session.rs`, testé) ;
- `coquille-session` arrête une cible restée d'une session coupée net ;
- `coquille-clip-persist.service` garde le presse-papiers après la fermeture
  de l'appli source, sauté sans `wl-clip-persist` (non installé ici) ;
- `coquille-portals.conf` : `default=gtk` pour les portails non nommés.

Vérifié : tests, `systemd-analyze --user verify`, installation et
désinstallation dans un dossier d'essai.

## À vérifier

- à la connexion, `graphical-session.target` et les entrées de démarrage
  automatique partent, et s'arrêtent à la déconnexion ;
- relever avec Jimmy les entrées de `/etc/xdg/autostart` et
  `~/.config/autostart` qui ne devraient pas partir (composants KDE ou GNOME
  sans `OnlyShowIn`) ;
- portails de Firefox et des Flatpak ;
- `wl-clip-persist`, une fois installé.
