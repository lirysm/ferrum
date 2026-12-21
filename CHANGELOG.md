# Changelog — Ferrum

Toutes les modifications notables de chaque mise à jour sont recensées dans ce fichier (hors version `1.0.0`).
Format inspiré de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/).

---

## [0.3.1] — 2026-12-21

### Corrigé
- **Popup de recherche (`Ctrl+T`) en fenêtre unique** : suppression de la fenêtre OS séparée (`palette_win`) qui apparaissait comme une seconde fenêtre dans Windows (Alt+Tab, gestionnaires de tuiles, capture d'écran). La popup est de nouveau une WebView enfant unique dans Ferrum tout en conservant sa **transparence avec ou sans flou** grâce à un instantané d'arrière-plan en mémoire (`BitBlt` → BMP 24 bits servi sur `/palette-bg`, libéré dès la fermeture de la popup).
- **Basculement clair/sombre synchronisé** : `shell.html`, `newtab.html` et `settings.html` échantillonnent désormais tous la même image complète (`region: null, blur: 0`) afin que la barre d'onglets, la barre d'URL haute, l'accueil et les paramètres changent de thème **strictement au même pourcentage d'assombrissement**.
- **Lisibilité des icônes sur fonds moyennement assombris (30–45 %)** : couleurs adaptatives plus franches (`#ffffff` / `#eef2f8` sur fond sombre, `#0b0d12` / `#181c24` sur fond clair), halo de contraste renforcé (et accentué automatiquement en mode `.media-scrim`), traits SVG légèrement épaissis, et correction des dernières règles CSS qui utilisaient encore `--text-muted` (`.shield.off`, `#strip .title`, `.frame.stitched:not(.focused) .toolbar`, `.ib:disabled`).

---

## [0.3.0] — 2026-12-21

### Ajouté
- **Popup de recherche (`Ctrl+T`) transparente avec flou Acrylic natif** : hébergée dans une fenêtre flottante transparente dédiée (`palette_win`) avec choix entre **flou Acrylic Windows 11** (`DWMSBT_TRANSIENTWINDOW` + `DwmExtendFrameIntoClientArea`) et **transparence nette sans flou**, plus opacité réglable (`8 %` à `100 %`).
- **Personnalisation avancée de la popup `Ctrl+T`** :
  - Couleurs dédiées (fond, bordure, surbrillance de sélection, texte principal, icônes, URLs) et épaisseur de bordure (`0` à `3 px`).
  - URLs en ligne ou empilées sous le titre, taille de police dédiée (`9` à `18 px`) et **séparateur titre / URL personnalisable** avec préréglages (`—`, `·`, `•`, `/`, `|`, `›`, `Aucun`).
  - Étiquette de mode (« Nouvel onglet » / « Commandes ») **masquée par défaut** (réactivable dans les paramètres), plus interrupteurs pour la loupe et les titres de groupes.
- **Refonte complète des paramètres (`ferrum://settings`)** :
  - Rail de navigation groupé (`Interface`, `Navigation`, `Protection`, `Avancé`) avec icônes monochromes sobres et compatibilité des anciennes ancres (`#behavior`, `#language`, `#data`).
  - **Recherche globale instantanée** (`/`) permettant de sauter directement vers la carte concernée avec surbrillance.
  - Présentation en cartes structurées avec contrôles segmentés, 7 tuiles de thèmes alignées sur une ligne, grille de couleurs lisible en 2 colonnes, aperçu interactif de la popup sur scène translucide, création visuelle de profils (pastilles couleur + grille d'icônes) et raccourcis clavier filtrables et classés par catégorie.

### Corrigé
- **Contraste adaptatif sur fonds clairs assombris ou floutés** : dans `ui/bg.js`, l'assombrissement (`dim`) est désormais composé en espace **sRGB avant linéarisation WCAG** (un fond blanc assombri à `65 %` donne une luminance réelle de `~0.10`, classé sombre → icônes blanches `#f5f7fa` bien lisibles). Prise en compte du flou (`blur`) et de la couleur de fond derrière les images semi-transparentes, ainsi que du contraste de `.homebar` sur cadres raccordés.
- **Auto-hauteur des overlays flottants** : les panneaux bloqueur, menus contextuels, favoris et profils s'ajustent exactement à la hauteur de leur contenu sans espace vide.

---

## [0.2.3] — 2026-12-21

### Ajouté
- **Variables de bienvenue documentées & multi-lignes** : grille descriptive cliquable dans **Paramètres → Page d'accueil** (description + aperçu en infobulle pour chaque variable) et prise en charge de `\n`, `{br}` et de la touche Entrée dans le message de bienvenue.
- **Page d'accueil enrichie** :
  - Horloge analogique animée avec aiguilles qui tournent (`Numérique` / `Analogique` / `Les deux`, option trotteuse fluide mise en pause quand l'onglet est caché).
  - **Bloc-notes** et **Widget HTML personnalisé** désormais indépendants et activables simultanément (migration automatique des anciennes notes v0.2.2), avec hauteur réglable du widget HTML.
  - Placement complet : alignement vertical (`En haut` / `Centré` / `En bas`), horizontal (`À gauche` / `Centré` / `À droite`), largeur maximale, nombre de colonnes de widgets, et réorganisation de l'ordre des blocs principaux et des widgets.
- **Sélecteur de polices installées** : détection native Win32 (`EnumFontFamiliesExW`) des polices système et utilisateur Windows, avec recherche instantanée et aperçu typographique dans **Paramètres → Apparence**.
- **Personnalisation des barres de défilement** : préréglages (`Standard`, `Fine`, `Pilule`, `Masquée`), largeur, arrondi, opacité, couleurs du curseur/rail, aperçu en direct et option d'application aux sites web.
- **Popup de recherche (`Ctrl+T`) personnalisable** : nouvelle section dédiée dans les paramètres (position, largeur, hauteur max, arrondi, taille du texte, couleurs, placeholder, mode compact, affichage icônes/URLs/raccourcis, sources de résultats), aperçu en direct et bouton de test immédiat.

### Modifié / Corrigé
- **Inputs lisibles sur fond clair/blanc** : redéfinition complète des surfaces, fonds de champs (`--input-bg`, `--input-focus-bg`, `--input-border`, `--select-bg`), `color-scheme` et accent contrasté (`--ui-accent`, `--accent-fg`) en `body.img-light` / `body.img-dark`, y compris avec le thème *Noir*.
- **Barre d'onglets épurée et boutons carrés uniformes** : suppression des fonds `.media-scrim` et des fonds permanents sur les boutons/essentiels de la barre ; dimensions carrées uniformes (`34×34 px` en mode icônes, `32×32 px` en barre haute).
- **Espace entre panneaux à `0 px`** : suppression automatique des marges et bordures gauche, droite et basse autour des panneaux (seule la barre d'outils / bordure haute reste visible).

---

## [0.2.2] — 2026-12-21

### Ajouté
- **Documentation CSS personnalisée (`CUSTOM-CSS.md`)** : guide complet à la racine du dépôt (variables CSS, sélecteurs `shell.html` et `palette.html`, exemples prêts à copier-coller, dépannage), accessible également depuis **Paramètres → CSS personnalisé**.
- **Changelog (`CHANGELOG.md`)** : historique structuré des changements de chaque release, inclus dans l'installeur Windows et l'archive portable.
- **Page d'accueil ultra-personnalisable** :
  - Option de fond d'écran indépendant entre l'accueil et les paramètres directement dans **Paramètres → Page d'accueil**, avec réglage de flou (`settings_blur`) dédié.
  - Horloge enrichie : format 12h / 24h, affichage des secondes, taille réglable (36 à 112 px), affichage de la date complète.
  - **Mini-calendrier mensuel** navigable (mois précédent / suivant / Aujourd'hui).
  - **Lecteur média intégré** contrôlant la lecture audio/vidéo des onglets actifs (`navigator.mediaSession` / `<video>` / `<audio>`) : lecture/pause, précédent/suivant, muet, accès rapide à l'onglet et sélecteur multi-onglets.
  - **Tableau de bord compact** (profil actif, éléments bloqués, onglets ouverts).
  - **Widget personnalisé** avec deux modes : *Notes rapides* (enregistrement automatique en direct) et *HTML personnalisé* (exécuté dans une iframe sandboxée avec les variables du thème Ferrum).
- **Variables dynamiques pour le message de bienvenue** : `{greeting}`, `{user}`, `{utc}` / `{time}`, `{time(utc+3)}`, `{time(utc-5)}`, `{tz}`, `{date}`, `{day}`, `{month}`, `{year}`, `{week}`, `{day_progress}`, `{blocked}`, `{tabs}`, `{version}`, avec puces cliquables et aperçu en direct dans les paramètres.
- **Nouvel éditeur de raccourcis rapides (style YouTube Studio)** : lignes avec poignée `=` pour réorganiser par glisser-déposer, champs encadrés *Titre* et *URL*, bouton de suppression, et large bouton pilule **+ Ajouter un raccourci**.

### Modifié / Amélioré
- **Contraste adaptatif par zone** (`5f36acc`) : échantillonnage par région réelle du fond (en tenant compte du recadrage `cover`) pour `#top`, `#essentials`, `#newtab`, `#tree`, `#footer`, `#strip` et les barres d'outils raccordées, voile dépoli automatique (`.media-scrim`) sur les fonds contrastés, et panneau latéral de paramètres en verre dépoli.
- **Optimisation majeure de la mémoire (RAM)** :
  - Drapeaux Chromium allégés (`--process-per-site`, désactivation des services/fonctionnalités Edge inutilisés, `--js-flags=--optimize-for-size`, cache disque borné).
  - Création paresseuse de la palette flottante et de l'overlay latéral (au premier usage au lieu du démarrage).
  - Suspension (`MemoryUsageTargetLevel::Low` + `TrySuspend`) puis déchargement automatique de `palette`, `home` et `sidebar_overlay` lorsqu'ils sont inutilisés.
  - Libération des tampons temporaires après le chargement du cache `adblock-rust` et purge périodique du working set Windows (`SetProcessWorkingSetSize`).

### Mesure RAM
- Avant (`v0.2.1`, profil réchauffé, *Task Manager Private Working Set*) : **272,6 Mo** (11 processus : `ferrum.exe` 23,8 Mo, `msedgewebview2` main 75,0 Mo, GPU 23,4 Mo, 3 renderers internes 45,4 Mo, 2 extensions 92,7 Mo, services 12,4 Mo).
- Après (`v0.2.2`, mêmes conditions, page d'accueil avec extensions préinstallées) : **155,3 Mo** à 15 s (8 processus), puis **107,5 Mo** stabilisé à 40 s (7 processus : `ferrum.exe` 2,5 Mo, `msedgewebview2` main 44,9 Mo, GPU 22,8 Mo, 1 seul renderer interne 26,4 Mo, services 10,9 Mo) — soit **-165,1 Mo (-60,6 %)**.

---

## [0.2.1] — 2026-12-21

### Ajouté
- **Fonds animés** : prise en charge des vidéos `.mp4`, `.webm`, `.ogg`, `.mov` et GIF animés en arrière-plan (accueil, paramètres, interface) avec streaming HTTP `206 Partial Content` (`Range`) et sélecteur natif Windows (`IFileOpenDialog`).
- **Fond partagé & raccordé** : options pour partager le même fond entre l'accueil et les paramètres (`settings_same_background`) et raccorder visuellement une image ou vidéo continue entre la barre d'onglets et l'accueil/les paramètres (`link_sidebar_background`).
- **Bouton Accueil** dans la barre d'outils de chaque panneau.
- **Superposition de la barre masquée** : option `sidebar_hover_overlay` permettant à la barre de glisser au-dessus de la page au survol sans décaler le contenu, avec animation fluide.

### Corrigé
- **Mode icônes seules** : la croix de fermeture remplace désormais l'icône au survol de l'onglet actif (corrige le rognage du premier onglet).
- **Coins arrondis inférieurs** : découpe native GDI (`SetWindowRgn`) appliquée aux WebViews enfants.
- **Contraste adaptatif** : adaptation automatique des couleurs de texte/icônes de la barre d'onglets selon la luminance du fond.
- **Animations** : transition fluide d'apparition/disparition de la barre masquée au survol.

---

## [0.2.0] — 2026-12-21

### Ajouté
- **Mises à jour automatiques (`src/updater.rs`)** : vérification sur GitHub Releases au démarrage (désactivable), bandeau de notification en haut de fenêtre, téléchargement et lancement automatique de l'installeur Windows, et section dédiée dans **Paramètres → Recherche et démarrage**.
- **Logo officiel** : intégration du concept n°3 (*Goutte de fer*) dans l'exécutable (`.ico`), l'interface (`icon.svg`, `icon-16.svg`) et le dépôt.
- **Lots 3 à 6** :
  - **Favoris** (`Ctrl+D`, `Ctrl+Maj+O`) avec dossiers, barre dédiée et import depuis Chrome, Edge, Brave, Vivaldi, Firefox (`.jsonlz4`) et HTML.
  - **Historique** (`Ctrl+H`) avec recherche, filtres par date et suppression individuelle ou par plage.
  - **Navigation privée** (`Ctrl+Maj+N`) avec fenêtre distincte et nettoyage automatique à la fermeture.
  - **Multi-profils** (nom, couleur, icône, isolation complète des données, extensions, favoris et historique).
  - **DevTools intégrés** (`F12` / `Ctrl+Maj+I`) ancrés en bas ou à droite, redimensionnables.
  - **Choix du GPU** (Automatique / Économie d'énergie / Haute performance) avec indicateur de redémarrage requis.
  - **Extensions préinstallées** : uBlock Origin Lite (MV3) et Privacy Badger activées par défaut et désactivables.
  - **Transparence du bloqueur** : détail des éléments bloqués par domaine, type, règle et extension, avec autorisation au cas par cas.
  - **Animations cohérentes** (150–240 ms) respectant `prefers-reduced-motion`.
  - **Internationalisation (i18n)** français / anglais avec détection système, repli anglais et préparation Crowdin/Weblate (`CONTRIBUTING-TRANSLATIONS.md`).
- **Lots 1 et 2** :
  - Corrections : double-clic barre de titre, redimensionnement en direct de la barre latérale sans refermer les dossiers, ancrage des popups d'extension, interception des `.crx` et du bouton *Ajouter à Chrome*, filtrage adblock sans casser les requêtes POST, fond carré en mode icônes.
  - Barre d'onglets horizontale optionnelle (*En haut*), groupes automatiques pour la vue fractionnée, page d'accueil sans onglet, icônes du pied agrandies (32 px).

---

## [0.1.0] — 2026-12-20

### Ajouté
- Première version de **Ferrum**, navigateur léger en Rust (`tao`, `wry`, WebView2, `adblock-rust`).
- Onglets verticaux, dossiers imbriqués (couleur, icône, glisser-déposer), onglets épinglés (« essentiels »).
- Vue fractionnée jusqu'à 4 panneaux (colonnes, lignes, grille 2×2, principal + pile).
- Bloqueur intégré `adblock-rust` (EasyList, EasyPrivacy, uBlock Origin, Liste FR, Peter Lowe, scriptlets et filtrage cosmétique).
- Support des extensions Chrome Manifest V3 via WebView2.
- 7 thèmes prédéfinis, raccourcis clavier configurables, `userChrome.css` et `userContent.css`.
- Installeur Inno Setup et workflow GitHub Actions de publication.
