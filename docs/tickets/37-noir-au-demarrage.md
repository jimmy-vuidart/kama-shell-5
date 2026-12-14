# 37 — Neuf secondes de noir entre l'écran de connexion et le bureau

- **Priorité :** haute
- **Nature :** bug, performance
- **Zone :** `crates/compositor/src/backend/udev.rs` (`init`, `prepare`), `crates/compositor/src/startup.rs`
- **Se vérifie :** dans la vraie session, ouverte depuis GDM, **plusieurs fois** (le défaut est intermittent)

## Constat (session du 14 décembre 2026, 17:48, filmée)

| Vidéo | Heure | À l'écran | Journaux |
|---|---|---|---|
| 0–1,5 s | 48:43 | GDM | mot de passe |
| 1,5–11,7 s | 48:45 → 48:54 | noir, puis « Entrée en économiseur d'énergie » du moniteur | coquille démarre à 45,26 ; `DrmDevice initializing` → `EGL Initialized` : **9,2 s** |
| 11,7 s | 48:54,65 | le fond d'écran seul, d'un coup | changement de mode, première image |
| ~12,2 s | 48:55,3 | barre et lanceur, d'un coup | le dock se connecte |

Le noyau dit pourquoi : `nvidia-drm: Flip event timeout on head 0`, puis
`head 1`, puis `head 2`, à 48:48,4, 48:51,4 et 48:54,4. C'est 3 s par écran,
dans `nv_drm_atomic_commit`. Le seul envoi au pilote de cette fenêtre est
celui de `DrmDevice::new(fd, true)` (`prepare`), qui éteint tous les écrans
avant de les rallumer. Le pilote attend des fins d'image qui ne viennent pas.
Juste après, `__nv_drm_handle_flip_event` lève un `WARNING` : une fin d'image
arrive alors que personne ne l'attend plus.

Lors de la session précédente (17:47:33), la même étape a pris **0,1 s**,
sans aucun délai dépassé. Ce n'est donc pas une lenteur fixe.

Ce qui **n'explique pas** la différence :

- `Unable to become drm master, assuming unprivileged mode` : présent dans
  les deux sessions, et même avec `--probe`. C'est normal sous logind, qui
  détient le descripteur.
- La durée de vie du greeter : dans les deux cas, GDM l'arrête environ 11 s
  après l'ouverture de la session.

## Fait

- Démarrage chronométré (`startup.rs`, lignes `startup:` de `session.log`) :
  - la session est-elle active au moment de prendre le siège (`seat taken active=…`) ;
  - la durée de chaque étape : `DRM device set up, screens turned off`,
    `EGL renderer created`, `shaders compiled`, `screen … lit`,
    `applications listed`, `fonts loaded`, `wallpapers loaded`,
    `compositor state built` ;
  - les jalons : `first frame shown on …`, `coquille-dock created on …`,
    `coquille-home created on …`.

  Mesures en imbriqué, build de production, un écran : polices 0,38 s, fond
  d'écran 0,33 s, état complet 0,75 s, tout sur le fil principal, avant la
  première image. À relever sur le matériel avec trois écrans.

## À faire avec Jimmy

1. Se déconnecter et se reconnecter depuis GDM 4 ou 5 fois, en variant le
   rythme (taper vite, attendre sur l'écran de connexion), puis relever :

   ```sh
   grep -a "startup:\|seat taken" ~/.local/state/coquille/session.log
   journalctl -k -b | grep "Flip event timeout"
   ```

   On saura si les 9 s sont toujours dans `DRM device set up, screens
   turned off`, et ce qui distingue une connexion lente d'une rapide.
2. Si c'est bien l'extinction initiale : essayer `DrmDevice::new(fd, false)`,
   qui garde les écrans tels que GDM les laisse jusqu'au premier changement
   de mode. Le retour depuis un autre terminal virtuel fait déjà ainsi
   (`activate(false)` dans `session_event`). À vérifier : le changement de
   mode de `light` ne retombe pas dans la même attente, et aucun reste de
   l'écran de connexion (curseur, plan superposé) ne subsiste.
3. Sinon, chercher côté pilote (version de `nvidia-drm`, `modeset=1`,
   `fbdev=1`) et comparer avec un autre compositeur lancé depuis GDM.

## Remarques

- Les lignes `New device` de libinput arrivent plusieurs secondes après le
  démarrage (2,1 s ou 5,8 s). La source libinput de Smithay est en mode
  « Level » : les ajouts mis en file par `udev_assign_seat` ne sont lus
  qu'au premier vrai événement d'entrée. Les périphériques sont donc pris en
  compte **au premier geste** : la souris n'est pas morte, seul le journal
  le laisse croire. Pas urgent ; à corriger si un réglage de périphérique
  doit être en place avant le premier geste.
- La première image attend aussi le chargement des polices et des fonds
  d'écran (environ 0,75 s mesurés en imbriqué). Le splash du ticket 38 les
  sortira du chemin de la première image.
