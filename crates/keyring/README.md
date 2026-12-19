# coquille-keyring

Le trousseau de la session coquille : il sert `org.freedesktop.secrets` (le
Secret Service de freedesktop, que libsecret, Chrome, les applis Electron, `gh`
ou JetBrains utilisent) et le portail `org.freedesktop.impl.portal.Secret`
(un secret par appli Flatpak).

Il est toujours ouvert et ne demande jamais rien. Sous Linux, il stocke aussi les
jetons API Kama-Home et Kama-Foundry utilisés par le dock et Paramètres
(`application = "coquille"`, `service = "tasks" | "foundry"`). Ses secrets sont
dans `~/.local/state/coquille/keyring.bin`, chiffrés en AES-256-GCM ; la clé est
scellée dans `keyring.key` par `systemd-creds --user` (TPM2 et clé de la
machine) et écrite atomiquement en `0600`. Un verrou exclusif (`keyring.lock`)
empêche deux instances concurrentes d'écraser le fichier ; toute mutation est
effectuée sur un clone avec retour arrière en cas d'échec de sauvegarde (et les
mutations limitées à la collection éphémère `session` n'écrivent pas sur
disque) ; les clés, textes en clair et secrets DH sont effacés de la mémoire
(`zeroize`). Chaque opération vérifie le propriétaire de la session D-Bus
(`Session.owner`), et le portail vérifie l'appelant `org.freedesktop.portal.Desktop`.
Une clé perdue ou fausse le fait refuser de démarrer, sans toucher au fichier.

`coquille-session` le fait lancer par D-Bus avant le compositeur (session
ouverte depuis l'écran de connexion seulement) et il s'arrête avec lui. Un
fichier de service dans `$XDG_RUNTIME_DIR/dbus-1/services/` passe devant celui
de gnome-keyring, qui sinon prendrait le nom en premier. Son journal :
`~/.local/state/coquille/keyring.log`.

## L'essayer sans toucher au trousseau de la session

Sur un bus D-Bus à part, avec une clé brute plutôt que scellée :

```sh
cargo build -p coquille-keyring
dbus-run-session -- sh -c '
  target/debug/coquille-keyring --state-dir /tmp/essai --key-file /tmp/essai.key &
  sleep 0.5
  printf secret | secret-tool store --label=Essai service essai
  secret-tool lookup service essai'
```

Sans `--key-file`, la clé est scellée par le TPM dans le dossier donné.

Options :

- `--state-dir DOSSIER` : où garder le trousseau (défaut `~/.local/state/coquille`) ;
- `--key-file FICHIER` : une clé brute de 32 octets, créée si elle manque (essais seulement) ;
- `--until PID` : s'arrêter quand ce processus se termine.

`RUST_LOG=coquille_keyring=debug` montre les sessions ouvertes et les éléments
enregistrés (jamais les secrets).

## Ce qui n'est pas fait

Pas de verrouillage ni d'invite (choix voulu), pas de reprise de gnome-keyring
ou de KWallet, pas d'agent SSH, pas des interfaces propres à gnome-keyring
(Seahorse).
