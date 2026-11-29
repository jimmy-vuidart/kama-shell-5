# NEW_DESIGN.md — Spécification de refonte visuelle de Coquille

Ce document décrit de manière exhaustive la direction artistique, les tokens CSS, l'architecture d'éclairage réactif à la souris (`--shine-x`), les animations et les ajustements de structure à implémenter dans **Coquille**, en s'appuyant sur le prototype de référence `coquille-shell.html`.

---

## 1. Principes directeurs & Gestion des thèmes

### 1.1. Deux thèmes officiels
Coquille propose **deux thèmes de couleurs** sélectionnables par l'utilisateur :
1. **`gold` — Or Métallique** *(thème par défaut recommandé)* : obsidienne-onyx chaleureuse, verre fumé et surfaces en or satiné brossé.
2. **`hyperdrive` — Hyperdrive** : obsidienne-indigo profonde à fort contraste avec accents néon électriques distincts par zone fonctionnelle.

### 1.2. Règle d'intégration du sélecteur de thème
* **NE PAS reproduire** la pilule flottante en haut à droite présente dans `coquille-shell.html` (elle ne sert qu'au comparateur de prototypage).
* Le choix du thème (`Or Métallique` / `Hyperdrive`) doit être intégré dans le menu **Options / Paramètres** de l'application et persisté (configuration utilisateur / stockage local).
* L'application du thème repose sur l'attribut `data-theme="gold"` ou `data-theme="hyperdrive"` posé sur `<body>` (ou `:root`).

### 1.3. Philosophie lumineuse
* L'interface doit être **richement éclairée dès le repos** (jamais un effet « lampe torche sur un écran noir »).
* Les bordures supérieures métalliques/néon et la brillance des boutons actifs sont déjà visibles à leur position de repos (`24%` depuis la gauche).
* La souris vient **déplacer avec fluidité** cette zone de brillance spéculaire sans ajouter de seconde source lumineuse.

---

## 2. Tokens CSS complets des deux thèmes

### 2.1. Tokens structurels partagés (`:root`)
```css
--font-sans: system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
--sidebar-w: 64px;
--radius-xl: 18px;
--radius-lg: 14px;
--radius-md: 10px;
--radius-sm: 8px;
--radius-pill: 999px;
--ease-spring: cubic-bezier(0.22, 1, 0.36, 1);
```
* Tous les horaires, compteurs, dates et paginations utilisent `font-variant-numeric: tabular-nums`.

---

### 2.2. Thème `gold` — Or Métallique (`data-theme="gold"`)

#### Fond, micro-grille & orbes ambiantes
```css
--bg-base: #0b0907;
--bg-grad: radial-gradient(ellipse 92% 72% at 52% 0%, #241b11 0%, #14100b 52%, #0b0907 100%);
--grid-color: rgba(245, 201, 106, 0.048); /* grille 44px × 44px masquée radialement */

--orb-1: rgba(245, 201, 106, 0.19);
--orb-2: rgba(184, 134, 43, 0.15);
--orb-3: rgba(255, 243, 196, 0.10);
```

#### Surfaces verre fumé & bordures
```css
--panel-bg: rgba(22, 18, 13, 0.74);
--sidebar-bg: rgba(16, 13, 10, 0.86);
--popover-bg: rgba(22, 18, 13, 0.92);
--tile-bg: rgba(255, 243, 196, 0.06);
--tile-hover-bg: rgba(255, 243, 196, 0.105);

--border-rest: rgba(212, 164, 66, 0.28);
--border-soft: rgba(255, 243, 196, 0.13);
--panel-shadow: 0 18px 42px rgba(0, 0, 0, 0.56), inset 0 1px 0 rgba(255, 243, 196, 0.12);
```

#### Typographie & accents
```css
--text-main: #fbf7ef;
--text-secondary: rgba(244, 234, 214, 0.86);
--text-muted: rgba(202, 186, 156, 0.70);

--accent: #f5c96a;
--accent-strong: #fff8dc;
--accent-soft: rgba(245, 201, 106, 0.20);
```

#### Tokens purs de brillance spéculaire (`--shine-x`)
```css
--border-dim: rgba(158, 111, 30, 0.34);
--border-mid: rgba(212, 164, 66, 0.62);
--shine-peak: #fff8dc;
--bloom-color: rgba(245, 201, 106, 0.032); /* Halo volontairement très subtil */

--btn-shine-edge: rgba(245, 201, 106, 0.09);
--btn-shine-core: rgba(255, 248, 220, 0.24);
--active-shine-core: rgba(255, 250, 224, 0.74);
```

#### Base métal brossé uniforme des éléments actifs (sans reflet figé)
```css
--active-base-bg:
  repeating-linear-gradient(
    0deg,
    rgba(255, 255, 255, 0.028) 0px,
    rgba(255, 255, 255, 0.028) 1px,
    rgba(0, 0, 0, 0.028) 1px,
    rgba(0, 0, 0, 0.028) 2px
  ),
  linear-gradient(135deg, #b5852a 0%, #cf9f3e 50%, #b5852a 100%);
--active-text: #141009;               /* Contraste élevé obligatoire sur l'or */
--active-sub: rgba(20, 16, 9, 0.78);
--active-border: rgba(255, 245, 212, 0.68);
--active-shadow: 0 6px 20px rgba(212, 164, 66, 0.28);
```

#### Tokens sémantiques (`gold`)
```css
/* Ticket en Attente (FOUNDRY-28) */
--attente-bg: linear-gradient(135deg, #c29132 0%, #e0b24f 50%, #c29132 100%);
--attente-text: #141009;
--attente-border: rgba(255, 246, 214, 0.72);
--attente-bar: #f5c96a;
--attente-row-bg: linear-gradient(90deg, rgba(245, 201, 106, 0.14), rgba(22, 18, 13, 0.46) 62%);

/* Ticket en Revue */
--revue-bg: rgba(52, 168, 122, 0.18);
--revue-text: #8ce8c1;
--revue-border: rgba(94, 212, 162, 0.42);

/* Prochain événement Agenda (.hero) */
--hero-bg: linear-gradient(135deg, rgba(245, 201, 106, 0.17), rgba(22, 18, 13, 0.72));
--hero-bar: #f5c96a;
--hero-border: rgba(245, 201, 106, 0.44);
```

---

### 2.3. Thème `hyperdrive` — Hyperdrive (`data-theme="hyperdrive"`)

#### Fond, micro-grille & orbes ambiantes
```css
--bg-base: #06070d;
--bg-grad: radial-gradient(ellipse 92% 72% at 52% 0%, #161d40 0%, #0c0f1d 52%, #06070d 100%);
--grid-color: rgba(0, 240, 255, 0.052);

--orb-1: rgba(0, 240, 255, 0.19);
--orb-2: rgba(255, 46, 147, 0.17);
--orb-3: rgba(157, 78, 221, 0.20);
```

#### Surfaces verre sombre & bordures
```css
--panel-bg: rgba(14, 18, 35, 0.74);
--sidebar-bg: rgba(10, 13, 25, 0.87);
--popover-bg: rgba(13, 17, 34, 0.93);
--tile-bg: rgba(255, 255, 255, 0.055);
--tile-hover-bg: rgba(0, 240, 255, 0.11);

--border-rest: rgba(0, 240, 255, 0.30);
--border-soft: rgba(180, 215, 255, 0.14);
--panel-shadow: 0 18px 44px rgba(0, 0, 0, 0.64), 0 0 28px rgba(157, 78, 221, 0.14), inset 0 1px 0 rgba(255, 255, 255, 0.13);
```

#### Typographie, brillance par défaut & base active
```css
--text-main: #f4f8ff;
--text-secondary: rgba(218, 232, 255, 0.88);
--text-muted: rgba(160, 184, 226, 0.70);

--accent: #00f0ff;
--accent-strong: #dffeff;
--accent-soft: rgba(0, 240, 255, 0.20);

--border-dim: rgba(0, 240, 255, 0.30);
--border-mid: rgba(0, 240, 255, 0.68);
--shine-peak: #ffffff;
--bloom-color: rgba(0, 240, 255, 0.035); /* Halo très subtil */

--btn-shine-edge: rgba(0, 240, 255, 0.11);
--btn-shine-core: rgba(224, 254, 255, 0.28);
--active-shine-core: rgba(255, 255, 255, 0.72);

--active-base-bg: linear-gradient(135deg, #0088b8 0%, #00a8d6 50%, #3b49df 100%);
--active-text: #ffffff;
--active-sub: rgba(235, 248, 255, 0.90);
--active-border: rgba(165, 250, 255, 0.72);
--active-shadow: 0 6px 24px rgba(0, 240, 255, 0.30);
```

#### Tokens sémantiques (`hyperdrive`)
```css
--attente-bg: rgba(255, 159, 28, 0.24);
--attente-text: #ffd485;
--attente-border: rgba(255, 159, 28, 0.68);
--attente-bar: #ff9f1c;
--attente-row-bg: linear-gradient(90deg, rgba(255, 159, 28, 0.16), rgba(14, 18, 35, 0.48) 62%);

--revue-bg: rgba(0, 245, 160, 0.18);
--revue-text: #72ffce;
--revue-border: rgba(0, 245, 160, 0.48);

--hero-bg: linear-gradient(135deg, rgba(0, 245, 160, 0.18), rgba(14, 18, 35, 0.74));
--hero-bar: #00f5a0;
--hero-border: rgba(0, 245, 160, 0.48);
```

#### Surcharges d'accents par zone (`[data-accent]` en Hyperdrive)
| Zone | `data-accent` | `--accent` | `--border-dim` | `--border-mid` | `--bloom-color` |
| :--- | :--- | :--- | :--- | :--- | :--- |
| Vie Quotidienne, Recherche, Popovers, Capsule | `cyan` | `#00f0ff` | `rgba(0, 240, 255, 0.30)` | `rgba(0, 240, 255, 0.70)` | `rgba(0, 240, 255, 0.035)` |
| Jeux & pagination jeux | `magenta` | `#ff2e93` | `rgba(255, 46, 147, 0.32)` | `rgba(255, 46, 147, 0.74)` | `rgba(255, 46, 147, 0.035)` |
| Tâches des projets & tickets | `violet` | `#9d4edd` | `rgba(157, 78, 221, 0.34)` | `rgba(185, 117, 255, 0.76)` | `rgba(157, 78, 221, 0.035)` |
| Agenda · 7 jours & tuile `.hero` | `emerald` | `#00f5a0` | `rgba(0, 245, 160, 0.30)` | `rgba(0, 245, 160, 0.72)` | `rgba(0, 245, 160, 0.035)` |
| Bouton Éteindre (Power) | `crimson` | — | `rgba(255, 46, 99, 0.36)` | `rgba(255, 46, 99, 0.76)` | *(reflet bouton rose/crimson)* |

---

## 3. Système de brillance spéculaire réactive à la souris (`--shine-x`)

C'est le cœur visuel de cette refonte. Il doit être implémenté **exactement** selon l'architecture ci-dessous pour garantir la fluidité et éviter les bugs CSS classiques.

### 3.1. Règle d'architecture CSS critique (anti-blocage)
> **INTERDICTION ABSOLUE :** ne jamais référencer `var(--shine-x)` à l'intérieur d'une autre custom property définie sur `:root` ou `body` (par exemple `--top-border-grad: linear-gradient(... var(--shine-x) ...)`).
> En CSS, une variable calculée sur `:root` est résolue une fois au niveau de `:root` et **ne se recalcule pas** lorsque `--shine-x` change sur un élément enfant.

**Règle à suivre :**
* Ne stocker sur `:root`, `body` et `[data-accent]` que des **couleurs pures**.
* Déclarer tous les dégradés contenant `var(--shine-x, 24%)` **directement** sur les pseudo-éléments `::before` et `::after` des composants concernés.

### 3.2. Classes et couches CSS exactes

Tout élément réactif reçoit la classe `.metallic-track` :
```css
.metallic-track {
  position: relative;
  overflow: hidden;
  isolation: isolate;
  --shine-x: 24%;
}
```
Tous les enfants directs de l'élément (`.metallic-panel > *`, `.metallic-section > *`, `.metallic-btn > *`) doivent avoir `position: relative; z-index: 2;` pour rester au-dessus des halos et reflets de fond.

#### A. Panneaux principaux (`.metallic-panel`)
*Appliqué aux 4 cartes du tableau de bord, à la barre de recherche, au Centre de contrôle et au Centre de notifications.*
* **`::before` (liseré supérieur brillant de `2px`) :**
  ```css
  height: 2px; top: 0; left: 0; right: 0; z-index: 5; pointer-events: none; border-radius: inherit;
  background: linear-gradient(
    90deg,
    var(--border-dim) 0%,
    var(--border-mid) calc(var(--shine-x, 24%) - 22%),
    var(--shine-peak) var(--shine-x, 24%),
    var(--border-mid) calc(var(--shine-x, 24%) + 22%),
    var(--border-dim) 100%
  );
  ```
* **`::after` (halo lumineux mobile très subtil sous la bordure) :**
  ```css
  height: 26px; top: 0; left: 0; right: 0; z-index: 1; pointer-events: none; opacity: 0.75;
  background: radial-gradient(
    140px 26px at var(--shine-x, 24%) 0%,
    var(--bloom-color) 0%,
    transparent 100%
  );
  ```

#### B. Sections internes (`.metallic-section`)
*Appliqué aux tickets `FOUNDRY-*`, à la ligne de tâche `VIE QUOTIDIENNE`, à la tuile `.hero` de l'agenda et aux cartes de notifications.*
* **`::before` (liseré supérieur de `2px`) :** identique aux panneaux avec `opacity: 0.92` et un étalement de `±24%` autour de `--shine-x`.
* **`::after` (halo ultra-discret) :**
  ```css
  height: 16px; top: 0; left: 0; right: 0; z-index: 1; pointer-events: none; opacity: 0.35;
  background: radial-gradient(
    100px 16px at var(--shine-x, 24%) 0%,
    var(--bloom-color) 0%,
    transparent 100%
  );
  ```

#### C. Boutons et tuiles inactifs (`.metallic-btn`)
*Appliqué aux tuiles du Centre de contrôle, aux 6 boutons d'actions rapides, aux boutons chips (`>`, `3 écrans`), à la pagination jeux/applis, au bouton `Tout effacer` et aux moitiés de la capsule scindée.*
* **`::before` (filet supérieur de `1.5px`) :** `opacity: 0.85`, étalement `±26%` autour de `--shine-x`.
* **`::after` (reflet diagonal subtil sur le corps du bouton) :**
  ```css
  inset: 0; z-index: 1; pointer-events: none; border-radius: inherit;
  background: linear-gradient(
    108deg,
    transparent calc(var(--shine-x, 24%) - 28%),
    var(--btn-shine-edge) calc(var(--shine-x, 24%) - 14%),
    var(--btn-shine-core) var(--shine-x, 24%),
    var(--btn-shine-edge) calc(var(--shine-x, 24%) + 14%),
    transparent calc(var(--shine-x, 24%) + 28%)
  );
  ```

#### D. Boutons et tuiles actifs (`.metallic-btn.active` / `.selected`) — Zéro double brillance !
* **Problème évité :** si le fond du bouton contient déjà un dégradé clair figé à gauche, on voit deux zones brillantes dès que la souris passe dessus.
* **Solution obligatoire :**
  1. Le fond du bouton utilise exclusivement `--active-base-bg` (une surface or satiné brossé ou néon **parfaitement uniforme**, sans zone blanche figée).
  2. `::before` est étendu à tout le bouton (`inset: 0; height: auto; z-index: 1; opacity: 1`) et porte **l'unique faisceau spéculaire mobile** :
     ```css
     background: linear-gradient(
       108deg,
       transparent calc(var(--shine-x, 24%) - 26%),
       var(--active-shine-core) var(--shine-x, 24%),
       transparent calc(var(--shine-x, 24%) + 26%)
     );
     ```
  3. `::after` est désactivé (`display: none`).
  * Résultat : au repos, la brillance unique est à `24%` (gauche) ; dès que la souris survole le bouton, cette même brillance glisse sous le curseur sans rien laisser derrière elle, puis revient en douceur à `24%` à la sortie.

### 3.3. Moteur JavaScript de suivi fluide (`requestAnimationFrame`)
* **Paramètres :**
  * Position de repos : `REST_X = 24` (`24%`).
  * Facteur de lissage (interpolation linéaire) : `LERP = 0.16`.
  * Bornage horizontal au survol : `[4%, 96%]`.
* **Capture globale du curseur :**
  * Écouter à la fois `pointermove` et `mousemove` (en mode `{ passive: true }`) sur `window` pour mettre à jour `(mouseX, mouseY)` et `isPointerInWindow = true`.
  * Sur `document` `mouseleave` et `window` `blur`, passer `isPointerInWindow = false` afin que tous les éléments reviennent proprement à `24%`.
* **Boucle d'animation continue :**
  * Stocker l'état par élément dans une `WeakMap` (`{ current: 24, target: 24, initialized: false }`).
  * À chaque frame `requestAnimationFrame`, parcourir les éléments `.metallic-track` visibles (`rect.width > 0 && rect.height > 0` via `getBoundingClientRect()`). Ce scan dynamique garantit que les popovers ouverts/fermés et les cartes de notifications ajoutées/supprimées fonctionnent immédiatement sans réenregistrement manuel.
  * Si le pointeur est dans le rectangle de l'élément :
    `target = Math.max(4, Math.min(96, ((mouseX - rect.left) / rect.width) * 100))`
    Sinon : `target = REST_X`.
  * Interpoler : `state.current += (state.target - state.current) * LERP`.
  * N'écrire `el.style.setProperty('--shine-x', state.current.toFixed(2) + '%')` que si `Math.abs(state.current - state.target) > 0.05 || hovered || !state.initialized`, puis fixer exactement `state.target` une fois stabilisé pour éviter les repaints inutiles au repos.

---

## 4. Animations ambiantes & Micro-interactions

* **Orbes d'arrière-plan (`.orb-1`, `.orb-2`, `.orb-3`) :** `filter: blur(92px)`, dérive lente en boucle alternée (`24s`, `30s`, `27s`) via `translate3d(38px, -24px, 0) scale(1.07)`.
  * **Accessibilité :** désactiver l'animation des orbes sous `@media (prefers-reduced-motion: reduce)`.
* **Micro-grille architecturale :** quadrillage `44px × 44px` avec `mask-image: radial-gradient(ellipse 88% 82% at 52% 42%, #000 36%, transparent 100%)`.
* **Case à cocher `VIE QUOTIDIENNE` :** au clic, passage au fond actif + léger rebond (`scale(1.08)`) + onde lumineuse circulaire (`.sparkle-burst`, `480ms --ease-spring`, `scale(0.4)` → `scale(1.65)` avec fondu à `0`).
* **Vignettes `JEUX` :** soulèvement `-2px`, zoom lent sur l'artwork (`scale(1.07)` en `340ms --ease-spring`) et apparition en fondu (`180ms`) d'une pilule `▶ Jouer` centrée reprenant `--active-base-bg`.
* **Popovers :** apparition douce (`opacity: 0 → 1`, `translateY(10px) scale(0.98)` → `translateY(0) scale(1)` en `180ms --ease-spring`).
* **Icônes du lanceur `APPLICATIONS` :** soulèvement `-3px` au survol avec apparition d'un fond verre très léger (`--tile-bg`).

---

## 5. Structure & Ajustements fonctionnels de l'interface

### 5.1. Barre latérale gauche (`64px`, pleine hauteur)
* **Haut :** bouton grille `3×3` (`40px`), puis horloge centrée (`15:19` / `SAM 28`, `tabular-nums`).
* **Dock d'applications épinglées :** aligné **tout en haut** juste sous l'horloge (8 icônes `42px`).
  * **Suppression définitive du bloc IA dans le dock.**
  * Indicateur vertical actif (`3px × 14px`) sur le bord gauche pour les applis en cours, pastille rouge de notification sur Discord, tooltip glissant à droite au survol.
* **Milieu :** espace libre extensible (`flex: 1`).
* **Bas :**
  1. Pilule tray compacte (Discord avec pastille rouge + Steam).
  2. **Capsule inférieure scindée (`46px` de large, `border-radius: 16px`) :**
     * **Moitié haute (Cloche) :** badge numérique compteur (style `--active-base-bg`, **complètement masqué quand le compteur vaut `0`**). Ouvre le **Centre de notifications**.
     * **Moitié basse (Wi-Fi + Volume) :** ouvre le **Centre de contrôle**.

### 5.2. Centre de contrôle & Centre de notifications (Popovers)
* **Comportement commun :** ancrés en bas à gauche à côté de la barre (`left: 76px; bottom: 14px; width: 348px`), ouverture **mutuellement exclusive**, fermeture au clic extérieur ou via la touche `Échap`. Les deux popovers sont des `.metallic-panel`.
* **Centre de contrôle :**
  * Grille 2 colonnes de **5 tuiles toggle** (`.metallic-btn`) : `Réseau`, `Bluetooth`, `Ne pas déranger`, `Éclairage nocturne`, `Thème sombre`.
  * **Curseur Volume** avec bouton `>` ouvrant un tiroir 2 colonnes (`Casque` / `Enceintes`, `.metallic-btn.selected`).
  * **Curseur Luminosité** avec bouton cyclique (`3 écrans` → `21:9 Central` → `Écrans latéraux`).
  * **Ligne profil** (avatar circulaire en `--active-base-bg` + `Jimmy` / `Compte local`).
  * **6 boutons d'actions rapides** (Capture d'écran, Paramètres, Déconnexion, Veille, Redémarrer, Éteindre en teinte `crimson`).
* **Centre de notifications :**
  * En-tête avec point lumineux, titre `Notifications` et bouton `Tout effacer` (`.metallic-btn`).
  * Liste de cartes (`.metallic-section`) fermables individuellement (`×`), basculant automatiquement sur un état vide centré (`Aucune notification`) lorsque la liste est vide.

### 5.3. Espace principal (16:9 & 21:9)
* **Barre de recherche centrée (`max-width: 450px`) :** `.metallic-panel` arrondi en pilule, halo de focus `box-shadow: 0 0 0 3px var(--accent-soft)`. Filtre en direct la grille `APPLICATIONS` et met en évidence les cartes correspondantes dans `JEUX` (les non-correspondantes passent à `opacity: 0.30`).
* **Tableau de bord 2×2 (`grid-template-columns: 1fr 1.28fr`, `gap: 14px`) :**
  1. **`VIE QUOTIDIENNE`** (`cyan`) : compteur dynamique (`1 restante` / `0 restante`) + ligne de tâche `.metallic-section`.
  2. **`JEUX`** (`magenta`) : pagination `< 1/4 >`, grille `3×2` de bannières `76px` avec temps de jeu en pilule verre fumé.
  3. **`TÂCHES DES PROJETS`** (`violet`) : liste de tickets `.metallic-section`. Les tickets en **`Attente`** (ex. `FOUNDRY-28`) ont une bordure gauche de `3px` (`--attente-bar`), un fond dégradé (`--attente-row-bg`) et un badge doré/ambre contrasté ; les tickets en **`Revue`** ont un badge jade/émeraude discret.
  4. **`AGENDA · 7 JOURS`** (`emerald`) : grille `2×3`. Seul le **prochain événement imminent** reçoit la classe `.hero` (`.metallic-section` + bordure gauche `3px` `--hero-bar` + fond `--hero-bg`), les autres restant plus sobres.
* **Lanceur `APPLICATIONS` (sans carte) :** grille `8×3` d'icônes `42px` posées directement sur le fond, en-tête avec compteur et pagination `‹ 1 2 3 4 ›` (`.metallic-btn`).

---

## 6. Checklist de validation pour l'agent d'implémentation

- [ ] Implémenter les tokens complets des thèmes `gold` (Or Métallique) et `hyperdrive` (Hyperdrive) sur `data-theme`.
- [ ] Placer le sélecteur de thème dans les **Options / Paramètres** avec persistance (ne pas reprendre la pilule flottante du prototype).
- [ ] Appliquer la règle CSS critique : **aucun `var(--shine-x)` dans les variables de `:root` / `body`** ; déclarer tous les dégradés `--shine-x` directement sur `::before` et `::after`.
- [ ] Vérifier le dosage très subtil du halo mobile (`--bloom-color` à `0.032` en Or / `0.035` en Hyperdrive, hauteur `26px` / `opacity: 0.75` sur panneaux et `16px` / `opacity: 0.35` sur sections).
- [ ] Vérifier l'absence totale de **double brillance** sur les boutons actifs (base satinée uniforme + `::before` unique + `::after { display: none }`).
- [ ] Implémenter le moteur global `pointermove` + `mousemove` + `requestAnimationFrame` + `WeakMap` (`REST_X = 24`, `LERP = 0.16`, retour doux à `24%` sur sortie / `mouseleave` / `blur`).
- [ ] Mettre à jour la barre latérale : dock aligné en haut, **zéro bloc IA**, capsule inférieure scindée (Cloche vs Wi-Fi/Volume).
- [ ] Implémenter les popovers mutuellement exclusifs **Centre de contrôle** et **Centre de notifications** avec fermeture clic extérieur et `Échap`.
- [ ] Vérifier le contraste (`#141009` sur toutes les surfaces dorées actives), `tabular-nums` sur tous les chiffres/horaires, et `prefers-reduced-motion`.