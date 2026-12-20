//! Internationalisation (i18n) basée sur des fichiers JSON plats (`locales/<code>.json`)
//! avec paramètres `{variable}` (style ICU/Crowdin/Weblate) et repli automatique sur l'anglais.

use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const EN_JSON: &str = include_str!("../locales/en.json");
const FR_JSON: &str = include_str!("../locales/fr.json");

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct LangMeta {
    pub code: String,
    pub name: String,
    pub native_name: String,
    pub builtin: bool,
}

#[derive(Clone, Debug)]
pub struct I18n {
    pub lang: String,
    strings: BTreeMap<String, String>,
}

fn parse_dict(json_str: &str) -> BTreeMap<String, String> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json_str) else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
        .collect()
}

fn locale_dirs(profile: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![profile.join("locales")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(p) = exe.parent() {
            dirs.push(p.join("locales"));
        }
    }
    dirs
}

/// Détecte la langue du système (`FERRUM_LANG` prioritaire pour les tests / surcharges).
pub fn detect_system_lang() -> String {
    if let Ok(v) = std::env::var("FERRUM_LANG") {
        let code = primary_subtag(&v);
        if !code.is_empty() {
            return code;
        }
    }
    let mut buf = [0u16; 85];
    let len = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut buf) };
    if len > 1 {
        let s = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
        let code = primary_subtag(&s);
        if !code.is_empty() {
            return code;
        }
    }
    "en".into()
}

fn primary_subtag(tag: &str) -> String {
    tag.trim()
        .split(['-', '_', '.'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Liste des langues intégrées + fichiers `<code>.json` communautaires trouvés sur disque.
pub fn available_languages(profile: &Path) -> Vec<LangMeta> {
    let mut out = vec![
        LangMeta { code: "fr".into(), name: "French".into(), native_name: "Français".into(), builtin: true },
        LangMeta { code: "en".into(), name: "English".into(), native_name: "English".into(), builtin: true },
    ];
    for dir in locale_dirs(profile) {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Some(code) = path.file_stem().and_then(|x| x.to_str()).map(|s| s.to_ascii_lowercase()) else {
                continue;
            };
            if out.iter().any(|l| l.code == code) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                let d = parse_dict(&text);
                if d.is_empty() {
                    continue;
                }
                let name = d.get("_meta.name").cloned().unwrap_or_else(|| code.clone());
                let native = d.get("_meta.native_name").cloned().unwrap_or_else(|| name.clone());
                out.push(LangMeta { code, name, native_name: native, builtin: false });
            }
        }
    }
    out
}

fn load_overlay(code: &str, profile: &Path) -> Option<BTreeMap<String, String>> {
    // Un fichier local dans <profile>/locales/<code>.json permet de tester une traduction sans recompiler.
    for dir in locale_dirs(profile) {
        let p = dir.join(format!("{code}.json"));
        if let Ok(text) = std::fs::read_to_string(&p) {
            let d = parse_dict(&text);
            if !d.is_empty() {
                return Some(d);
            }
        }
    }
    match code {
        "fr" => Some(parse_dict(FR_JSON)),
        "en" => Some(parse_dict(EN_JSON)),
        _ => None,
    }
}

impl I18n {
    pub fn load(setting: &str, profile: &Path) -> Self {
        let requested = if setting.trim().is_empty() || setting == "auto" {
            detect_system_lang()
        } else {
            primary_subtag(setting)
        };
        let mut strings = parse_dict(EN_JSON);
        let resolved = if requested == "en" {
            "en".to_string()
        } else if let Some(overlay) = load_overlay(&requested, profile) {
            for (k, v) in overlay {
                strings.insert(k, v);
            }
            requested
        } else {
            "en".to_string()
        };
        Self { lang: resolved, strings }
    }

    pub fn t<'a>(&'a self, key: &'a str) -> &'a str {
        self.strings.get(key).map(|s| s.as_str()).unwrap_or(key)
    }

    pub fn tf(&self, key: &str, vars: &[(&str, &str)]) -> String {
        let mut s = self.t(key).to_string();
        for (k, v) in vars {
            s = s.replace(&format!("{{{k}}}"), v);
        }
        s
    }

    pub fn dict_json(&self) -> Value {
        json!({
            "lang": self.lang,
            "strings": self.strings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn placeholders(s: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut rest = s;
        while let Some(a) = rest.find('{') {
            if let Some(b) = rest[a + 1..].find('}') {
                let name = &rest[a + 1..a + 1 + b];
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    out.insert(name.to_string());
                }
                rest = &rest[a + 1 + b + 1..];
            } else {
                break;
            }
        }
        out
    }

    #[test]
    fn en_and_fr_key_parity() {
        let en = parse_dict(EN_JSON);
        let fr = parse_dict(FR_JSON);
        assert!(!en.is_empty(), "en.json is empty");
        let en_keys: BTreeSet<_> = en.keys().collect();
        let fr_keys: BTreeSet<_> = fr.keys().collect();
        let missing_in_fr: Vec<_> = en_keys.difference(&fr_keys).collect();
        let extra_in_fr: Vec<_> = fr_keys.difference(&en_keys).collect();
        assert!(missing_in_fr.is_empty(), "Missing keys in fr.json: {missing_in_fr:?}");
        assert!(extra_in_fr.is_empty(), "Extra keys in fr.json: {extra_in_fr:?}");
        for (k, ev) in &en {
            let fv = &fr[k];
            assert_eq!(placeholders(ev), placeholders(fv), "Placeholder mismatch for key {k}");
        }
    }

    #[test]
    fn fallback_to_english() {
        let tmp = std::env::temp_dir().join(format!("ferrum-i18n-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("locales")).unwrap();
        std::fs::write(
            tmp.join("locales/es.json"),
            r#"{"_meta.code":"es","_meta.name":"Spanish","_meta.native_name":"Español","common.save":"Guardar"}"#,
        )
        .unwrap();
        let i18n = I18n::load("es", &tmp);
        assert_eq!(i18n.lang, "es");
        assert_eq!(i18n.t("common.save"), "Guardar");
        // Clé absente dans es.json -> repli automatique sur en.json
        assert_eq!(i18n.t("common.cancel"), "Cancel");
        let langs = available_languages(&tmp);
        assert!(langs.iter().any(|l| l.code == "es" && !l.builtin));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn placeholder_formatting() {
        let tmp = std::env::temp_dir().join("ferrum-i18n-none");
        let en = I18n::load("en", &tmp);
        let msg = en.tf("toast.ext_installed", &[("name", "uBlock Origin Lite")]);
        assert!(msg.contains("uBlock Origin Lite"), "got: {msg}");
    }
}
