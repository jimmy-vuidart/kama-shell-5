# 23 — Vérifier le verrouillage et la reprise sur le matériel

- **Priorité :** haute
- **Nature :** vérification
- **Zone :** `crates/compositor/src/lock.rs`, `power.rs`, rendu DRM, entrées
- **Se vérifie :** pendant une séance dédiée avec l’utilisateur, avec une sortie de secours

Le comportement est décrit dans [Verrouillage et veille sous Linux](../conception/specification.md#verrouillage-et-veille-sous-linux).

- Vérifier l’authentification avec swaylock et le retour au bureau après verrouillage et après veille.
- Vérifier la veille par le dock, par logind et par fermeture du capot sur le portable. Au réveil, essayer avec une sortie débranchée, avec des écrans initialement éteints et avec un jeu en plein écran.
- Surveiller la toute première image de chaque sortie à la reprise et vérifier que les entrées restent dirigées vers le verrouilleur. Contrôler que la politique de logind est respectée avec un écran externe et le capot fermé.
