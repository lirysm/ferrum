//! Bloqueur de publicités/traqueurs basé sur `adblock-rust` (le moteur de Brave).
//!
//! * Filtrage réseau : chaque requête WebView2 passe par [`Blocker::check`], y compris
//!   les iframes (« subdocument »), avec prise en charge des redirections neutres
//!   (`$redirect=noop.js`, pixels vides…) fournies par les ressources de Brave/uBO.
//! * Scriptlets uBO (`##+js(...)`) et sélecteurs cosmétiques spécifiques : injectés
//!   au tout début du document (voir `wv::install_tab_hooks`).
//! * Règles cosmétiques génériques : calculées à partir des classes/ids de la page.
//! * Le moteur compilé est sérialisé sur disque pour un démarrage instantané.

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::resources::{PermissionMask, Resource};
use adblock::Engine;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::config::AdblockConfig;

/// Ressources (scriptlets + redirections) maintenues par Brave, compatibles uBlock Origin.
const RESOURCES_URL: &str = "https://raw.githubusercontent.com/brave/adblock-resources/master/dist/resources.json";
/// Scriptlets AdGuard (licence GPL-3.0), compatibles avec la syntaxe uBlock Origin `##+js(...)`.
const SCRIPTLETS_URL: &str = "https://cdn.jsdelivr.net/npm/@adguard/scriptlets@3.0.1/dist/scriptlets.corelibs.json";

pub struct Blocker {
    engine: Engine,
    sources: Vec<String>,
}

pub enum Verdict {
    Allow,
    Block,
    /// Remplacer la réponse par cette ressource neutre (`data:<mime>;base64,<...>`)
    Redirect(String),
}

pub struct CheckResult {
    pub verdict: Verdict,
    pub rule: String,
    pub source: String,
}

fn dir(profile: &Path) -> PathBuf {
    profile.join("adblock")
}

fn engine_path(profile: &Path) -> PathBuf {
    dir(profile).join("engine.dat")
}

fn sources_path(profile: &Path) -> PathBuf {
    dir(profile).join("sources.json")
}

pub fn list_display_name(url: &str) -> String {
    let u = url.to_ascii_lowercase();
    if u.contains("easylist/easylist.txt") {
        "EasyList".into()
    } else if u.contains("easyprivacy.txt") {
        "EasyPrivacy".into()
    } else if u.contains("uassets/filters/filters.txt") {
        "uBlock filters".into()
    } else if u.contains("uassets/filters/privacy.txt") {
        "uBlock Privacy".into()
    } else if u.contains("uassets/filters/badware.txt") {
        "uBlock Badware".into()
    } else if u.contains("uassets/filters/unbreak.txt") {
        "uBlock Unbreak".into()
    } else if u.contains("uassets/filters/quick-fixes.txt") {
        "uBlock Quick Fixes".into()
    } else if u.contains("liste_fr.txt") {
        "Liste FR".into()
    } else if u.contains("pgl.yoyo.org") {
        "Peter Lowe's List".into()
    } else if u.contains("cookiemonster") {
        "Cookies (Fanboy)".into()
    } else if u.contains("annoyance") {
        "Nuisances".into()
    } else if u.contains("fanboy-social") {
        "Boutons sociaux".into()
    } else if u.contains("antiadblock") {
        "Anti-anti-adblock".into()
    } else {
        url.split(['?', '#'])
            .next()
            .and_then(|p| p.rsplit('/').next())
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| host_of(url))
    }
}

/// Les listes uBlock Origin ont besoin des scriptlets « de confiance ».
fn is_trusted_list(url: &str) -> bool {
    url.contains("ublockorigin.github.io") || url.contains("uBlockOrigin/uAssets") || url.contains("brave/adblock-lists")
}

impl Blocker {
    /// Charge le moteur depuis le cache. Renvoie (moteur, besoin_de_mise_à_jour).
    pub fn load_cached(profile: &Path, cfg: &AdblockConfig) -> (Option<Self>, bool) {
        let path = engine_path(profile);
        let Ok(bytes) = std::fs::read(&path) else { return (None, true) };
        let mut engine = Engine::default();
        if engine.deserialize(&bytes).is_err() {
            return (None, true);
        }
        drop(bytes);
        let sources: Vec<String> = std::fs::read_to_string(sources_path(profile))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut missing_resources = true;
        if let Ok(text) = std::fs::read_to_string(dir(profile).join("resources.json")) {
            let parsed = serde_json::from_str::<Vec<Resource>>(&text);
            drop(text);
            if let Ok(res) = parsed {
                engine.use_resources(res);
                missing_resources = false;
            }
        }
        let stale = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .is_none_or(|age| age > Duration::from_secs(cfg.update_interval_hours.max(1) * 3600));
        let lists_changed = std::fs::read_to_string(dir(profile).join("lists.sig")).ok() != Some(list_signature(cfg));
        (Some(Self { engine, sources }), stale || lists_changed || missing_resources)
    }

    /// Télécharge les listes (avec cache par liste) et compile un nouveau moteur dans `engine.dat`.
    /// Appelé hors du thread UI ; le thread UI recharge ensuite via [`Blocker::load_cached`].
    pub fn build(profile: &Path, cfg: &AdblockConfig, force_download: bool) -> String {
        let dir = dir(profile);
        let _ = std::fs::create_dir_all(&dir);
        // debug=true conserve le texte de la règle et son index de liste pour la transparence.
        let mut set = FilterSet::new(true);
        let mut sources: Vec<String> = vec![];
        let mut report = vec![];
        for url in &cfg.lists {
            let cache = dir.join(format!("list-{:016x}.txt", hash(url)));
            let text = cached_download(url, &cache, force_download, &mut report);
            if let Some(t) = text {
                let n = t.lines().filter(|l| !l.starts_with('!') && !l.trim().is_empty()).count();
                let mut opts = ParseOptions::default();
                if is_trusted_list(url) {
                    opts.permissions = PermissionMask::from_bits(u8::MAX);
                }
                let rec = set.add_filter_list(t, opts);
                let idx = rec.source_index as usize;
                if sources.len() <= idx {
                    sources.resize(idx + 1, String::new());
                }
                sources[idx] = list_display_name(url);
                report.push(format!("{n:>7} règles  {url}"));
            }
        }
        if !cfg.custom_rules.trim().is_empty() {
            let opts = ParseOptions { permissions: PermissionMask::from_bits(u8::MAX), ..Default::default() };
            let rec = set.add_filter_list(cfg.custom_rules.clone(), opts);
            let idx = rec.source_index as usize;
            if sources.len() <= idx {
                sources.resize(idx + 1, String::new());
            }
            sources[idx] = "Règles personnelles".into();
        }
        // Ressources : redirections/scriptlets de Brave + scriptlets compatibles uBO (AdGuard).
        let mut resources: Vec<Resource> = cached_download(RESOURCES_URL, &dir.join("brave-resources.json"), force_download, &mut report)
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let brave_count = resources.len();
        if let Some(t) = cached_download(SCRIPTLETS_URL, &dir.join("scriptlets-corelibs.json"), force_download, &mut report) {
            let known: HashSet<String> = resources.iter().flat_map(|r| std::iter::once(r.name.clone()).chain(r.aliases.iter().cloned())).collect();
            resources.extend(adguard_scriptlets(&t, &known));
        }
        report.push(format!("{:>7} ressources ({} redirections Brave, {} scriptlets)", resources.len(), brave_count, resources.len() - brave_count));
        if let Ok(json) = serde_json::to_string(&resources) {
            let _ = std::fs::write(dir.join("resources.json"), json);
        }
        let engine = Engine::new_with_filter_set(set);
        let _ = std::fs::write(engine_path(profile), engine.serialize());
        if let Ok(sj) = serde_json::to_string(&sources) {
            let _ = std::fs::write(sources_path(profile), sj);
        }
        let _ = std::fs::write(dir.join("lists.sig"), list_signature(cfg));
        report.join("\n")
    }

    pub fn check(&self, url: &str, source: &str, kind: &str) -> CheckResult {
        let Ok(req) = Request::new(url, source, kind, "get") else {
            return CheckResult { verdict: Verdict::Allow, rule: String::new(), source: String::new() };
        };
        let r = self.engine.check_network_request(&req);
        if r.exception.is_some() && !r.important {
            return CheckResult { verdict: Verdict::Allow, rule: String::new(), source: String::new() };
        }
        let rule = r.filter.as_ref().and_then(|f| f.raw_line.clone()).unwrap_or_default();
        let list_source = r
            .filter
            .as_ref()
            .and_then(|f| f.source_location.as_ref())
            .and_then(|l| self.sources.get(l.source_index as usize))
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| "Bloqueur intégré".into());
        let verdict = match r.redirect {
            Some(data) if r.filter.is_some() || r.important => Verdict::Redirect(data),
            _ if r.should_block() => Verdict::Block,
            _ => Verdict::Allow,
        };
        CheckResult { verdict, rule, source: list_source }
    }

    /// Script à exécuter au tout début du document : sélecteurs cachés + scriptlets.
    /// Renvoie aussi les exceptions et le drapeau `generichide` pour le filtrage générique.
    pub fn early_payload(&self, url: &str) -> (String, String, HashSet<String>, bool) {
        let res = self.engine.url_cosmetic_resources(url);
        let css = selectors_css(res.hide_selectors.iter().map(|s| s.as_str()));
        (css, res.injected_script, res.exceptions, res.generichide)
    }

    /// CSS pour les règles génériques correspondant aux classes/ids trouvés dans la page.
    pub fn generic_css(&self, classes: &[String], ids: &[String], exceptions: &HashSet<String>) -> String {
        let sel = self.engine.hidden_class_id_selectors(classes, ids, exceptions);
        selectors_css(sel.iter().map(|s| s.as_str()))
    }
}

/// Convertit la bibliothèque de scriptlets AdGuard (format « corelibs ») en ressources adblock-rust.
/// Chaque scriptlet AdGuard a la signature `f(source, args)` ; on l'enveloppe dans une fonction
/// à arguments positionnels, comme les scriptlets uBlock Origin, sous tous ses alias uBO/AdGuard.
fn adguard_scriptlets(json: &str, known: &HashSet<String>) -> Vec<Resource> {
    use adblock::resources::{MimeType, ResourceType};
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    let Some(list) = v["scriptlets"].as_array() else { return vec![] };
    // Alias uBO absents de la bibliothèque AdGuard
    let extra: &[(&str, &[&str])] = &[
        ("trusted-replace-fetch-response", &["trusted-rpfr", "trusted-rpfr.js", "trusted-replace-fetch-response.js"]),
        ("trusted-replace-xhr-response", &["trusted-replace-xhr-response.js"]),
        ("trusted-set-constant", &["trusted-set-constant.js", "trusted-set.js", "trusted-set"]),
    ];
    let mut out = vec![];
    for (i, e) in list.iter().enumerate() {
        let (Some(names), Some(code)) = (e["names"].as_array(), e["scriptlet"].as_str()) else { continue };
        let mut names: Vec<String> = names.iter().filter_map(|n| n.as_str()).map(String::from).collect();
        let Some(main) = names.first().cloned() else { continue };
        if let Some((_, more)) = extra.iter().find(|(n, _)| *n == main) {
            names.extend(more.iter().map(|s| s.to_string()));
        }
        // adblock-rust cherche « nom.js » : on ajoute la variante .js et la variante sans préfixe ubo-.
        let mut all: Vec<String> = vec![];
        for n in &names {
            for cand in [n.clone(), format!("{n}.js"), n.trim_start_matches("ubo-").to_string(), format!("{}.js", n.trim_start_matches("ubo-"))] {
                let cand = cand.replace(".js.js", ".js");
                if !all.contains(&cand) && !known.contains(&cand) {
                    all.push(cand);
                }
            }
        }
        if all.is_empty() {
            continue;
        }
        let name_js = serde_json::to_string(&main).unwrap_or_default();
        let content = format!(
            "function ferrumScriptlet{i}(...args) {{ const fn = {code};\n\
             return fn({{ name: {name_js}, args, engine: 'corelibs', version: '', verbose: false, ruleText: '', domainName: location.hostname, uniqueId: '' }}, args); }}"
        );
        let primary = all.remove(0);
        out.push(Resource {
            name: primary,
            aliases: all,
            kind: ResourceType::Mime(MimeType::ApplicationJavascript),
            content: crate::extensions::base64(content.as_bytes()),
            dependencies: vec![],
            permission: PermissionMask::default(),
        });
    }
    out
}

fn cached_download(url: &str, cache: &Path, force: bool, report: &mut Vec<String>) -> Option<String> {
    if force || !cache.exists() {
        match download_bytes(url, 64 * 1024 * 1024) {
            Ok(b) => {
                let t = String::from_utf8_lossy(&b).into_owned();
                let _ = std::fs::write(cache, &t);
                return Some(t);
            }
            Err(e) => report.push(format!("échec  {url} ({e})")),
        }
    }
    std::fs::read_to_string(cache).ok()
}

fn selectors_css<'a>(sel: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    let v: Vec<&str> = sel.collect();
    // Par paquets pour qu'un sélecteur invalide n'annule pas tout le reste.
    for chunk in v.chunks(48) {
        out.push_str(&chunk.join(",\n"));
        out.push_str("{display:none!important}\n");
    }
    out
}

fn list_signature(cfg: &AdblockConfig) -> String {
    format!("{:016x}", hash(&format!("v4{:?}{}", cfg.lists, cfg.custom_rules)))
}

fn hash(s: &str) -> u64 {
    // FNV-1a : stable entre les exécutions (contrairement à DefaultHasher)
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn download_bytes(url: &str, limit: u64) -> anyhow::Result<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(90)))
        .build()
        .into();
    let resp = agent
        .get(url)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Ferrum")
        .call()?;
    let mut buf = vec![];
    resp.into_body().into_reader().take(limit).read_to_end(&mut buf)?;
    Ok(buf)
}

pub fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    host.trim_start_matches("www.").to_ascii_lowercase()
}

pub fn host_matches(host: &str, pattern: &str) -> bool {
    let p = pattern.trim().trim_start_matches("www.").to_ascii_lowercase();
    !p.is_empty() && (host == p || host.ends_with(&format!(".{p}")))
}

pub fn is_allowlisted(cfg: &AdblockConfig, page_url: &str) -> bool {
    let h = host_of(page_url);
    cfg.allowlist.iter().any(|d| host_matches(&h, d))
}

/// Vérifie si une ressource précise a été autorisée au cas par cas sur cette page.
pub fn is_item_allowed(cfg: &AdblockConfig, page_url: &str, req_url: &str, kind: &str) -> bool {
    if cfg.exceptions.is_empty() {
        return false;
    }
    let ph = host_of(page_url);
    let rh = host_of(req_url);
    cfg.exceptions.iter().any(|ex| {
        let page_ok = ex.page_host.trim().is_empty() || host_matches(&ph, &ex.page_host);
        let dom_ok = host_matches(&rh, &ex.domain);
        let kind_ok = ex.kind.trim().is_empty() || ex.kind.eq_ignore_ascii_case(kind);
        page_ok && dom_ok && kind_ok
    })
}

/// Décode une URL `data:<mime>;base64,<contenu>` (redirections adblock).
pub fn decode_data_url(data: &str) -> Option<(String, Vec<u8>)> {
    let rest = data.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let mime = meta.split(';').next().unwrap_or("text/plain").to_string();
    let bytes = if meta.ends_with(";base64") { b64decode(payload)? } else { payload.as_bytes().to_vec() };
    Some((mime, bytes))
}

pub fn b64decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let clean: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(rules: &str) -> Blocker {
        let mut set = FilterSet::new(true);
        set.add_filter_list(rules.into(), ParseOptions::default());
        Blocker { engine: Engine::new_with_filter_set(set), sources: vec!["TestList".into()] }
    }

    #[test]
    fn blocks_basic() {
        let b = engine("||ads.example.com^\n##.ad-banner\n@@||ads.example.com/ok.js\n");
        let r = b.check("https://ads.example.com/x.js", "https://news.test/", "script");
        assert!(matches!(r.verdict, Verdict::Block));
        assert_eq!(r.source, "TestList");
        assert!(r.rule.contains("ads.example.com"));
        assert!(matches!(b.check("https://ads.example.com/ok.js", "https://news.test/", "script").verdict, Verdict::Allow));
        assert!(matches!(b.check("https://cdn.test/app.js", "https://news.test/", "script").verdict, Verdict::Allow));
        // iframe publicitaire
        assert!(matches!(b.check("https://ads.example.com/frame.html", "https://news.test/", "subdocument").verdict, Verdict::Block));
        let css = b.generic_css(&["ad-banner".into()], &[], &HashSet::new());
        assert!(css.contains(".ad-banner"));
    }

    #[test]
    fn item_exceptions() {
        let cfg = AdblockConfig {
            exceptions: vec![crate::config::SiteException {
                page_host: "news.test".into(),
                domain: "tracker.test".into(),
                kind: "script".into(),
            }],
            ..Default::default()
        };
        assert!(is_item_allowed(&cfg, "https://www.news.test/article", "https://sub.tracker.test/a.js", "script"));
        assert!(!is_item_allowed(&cfg, "https://www.news.test/article", "https://sub.tracker.test/a.png", "image"));
        assert!(!is_item_allowed(&cfg, "https://other.test/", "https://tracker.test/a.js", "script"));
    }

    #[test]
    fn serialize_preserves_debug_info() {
        let b = engine("||ads.example.com^\n");
        let bytes = b.engine.serialize();
        let mut e2 = Engine::default();
        e2.deserialize(&bytes).unwrap();
        let b2 = Blocker { engine: e2, sources: vec!["TestList".into()] };
        let r = b2.check("https://ads.example.com/x.js", "https://news.test/", "script");
        assert!(matches!(r.verdict, Verdict::Block));
        println!("SERIALIZED DEBUG: rule={:?} source={:?}", r.rule, r.source);
        assert!(!r.rule.is_empty(), "serialized engine lost raw_line debug info");
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://www.Example.com:8080/a?b"), "example.com");
        let cfg = AdblockConfig { allowlist: vec!["example.com".into()], ..Default::default() };
        assert!(is_allowlisted(&cfg, "https://sub.example.com/"));
        assert!(!is_allowlisted(&cfg, "https://notexample.com/"));
    }

    /// Vérifie le moteur compilé d'un vrai profil : FERRUM_TEST_PROFILE=<dossier> cargo test real_engine -- --ignored
    #[test]
    #[ignore]
    fn real_engine() {
        let dir = std::path::PathBuf::from(std::env::var("FERRUM_TEST_PROFILE").unwrap());
        if std::env::var_os("FERRUM_TEST_REBUILD").is_some() {
            println!("{}", Blocker::build(&dir, &AdblockConfig::default(), false));
        }
        let (b, _) = Blocker::load_cached(&dir, &AdblockConfig::default());
        let b = b.expect("engine.dat");
        for (url, kind) in [
            ("https://www.googletagmanager.com/gtag/js?id=G-XXXX", "script"),
            ("https://securepubads.g.doubleclick.net/tag/js/gpt.js", "script"),
            ("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", "script"),
            ("https://static.criteo.net/js/ld/publishertag.js", "script"),
            ("https://tpc.googlesyndication.com/safeframe/1-0-40/html/container.html", "subdocument"),
            ("https://www.google-analytics.com/analytics.js", "script"),
        ] {
            let v = match b.check(url, "https://www.marmiton.org/", kind).verdict {
                Verdict::Allow => "ALLOW".to_string(),
                Verdict::Block => "block".to_string(),
                Verdict::Redirect(d) => format!("redirect {}", &d[..d.len().min(40)]),
            };
            println!("{v:<40} {url}");
        }
        let (css, script, _, _) = b.early_payload("https://www.youtube.com/watch?v=x");
        println!("youtube: {} octets de CSS, {} octets de scriptlets", css.len(), script.len());
        println!("{}", &script[script.len().saturating_sub(600)..]);
    }

    #[test]
    fn data_urls() {
        let (m, b) = decode_data_url("data:text/plain;base64,TWFu").unwrap();
        assert_eq!((m.as_str(), b.as_slice()), ("text/plain", &b"Man"[..]));
        assert_eq!(b64decode("TWE=").unwrap(), b"Ma");
    }
}
