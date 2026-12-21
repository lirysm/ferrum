# Guide CSS personnalisé — Ferrum

Ferrum expose deux feuilles de style utilisateur pour personnaliser librement l'interface et les sites web :

| Fichier | Portée | Emplacement par défaut |
|---|---|---|
| `userChrome.css` | Interface de Ferrum (barre latérale, onglets, dossiers, barres d'outils, menus, palette) | `%LOCALAPPDATA%\Ferrum\chrome\userChrome.css` |
| `userContent.css` | Toutes les pages web visitées (`http://` et `https://`) | `%LOCALAPPDATA%\Ferrum\chrome\userContent.css` |

> Si vous utilisez plusieurs profils, chaque profil possède son propre dossier `chrome\` (accessible depuis **Paramètres → Données et mémoire → Ouvrir le dossier du profil**).

---

## Où éditer et appliquer en direct

1. Ouvrez **`ferrum://settings#css`** (ou cliquez sur l'engrenage → **CSS personnalisé**).
2. Saisissez vos règles dans **userChrome.css** et/ou **userContent.css**.
3. Cliquez sur **Enregistrer** :
   - `userChrome.css` s'applique **instantanément** à l'interface (`shell.html`) et à la palette/menus (`palette.html`).
   - `userContent.css` est injecté dès la création de chaque nouveau document web (rechargez l'onglet pour voir le changement).

Vous pouvez aussi modifier directement les fichiers sur disque avec votre éditeur favori (VS Code, etc.) ; Ferrum les recharge au démarrage suivant.

---

## Variables CSS disponibles (`:root`)

Toutes les variables définies par le thème actif sont utilisables dans `userChrome.css` :

### Thème principal (`ui/common.css` & `src/main.rs`)

| Variable | Description | Exemple par défaut (Graphite) |
|---|---|---|
| `--accent` | Couleur d'accent (sélection, interrupteurs, liens actifs) | `#7ea6e0` |
| `--accent-weak` | Teinte d'accent translucide (16 %) | `color-mix(in srgb, var(--accent) 16%, transparent)` |
| `--bg` | Fond principal de la fenêtre | `#141414` |
| `--bg-image` | Image ou dégradé de fond configuré | `none` |
| `--surface` | Fond des panneaux, cartes et menus | `#1d1d1d` |
| `--surface-hover` | Fond survolé ou onglet actif | `#262626` |
| `--text` | Texte principal | `#e4e4e4` |
| `--text-muted` | Texte secondaire et icônes discrètes | `#8a8a8a` |
| `--border` | Couleur des bordures et séparateurs | `#2a2a2a` |
| `--font` | Police d'interface | `"Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif` |
| `--font-size` | Taille de police de base | `13px` |
| `--radius` | Rayon des coins arrondis | `7px` |
| `--gap` | Espacement entre les panneaux | `6px` |
| `--sidebar-w` | Largeur de la barre latérale | `248px` |
| `--toolbar-h` | Hauteur de la barre d'outils des panneaux | `36px` |
| `--tab-h` | Hauteur d'une ligne d'onglet | `32px` |
| `--pane-border` | Épaisseur de bordure des cadres de page | `1px` |

### Variables de contraste adaptatif (barre latérale & zones raccordées)

Calculées automatiquement par Ferrum (`config::adaptive_sidebar_vars` + `ui/bg.js`) pour garantir la lisibilité sur les fonds clairs, sombres ou chargés :

| Variable | Rôle |
|---|---|
| `--sb-text` | Couleur de texte adaptée au fond réel de la barre |
| `--sb-text-muted` | Couleur secondaire / icônes adaptée (contraste ≥ 4,5:1) |
| `--sb-hover` | Fond au survol dans la barre |
| `--sb-press` | Fond au clic dans la barre |
| `--sb-border` | Bordure subtile dans la barre |
| `--sb-active-bg` | Fond de l'onglet actif dans la barre |

### Variables d'animation

| Variable | Rôle | Valeur par défaut |
|---|---|---|
| `--dur-fast` | Transitions rapides (survol, boutons, menus) | `150ms` |
| `--dur-med` | Transitions moyennes (panneaux, dossiers) | `200ms` |
| `--dur-slow` | Transitions lentes | `240ms` |
| `--ease-out` | Courbe naturelle de sortie | `cubic-bezier(0.22, 1, 0.36, 1)` |
| `--ease-in-out` | Courbe douce aller-retour | `cubic-bezier(0.4, 0, 0.2, 1)` |

> Ces durées passent automatiquement à `0ms` lorsque Windows active « Réduire les animations » (`prefers-reduced-motion: reduce`).

---

## Sélecteurs principaux

### Interface principale (`ui/shell.html`)

| Sélecteur | Élément |
|---|---|
| `#sidebar` | Conteneur de la barre d'onglets (modificateurs : `.icons`, `.top`, `.right`, `.card`, `.hidden`, `.entering`) |
| `#sidebar .inner` | Contenu interne de la barre (marges, fond de carte) |
| `#top` | Ligne supérieure de la barre (bouton replier, recherche) |
| `#essentials` / `.ess` / `.ess.active` | Grille des onglets épinglés (« essentiels ») |
| `#newtab` | Bouton « Nouvel onglet » |
| `#tree` | Liste défilante des dossiers et onglets |
| `.tab` / `.tab.active` / `.tab.inpane` / `.tab.sleeping` | Ligne d'onglet (onglet normal, actif, affiché en split, endormi) |
| `.tab .title` / `.tab .fav` / `.tab .x` | Titre, favicon, bouton de fermeture |
| `#sidebar.icons .tab .xc` | Croix centrée au survol en mode icônes seules |
| `.folder` / `.folder.collapsed` / `.folder.hasactive` | Dossier d'onglets |
| `.fhead` / `.fhead .fname` / `.fhead .ficon` / `.fbody` | En-tête, nom, icône et contenu du dossier |
| `.sgroup` / `.sghead` | Groupe formé automatiquement par la vue fractionnée |
| `#footer` / `.fb` / `.shield` / `#exts` | Pied de barre, boutons d'action (≥ 32 px), bouclier, extensions |
| `#panes` / `.frame` / `.frame.focused` / `.frame.stitched` | Cadres des panneaux de navigation |
| `.toolbar` / `.url` / `.url .host` / `.homebar` | Barre d'outils, barre d'adresse et cadre d'accueil |
| `#strip` / `.winctl` | Bande de titre compacte et boutons réduire / agrandir / fermer |
| `#bmbar` / `.bmi` | Barre de favoris et ses éléments |
| `#updatebar` / `.ub-btn` | Bandeau de mise à jour disponible |
| `.dt-frame` / `.dt-head` | Panneau DevTools intégré |
| `#toast` | Notification discrète en bas de l'interface |
| `.sb-on-dark` / `.sb-on-light` / `.media-scrim` | Classes posées dynamiquement selon la luminosité du fond |

### Palette et menus flottants (`ui/palette.html`)

| Sélecteur | Élément |
|---|---|
| `#addr` / `#bar` / `#q` / `#mode` / `#list` | Barre d'adresse, étiquette de mode et résultats |
| `.item` / `.item.sel` / `.itxt` / `.tsep` / `.group` | Ligne de suggestion, conteneur texte/URL, séparateur et en-tête de groupe |
| `--pal-bg-eff`, `--pal-bw`, `--pal-border`, `--pal-accent`, `--pal-text`, `--pal-muted`, `--pal-icon`, `--pal-url-color`, `--pal-url-size`, `--pal-radius`, `--pal-font-size` | Variables CSS spécifiques à la popup de recherche (`Ctrl+T`) |
| `#menu` / `.mi` / `.mi.sel` / `.mi.danger` | Menus contextuels et entrées |
| `#ab` / `.abitem` / `.exchip` | Panneau de transparence du bloqueur |
| `#bm` | Popup d'ajout/édition de favori (`Ctrl+D`) |
| `#prof` / `.prow` | Sélecteur de profils |

---

## Exemples prêts à copier-coller

### 1. Onglets en forme de pilule avec accent net

```css
.tab, .ess, .fhead, #newtab {
  border-radius: 999px;
}
.ts-fill .tab.active {
  background: color-mix(in srgb, var(--accent) 22%, transparent);
  color: var(--sb-text);
  font-weight: 600;
}
```

### 2. Barre latérale effet verre dépoli (glassmorphism)

```css
#sidebar .inner {
  background: color-mix(in srgb, var(--surface) 58%, transparent);
  backdrop-filter: blur(18px) saturate(1.25);
  border: 1px solid rgba(255, 255, 255, 0.12);
  border-radius: 12px;
  margin: 6px 0 6px 6px;
}
```

### 3. Barre d'onglets ultra-compacte et titres discrets

```css
:root {
  --tab-h: 26px;
  --font-size: 12px;
  --gap: 4px;
}
.tab:not(.active):not(:hover) .title {
  opacity: 0.78;
}
```

### 4. Dossiers mis en valeur avec bordure gauche lumineuse

```css
.fhead {
  font-weight: 600;
  letter-spacing: 0.01em;
}
.fbody {
  border-left: 2px solid var(--fc);
  margin-left: 14px;
  padding-left: 6px;
}
```

### 5. Barre d'adresse centrée et plus arrondie

```css
.url {
  justify-content: center;
  border-radius: 999px;
  background: color-mix(in srgb, var(--bg) 45%, transparent);
}
.frame.focused .url {
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent);
}
```

### 6. Masquer les bannières de consentement ou barres de défilement (dans `userContent.css`)

```css
/* Barres de défilement fines et discrètes sur tous les sites */
::-webkit-scrollbar {
  width: 8px;
  height: 8px;
}
::-webkit-scrollbar-thumb {
  background: rgba(128, 128, 128, 0.35);
  border-radius: 99px;
}
```

### 7. Personnaliser la palette flottante (`Ctrl+L` / `Ctrl+K`)

```css
#bar {
  height: 56px;
}
#q {
  font-size: 16px;
}
.item.sel {
  background: color-mix(in srgb, var(--accent) 20%, transparent);
}
```

---

## Dépannage et réinitialisation

- **Un sélecteur ne s'applique pas** : ajoutez temporairement `!important` pour vérifier la spécificité (ex. `#sidebar.card .tab.active`).
- **Interface illisible ou cassée** : ouvrez `%LOCALAPPDATA%\Ferrum\chrome\userChrome.css`, videz le fichier (ou renommez-le) et relancez Ferrum.
- **Animations désactivées** : vérifiez le réglage Windows *Paramètres → Accessibilité → Effets visuels → Effets d'animation*.
- **Partager un thème** : exportez vos couleurs de `config.json` (section `"theme"`) et votre fichier `userChrome.css`.
