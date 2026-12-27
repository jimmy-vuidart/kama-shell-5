<!-- //! Étude du bureau Coquille à partir du code, des essais et de la session en cours. -->
# Coquille au quotidien — étude du 27 décembre 2026

**Révision étudiée `abf5c40` · Linux Wayland · 15 crates · 1 051 tests réussis**

Coquille permet déjà de travailler avec plusieurs applications Wayland et X11 sur un poste fixe. J’ai pu déplacer Fichiers d’un écran à l’autre, le réduire, retrouver le client X11 et réactiver Fichiers. La session installée fait tourner les services du bureau et a déjà passé plusieurs heures en plein écran. **Je garderais une session de secours avant d’en faire l’unique environnement du poste.** Les premiers travaux concernent le verrouillage, la préservation des fichiers et la récupération après une panne. Sur le portable, la veille et le branchement d’un écran externe ajoutent deux conditions de validation.

En jeu, le journal confirme les bascules de fréquence variable (VRR). **L’affichage direct du tampon du jeu par la carte graphique reste à démontrer.** La mesure actuelle peut afficher zéro échec même quand les trois premières images de plein écran examinées ont toutes été composées. Il faut corriger la mesure avant de choisir une optimisation.

## Décisions proposées

| Ordre | Travail | Effet attendu | Condition pour passer à la suite |
|---|---|---|---|
| P0.1 | Verrouillage confirmé et veille coordonnée | Ne jamais laisser croire que la session est protégée | Aucun retour sur le bureau sans authentification après une veille protégée |
| P0.2 | Renommage, copie et corbeille | Conserver les données et le moyen de les restaurer | Les trois essais en échec ci-dessous passent, y compris sur un volume distinct pour la copie |
| P1.1 | Récupération des écrans | Garder les applications accessibles à la souris | Débrancher, rebrancher et remplacer un écran sans perdre le pointeur, les fenêtres ou le clavier |
| P1.2 | Cycle de vie des processus | Tenir une longue session et retrouver les services après une panne | Aucun enfant terminé en attente, aucun portail abandonné, relance bornée et vérifiable |
| P1.3 | Mesures du rendu et tests imbriqués | Distinguer une régression du jeu, du pilote ou du shell | Mesures répétables avec visibilité connue et images effectivement présentées |
| P1.4 | Partage d’écran, presse-papiers et ouverture des applications | Pouvoir développer, communiquer et changer d’application sans perdre son travail | Scénarios de bout en bout avec navigateur, terminal, éditeur et application isolée |
| P2 | Autonomie du portable, périphériques et ergonomie | Réduire les passages au terminal pour administrer le poste | Joindre un nouveau Wi-Fi, associer un casque, choisir une sortie et gérer une batterie faible à la souris |

Ces priorités supposent un poste personnel utilisé à la souris, pour le développement et le jeu. Le partage d’écran devient bloquant si les réunions ou l’assistance à distance font partie du quotidien. Je conserverais le modèle d’une application principale par écran et le placement des dialogues. La prise en charge d’un quatrième écran, une nouvelle disposition des fenêtres ou une refonte graphique ne conditionnent aucune des corrections ci-dessus.

## Fiabilité des conclusions

- **Reproduit** désigne un essai du code de cette révision. Compilation optimisée avec le verrou Cargo, répertoires temporaires, bus D-Bus privé pour les essais graphiques et données jetables pour les opérations de fichiers. Les composants lancés par activation D-Bus peuvent provenir de l’installation locale. Le test de fin de vie du portail a aussi été refait directement avec le binaire recompilé.
- **Observé** désigne les interfaces, processus et journaux de la session Coquille déjà ouverte. Les exécutables installés et recompilés ont des empreintes différentes. Les deux démarrages observés sont des indices d’usage réel, sans garantie sur leur révision exacte.
- **Lu** désigne un chemin de code identifié, avec ses conditions. **À mesurer** désigne une hypothèse ou un objectif de validation. Les seuils proposés ne sont pas des résultats acquis.
- L’étude croise le graphe du code, les sources Rust, les scripts exécutables, la configuration des services et des portails, la CI, les essais, les traces Wayland, l’IPC et les observations locales. Aucun état d’avancement, ticket, cahier des charges ou audit antérieur n’a servi de preuve. Les chemins et numéros de ligne se rapportent à la révision indiquée.
- La session active a gardé les écrans. Aucun changement de gestionnaire de connexion, de configuration personnelle ou de paquet. Aucun essai de suspension réelle, de débranchement, d’authentification PAM, de jeu commercial ou de prise de contrôle DRM. Pas de test Intel 4K ni Windows sur matériel.

## Ce qui fonctionne déjà

| Domaine | Preuve et portée |
|---|---|
| Compilation et tests | `CI_RAW=1 scripts/ci.sh` sur Linux, Rust 1.100.0. Formatage, Clippy avec avertissements interdits, 1 051 réussites, 0 échec, 0 ignoré. Dont 323 tests du compositeur, 248 du dock, 146 du modèle et 48 de Fichiers. La version minimale Rust 1.89 reste à tester séparément. |
| Bureau à la souris | **Reproduit.** Trois barres et trois accueils sur trois sorties simulées. Un client Xlib et Fichiers coexistent. Après déplacement de Fichiers de gauche à droite par IPC, réduction puis activation, l’état IPC et la capture finale concordent. Les commandes vérifient le chemin employé par le dock, le geste de glisser à lui seul reste à rejouer. |
| Applications | **Reproduit.** XWayland démarre et affiche le client Xlib. Copie puis lecture d’un texte par `wl-copy` et `wl-paste` dans le compositeur imbriqué. Cela ne couvre ni les formats multiples, ni les deux sens du pont X11, ni la persistance. |
| Services | **Observé.** Cible `coquille-session.target` active. Les noms D-Bus Notifications, StatusNotifierWatcher, Secret Service et le backend FileChooser sont détenus par les programmes attendus. L’agent polkit s’enregistre. Un nom acquis ne suffit pas à valider un dialogue interactif. |
| Rendu | **Observé.** Le registre Wayland de la session annonce DMA-BUF, synchronisation explicite, échelle fractionnaire, pointeur relatif, contraintes du pointeur et verrouillage. Le registre imbriqué diffère sur la synchronisation explicite. Le rendu matériel suit les sorties séparément. |
| Robustesse interne | **Lu.** Le modèle isole le placement et le focus. Les files d’écriture IPC sont bornées et les écritures partielles testées. La configuration passe par un verrou et un remplacement atomique. Le trousseau n’applique une mutation persistante qu’après sauvegarde réussie. Fichiers limite les lignes rendues à la zone visible. |

Repères : [placement](../crates/model/src/desk.rs#L304), [IPC](../crates/compositor/src/ipc.rs#L69), [configuration](../crates/config/src/edit.rs#L231), [trousseau](../crates/keyring/src/service.rs#L136), [liste virtualisée](../crates/files/src/view/content.rs#L129), [synchronisation explicite](../crates/compositor/src/handlers/compositor.rs#L53).

## P0.1 — Verrouiller avant de suspendre

**Reproduit.** Dans l’instance imbriquée, `Alt+L` aboutit à l’avertissement `cannot lock session`. Aucun des deux programmes recherchés, `hyprlock` et `swaylock`, n’est disponible dans le chemin de recherche testé. Le fichier personnel ne définit pas de commande de remplacement. Le lanceur reste accessible après la demande. Le verrou de la session réelle n’a pas été déclenché.

**Lu.** Le [compositeur](../crates/compositor/src/lock.rs#L412) lance un client externe. Quand celui-ci manque, il journalise l’échec puis revient. Le [dock](../crates/dock/src/app/session.rs#L97) demande le verrouillage s’il a une connexion puis attend **200 ms** avant de demander la veille, sans retour sur le résultat. Sans connexion, cette attente disparaît aussi. L’[inactivité](../crates/compositor/src/idle.rs#L142) éteint les écrans. Pour le [capot](../crates/compositor/src/input/mod.rs#L231), le code traite surtout la réouverture. Aucun enchaînement équivalent à une préparation de veille avec verrou confirmé n’a été trouvé pour ces chemins.

**À réaliser**

1. Vérifier la disponibilité du verrouilleur à l’installation et dans les paramètres. Montrer un échec en français dans le dock et pour le raccourci. Distinguer absence, échec de démarrage, délai dépassé et verrou effectif.
2. Exploiter la machine d’état existante. Elle sait attendre l’effacement des sorties et conserver un écran noir si le client meurt. Publier l’état confirmé par IPC et reporter la demande de veille du dock jusqu’à confirmation. En cas d’échec, laisser la décision explicite à l’utilisateur.
3. Couvrir aussi la veille déclenchée hors du dock avec logind, en tenant compte du délai limité accordé aux applications. Assurer une surface de protection dès la reprise si le verrouilleur n’a pas été prêt à temps. Distinguer délai d’extinction et délai de verrouillage dans les réglages.
4. Tester un client lent, absent, qui quitte avant confirmation, puis qui meurt après confirmation. Vérifier le retour du verrouilleur, la reprise avec une sortie manquante et les entrées pendant le verrouillage. Aucun essai destructif sur la session de travail.

Le [trousseau](../crates/keyring/src/service.rs#L464) garde ses collections ouvertes pendant la session. Sa méthode `Lock` renvoie une liste vide. Il faut décider séparément si un verrouillage des collections est souhaité et comment les rouvrir sans perdre la disponibilité des applications. Le chiffrement sur disque et le verrouillage visuel répondent à deux besoins distincts.

## P0.2 — Garantir le résultat des opérations de fichiers

J’ai appelé les fonctions de production de [`ops.rs`](../crates/files/src/backend/ops.rs) depuis un petit programme Rust temporaire, avec une corbeille redirigée vers un dossier de test. L’essai utilise un utilisateur ordinaire et un masque de création `022`. Les résultats portent sur le moteur de fichiers, indépendamment des éventuelles confirmations de l’interface.

| Essai reproduit | Résultat actuel | Correction et test de non-régression |
|---|---|---|
| Renommer un fichier vers le nom d’un lien symbolique dont la cible manque | `Ok`, le lien est remplacé. [Ligne 58](../crates/files/src/backend/ops.rs#L58), le test `exists()` suit le lien. | Vérifier l’entrée elle-même et publier le renommage avec garantie de non-remplacement. Tester lien à cible absente, collision normale et deux opérations concurrentes. |
| Vider une corbeille qui contient un dossier non vide en mode `000` | `Ok(())`, le fichier subsiste et son `.trashinfo` disparaît. [Ligne 408](../crates/files/src/backend/ops.rs#L408), les erreurs sont ignorées et les deux dossiers vidés indépendamment. | Supprimer chaque fiche uniquement après succès sur le contenu correspondant. Conserver les erreurs par entrée. Tester un lot mixte, lever le refus d’accès puis restaurer le fichier restant au bon endroit. |
| Copier un répertoire en mode `0700` | La copie est en `0755`. [Ligne 238](../crates/files/src/backend/ops.rs#L238), les répertoires sont créés sans reprise du mode source. | Créer avec accès restreint, copier, appliquer les droits attendus puis vérifier. Refaire le test sur un déplacement entre volumes, qui emprunte ce même chemin. |

**Autres risques lus.** [Le transfert](../crates/files/src/backend/ops.rs#L128) mesure tout l’arbre avant de consulter l’annulation, même pour un renommage sur le même système de fichiers. La garde anti-récursion compare les chemins textuellement. Une destination accessible via un alias peut désigner un sous-dossier de la source. Une erreur d’écriture peut laisser un fichier incomplet sous son nom final. Les déplacements entre volumes enchaînent copie et suppression de l’original.

**Suite proposée.** Essayer d’abord le renommage sans écrasement sur le même volume. Pour une copie, vérifier l’identité des dossiers, travailler sous un nom temporaire dans la destination, contrôler les erreurs de finalisation et publier à la fin. Décider du traitement des dates, attributs étendus et ACL. Vérifier annulation avant et pendant le parcours, disque plein, déconnexion USB et fichier modifié pendant le transfert. Aucun original ne doit être supprimé après une copie incomplète. Sur les gros dépôts, chronométrer séparément énumération, tri, première page visible et recherche. [La recherche](../crates/files/src/backend/fs.rs#L209) limite les résultats à 300 et la profondeur à 6. Indiquer clairement quand la liste est tronquée.

## P1.1 — Rendre le bureau accessible quand un écran disparaît

**Observé.** La session précédente a effectivement interrompu puis rétabli ses deux sorties latérales à plusieurs heures d’intervalle. Ce cas de retour sur les mêmes connecteurs fonctionne au moins dans cet échantillon.

**Lu.** Le [gestionnaire DRM](../crates/compositor/src/backend/udev/connectors.rs#L34) ignore un connecteur inconnu, suspend une sortie connue en gardant sa géométrie, puis tente de reprendre son ancien mode et son ancien contrôleur. [Trois nouvelles tentatives espacées de 500 ms](../crates/compositor/src/backend/hotplug.rs#L11) précèdent l’attente d’un nouvel événement. Le [pointeur](../crates/compositor/src/input/pointer.rs#L85) et l’[état envoyé au dock](../crates/compositor/src/ipc.rs#L363) s’appuient toujours sur la disposition logique. L’absence physique d’une sortie n’est pas publiée dans l’objet `Screen`. Les fenêtres et le pointeur risquent donc de rester accessibles uniquement sur un écran éteint. Un écran latéral absent peut aussi compter comme emplacement disponible [pour les panneaux](../crates/compositor/src/panels.rs#L182) pendant un jeu.

**Travail à faire**

- Distinguer une extinction commandée, une coupure brève de liaison, un retrait durable et un branchement inédit. Dès qu’une sortie est indisponible, la retirer des cibles de saisie et de lancement. Conserver la disposition pendant les brèves interruptions sans déranger un jeu.
- Pour un retrait durable, raccorder les opérations [`Desk::add_output` et `remove_output`](../crates/model/src/desk.rs#L523), utilisées dans les tests du modèle et absentes du chemin DRM. Prévoir explicitement la disparition du dernier écran, d’un écran ancré et des fenêtres parentes. Recalculer focus, échelle, coordonnées, panneaux, sorties annoncées aux clients et écran principal X11 ensemble.
- Réexaminer les modes au retour d’un écran différent sur la même prise. Le [choix actuel](../crates/compositor/src/outputs.rs#L155) retient la définition préférée à sa cadence maximale. Ajouter un réglage de fréquence et un retour automatique en cas d’essai infructueux uniquement si les machines visées le nécessitent.
- Vérifier le branchement après démarrage sur le portable et le passage 100 % ↔ 200 % avec un dialogue ouvert. [XWayland](../crates/compositor/src/xwayland.rs#L143) utilise la plus forte échelle initiale pour toute la session. Contrôler netteté, coordonnées des menus et confinement de la souris après changement.

## P1.2 — Tenir une session longue et retrouver les services

| Constat | Origine | Action et réception |
|---|---|---|
| **Reproduit.** Trois commandes `true` et une commande de presse-papiers ont laissé quatre processus `sh` terminés, toujours présents à deux secondes. | [`State::spawn`](../crates/compositor/src/state.rs#L704) abandonne le handle de l’enfant. Le greeter a sa propre surveillance. Le [lancement par le dock](../crates/apps/src/lib.rs#L26) suit un chemin distinct. | Collecter les enfants dont le compositeur est propriétaire, hors du rendu. Après 100 lancements courts, aucun zombie. Vérifier aussi la sortie du greeter et de XWayland. |
| **Reproduit.** Un `coquille-files --portal` recompilé reste vivant deux secondes après arrêt du bus privé. Plusieurs activations de la version installée ont laissé des processus après la fin des bus de test. | [Le portail](../crates/files/src/backend/portal.rs#L30) attend Ctrl+C ou la disparition d’un PID facultatif. [La session](../scripts/coquille-session#L109) et [l’activation D-Bus](../scripts/install.sh#L325) n’indiquent pas ce PID. | Arrêter à la perte du bus ou du nom, annuler les dialogues en cours, rattacher la vie du service à la session. Dix ouvertures et fermetures successives doivent revenir au nombre initial de processus. |
| **Lu.** Le dock redémarre, puis abandonne après cinq arrêts rapides. Aucun mécanisme équivalent de supervision de l’agent polkit dans la session. | [Surveillance du dock](../scripts/coquille-dock-watch), [démarrage](../scripts/coquille-session#L109). La reconnexion de l’agent au service polkit et la relance de l’agent lui-même sont deux cas distincts. | Relances bornées, état d’échec visible et moyen de rétablir la barre à la souris. Simuler la perte de chaque service séparément sur un bus privé. |
| **Lu.** Après déconnexion de XWayland, les fenêtres X11 sont abandonnées et l’affichage X11 est effacé dans le compositeur. | [`disconnected`](../crates/compositor/src/xwayland.rs#L611). | Informer l’utilisateur, relancer pour les **prochaines** applications, actualiser les variables du dock et de l’activation D-Bus. Ne pas promettre la récupération des clients X11 existants. |

L’[export de l’environnement](../crates/compositor/src/session.rs#L175) exécute des commandes avec attente de terminaison avant la boucle de session. Le démarrage de la cible emploie bien `--no-block`, mais l’appel au processus externe lui-même peut attendre. Mesurer ce chemin avec un bus lent et borner les attentes sans inverser l’ordre export → activation → applications.

### Ouverture et fermeture de session

**Risque pour le travail en cours.** Le dock demande confirmation à l’utilisateur, puis [la commande de déconnexion](../crates/compositor/src/ipc.rs#L464) arrête immédiatement la boucle. [Le raccourci de sortie](../crates/compositor/src/input/keyboard.rs#L232) aboutit au même arrêt. Aucun dialogue préalable avec les fenêtres qui auraient un document modifié n’apparaît sur ces chemins. Vérifier avec un éditeur et un document jetable. Pour une déconnexion normale, demander la fermeture des applications, garder le bureau utilisable pour leurs dialogues d’enregistrement, permettre d’annuler et distinguer la sortie forcée. Préserver la sortie d’urgence indépendante.

**Compatibilité de connexion.** Le [greeter](../crates/login/src/flow.rs#L163) traite une seule question secrète. Une deuxième demande ou une question visible entraîne l’annulation de la conversation. Une pile d’authentification exigeant un code supplémentaire serait donc à traiter avant adoption sur une telle machine. [Le programme de configuration](../crates/login-core/src/bin/coquille-login-config.rs#L48) vérifie que le compte et la session existent. Tester avec un faux serveur greetd les erreurs, le retour au formulaire, une question supplémentaire et la disparition du serveur, puis réserver une validation réelle au poste de test.

## P1.3 — Performances mesurées et limites des mesures

### Session matérielle installée

Deux écrans 1 920 × 1 080 à 60 Hz entourent un écran 3 440 × 1 440 à 120 Hz. Les horodatages sont relatifs au démarrage du compositeur. Le premier repère correspond au code qui reçoit l’événement DRM, avant vérification du résultat de `frame_submitted()`.

| Journal | Premiers événements d’affichage des trois sorties | Shell déclaré prêt | Fin de l’animation | Écart prêt → fin |
|---|---:|---:|---:|---:|
| 26 décembre | 666–667 ms | 1 606 ms | 2 994 ms | 1 388 ms |
| 27 décembre | 657–659 ms | 1 221 ms | 3 003 ms | 1 782 ms |

La [chronologie animée](../crates/compositor/src/splash.rs#L450) impose une attente minimale puis une révélation de 950 ms. Les [clics sont ignorés](../crates/compositor/src/input/mod.rs#L202) pendant le démarrage. Pour accélérer l’arrivée au bureau, comparer d’abord animations normales, animations désactivées et `--no-splash`. Mesurer le premier clic traité et l’ouverture du terminal. L’écart du tableau ne représente pas un coût CPU à éliminer intégralement.

**Trois prélèvements consécutifs de 15 s**, après les essais imbriqués. Session en usage courant, applications déjà ouvertes, aucune charge synthétique. Chaque pourcentage représente une fraction d’un seul cœur logique. Mesure par différence des temps utilisateur et système de `/proc/PID/stat`, mémoire proportionnelle de `smaps_rollup` en fin d’intervalle.

| Processus | CPU 1 | CPU 2 | CPU 3 | PSS | RSS |
|---|---:|---:|---:|---:|---:|
| Compositeur | 2,80 % | 3,06 % | 2,73 % | 244,8 Mio | 317,1 Mio |
| Dock | 0,27 % | 0,20 % | 0,13 % | 129,0 Mio | 195,7 Mio |

Les deux processus cumulent environ **374 Mio de PSS**. Le portail Fichiers, l’agent polkit, le trousseau et la surveillance du dock ajoutent environ 24 Mio. XWayland, les applications, les autres services et la mémoire vidéo sont exclus. Cette observation courte ne suffit ni à établir la consommation au repos ni à exclure une fuite. Mesurer dix minutes de bureau immobile, puis deux heures d’usage et le retour au repos. Sur batterie, ajouter puissance et autonomie à luminosité identique.

### Cadence en mode imbriqué

**Reproduit.** Compositeur optimisé, une sortie simulée à 60 Hz, sans XWayland ni animation initiale, client `es2gears_wayland`. Horodatage des retours non nuls de `wl_callback.done` de la file EGL du client avec `WAYLAND_DEBUG=client`. Les nombres ci-dessous mesurent l’intervalle entre autorisations de dessiner côté client. Ils ne mesurent ni la présentation physique, ni la latence souris-écran.

- Une exécution complète de 7 s, canevas 3 368 × 1 402 sans dock. Après la première seconde, **342 intervalles, médiane 16,86 ms, p95 17,07 ms, p99 17,50 ms, maximum 18,56 ms**. Aucun intervalle supérieur à 25 ms. Le compositeur imbriqué a utilisé 2,24 % d’un cœur pendant les 4 s centrales.
- Deux exécutions en 1 848 × 1 042, avec puis sans dock, ont cessé de progresser après respectivement 81 et 79 retours. Le délai interne de sortie n’a pas suffi. Un autre essai avec dock immobile a aussi bloqué. Ces séries interrompues ne permettent aucune comparaison du coût du dock.
- Sur ce dernier blocage, la pile du fil principal montrait `render_window → submit → swap_buffers → wl_display_dispatch_queue → ppoll`. Le fil de secours était lui-même arrêté dans la terminaison du processus. Un essai complémentaire a vu la fenêtre imbriquée passer derrière une autre sur l’hôte pendant le scénario. La [distribution des rappels](../crates/compositor/src/backend/winit.rs#L415) est réservée aux fenêtres visibles. Une attente du client EGL masqué est une hypothèse plausible. La cause exacte reste ouverte, de même que sa portée sur les autres clients.

**Action prioritaire pour les essais.** Enregistrer la visibilité de la fenêtre hôte, rejouer visible → masquée → visible, puis vérifier que les images et l’IPC reprennent. Garder un délai externe indépendant du processus testé. Marquer chaque série tronquée comme invalide. Vérifier sur l’hôte que les applications masquées reprennent correctement, sans les réveiller en continu. Le blocage observé concerne le [backend imbriqué](../crates/compositor/src/backend/winit.rs#L390). Il ne démontre pas un blocage de la boucle DRM.

### Jeu et affichage direct

**Observé.** Le journal précédent contient trois entrées en plein écran, trois activations et trois désactivations du VRR. Les trois annonces initiales indiquent une composition, avec 4, 4 et 3 éléments. Aucune annonce positive d’affichage direct. Le nombre d’éléments à lui seul ne donne pas la cause du refus. Un pointeur peut par exemple occuper son propre plan matériel.

**Deux problèmes de mesure vérifiés**

1. [`Boost::frame_shown`](../crates/compositor/src/game.rs#L104) signale le premier état et la première transition vers le direct, puis tait les retours à la composition. Son appel est placé [avant `queue_frame`](../crates/compositor/src/backend/udev/render.rs#L352). Un choix de plan peut donc être journalisé avant son acceptation par le matériel.
2. [`parse_coquille_events`](../scripts/bench/analyze-bench.py#L154) cherche `direct scanout failed`. Le compositeur écrit notamment `direct scanout not possible for this frame`. Sur le journal précédent, la fonction a renvoyé **(0, 0, 6)** pour les annonces directes, les échecs reconnus et les bascules VRR. Il faut distinguer image composée normalement, refus de plan, erreur de soumission et absence de mesure. Le [filtre de collecte](../scripts/bench/launch-anno117.sh#L76) doit évoluer avec le parseur.

**Instrumentation proposée.** Par sortie et par période de plein écran, compter images éligibles, directes effectivement présentées, composées, inchangées, refusées et abandonnées. Associer le résultat de soumission au [retour DRM](../crates/compositor/src/backend/udev/render.rs#L452). Conserver le motif de repli quand il est connu, les durées de construction de scène, de rendu et d’attente, puis publier un résumé périodique peu coûteux. Un test du parseur doit couvrir chaque résultat et le cas sans données. Si une panne désactive durablement le VRR ou le direct, rendre cet état visible et étudier une réévaluation au prochain jeu ou changement de sortie.

**Où profiler ensuite**

- Le [chemin rapide](../crates/compositor/src/backend/udev/render.rs#L23) évite les panneaux quand seules des sorties ancrées sont à rendre et qu’une autre sortie reste libre. Cette condition change sur le portable mono-écran. Comparer les coûts en gardant l’accès aux dialogues indispensables.
- Les [instantanés de fenêtres](../crates/compositor/src/render/scene/window.rs#L270) sont reconstruits quand la fenêtre est stable, y compris pour un jeu ancré. Mesurer allocations et travail par image avant de modifier cette logique. Comparer verre activé et désactivé sur les côtés avec une vidéo, un terminal qui défile et le lanceur.
- La [capture de région](../crates/compositor/src/screenshot.rs#L265) relit les sorties et garde un pixmap et un tampon par écran. À 9 100 800 pixels, une copie RGBA fait environ 34,7 Mio, deux environ 69,4 Mio, hors GPU et allocations transitoires. La sauvegarde en arrière-plan ne supprime pas le coût de la relecture. Mesurer les images retardées au déclenchement avant d’envisager une lecture différée.

## P1.4 — Intégration avec les applications de travail

### Partage d’écran

**Observé.** L’introspection de `org.freedesktop.portal.Desktop` sur la session installée expose entre autres FileChooser, Secret, Settings, OpenURI et Camera. Elle n’expose ni **ScreenCast**, ni **Screenshot**, ni **RemoteDesktop**, ni **GlobalShortcuts**. Le [routage](../config/coquille-portals.conf) choisit GTK par défaut et délègue notamment les fichiers et les secrets à Coquille. Le registre Wayland ne propose ni `zwlr_screencopy_manager_v1` ni `ext_image_copy_capture_manager_v1`. Une capture locale par la touche Impr. écran existe déjà. Elle ne fournit pas un flux vidéo aux applications.

**Priorité pratique.** Livrer d’abord le partage d’un écran choisi avec consentement, flux PipeWire, indicateur visible et arrêt à la souris. Choisir soit un backend de portail compatible avec une interface de capture ajoutée au compositeur, soit un backend spécifique relié au rendu. Ajouter seulement une entrée à la configuration du portail serait insuffisant. Tester changement de résolution, déconnexion, fin du demandeur, verrouillage et retour en jeu. Garantir qu’aucune image du verrouilleur ni d’un autre écran ne passe dans le flux. Mesurer le coût et tout changement d’affichage direct. Ajouter le partage d’une fenêtre ensuite. Le contrôle distant et les raccourcis globaux relèvent de besoins distincts.

### Presse-papiers, glisser-déposer et dialogues

- **Observé.** `wl-copy` et `wl-paste` sont présents. L’[unité de persistance](../config/coquille-clip-persist.service) est reliée à la cible mais inactive et `wl-clip-persist` est absent. Le registre annonce les deux gestionnaires de contrôle des données, sans protocole de sélection primaire Wayland. Vérifier la copie après fermeture de la source, le collage au bouton du milieu si souhaité et la confidentialité des données sensibles. La persistance doit être un choix explicite.
- **Lu.** [Fichiers](../crates/files/src/backend/clipboard.rs#L69) choisit un seul format par copie ou coupe, ignore l’erreur d’écriture et le statut final du processus de copie. Remonter les erreurs. Tester texte UTF-8, image, plusieurs fichiers, chemins avec espaces, coupe puis collage annulé, navigateur Wayland ↔ application X11 et glisser-déposer entre écrans.
- **Lu.** Le [sélecteur de fichiers](../crates/files/src/backend/portal.rs#L105) ignore le paramètre de fenêtre parente. [La construction de la requête](../crates/files/src/backend/portal.rs#L359) choisit le premier filtre quand il y en a. Vérifier ouverture, enregistrement et annulation depuis une application isolée. Associer le dialogue à la bonne fenêtre, respecter le filtre demandé et tester un jeu actif sur l’écran central.
- **Lu.** [Le dock](../crates/dock/src/app/launchers.rs#L85) réserve un écran avant de lancer une application. [Le modèle](../crates/model/src/desk.rs#L389) garde jusqu’à huit réservations sans délai d’expiration. Le lancement Linux attend un shell qui détache le programme et [redirige ses erreurs](../crates/apps/src/lib.rs#L26). Une application absente ou déjà ouverte peut laisser une réservation qui affectera un prochain lancement. Associer l’intention à un lancement, l’expirer, l’annuler en cas d’échec et afficher une erreur exploitable.
- **Lu.** L’[activation Wayland](../crates/compositor/src/handlers/xdg_activation.rs#L24) vérifie la fraîcheur du jeton et le consomme. Valider le focus avec notification, ouverture d’un lien dans un navigateur déjà lancé, activation tardive et retour d’un dialogue. Vérifier qu’aucun de ces chemins ne déplace le clavier hors du jeu sans action volontaire.

## P2 — Compléter le bureau à la souris

| Parcours | Situation vérifiée dans le code | Prochain résultat utile |
|---|---|---|
| Réseau et Bluetooth | [Le centre de contrôle](../crates/dock/src/ui/controls.rs#L290) affiche deux interrupteurs. [Le backend Linux](../crates/dock/src/backend/services.rs#L187) lit les connexions et active ou coupe le réseau globalement et l’adaptateur Bluetooth. | Proposer le choix d’un réseau, la saisie des informations nécessaires, l’association et la reconnexion d’un périphérique. Un accès direct à un outil graphique déjà installé peut suffire. Préserver Ethernet lors d’une action limitée au Wi-Fi. |
| Son et périphériques | [Le mixeur](../crates/dock/src/backend/audio.rs#L341) surveille les événements, regroupe les réglages et tente une reconnexion. La gestion des sorties existe. | Tester casque USB puis Bluetooth, entrée micro, retrait de la sortie active, reprise du serveur audio et conservation des volumes. Signaler une commande indisponible ou bloquée. |
| Mobilité | [UPower](../crates/dock/src/backend/battery.rs#L183), [alertes de batterie](../crates/dock/src/app/notices.rs#L42), pavé tactile et luminosité existent. Les événements tactiles, balayages et pincements [ne font que réveiller le suivi d’activité](../crates/compositor/src/input/mod.rs#L216). | Vérifier les alertes en plein écran, la luminosité après veille, le clic et le défilement à 200 %. Si nécessaire, transmettre les gestes aux applications sans leur imposer de gestes du shell. |
| Saisie et accessibilité | Le registre de la session installée ne présente ni `text-input-v3`, ni `input-method-v2`, ni `wp_presentation`. La disposition de clavier et le changement QWERTY existent. | Tester les accents, touches mortes, Compose, zoom, lisibilité et navigation clavier du dock, du greeter et de polkit. Prioriser un protocole de saisie si une méthode de saisie ou un clavier virtuel est requis. Évaluer séparément le retour de présentation pour les clients graphiques. |
| Réglages | [L’écriture](../crates/settings/src/app.rs#L383) est suivie d’une relecture et d’une demande de rechargement. [Le compositeur](../crates/compositor/src/reload.rs#L24) peut refuser un fichier invalide et garder l’ancien état. | Distinguer « enregistré », « appliqué », « refusé » et « au prochain démarrage ». Vérifier au minimum écrans, clavier, échelle, souris et changements répétés de thème. |

### Portage Windows

Le portage partage le modèle et une partie du shell. **Incohérence de compilation repérée à la lecture.** [`Command::SetQwerty`](../crates/ipc/src/lib.rs#L212) est déclaré sans condition de plateforme. Le [traitement exhaustif des commandes Windows](../crates/win/src/manager.rs#L599) ne comporte ni cette variante ni branche générique. Ce module est exclu des compilations Linux. La capture, le verre et le glisser-déposer de fichiers y sont explicitement laissés sans effet. Prévoir un traitement explicite pour chaque capacité absente, masquer les actions inopérantes et ajouter une compilation native Windows des programmes concernés. Aucun diagnostic du compilateur Windows n’a été obtenu sur cette machine.

## Plan de validation avant adoption

Les objectifs suivants sont proposés pour rendre chaque livraison vérifiable. Ils peuvent être ajustés après une première série stable.

| Environnement | Scénario | Critère de réception proposé |
|---|---|---|
| CI Linux | Formatage, Clippy, tests, compilation des binaires, cas de fichiers temporaires et faux services | Suites vertes sur stable et vérification de la version minimale. Les tests de données utilisent un dossier isolé et un utilisateur sans privilèges. |
| Imbriqué, 1 puis 3 sorties | Ouvrir un terminal, Fichiers et un client X11, déplacer, masquer, restaurer, fermer, relancer le dock, recharger la configuration | 20 cycles consécutifs, IPC cohérent avec les captures, aucun blocage persistant après réaffichage, aucun enfant abandonné. |
| Session isolée | Verrouilleur lent, veille demandée, perte du bus, arrêt du portail, annulation polkit, trousseau de test illisible | Échec visible, pas de fausse confirmation, aucun remplacement des secrets, aucun dialogue orphelin. Tester les annulations polkit avec un faux assistant. |
| PC NVIDIA | 60/120/60 Hz, sortie éteinte puis retirée, retour sur un autre connecteur, changement de terminal virtuel, reprise | Fenêtres toujours récupérables, souris et clavier utilisables, aucun écran non protégé au retour. Vérifier `--probe` après toute modification du backend. |
| Jeu | Même scène et réglages, un puis trois écrans, vidéo sur le côté, VRR et direct activés puis désactivés séparément | 5 passages de 120 s par variante après chauffe. Comparer médiane, p95, p99, 1 % bas, cadence de présentation, CPU, GPU, mémoire vidéo, énergie et motifs de composition. Examiner toute dégradation répétée du p99 supérieure à 5 % et à la dispersion témoin. |
| Portable Intel | 4K à 200 %, échelle fractionnaire, batterie, capot, écran externe à 100 %, dialogues X11 et Wayland | 10 cycles veille/reprise et branchement, sans perte d’entrée, de fenêtres ni de verrou. Mesurer le coût au repos à luminosité fixe. |
| Journée de travail | Navigateur, IDE, terminal, transfert sur disque externe, appel vidéo, notifications, reprise après jeu | Toutes les opérations courantes accessibles à la souris. Pas de croissance continue des processus, des descripteurs ou de la mémoire après retour à la même charge. |

À 120 Hz, un intervalle nominal vaut 8,33 ms, à 60 Hz 16,67 ms. Ces périodes servent à interpréter les retards de présentation à fréquence fixe. En VRR, comparer aussi aux images réellement produites par le jeu. Ne pas compter une image inchangée ou une fenêtre masquée comme une image perdue.

### Reproduire les constats essentiels

1. Repartir de `abf5c40`. Exécuter `CI_RAW=1 scripts/ci.sh` puis `cargo build --locked --release -p coquille -p coquille-dock -p coquille-files -p coquille-settings`. Conserver version du compilateur, pilote, dimensions, échelle, options et identifiant de révision avec les résultats.
2. En imbriqué, conserver le chemin absolu du socket Wayland hôte, isoler les répertoires XDG et le bus de session, désactiver l’export d’environnement vers la session réelle. Lancer `coquille --backend nested --three-screens --no-splash` avec `--spawn` pour le dock limité à `--backends compositor`, Fichiers et un client X11. Prévoir une limite de temps externe. Vérifier que le socket IPC appartient bien à l’instance de test avant toute commande.
3. Lire les identifiants dans l’événement `state`. Envoyer successivement `move_to_screen`, `minimize` et `activate` pour Fichiers. Vérifier le rôle, l’état réduit et le focus à chaque retour. Enregistrer une capture finale via `--screenshot`. Pour le verrou absent, utiliser une configuration vierge et `--debug-input "1500 key alt+l"` sur une instance isolée sans verrouilleur.
4. Pour les processus, ajouter trois fois `--spawn true` et relever les enfants du compositeur deux secondes après démarrage. Pour le portail, démarrer `coquille-files --portal` sur un bus privé, attendre sa prise de nom, arrêter ce seul bus et vérifier la terminaison du processus.
5. Pour les interfaces, comparer les annonces `wl_registry.global` et l’introspection `busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop`. Pour le jeu, rapprocher les messages du compositeur du résultat de `parse_coquille_events` sur la même période, en gardant les données absentes distinctes de zéro.
6. Réserver les essais réels de bascule de session, de veille et de câblage à une séance dédiée avec l’utilisateur. Conserver un autre TTY ou un accès SSH, la sortie Ctrl+Alt+Retour arrière et une durée limitée. Le délai interne seul n’est pas une garantie en cas d’attente bloquée.

**Décision de sortie.** Corriger d’abord les deux P0. Pour un poste fixe, valider ensuite la récupération des écrans et des services puis les usages quotidiens réellement nécessaires. Pour le portable, ajouter la validation capot, batterie et écran externe. Pour qualifier les performances en jeu, exiger une série matérielle complète avec présentation mesurée. Les chiffres imbriqués constituent uniquement un témoin de fonctionnement du chemin client.
