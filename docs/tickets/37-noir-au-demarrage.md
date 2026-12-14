# 37 — Neuf secondes de noir entre l'écran de connexion et le bureau

- **Priorité :** haute
- **Nature :** bug, performance
- **Zone :** `crates/compositor/src/backend/udev.rs` (`init`, `prepare`), `crates/compositor/src/startup.rs`
- **État :** écrans ni éteints au démarrage ni à la sortie ; reste une attente de 3 s quand DP-3 change de mode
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
  - la durée de chaque étape : `DRM device set up`,
    `EGL renderer created`, `shaders compiled`, `screen … lit`,
    `applications listed`, `fonts loaded`, `wallpapers loaded`,
    `compositor state built` ;
  - les jalons : `first frame shown on …`, `coquille-dock created on …`,
    `coquille-home created on …`.

  Mesures en imbriqué, build de production, un écran : polices 0,38 s, fond
  d'écran 0,33 s, état complet 0,75 s, tout sur le fil principal, avant la
  première image. À relever sur le matériel avec trois écrans.

## Relevé du 14 décembre au soir (2 reconnexions et un redémarrage)

Heures en UTC.

| Connexion | Session ouverte | Délais dépassés (noyau) | Cible `coquille-session` atteinte | Délai |
|---|---|---|---|---|
| 1, depuis GDM, après 12 s sur l'écran de connexion | 21:22:53,46 | heads 0, 1, 2 à 22:57, 23:00, 23:03 | 21:23:04,13 | **≈ 10,7 s** |
| 2, depuis GDM, après 3 s sur l'écran de connexion | 21:23:15,16 | aucun | 21:23:16,15 | 1,0 s (`DRM device set up, screens turned off` : 88 ms) |
| 3, connexion automatique après redémarrage | 21:24:15,4 | aucun | — | première image à 1,16 s (81 ms pour l'extinction) |

Le journal de la connexion 1 a été écrasé : `coquille-session` ne garde que
la session précédente. Mais les trois délais tombent entre l'ouverture de la
session et la cible que coquille atteint juste après sa première image. Seul
coquille envoie des changements à l'affichage dans cette fenêtre. Les fins
d'image en retard arrivent toutes ensemble à 21:23:03,08, juste après le
dernier délai (`WARNING … nv_flip == NULL`).

Le défaut reste intermittent : 1 connexion sur 3 ce soir. Dans la journée,
le noyau a relevé de tels délais à 8 h 35, 9 h 34, 11 h 34, 17 h 47, 17 h 48
(la vidéo), 19 h 22, 20 h 10 et 22 h 22 (heure locale). Parfois pour un seul écran
(3 s), parfois pour les trois (9 s). Rien ne distingue encore une connexion
lente d'une rapide. La durée passée sur l'écran de connexion (12 s contre
3 s) est un indice, pas une preuve.

## Essai en cours

`prepare` crée maintenant le périphérique sans éteindre les écrans
(`DrmDevice::new(fd, false)`). Chaque écran garde le CRTC que GDM lui a
donné : le scanner de Smithay le reprend. Le premier changement envoyé au
pilote est donc l'allumage de l'écran par `light`, souvent dans le mode que
GDM utilisait déjà. Le retour depuis un autre terminal virtuel faisait déjà
ainsi (`activate(false)` dans `session_event`).

Vérifié seulement avec `--probe` : le matériel ne peut être exercé que par
Jimmy.

## Relevé avec l'essai (14 décembre, 22 h 31 → 22 h 34, heure locale)

Cinq connexions depuis GDM :

- quatre rapides : environ 1 s ;
- une lente, de **3 s** au lieu de 9. Tout le retard est dans `screen DP-3
  lit` (3135 ms, délai dépassé sur le head 0). Les deux autres écrans sont
  allumés en 1 ms.

DP-3 est le seul écran dont coquille change le mode (`Setting new mode`).
GDM le laisse probablement à une autre fréquence que 120 Hz. Les autres
écrans gardent leur mode : ils n'ont pas de changement de mode à attendre.
L'attente tombe pendant le test du nouveau mode (`TEST_ONLY`), pas pendant
un envoi réel.

Trois des quatre **déconnexions** ont aussi dépassé des délais (3 s, une
fois 6 s). Exemple à 22 h 33 : coquille écrit `stopped` à 56,89 s, le noyau
signale le délai à 00,09 s, puis la session se ferme. C'est la remise à zéro
des écrans que Smithay fait en détruisant les surfaces.

Lecture actuelle : à chaque passage d'un compositeur à l'autre, le pilote
(nvidia 620.85.02) garde parfois sur un head une fin d'image qui n'arrive
jamais. Le premier changement de mode sur ce head attend 3 s, quel que
soit le compositeur qui l'envoie. Les fins d'image perdues finissent par
arriver toutes ensemble, et le pilote lève alors `nv_flip == NULL`.
Coquille ne peut pas supprimer cette attente. Il peut seulement éviter les
changements de mode inutiles.

## Deuxième essai en cours

À la sortie, coquille laisse les écrans tels quels (`Udev::leave_screens`,
appelé après la boucle principale) au lieu de les éteindre. GDM ou la
console les reprennent de toute façon.

## À faire avec Jimmy

1. Refaire 4 ou 5 déconnexions et reconnexions, puis relever
   `journalctl -k -b | grep "Flip event timeout"`. Regarder si le délai de
   la déconnexion disparaît ou passe au démarrage de GDM.
2. **Fait le 14 décembre, avec l'accord de Jimmy.** GDM utilise maintenant
   les mêmes modes que coquille : `~/.config/monitors.xml` a été copié,
   sans `<ratemode>variable</ratemode>`, dans
   `/var/lib/gdm/seat0/config/monitors.xml` (propriétaire 60581:nobody,
   comme le dossier). Coquille démarre sans VRR, d'où le retrait de cette
   ligne. Pour revenir en arrière :
   `sudo rm /var/lib/gdm/seat0/config/monitors.xml`. Si l'écran de
   connexion ignore le fichier (utilisateur dynamique de GDM), l'autre
   emplacement possible est `/etc/xdg/monitors.xml`.
3. Regarder s'il reste un curseur de GDM figé sur un écran où le pointeur
   de coquille n'est pas encore passé.
4. En dernier recours, signaler le défaut à NVIDIA : fins d'image perdues
   au changement de maître DRM, `WARNING nv_flip == NULL`.

## Relevé après la configuration de GDM (14 décembre, 22 h 40 → 22 h 42)

- **Connexions depuis GDM** (22:40:58, 22:41:05) : tous les écrans
  s'allument en 1 ms, sans changement de mode. Moins d'une seconde
  jusqu'au bureau.
- **Déconnexions avec le nouveau binaire** (22:41:02, 22:41:11) : plus
  aucun délai dépassé.
- **Démarrage de GDM** à 22:40:44 : 9 s de délais (heads ×3) avant
  `Registering display with GDM`, contre 1,2 s auparavant. Mais la session
  quittée juste avant tournait encore avec l'ancien binaire, qui avait
  éteint les écrans en quittant (délai à 22:40:44,3). Un seul cas : à
  refaire. Les deux déconnexions suivantes n'ont pas relancé l'écran de
  connexion, car elles ont eu lieu moins de 10 s après la connexion : GDM
  avait gardé le précédent.
- **Après le redémarrage** (connexion automatique, sans écran de
  connexion) : 3 s sur DP-3, `Setting new mode`. Le mode venait de
  Plymouth et de la console (`quiet splash`), pas de GDM.

## À faire avec Jimmy (suite)

1. Mesurer le démarrage de GDM avec le nouveau binaire. Se connecter,
   attendre au moins 15 s (que GDM arrête son écran de connexion), se
   déconnecter. Recommencer deux ou trois fois, puis relever :

   ```sh
   journalctl -b -o short-precise | grep -E "Flip event timeout|gnome-shell\[[0-9]+\]: (Running GNOME|Registering display)"
   ```

2. Démarrage de la machine : donner à la console le mode de coquille
   (`video=DP-3:3440x1440@120` sur la ligne de commande du noyau, dans
   Limine). Cela touche au chargeur de démarrage : **seulement avec
   l'accord de Jimmy**.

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
