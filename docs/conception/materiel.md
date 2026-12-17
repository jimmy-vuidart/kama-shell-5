# Matériel

Les deux machines visées et ce que chacune impose au code. Changer ce fichier quand une machine change.

- Distribution : **CachyOS** (base Arch Linux), gestionnaire de paquets `pacman`/`paru`.
- Trois écrans, **tous en paysage** :
  - gauche : 16:9
  - centre : **21:9 ultra-large** (l'écran principal)
  - droite : 16:9
- Souris avec **boutons latéraux** (avant / arrière). Usage majoritairement souris, pas d'un workflow clavier.
- Carte graphique : **NVIDIA RTX 4070 Ti SUPER**, pilote propriétaire (`nvidia_drm modeset=Y`). Les trois écrans y sont branchés : DP-1 (1920×1080), DP-2 (3440×1440, centre), HDMI-A-1 (1920×1080). Un iGPU AMD Radeon 610M existe aussi, sans écran. Conséquences :
  - backend udev : prendre la NVIDIA comme GPU principal, ignorer l'iGPU ;
  - synchronisation explicite (`linux-drm-syncobj`) indispensable ;
  - direct scanout sur plans overlay plus restreint que sur AMD/Intel : à valider, pas acquis ;
  - VRR : d'après `--probe`, seul le centre (DP-2) se dit capable (`vrr_capable`), et le pilote expose l'interrupteur `VRR_ENABLED`.
- Beaucoup de jeux tournent via **Proton / XWayland** : le support XWayland n'est pas optionnel.
- **Second poste : un portable à écran 4K, un seul écran** (connecteur `eDP`), avec pavé tactile, rétroéclairage et batterie. Son écran unique prend le rôle **centre** ; il se règle à 200 % (`[scale]`). Un seul GPU, **Intel** (pas d'hybride, pas de PRIME) : coquille prend celui du démarrage, sans rien à choisir. Contrairement à la NVIDIA, ses plans overlay ne sont pas écartés (`light` dans `backend/udev/setup.rs`) : le compositeur DRM de Smithay peut y poser des éléments, chemin jamais essayé.
