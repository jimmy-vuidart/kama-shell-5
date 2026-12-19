# coquille-settings

L'écran « Paramètres » de coquille : une fenêtre ordinaire (pas un panneau),
que le compositeur ouvre sur tout son écran comme n'importe quelle appli.

Elle règle `~/.config/coquille/config.toml`. Chaque changement est **écrit
aussitôt**, puis le compositeur relit le fichier, applique ce qui peut
changer en cours de session et prévient le dock : il n'y a pas de bouton
« Appliquer ».

## Lancer

Dans coquille, par le bouton aux curseurs du centre de contrôle du dock (à
côté de la déconnexion), ou depuis le lanceur une fois installé.

À la main, en imbriqué, sur un fichier d'essai :

```bash
cargo build -p coquille -p coquille-dock -p coquille-settings
```

```bash
cp config/config.toml /tmp/essai.toml
```

```bash
target/debug/coquille --role left --config /tmp/essai.toml --spawn "$PWD/target/debug/coquille-dock --backends compositor --config /tmp/essai.toml" --spawn "$PWD/target/debug/coquille-settings --config /tmp/essai.toml"
```

Sans `--config`, les trois programmes lisent et écrivent le vrai fichier.

| Option | Effet |
|---|---|
| `--config FICHIER` | Fichier de configuration (défaut : `~/.config/coquille/config.toml`). |
| `--page PAGE` | Page d'ouverture : `appearance`, `wallpaper`, `screens`, `audio`, `game`, `mouse`, `shortcuts`, `default-apps`, `startup`, `external-services`, `system`. |

## Les pages

| Page | Réglages | Prend effet |
|---|---|---|
| Apparence | thème clair, sombre ou or métallique, couleur d'accent (celle du thème, huit pastilles, ou `#rrggbb` saisi ; grisée en or, qui impose la sienne) | aussitôt |
| | côté de la barre latérale de chaque écran : à gauche ou à droite | aussitôt |
| Fond d'écran | définition du fond « verre » des écrans 16:9 (automatique, 1080p, 4K), mode d'affichage, image personnalisée (rétablir le fond par défaut) | aussitôt |
| Écrans | connecteur de chaque écran | aussitôt |
| | mise à l'échelle de chaque écran, de 100 % à 300 % par pas de 25 % | aussitôt (applis X11 : **au prochain démarrage**) |
| Audio | noms personnalisés et visibilité des sorties audio (`pactl` chargé en arrière-plan) | aussitôt |
| Mode jeu | affichage direct, fréquence variable | aussitôt |
| Souris et pavé | vitesse du pointeur, profil d'accélération, défilement naturel, inversion des boutons | aussitôt |
| | pavé tactile (s'il y en a un, ou hors de coquille) : toucher pour cliquer, toucher puis glisser, clic droit à deux doigts ou dans le coin, défilement naturel, coupure pendant la frappe, vitesse | aussitôt |
| Raccourcis clavier | raccourcis clavier et gestes du shell | lecture seule |
| Applications par défaut | navigateur, messagerie, éditeur, gestionnaire de fichiers, terminal, etc. (`mimeapps.list`, chargé en arrière-plan) | aussitôt |
| Démarrage (Linux) | ce qui se lance tout seul : applications (`autostart` XDG, avec les règles du générateur de systemd), composants de coquille, unités systemd activées de la session et du système (`startup.rs`, chargé à l'ouverture de la page) | lecture seule |
| Services externes | clés d'accès des cartes « Vie quotidienne » (Kama-Home) et « Tâches des projets » (Kama-Foundry) du lanceur — stockées dans `coquille-keyring` sous Linux (bandeau d'erreur si le trousseau est injoignable, sans repli en clair) et dans `[spatial]` de `config.toml` sous Windows | aussitôt |
| Système | disposition et variante du clavier, terminal, connexion automatique (`coquille-login-core` / `pkexec`) | aussitôt |
| | applications X11 (XWayland) | **au prochain démarrage** |

- Dans coquille, la page « Écrans » ne montre que les écrans
  présents (un seul s'appelle « Écran ») ; hors de coquille, les trois.
- Donner à un écran le connecteur d'un autre **échange** les deux : deux
  écrans ne partagent jamais un connecteur.
- En imbriqué, les écrans sont simulés et leurs noms ne sont pas des
  connecteurs : la liste est remplacée par « Écrans simulés ».
- Lancée hors de coquille (pas de `COQUILLE_SOCKET`), la fenêtre règle le
  fichier ; tout s'applique au prochain démarrage.
- Les favoris ne sont pas ici : ils se règlent à la souris, dans la barre
  latérale.

## Le fichier

L'écriture est faite par la crate `coquille-config`, comme pour le dock :

- seule la ligne concernée change, les commentaires restent ;
- un réglage que le fichier ne fait que suggérer en commentaire
  (`# vrr = true`) est activé sur place, sous son explication ;
- revenir à une valeur par défaut (« Celle du thème », « Celle du système »,
  « Automatique ») retire la ligne ;
- un fichier qui n'est pas du TOML valide n'est jamais réécrit : un bandeau
  le dit, rien n'est enregistré tant qu'il n'est pas corrigé.

## Comment c'est fait

- `model.rs` : ce que l'écran propose, sans interface et testé — les pages,
  les lignes de chaque liste (dispositions lues dans
  `/usr/share/X11/xkb/rules/evdev.lst`, terminaux trouvés dans le `PATH`),
  le dessin des trois écrans.
- `app.rs` : l'état et ce qui le change ; `view.rs` : les vues, avec iced.
- `coquille-login-core` : lecture des comptes, sessions installées et configuration de la connexion automatique (sans dépendance Wayland ni `iced_layershell`, compatible Windows).
- Couleurs, police, lien au compositeur et accès aux secrets (`secrets`) viennent de `coquille-ui`, comme
  pour le dock : la fenêtre suit le thème et l'accent en cours.

## Limites

- Les dispositions du clavier portent leur nom anglais, celui de XKB.
- La disposition donnée à coquille par `--keyboard-layout` l'emporte sur le
  fichier.
