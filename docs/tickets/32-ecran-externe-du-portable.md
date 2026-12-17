# 32 — Un écran externe branché au portable

- **Priorité :** faible
- **Nature :** évolution
- **Zone :** `backend/udev.rs`, `outputs.rs`, `input.rs` (capot)
- **Se vérifie :** sur le portable
- **Certitude :** absence lue dans le code

## Constat

La reconnexion d'un écran **connu** qui s'éteint puis se rallume est déjà implémentée (`backend/hotplug.rs`, ticket 03, en attente de vérification matériel). En revanche, un **nouvel** écran externe branché au portable en cours de session n'apparaît pas (`Desk::add_output`/`remove_output` existent désormais dans `coquille-model` depuis `bac0913`, mais ne sont pas encore câblés dans le compositeur) ; fermer le capot avec un écran externe laisse l'écran intégré allumé (logind ne met pas en veille quand la machine est « dockée », `HandleLidSwitchDocked=ignore`).

## Piste

1. Le branchement à chaud du ticket 03 d'abord.
2. Capot fermé et écran externe présent : éteindre l'`eDP` (DPMS) et le
   retirer du bureau comme un écran débranché ; le rallumer à l'ouverture.
3. Les rôles : l'écran externe le plus large devient-il le centre, et
   l'`eDP` un côté ? À décider avec Jimmy.

## Terminé quand

Brancher un écran l'ajoute, fermer le capot éteint l'écran intégré sans
mettre la machine en veille, et le rouvrir le rend.

## Liens

- Dépend de : 03.
