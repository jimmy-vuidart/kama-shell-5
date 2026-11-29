# 23 — Verrouillage de la session : à essayer avec un vrai locker

- **Priorité :** haute
- **Nature :** vérification
- **Zone :** `crates/compositor/src/lock.rs`, rendu, entrées, `crates/dock`
- **Se vérifie :** en imbriqué (avec hyprlock ou swaylock), puis sur le matériel

## Fait

- `ext-session-lock-v1` (`lock.rs`, machine d'états pure testée) : pendant
  le verrouillage, chaque écran ne montre que la surface du locker (noir tant
  qu'elle n'est pas prête) et le curseur ; ni fenêtres, ni panneaux, ni flou,
  ni affichage direct, ni VRR. Clavier et pointeur ne vont qu'au locker ;
  seuls passent `Ctrl+Alt+F1…F12`, `Mod+L` et les touches du son, des
  lecteurs et de la luminosité ;
- `locked` n'est envoyé qu'une fois que chaque écran visible a montré une
  image noire (un écran éteint ou débranché ne compte pas) ;
- un locker qui meurt sans déverrouiller laisse la session verrouillée
  (écrans noirs) : `Mod+L` en lance un autre ;
- `Mod+L`, commande `lock` du canal du shell, bouton « Verrouiller » du dock ;
  `lock_command` dans `config.toml`, sinon hyprlock puis swaylock ;
- « Mettre en veille » demande d'abord le verrouillage, puis attend 200 ms.

## À vérifier

Aucun locker n'était installé : rien n'a été essayé de bout en bout.

- en imbriqué, avec hyprlock ou swaylock : verrouiller, saisir au clavier,
  déverrouiller ; tuer le locker (la session doit rester noire), `Mod+L` ;
- sur le matériel : un jeu ancré au moment du verrouillage, un écran éteint ;
- la mise en veille : 200 ms ne suffisent peut-être pas, et le bureau
  pourrait apparaître un instant au réveil. Un inhibiteur `logind` « delay »,
  levé quand `locked` est envoyé, serait la vraie solution.
