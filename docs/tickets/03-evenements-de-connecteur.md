# 03 — Écran éteint puis rallumé : à essayer sur le matériel

- **Priorité :** haute
- **Nature :** vérification
- **Zone :** `crates/compositor/src/backend/udev.rs`, `backend/hotplug.rs`
- **Se vérifie :** sur le matériel seulement

## Fait

Le backend écoute udev (`UdevBackend`) et garde son `DrmScanner`. Quand un
connecteur connu se débranche (un écran DisplayPort éteint par son bouton),
sa surface DRM est rendue (CRTC et plans libérés, image en attente oubliée),
ses minuteurs sont arrêtés et il n'est plus dessiné ; ses fenêtres, sa place
dans le modèle et sa sortie Wayland restent. Rebranché, il retrouve son
CRTC, son mode et ses plans, le VRR et l'affichage direct sont réévalués, et
il est redessiné en entier ; un échec du réglage de mode est retenté trois
fois, à 500 ms d'intervalle. Les connecteurs inconnus sont ignorés (le
branchement d'un nouvel écran reste le ticket 32). Les connecteurs sont aussi
relus au retour d'un autre terminal virtuel et au réveil des écrans (ticket
22). Décisions pures dans `backend/hotplug.rs`, testées.

## À vérifier

Dans la vraie session, éteindre chaque écran DisplayPort une dizaine de
secondes par son bouton, puis le rallumer :

- `session.log` dit `screen disconnected: pausing output rendering`, puis
  `screen reconnected: mode restored`, sans série de `cannot draw a frame` ;
- l'écran revient avec ses fenêtres à leur place ;
- un changement de terminal virtuel pendant que l'écran est éteint, puis le
  retour, se passent bien.
