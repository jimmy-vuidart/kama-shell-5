# 39 — Écran de connexion : greetd et `coquille-login`

- **Priorité :** haute (phase 5, étape 8)
- **Nature :** vérification
- **Zone :** nouvelle crate `crates/login`, `crates/compositor` (mode `--greeter`), `scripts/install.sh`, `config/`
- **Se vérifie :** sur le matériel, avec Jimmy
- **Maquette :** `docs/maquettes/connexion/ecran-de-connexion.html`

## Pourquoi

GDM est le dernier morceau de GNOME dans la session, et il ne suit ni le
thème ni la charte. Le 15 décembre 2026, il a ouvert son écran de connexion
10 s après l'autologin, par-dessus une session coquille en bon état (cause
non établie : `Received VT_PROCESS signal without a registered session`).
Chaque passage de main entre GDM et coquille peut aussi coûter 3 s par écran
avec le pilote NVIDIA (voir « Les écrans ne sont jamais éteints au passage
de main » dans `decisions-techniques.md`).

## Choix

**greetd** (démon Rust, PAM et logind, sans bureau) avec un greeter à nous.
greetd ne dessine rien : il lance un greeter sous l'utilisateur `greeter` et
lui parle par un socket JSON (`greetd_ipc`). Écarté : SDDM (thème QML à tenir
à part des jetons de `theme`), les greeters existants (tuigreet, regreet :
ni la charte ni le thème), un gestionnaire de connexion écrit de zéro (PAM,
logind et VT à refaire, pour rien de plus que greetd).

- **`coquille --greeter`** : le compositeur dans un mode réduit (ni dock, ni
  fenêtres d'applis, ni XWayland, ni `coquille-session.target`), qui ne lance
  que `coquille-login`. Mêmes modes d'écran que la session : aucun changement
  de mode au passage de main.
- **`coquille-login`** (iced, crates `ui` et `theme`) : l'heure, un seul
  compte (pas de liste), le mot de passe, la disposition du clavier,
  « Redémarrer » et « Éteindre » (avec confirmation). Textes en français.
- **Choix de session** : coquille par défaut, puis les sessions installées
  (GNOME, Plasma, autre), lues dans `/usr/share/wayland-sessions` et
  `/usr/share/xsessions` (`Exec`, `Name` localisé, `Hidden`/`NoDisplay`
  respectés). **Le dernier choix est mémorisé** (demande de Jimmy, le
  15 décembre 2026) et présélectionné à la connexion suivante ; il reste
  visible sur la pastille, donc rien n'est retenu à son insu. Stocké par
  utilisateur dans `/var/lib/coquille-login/` (propriété de `greeter`), écrit
  seulement après une connexion réussie ; une session disparue (paquet
  retiré) fait revenir à coquille. La connexion automatique garde sa propre
  session, réglée dans « Paramètres ». Une session X11 est lancée
  par `startx` ou équivalent, à trancher à l'implémentation.
- **Thème** : le greeter ne lit pas `~/.config`. `settings` (seul à écrire la
  configuration, via la crate `config`) dépose une copie réduite (thème,
  accent, police, disposition du clavier, modes des écrans) dans un dossier
  lisible par `greeter`, posé par `install.sh --session`.
- **Autologin** gardé : `initial_session` de greetd. L'écran ne sert qu'après
  une déconnexion, ou si l'autologin est coupé.
- **Autologin réglable dans « Paramètres »** (comme GDM dans GNOME), page
  « Utilisateurs » ou « Système » : un interrupteur « Connexion automatique »
  et la session ouverte automatiquement. `/etc/greetd/config.toml` appartient
  à root : `settings` passe par une petite action polkit (`pkexec` sur un
  assistant `coquille-login-config` qui ne sait faire que ça : activer ou
  couper `initial_session`, avec un utilisateur et une session validés),
  la demande de mot de passe étant celle de `coquille-polkit`. L'interrupteur
  reflète le fichier tel qu'il est, relu à l'ouverture de la page.
- **Transition** : après la connexion, le greeter laisse le fond du thème ; le
  splash « Éveil » de la session repart de ce fond plutôt que du noir.

## Pièges

- **`pam_faillock`** : ne créer la conversation PAM (`create_session`)
  qu'à la validation du mot de passe, comme pour l'agent polkit. Une
  conversation annulée compte comme un échec. Afficher le délai restant quand
  le compte est bloqué.
- Ne jamais journaliser le mot de passe ; `zeroize` comme dans `crates/polkit`.
- PAM de greetd : sans `pam_gnome_keyring` (le trousseau est
  `coquille-keyring`, scellé par `systemd-creds`, sans PAM).
- La copie de configuration du greeter ne contient rien de privé.

## Fait (15 décembre 2026)

- `crates/login` : `coquille-login` (écran, iced) et `coquille-login-config`
  (connexion automatique, en root par `pkexec`) ; protocole, conversation,
  sessions, compte et dernière session testés ;
- `coquille --greeter` et `--share-appearance` ; la session écrit son
  apparence dans `/var/lib/coquille-login/appearance/` (c'est le
  compositeur qui le fait, pas « Paramètres » : le dock change aussi le
  thème) ;
- « Paramètres », page Système, « Écran de connexion » : interrupteur et
  session ouverte ;
- `scripts/coquille-greeter`, `config/greetd.toml`,
  `config/org.coquille.login.policy`, `scripts/install.sh --greeter` ;
- spécification (« Écran de connexion »), décision technique,
  `docs/developpement.md`, `crates/login/README.md`.

Vérifié en imbriqué avec le faux greetd (`--demo`) : les trois thèmes,
l'erreur de mot de passe, le menu des sessions. **Pas exercé** : greetd
réel, PAM, `pam_faillock`, `pkexec`, le passage de main sur le matériel,
une session X11.

## À vérifier avec Jimmy

1. `sudo pacman -S greetd`, puis `scripts/install.sh --greeter` ;
2. avec un TTY de secours ou SSH : `sudo systemctl disable gdm && sudo
   systemctl enable greetd`, redémarrer ;
3. connexion par mot de passe, mauvais mot de passe, choix de GNOME puis
   retour à coquille (dernier choix retenu), Redémarrer/Éteindre ;
4. connexion automatique depuis Paramètres, activée puis coupée ;
5. passage de main sans écran noir ni `Flip event timeout` (`journalctl -k`) ;
6. retour arrière si besoin : `sudo systemctl disable greetd && sudo
   systemctl enable gdm`.

Ensuite : retrait de GDM, puis inventaire du reste de GNOME (applis gardées
au choix de Jimmy).

Pas fait : l'avertissement « Verrouillage des majuscules » de la maquette
(iced ne dit pas l'état de la touche).
