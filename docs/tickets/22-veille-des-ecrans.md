# 22 — Veille des écrans : à essayer sur le matériel

- **Priorité :** haute
- **Nature :** vérification
- **Zone :** `crates/compositor/src/idle.rs`, `backend/udev.rs`, `crates/config`, `crates/settings`
- **Se vérifie :** protocoles en imbriqué, extinction sur le matériel

## Fait

- Protocoles `ext-idle-notify-v1` et `zwp_idle_inhibit_manager_v1` : une
  vidéo qui le demande, ou un jeu ancré, empêche la veille ;
- logique pure dans `IdleTracker` (`idle.rs`), testée : délai, inhibition,
  sommeil, réveil ;
- après `[idle] screen_off_secs` (600 s par défaut, 0 désactive), les écrans
  s'éteignent (`DrmCompositor::clear`) ; la première entrée les rallume et
  n'atteint pas les applis (une touche ou un clic à l'aveugle ne fait rien,
  son relâchement non plus). `wake_on_motion = false` : la souris qui bouge
  ne les rallume pas ;
- au réveil, les connecteurs sont relus : un écran qui s'est déconnecté en
  dormant est rallumé (ticket 03) ;
- réglage relu à chaud ; section « Énergie » dans « Paramètres ».

Vérifié en imbriqué : protocoles annoncés, cycle sommeil / réveil du
minuteur. L'extinction elle-même n'existe que sur le matériel.

## À vérifier

- les trois écrans de la NVIDIA (et l'`eDP` du portable) s'éteignent après
  le délai et se rallument proprement, avec `wake_on_motion` à `true` et à
  `false` ;
- une vidéo (navigateur, mpv) et un jeu ancré empêchent l'extinction ;
- changement de terminal virtuel et ouverture du capot pendant la veille.
