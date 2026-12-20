//! Extensions Chrome.
//!
//! WebView2 (Chromium) sait charger des extensions décompressées via
//! `ICoreWebView2Profile7::AddBrowserExtension`. Ferrum ajoute par-dessus :
//! * l'installation directe depuis le Chrome Web Store (téléchargement du CRX,
//!   retrait de l'en-tête CRX2/CRX3, décompression) ;
//! * la lecture du manifest (nom, icône, popup) pour afficher les boutons d'action ;
//! * activation / désactivation / suppression.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    ProfileAddBrowserExtensionCompletedHandler, ProfileGetBrowserExtensionsCompletedHandler,
};
use windows::core::{Interface, BOOL, HSTRING, PWSTR};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ExtMeta {
    pub dir: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub popup: String,
    pub options: String,
    pub icon: String,
    pub store_id: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ExtInfo {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub meta: ExtMeta,
}

/// Extensions préinstallées par défaut (éditions Manifest V3 compatibles WebView2).
pub const DEFAULT_EXTENSIONS: &[(&str, &str)] = &[
    ("ddkjiahejlhfcafbddmgiahcphecmpfh", "uBlock Origin Lite"),
    ("pkehgijcmpdhfbdbbnkijodmdjhbjlgp", "Privacy Badger"),
];

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtRegistry {
    /// id d'extension WebView2 -> métadonnées
    pub items: BTreeMap<String, ExtMeta>,
    /// Identifiants du Web Store déjà préinstallés (pour ne pas réinstaller après suppression volontaire)
    pub preinstalled_done: Vec<String>,
}

/// Copie récursive d'un dossier d'extension (depuis le cache global vers un profil).
pub fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

impl ExtRegistry {
    pub fn load(profile: &Path) -> Self {
        std::fs::read_to_string(profile.join("extensions.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, profile: &Path) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(profile.join("extensions.json"), s);
        }
    }
}

/// Extrait un identifiant d'extension (32 lettres a-p) d'une URL du Web Store ou d'un ID brut.
pub fn parse_store_id(input: &str) -> Option<String> {
    input
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find(|p| p.len() == 32 && p.bytes().all(|b| (b'a'..=b'p').contains(&b)))
        .map(|s| s.to_string())
}

/// URL de téléchargement d'une extension (fichier .crx ou service de mise à jour de Google).
pub fn is_crx_url(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.split(['?', '#']).next().is_some_and(|p| p.ends_with(".crx")) || u.contains("/service/update2/crx")
}

/// Télécharge un CRX depuis le Chrome Web Store et le décompresse dans `ext_root/<id>`.
pub fn download_from_store(store_id: &str, ext_root: &Path, chromium_version: &str) -> anyhow::Result<PathBuf> {
    let url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion={chromium_version}&acceptformat=crx2,crx3&x=id%3D{store_id}%26uc"
    );
    let bytes = crate::blocker::download_bytes(&url, 256 * 1024 * 1024)?;
    let zip = strip_crx_header(&bytes)?;
    let dest = ext_root.join(store_id);
    if dest.exists() {
        std::fs::remove_dir_all(&dest)?;
    }
    std::fs::create_dir_all(&dest)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip))?;
    archive.extract(&dest)?;
    // Chromium refuse les fichiers réservés commençant par "_" (sauf _locales) en mode décompressé.
    for entry in std::fs::read_dir(&dest)?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('_') && name != "_locales" {
            let p = entry.path();
            if p.is_dir() {
                let _ = std::fs::remove_dir_all(p);
            } else {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    if !dest.join("manifest.json").exists() {
        anyhow::bail!("archive sans manifest.json");
    }
    Ok(dest)
}

fn strip_crx_header(b: &[u8]) -> anyhow::Result<&[u8]> {
    if b.starts_with(b"PK") {
        return Ok(b);
    }
    if b.len() < 16 || &b[0..4] != b"Cr24" {
        anyhow::bail!("le fichier téléchargé n'est pas un CRX (extension introuvable ou payante ?)");
    }
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
    let start = match u32_at(4) {
        3 => 12 + u32_at(8),
        2 => 16 + u32_at(8) + u32_at(12),
        v => anyhow::bail!("version CRX {v} inconnue"),
    };
    b.get(start..).ok_or_else(|| anyhow::anyhow!("CRX tronqué"))
}

/// Lit le manifest d'une extension décompressée.
pub fn read_manifest(dir: &Path) -> ExtMeta {
    let mut meta = ExtMeta { dir: dir.to_string_lossy().into(), ..Default::default() };
    let Ok(text) = std::fs::read_to_string(dir.join("manifest.json")) else { return meta };
    // Certains manifests contiennent un BOM / des commentaires : on tolère le BOM.
    let Ok(m) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else { return meta };
    let locale = m["default_locale"].as_str().unwrap_or("en").to_string();
    let msg = |s: &str| -> String {
        if let Some(key) = s.strip_prefix("__MSG_").and_then(|k| k.strip_suffix("__")) {
            for loc in ["fr", &locale, "en"] {
                if let Ok(t) = std::fs::read_to_string(dir.join("_locales").join(loc).join("messages.json")) {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')) {
                        if let Some(obj) = v.as_object() {
                            if let Some((_, e)) = obj.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
                                if let Some(m) = e["message"].as_str() {
                                    return m.to_string();
                                }
                            }
                        }
                    }
                }
            }
        }
        s.to_string()
    };
    meta.name = msg(m["name"].as_str().unwrap_or(""));
    meta.description = msg(m["description"].as_str().unwrap_or(""));
    meta.version = m["version"].as_str().unwrap_or("").into();
    let action = if m["action"].is_object() { &m["action"] } else { &m["browser_action"] };
    meta.popup = action["default_popup"].as_str().unwrap_or("").into();
    meta.options = m["options_page"]
        .as_str()
        .or_else(|| m["options_ui"]["page"].as_str())
        .unwrap_or("")
        .into();
    // Icône : on prend la plus proche de 32px
    let mut icons: Vec<(i64, String)> = vec![];
    for src in [&action["default_icon"], &m["icons"]] {
        if let Some(o) = src.as_object() {
            for (k, v) in o {
                if let (Ok(size), Some(p)) = (k.parse::<i64>(), v.as_str()) {
                    icons.push(((size - 32).abs(), p.to_string()));
                }
            }
        } else if let Some(p) = src.as_str() {
            icons.push((100, p.to_string()));
        }
    }
    icons.sort();
    if let Some((_, p)) = icons.first() {
        if let Ok(bytes) = std::fs::read(dir.join(p.trim_start_matches('/'))) {
            let mime = if p.ends_with(".svg") { "image/svg+xml" } else { "image/png" };
            meta.icon = format!("data:{mime};base64,{}", base64(&bytes));
        }
    }
    meta
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

fn profile7(webview: &ICoreWebView2) -> windows::core::Result<ICoreWebView2Profile7> {
    unsafe { webview.cast::<ICoreWebView2_13>()?.Profile()?.cast::<ICoreWebView2Profile7>() }
}

fn ext_id_name(ext: &ICoreWebView2BrowserExtension) -> (String, String, bool) {
    unsafe {
        let mut id = PWSTR::null();
        let mut name = PWSTR::null();
        let mut enabled = BOOL::default();
        let _ = ext.Id(&mut id);
        let _ = ext.Name(&mut name);
        let _ = ext.IsEnabled(&mut enabled);
        (webview2_com::take_pwstr(id), webview2_com::take_pwstr(name), enabled.as_bool())
    }
}

/// Installe une extension décompressée. `done` reçoit (id, nom) ou une erreur.
pub fn add(webview: &ICoreWebView2, dir: &Path, done: impl FnOnce(Result<(String, String), String>) + 'static) {
    let res = (|| unsafe {
        let profile = profile7(webview)?;
        let mut done = Some(done);
        let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |hr, ext| {
            let r = match (hr, ext) {
                (Ok(()), Some(ext)) => {
                    let (id, name, _) = ext_id_name(&ext);
                    Ok((id, name))
                }
                (Err(e), _) => Err(format!("WebView2 a refusé l'extension : {}", e.message())),
                _ => Err("échec inconnu".into()),
            };
            if let Some(d) = done.take() {
                d(r);
            }
            Ok(())
        }));
        profile.AddBrowserExtension(&HSTRING::from(dir), &handler)
    })();
    if let Err(e) = res {
        eprintln!("AddBrowserExtension: {e}");
    }
}

/// Liste les extensions installées dans le profil.
pub fn list(webview: &ICoreWebView2, done: impl FnOnce(Vec<(String, String, bool)>) + 'static) {
    with_list(webview, move |l| {
        let mut out = vec![];
        for e in l {
            out.push(ext_id_name(&e));
        }
        done(out);
    });
}

fn with_list(webview: &ICoreWebView2, f: impl FnOnce(Vec<ICoreWebView2BrowserExtension>) + 'static) {
    let _ = (|| unsafe {
        let profile = profile7(webview)?;
        let mut f = Some(f);
        profile.GetBrowserExtensions(&ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, list| {
            let mut v = vec![];
            if let Some(list) = list {
                let mut n = 0u32;
                let _ = list.Count(&mut n);
                for i in 0..n {
                    if let Ok(e) = list.GetValueAtIndex(i) {
                        v.push(e);
                    }
                }
            }
            if let Some(f) = f.take() {
                f(v);
            }
            Ok(())
        })))
    })();
}

pub fn set_enabled(webview: &ICoreWebView2, id: String, enabled: bool, done: impl FnOnce() + 'static) {
    with_list(webview, move |l| {
        if let Some(e) = l.into_iter().find(|e| ext_id_name(e).0 == id) {
            let mut done = Some(done);
            let _ = unsafe {
                e.Enable(
                    enabled,
                    &BrowserExtensionEnableCompletedHandler::create(Box::new(move |_| {
                        if let Some(d) = done.take() {
                            d();
                        }
                        Ok(())
                    })),
                )
            };
        }
    });
}

pub fn remove(webview: &ICoreWebView2, id: String, done: impl FnOnce() + 'static) {
    with_list(webview, move |l| {
        if let Some(e) = l.into_iter().find(|e| ext_id_name(e).0 == id) {
            let mut done = Some(done);
            let _ = unsafe {
                e.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(move |_| {
                    if let Some(d) = done.take() {
                        d();
                    }
                    Ok(())
                })))
            };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids() {
        assert_eq!(
            parse_store_id("https://chromewebstore.google.com/detail/ublock-origin-lite/ddkjiahejlhfcafbddmgiahcphecmpfh?hl=fr").as_deref(),
            Some("ddkjiahejlhfcafbddmgiahcphecmpfh")
        );
        assert_eq!(parse_store_id("nothing here"), None);
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
    }
    #[test]
    fn crx3() {
        let mut v = b"Cr24".to_vec();
        v.extend(3u32.to_le_bytes());
        v.extend(4u32.to_le_bytes());
        v.extend([0, 0, 0, 0]);
        v.extend(b"PKzip");
        assert_eq!(strip_crx_header(&v).unwrap(), b"PKzip");
    }
}
