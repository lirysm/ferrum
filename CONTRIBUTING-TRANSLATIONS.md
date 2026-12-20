# Contribuer aux traductions de Ferrum / Contributing Translations

Ferrum utilise des fichiers **JSON plats** standard (`locales/<code>.json`) compatibles directement avec **Crowdin** (`crowdin.yml`) et **Weblate** (`.weblate`).

- Fichier source de référence : [`locales/en.json`](locales/en.json)
- Traduction française : [`locales/fr.json`](locales/fr.json)
- Repli automatique : toute clé manquante dans une langue retombe automatiquement sur l'anglais (`en.json`).

---

## Format des fichiers

Chaque fichier est un objet JSON clé → chaîne, avec trois clés de métadonnées et des variables entre accolades (`{name}`, `{count}`, `{source}`…) :

```json
{
  "_meta.code": "es",
  "_meta.name": "Spanish",
  "_meta.native_name": "Español",
  "common.save": "Guardar",
  "common.cancel": "Cancelar",
  "ext.installed": "Extensión instalada: {name}"
}
```

### Règles importantes
1. **Ne modifiez jamais les clés** (à gauche de `:`).
2. **Conservez exactement les variables `{...}`** (ex. `{name}`, `{count}`, `{host}`). Ne traduisez pas le nom à l'intérieur des accolades.
3. **Encodage UTF-8 sans BOM**.
4. **Ne laissez pas de virgule finale** (JSON strict).

---

## Proposer une nouvelle langue

### Option 1 : Via Crowdin ou Weblate
Le dépôt fournit déjà :
- `crowdin.yml` (`locales/en.json` → `locales/%two_letters_code%.json`)
- `.weblate` (format JSON, base `locales/en.json`, masque `locales/*.json`)

Une fois le projet connecté à la plateforme choisie, il suffit de traduire les clés proposées dans l'interface web ; les pull requests de synchronisation sont générées automatiquement.

### Option 2 : Via Pull Request GitHub
1. Copiez `locales/en.json` vers `locales/<code>.json` (code ISO 639-1 à 2 lettres, ex. `de.json`, `es.json`, `ja.json`).
2. Mettez à jour `_meta.code`, `_meta.name` et `_meta.native_name`.
3. Traduisez les valeurs (les clés non traduites seront affichées en anglais en attendant).
4. Ajoutez votre langue dans la liste `available_languages` / `include_str!` de `src/i18n.rs` si vous souhaitez l'embarquer dans le binaire.
5. Vérifiez les clés et variables avec :
   ```sh
   cargo test i18n::tests
   ```

---

## Tester une traduction sans recompiler

Ferrum charge automatiquement les fichiers `<code>.json` placés dans :
- `<dossier-du-profil>/locales/<code>.json` (par défaut `%LOCALAPPDATA%\Ferrum\locales\`), ou
- `<dossier-de-ferrum.exe>/locales/<code>.json`.

Redémarrez Ferrum (ou ouvrez `ferrum://settings#language`) : votre nouvelle langue apparaîtra automatiquement dans le sélecteur **Langue / Language** et pourra être testée en direct.

Vous pouvez aussi forcer une langue au démarrage avec la variable d'environnement `FERRUM_LANG=es`.
