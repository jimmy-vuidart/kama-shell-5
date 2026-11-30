# coquille-files

Gestionnaire de fichiers natif et sélecteur de fichiers système (**portail XDG `FileChooser`**) de coquille, écrit en Rust pur avec `iced` et `zbus`, sans aucune dépendance à GTK, Qt, GNOME, KDE ou GVfs.

## Fonctionnalités

- **Ergonomie Nautilus** : barre latérale en verre à 3 sections (emplacements spéciaux, dossiers XDG / signets, volumes locaux & réseau/cloud), historique Précédent/Suivant (y compris boutons latéraux de la souris), fil d'Ariane cliquable avec édition directe (`Ctrl+L`), vue Liste et vue Grille, onglets internes (masqués tant qu'un seul onglet est ouvert, `Ctrl+T` / clic milieu), recherche filtrante + récursive (`Ctrl+F`).
- **Groupement façon Explorateur Windows / Dolphin** : grouper par *Aucun*, *Date de modification*, *Type (Catégorie)* (« Code et texte » et « Autres » y sont séparés par extension), *Nom (Tranches A–Z)*, *Taille* ou *Extension*, dans les deux vues (Liste et Grille), avec groupes repliables, sélection par groupe en cliquant sur le compteur, et préférences mémorisées par dossier dans `~/.local/state/coquille/files-state.json`.
- **Volumes & montages sans GVfs** : lit `/etc/fstab` (`x-gvfs-show`, `x-gvfs-name`), `/proc/self/mountinfo` et `org.freedesktop.UDisks2` sur D-Bus (`zbus`) pour afficher, monter et éjecter les disques, partages réseau (NFS, SMB/CIFS, SSHFS) et montages cloud (`rclone`).
- **Opérations & presse-papiers Wayland** : copier/couper/coller inter-applis (`text/uri-list` et `x-special/gnome-copied-files` via `wl-copy`/`wl-paste`), glisser-déposer dans les deux sens (vers les autres applis par le compositeur ; depuis elles par un `wl_data_device` propre, winit n'en gérant pas sous Wayland : dans le dossier, l'onglet, le signet ou la corbeille sous le pointeur, sinon dans le dossier ouvert ; copie, ou déplacement si la source ne permet que lui), corbeille FreeDesktop complète (`~/.local/share/Trash`), compression/extraction d'archives (`bsdtar`), « Ouvrir dans le terminal » (lit `config.toml`), Favoris (`☆ / ★`), Récents (`recently-used.xbel`), Propriétés avec bit exécutable.
- **Portail XDG `FileChooser`** : `coquille-files --portal` sert `org.freedesktop.impl.portal.FileChooser` (`OpenFile`, `SaveFile`, `SaveFiles`) et ouvre la même interface en mode dialogue modal.

## Lancer

```bash
# Gestionnaire de fichiers
cargo run -p coquille-files -- ~/Téléchargements

# Dans coquille en imbriqué (avec verre flouté)
cargo build -p coquille -p coquille-files
target/debug/coquille --role center --spawn "$PWD/target/debug/coquille-files"

# Service portail XDG FileChooser
target/debug/coquille-files --portal
```
