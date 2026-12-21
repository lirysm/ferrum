# Ferrum

Navigateur léger écrit en Rust, inspiré de Zen et Helium : onglets verticaux, dossiers
d'onglets, split view jusqu'à 4 panneaux, bloqueur intégré, extensions Chrome,
raccourcis configurables, thème et CSS entièrement personnalisables.

<p>
  <img src="docs/accueil.png" width="49%" alt="Page d'accueil avec image de fond">
  <img src="docs/parametres.png" width="49%" alt="Paramètres">
</p>

*Ferrum* est le mot latin pour « fer » (symbole **Fe**) : la rouille — *rust* — est de l'oxyde de fer.

## Installer

**Windows 10 / 11 (64 bits)** — téléchargez la dernière version sur la page
[**Releases**](../../releases/latest) :

- `Ferrum-x.y.z-setup.exe` : installeur, sans droits administrateur (menu Démarrer, désinstallation via Paramètres Windows) ;
- `Ferrum-x.y.z-portable.zip` : à décompresser n'importe où, puis lancer `ferrum.exe`.

Ferrum utilise le runtime **Microsoft Edge WebView2**, déjà présent sur Windows 11 et sur la plupart des
Windows 10 à jour. S'il manque, l'installeur propose de l'obtenir
([lien direct](https://developer.microsoft.com/microsoft-edge/webview2/)).

Au premier lancement, les listes de blocage (~10 Mo) sont téléchargées en arrière-plan.
Le binaire n'étant pas signé, Windows SmartScreen peut afficher un avertissement : « Informations complémentaires » → « Exécuter quand même ».

À l'ouverture, Ferrum vérifie automatiquement les nouvelles versions sur GitHub Releases (désactivable dans Paramètres → Recherche et démarrage) et affiche un bandeau pour télécharger et lancer la mise à jour (installeur Windows) ou ouvrir la page de la release (version portable).

## Compiler depuis les sources

Prérequis : [Rust](https://rustup.rs) (toolchain MSVC) et Windows.

```powershell
git clone <url-du-dépôt> ferrum
cd ferrum
cargo run --release
```

Installeur : installer [Inno Setup 6](https://jrsoftware.org/isinfo.php), puis
`iscc installer\ferrum.iss` (résultat dans `dist\`). Publier une version : mettre à jour `version` dans
`Cargo.toml` puis pousser un tag `vX.Y.Z` — GitHub Actions compile et publie l'installeur et le zip.

Le profil est stocké dans `%LOCALAPPDATA%\Ferrum` (modifiable avec la variable `FERRUM_PROFILE`).
`FERRUM_LOG=1` écrit un journal de debug dans `ferrum.log` du profil.

## Documentation

- [`CHANGELOG.md`](CHANGELOG.md) — historique des modifications pour chaque mise à jour (hors v1.0.0) ;
- [`CUSTOM-CSS.md`](CUSTOM-CSS.md) — guide complet pour personnaliser `userChrome.css` et `userContent.css` (variables, sélecteurs, exemples) ;
- [`CONTRIBUTING-TRANSLATIONS.md`](CONTRIBUTING-TRANSLATIONS.md) — ajouter ou améliorer une traduction (FR/EN et langues communautaires).

## Fonctionnalités

| Demande | Implémentation |
|---|---|
| Extensions Chrome | Moteur Chromium de WebView2 avec `AreBrowserExtensionsEnabled`. Installation **directe depuis le Chrome Web Store** (bouton « Ajouter à Ferrum » sur une fiche, ou URL / ID dans Paramètres → Extensions), ou depuis un dossier décompressé. uBlock Origin Lite et Privacy Badger sont préinstallés et désactivables. |
| Adblocker | `adblock-rust` (le moteur de Brave) : EasyList, EasyPrivacy, listes uBlock Origin, Liste FR, Peter Lowe. Filtrage réseau de chaque requête **y compris les iframes**, redirections neutres (`noop.js`…), **scriptlets uBO** (`##+js`, via la bibliothèque AdGuard) et règles cosmétiques injectés au tout début du document. Panneau dédié (clic sur le bouclier) avec détail des éléments bloqués et autorisation au cas par cas. |
| Très personnalisable | 7 thèmes, chaque couleur / arrondi / espacement / bordure / police modifiable en direct, barre à gauche, à droite ou en haut, fondue ou en panneau séparé, 3 styles d'onglet actif, mode compact, **fonds statiques et animés** (PNG, JPG, GIF, MP4, WebM, dégradés) partagés ou raccordés, page d'accueil riche (horloge 12/24h, date, calendrier, lecteur média, tableau de bord, notes ou HTML sandboxé, variables de bienvenue `{user}` / `{time(utc+3)}`…), éditeur de raccourcis rapides par glisser-déposer, `userChrome.css` et `userContent.css` (voir [`CUSTOM-CSS.md`](CUSTOM-CSS.md)). |
| Barre latérale réductible | Complète → icônes seules → masquée (`Ctrl+B`, ou en glissant son bord). Masquée, elle réapparaît au survol du bord de la fenêtre. |
| Barre de titre intégrée | Plus de barre Windows : les boutons réduire / agrandir / fermer sont dans la barre du panneau en haut à droite (ou dans la bande de titre en mode compact). Déplacement par les zones vides, double-clic pour agrandir, redimensionnement par les bords, coins arrondis Windows 11. |
| Dossiers d'onglets | Dossiers imbriqués, couleur, icône emoji, repli, glisser-déposer des onglets et dossiers, « ouvrir le dossier en split ». Onglets épinglés (« essentiels ») en grille. |
| Raccourcis | ~40 actions, toutes reconfigurables dans Paramètres → Raccourcis (enregistrement de la combinaison au clavier). Interceptés avant la page (`AcceleratorKeyPressed`). |
| Split view 2 à 4 | `Ctrl+clic` sur un onglet ou `Ctrl+Alt+S`. Dispositions colonnes / lignes / grille 2×2 / principal + pile (`Ctrl+Alt+L`), séparateurs redimensionnables, glisser un onglet sur un panneau pour l'y afficher. |

### Raccourcis par défaut (extrait)

| Action | Touches |
|---|---|
| Barre d'adresse / recherche | `Ctrl+L`, `Alt+D`, `F6` |
| Nouvel onglet | `Ctrl+T` |
| Palette de commandes | `Ctrl+K`, `Ctrl+Shift+P` |
| Nouveau panneau (split) | `Ctrl+Alt+S` — ou `Shift+Entrée` dans la barre d'adresse |
| Panneau suivant / précédent | `Ctrl+Alt+→` / `Ctrl+Alt+←` |
| Changer de disposition | `Ctrl+Alt+L` |
| Fermer le panneau / tout dé-scinder | `Ctrl+Alt+W` / `Ctrl+Alt+U` |
| Nouveau dossier | `Ctrl+Alt+N` |
| Barre latérale : complète / icônes / masquée | `Ctrl+B` |
| Masquer / afficher la barre latérale | `Ctrl+Shift+B` |
| Mode compact | `Ctrl+Alt+C` |
| Copier l'URL | `Ctrl+Shift+C` |
| Endormir l'onglet | `Ctrl+Alt+Z` |
| Paramètres / extensions | `Ctrl+,` / `Ctrl+Shift+E` |

## Mémoire

Ce qui est économisé par rapport à un navigateur Chromium classique :

* **L'interface est native/légère** : le processus `ferrum.exe` (barre latérale, onglets, adblock compris)
  pèse ~14 Mo privés, au lieu de l'UI Chromium complète du processus navigateur.
* **Seuls les onglets affichés vivent** : un onglet caché passe en `MemoryUsageTargetLevel::Low` puis
  est suspendu (`TrySuspend`) après 5 s, et il est **déchargé** après 30 min (réglable). Les onglets
  restaurés au démarrage ne sont chargés qu'au premier affichage.
* **Un seul environnement WebView2 partagé et allégé** : un seul processus navigateur/GPU pour toutes les vues, `--process-per-site` pour regrouper les pages internes `ferrum://` dans un seul renderer, et désactivation des services Edge inutilisés.
* **WebViews auxiliaires créées à la volée** : la palette (`Ctrl+L`), l'overlay de barre masquée et la page d'accueil cachée sont suspendus puis déchargés lorsqu'ils ne servent plus, et le working set de `ferrum.exe` est purgé périodiquement.
* Le bloqueur supprime les pubs et traqueurs, ce qui réduit fortement le poids des pages.

Mesures (*Task Manager Private Working Set*, profil réchauffé avec extensions préinstallées, page d'accueil) :
- Avant (`v0.2.1`) : **272,6 Mo** (11 processus).
- Après (`v0.2.2`) : **155,3 Mo** à 15 s (8 processus), puis **107,5 Mo** stabilisé à 40 s (7 processus, dont **2,5 Mo** pour `ferrum.exe` — soit **-60,6 %**).

## Architecture

```
src/
  main.rs        boucle d'évènements, fenêtre, onglets/panneaux, IPC, actions
  session.rs     modèle onglets / dossiers / panneaux + historique (tests unitaires)
  config.rs      configuration, thèmes, actions et raccourcis par défaut
  shortcuts.rs   parsing "Ctrl+Shift+T" -> touche virtuelle
  blocker.rs     adblock-rust : listes, cache compilé, filtrage réseau/cosmétique
  extensions.rs  Chrome Web Store (CRX2/CRX3), manifest, API extensions WebView2
  updater.rs     vérification GitHub Releases, téléchargement et lancement de l'installeur
  wv.rs          hooks WebView2 bas niveau (requêtes, injection précoce, focus, mémoire, z-order)
ui/              pages internes embarquées dans le binaire (ferrum://…)
  shell.html     barre latérale + cadres des panneaux (WebView placée DERRIÈRE les pages)
  palette.html   WebView flottante : barre d'adresse, menus contextuels, panneau du bloqueur
  icons.js       jeu d'icônes partagé
  settings.html  ferrum://settings
  newtab.html    ferrum://newtab
```

L'interface est une WebView plein cadre placée en arrière-plan ; les pages sont des WebViews
enfants positionnées par-dessus, avec un espacement qui laisse voir le thème, les barres d'outils
de panneaux et les séparateurs.

## Limites connues

* **Windows uniquement** (WebView2). Le moteur de rendu est Chromium : écrire un moteur web complet en
  Rust (type Servo) ne permettrait pas d'exécuter les extensions Chrome.
* Extensions : Manifest V3 uniquement (Chromium a retiré MV2, donc pas uBlock Origin « complet » ;
  uBlock Origin Lite fonctionne). Les API `chrome.tabs` / `chrome.windows` sont partielles dans WebView2 :
  certaines popups (ex. uBO Lite) ne voient pas l'onglet actif.
* Si une extension de blocage (ex. uBlock Origin Lite) est installée, elle filtre les requêtes avant Ferrum :
  le compteur du bouclier peut alors rester à 0.
* Les pubs YouTube changent souvent de technique : les scriptlets couvrent les règles actuelles des listes uBO,
  sans garantie dans la durée.

## Licence

Code sous licence [MIT](LICENSE). Au premier lancement, Ferrum télécharge des données tierces sous leurs
propres licences : listes EasyList / uBlock Origin (GPL-3.0 / CC BY-SA), ressources de Brave (MPL-2.0) et
scriptlets AdGuard (GPL-3.0). Elles ne sont pas incluses dans ce dépôt.
