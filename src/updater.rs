//! Vérification des mises à jour via GitHub Releases, téléchargement et lancement de l'installeur.

use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const LATEST_API_URL: &str = "https://api.github.com/repos/lirysm/ferrum/releases/latest";
const ALLOWED_RELEASE_PREFIX: &str = "https://github.com/lirysm/ferrum/";
const ALLOWED_DOWNLOAD_PREFIX: &str = "https://github.com/lirysm/ferrum/releases/download/";
const MAX_INSTALLER_BYTES: u64 = 128 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub html_url: String,
    pub setup_url: Option<String>,
    pub notes: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct UpdateStatus {
    /// "idle" | "checking" | "available" | "up_to_date" | "downloading" | "error"
    pub state: String,
    pub release: Option<ReleaseInfo>,
    pub error: String,
    pub is_installed: bool,
    pub banner_hidden: bool,
}

impl UpdateStatus {
    pub fn new() -> Self {
        Self {
            state: "idle".into(),
            release: None,
            error: String::new(),
            is_installed: is_installed_app(),
            banner_hidden: true,
        }
    }
}

/// Détecte si Ferrum est installé via Inno Setup (présence de `unins000.exe` à côté du binaire).
pub fn is_installed_app() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("unins000.exe")))
        .is_some_and(|u| u.is_file())
}

/// Analyse `major.minor[.patch][-prerelease][+build]` -> `(major, minor, patch, is_stable)`.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = s.trim();
    let no_prefix = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let no_build = no_prefix.split('+').next().unwrap_or("");
    let (core, pre) = match no_build.split_once('-') {
        Some((c, p)) => {
            if p.is_empty() {
                return None;
            }
            (c, Some(p))
        }
        None => (no_build, None),
    };
    let mut parts = core.split('.');
    let major = parse_num(parts.next()?)?;
    let minor = parse_num(parts.next()?)?;
    let patch = match parts.next() {
        Some(p) => parse_num(p)?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, pre.is_none()))
}

fn parse_num(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(c), Some(cur)) => c > cur,
        _ => false,
    }
}

fn api_override() -> Option<String> {
    std::env::var("FERRUM_UPDATE_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn is_loopback_url(u: &str) -> bool {
    u.starts_with("http://127.0.0.1:") || u.starts_with("http://localhost:")
}

fn is_allowed_download_url(u: &str, allow_loopback: bool) -> bool {
    let base = u.split(['?', '#']).next().unwrap_or(u);
    if !base.to_ascii_lowercase().ends_with("-setup.exe") {
        return false;
    }
    u.starts_with(ALLOWED_DOWNLOAD_PREFIX) || (allow_loopback && is_loopback_url(u))
}

pub fn parse_release_json(v: &Value, allow_loopback: bool) -> Option<ReleaseInfo> {
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return None;
    }
    let tag = v["tag_name"].as_str()?.trim().to_string();
    if tag.is_empty() {
        return None;
    }
    let version = tag
        .strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(&tag)
        .to_string();
    parse_version(&version)?;

    let raw_html = v["html_url"].as_str().unwrap_or("").trim();
    let html_url = if raw_html.starts_with(ALLOWED_RELEASE_PREFIX)
        || (allow_loopback && is_loopback_url(raw_html))
    {
        raw_html.to_string()
    } else {
        format!("{ALLOWED_RELEASE_PREFIX}releases/tag/{tag}")
    };

    let setup_url = v["assets"].as_array().and_then(|arr| {
        arr.iter().find_map(|a| {
            let u = a["browser_download_url"].as_str()?.trim();
            is_allowed_download_url(u, allow_loopback).then(|| u.to_string())
        })
    });

    let notes: String = v["body"]
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .take(800)
        .collect();

    Some(ReleaseInfo {
        version,
        tag,
        html_url,
        setup_url,
        notes,
    })
}

pub fn fetch_latest() -> Result<Option<ReleaseInfo>, String> {
    let override_url = api_override();
    let allow_loopback = override_url.as_deref().is_some_and(is_loopback_url);
    let url = override_url.as_deref().unwrap_or(LATEST_API_URL);

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .into();
    let resp = agent
        .get(url)
        .header("User-Agent", &format!("Ferrum/{CURRENT_VERSION}"))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;

    let mut body = Vec::new();
    resp.into_body()
        .into_reader()
        .take(MAX_JSON_BYTES)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;

    let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let Some(info) = parse_release_json(&v, allow_loopback) else {
        return Ok(None);
    };
    if is_newer(&info.version, CURRENT_VERSION) {
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

pub fn download_installer(info: &ReleaseInfo) -> Result<PathBuf, String> {
    let allow_loopback = api_override().as_deref().is_some_and(is_loopback_url);
    download_installer_impl(info, allow_loopback)
}

fn download_installer_impl(info: &ReleaseInfo, allow_loopback: bool) -> Result<PathBuf, String> {
    let url = info
        .setup_url
        .as_deref()
        .ok_or_else(|| "Aucun installeur Windows trouvé pour cette version".to_string())?;
    if !is_allowed_download_url(url, allow_loopback) {
        return Err("URL d'installeur refusée".into());
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into();
    let resp = agent
        .get(url)
        .header("User-Agent", &format!("Ferrum/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| e.to_string())?;

    let mut bytes = Vec::new();
    resp.into_body()
        .into_reader()
        .take(MAX_INSTALLER_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;

    if !bytes.starts_with(b"MZ") {
        return Err("Le fichier téléchargé n'est pas un exécutable Windows valide".into());
    }

    let safe_ver: String = info
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    let safe_ver = if safe_ver.is_empty() { "latest" } else { &safe_ver };
    let temp = std::env::temp_dir();
    let part = temp.join(format!("Ferrum-{safe_ver}-setup.exe.part"));
    let final_path = temp.join(format!("Ferrum-{safe_ver}-setup.exe"));

    std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&final_path);
    if let Err(e) = std::fs::rename(&part, &final_path) {
        let _ = std::fs::remove_file(&part);
        return Err(e.to_string());
    }
    Ok(final_path)
}

pub fn launch_installer(path: &Path) -> Result<(), String> {
    std::process::Command::new(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn semver_comparison() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.2.0"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(is_newer("0.2.0", "0.2.0-beta.1"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("0.2.0-rc.1", "0.2.0"));
        assert!(!is_newer("invalid", "0.1.0"));
        assert!(!is_newer("0.1.2.3", "0.1.0"));
        assert!(!is_newer("0.2.0-", "0.1.0"));
        assert_eq!(parse_version("V1.2.3+build.4"), Some((1, 2, 3, true)));
    }

    #[test]
    fn parse_release_filters_assets_and_drafts() {
        let draft = json!({
            "tag_name": "v0.2.0",
            "draft": true,
            "prerelease": false,
            "assets": []
        });
        assert!(parse_release_json(&draft, false).is_none());

        let pre = json!({
            "tag_name": "v0.2.0-rc.1",
            "draft": false,
            "prerelease": true,
            "assets": []
        });
        assert!(parse_release_json(&pre, false).is_none());

        let evil = json!({
            "tag_name": "v0.2.0",
            "draft": false,
            "prerelease": false,
            "html_url": "https://evil.example/release",
            "body": "Notes",
            "assets": [
                { "browser_download_url": "https://evil.example/Ferrum-0.2.0-setup.exe" },
                { "browser_download_url": "https://github.com/lirysm/ferrum/releases/download/v0.2.0/Ferrum-0.2.0-portable.zip" },
                { "browser_download_url": "https://github.com/lirysm/ferrum/releases/download/v0.2.0/Ferrum-0.2.0-setup.exe" }
            ]
        });
        let info = parse_release_json(&evil, false).expect("valid release");
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.tag, "v0.2.0");
        assert_eq!(info.html_url, "https://github.com/lirysm/ferrum/releases/tag/v0.2.0");
        assert_eq!(
            info.setup_url.as_deref(),
            Some("https://github.com/lirysm/ferrum/releases/download/v0.2.0/Ferrum-0.2.0-setup.exe")
        );
    }

    fn serve_once(body: Vec<u8>) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/Ferrum-99.0.1-setup.exe");
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        (url, handle)
    }

    #[test]
    fn download_installer_validates_pe_header() {
        let (bad_url, t1) = serve_once(b"not-an-exe".to_vec());
        let bad_info = ReleaseInfo {
            version: "99.0.1".into(),
            tag: "v99.0.1".into(),
            html_url: "http://127.0.0.1/rel".into(),
            setup_url: Some(bad_url),
            notes: String::new(),
        };
        assert!(download_installer_impl(&bad_info, true).is_err());
        let _ = t1.join();

        let (good_url, t2) = serve_once(b"MZtest-installer-payload".to_vec());
        let good_info = ReleaseInfo {
            version: "99.0.1".into(),
            tag: "v99.0.1".into(),
            html_url: "http://127.0.0.1/rel".into(),
            setup_url: Some(good_url),
            notes: String::new(),
        };
        let path = download_installer_impl(&good_info, true).expect("valid PE should succeed");
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(saved, b"MZtest-installer-payload");
        let _ = std::fs::remove_file(&path);
        let _ = t2.join();
    }
}
