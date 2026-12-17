# coquille-login

L'écran de connexion de coquille : un greeter de [greetd](https://sr.ht/~kennylevinsen/greetd/),
dessiné dans le thème de la session (maquette `docs/maquettes/connexion/`,
comportement dans `docs/conception/specification.md`, « Écran de connexion »).

greetd lance `coquille-greeter` sous l'utilisateur `greeter` ; ce script
lance `coquille --greeter`, qui lance `coquille-login`. Celui-ci demande le
mot de passe, fait démarrer la session choisie par greetd, puis se termine :
le compositeur part avec lui, en laissant les écrans dans leurs modes.

- `src/greetd.rs` : le protocole (JSON précédé de sa longueur) ;
- `src/flow.rs` : la conversation, sans entrée ni sortie, testée. PAM ne
  commence rien avant la validation (`pam_faillock`) ;
- `crates/login-core` (ré-exporté par `coquille-login`, sans dépendance GUI ni
  Wayland, partagé avec `coquille-settings`) : `sessions.rs` (sessions
  installées, coquille d'abord), `account.rs` (compte proposé et dernière
  session retenue), `autologin.rs` et le binaire `coquille-login-config`
  (connexion automatique, changée en root par `pkexec` depuis Paramètres) ;
- `src/app.rs`, `src/view.rs`, `src/service.rs` : l'écran (iced, layer-shell).

Essai sans greetd (le bon mot de passe est « coquille », le compte se
bloque après trois échecs) :

```
cargo build -p coquille -p coquille-login
mkdir -p /tmp/essai/appearance && printf 'theme = "gold"\n' > /tmp/essai/appearance/$USER.toml
target/debug/coquille --backend nested --role center --greeter \
  --config /tmp/essai/appearance/$USER.toml \
  --spawn "target/debug/coquille-login --demo --root /tmp/essai"
```

Installation : `scripts/install.sh --greeter` (voir `docs/developpement.md`).
Journaux : `/var/lib/coquille-login/log/`.
