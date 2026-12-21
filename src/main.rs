//! Ferrum — navigateur léger en Rust inspiré de Zen / Helium.
//!
//! Architecture :
//! * une fenêtre native `tao` ;
//! * une WebView « shell » plein cadre, *derrière* les pages, qui dessine la barre latérale,
//!   les barres d'outils des panneaux, les séparateurs et le fond (thème) ;
//! * une WebView par onglet *affiché* (1 à 4 en split view) ; les autres onglets sont
//!   suspendus puis déchargés (`sleep_after_minutes`) ;
//! * toutes les WebViews partagent un seul environnement WebView2 (un seul processus
//!   navigateur Chromium, extensions Chrome activées) ;
//! * le bloqueur (adblock-rust) filtre chaque requête via `WebResourceRequested`.

#![windows_subsystem = "windows"]

mod blocker;
mod bookmarks;
mod config;
mod extensions;
mod i18n;
mod profiles;
mod session;
mod shortcuts;
mod updater;
mod wv;

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tao::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Fullscreen, Window, WindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment;
use wry::http::{Request, Response};
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use blocker::Blocker;
use bookmarks::Bookmarks;
use config::{Config, ACTIONS};
use extensions::{ExtInfo, ExtRegistry};
use i18n::I18n;
use profiles::ProfileStore;
use session::{History, Id, Session, MAX_PANES};
use shortcuts::Keymap;
use wv::AdblockShared;

const INTERNAL: &str = "http://ferrum.localhost/";
/// Identifiant réservé à la page d'accueil (vue affichée quand aucun onglet n'est ouvert).
const HOME_ID: Id = 0;

pub enum UserEvent {
    UiIpc(String),
    PaletteIpc(String),
    PageIpc(Id, String, String),
    Action(String),
    TabState(Id),
    Loading(Id, bool),
    DomReady(Id),
    Blocked(Id),
    Fullscreen(Id, bool),
    Crashed(Id),
    NewTab(String, Option<Id>),
    AdblockBuilt(String),
    ExtDownloaded(Result<PathBuf, String>),
    ExtPreinstallReady(String, Result<PathBuf, String>),
    ExtAdded(Result<(String, String), String>, PathBuf),
    ExtListed(Vec<(String, String, bool)>),
    ExtChanged,
    PopupFocusLost(&'static str),
    PopupLoaded,
    OpenUrl(String),
    InstallCrx(String),
    PopupSize(f64, f64),
    Focused(Id),
    UiFocused,
    DevToolsReady(Id, Option<String>),
    UpdateChecked(bool, Result<Option<updater::ReleaseInfo>, String>),
    UpdateDownloaded(Result<PathBuf, String>),
    BgPicked(String, String),
    MediaProbe(Id, Id, String),
    Tick,
}

// ---------------------------------------------------------------------------
// Pages internes (embarquées dans le binaire)
// ---------------------------------------------------------------------------

const UI_HTML: &str = include_str!("../ui/shell.html");
const PALETTE_HTML: &str = include_str!("../ui/palette.html");
const NEWTAB_HTML: &str = include_str!("../ui/newtab.html");
const SETTINGS_HTML: &str = include_str!("../ui/settings.html");
const BOOKMARKS_HTML: &str = include_str!("../ui/bookmarks.html");
const HISTORY_HTML: &str = include_str!("../ui/history.html");
const COMMON_CSS: &str = include_str!("../ui/common.css");
const ICON_SVG: &str = include_str!("../ui/icon.svg");
const ICON_16_SVG: &str = include_str!("../ui/icon-16.svg");
const ICONS_JS: &str = include_str!("../ui/icons.js");
const I18N_JS: &str = include_str!("../ui/i18n.js");
const BG_JS: &str = include_str!("../ui/bg.js");

/// Images et vidéos de fond importées par l'utilisateur (dossier `backgrounds` du profil).
fn backgrounds_dir(profile: &Path) -> PathBuf {
    profile.join("backgrounds")
}

fn media_mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogg" | "ogv" => "video/ogg",
        "mov" => "video/quicktime",
        _ => "image/jpeg",
    }
}

/// Analyse un en-tête HTTP `Range: bytes=...` -> `Some((start, end))` inclusifs, bornés à `total - 1`.
fn parse_byte_range(header: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let spec = header.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    if a.is_empty() {
        let suffix = b.trim().parse::<u64>().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, total - 1));
    }
    let start = a.trim().parse::<u64>().ok()?;
    if start >= total {
        return None;
    }
    let end = if b.trim().is_empty() {
        // Tranches de 4 Mo max pour le streaming vidéo fluide et léger en RAM.
        (start + 4 * 1024 * 1024 - 1).min(total - 1)
    } else {
        b.trim().parse::<u64>().ok()?.min(total - 1)
    };
    (start <= end).then_some((start, end))
}

fn serve(profile: &Path, _: wry::WebViewId, req: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = req.uri().path().to_string();
    if let Some(name) = path.strip_prefix("/bg/") {
        // Seulement un nom de fichier simple, jamais de chemin.
        let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !name.starts_with('.');
        if ok {
            let full = backgrounds_dir(profile).join(name);
            if let Ok(mut file) = std::fs::File::open(&full) {
                if let Ok(meta) = file.metadata() {
                    use std::io::{Read, Seek, SeekFrom};
                    let total = meta.len();
                    let mime = media_mime(name);
                    if let Some(range_val) = req.headers().get("range").and_then(|v| v.to_str().ok()) {
                        match parse_byte_range(range_val, total) {
                            Some((start, end)) => {
                                let len = end - start + 1;
                                if file.seek(SeekFrom::Start(start)).is_ok() {
                                    let mut buf = Vec::with_capacity(len.min(8 * 1024 * 1024) as usize);
                                    if (&mut file).take(len).read_to_end(&mut buf).is_ok() {
                                        return Response::builder()
                                            .status(206)
                                            .header("Content-Type", mime)
                                            .header("Accept-Ranges", "bytes")
                                            .header("Content-Range", format!("bytes {start}-{end}/{total}"))
                                            .header("Content-Length", buf.len().to_string())
                                            .header("Cache-Control", "max-age=31536000")
                                            .body(Cow::Owned(buf))
                                            .unwrap();
                                    }
                                }
                            }
                            None => {
                                return Response::builder()
                                    .status(416)
                                    .header("Content-Range", format!("bytes */{total}"))
                                    .body(Cow::Borrowed(&b""[..]))
                                    .unwrap();
                            }
                        }
                    }
                    let mut buf = Vec::new();
                    if file.read_to_end(&mut buf).is_ok() {
                        return Response::builder()
                            .header("Content-Type", mime)
                            .header("Accept-Ranges", "bytes")
                            .header("Content-Length", buf.len().to_string())
                            .header("Cache-Control", "max-age=31536000")
                            .body(Cow::Owned(buf))
                            .unwrap();
                    }
                }
            }
        }
    }
    let (mime, body): (&str, &'static str) = match path.as_str() {
        "/ui" => ("text/html", UI_HTML),
        "/palette" => ("text/html", PALETTE_HTML),
        "/newtab" | "/" => ("text/html", NEWTAB_HTML),
        "/settings" | "/extensions" => ("text/html", SETTINGS_HTML),
        "/bookmarks" => ("text/html", BOOKMARKS_HTML),
        "/history" => ("text/html", HISTORY_HTML),
        "/common.css" => ("text/css", COMMON_CSS),
        "/icons.js" => ("text/javascript", ICONS_JS),
        "/i18n.js" => ("text/javascript", I18N_JS),
        "/bg.js" => ("text/javascript", BG_JS),
        "/icon.svg" => ("image/svg+xml", ICON_SVG),
        "/favicon.ico" => ("image/svg+xml", ICON_16_SVG),
        _ => {
            return Response::builder()
                .status(404)
                .header("Content-Type", "text/plain")
                .body(Cow::Borrowed(&b"404"[..]))
                .unwrap()
        }
    };
    Response::builder()
        .header("Content-Type", format!("{mime}; charset=utf-8"))
        // Les pages internes ont des privilèges : interdiction d'être encadrées par un site.
        .header("X-Frame-Options", "DENY")
        .header("Content-Security-Policy", "frame-ancestors 'none'")
        .header("Cache-Control", "no-store")
        .body(Cow::Borrowed(body.as_bytes()))
        .unwrap()
}

/// `ferrum://settings` -> `http://ferrum.localhost/settings`
fn to_real_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("ferrum://") {
        format!("{INTERNAL}{}", rest.trim_start_matches("localhost/"))
    } else {
        url.to_string()
    }
}

/// `http://ferrum.localhost/settings` -> `ferrum://settings`
fn to_display_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix(INTERNAL) {
        format!("ferrum://{rest}")
    } else {
        url.to_string()
    }
}

fn internal_title<'a>(url: &str, i18n: &'a I18n) -> Option<&'a str> {
    let u = to_display_url(url);
    if u.starts_with("ferrum://newtab") {
        Some(i18n.t("page.newtab"))
    } else if u.starts_with("ferrum://settings") {
        Some(i18n.t("page.settings"))
    } else if u.starts_with("ferrum://extensions") {
        Some(i18n.t("page.extensions"))
    } else if u.starts_with("ferrum://bookmarks") {
        Some(i18n.t("page.bookmarks"))
    } else if u.starts_with("ferrum://history") {
        Some(i18n.t("page.history"))
    } else {
        None
    }
}

/// Transforme la saisie de la barre d'adresse en URL.
fn resolve_input(cfg: &Config, input: &str) -> String {
    let s = input.trim();
    if s.is_empty() {
        return cfg.new_tab_url.clone();
    }
    let lower = s.to_ascii_lowercase();
    let has_scheme = ["http://", "https://", "ferrum://", "file://", "chrome-extension://", "about:", "data:", "edge://", "view-source:"]
        .iter()
        .any(|p| lower.starts_with(p));
    if has_scheme {
        return s.to_string();
    }
    if s.contains(char::is_whitespace) {
        return cfg.search(s);
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or(s);
    let looks_like_host = host.contains('.') && !host.starts_with('.') && !host.ends_with('.')
        || host.starts_with("localhost")
        || host.split(':').next().is_some_and(|h| h.parse::<std::net::Ipv4Addr>().is_ok());
    if looks_like_host {
        let scheme = if host.starts_with("localhost") || host.starts_with("127.") { "http" } else { "https" };
        format!("{scheme}://{s}")
    } else {
        cfg.search(s)
    }
}

/// Valeur de fond saisie par l'utilisateur -> `background-image` CSS.
fn css_background(v: &str) -> String {
    let v = v.trim();
    if v.is_empty() {
        return "none".into();
    }
    let lower = v.to_ascii_lowercase();
    if lower.starts_with("url(") || lower.contains("gradient(") {
        return v.to_string();
    }
    format!("url(\"{}\")", to_real_url(v).replace('"', "%22"))
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

// ---------------------------------------------------------------------------
// Disposition des panneaux
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
struct R {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl R {
    fn json(&self) -> Value {
        json!({"x": self.x, "y": self.y, "w": self.w, "h": self.h})
    }
}

struct Splitter {
    kind: &'static str,
    index: usize,
    r: R,
}

struct Layout {
    sidebar: R,
    area: R,
    frames: Vec<R>,
    splitters: Vec<Splitter>,
    /// Bande de titre (mode compact)
    strip: Option<R>,
    /// Bandeau de mise à jour disponible
    update_bar: Option<R>,
    /// Barre de favoris optionnelle
    bm_bar: Option<R>,
    /// Panneau DevTools ancré
    devtools: Option<R>,
}

/// Largeur de la barre latérale en mode « icônes ».
const ICON_RAIL: f64 = 52.0;
/// Hauteur de la barre d'onglets horizontale.
const TOPBAR_H: f64 = 40.0;
/// Hauteur de la bande de titre en mode compact.
const STRIP_H: f64 = 34.0;
/// Hauteur du bandeau de mise à jour.
const UPDATE_BAR_H: f64 = 36.0;
/// Hauteur de la barre de favoris.
const BM_BAR_H: f64 = 30.0;
/// Hauteur de l'en-tête du panneau DevTools intégré.
const DT_HEAD_H: f64 = 28.0;
/// Marge minimale autour du contenu pour pouvoir redimensionner la fenêtre.
const RESIZE_MARGIN: f64 = 5.0;

fn split_weights(total: f64, gap: f64, weights: &[f64]) -> Vec<(f64, f64)> {
    let n = weights.len().max(1);
    let avail = (total - gap * (n as f64 - 1.0)).max(0.0);
    let sum: f64 = weights.iter().sum::<f64>().max(0.0001);
    let mut pos = 0.0;
    weights
        .iter()
        .map(|w| {
            let len = avail * w / sum;
            let r = (pos, len);
            pos += len + gap;
            r
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Application
// ---------------------------------------------------------------------------

/// Déplacement / redimensionnement de la fenêtre en cours (suivi manuel du curseur :
/// la capture souris appartient au processus de rendu WebView2, la boucle native ne démarre pas).
struct WinDrag {
    /// "move" ou une direction : n, s, e, w, ne, nw, se, sw
    kind: String,
    cursor: (i32, i32),
    pos: (i32, i32),
    size: (i32, i32),
}

fn cursor_pos() -> (i32, i32) {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

fn left_button_down() -> bool {
    unsafe { (windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) as u16 & 0x8000) != 0 }
}

struct Live {
    wv: WebView,
    visible: bool,
    last_visible: Instant,
    loading: bool,
    snap: wv::Snapshot,
    suspended: bool,
}

struct LaunchOpts {
    base_dir: PathBuf,
    profile_id: String,
    profile_dir: PathBuf,
    profiles: ProfileStore,
    private: bool,
}

fn parse_launch_opts() -> LaunchOpts {
    let mut args = std::env::args().skip(1);
    let mut private = false;
    let mut req_profile: Option<String> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--private" => private = true,
            "--profile" => req_profile = args.next(),
            _ => {}
        }
    }
    let base_dir = profiles::base_dir();
    let _ = std::fs::create_dir_all(&base_dir);
    if std::env::var_os("FERRUM_PROFILE").is_some() && req_profile.is_none() {
        let profiles = ProfileStore::load(&base_dir);
        let profile_id = profiles.active.clone();
        return LaunchOpts {
            profile_dir: base_dir.clone(),
            base_dir,
            profile_id,
            profiles,
            private,
        };
    }
    let mut profiles = ProfileStore::load(&base_dir);
    let profile_id = req_profile
        .filter(|id| profiles.get(id).is_some())
        .unwrap_or_else(|| profiles.active.clone());
    if !private && profiles.active != profile_id {
        profiles.active = profile_id.clone();
        profiles.save(&base_dir);
    }
    let profile_dir = profiles.resolve_dir(&base_dir, &profile_id);
    let _ = std::fs::create_dir_all(&profile_dir);
    LaunchOpts { base_dir, profile_id, profile_dir, profiles, private }
}

fn cleanup_stale_private_dirs() {
    let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("ferrum-private-") {
            continue;
        }
        let stale = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > Duration::from_secs(3600));
        if stale {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

struct App {
    base_dir: PathBuf,
    profile_id: String,
    profiles: ProfileStore,
    private: bool,
    private_temp_dir: Option<PathBuf>,
    profile: PathBuf,
    cfg: Config,
    i18n: I18n,
    session: Session,
    history: History,
    bookmarks: Bookmarks,
    window: Window,
    palette_win: Window,
    proxy: EventLoopProxy<UserEvent>,
    ctx: WebContext,
    env: ICoreWebView2Environment,
    ui: WebView,
    ui_ready: bool,
    palette: Option<WebView>,
    palette_open: bool,
    palette_loaded: bool,
    palette_payload: Option<Value>,
    palette_opened_at: Instant,
    palette_closed_at: Option<Instant>,
    palette_suspended: bool,
    /// Position imposée de l'overlay (menus, panneaux) ; None = barre d'adresse centrée
    overlay_rect: Option<R>,
    /// Bord supérieur du bouton auquel l'overlay est ancré (il s'ouvre au-dessus)
    overlay_above: Option<f64>,
    /// Ancrage de la popup d'extension : (x, bord haut du bouton)
    popup_anchor: (f64, f64),
    popup: Option<WebView>,
    /// Page d'accueil : n'est pas un onglet, affichée quand aucun onglet n'est ouvert
    home: Option<WebView>,
    home_hidden_at: Option<Instant>,
    home_suspended: bool,
    /// Panneau DevTools intégré
    debug_port: u16,
    startup_gpu: String,
    devtools_open: bool,
    devtools_target: Option<Id>,
    devtools_wv: Option<WebView>,
    /// Dossier dans lequel créer l'onglet issu de la barre d'adresse
    palette_folder: Option<Id>,
    popup_opened_at: Instant,
    refocus_at: Option<Instant>,
    win_drag: Option<WinDrag>,
    wake: Option<Instant>,
    views: HashMap<Id, Live>,
    keymap: Rc<RefCell<Keymap>>,
    adblock: Rc<AdblockShared>,
    adblock_report: String,
    adblock_building: bool,
    ext: ExtRegistry,
    ext_list: Vec<ExtInfo>,
    preinstall_started: bool,
    suppress_ext_welcome_until: Option<Instant>,
    chromium: String,
    ui_dirty: bool,
    session_dirty: bool,
    config_dirty: bool,
    history_dirty: bool,
    bookmarks_dirty: bool,
    fullscreen_tab: Option<Id>,
    window_fullscreen: bool,
    sidebar_peek: bool,
    sidebar_overlay: Option<WebView>,
    sidebar_overlay_ready: bool,
    overlay_hidden_at: Option<Instant>,
    overlay_suspended: bool,
    peek_progress: f64,
    peek_last: Option<Instant>,
    sidebar_restore: String,
    toast: Option<(String, Instant)>,
    blocked_dirty: bool,
    last_push: Instant,
    tick_count: u64,
    media_cache: HashMap<Id, Value>,
    quit: bool,
    user_chrome: String,
    user_content: String,
    system_fonts: Vec<String>,
    update: updater::UpdateStatus,
}

fn parse_debug_port(extra_args: &str) -> Option<u16> {
    for tok in extra_args.split_whitespace() {
        if let Some(p) = tok.strip_prefix("--remote-debugging-port=") {
            if let Ok(port) = p.parse::<u16>() {
                if port > 0 {
                    return Some(port);
                }
            }
        }
    }
    None
}

fn browser_args(cfg: &Config, debug_port: u16) -> String {
    let mut a = String::from(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,msEdgeCollections,msEdgeSidebarV2,msEdgeShopping,msEdgeHistorySync,BackForwardCache,OptimizationGuideModelDownloading,OptimizationHintsFetching,MediaRouter,DialMediaRouteProvider,Translate,InterestFeedContentSuggestions,AutofillServerCommunication,CertificateTransparencyComponentUpdater,Prerender2",
    );
    a.push_str(" --process-per-site --disable-background-networking --disable-component-update --disable-sync --disable-domain-reliability --disable-breakpad --no-pings --js-flags=--optimize-for-size --disk-cache-size=16777216 --autoplay-policy=no-user-gesture-required");
    if cfg.smooth_scrolling {
        a.push_str(" --enable-smooth-scrolling");
    }
    if cfg.force_dark_pages {
        a.push_str(" --enable-features=WebContentsForceDark");
    }
    match cfg.gpu_preference.as_str() {
        "low_power" => a.push_str(" --force_low_power_gpu"),
        "high_performance" => a.push_str(" --force_high_performance_gpu"),
        _ => {}
    }
    if debug_port != 0 && !cfg.extra_browser_args.contains("--remote-debugging-port") {
        a.push_str(&format!(" --remote-debugging-port={debug_port} --remote-allow-origins=devtools://devtools,http://127.0.0.1:{debug_port}"));
    }
    if !cfg.extra_browser_args.trim().is_empty() {
        a.push(' ');
        a.push_str(cfg.extra_browser_args.trim());
    }
    a
}

fn parse_hex_color(s: &str) -> (u8, u8, u8, u8) {
    let h = s.trim().trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    if h.len() >= 6 {
        (p(0), p(2), p(4), 255)
    } else {
        (20, 20, 24, 255)
    }
}

impl App {
    fn new(window: Window, palette_win: Window, proxy: EventLoopProxy<UserEvent>, opts: LaunchOpts) -> anyhow::Result<Self> {
        cleanup_stale_private_dirs();
        let profile = opts.profile_dir.clone();
        let private = opts.private;
        std::fs::create_dir_all(profile.join("extensions"))?;
        std::fs::create_dir_all(profile.join("chrome"))?;
        let cfg = Config::load(&profile);
        let i18n = I18n::load(&cfg.language, &profile);
        if !private {
            cfg.save(&profile);
        }
        let startup_gpu = cfg.gpu_preference.clone();
        let mut session = if !private && cfg.restore_session { Session::load(&profile) } else { Session::default() };
        if !cfg.restore_session || private {
            session.panes.clear();
        }
        let history = if private { History::default() } else { History::load(&profile) };
        let bookmarks = Bookmarks::load(&profile);
        let keymap = Rc::new(RefCell::new(Keymap::from_config(&cfg.keybindings)));
        let user_chrome = std::fs::read_to_string(profile.join("chrome").join("userChrome.css")).unwrap_or_default();
        let user_content = std::fs::read_to_string(profile.join("chrome").join("userContent.css")).unwrap_or_default();

        let debug_port = parse_debug_port(&cfg.extra_browser_args).unwrap_or_else(|| {
            std::net::TcpListener::bind("127.0.0.1:0")
                .and_then(|l| l.local_addr())
                .map(|a| a.port())
                .unwrap_or(0)
        });

        let private_temp_dir = if private {
            let td = std::env::temp_dir().join(format!("ferrum-private-{}-{}", std::process::id(), session::now_secs()));
            let _ = std::fs::create_dir_all(&td);
            Some(td)
        } else {
            None
        };
        let wv_data_dir = private_temp_dir.clone().unwrap_or_else(|| profile.join("webview2"));
        let mut ctx = WebContext::new(Some(wv_data_dir));
        let size = window.inner_size().to_logical::<f64>(window.scale_factor());
        let p = proxy.clone();
        let prof_serve = profile.clone();
        let (r, g, b, a) = parse_hex_color(&cfg.theme.bg);
        let ui = WebViewBuilder::new_with_web_context(&mut ctx)
            .with_url("ferrum://localhost/ui")
            .with_bounds(Rect {
                position: LogicalPosition::new(0.0, 0.0).into(),
                size: LogicalSize::new(size.width, size.height).into(),
            })
            .with_custom_protocol("ferrum".into(), move |id, req| serve(&prof_serve, id, req))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::UiIpc(req.into_body()));
            })
            .with_background_color((r, g, b, a))
            .with_clipboard(true)
            .with_hotkeys_zoom(false)
            .with_devtools(true)
            .with_browser_extensions_enabled(true)
            .with_additional_browser_args(browser_args(&cfg, debug_port))
            .with_default_context_menus(cfg!(debug_assertions))
            .with_theme(if cfg.theme.mode == "light" { wry::Theme::Light } else { wry::Theme::Dark })
            .build_as_child(&window)?;
        let env = ui.environment();
        wv::install_accelerators(&ui, keymap.clone(), proxy.clone());
        install_got_focus(&ui, proxy.clone());
        let chromium = wv::browser_version(&ui);

        let adblock = Rc::new(AdblockShared::default());
        *adblock.cfg.borrow_mut() = cfg.adblock.clone();
        *adblock.user_content.borrow_mut() = user_content.clone();
        *adblock.scrollbar_css.borrow_mut() = if cfg.theme.scrollbar_web { config::scrollbar_css(&cfg.theme) } else { String::new() };
        let (cached, stale) = Blocker::load_cached(&profile, &cfg.adblock);
        *adblock.blocker.borrow_mut() = cached;
        let system_fonts = wv::installed_fonts();

        let ext = ExtRegistry::load(&profile);

        let mut app = App {
            base_dir: opts.base_dir,
            profile_id: opts.profile_id,
            profiles: opts.profiles,
            private,
            private_temp_dir,
            profile,
            cfg,
            i18n,
            session,
            history,
            bookmarks,
            window,
            palette_win,
            proxy,
            ctx,
            env,
            ui,
            ui_ready: false,
            palette: None,
            palette_open: false,
            palette_loaded: false,
            palette_payload: None,
            palette_opened_at: Instant::now(),
            palette_closed_at: None,
            palette_suspended: false,
            overlay_rect: None,
            overlay_above: None,
            popup_anchor: (10.0, 10.0),
            popup: None,
            home: None,
            home_hidden_at: None,
            home_suspended: false,
            debug_port,
            startup_gpu,
            devtools_open: false,
            devtools_target: None,
            devtools_wv: None,
            palette_folder: None,
            popup_opened_at: Instant::now(),
            refocus_at: None,
            win_drag: None,
            wake: None,
            views: HashMap::new(),
            keymap,
            adblock,
            adblock_report: String::new(),
            adblock_building: false,
            ext,
            ext_list: vec![],
            preinstall_started: false,
            suppress_ext_welcome_until: None,
            chromium,
            ui_dirty: true,
            session_dirty: false,
            config_dirty: false,
            history_dirty: false,
            bookmarks_dirty: false,
            fullscreen_tab: None,
            window_fullscreen: false,
            sidebar_peek: false,
            sidebar_overlay: None,
            sidebar_overlay_ready: false,
            overlay_hidden_at: None,
            overlay_suspended: false,
            peek_progress: 0.0,
            peek_last: None,
            sidebar_restore: "full".into(),
            toast: None,
            blocked_dirty: false,
            last_push: Instant::now(),
            tick_count: 0,
            media_cache: HashMap::new(),
            quit: false,
            user_chrome,
            user_content,
            system_fonts,
            update: updater::UpdateStatus::new(),
        };
        if !app.private && app.cfg.adblock.enabled && stale {
            app.rebuild_adblock(false);
        }
        // Aucun onglet : on affiche la page d'accueil, sans créer d'onglet.
        if !app.session.tabs.is_empty() && app.session.panes.is_empty() {
            let first = app.session.visual_order()[0];
            app.session.show_tab(first);
        }
        app.apply_color_scheme();
        app.refresh_extensions();
        app.relayout();
        if !app.private && app.cfg.check_updates && std::env::var_os("FERRUM_NO_UPDATE_CHECK").is_none() {
            app.check_for_updates(false);
        }
        wv::trim_working_set();
        Ok(app)
    }

    // ----- utilitaires -----------------------------------------------------

    fn logical_size(&self) -> (f64, f64) {
        let s = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        (s.width, s.height)
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
        self.ui_dirty = true;
    }

    fn active_view(&self) -> Option<&WebView> {
        self.session.active_tab().and_then(|id| self.views.get(&id)).map(|l| &l.wv)
    }

    /// Mode effectif de la barre latérale : "full" | "icons" | "hidden".
    fn sidebar_mode(&self) -> &str {
        if self.fullscreen_tab.is_some() {
            return "hidden";
        }
        match self.cfg.sidebar_mode.as_str() {
            "hidden" if self.sidebar_peek => "full",
            m => m,
        }
    }

    fn sidebar_visible(&self) -> bool {
        self.sidebar_mode() != "hidden"
    }

    fn maximized(&self) -> bool {
        self.window_fullscreen || self.window.is_maximized()
    }

    fn show_update_bar(&self) -> bool {
        self.fullscreen_tab.is_none()
            && !self.update.banner_hidden
            && self.update.release.is_some()
            && matches!(self.update.state.as_str(), "available" | "downloading")
    }

    fn check_for_updates(&mut self, manual: bool) {
        if matches!(self.update.state.as_str(), "checking" | "downloading") {
            return;
        }
        if manual || self.update.state == "idle" {
            self.update.state = "checking".into();
            self.update.error.clear();
            self.ui_dirty = true;
            self.broadcast_settings();
        }
        let proxy = self.proxy.clone();
        let delay = if manual {
            Duration::ZERO
        } else if std::env::var_os("FERRUM_UPDATE_URL").is_some() {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(2)
        };
        std::thread::spawn(move || {
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            let res = updater::fetch_latest();
            let _ = proxy.send_event(UserEvent::UpdateChecked(manual, res));
        });
    }

    fn start_update_install(&mut self) {
        if self.update.state == "downloading" {
            return;
        }
        let Some(info) = self.update.release.clone() else {
            return;
        };
        if self.update.is_installed && info.setup_url.is_some() {
            self.update.state = "downloading".into();
            self.update.error.clear();
            self.ui_dirty = true;
            self.broadcast_settings();
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let res = updater::download_installer(&info);
                let _ = proxy.send_event(UserEvent::UpdateDownloaded(res));
            });
        } else {
            self.open_tab(&info.html_url, None, true);
            self.update.banner_hidden = true;
            self.relayout();
        }
    }

    fn open_update_notes(&mut self) {
        if let Some(info) = self.update.release.clone() {
            self.open_tab(&info.html_url, None, true);
        }
    }

    fn dismiss_update(&mut self, skip_version: bool) {
        if skip_version {
            if let Some(info) = &self.update.release {
                self.cfg.dismissed_update_version = info.version.clone();
                self.config_dirty = true;
                if !self.private {
                    self.cfg.save(&self.profile);
                    self.config_dirty = false;
                }
            }
        }
        self.update.banner_hidden = true;
        self.relayout();
        self.broadcast_settings();
    }

    fn layout(&self) -> Layout {
        let (w, h) = self.logical_size();
        let t = &self.cfg.theme;
        if self.fullscreen_tab.is_some() {
            let full = R { x: 0.0, y: 0.0, w, h };
            return Layout { sidebar: R::default(), area: full, frames: vec![full], splitters: vec![], strip: None, update_bar: None, bm_bar: None, devtools: None };
        }
        let g = t.gap.max(0.0);
        let zero_gap = g <= 0.001;
        // Hors plein écran, on garde une marge pour attraper les bords et redimensionner la fenêtre (sauf à 0px).
        let o = if zero_gap || self.maximized() { 0.0 } else { g.max(RESIZE_MARGIN) };
        let sw = match self.cfg.sidebar_mode.as_str() {
            "full" => t.sidebar_width.clamp(160.0, 600.0),
            "icons" => ICON_RAIL,
            "hidden" if self.fullscreen_tab.is_none() && !self.cfg.sidebar_hover_overlay && t.sidebar_position != "top" => {
                let p = self.peek_progress.clamp(0.0, 1.0);
                let eased = if self.sidebar_peek { 1.0 - (1.0 - p).powi(3) } else { p * p * (3.0 - 2.0 * p) };
                t.sidebar_width.clamp(160.0, 600.0) * eased
            }
            _ => 0.0,
        };
        if t.sidebar_position == "top" {
            // Barre d'onglets horizontale ; les boutons de fenêtre y sont intégrés.
            let bh = if self.sidebar_mode() == "hidden" { 0.0 } else { TOPBAR_H };
            // Masquée : bande de titre pour garder déplacement et boutons de fenêtre.
            let strip_h = if bh == 0.0 { STRIP_H } else { 0.0 };
            let top = bh.max(strip_h);
            let area = R { x: o, y: top, w: (w - 2.0 * o).max(50.0), h: (h - top - o).max(50.0) };
            let strip = (strip_h > 0.0).then_some(R { x: o, y: 0.0, w: area.w, h: strip_h });
            let sidebar = R { x: 0.0, y: 0.0, w, h: bh };
            return self.layout_panes(sidebar, area, strip, g);
        }
        let left = t.sidebar_position != "right";
        let sidebar = if left { R { x: 0.0, y: 0.0, w: sw, h } } else { R { x: w - sw, y: 0.0, w: sw, h } };
        // Barre masquée : fine bande de survol qui la fait réapparaître.
        let side = if sw > 0.0 { sw } else if zero_gap { 4.0 } else { o.max(6.0) };
        // Mode compact : une bande de titre (déplacement + boutons de fenêtre) remplace les barres d'outils.
        let strip_h = if self.cfg.compact { STRIP_H } else { 0.0 };
        let top = if strip_h > 0.0 { strip_h } else { o };
        let area = R {
            x: if left { side } else { o },
            y: top,
            w: (w - side - o).max(50.0),
            h: (h - top - o).max(50.0),
        };
        let strip = (strip_h > 0.0).then_some(R { x: area.x, y: 0.0, w: area.w, h: strip_h });
        self.layout_panes(sidebar, area, strip, g)
    }

    /// Découpe la zone de contenu en barre de favoris, panneau DevTools et panneaux de navigation.
    fn layout_panes(&self, sidebar: R, mut area: R, strip: Option<R>, g: f64) -> Layout {
        let mut update_bar = None;
        if self.show_update_bar() {
            update_bar = Some(R { x: area.x, y: area.y, w: area.w, h: UPDATE_BAR_H });
            area.y += UPDATE_BAR_H + g;
            area.h = (area.h - UPDATE_BAR_H - g).max(50.0);
        }
        let mut bm_bar = None;
        if self.cfg.show_bookmarks_bar && self.fullscreen_tab.is_none() {
            bm_bar = Some(R { x: area.x, y: area.y, w: area.w, h: BM_BAR_H });
            area.y += BM_BAR_H + g;
            area.h = (area.h - BM_BAR_H - g).max(50.0);
        }
        let mut devtools = None;
        let mut extra_splitters = vec![];
        if self.devtools_open && self.devtools_wv.is_some() && self.fullscreen_tab.is_none() {
            let frac = self.cfg.devtools_size.clamp(0.15, 0.75);
            if self.cfg.devtools_dock == "right" {
                let avail = (area.w - g).max(100.0);
                let dt_w = (avail * frac).clamp(240.0, (avail - 200.0).max(240.0));
                let pw = (avail - dt_w).max(100.0);
                devtools = Some(R { x: area.x + pw + g, y: area.y, w: dt_w, h: area.h });
                extra_splitters.push(Splitter { kind: "dt_x", index: 0, r: R { x: area.x + pw, y: area.y, w: g, h: area.h } });
                area.w = pw;
            } else {
                let avail = (area.h - g).max(100.0);
                let dt_h = (avail * frac).clamp(150.0, (avail - 160.0).max(150.0));
                let ph = (avail - dt_h).max(100.0);
                devtools = Some(R { x: area.x, y: area.y + ph + g, w: area.w, h: dt_h });
                extra_splitters.push(Splitter { kind: "dt_y", index: 0, r: R { x: area.x, y: area.y + ph, w: area.w, h: g } });
                area.h = ph;
            }
        }
        let n = self.session.panes.len().max(1);
        let mut frames = vec![];
        let mut splitters = vec![];
        let mode = if n == 1 { "single" } else { self.cfg.split_layout.as_str() };
        let s = &self.session;
        match (mode, n) {
            ("single", _) => frames.push(area),
            ("rows", _) => {
                for (i, (off, len)) in split_weights(area.h, g, &s.weights).into_iter().enumerate() {
                    frames.push(R { x: area.x, y: area.y + off, w: area.w, h: len });
                    if i + 1 < n {
                        splitters.push(Splitter { kind: "row", index: i, r: R { x: area.x, y: area.y + off + len, w: area.w, h: g } });
                    }
                }
            }
            ("grid", 2) | ("main", 2) => {
                let lw = (area.w - g) * s.split_x;
                frames.push(R { x: area.x, y: area.y, w: lw, h: area.h });
                frames.push(R { x: area.x + lw + g, y: area.y, w: area.w - lw - g, h: area.h });
                splitters.push(Splitter { kind: "x", index: 0, r: R { x: area.x + lw, y: area.y, w: g, h: area.h } });
            }
            ("grid", _) => {
                let lw = (area.w - g) * s.split_x;
                let th = (area.h - g) * s.split_y;
                let rw = area.w - lw - g;
                let bh = area.h - th - g;
                frames.push(R { x: area.x, y: area.y, w: lw, h: th });
                frames.push(R { x: area.x + lw + g, y: area.y, w: rw, h: th });
                if n == 3 {
                    frames.push(R { x: area.x, y: area.y + th + g, w: area.w, h: bh });
                    splitters.push(Splitter { kind: "x", index: 0, r: R { x: area.x + lw, y: area.y, w: g, h: th } });
                } else {
                    frames.push(R { x: area.x, y: area.y + th + g, w: lw, h: bh });
                    frames.push(R { x: area.x + lw + g, y: area.y + th + g, w: rw, h: bh });
                    splitters.push(Splitter { kind: "x", index: 0, r: R { x: area.x + lw, y: area.y, w: g, h: area.h } });
                }
                splitters.push(Splitter { kind: "y", index: 0, r: R { x: area.x, y: area.y + th, w: area.w, h: g } });
            }
            ("main", _) => {
                let lw = (area.w - g) * s.split_x;
                let rx = area.x + lw + g;
                let rw = area.w - lw - g;
                frames.push(R { x: area.x, y: area.y, w: lw, h: area.h });
                splitters.push(Splitter { kind: "x", index: 0, r: R { x: area.x + lw, y: area.y, w: g, h: area.h } });
                let rest = n - 1;
                let weights: Vec<f64> = if rest == 2 { vec![s.split_y, 1.0 - s.split_y] } else { vec![1.0; rest] };
                for (i, (off, len)) in split_weights(area.h, g, &weights).into_iter().enumerate() {
                    frames.push(R { x: rx, y: area.y + off, w: rw, h: len });
                    if rest == 2 && i == 0 {
                        splitters.push(Splitter { kind: "y", index: 0, r: R { x: rx, y: area.y + off + len, w: rw, h: g } });
                    }
                }
            }
            _ => {
                // "cols" (par défaut)
                for (i, (off, len)) in split_weights(area.w, g, &s.weights).into_iter().enumerate() {
                    frames.push(R { x: area.x + off, y: area.y, w: len, h: area.h });
                    if i + 1 < n {
                        splitters.push(Splitter { kind: "col", index: i, r: R { x: area.x + off + len, y: area.y, w: g, h: area.h } });
                    }
                }
            }
        }
        splitters.extend(extra_splitters);
        Layout { sidebar, area, frames, splitters, strip, update_bar, bm_bar, devtools }
    }

    fn toolbar_h(&self) -> f64 {
        if self.cfg.compact || self.fullscreen_tab.is_some() { 0.0 } else { self.cfg.theme.toolbar_height }
    }

    /// Zone de la page dans un cadre : sous la barre d'outils, à l'intérieur de la bordure.
    /// À `gap == 0`, seules la barre d'outils / bordure haute restent (pas de bordure gauche, droite ni basse).
    fn content_rect(&self, frame: R) -> R {
        let th = self.toolbar_h();
        let b = self.cfg.theme.pane_border.clamp(0.0, 4.0);
        if self.cfg.theme.gap <= 0.001 {
            return R { x: frame.x, y: frame.y + th.max(b), w: frame.w.max(10.0), h: (frame.h - th.max(b)).max(10.0) };
        }
        R { x: frame.x + b, y: frame.y + th.max(b), w: (frame.w - 2.0 * b).max(10.0), h: (frame.h - th.max(b) - b).max(10.0) }
    }

    // ----- WebViews des onglets -------------------------------------------

    fn ensure_view(&mut self, id: Id) {
        if self.views.contains_key(&id) {
            return;
        }
        let Some(tab) = self.session.tab(id) else { return };
        let url = if tab.url.is_empty() { self.cfg.new_tab_url.clone() } else { tab.url.clone() };
        let url = to_real_url(&url);
        let p_ipc = self.proxy.clone();
        let p_new = self.proxy.clone();
        let (r, g, b, a) = parse_hex_color(&self.cfg.theme.bg);
        let prof_serve = self.profile.clone();
        let mut builder = WebViewBuilder::new_with_web_context(&mut self.ctx)
            .with_url(url)
            .with_visible(false)
            .with_bounds(Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(100.0, 100.0).into() })
            .with_custom_protocol("ferrum".into(), move |wid, req| serve(&prof_serve, wid, req))
            .with_incognito(self.private)
            .with_ipc_handler(move |req| {
                let uri = req.uri().to_string();
                let _ = p_ipc.send_event(UserEvent::PageIpc(id, uri, req.into_body()));
            })
            .with_new_window_req_handler(move |url, features| {
                if features.size.is_some() {
                    // Vraie popup (OAuth, paiement…) : on garde window.opener.
                    NewWindowResponse::Allow
                } else {
                    let _ = p_new.send_event(UserEvent::NewTab(url, Some(id)));
                    NewWindowResponse::Deny
                }
            })
            .with_background_color((r, g, b, a))
            .with_devtools(true)
            .with_clipboard(true)
            .with_hotkeys_zoom(true)
            .with_autoplay(true)
            .with_download_started_handler({
                let p = self.proxy.clone();
                move |url, _path| {
                    // WebView2 ne sait pas installer un .crx : il le télécharge puis échoue
                    // (« Download interrupted »). On l'intercepte et on l'installe nous-mêmes.
                    if extensions::is_crx_url(&url) {
                        let _ = p.send_event(UserEvent::InstallCrx(url));
                        return false;
                    }
                    true
                }
            })
            .with_browser_extensions_enabled(true)
            .with_environment(self.env.clone())
            .with_theme(if self.cfg.theme.mode == "light" { wry::Theme::Light } else { wry::Theme::Dark });
        if !self.cfg.user_agent.trim().is_empty() {
            builder = builder.with_user_agent(self.cfg.user_agent.trim());
        }
        match builder.build_as_child(&self.window) {
            Ok(view) => {
                wv::install_accelerators(&view, self.keymap.clone(), self.proxy.clone());
                wv::install_tab_hooks(&view, id, self.proxy.clone(), self.adblock.clone());
                wv::install_adblock(&view, id, self.adblock.clone(), self.proxy.clone());
                wv::install_network_observer(&view, id, self.adblock.clone(), self.proxy.clone());
                self.views.insert(
                    id,
                    Live {
                        wv: view,
                        visible: false,
                        last_visible: Instant::now(),
                        loading: true,
                        snap: wv::Snapshot::default(),
                        suspended: false,
                    },
                );
                if let Some(p) = &self.popup {
                    wv::raise(p);
                }
            }
            Err(e) => eprintln!("webview: {e}"),
        }
    }

    /// Positionne les WebViews visibles et cache les autres.
    fn relayout(&mut self) {
        let lay = self.layout();
        let (w, h) = self.logical_size();
        let _ = self.ui.set_bounds(Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(w, h).into() });
        let panes: Vec<Id> = match self.fullscreen_tab {
            Some(t) => vec![t],
            None => self.session.panes.clone(),
        };
        let scale = self.window.scale_factor();
        let b = self.cfg.theme.pane_border.clamp(0.0, 4.0);
        let r_px = if self.fullscreen_tab.is_some() || self.cfg.theme.gap <= 0.001 {
            0
        } else {
            ((self.cfg.theme.radius - b).max(0.0) * scale).round() as i32
        };
        let round_top = self.toolbar_h() <= 0.0 || self.fullscreen_tab.is_some();
        for id in &panes {
            self.ensure_view(*id);
        }
        for (i, id) in panes.iter().enumerate() {
            let frame = lay.frames.get(i).copied().unwrap_or(lay.area);
            let c = if self.fullscreen_tab.is_some() { frame } else { self.content_rect(frame) };
            if let Some(live) = self.views.get_mut(id) {
                let _ = live.wv.set_bounds(Rect {
                    position: LogicalPosition::new(c.x, c.y).into(),
                    size: LogicalSize::new(c.w, c.h).into(),
                });
                wv::set_rounded_corners(&live.wv, r_px, round_top);
                if !live.visible {
                    if live.suspended {
                        wv::set_low_memory(&live.wv, false);
                        live.suspended = false;
                    }
                    let _ = live.wv.set_visible(true);
                    live.visible = true;
                }
                live.last_visible = Instant::now();
            }
        }
        for (id, live) in self.views.iter_mut() {
            if live.visible && !panes.contains(id) {
                let _ = live.wv.set_visible(false);
                live.visible = false;
                live.last_visible = Instant::now();
            }
        }
        // Page d'accueil quand aucun onglet n'est affiché
        if panes.is_empty() {
            self.ensure_home();
            let c = self.content_rect(lay.frames.first().copied().unwrap_or(lay.area));
            if let Some(h) = &self.home {
                if self.home_suspended {
                    wv::set_low_memory(h, false);
                    self.home_suspended = false;
                }
                self.home_hidden_at = None;
                let _ = h.set_bounds(Rect { position: LogicalPosition::new(c.x, c.y).into(), size: LogicalSize::new(c.w, c.h).into() });
                wv::set_rounded_corners(h, r_px, round_top);
                let _ = h.set_visible(true);
            }
        } else if let Some(h) = &self.home {
            let _ = h.set_visible(false);
            self.home_hidden_at.get_or_insert_with(Instant::now);
        }
        // DevTools intégrés
        if let (Some(dt_r), Some(dt)) = (lay.devtools, &self.devtools_wv) {
            let _ = dt.set_bounds(Rect {
                position: LogicalPosition::new(dt_r.x + b, dt_r.y + DT_HEAD_H).into(),
                size: LogicalSize::new((dt_r.w - 2.0 * b).max(10.0), (dt_r.h - DT_HEAD_H - b).max(10.0)).into(),
            });
            wv::set_rounded_corners(dt, r_px, false);
            let _ = dt.set_visible(true);
        } else if let Some(dt) = &self.devtools_wv {
            let _ = dt.set_visible(false);
        }
        wv::lower(&self.ui);
        self.position_sidebar_overlay();
        self.position_palette();
        self.sync_bg_rects(&lay);
        self.update_title();
        self.ui_dirty = true;
        self.session_dirty = true;
    }

    fn ensure_sidebar_overlay(&mut self) {
        if self.sidebar_overlay.is_some() {
            return;
        }
        let p = self.proxy.clone();
        let prof_serve = self.profile.clone();
        let (r, g, b, a) = parse_hex_color(&self.cfg.theme.bg);
        let built = WebViewBuilder::new_with_web_context(&mut self.ctx)
            .with_url("ferrum://localhost/ui?overlay=1")
            .with_bounds(Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(240.0, 600.0).into() })
            .with_visible(false)
            .with_custom_protocol("ferrum".into(), move |wid, req| serve(&prof_serve, wid, req))
            .with_ipc_handler(move |req| {
                let _ = p.send_event(UserEvent::UiIpc(req.into_body()));
            })
            .with_background_color((r, g, b, a))
            .with_clipboard(true)
            .with_hotkeys_zoom(false)
            .with_browser_extensions_enabled(true)
            .with_environment(self.env.clone())
            .with_default_context_menus(cfg!(debug_assertions))
            .with_theme(if self.cfg.theme.mode == "light" { wry::Theme::Light } else { wry::Theme::Dark })
            .build_as_child(&self.window);
        if let Ok(ov) = built {
            wv::install_accelerators(&ov, self.keymap.clone(), self.proxy.clone());
            install_got_focus(&ov, self.proxy.clone());
            self.sidebar_overlay = Some(ov);
        }
    }

    fn position_sidebar_overlay(&mut self) {
        let Some(ov) = &self.sidebar_overlay else { return };
        let p = self.peek_progress.clamp(0.0, 1.0);
        let active = self.cfg.sidebar_mode == "hidden"
            && self.cfg.sidebar_hover_overlay
            && self.cfg.theme.sidebar_position != "top"
            && self.fullscreen_tab.is_none()
            && p > 0.001;
        if !active {
            let _ = ov.set_visible(false);
            self.overlay_hidden_at.get_or_insert_with(Instant::now);
            return;
        }
        self.overlay_hidden_at = None;
        if self.overlay_suspended {
            wv::set_low_memory(ov, false);
            self.overlay_suspended = false;
        }
        let (w, h) = self.logical_size();
        let sw = self.cfg.theme.sidebar_width.clamp(180.0, 520.0);
        let right = self.cfg.theme.sidebar_position == "right";
        let eased = if self.sidebar_peek { 1.0 - (1.0 - p).powi(3) } else { p * p * (3.0 - 2.0 * p) };
        let x = if right { w - sw * eased } else { -sw * (1.0 - eased) };
        let scale = self.window.scale_factor();
        let r_px = (self.cfg.theme.radius.max(0.0) * scale).round() as i32;
        let _ = ov.set_bounds(Rect {
            position: LogicalPosition::new(x, 0.0).into(),
            size: LogicalSize::new(sw, h).into(),
        });
        wv::set_rounded_corners(ov, r_px, true);
        let _ = ov.set_visible(true);
        wv::raise(ov);
        if let Some(pop) = &self.popup {
            wv::raise(pop);
        }
    }

    fn is_cursor_over_sidebar_or_edge(&self) -> bool {
        use windows::Win32::Foundation::{HWND, POINT};
        use windows::Win32::Graphics::Gdi::ScreenToClient;
        let (cx, cy) = cursor_pos();
        let mut pt = POINT { x: cx, y: cy };
        unsafe {
            let hwnd = HWND(self.window.hwnd() as _);
            if !ScreenToClient(hwnd, &mut pt).as_bool() {
                return false;
            }
        }
        let scale = self.window.scale_factor().max(0.5);
        let lx = pt.x as f64 / scale;
        let ly = pt.y as f64 / scale;
        let (w, h) = self.logical_size();
        if ly < 0.0 || ly > h {
            return false;
        }
        let sw = self.cfg.theme.sidebar_width.clamp(180.0, 520.0);
        if self.cfg.theme.sidebar_position == "right" {
            lx >= w - sw - 6.0 && lx <= w + 4.0
        } else {
            lx >= -4.0 && lx <= sw + 6.0
        }
    }

    fn bg_geom_for(&self, _lay: &Layout, rect: Option<R>) -> Value {
        let (win_w, win_h) = self.logical_size();
        let r = rect.unwrap_or(R { x: 0.0, y: 0.0, w: win_w, h: win_h });
        json!({
            "stitched": self.cfg.link_sidebar_background && self.fullscreen_tab.is_none(),
            "win_w": win_w,
            "win_h": win_h,
            "x": r.x,
            "y": r.y,
        })
    }

    fn sync_bg_rects(&self, lay: &Layout) {
        if self.session.panes.is_empty() {
            if let Some(h) = &self.home {
                let c = self.content_rect(lay.frames.first().copied().unwrap_or(lay.area));
                let geom = self.bg_geom_for(lay, Some(c));
                let _ = h.evaluate_script(&format!("window.ferrumBgRect && ferrumBgRect({geom})"));
            }
        } else {
            for (i, id) in self.session.panes.iter().enumerate() {
                if let Some(live) = self.views.get(id) {
                    if live.visible && live.snap.url.starts_with(INTERNAL) {
                        let frame = lay.frames.get(i).copied().unwrap_or(lay.area);
                        let c = self.content_rect(frame);
                        let geom = self.bg_geom_for(lay, Some(c));
                        let _ = live.wv.evaluate_script(&format!("window.ferrumBgRect && ferrumBgRect({geom})"));
                    }
                }
            }
        }
    }

    /// Crée la vue « page d'accueil ». Toute navigation depuis cette page ouvre un vrai onglet.
    fn ensure_home(&mut self) {
        if self.home.is_some() {
            return;
        }
        let p_ipc = self.proxy.clone();
        let p_nav = self.proxy.clone();
        let (r, g, b, a) = parse_hex_color(&self.cfg.theme.bg);
        let prof_serve = self.profile.clone();
        let built = WebViewBuilder::new_with_web_context(&mut self.ctx)
            .with_url("ferrum://localhost/newtab")
            .with_bounds(Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(100.0, 100.0).into() })
            .with_custom_protocol("ferrum".into(), move |wid, req| serve(&prof_serve, wid, req))
            .with_incognito(self.private)
            .with_ipc_handler(move |req| {
                let uri = req.uri().to_string();
                let _ = p_ipc.send_event(UserEvent::PageIpc(HOME_ID, uri, req.into_body()));
            })
            .with_navigation_handler(move |url| {
                if url.starts_with(INTERNAL) || url.starts_with("about:") {
                    return true;
                }
                let _ = p_nav.send_event(UserEvent::OpenUrl(url));
                false
            })
            .with_new_window_req_handler({
                let p = self.proxy.clone();
                move |url, _| {
                    let _ = p.send_event(UserEvent::OpenUrl(url));
                    NewWindowResponse::Deny
                }
            })
            .with_background_color((r, g, b, a))
            .with_environment(self.env.clone())
            .with_browser_extensions_enabled(true)
            .with_default_context_menus(false)
            .build_as_child(&self.window);
        if let Ok(v) = built {
            wv::install_accelerators(&v, self.keymap.clone(), self.proxy.clone());
            self.home = Some(v);
        }
    }

    /// Vue d'un onglet ou de la page d'accueil.
    fn view_of(&self, id: Id) -> Option<&WebView> {
        if id == HOME_ID {
            self.home.as_ref()
        } else {
            self.views.get(&id).map(|l| &l.wv)
        }
    }

    fn focus_active(&self) {
        if let Some(v) = self.active_view() {
            let _ = v.focus();
        } else if let Some(h) = &self.home {
            let _ = h.focus();
        }
    }

    fn update_title(&self) {
        let title = self
            .session
            .active_tab()
            .and_then(|id| self.session.tab(id))
            .map(|t| if t.title.is_empty() { to_display_url(&t.url) } else { t.title.clone() })
            .unwrap_or_default();
        let priv_lbl = self.i18n.t("page.private_suffix");
        self.window.set_title(&if title.is_empty() {
            if self.private { format!("Ferrum ({priv_lbl})") } else { "Ferrum".to_string() }
        } else if self.private {
            format!("{title} — Ferrum ({priv_lbl})")
        } else {
            format!("{title} — Ferrum")
        });
    }

    // ----- opérations sur les onglets --------------------------------------

    fn open_tab(&mut self, url: &str, folder: Option<Id>, show: bool) -> Id {
        let after = self.session.active_tab();
        let folder = folder.or_else(|| after.and_then(|a| self.session.tab(a)).filter(|t| !t.pinned).and_then(|t| t.folder));
        let id = self.session.add_tab(url, folder, after);
        if show {
            self.session.show_tab(id);
            self.relayout();
            self.focus_active();
        }
        self.ui_dirty = true;
        self.session_dirty = true;
        id
    }

    fn select_tab(&mut self, id: Id) {
        if self.session.tab(id).is_none() {
            return;
        }
        self.session.show_tab(id);
        self.relayout();
        self.focus_active();
    }

    fn close_tab(&mut self, id: Id) {
        // Un onglet épinglé n'est pas supprimé : il est simplement déchargé.
        if self.session.tab(id).is_some_and(|t| t.pinned) && self.session.tabs.len() > 1 {
            if self.session.panes.contains(&id) {
                let next = self.session.visual_order().into_iter().find(|t| *t != id && !self.session.panes.contains(t));
                if let Some(n) = next {
                    let i = self.session.panes.iter().position(|p| *p == id).unwrap();
                    self.session.panes[i] = n;
                } else if self.session.panes.len() > 1 {
                    let i = self.session.panes.iter().position(|p| *p == id).unwrap();
                    self.session.close_pane(i);
                }
            }
            self.views.remove(&id);
            self.relayout();
            return;
        }
        self.session.close_tab(id);
        self.views.remove(&id);
        self.media_cache.remove(&id);
        self.adblock.clear_tab(id);
        self.adblock.counts.borrow_mut().remove(&id);
        if self.devtools_target == Some(id) {
            self.close_devtools();
        }
        // Dernier onglet fermé : retour à la page d'accueil (aucun onglet n'est créé).
        if !self.session.tabs.is_empty() && self.session.panes.is_empty() {
            let first = self.session.visual_order()[0];
            self.session.show_tab(first);
        }
        self.relayout();
        self.focus_active();
    }

    fn navigate(&mut self, id: Id, url: &str) {
        let real = to_real_url(url);
        if let Some(t) = self.session.tab_mut(id) {
            t.url = url.to_string();
        }
        match self.views.get(&id) {
            Some(l) => {
                let _ = l.wv.load_url(&real);
            }
            None => self.relayout(),
        }
        self.ui_dirty = true;
    }

    fn split_new(&mut self, url: Option<String>) {
        if self.session.panes.len() >= MAX_PANES {
            self.toast(self.i18n.t("toast.max_panes").to_string());
            return;
        }
        let url = url.unwrap_or_else(|| self.cfg.new_tab_url.clone());
        let after = self.session.active_tab();
        let folder = after.and_then(|a| self.session.tab(a)).and_then(|t| t.folder);
        let id = self.session.add_tab(&url, folder, after);
        self.session.split_with(id);
        self.relayout();
        self.focus_active();
    }

    fn split_tab(&mut self, id: Id) {
        if !self.session.split_with(id) {
            self.toast(self.i18n.t("toast.max_panes").to_string());
        }
        self.relayout();
        self.focus_active();
    }

    fn cycle_tab(&mut self, delta: i64) {
        let order = self.session.visual_order();
        if order.is_empty() {
            return;
        }
        let cur = self.session.active_tab().and_then(|a| order.iter().position(|x| *x == a)).unwrap_or(0) as i64;
        let n = order.len() as i64;
        let next = order[(((cur + delta) % n + n) % n) as usize];
        self.select_tab(next);
    }

    fn sleep_tab(&mut self, id: Id) {
        if self.session.panes.contains(&id) {
            return;
        }
        if let Some(l) = self.views.remove(&id) {
            self.media_cache.remove(&id);
            if let Some(t) = self.session.tab_mut(id) {
                if !l.snap.url.is_empty() {
                    t.url = to_display_url(&l.snap.url);
                }
            }
        }
        self.ui_dirty = true;
    }

    // ----- actions (raccourcis, boutons, palette) ----------------------------

    fn run_action(&mut self, action: &str) {
        let active = self.session.active_tab();
        match action {
            "palette" => self.open_palette("current"),
            "new_tab" => self.open_palette("new"),
            "command_palette" => self.open_palette("command"),
            "close_tab" => match active {
                Some(a) => self.close_tab(a),
                // Page d'accueil sans aucun onglet : Ctrl+W ferme l'application.
                None if self.session.tabs.is_empty() => self.quit = true,
                None => {}
            },
            "reopen_closed" => {
                if let Some(t) = self.session.closed.pop() {
                    let id = self.open_tab(&t.url, t.folder, true);
                    if let Some(n) = self.session.tab_mut(id) {
                        n.title = t.title;
                        n.favicon = t.favicon;
                    }
                }
            }
            "next_tab" => self.cycle_tab(1),
            "prev_tab" => self.cycle_tab(-1),
            "duplicate_tab" => {
                if let Some(t) = active.and_then(|a| self.session.tab(a)).cloned() {
                    self.open_tab(&t.url, t.folder, true);
                }
            }
            "pin_tab" => {
                if let Some(t) = active.and_then(|a| self.session.tab_mut(a)) {
                    t.pinned = !t.pinned;
                    self.ui_dirty = true;
                    self.session_dirty = true;
                }
            }
            "copy_url" => {
                if let Some(t) = active.and_then(|a| self.session.tab(a)) {
                    let url = to_display_url(&t.url);
                    set_clipboard(&url);
                    self.toast(self.i18n.t("toast.url_copied").to_string());
                }
            }
            "reload" => {
                if let Some(v) = self.active_view() {
                    let _ = v.reload();
                }
            }
            "hard_reload" => {
                if let Some(v) = self.active_view() {
                    wv::hard_reload(v);
                }
            }
            "back" => {
                if let Some(v) = self.active_view() {
                    let _ = v.evaluate_script("history.back()");
                }
            }
            "forward" => {
                if let Some(v) = self.active_view() {
                    let _ = v.evaluate_script("history.forward()");
                }
            }
            "home" => {
                if let Some(a) = active {
                    let url = self.cfg.new_tab_url.clone();
                    self.navigate(a, &url);
                }
            }
            "split_new" => self.open_palette("split"),
            "split_close" => {
                let i = self.session.focused_pane;
                self.session.close_pane(i);
                self.relayout();
                self.focus_active();
            }
            "split_unsplit" => {
                if let Some(a) = active {
                    self.session.panes = vec![a];
                    self.session.focused_pane = 0;
                    self.session.fix_weights();
                    self.relayout();
                }
            }
            "pane_next" | "pane_prev" => {
                let n = self.session.panes.len();
                if n > 1 {
                    let d = if action == "pane_next" { 1 } else { n - 1 };
                    self.session.focused_pane = (self.session.focused_pane + d) % n;
                    self.ui_dirty = true;
                    self.focus_active();
                    self.update_title();
                }
            }
            "cycle_layout" => {
                const L: [&str; 4] = ["cols", "rows", "grid", "main"];
                let i = L.iter().position(|l| *l == self.cfg.split_layout).unwrap_or(0);
                self.cfg.split_layout = L[(i + 1) % L.len()].into();
                self.config_dirty = true;
                self.relayout();
                let name = match self.cfg.split_layout.as_str() {
                    "cols" => self.i18n.t("layout.cols"),
                    "rows" => self.i18n.t("layout.rows"),
                    "grid" => self.i18n.t("layout.grid"),
                    _ => self.i18n.t("layout.main"),
                };
                self.toast(self.i18n.tf("toast.layout", &[("name", name)]));
            }
            "toggle_sidebar" => {
                let next = match self.cfg.sidebar_mode.as_str() {
                    "full" => "icons",
                    "icons" => "hidden",
                    _ => "full",
                };
                self.set_sidebar_mode(next);
            }
            "sidebar_hide" => {
                if self.cfg.sidebar_mode == "hidden" {
                    let m = self.sidebar_restore.clone();
                    self.set_sidebar_mode(&m);
                } else {
                    self.set_sidebar_mode("hidden");
                }
            }
            "toggle_compact" => {
                self.cfg.compact = !self.cfg.compact;
                self.config_dirty = true;
                self.relayout();
            }
            "new_folder" => {
                let id = self.session.add_folder(self.i18n.t("common.new_folder"), None);
                if let Some(a) = active {
                    if let Some(t) = self.session.tab_mut(a) {
                        if !t.pinned {
                            t.folder = Some(id);
                        }
                    }
                }
                self.session_dirty = true;
                self.ui_dirty = true;
                let _ = self.ui.evaluate_script(&format!("ferrum.renameFolder({id})"));
                let _ = self.ui.focus();
            }
            "new_private_window" => self.spawn_instance(&self.profile_id.clone(), true),
            "bookmark_tab" => {
                let (w, _) = self.logical_size();
                self.toggle_bookmark_popup(active, (w - 300.0).max(20.0), 64.0);
            }
            "bookmarks" => self.open_internal("ferrum://bookmarks"),
            "toggle_bookmarks_bar" => {
                self.cfg.show_bookmarks_bar = !self.cfg.show_bookmarks_bar;
                self.config_dirty = true;
                self.relayout();
            }
            "history" => self.open_internal("ferrum://history"),
            "toggle_adblock_site" => self.toggle_adblock_site(),
            "extensions" => self.open_internal("ferrum://settings#extensions"),
            "settings" => self.open_internal("ferrum://settings"),
            "devtools" => self.toggle_devtools(),
            "fullscreen" => {
                self.window_fullscreen = !self.window_fullscreen;
                self.window.set_fullscreen(if self.window_fullscreen { Some(Fullscreen::Borderless(None)) } else { None });
            }
            "tab_last" => {
                if let Some(id) = self.session.visual_order().last().copied() {
                    self.select_tab(id);
                }
            }
            a if a.starts_with("tab_") => {
                if let Ok(n) = a[4..].parse::<usize>() {
                    if let Some(id) = self.session.visual_order().get(n - 1).copied() {
                        self.select_tab(id);
                    }
                }
            }
            "sleep_tab" => {
                if let Some(a) = active {
                    // Endort l'onglet actif : on affiche l'onglet suivant à sa place.
                    let next = self.session.visual_order().into_iter().find(|t| *t != a && !self.session.panes.contains(t));
                    if let Some(n) = next {
                        self.session.show_tab(n);
                        self.relayout();
                        self.sleep_tab(a);
                        self.toast(self.i18n.t("toast.tab_sleeping").to_string());
                    }
                }
            }
            "quit" => self.quit = true,
            _ => {}
        }
    }

    fn open_internal(&mut self, url: &str) {
        let base = url.split('#').next().unwrap_or(url);
        let existing = self.session.tabs.iter().find(|t| t.url.starts_with(base)).map(|t| t.id);
        match existing {
            Some(id) => {
                self.select_tab(id);
                if url.contains('#') {
                    self.navigate(id, url);
                }
            }
            None => {
                self.open_tab(url, None, true);
            }
        }
    }

    fn start_win_drag(&mut self, kind: &str) {
        if !left_button_down() {
            return;
        }
        let cursor = cursor_pos();
        if kind == "move" && self.window.is_maximized() {
            // Glisser une fenêtre agrandie la restaure sous le curseur, comme Windows.
            let before = self.window.outer_size();
            self.window.set_maximized(false);
            let after = self.window.outer_size();
            let ratio = if let Ok(p) = self.window.outer_position() {
                ((cursor.0 - p.x) as f64 / before.width.max(1) as f64).clamp(0.0, 1.0)
            } else {
                0.5
            };
            let x = cursor.0 - (after.width as f64 * ratio) as i32;
            self.window.set_outer_position(tao::dpi::PhysicalPosition::new(x, cursor.1 - 16));
        }
        let pos = self.window.outer_position().map(|p| (p.x, p.y)).unwrap_or((0, 0));
        let size = self.window.inner_size();
        self.win_drag = Some(WinDrag { kind: kind.to_string(), cursor, pos, size: (size.width as i32, size.height as i32) });
    }

    /// Une étape de déplacement/redimensionnement ; renvoie false quand le bouton est relâché.
    fn step_win_drag(&mut self) -> bool {
        let Some(d) = &self.win_drag else { return false };
        let (cx, cy) = cursor_pos();
        let (dx, dy) = (cx - d.cursor.0, cy - d.cursor.1);
        if d.kind == "move" {
            self.window.set_outer_position(tao::dpi::PhysicalPosition::new(d.pos.0 + dx, d.pos.1 + dy));
        } else {
            let scale = self.window.scale_factor();
            let (minw, minh) = ((520.0 * scale) as i32, (360.0 * scale) as i32);
            let (mut x, mut y, mut w, mut h) = (d.pos.0, d.pos.1, d.size.0, d.size.1);
            if d.kind.contains('e') {
                w = (d.size.0 + dx).max(minw);
            }
            if d.kind.contains('s') {
                h = (d.size.1 + dy).max(minh);
            }
            if d.kind.contains('w') {
                w = (d.size.0 - dx).max(minw);
                x = d.pos.0 + d.size.0 - w;
            }
            if d.kind.contains('n') {
                h = (d.size.1 - dy).max(minh);
                y = d.pos.1 + d.size.1 - h;
            }
            self.window.set_outer_position(tao::dpi::PhysicalPosition::new(x, y));
            self.window.set_inner_size(tao::dpi::PhysicalSize::new(w as u32, h as u32));
        }
        if !left_button_down() {
            let moved_to_top = self.win_drag.as_ref().is_some_and(|d| d.kind == "move") && cy <= 0;
            self.win_drag = None;
            if moved_to_top {
                self.window.set_maximized(true);
            }
            return false;
        }
        true
    }

    fn set_sidebar_mode(&mut self, mode: &str) {
        if self.cfg.sidebar_mode != "hidden" {
            self.sidebar_restore = self.cfg.sidebar_mode.clone();
        }
        self.cfg.sidebar_mode = mode.to_string();
        self.sidebar_peek = false;
        self.peek_progress = 0.0;
        self.peek_last = None;
        if mode == "hidden" && self.cfg.sidebar_hover_overlay && self.cfg.theme.sidebar_position != "top" {
            self.ensure_sidebar_overlay();
        } else {
            self.sidebar_overlay = None;
            self.sidebar_overlay_ready = false;
            self.overlay_suspended = false;
            self.overlay_hidden_at = None;
        }
        self.config_dirty = true;
        self.relayout();
    }

    fn toggle_adblock_site(&mut self) {
        let Some(id) = self.session.active_tab() else { return };
        let url = self.session.tab(id).map(|t| t.url.clone()).unwrap_or_default();
        let host = blocker::host_of(&url);
        if host.is_empty() || url.starts_with("ferrum://") {
            return;
        }
        let was_allowed = blocker::is_allowlisted(&self.cfg.adblock, &url);
        let list = &mut self.cfg.adblock.allowlist;
        if was_allowed {
            list.retain(|d| !(host == d.trim_start_matches("www.") || host.ends_with(&format!(".{d}"))));
            self.toast(self.i18n.tf("toast.adblock_on", &[("host", &host)]));
        } else {
            list.push(host.clone());
            self.toast(self.i18n.tf("toast.adblock_off", &[("host", &host)]));
        }
        *self.adblock.cfg.borrow_mut() = self.cfg.adblock.clone();
        self.config_dirty = true;
        if let Some(v) = self.active_view() {
            let _ = v.reload();
        }
    }

    // ----- palette (barre d'adresse / commandes) ---------------------------

    fn palette_rect(&self) -> R {
        if let Some(r) = self.overlay_rect {
            return r;
        }
        let (w, h) = self.logical_size();
        let pc = &self.cfg.palette;
        let pw = (w - 40.0).min(pc.width.clamp(440.0, 960.0)).max(300.0);
        let ph = (h - 80.0).min(pc.max_height.clamp(240.0, 680.0)).max(200.0);
        let lay = self.layout();
        let cx = lay.area.x + lay.area.w / 2.0;
        let y = match pc.position.as_str() {
            "top" => 24.0,
            "center" => ((h - ph) / 2.0).max(20.0),
            _ => (h * 0.12).min(120.0),
        };
        R { x: (cx - pw / 2.0).clamp(10.0, (w - pw - 10.0).max(10.0)), y: y.clamp(8.0, (h - ph - 8.0).max(8.0)), w: pw, h: ph }
    }

    fn position_palette(&self) {
        if !self.palette_open || self.window.is_minimized() {
            return;
        }
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
        let r = self.palette_rect();
        let origin = self.window.inner_position().unwrap_or(PhysicalPosition::new(0, 0));
        let scale = self.window.scale_factor();
        let px = origin.x + (r.x * scale).round() as i32;
        let py = origin.y + (r.y * scale).round() as i32;
        let pw = (r.w * scale).round().max(1.0) as i32;
        let ph = (r.h * scale).round().max(1.0) as i32;
        let pal_hwnd = HWND(self.palette_win.hwnd() as _);
        unsafe {
            let _ = SetWindowPos(pal_hwnd, None, px, py, pw, ph, SWP_NOACTIVATE | SWP_NOZORDER);
        }
        if let Some(p) = &self.palette {
            let _ = p.set_bounds(Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(r.w, r.h).into() });
        }
        let is_search = self.overlay_rect.is_none();
        let use_blur = is_search && self.cfg.palette.transparent && self.cfg.palette.blur;
        let rad = if is_search { self.cfg.palette.radius } else { self.cfg.theme.radius };
        let r_px = (rad.max(0.0) * scale).round() as i32;
        wv::set_window_backdrop(pal_hwnd, use_blur, self.cfg.theme.mode != "light", r_px);
    }

    fn open_palette(&mut self, mode: &str) {
        self.close_popup();
        self.palette_folder = None;
        self.ensure_palette();
        if self.palette.is_none() {
            return;
        }
        self.show_palette(mode);
    }

    /// Crée la palette (cachée). Appelé au démarrage pour qu'elle soit prête instantanément.
    fn ensure_palette(&mut self) {
        if self.palette.is_none() {
            let p = self.proxy.clone();
            let r = self.palette_rect();
            let prof_serve = self.profile.clone();
            let built = WebViewBuilder::new_with_web_context(&mut self.ctx)
                .with_url("ferrum://localhost/palette")
                .with_bounds(Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(r.w, r.h).into() })
                .with_visible(false)
                .with_transparent(true)
                .with_custom_protocol("ferrum".into(), move |wid, req| serve(&prof_serve, wid, req))
                .with_ipc_handler(move |req| {
                    let _ = p.send_event(UserEvent::PaletteIpc(req.into_body()));
                })
                .with_environment(self.env.clone())
                .with_browser_extensions_enabled(true)
                .with_default_context_menus(false)
                .with_hotkeys_zoom(false)
                .build(&self.palette_win);
            match built {
                Ok(v) => {
                    wv::install_accelerators(&v, self.keymap.clone(), self.proxy.clone());
                    install_lost_focus(&v, self.proxy.clone(), "palette");
                    install_got_focus(&v, self.proxy.clone());
                    self.palette = Some(v);
                }
                Err(e) => eprintln!("palette: {e}"),
            }
        }
    }

    /// Affiche un menu ou un panneau flottant (au-dessus des pages) à la position donnée.
    fn show_overlay(&mut self, payload: Value, x: f64, y: f64, w: f64, h: f64, above: Option<f64>) {
        self.close_popup();
        self.ensure_palette();
        if self.palette.is_none() {
            return;
        }
        let (ww, wh) = self.logical_size();
        let w = w.clamp(120.0, (ww - 8.0).max(120.0));
        let h = h.clamp(40.0, (wh - 8.0).max(40.0));
        self.overlay_above = above;
        let y = above.map_or(y, |a| a - h);
        self.overlay_rect = Some(R { x: x.clamp(4.0, (ww - w - 4.0).max(4.0)), y: y.clamp(4.0, (wh - h - 4.0).max(4.0)), w, h });
        self.present_overlay(payload);
    }

    /// Le contenu du menu a mesuré sa vraie hauteur : on ajuste (et on remonte s'il dépasse).
    fn resize_overlay(&mut self, h: f64) {
        let (_, wh) = self.logical_size();
        if let Some(r) = self.overlay_rect.as_mut() {
            r.h = h.clamp(40.0, (wh - 8.0).max(40.0));
            if let Some(a) = self.overlay_above {
                // Ouvert au-dessus d'un bouton : le bas du menu reste collé au bouton.
                r.y = (a - r.h).max(4.0);
            }
            if r.y + r.h > wh - 4.0 {
                r.y = (wh - r.h - 4.0).max(4.0);
            }
        }
        self.position_palette();
    }

    fn present_overlay(&mut self, payload: Value) {
        self.palette_open = true;
        self.palette_opened_at = Instant::now();
        self.palette_closed_at = None;
        let p = self.palette.as_ref().unwrap();
        if self.palette_suspended {
            wv::set_low_memory(p, false);
            self.palette_suspended = false;
        }
        if self.palette_loaded {
            let _ = p.evaluate_script(&format!("window.palette && palette.open({payload})"));
        }
        self.palette_payload = Some(payload);
        self.position_palette();
        let _ = p.set_visible(true);
        self.palette_win.set_visible(true);
        if self.overlay_rect.is_none() && self.cfg.palette.transparent && self.cfg.palette.blur {
            wv::strip_sysmenu(windows::Win32::Foundation::HWND(self.palette_win.hwnd() as _));
        }
        self.palette_win.set_focus();
        let _ = p.focus();
    }

    fn adblock_panel_payload(&self) -> Option<Value> {
        let id = self.session.active_tab()?;
        let url = self.session.tab(id).map(|t| t.url.clone()).unwrap_or_default();
        let web = url.starts_with("http://") || url.starts_with("https://");
        let host = blocker::host_of(&url);
        let items = self.adblock.blocked_items.borrow().get(&id).cloned().unwrap_or_default();
        let exceptions: Vec<Value> = self
            .cfg
            .adblock
            .exceptions
            .iter()
            .filter(|ex| ex.page_host.is_empty() || blocker::host_matches(&host, &ex.page_host))
            .map(|ex| json!({"page_host": ex.page_host, "domain": ex.domain, "kind": ex.kind}))
            .collect();
        let ext_blockers: Vec<Value> = self
            .adblock
            .ext_blockers
            .borrow()
            .iter()
            .map(|(eid, name)| json!({"id": eid, "name": name}))
            .collect();
        Some(json!({
            "mode": "adblock",
            "i18n": self.i18n.dict_json(),
            "theme": self.theme_vars(),
            "user_chrome": self.user_chrome,
            "host": host,
            "web": web,
            "enabled": self.cfg.adblock.enabled,
            "site_on": !blocker::is_allowlisted(&self.cfg.adblock, &url),
            "ready": self.adblock.blocker.borrow().is_some(),
            "building": self.adblock_building,
            "page": self.adblock.counts.borrow().get(&id).copied().unwrap_or(0),
            "total": *self.adblock.total.borrow(),
            "items": items,
            "exceptions": exceptions,
            "ext_blockers": ext_blockers,
        }))
    }

    fn adblock_panel(&mut self, x: f64, y: f64, above: Option<f64>) {
        let Some(payload) = self.adblock_panel_payload() else { return };
        self.show_overlay(payload, x, y, 400.0, 420.0, above);
    }

    fn refresh_adblock_panel(&self) {
        if !self.palette_open {
            return;
        }
        if let (Some(p), Some(payload)) = (&self.palette, self.adblock_panel_payload()) {
            let _ = p.evaluate_script(&format!("window.palette && palette.open({payload})"));
        }
    }

    fn start_preinstall_defaults(&mut self, force: bool) {
        let base_cache = self.base_dir.join("preinstalled-cache");
        let ext_root = self.profile.join("extensions");
        let ver = self.chromium.clone();
        let mut started_any = false;
        for (store_id, _name) in extensions::DEFAULT_EXTENSIONS {
            let already_installed = self.ext_list.iter().any(|e| e.meta.store_id == *store_id);
            if already_installed {
                if !self.ext.preinstalled_done.iter().any(|s| s == store_id) {
                    self.ext.preinstalled_done.push((*store_id).to_string());
                    self.ext.save(&self.profile);
                }
                continue;
            }
            if !force && self.ext.preinstalled_done.iter().any(|s| s == store_id) {
                continue;
            }
            started_any = true;
            let sid = (*store_id).to_string();
            let cache_dir = base_cache.join(&sid);
            let root = ext_root.clone();
            let v = ver.clone();
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let res = if cache_dir.join("manifest.json").exists() {
                    let dest = root.join(&sid);
                    if dest.exists() {
                        let _ = std::fs::remove_dir_all(&dest);
                    }
                    extensions::copy_dir_recursive(&cache_dir, &dest).map(|_| dest).map_err(|e| e.to_string())
                } else {
                    match extensions::download_from_store(&sid, &root, &v) {
                        Ok(dest) => {
                            let _ = std::fs::remove_dir_all(&cache_dir);
                            let _ = extensions::copy_dir_recursive(&dest, &cache_dir);
                            Ok(dest)
                        }
                        Err(e) => Err(e.to_string()),
                    }
                };
                let _ = proxy.send_event(UserEvent::ExtPreinstallReady(sid, res));
            });
        }
        if started_any {
            self.suppress_ext_welcome_until = Some(Instant::now() + Duration::from_secs(12));
        }
    }

    fn show_palette(&mut self, mode: &str) {
        self.overlay_rect = None;
        let active = self.session.active_tab().and_then(|a| self.session.tab(a));
        let current = active.map(|t| to_display_url(&t.url)).unwrap_or_default();
        let tabs: Vec<Value> = self
            .session
            .tabs
            .iter()
            .map(|t| json!({"id": t.id, "title": t.title, "url": to_display_url(&t.url), "favicon": t.favicon}))
            .collect();
        let commands: Vec<Value> = ACTIONS
            .iter()
            .map(|(id, label, _)| {
                let key = format!("action.{id}");
                let tr = self.i18n.t(&key);
                let lbl = if tr == key { *label } else { tr };
                json!({"id": id, "label": lbl, "keys": self.cfg.keybindings.get(*id).cloned().unwrap_or_default()})
            })
            .collect();
        let payload = json!({
            "mode": mode,
            "i18n": self.i18n.dict_json(),
            "current": if current.starts_with("ferrum://newtab") { String::new() } else { current },
            "tabs": tabs,
            "commands": commands,
            "search_name": self.cfg.search_name,
            "theme": self.theme_vars(),
            "palette_cfg": self.cfg.palette,
            "user_chrome": self.user_chrome,
        });
        self.present_overlay(payload);
    }

    fn close_palette(&mut self, refocus: bool) {
        if !self.palette_open {
            return;
        }
        self.palette_open = false;
        self.palette_closed_at = Some(Instant::now());
        if let Some(p) = &self.palette {
            let _ = p.set_visible(false);
        }
        self.palette_win.set_visible(false);
        if self.sidebar_peek && self.cfg.sidebar_hover_overlay && !self.is_cursor_over_sidebar_or_edge() {
            self.sidebar_peek = false;
            self.peek_last = Some(Instant::now());
        }
        if refocus {
            self.window.set_focus();
            self.focus_active();
        }
    }

    fn palette_query(&self, q: &str) {
        let hist: Vec<Value> = if self.cfg.palette.show_history {
            self.history
                .search(q, 8)
                .into_iter()
                .map(|e| json!({"url": e.url, "title": e.title}))
                .collect()
        } else {
            vec![]
        };
        let bms: Vec<Value> = if self.cfg.palette.show_bookmarks {
            self.bookmarks
                .search(q, 5)
                .into_iter()
                .map(|b| json!({"url": b.url, "title": b.title}))
                .collect()
        } else {
            vec![]
        };
        if let Some(p) = &self.palette {
            let _ = p.evaluate_script(&format!("palette.history({}, {}, {})", js_str(q), Value::Array(hist), Value::Array(bms)));
        }
    }

    // ----- profils, favoris, historique, DevTools intégrés --------------------

    fn spawn_instance(&self, profile_id: &str, private: bool) {
        if let Ok(exe) = std::env::current_exe() {
            let mut cmd = std::process::Command::new(exe);
            if private {
                cmd.arg("--private");
            }
            cmd.args(["--profile", profile_id]);
            let _ = cmd.spawn();
        }
    }

    fn toggle_bookmark_popup(&mut self, tab_id: Option<Id>, x: f64, y: f64) {
        let Some(id) = tab_id else { return };
        let Some(tab) = self.session.tab(id) else { return };
        let url = to_display_url(&tab.url);
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return;
        }
        let title = if tab.title.is_empty() { url.clone() } else { tab.title.clone() };
        let bm_id = match self.bookmarks.find_url(&url) {
            Some(existing) => existing.id,
            None => {
                let new_id = self.bookmarks.add(None, &title, &url);
                self.bookmarks_dirty = true;
                if !self.private {
                    self.bookmarks.save(&self.profile);
                    self.bookmarks_dirty = false;
                }
                self.ui_dirty = true;
                self.broadcast_bookmarks();
                new_id
            }
        };
        let Some(bm) = self.bookmarks.items.iter().find(|b| b.id == bm_id).cloned() else { return };
        let folders: Vec<Value> = self
            .bookmarks
            .items
            .iter()
            .filter(|b| b.is_folder())
            .map(|f| json!({"id": f.id, "parent": f.parent, "title": f.title}))
            .collect();
        let payload = json!({
            "mode": "bookmark",
            "i18n": self.i18n.dict_json(),
            "id": bm.id,
            "title": bm.title,
            "parent": bm.parent,
            "folders": folders,
            "theme": self.theme_vars(),
            "user_chrome": self.user_chrome,
        });
        self.show_overlay(payload, x, y, 280.0, 220.0, None);
    }

    fn send_bookmarks(&self, id: Id, notice: Option<&str>) {
        let Some(v) = self.view_of(id) else { return };
        let mut sources: Vec<Value> = bookmarks::chromium_sources()
            .into_iter()
            .map(|(label, path)| json!({"kind": "chromium", "label": label, "path": path.to_string_lossy()}))
            .collect();
        for p in bookmarks::firefox_sources() {
            sources.push(json!({"kind": "firefox", "label": "Firefox", "path": p.to_string_lossy()}));
        }
        let payload = json!({
            "i18n": self.i18n.dict_json(),
            "items": self.bookmarks.items,
            "sources": sources,
            "show_bar": self.cfg.show_bookmarks_bar,
            "notice": notice,
        });
        let _ = v.evaluate_script(&format!("window.ferrumBookmarks && ferrumBookmarks.load({payload})"));
    }

    fn broadcast_bookmarks(&self) {
        let ids: Vec<Id> = self
            .views
            .iter()
            .filter(|(_, l)| l.snap.url.starts_with(&format!("{INTERNAL}bookmarks")))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.send_bookmarks(id, None);
        }
    }

    fn send_history(&self, id: Id, q: &str, from: Option<u64>, to: Option<u64>) {
        let Some(v) = self.view_of(id) else { return };
        let entries: Vec<&session::HistoryEntry> = self.history.query(q, from, to, 500);
        let payload = json!({ "i18n": self.i18n.dict_json(), "entries": entries });
        let _ = v.evaluate_script(&format!("window.ferrumHistory && ferrumHistory.load({payload})"));
    }

    fn toggle_devtools(&mut self) {
        let target = self.session.active_tab().unwrap_or(HOME_ID);
        if self.devtools_open && self.devtools_target == Some(target) {
            self.close_devtools();
            return;
        }
        self.open_devtools_for(target);
    }

    fn open_devtools_for(&mut self, target: Id) {
        if self.view_of(target).is_none() {
            return;
        }
        if self.debug_port == 0 {
            if let Some(view) = self.view_of(target) {
                view.open_devtools();
            }
            self.toast(self.i18n.t("toast.devtools_external").to_string());
            return;
        }
        self.devtools_target = Some(target);
        let proxy = self.proxy.clone();
        if let Some(view) = self.view_of(target) {
            wv::get_target_id(view, move |tid| {
                let _ = proxy.send_event(UserEvent::DevToolsReady(target, tid));
            });
        }
    }

    fn attach_devtools(&mut self, target: Id, target_id: Option<String>) {
        let Some(tid) = target_id else {
            // Repli : recherche dans /json/list en tâche de fond ou fenêtre native
            if let Some(view) = self.view_of(target) {
                let url = wv::snapshot(view).url;
                let port = self.debug_port;
                let proxy = self.proxy.clone();
                if port != 0 {
                    std::thread::spawn(move || {
                        let found = crate::blocker::download_bytes(&format!("http://127.0.0.1:{port}/json/list"), 1024 * 1024)
                            .ok()
                            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                            .and_then(|v| {
                                v.as_array()?.iter().find(|t| t["url"].as_str() == Some(&url)).and_then(|t| t["id"].as_str().map(String::from))
                            });
                        if found.is_some() {
                            let _ = proxy.send_event(UserEvent::DevToolsReady(target, found));
                        }
                    });
                    return;
                }
                view.open_devtools();
            }
            return;
        };
        let dt_url = format!("devtools://devtools/bundled/inspector.html?ws=127.0.0.1:{}/devtools/page/{tid}", self.debug_port);
        if let Some(dt) = &self.devtools_wv {
            let _ = dt.load_url(&dt_url);
        } else {
            let built = WebViewBuilder::new_with_web_context(&mut self.ctx)
                .with_url(&dt_url)
                .with_bounds(Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(300.0, 200.0).into() })
                .with_environment(self.env.clone())
                .with_background_color(parse_hex_color(&self.cfg.theme.surface))
                .with_clipboard(true)
                .with_hotkeys_zoom(true)
                .with_theme(if self.cfg.theme.mode == "light" { wry::Theme::Light } else { wry::Theme::Dark })
                .build_as_child(&self.window);
            match built {
                Ok(v) => {
                    wv::install_accelerators(&v, self.keymap.clone(), self.proxy.clone());
                    self.devtools_wv = Some(v);
                }
                Err(e) => {
                    eprintln!("devtools webview: {e}");
                    if let Some(view) = self.view_of(target) {
                        view.open_devtools();
                    }
                    return;
                }
            }
        }
        self.devtools_open = true;
        self.devtools_target = Some(target);
        self.relayout();
    }

    fn close_devtools(&mut self) {
        self.devtools_open = false;
        self.devtools_target = None;
        self.devtools_wv = None;
        self.relayout();
        self.focus_active();
    }

    // ----- popup d'extension -----------------------------------------------

    /// Popup d'extension ancrée au-dessus du bouton (bas de la popup = haut du bouton),
    /// puis redimensionnée selon la taille réelle de son contenu une fois chargée.
    fn open_ext_popup(&mut self, id: &str, x: f64, above: f64) {
        self.close_popup();
        let Some(ext) = self.ext_list.iter().find(|e| e.id == id) else { return };
        if ext.meta.popup.is_empty() {
            if !ext.meta.options.is_empty() {
                let url = format!("chrome-extension://{}/{}", ext.id, ext.meta.options.trim_start_matches('/'));
                self.open_tab(&url, None, true);
            } else {
                self.toast(self.i18n.tf("toast.ext_no_popup", &[("name", &ext.name)]));
            }
            return;
        }
        let url = format!("chrome-extension://{}/{}", ext.id, ext.meta.popup.trim_start_matches('/'));
        let (w, h) = self.logical_size();
        let (pw, ph) = (360.0_f64.min(w - 20.0), 420.0_f64.min(h - 20.0));
        self.popup_anchor = (x, above);
        let px = x.clamp(8.0, (w - pw - 8.0).max(8.0));
        let py = (above - ph).clamp(8.0, (h - ph - 8.0).max(8.0));
        let p = self.proxy.clone();
        let built = WebViewBuilder::new_with_web_context(&mut self.ctx)
            .with_url(url)
            .with_on_page_load_handler(move |ev, _| {
                if matches!(ev, wry::PageLoadEvent::Finished) {
                    let _ = p.send_event(UserEvent::PopupLoaded);
                }
            })
            .with_bounds(Rect { position: LogicalPosition::new(px, py).into(), size: LogicalSize::new(pw, ph).into() })
            .with_environment(self.env.clone())
            .with_incognito(self.private)
            .with_browser_extensions_enabled(true)
            .with_devtools(true)
            .build_as_child(&self.window);
        if let Ok(v) = built {
            wv::install_accelerators(&v, self.keymap.clone(), self.proxy.clone());
            install_lost_focus(&v, self.proxy.clone(), "popup");
            wv::raise(&v);
            let _ = v.focus();
            self.popup = Some(v);
            self.popup_opened_at = Instant::now();
        }
    }

    fn measure_popup(&self) {
        let Some(v) = &self.popup else { return };
        let p = self.proxy.clone();
        // Taille « naturelle » du contenu, comme Chrome pour les popups d'action.
        let js = "(()=>{const b=document.body;if(!b)return [0,0];const s=b.style.cssText;b.style.width='max-content';b.style.display='inline-block';\
                  const r=b.getBoundingClientRect();b.style.cssText=s;return [Math.ceil(r.width),Math.ceil(Math.max(r.height,b.scrollHeight))];})()";
        let _ = v.evaluate_script_with_callback(js, move |res| {
            if let Ok(Value::Array(a)) = serde_json::from_str::<Value>(&res) {
                if let (Some(w), Some(h)) = (a.first().and_then(|x| x.as_f64()), a.get(1).and_then(|x| x.as_f64())) {
                    let _ = p.send_event(UserEvent::PopupSize(w, h));
                }
            }
        });
    }

    fn resize_popup(&mut self, cw: f64, ch: f64) {
        let Some(v) = &self.popup else { return };
        if cw < 10.0 || ch < 10.0 {
            return;
        }
        let (w, h) = self.logical_size();
        let pw = cw.clamp(200.0, 800.0).min(w - 16.0);
        let ph = ch.clamp(100.0, 600.0).min(h - 16.0);
        let (x, above) = self.popup_anchor;
        let px = x.clamp(8.0, (w - pw - 8.0).max(8.0));
        let py = (above - ph).clamp(8.0, (h - ph - 8.0).max(8.0));
        let _ = v.set_bounds(Rect { position: LogicalPosition::new(px, py).into(), size: LogicalSize::new(pw, ph).into() });
        let r_px = (self.cfg.theme.radius.max(0.0) * self.window.scale_factor()).round() as i32;
        wv::set_rounded_corners(v, r_px, true);
    }

    fn close_popup(&mut self) {
        if self.popup.take().is_some() {
            if self.sidebar_peek && self.cfg.sidebar_hover_overlay && !self.is_cursor_over_sidebar_or_edge() {
                self.sidebar_peek = false;
                self.peek_last = Some(Instant::now());
            }
            self.focus_active();
        }
    }

    // ----- adblock -----------------------------------------------------------

    fn rebuild_adblock(&mut self, force: bool) {
        if self.adblock_building {
            return;
        }
        self.adblock_building = true;
        self.ui_dirty = true;
        let profile = self.profile.clone();
        let cfg = self.cfg.adblock.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let report = Blocker::build(&profile, &cfg, force);
            let _ = proxy.send_event(UserEvent::AdblockBuilt(report));
        });
    }

    /// Filtrage cosmétique générique : la page envoie ses classes/ids, on renvoie les règles qui s'y appliquent.
    /// (Le CSS spécifique au site, les scriptlets et userContent.css sont injectés dès la création du document.)
    fn apply_cosmetics(&mut self, id: Id) {
        let Some(live) = self.views.get(&id) else { return };
        let url = live.snap.url.clone();
        if !(url.starts_with("http://") || url.starts_with("https://")) || url.starts_with(INTERNAL) {
            return;
        }
        if blocker::host_of(&url) == "chromewebstore.google.com" {
            let _ = live.wv.evaluate_script(CWS_HOOK);
        }
        let cfg = self.adblock.cfg.borrow();
        let generichide = self.adblock.cosmetic.borrow().get(&id).is_none_or(|c| c.1);
        if cfg.enabled && cfg.cosmetic && !generichide && !blocker::is_allowlisted(&cfg, &url) && self.adblock.blocker.borrow().is_some() {
            let _ = live.wv.evaluate_script(COSMETIC_COLLECTOR);
        }
    }

    // ----- extensions ----------------------------------------------------------

    fn refresh_extensions(&self) {
        let p = self.proxy.clone();
        extensions::list(&self.ui.webview(), move |v| {
            let _ = p.send_event(UserEvent::ExtListed(v));
        });
    }

    fn install_extension(&mut self, input: &str) {
        let input = input.trim();
        let path = Path::new(input);
        if path.join("manifest.json").exists() {
            let p = self.proxy.clone();
            let dir = path.to_path_buf();
            let d2 = dir.clone();
            extensions::add(&self.ui.webview(), &dir, move |r| {
                let _ = p.send_event(UserEvent::ExtAdded(r, d2));
            });
            self.toast(self.i18n.t("toast.ext_loading").to_string());
            return;
        }
        match extensions::parse_store_id(input) {
            Some(store_id) => {
                let root = self.profile.join("extensions");
                let proxy = self.proxy.clone();
                let ver = self.chromium.clone();
                self.toast(self.i18n.t("toast.ext_downloading").to_string());
                std::thread::spawn(move || {
                    let r = extensions::download_from_store(&store_id, &root, &ver).map_err(|e| e.to_string());
                    let _ = proxy.send_event(UserEvent::ExtDownloaded(r));
                });
            }
            None => self.toast(self.i18n.t("toast.ext_invalid").to_string()),
        }
    }

    // ----- état envoyé à l'interface ------------------------------------------

    fn effective_ui_bg(&self) -> (String, f64, f64) {
        if self.cfg.link_sidebar_background {
            if !self.cfg.newtab.background.trim().is_empty() {
                return (self.cfg.newtab.background.clone(), self.cfg.newtab.dim, self.cfg.newtab.blur);
            }
        }
        (self.cfg.theme.bg_image.clone(), 0.0, 0.0)
    }

    fn effective_settings_bg(&self) -> (String, f64, f64) {
        if self.cfg.settings_same_background {
            (self.cfg.newtab.background.clone(), self.cfg.newtab.dim, self.cfg.newtab.blur)
        } else {
            (self.cfg.settings_background.clone(), self.cfg.settings_dim, self.cfg.settings_blur)
        }
    }

    fn theme_vars(&self) -> Value {
        let t = &self.cfg.theme;
        let sb = config::adaptive_sidebar_vars(t);
        let mut obj = json!({
            "--accent": t.accent, "--bg": t.bg, "--bg-image": css_background(&t.bg_image),
            "--surface": t.surface, "--surface-hover": t.surface_hover, "--text": t.text,
            "--text-muted": t.text_muted, "--border": t.border, "--font": t.font_family,
            "--font-size": format!("{}px", t.font_size), "--radius": format!("{}px", t.radius),
            "--gap": format!("{}px", t.gap), "--sidebar-w": format!("{}px", t.sidebar_width),
            "--toolbar-h": format!("{}px", t.toolbar_height), "--tab-h": format!("{}px", t.tab_height),
            "--pane-border": format!("{}px", t.pane_border), "color-scheme": t.mode,
        });
        if let Some(m) = obj.as_object_mut() {
            for (k, v) in sb {
                m.insert(k.to_string(), Value::String(v));
            }
            for (k, v) in config::scrollbar_vars(t) {
                m.insert(k.to_string(), Value::String(v));
            }
        }
        obj
    }

    fn ui_state(&self) -> Value {
        let lay = self.layout();
        let counts = self.adblock.counts.borrow();
        let pane_of = |id: Id| self.session.panes.iter().position(|p| *p == id);
        let tabs: Vec<Value> = self
            .session
            .tabs
            .iter()
            .map(|t| {
                let live = self.views.get(&t.id);
                json!({
                    "id": t.id,
                    "title": if t.title.is_empty() { internal_title(&t.url, &self.i18n).map(String::from).unwrap_or_else(|| to_display_url(&t.url)) } else { t.title.clone() },
                    "url": to_display_url(&t.url),
                    "favicon": t.favicon,
                    "folder": t.folder,
                    "pinned": t.pinned,
                    "pane": pane_of(t.id),
                    "loaded": live.is_some(),
                    "loading": live.is_some_and(|l| l.loading),
                    "audible": live.is_some_and(|l| l.snap.audible),
                    "muted": live.is_some_and(|l| l.snap.muted),
                    "blocked": counts.get(&t.id).copied().unwrap_or(0),
                })
            })
            .collect();
        let toolbar_h = self.toolbar_h();
        let panes: Vec<Value> = self
            .session
            .panes
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let live = self.views.get(id);
                let t = self.session.tab(*id);
                let url = t.map(|t| to_display_url(&t.url)).unwrap_or_default();
                json!({
                    "tab": id,
                    "frame": lay.frames.get(i).copied().unwrap_or(lay.area).json(),
                    "focused": i == self.session.focused_pane,
                    "can_back": live.is_some_and(|l| l.snap.can_back),
                    "can_fwd": live.is_some_and(|l| l.snap.can_fwd),
                    "loading": live.is_some_and(|l| l.loading),
                    "url": url,
                    "secure": url.starts_with("https://") || url.starts_with("ferrum://"),
                    "blocked": counts.get(id).copied().unwrap_or(0),
                    "adblock_off": blocker::is_allowlisted(&self.cfg.adblock, &url),
                    "bookmarked": self.bookmarks.find_url(&url).is_some(),
                    "store_id": if url.contains("chromewebstore.google.com/detail/") { extensions::parse_store_id(&url) } else { None },
                })
            })
            .collect();
        let splitters: Vec<Value> = lay
            .splitters
            .iter()
            .map(|s| json!({"kind": s.kind, "index": s.index, "r": s.r.json()}))
            .collect();
        let exts: Vec<Value> = self
            .ext_list
            .iter()
            // Les extensions internes de WebView2 (sans dossier connu) ne sont pas affichées dans la barre.
            .filter(|e| !e.meta.dir.is_empty())
            .map(|e| json!({"id": e.id, "name": e.name, "icon": e.meta.icon, "enabled": e.enabled, "popup": !e.meta.popup.is_empty()}))
            .collect();
        let bm_bar_items: Vec<Value> = if self.cfg.show_bookmarks_bar {
            self.bookmarks
                .items
                .iter()
                .filter(|b| b.parent.is_none())
                .map(|b| json!({"id": b.id, "title": b.title, "url": b.url, "folder": b.is_folder()}))
                .collect()
        } else {
            vec![]
        };
        let dt_info = if self.devtools_open {
            let title = self
                .devtools_target
                .and_then(|id| if id == HOME_ID { Some(self.i18n.t("page.home").to_string()) } else { self.session.tab(id).map(|t| t.title.clone()) })
                .unwrap_or_default();
            lay.devtools.map(|r| json!({"rect": r.json(), "dock": self.cfg.devtools_dock, "title": title}))
        } else {
            None
        };
        let pinfo = self.profiles.current(&self.profile_id);
        let toast = self.toast.as_ref().filter(|(_, t)| t.elapsed() < Duration::from_secs(3)).map(|(m, _)| m.clone());
        json!({
            "i18n": self.i18n.dict_json(),
            "theme": self.theme_vars(),
            "user_chrome": self.user_chrome,
            "private": self.private,
            "profile": {
                "id": pinfo.id,
                "name": pinfo.name,
                "color": pinfo.color,
                "icon": pinfo.icon,
            },
            "bm_bar": lay.bm_bar.map(|r| r.json()),
            "update_bar": lay.update_bar.map(|r| r.json()),
            "update": self.update,
            "bookmarks_bar": bm_bar_items,
            "devtools": dt_info,
            "sidebar": {
                "visible": self.sidebar_visible(),
                "mode": self.sidebar_mode(),
                "setting": self.cfg.sidebar_mode,
                "peek": self.sidebar_peek,
                "hover_overlay": self.cfg.sidebar_hover_overlay,
                "position": self.cfg.theme.sidebar_position,
                "rect": lay.sidebar.json(),
                "style": self.cfg.theme.sidebar_style,
                "tab_style": self.cfg.theme.tab_style,
            },
            "ui_bg": {
                "value": self.effective_ui_bg().0,
                "dim": self.effective_ui_bg().1,
                "blur": self.effective_ui_bg().2,
                "linked": self.cfg.link_sidebar_background,
            },
            "home": self.session.panes.is_empty() && self.fullscreen_tab.is_none(),
            "home_frame": lay.frames.first().copied().unwrap_or(lay.area).json(),
            "window": {
                "w": self.logical_size().0,
                "h": self.logical_size().1,
                "maximized": self.maximized(),
                "strip": lay.strip.map(|r| r.json()),
                "area": lay.area.json(),
                "title": self.session.active_tab().and_then(|a| self.session.tab(a)).map(|t| t.title.clone()).unwrap_or_default(),
            },
            "compact": self.cfg.compact,
            "zero_gap": self.cfg.theme.gap <= 0.001,
            "toolbar_h": toolbar_h,
            "layout": self.cfg.split_layout,
            "tabs": tabs,
            "folders": self.session.folders,
            "panes": panes,
            "focused_pane": self.session.focused_pane,
            "splitters": splitters,
            "extensions": exts,
            "adblock": {
                "enabled": self.cfg.adblock.enabled,
                "ready": self.adblock.blocker.borrow().is_some(),
                "building": self.adblock_building,
                "total": *self.adblock.total.borrow(),
            },
            "fullscreen": self.fullscreen_tab.is_some(),
            "toast": toast,
            "keys": {
                "palette": self.cfg.keybindings.get("palette").and_then(|v| v.first()).cloned().unwrap_or_default(),
                "new_tab": self.cfg.keybindings.get("new_tab").and_then(|v| v.first()).cloned().unwrap_or_default(),
                "split_new": self.cfg.keybindings.get("split_new").and_then(|v| v.first()).cloned().unwrap_or_default(),
            },
        })
    }

    /// Pousse l'état vers l'interface. Les compteurs du bloqueur sont limités à ~4 rafraîchissements/s.
    /// Renvoie l'instant auquel il faudra réessayer si un rafraîchissement est en attente.
    fn flush(&mut self) -> Option<Instant> {
        let mut wake: Option<Instant> = None;
        if self.win_drag.is_some() && self.step_win_drag() {
            wake = Some(Instant::now() + Duration::from_millis(8));
        }
        if let Some(last) = self.peek_last {
            let now = Instant::now();
            let dt = now.duration_since(last).as_secs_f64();
            self.peek_last = Some(now);
            let target = if self.sidebar_peek { 1.0 } else { 0.0 };
            let dur = if self.sidebar_peek { 0.21 } else { 0.18 };
            if !wv::animations_enabled() {
                self.peek_progress = target;
            } else if target > self.peek_progress {
                self.peek_progress = (self.peek_progress + dt / dur).min(target);
            } else {
                self.peek_progress = (self.peek_progress - dt / dur).max(target);
            }
            if self.cfg.sidebar_hover_overlay && self.cfg.theme.sidebar_position != "top" {
                self.position_sidebar_overlay();
            } else {
                self.relayout();
            }
            if (self.peek_progress - target).abs() <= 0.001 {
                self.peek_progress = target;
                self.peek_last = None;
                if self.cfg.sidebar_hover_overlay && self.cfg.theme.sidebar_position != "top" {
                    self.position_sidebar_overlay();
                } else {
                    self.relayout();
                }
            } else {
                let nxt = now + Duration::from_millis(8);
                wake = Some(wake.map_or(nxt, |w| w.min(nxt)));
            }
        }
        if let Some(at) = self.refocus_at {
            if Instant::now() >= at {
                self.refocus_at = None;
                match (&self.palette, self.palette_open) {
                    (Some(p), true) => {
                        let _ = p.focus();
                    }
                    _ => self.focus_active(),
                }
            } else {
                wake = Some(wake.map_or(at, |w| w.min(at)));
            }
        }
        if self.blocked_dirty && !self.ui_dirty {
            let due = self.last_push + Duration::from_millis(250);
            if Instant::now() < due {
                return Some(wake.map_or(due, |w| w.min(due)));
            }
            self.ui_dirty = true;
        }
        if self.ui_dirty && self.ui_ready {
            self.ui_dirty = false;
            self.blocked_dirty = false;
            self.last_push = Instant::now();
            let state = self.ui_state();
            let js = format!("ferrum.render({state})");
            let _ = self.ui.evaluate_script(&js);
            if self.sidebar_overlay_ready
                && (self.sidebar_peek || self.peek_progress > 0.0 || self.cfg.sidebar_mode == "hidden")
            {
                if let Some(ov) = &self.sidebar_overlay {
                    let _ = ov.evaluate_script(&js);
                }
            }
        }
        wake
    }

    fn save_all(&mut self) {
        if self.private {
            return;
        }
        // Mémorise l'URL courante des onglets chargés
        for (id, live) in &self.views {
            if !live.snap.url.is_empty() {
                if let Some(t) = self.session.tab_mut(*id) {
                    t.url = to_display_url(&live.snap.url);
                }
            }
        }
        self.session.save(&self.profile);
        self.cfg.save(&self.profile);
        self.history.save(&self.profile);
        self.bookmarks.save(&self.profile);
        self.ext.save(&self.profile);
        self.session_dirty = false;
        self.config_dirty = false;
        self.history_dirty = false;
        self.bookmarks_dirty = false;
    }

    fn apply_color_scheme(&self) {
        wv::set_color_scheme(&self.ui, self.cfg.theme.mode != "light");
    }

    /// Envoie l'état complet à une page de paramètres.
    fn send_settings(&self, id: Id) {
        let Some(live) = self.views.get(&id) else { return };
        let actions: Vec<Value> = ACTIONS
            .iter()
            .map(|(id, label, _)| {
                let key = format!("action.{id}");
                let tr = self.i18n.t(&key);
                json!({"id": id, "label": if tr == key { *label } else { tr }})
            })
            .collect();
        let exts: Vec<Value> = self.ext_list.iter().map(|e| json!({"id": e.id, "name": e.name, "enabled": e.enabled, "meta": e.meta})).collect();
        let payload = json!({
            "i18n": self.i18n.dict_json(),
            "languages": i18n::available_languages(&self.profile),
            "config": self.cfg,
            "presets": config::theme_presets(),
            "actions": actions,
            "extensions": exts,
            "profiles": self.profiles.profiles,
            "profile_id": self.profile_id,
            "gpu_restart_needed": self.cfg.gpu_preference != self.startup_gpu,
            "adblock_report": self.adblock_report,
            "adblock_building": self.adblock_building,
            "adblock_total": *self.adblock.total.borrow(),
            "profile_dir": self.profile.to_string_lossy(),
            "user_chrome": self.user_chrome,
            "user_content": self.user_content,
            "system_fonts": self.system_fonts,
            "chromium": self.chromium,
            "theme": self.theme_vars(),
            "version": env!("CARGO_PKG_VERSION"),
            "update": self.update,
        });
        let _ = live.wv.evaluate_script(&format!("window.ferrumSettings && ferrumSettings.load({payload})"));
    }

    fn broadcast_settings(&self) {
        let ids: Vec<Id> = self
            .views
            .iter()
            .filter(|(_, l)| l.snap.url.starts_with(&format!("{INTERNAL}settings")) || l.snap.url.starts_with(&format!("{INTERNAL}extensions")))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.send_settings(id);
        }
    }

    /// Données envoyées aux pages internes (thème, accueil, fonds).
    fn hello_data_for(&self, rect: Option<R>) -> Value {
        let lay = self.layout();
        let (s_bg, s_dim, s_blur) = self.effective_settings_bg();
        let pinfo = self.profiles.current(&self.profile_id);
        json!({
            "i18n": self.i18n.dict_json(),
            "theme": self.theme_vars(),
            "private": self.private,
            "profile_name": pinfo.name,
            "profile_color": pinfo.color,
            "tabs_count": self.session.tabs.len(),
            "version": env!("CARGO_PKG_VERSION"),
            "speed_dial": self.cfg.speed_dial,
            "newtab": self.cfg.newtab,
            "settings_background": self.cfg.settings_background,
            "settings_dim": self.cfg.settings_dim,
            "settings_blur": self.cfg.settings_blur,
            "settings_same_background": self.cfg.settings_same_background,
            "link_sidebar_background": self.cfg.link_sidebar_background,
            "effective_settings_bg": { "background": s_bg, "dim": s_dim, "blur": s_blur },
            "bg_geom": self.bg_geom_for(&lay, rect),
            "search_name": self.cfg.search_name,
            "blocked_total": *self.adblock.total.borrow(),
        })
    }

    fn broadcast_theme(&self) {
        let lay = self.layout();
        if let Some(h) = &self.home {
            let c = self.content_rect(lay.frames.first().copied().unwrap_or(lay.area));
            let data = self.hello_data_for(Some(c));
            let _ = h.evaluate_script(&format!("window.ferrumHello && ferrumHello({data})"));
        }
        for (i, id) in self.session.panes.iter().enumerate() {
            if let Some(live) = self.views.get(id) {
                if live.snap.url.starts_with(INTERNAL) {
                    let frame = lay.frames.get(i).copied().unwrap_or(lay.area);
                    let c = self.content_rect(frame);
                    let data = self.hello_data_for(Some(c));
                    let _ = live.wv.evaluate_script(&format!("window.ferrumHello && ferrumHello({data})"));
                }
            }
        }
    }

    fn apply_config(&mut self, new: Config) {
        let old = std::mem::replace(&mut self.cfg, new);
        if old.sidebar_hover_overlay != self.cfg.sidebar_hover_overlay
            || old.theme.sidebar_position != self.cfg.theme.sidebar_position
            || old.sidebar_mode != self.cfg.sidebar_mode
        {
            self.sidebar_peek = false;
            self.peek_progress = 0.0;
            self.peek_last = None;
            if self.cfg.sidebar_mode == "hidden" && self.cfg.sidebar_hover_overlay && self.cfg.theme.sidebar_position != "top" {
                self.ensure_sidebar_overlay();
            } else {
                self.sidebar_overlay = None;
                self.sidebar_overlay_ready = false;
                self.overlay_suspended = false;
                self.overlay_hidden_at = None;
            }
        }
        *self.keymap.borrow_mut() = Keymap::from_config(&self.cfg.keybindings);
        *self.adblock.cfg.borrow_mut() = self.cfg.adblock.clone();
        *self.adblock.scrollbar_css.borrow_mut() = if self.cfg.theme.scrollbar_web {
            config::scrollbar_css(&self.cfg.theme)
        } else {
            String::new()
        };
        if old.adblock.lists != self.cfg.adblock.lists || old.adblock.custom_rules != self.cfg.adblock.custom_rules {
            self.rebuild_adblock(false);
        }
        if old.theme.mode != self.cfg.theme.mode {
            self.apply_color_scheme();
        }
        if old.language != self.cfg.language {
            self.i18n = I18n::load(&self.cfg.language, &self.profile);
            self.broadcast_bookmarks();
            let hids: Vec<Id> = self
                .views
                .iter()
                .filter(|(_, l)| l.snap.url.starts_with(&format!("{INTERNAL}history")))
                .map(|(id, _)| *id)
                .collect();
            for hid in hids {
                self.send_history(hid, "", None, None);
            }
        }
        if old.browser_args_changed(&self.cfg) {
            self.toast(self.i18n.t("toast.restart_engine").to_string());
        }
        self.config_dirty = true;
        self.cfg.save(&self.profile);
        self.relayout();
        self.broadcast_theme();
        self.broadcast_settings();
    }

    // ----- gestion des évènements ------------------------------------------------

    fn handle(&mut self, ev: UserEvent) {
        if std::env::var_os("FERRUM_LOG").is_some() {
            let line = match &ev {
                UserEvent::UiIpc(m) => format!("ui {m}"),
                UserEvent::PaletteIpc(m) => format!("palette {m}"),
                UserEvent::PageIpc(id, u, m) => format!("page {id} {u} {}", m.chars().take(120).collect::<String>()),
                UserEvent::Action(a) => format!("action {a}"),
                UserEvent::Focused(id) => format!("focused {id}"),
                UserEvent::PopupFocusLost(w) => format!("lostfocus {w}"),
                UserEvent::NewTab(u, _) => format!("newtab {u}"),
                UserEvent::Blocked(id) => format!("blocked {id}"),
                UserEvent::AdblockBuilt(r) => format!("adblock built: {}", r.replace('\n', " | ")),
                _ => String::new(),
            };
            if !line.is_empty() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.profile.join("ferrum.log")) {
                    let _ = writeln!(f, "{line}");
                }
            }
        }
        match ev {
            UserEvent::UiIpc(msg) => {
                if let Ok(v) = serde_json::from_str::<Value>(&msg) {
                    self.handle_ui(&v);
                }
            }
            UserEvent::PaletteIpc(msg) => {
                if let Ok(v) = serde_json::from_str::<Value>(&msg) {
                    self.handle_palette(&v);
                }
            }
            UserEvent::PageIpc(id, uri, msg) => {
                if let Ok(v) = serde_json::from_str::<Value>(&msg) {
                    self.handle_page(id, &uri, &v);
                }
            }
            UserEvent::Action(a) => {
                if a != "palette" && a != "new_tab" && a != "command_palette" && a != "split_new" {
                    self.close_palette(false);
                }
                self.close_popup();
                self.run_action(&a);
            }
            UserEvent::TabState(id) => self.update_tab_state(id),
            UserEvent::Loading(id, loading) => {
                if let Some(l) = self.views.get_mut(&id) {
                    l.loading = loading;
                }
                self.update_tab_state(id);
                if !loading && !self.private {
                    let snap = self.views.get(&id).map(|l| l.snap.clone());
                    if let Some(s) = snap {
                        self.history.visit(&s.url, &s.title);
                        self.history_dirty = true;
                    }
                }
            }
            UserEvent::DomReady(id) => {
                self.update_tab_state(id);
                self.apply_cosmetics(id);
            }
            UserEvent::Blocked(_) => self.blocked_dirty = true,
            UserEvent::Fullscreen(id, fs) => {
                self.fullscreen_tab = if fs { Some(id) } else { None };
                self.window.set_fullscreen(if fs || self.window_fullscreen { Some(Fullscreen::Borderless(None)) } else { None });
                self.relayout();
            }
            UserEvent::Crashed(id) => {
                self.views.remove(&id);
                self.toast(self.i18n.t("toast.tab_crashed").to_string());
                self.relayout();
            }
            UserEvent::NewTab(url, from) => {
                if url.starts_with("chrome-extension://")
                    && self.suppress_ext_welcome_until.is_some_and(|t| Instant::now() < t)
                {
                    return;
                }
                let folder = from.and_then(|f| self.session.tab(f)).filter(|t| !t.pinned).and_then(|t| t.folder);
                let after = from.or(self.session.active_tab());
                let id = self.session.add_tab(&url, folder, after);
                // Ouverture en arrière-plan (comme Ctrl+clic) : la page se charge immédiatement.
                self.ensure_view(id);
                self.ui_dirty = true;
                self.session_dirty = true;
            }
            UserEvent::AdblockBuilt(report) => {
                self.adblock_building = false;
                self.adblock_report = report;
                let (b, _) = Blocker::load_cached(&self.profile, &self.cfg.adblock);
                if b.is_some() {
                    *self.adblock.blocker.borrow_mut() = b;
                }
                wv::trim_working_set();
                self.ui_dirty = true;
                self.broadcast_settings();
            }
            UserEvent::ExtDownloaded(r) => match r {
                Ok(dir) => {
                    let p = self.proxy.clone();
                    let d2 = dir.clone();
                    extensions::add(&self.ui.webview(), &dir, move |r| {
                        let _ = p.send_event(UserEvent::ExtAdded(r, d2));
                    });
                }
                Err(e) => {
                    self.toast(self.i18n.tf("toast.fail", &[("err", &e)]));
                    self.broadcast_settings();
                }
            },
            UserEvent::ExtPreinstallReady(store_id, r) => match r {
                Ok(dir) => {
                    let p = self.proxy.clone();
                    let d2 = dir.clone();
                    extensions::add(&self.ui.webview(), &dir, move |res| {
                        let _ = p.send_event(UserEvent::ExtAdded(res, d2));
                    });
                }
                Err(e) => {
                    eprintln!("preinstall {store_id}: {e}");
                }
            },
            UserEvent::ExtAdded(r, dir) => {
                match r {
                    Ok((id, name)) => {
                        let mut meta = extensions::read_manifest(&dir);
                        if meta.name.is_empty() {
                            meta.name = name.clone();
                        }
                        meta.store_id = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        if extensions::DEFAULT_EXTENSIONS.iter().any(|(sid, _)| *sid == meta.store_id)
                            && !self.ext.preinstalled_done.contains(&meta.store_id)
                        {
                            self.ext.preinstalled_done.push(meta.store_id.clone());
                        }
                        self.ext.items.insert(id, meta);
                        self.ext.save(&self.profile);
                        self.toast(self.i18n.tf("toast.ext_installed", &[("name", &name)]));
                    }
                    Err(e) => self.toast(e),
                }
                self.refresh_extensions();
            }
            UserEvent::ExtListed(list) => {
                self.ext_list = list
                    .into_iter()
                    .map(|(id, name, enabled)| {
                        let meta = self.ext.items.get(&id).cloned().unwrap_or_default();
                        ExtInfo { name: if meta.name.is_empty() { name } else { meta.name.clone() }, id, enabled, meta }
                    })
                    .collect();
                // Extensions de l'utilisateur d'abord, composants internes de WebView2 ensuite.
                self.ext_list.sort_by_key(|e| (e.meta.dir.is_empty(), e.name.to_lowercase()));
                // Met à jour la liste des extensions actives capables de bloquer des requêtes (attribution CDP).
                let blockers: Vec<(String, String)> = self
                    .ext_list
                    .iter()
                    .filter(|e| e.enabled && !e.meta.dir.is_empty())
                    .filter(|e| {
                        let n = e.name.to_ascii_lowercase();
                        ["ublock", "privacy badger", "adblock", "adguard", "ghostery", "disconnect"]
                            .iter()
                            .any(|kw| n.contains(kw))
                    })
                    .map(|e| (e.id.clone(), e.name.clone()))
                    .collect();
                *self.adblock.ext_blockers.borrow_mut() = blockers;
                self.ui_dirty = true;
                self.broadcast_settings();
                if !self.private && !self.preinstall_started {
                    self.preinstall_started = true;
                    self.start_preinstall_defaults(false);
                }
            }
            UserEvent::ExtChanged => self.refresh_extensions(),
            UserEvent::PopupFocusLost(which) => match which {
                // Ignore les pertes de focus parasites pendant le chargement / l'ouverture.
                "palette" if self.palette_loaded && self.palette_opened_at.elapsed() > Duration::from_millis(400) => self.close_palette(false),
                "palette" => {}
                _ if self.popup_opened_at.elapsed() > Duration::from_millis(600) => self.popup = None,
                _ => {}
            },
            UserEvent::UiFocused => self.refocus_at = None,
            UserEvent::Focused(id) => {
                self.refocus_at = None;
                if let Some(i) = self.session.panes.iter().position(|p| *p == id) {
                    if i != self.session.focused_pane {
                        self.session.focused_pane = i;
                        self.update_title();
                        self.ui_dirty = true;
                    }
                }
                if self.palette_open && self.palette_opened_at.elapsed() > Duration::from_millis(400) {
                    self.close_palette(false);
                }
                if self.popup_opened_at.elapsed() > Duration::from_millis(600) {
                    self.popup = None;
                }
            }
            UserEvent::PopupLoaded => self.measure_popup(),
            UserEvent::OpenUrl(url) => {
                if url.starts_with("chrome-extension://")
                    && self.suppress_ext_welcome_until.is_some_and(|t| Instant::now() < t)
                {
                    return;
                }
                self.open_tab(&url, None, true);
            }
            UserEvent::InstallCrx(url) => match extensions::parse_store_id(&url) {
                Some(sid) => self.install_extension(&sid),
                None => self.toast(self.i18n.t("toast.crx_invalid").to_string()),
            },
            UserEvent::PopupSize(w, h) => self.resize_popup(w, h),
            UserEvent::DevToolsReady(tab_id, tid) => self.attach_devtools(tab_id, tid),
            UserEvent::UpdateChecked(manual, res) => {
                match res {
                    Ok(Some(info)) => {
                        let hide = !manual && self.cfg.dismissed_update_version == info.version;
                        self.update.state = "available".into();
                        self.update.release = Some(info.clone());
                        self.update.error.clear();
                        self.update.banner_hidden = hide;
                        if !hide {
                            self.relayout();
                        }
                        if manual {
                            self.toast(self.i18n.tf("toast.update_available", &[("version", &info.version)]));
                        }
                    }
                    Ok(None) => {
                        self.update.state = "up_to_date".into();
                        self.update.release = None;
                        self.update.error.clear();
                        self.update.banner_hidden = true;
                        self.relayout();
                        if manual {
                            self.toast(self.i18n.t("toast.update_up_to_date").to_string());
                        }
                    }
                    Err(e) => {
                        if manual {
                            self.update.state = "error".into();
                            self.update.error = e.clone();
                            self.toast(self.i18n.tf("toast.update_error", &[("err", &e)]));
                        } else if self.update.state != "available" {
                            self.update.state = "idle".into();
                        }
                    }
                }
                self.ui_dirty = true;
                self.broadcast_settings();
            }
            UserEvent::UpdateDownloaded(res) => match res {
                Ok(path) => match updater::launch_installer(&path) {
                    Ok(()) => {
                        self.save_all();
                        self.quit = true;
                    }
                    Err(e) => {
                        self.update.state = "available".into();
                        self.update.error = e.clone();
                        self.toast(self.i18n.tf("toast.update_download_err", &[("err", &e)]));
                        self.ui_dirty = true;
                        self.broadcast_settings();
                    }
                },
                Err(e) => {
                    self.update.state = "available".into();
                    self.update.error = e.clone();
                    self.toast(self.i18n.tf("toast.update_download_err", &[("err", &e)]));
                    self.ui_dirty = true;
                    self.broadcast_settings();
                }
            },
            UserEvent::BgPicked(target, file) => {
                let url = format!("ferrum://localhost/bg/{file}");
                let mut c = self.cfg.clone();
                match target.as_str() {
                    "settings" => c.settings_background = url,
                    "ui" => c.theme.bg_image = url,
                    _ => c.newtab.background = url,
                }
                self.apply_config(c);
            }
            UserEvent::MediaProbe(req_id, tab_id, res) => {
                match serde_json::from_str::<Value>(&res) {
                    Ok(Value::Object(mut obj)) => {
                        if let Some(live) = self.views.get(&tab_id) {
                            let tab = self.session.tab(tab_id);
                            let url = if !live.snap.url.is_empty() {
                                live.snap.url.clone()
                            } else {
                                tab.map(|t| t.url.clone()).unwrap_or_default()
                            };
                            let tab_title = tab.map(|t| t.title.clone()).unwrap_or_else(|| live.snap.title.clone());
                            let favicon = tab.map(|t| t.favicon.clone()).unwrap_or_else(|| live.snap.favicon.clone());
                            obj.insert("tab_id".into(), json!(tab_id));
                            obj.insert("tab_title".into(), json!(tab_title));
                            obj.insert("url".into(), json!(to_display_url(&url)));
                            obj.insert("domain".into(), json!(blocker::host_of(&url)));
                            obj.insert("favicon".into(), json!(favicon));
                            obj.insert("audible".into(), json!(live.snap.audible));
                            obj.insert("muted".into(), json!(live.snap.muted));
                            self.media_cache.insert(tab_id, Value::Object(obj));
                        } else {
                            self.media_cache.remove(&tab_id);
                        }
                    }
                    _ => {
                        self.media_cache.remove(&tab_id);
                    }
                }
                self.send_media_state(req_id);
            }
            UserEvent::Tick => self.tick(),
        }
    }

    fn update_tab_state(&mut self, id: Id) {
        let Some(live) = self.views.get_mut(&id) else { return };
        let snap = wv::snapshot(&live.wv);
        live.snap = snap.clone();
        if let Some(t) = self.session.tab_mut(id) {
            if !snap.url.is_empty() && snap.url != "about:blank" {
                t.url = to_display_url(&snap.url);
            }
            let title = internal_title(&snap.url, &self.i18n).map(String::from).unwrap_or(snap.title.clone());
            if !title.is_empty() {
                t.title = title;
            }
            if !snap.favicon.is_empty() {
                t.favicon = snap.favicon.clone();
            } else if snap.url.starts_with(INTERNAL) {
                t.favicon = String::new();
            }
            if !snap.title.is_empty() && !self.private {
                self.history.set_title(&snap.url, &snap.title);
            }
        }
        if self.session.active_tab() == Some(id) {
            self.update_title();
        }
        self.ui_dirty = true;
        self.session_dirty = true;
    }

    fn tick(&mut self) {
        // Onglets cachés, chargés et silencieux depuis 5 s : mémoire réduite + rendu suspendu.
        if self.cfg.low_memory_hidden_tabs {
            for live in self.views.values_mut() {
                if !live.visible && !live.suspended && !live.loading && !live.snap.audible && live.last_visible.elapsed() > Duration::from_secs(5) {
                    wv::set_low_memory(&live.wv, true);
                    live.suspended = true;
                }
            }
            if !self.palette_open {
                if let Some(closed_at) = self.palette_closed_at {
                    let elapsed = closed_at.elapsed();
                    if elapsed > Duration::from_secs(60) {
                        self.palette = None;
                        self.palette_loaded = false;
                        self.palette_suspended = false;
                        self.palette_closed_at = None;
                    } else if !self.palette_suspended && elapsed > Duration::from_secs(10) {
                        if let Some(p) = &self.palette {
                            wv::set_low_memory(p, true);
                            self.palette_suspended = true;
                        }
                    }
                }
            }
            if !self.session.panes.is_empty() {
                if let Some(hidden_at) = self.home_hidden_at {
                    let elapsed = hidden_at.elapsed();
                    if elapsed > Duration::from_secs(45) {
                        self.home = None;
                        self.home_suspended = false;
                        self.home_hidden_at = None;
                    } else if !self.home_suspended && elapsed > Duration::from_secs(5) {
                        if let Some(h) = &self.home {
                            wv::set_low_memory(h, true);
                            self.home_suspended = true;
                        }
                    }
                }
            }
            if !self.sidebar_peek && self.peek_progress <= 0.001 {
                if let Some(hidden_at) = self.overlay_hidden_at {
                    let elapsed = hidden_at.elapsed();
                    if elapsed > Duration::from_secs(60) {
                        self.sidebar_overlay = None;
                        self.sidebar_overlay_ready = false;
                        self.overlay_suspended = false;
                        self.overlay_hidden_at = None;
                    } else if !self.overlay_suspended && elapsed > Duration::from_secs(10) {
                        if let Some(ov) = &self.sidebar_overlay {
                            wv::set_low_memory(ov, true);
                            self.overlay_suspended = true;
                        }
                    }
                }
            }
        }
        self.tick_count = self.tick_count.wrapping_add(1);
        if self.tick_count % 6 == 0 {
            wv::trim_working_set();
        }
        let mins = self.cfg.sleep_after_minutes;
        if mins > 0 {
            let limit = Duration::from_secs(mins * 60);
            let sleepy: Vec<Id> = self
                .views
                .iter()
                .filter(|(id, l)| !l.visible && !l.snap.audible && l.last_visible.elapsed() > limit && !self.session.panes.contains(id))
                .map(|(id, _)| *id)
                .collect();
            for id in sleepy {
                self.sleep_tab(id);
            }
        }
        if self.toast.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(3)) {
            self.toast = None;
            self.ui_dirty = true;
        }
        if !self.private && self.session_dirty {
            self.session.save(&self.profile);
            self.session_dirty = false;
        }
        if !self.private && self.config_dirty {
            self.cfg.save(&self.profile);
            self.config_dirty = false;
        }
        if !self.private && self.history_dirty {
            self.history.save(&self.profile);
            self.history_dirty = false;
        }
        if !self.private && self.bookmarks_dirty {
            self.bookmarks.save(&self.profile);
            self.bookmarks_dirty = false;
        }
    }

    fn id_of(v: &Value, key: &str) -> Option<Id> {
        v.get(key).and_then(|x| x.as_u64())
    }

    fn handle_ui(&mut self, v: &Value) {
        let cmd = v["cmd"].as_str().unwrap_or("");
        let id = Self::id_of(v, "id");
        // Tout clic dans l'interface ferme les popups flottantes.
        if !matches!(cmd, "ready" | "sidebar_peek" | "drag_window" | "resize" | "adblock_allow_item" | "adblock_revoke_item") {
            self.close_palette(false);
            if cmd != "ext_popup" {
                self.close_popup();
            }
        }
        match cmd {
            "ready" => {
                if v["overlay"].as_bool() == Some(true) {
                    self.sidebar_overlay_ready = true;
                    if let Some(ov) = &self.sidebar_overlay {
                        let state = self.ui_state();
                        let _ = ov.evaluate_script(&format!("ferrum.render({state})"));
                    }
                    return;
                }
                self.ui_ready = true;
                self.ui_dirty = true;
            }
            "action" => {
                if let Some(a) = v["name"].as_str() {
                    self.run_action(a);
                }
            }
            "select_tab" => {
                if let Some(id) = id {
                    self.select_tab(id)
                }
            }
            "split_tab" => {
                if let Some(id) = id {
                    self.split_tab(id)
                }
            }
            "close_tab" => {
                if let Some(id) = id {
                    self.close_tab(id)
                }
            }
            "new_tab" => self.open_palette("new"),
            "pin" => {
                if let Some(t) = id.and_then(|i| self.session.tab_mut(i)) {
                    t.pinned = !t.pinned;
                    if t.pinned {
                        t.folder = None;
                    }
                }
            }
            "mute" => {
                if let Some(l) = id.and_then(|i| self.views.get_mut(&i)) {
                    let m = !l.snap.muted;
                    wv::set_muted(&l.wv, m);
                    l.snap.muted = m;
                }
            }
            "sleep" => {
                if let Some(id) = id {
                    self.sleep_tab(id)
                }
            }
            "duplicate" => {
                if let Some(t) = id.and_then(|i| self.session.tab(i)).cloned() {
                    self.open_tab(&t.url, t.folder, true);
                }
            }
            "move_tab" => {
                if let Some(id) = id {
                    let before = Self::id_of(v, "before");
                    let folder = Self::id_of(v, "folder");
                    let pinned = v["pinned"].as_bool().unwrap_or(false);
                    self.session.move_tab(id, before, folder, pinned);
                }
            }
            "new_folder" => {
                let parent = Self::id_of(v, "parent");
                let name = v["name"].as_str().unwrap_or("Nouveau dossier").to_string();
                let fid = self.session.add_folder(&name, parent);
                if let Some(tab) = Self::id_of(v, "with_tab") {
                    if let Some(t) = self.session.tab_mut(tab) {
                        t.folder = Some(fid);
                        t.pinned = false;
                    }
                }
                let _ = self.ui.evaluate_script(&format!("ferrum.renameFolder({fid})"));
            }
            "rename_folder" => {
                if let (Some(f), Some(name)) = (id.and_then(|i| self.session.folder_mut(i)), v["name"].as_str()) {
                    f.name = name.trim().to_string();
                }
            }
            "folder_color" => {
                if let (Some(f), Some(c)) = (id.and_then(|i| self.session.folder_mut(i)), v["color"].as_str()) {
                    f.color = c.to_string();
                }
            }
            "folder_icon" => {
                if let (Some(f), Some(c)) = (id.and_then(|i| self.session.folder_mut(i)), v["icon"].as_str()) {
                    f.icon = c.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect();
                }
            }
            "toggle_folder" => {
                if let Some(f) = id.and_then(|i| self.session.folder_mut(i)) {
                    f.collapsed = !f.collapsed;
                }
            }
            "delete_folder" => {
                if let Some(id) = id {
                    let close = v["close_tabs"].as_bool().unwrap_or(false);
                    let closed = self.session.remove_folder(id, close);
                    for t in closed {
                        self.close_tab(t);
                    }
                }
            }
            "move_folder" => {
                if let Some(id) = id {
                    self.session.move_folder(id, Self::id_of(v, "before"), Self::id_of(v, "parent"));
                }
            }
            "folder_split" => {
                // Ouvre jusqu'à 4 onglets du dossier côte à côte
                if let Some(fid) = id {
                    let ids: Vec<Id> = self.session.tabs.iter().filter(|t| t.folder == Some(fid)).map(|t| t.id).take(MAX_PANES).collect();
                    if !ids.is_empty() {
                        self.session.panes = ids;
                        self.session.focused_pane = 0;
                        self.session.weights.clear();
                        self.session.fix_weights();
                        self.relayout();
                    }
                }
            }
            "folder_new_tab" => {
                if let Some(fid) = id {
                    if let Some(f) = self.session.folder_mut(fid) {
                        f.collapsed = false;
                    }
                    self.open_palette("new");
                    self.palette_folder = Some(fid);
                }
            }
            "focus_pane" => {
                if let Some(i) = v["index"].as_u64() {
                    if (i as usize) < self.session.panes.len() {
                        self.session.focused_pane = i as usize;
                        self.update_title();
                        if v["focus"].as_bool().unwrap_or(true) {
                            self.focus_active();
                        }
                    }
                }
            }
            "show_in_pane" => {
                if let (Some(id), Some(i)) = (id, v["index"].as_u64()) {
                    let i = i as usize;
                    if i < self.session.panes.len() && self.session.tab(id).is_some() {
                        if let Some(j) = self.session.panes.iter().position(|p| *p == id) {
                            self.session.panes.swap(i, j);
                        } else {
                            self.session.panes[i] = id;
                        }
                        self.session.focused_pane = i;
                        self.relayout();
                        self.focus_active();
                    }
                }
            }
            "close_pane" => {
                if let Some(i) = v["index"].as_u64() {
                    self.session.close_pane(i as usize);
                    self.relayout();
                }
            }
            "swap_panes" => {
                if let (Some(a), Some(b)) = (v["a"].as_u64(), v["b"].as_u64()) {
                    let (a, b) = (a as usize, b as usize);
                    if a < self.session.panes.len() && b < self.session.panes.len() {
                        self.session.panes.swap(a, b);
                        self.session.focused_pane = b;
                        self.relayout();
                    }
                }
            }
            "nav" => {
                let i = v["index"].as_u64().unwrap_or(self.session.focused_pane as u64) as usize;
                if let Some(tid) = self.session.panes.get(i).copied() {
                    if let Some(l) = self.views.get(&tid) {
                        let _ = match v["action"].as_str().unwrap_or("") {
                            "back" => l.wv.evaluate_script("history.back()"),
                            "forward" => l.wv.evaluate_script("history.forward()"),
                            "reload" => l.wv.reload(),
                            "stop" => l.wv.evaluate_script("window.stop()"),
                            _ => Ok(()),
                        };
                    }
                }
            }
            "edit_url" => {
                if let Some(i) = v["index"].as_u64() {
                    self.session.focused_pane = (i as usize).min(self.session.panes.len().saturating_sub(1));
                }
                self.open_palette("current");
            }
            "splitter" => self.drag_splitter(v),
            // Glisser le bord de la barre : en dessous d'un seuil elle passe en icônes, puis se masque.
            "sidebar_width" => {
                if let Some(w) = v["w"].as_f64() {
                    match self.cfg.sidebar_mode.as_str() {
                        // Entre 90 et 180 px, la barre reste complète à sa largeur minimale.
                        "full" if w < 90.0 => self.set_sidebar_mode("icons"),
                        "icons" if w > 150.0 => {
                            self.cfg.theme.sidebar_width = w.clamp(180.0, 520.0);
                            self.set_sidebar_mode("full");
                        }
                        "icons" if w < 20.0 => self.set_sidebar_mode("hidden"),
                        "full" => {
                            self.cfg.theme.sidebar_width = w.clamp(180.0, 520.0);
                            self.config_dirty = true;
                            self.relayout();
                        }
                        _ => {}
                    }
                }
            }
            "sidebar_mode" => {
                if let Some(m) = v["mode"].as_str() {
                    let m = m.to_string();
                    self.set_sidebar_mode(&m);
                }
            }
            "win_min" => {
                self.window.set_minimized(true);
                wv::trim_working_set();
            }
            "win_max" => {
                self.win_drag = None;
                let m = self.window.is_maximized();
                self.window.set_maximized(!m);
            }
            "win_close" => self.quit = true,
            "drag_window" => self.start_win_drag("move"),
            "resize" => {
                let dir = ["n", "s", "e", "w", "ne", "nw", "se", "sw"].iter().find(|d| v["dir"].as_str() == Some(**d));
                if dir.is_some() && !self.maximized() {
                    let d = v["dir"].as_str().unwrap_or("").to_string();
                    self.start_win_drag(&d);
                }
            }
            "menu" => {
                let (x, y) = (v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0));
                let (w, h) = (v["w"].as_f64().unwrap_or(220.0), v["h"].as_f64().unwrap_or(200.0));
                let payload = json!({"mode": "menu", "i18n": self.i18n.dict_json(), "items": v["items"], "theme": self.theme_vars(), "user_chrome": self.user_chrome});
                self.show_overlay(payload, x, y, w, h, v["above"].as_f64());
                return;
            }
            "shield" => {
                let (x, y) = (v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0));
                self.adblock_panel(x, y, v["above"].as_f64());
                return;
            }
            "open_url" => {
                if let Some(u) = v["url"].as_str() {
                    let u = u.to_string();
                    if u.starts_with("ferrum://") {
                        self.open_internal(&u);
                    } else {
                        self.open_tab(&u, None, true);
                    }
                }
            }
            "copy_text" => {
                if let Some(t) = v["text"].as_str() {
                    set_clipboard(t);
                    self.toast(self.i18n.t("toast.address_copied").to_string());
                }
            }
            "rename_start" => {
                if let Some(id) = id {
                    let _ = self.ui.evaluate_script(&format!("ferrum.renameFolder({id})"));
                    let _ = self.ui.focus();
                }
            }
            "adblock_enabled" => {
                self.cfg.adblock.enabled = v["on"].as_bool().unwrap_or(true);
                *self.adblock.cfg.borrow_mut() = self.cfg.adblock.clone();
                self.config_dirty = true;
                if let Some(v) = self.active_view() {
                    let _ = v.reload();
                }
            }
            "set_layout" => {
                if let Some(l) = v["layout"].as_str() {
                    self.cfg.split_layout = l.to_string();
                    self.config_dirty = true;
                    self.relayout();
                }
            }
            "sidebar_peek" => {
                let on = v["on"].as_bool().unwrap_or(false);
                if self.cfg.sidebar_mode == "hidden" {
                    if !on && (self.palette_open || self.popup.is_some()) {
                        return;
                    }
                    if !on && self.cfg.sidebar_hover_overlay && self.cfg.theme.sidebar_position != "top" && self.is_cursor_over_sidebar_or_edge() {
                        return;
                    }
                    if on != self.sidebar_peek {
                        self.sidebar_peek = on;
                        self.peek_last = Some(Instant::now());
                        if !wv::animations_enabled() {
                            self.peek_progress = if on { 1.0 } else { 0.0 };
                        }
                        if self.cfg.sidebar_hover_overlay && self.cfg.theme.sidebar_position != "top" {
                            self.ensure_sidebar_overlay();
                            self.position_sidebar_overlay();
                            self.ui_dirty = true;
                        } else {
                            self.relayout();
                        }
                    }
                }
            }
            "ext_popup" => {
                if let Some(eid) = v["id"].as_str() {
                    let (x, above) = (v["x"].as_f64().unwrap_or(10.0), v["above"].as_f64().unwrap_or(10.0));
                    let eid = eid.to_string();
                    self.open_ext_popup(&eid, x, above);
                }
            }
            "install_store" => {
                if let Some(sid) = v["store_id"].as_str() {
                    let s = sid.to_string();
                    self.install_extension(&s);
                }
            }
            "toggle_adblock_site" => self.toggle_adblock_site(),
            "profile_menu" => {
                let (x, y) = (v["x"].as_f64().unwrap_or(10.0), v["y"].as_f64().unwrap_or(10.0));
                let payload = json!({
                    "mode": "profiles",
                    "i18n": self.i18n.dict_json(),
                    "active": self.profile_id,
                    "private": self.private,
                    "profiles": self.profiles.profiles,
                    "theme": self.theme_vars(),
                    "user_chrome": self.user_chrome,
                });
                self.show_overlay(payload, x, y, 260.0, 260.0, v["above"].as_f64());
                return;
            }
            "profile_switch" => {
                if let Some(pid) = v["id"].as_str() {
                    if self.profiles.get(pid).is_some() {
                        self.save_all();
                        self.spawn_instance(pid, false);
                        self.quit = true;
                    }
                }
            }
            "profile_open_window" => {
                if let Some(pid) = v["id"].as_str() {
                    if self.profiles.get(pid).is_some() {
                        self.spawn_instance(pid, false);
                    }
                }
            }
            "bookmark_toggle" => {
                let (x, y) = (v["x"].as_f64().unwrap_or(10.0), v["y"].as_f64().unwrap_or(60.0));
                self.toggle_bookmark_popup(self.session.active_tab(), x, y);
                return;
            }
            "bm_save_popup" => {
                if let Some(bid) = id {
                    let parent = if let Some(name) = v["new_folder"].as_str() {
                        Some(self.bookmarks.add(None, name, ""))
                    } else {
                        Self::id_of(v, "parent")
                    };
                    if let Some(b) = self.bookmarks.get_mut(bid) {
                        if let Some(t) = v["title"].as_str() {
                            b.title = t.to_string();
                        }
                        b.parent = parent;
                    }
                    self.bookmarks_dirty = true;
                    if !self.private {
                        self.bookmarks.save(&self.profile);
                        self.bookmarks_dirty = false;
                    }
                    self.broadcast_bookmarks();
                }
            }
            "bm_remove" => {
                if let Some(bid) = id {
                    self.bookmarks.remove(bid);
                    self.bookmarks_dirty = true;
                    if !self.private {
                        self.bookmarks.save(&self.profile);
                        self.bookmarks_dirty = false;
                    }
                    self.broadcast_bookmarks();
                }
            }
            "bm_folder_menu" => {
                if let Some(fid) = id {
                    let (x, y) = (v["x"].as_f64().unwrap_or(10.0), v["y"].as_f64().unwrap_or(60.0));
                    let items: Vec<Value> = self
                        .bookmarks
                        .items
                        .iter()
                        .filter(|b| b.parent == Some(fid) && !b.is_folder())
                        .map(|b| json!({"label": if b.title.is_empty() { b.url.clone() } else { b.title.clone() }, "icon": "globe", "ui": {"cmd": "open_url", "url": b.url}}))
                        .collect();
                    let items = if items.is_empty() {
                        vec![json!({"label": self.i18n.t("toast.empty_folder"), "muted": true, "ui": {}})]
                    } else {
                        items
                    };
                    let payload = json!({"mode": "menu", "i18n": self.i18n.dict_json(), "items": items, "theme": self.theme_vars(), "user_chrome": self.user_chrome});
                    self.show_overlay(payload, x, y, 250.0, 200.0, None);
                    return;
                }
            }
            "devtools_dock" => {
                if let Some(dock) = v["dock"].as_str() {
                    if matches!(dock, "bottom" | "right") {
                        self.cfg.devtools_dock = dock.to_string();
                        self.config_dirty = true;
                        self.relayout();
                    }
                }
            }
            "devtools_undock" => {
                let target = self.devtools_target.or_else(|| self.session.active_tab());
                self.close_devtools();
                if let Some(tid) = target {
                    if let Some(view) = self.view_of(tid) {
                        view.open_devtools();
                    }
                }
            }
            "devtools_close" => self.close_devtools(),
            "adblock_allow_item" => {
                let page_host = v["page_host"].as_str().unwrap_or("").to_string();
                let domain = v["domain"].as_str().unwrap_or("").to_string();
                let kind = v["kind"].as_str().unwrap_or("").to_string();
                if !domain.is_empty() {
                    let ex = config::SiteException { page_host, domain, kind };
                    if !self.cfg.adblock.exceptions.contains(&ex) {
                        self.cfg.adblock.exceptions.push(ex);
                        *self.adblock.cfg.borrow_mut() = self.cfg.adblock.clone();
                        self.config_dirty = true;
                        if !self.private {
                            self.cfg.save(&self.profile);
                        }
                        self.broadcast_settings();
                    }
                }
                self.refresh_adblock_panel();
                return;
            }
            "adblock_revoke_item" => {
                let page_host = v["page_host"].as_str().unwrap_or("");
                let domain = v["domain"].as_str().unwrap_or("");
                let kind = v["kind"].as_str().unwrap_or("");
                self.cfg.adblock.exceptions.retain(|ex| !(ex.page_host == page_host && ex.domain == domain && ex.kind == kind));
                *self.adblock.cfg.borrow_mut() = self.cfg.adblock.clone();
                self.config_dirty = true;
                if !self.private {
                    self.cfg.save(&self.profile);
                }
                self.broadcast_settings();
                self.refresh_adblock_panel();
                return;
            }
            "ext_open_first_blocker" => {
                let first = self.adblock.ext_blockers.borrow().first().cloned();
                if let Some((eid, _)) = first {
                    let (w, h) = self.logical_size();
                    self.open_ext_popup(&eid, (w - 380.0).max(16.0), (h - 24.0).max(120.0));
                } else {
                    self.open_internal("ferrum://settings#extensions");
                }
            }
            "pane_home" => {
                let idx = v["index"].as_u64().unwrap_or(self.session.focused_pane as u64) as usize;
                if let Some(&tid) = self.session.panes.get(idx) {
                    let url = self.cfg.new_tab_url.clone();
                    self.navigate(tid, &url);
                }
            }
            "update_install" => {
                self.start_update_install();
                return;
            }
            "update_notes" => {
                self.open_update_notes();
                return;
            }
            "update_later" => {
                self.dismiss_update(false);
                return;
            }
            "update_skip" => {
                self.dismiss_update(true);
                return;
            }
            _ => {}
        }
        self.ui_dirty = true;
        self.session_dirty = true;
    }

    fn drag_splitter(&mut self, v: &Value) {
        let lay = self.layout();
        let pos = v["pos"].as_f64().unwrap_or(0.0);
        let idx = v["index"].as_u64().unwrap_or(0) as usize;
        let g = self.cfg.theme.gap;
        match v["kind"].as_str().unwrap_or("") {
            kind @ ("col" | "row") => {
                let (Some(a), Some(b)) = (lay.frames.get(idx), lay.frames.get(idx + 1)) else { return };
                let (start, end) = if kind == "col" { (a.x, b.x + b.w) } else { (a.y, b.y + b.h) };
                let frac = ((pos - g / 2.0 - start) / (end - start - g)).clamp(0.08, 0.92);
                let w = &mut self.session.weights;
                if w.len() > idx + 1 {
                    let comb = w[idx] + w[idx + 1];
                    w[idx] = comb * frac;
                    w[idx + 1] = comb * (1.0 - frac);
                }
            }
            "x" => self.session.split_x = ((pos - g / 2.0 - lay.area.x) / (lay.area.w - g)).clamp(0.1, 0.9),
            "y" => {
                let (y0, hh) = if self.cfg.split_layout == "main" && lay.frames.len() == 3 {
                    (lay.frames[1].y, lay.frames[2].y + lay.frames[2].h - lay.frames[1].y)
                } else {
                    (lay.area.y, lay.area.h)
                };
                self.session.split_y = ((pos - g / 2.0 - y0) / (hh - g)).clamp(0.1, 0.9)
            }
            "dt_x" => {
                if let Some(dt) = lay.devtools {
                    let x0 = lay.area.x;
                    let total = (dt.x + dt.w - x0).max(200.0);
                    self.cfg.devtools_size = ((dt.x + dt.w - pos) / total).clamp(0.15, 0.75);
                    self.config_dirty = true;
                }
            }
            "dt_y" => {
                if let Some(dt) = lay.devtools {
                    let y0 = lay.area.y;
                    let total = (dt.y + dt.h - y0).max(200.0);
                    self.cfg.devtools_size = ((dt.y + dt.h - pos) / total).clamp(0.15, 0.75);
                    self.config_dirty = true;
                }
            }
            _ => {}
        }
        self.relayout();
    }

    fn handle_palette(&mut self, v: &Value) {
        match v["cmd"].as_str().unwrap_or("") {
            "loaded" => {
                self.palette_loaded = true;
                if let (Some(p), Some(payload), true) = (&self.palette, &self.palette_payload, self.palette_open) {
                    let _ = p.evaluate_script(&format!("palette.open({payload})"));
                }
            }
            "size" => {
                if self.overlay_rect.is_some() {
                    if let Some(h) = v["h"].as_f64() {
                        self.resize_overlay(h);
                    }
                }
            }
            // Choix dans un menu / panneau : la commande est exécutée comme si elle venait de l'interface.
            "pick" => {
                let ui = v["ui"].clone();
                let keep_open = v["keep_open"].as_bool().unwrap_or(false);
                if !keep_open {
                    self.close_palette(false);
                }
                if ui.is_object() {
                    self.handle_ui(&ui);
                }
            }
            "query" => {
                let q = v["q"].as_str().unwrap_or("").to_string();
                self.palette_query(&q);
            }
            "close" => self.close_palette(true),
            "switch" => {
                self.close_palette(false);
                if let Some(id) = Self::id_of(v, "id") {
                    self.select_tab(id);
                }
            }
            "action" => {
                self.close_palette(false);
                if let Some(a) = v["name"].as_str() {
                    let a = a.to_string();
                    self.run_action(&a);
                    if !matches!(a.as_str(), "palette" | "new_tab" | "command_palette" | "split_new") {
                        self.focus_active();
                    }
                }
            }
            "go" => {
                self.close_palette(false);
                let input = v["input"].as_str().unwrap_or("");
                let url = if v["raw"].as_bool().unwrap_or(false) { input.to_string() } else { resolve_input(&self.cfg, input) };
                match v["mode"].as_str().unwrap_or("new") {
                    "current" => match self.session.active_tab() {
                        Some(id) => {
                            self.navigate(id, &url);
                            self.focus_active();
                        }
                        None => {
                            self.open_tab(&url, None, true);
                        }
                    },
                    "split" => self.split_new(Some(url)),
                    _ => {
                        let folder = self.palette_folder.take();
                        self.open_tab(&url, folder, true);
                    }
                }
            }
            _ => {}
        }
    }

    fn send_media_state(&self, req_id: Id) {
        let Some(target) = self.view_of(req_id) else { return };
        let mut list: Vec<Value> = self.media_cache.values().cloned().collect();
        list.sort_by_key(|v| {
            let playing = !v["paused"].as_bool().unwrap_or(true);
            let tid = v["tab_id"].as_u64().unwrap_or(0);
            (!playing, tid)
        });
        let arr = Value::Array(list);
        let _ = target.evaluate_script(&format!("window.ferrumMedia && ferrumMedia({arr})"));
    }

    fn handle_page(&mut self, id: Id, uri: &str, v: &Value) {
        let cmd = v["cmd"].as_str().unwrap_or("");
        // Commandes autorisées pour n'importe quelle page : filtrage cosmétique.
        // Bouton d'installation du Chrome Web Store (seulement depuis le Store lui-même).
        if cmd == "cws_install" {
            let top = self.views.get(&id).map(|l| wv::snapshot(&l.wv).url).unwrap_or_default();
            if blocker::host_of(&top) == "chromewebstore.google.com" {
                if let Some(sid) = extensions::parse_store_id(&top) {
                    self.install_extension(&sid);
                }
            }
            return;
        }
        if cmd == "cosmetic" {
            let Some(live) = self.views.get(&id) else { return };
            let to_vec = |k: &str| -> Vec<String> {
                v[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).take(4000).collect()).unwrap_or_default()
            };
            if let Some(b) = self.adblock.blocker.borrow().as_ref() {
                let exceptions = self.adblock.cosmetic.borrow().get(&id).map(|c| c.0.clone()).unwrap_or_default();
                let css = b.generic_css(&to_vec("classes"), &to_vec("ids"), &exceptions);
                if !css.is_empty() {
                    let _ = live.wv.evaluate_script(&format!(
                        "(()=>{{const s=document.createElement('style');s.textContent={};(document.head||document.documentElement).appendChild(s);}})();",
                        js_str(&css)
                    ));
                }
            }
            return;
        }
        // Le reste n'est accepté que depuis les pages internes, affichées en haut niveau.
        let top = self.view_of(id).map(|v| wv::snapshot(v).url).unwrap_or_default();
        if !uri.starts_with(INTERNAL) || !top.starts_with(INTERNAL) {
            return;
        }
        match cmd {
            "hello" => {
                let lay = self.layout();
                let rect = if id == HOME_ID {
                    Some(self.content_rect(lay.frames.first().copied().unwrap_or(lay.area)))
                } else {
                    self.session
                        .panes
                        .iter()
                        .position(|p| *p == id)
                        .and_then(|i| lay.frames.get(i).copied())
                        .map(|f| self.content_rect(f))
                };
                let data = self.hello_data_for(rect);
                if let Some(v) = self.view_of(id) {
                    let _ = v.evaluate_script(&format!("window.ferrumHello && ferrumHello({data})"));
                }
                self.send_settings(id);
            }
            "search" => {
                let url = resolve_input(&self.cfg, v["input"].as_str().unwrap_or(""));
                if id == HOME_ID {
                    self.open_tab(&url, None, true);
                } else {
                    self.navigate(id, &url);
                }
            }
            "newtab_notes_set" => {
                if let Some(text) = v["text"].as_str() {
                    self.cfg.newtab.notes_content = text.to_string();
                    self.cfg.newtab.custom_widget_notes = text.to_string();
                    self.config_dirty = true;
                    if !self.private {
                        self.cfg.save(&self.profile);
                        self.config_dirty = false;
                    }
                }
            }
            "test_palette" => self.open_palette("new"),
            "media_poll" => {
                self.media_cache.retain(|tid, _| {
                    self.views
                        .get(tid)
                        .is_some_and(|l| !l.suspended && (l.snap.url.starts_with("http://") || l.snap.url.starts_with("https://")))
                });
                let mut candidates: Vec<(bool, Id)> = self
                    .views
                    .iter()
                    .filter(|(_, l)| !l.suspended && (l.snap.url.starts_with("http://") || l.snap.url.starts_with("https://")))
                    .map(|(tid, l)| (!l.snap.audible, *tid))
                    .collect();
                candidates.sort();
                candidates.truncate(4);
                if candidates.is_empty() {
                    self.media_cache.clear();
                    self.send_media_state(id);
                } else {
                    let keep: std::collections::HashSet<Id> = candidates.iter().map(|(_, tid)| *tid).collect();
                    self.media_cache.retain(|tid, _| keep.contains(tid));
                    for (_, tid) in candidates {
                        if let Some(live) = self.views.get(&tid) {
                            let proxy = self.proxy.clone();
                            let _ = live.wv.evaluate_script_with_callback(MEDIA_PROBE_JS, move |res| {
                                let _ = proxy.send_event(UserEvent::MediaProbe(id, tid, res));
                            });
                        }
                    }
                }
            }
            "media_cmd" => {
                let Some(tid) = Self::id_of(v, "tab_id") else { return };
                match v["action"].as_str().unwrap_or("") {
                    "focus" => self.select_tab(tid),
                    "mute" => {
                        if let Some(live) = self.views.get_mut(&tid) {
                            let m = !live.snap.muted;
                            wv::set_muted(&live.wv, m);
                            live.snap.muted = m;
                            if let Some(Value::Object(obj)) = self.media_cache.get_mut(&tid) {
                                obj.insert("muted".into(), json!(m));
                            }
                            self.ui_dirty = true;
                            self.send_media_state(id);
                        }
                    }
                    "toggle" => {
                        if let Some(live) = self.views.get(&tid) {
                            let _ = live.wv.evaluate_script(MEDIA_TOGGLE_JS);
                        }
                    }
                    "prev" => {
                        if let Some(live) = self.views.get(&tid) {
                            let _ = live.wv.evaluate_script(MEDIA_PREV_JS);
                        }
                    }
                    "next" => {
                        if let Some(live) = self.views.get(&tid) {
                            let _ = live.wv.evaluate_script(MEDIA_NEXT_JS);
                        }
                    }
                    _ => {}
                }
            }
            "open_palette" => self.open_palette("current"),
            "keys_suspend" => {
                *self.keymap.borrow_mut() = if v["on"].as_bool().unwrap_or(false) {
                    Keymap::default()
                } else {
                    Keymap::from_config(&self.cfg.keybindings)
                };
            }
            "settings_get" => self.send_settings(id),
            "settings_set" => {
                if let Ok(cfg) = serde_json::from_value::<Config>(v["config"].clone()) {
                    self.apply_config(cfg);
                }
            }
            "settings_reset_keys" => {
                let mut c = self.cfg.clone();
                c.keybindings = config::default_keybindings();
                self.apply_config(c);
            }
            "settings_reset_all" => {
                self.apply_config(Config::default());
            }
            "css_set" => {
                if let Some(c) = v["user_chrome"].as_str() {
                    self.user_chrome = c.to_string();
                    let _ = std::fs::write(self.profile.join("chrome").join("userChrome.css"), c);
                }
                if let Some(c) = v["user_content"].as_str() {
                    self.user_content = c.to_string();
                    *self.adblock.user_content.borrow_mut() = c.to_string();
                    let _ = std::fs::write(self.profile.join("chrome").join("userContent.css"), c);
                }
                self.ui_dirty = true;
                self.toast(self.i18n.t("toast.css_saved").to_string());
            }
            // Sélecteur natif Windows (images, GIF, vidéos MP4/WebM/OGG/MOV) sans passer par base64.
            "bg_pick" => {
                let target = v["target"].as_str().unwrap_or("newtab").to_string();
                pick_bg_file(target, self.profile.clone(), self.proxy.clone());
            }
            // Image/vidéo de fond choisie via <input type="file"> : copiée dans le profil, servie par ferrum://localhost/bg/
            "bg_upload" => {
                let target = v["target"].as_str().unwrap_or("newtab").to_string();
                let name = v["name"].as_str().unwrap_or("image.jpg");
                let ext: String = name.rsplit('.').next().unwrap_or("jpg").chars().filter(|c| c.is_ascii_alphanumeric()).take(5).collect();
                let data = v["data"].as_str().unwrap_or("");
                if let Some((_, bytes)) = blocker::decode_data_url(data) {
                    let dir = backgrounds_dir(&self.profile);
                    let _ = std::fs::create_dir_all(&dir);
                    let file = format!("{}-{}.{}", target, session::now_secs(), ext.to_ascii_lowercase());
                    if std::fs::write(dir.join(&file), &bytes).is_ok() {
                        let url = format!("ferrum://localhost/bg/{file}");
                        let mut c = self.cfg.clone();
                        match target.as_str() {
                            "settings" => c.settings_background = url,
                            "ui" => c.theme.bg_image = url,
                            _ => c.newtab.background = url,
                        }
                        self.apply_config(c);
                    }
                }
            }
            "adblock_update" => {
                self.rebuild_adblock(true);
                self.broadcast_settings();
            }
            "ext_install" => {
                let input = v["input"].as_str().unwrap_or("").to_string();
                self.install_extension(&input);
            }
            "ext_reinstall_defaults" => {
                self.ext.preinstalled_done.clear();
                self.ext.save(&self.profile);
                self.start_preinstall_defaults(true);
                self.toast(self.i18n.t("toast.ext_reinstalling").to_string());
            }
            "ext_toggle" => {
                if let Some(eid) = v["id"].as_str() {
                    let p = self.proxy.clone();
                    extensions::set_enabled(&self.ui.webview(), eid.to_string(), v["enabled"].as_bool().unwrap_or(true), move || {
                        let _ = p.send_event(UserEvent::ExtChanged);
                    });
                }
            }
            "ext_remove" => {
                if let Some(eid) = v["id"].as_str() {
                    let p = self.proxy.clone();
                    let meta = self.ext.items.remove(eid);
                    self.ext.save(&self.profile);
                    let root = self.profile.join("extensions");
                    extensions::remove(&self.ui.webview(), eid.to_string(), move || {
                        // Supprime les fichiers si l'extension venait du Web Store (copiée dans le profil)
                        if let Some(m) = meta {
                            let dir = PathBuf::from(&m.dir);
                            if dir.starts_with(&root) {
                                let _ = std::fs::remove_dir_all(dir);
                            }
                        }
                        let _ = p.send_event(UserEvent::ExtChanged);
                    });
                }
            }
            "ext_options" => {
                if let Some(e) = v["id"].as_str().and_then(|eid| self.ext_list.iter().find(|e| e.id == eid)) {
                    if !e.meta.options.is_empty() {
                        let url = format!("chrome-extension://{}/{}", e.id, e.meta.options.trim_start_matches('/'));
                        self.open_tab(&url, None, true);
                    }
                }
            }
            "clear_data" => {
                if let Some(l) = self.views.get(&id) {
                    let _ = l.wv.clear_all_browsing_data();
                }
                self.history = History::default();
                self.history.save(&self.profile);
                self.toast(self.i18n.t("toast.data_cleared").to_string());
            }
            "clear_history" => {
                self.history = History::default();
                self.history.save(&self.profile);
                self.toast(self.i18n.t("toast.history_cleared").to_string());
            }
            "open_profile" => {
                let _ = std::process::Command::new("explorer").arg(&self.profile).spawn();
            }
            "restart_app" => {
                self.save_all();
                self.spawn_instance(&self.profile_id.clone(), self.private);
                self.quit = true;
            }
            "update_check" => self.check_for_updates(true),
            "update_install" => self.start_update_install(),
            "update_notes" => self.open_update_notes(),
            "profile_create" => {
                let name = v["name"].as_str().unwrap_or("Nouveau profil");
                let color = v["color"].as_str().unwrap_or("#7ea6e0");
                let icon = v["icon"].as_str().unwrap_or("user");
                self.profiles.create(&self.base_dir, name, color, icon);
                self.toast(self.i18n.tf("toast.profile_created", &[("name", name)]));
                self.broadcast_settings();
            }
            "profile_update" => {
                if let Some(pid) = v["id"].as_str() {
                    let name = v["name"].as_str().unwrap_or("");
                    let color = v["color"].as_str().unwrap_or("");
                    let icon = v["icon"].as_str().unwrap_or("");
                    self.profiles.update(pid, name, color, icon);
                    self.profiles.save(&self.base_dir);
                    self.ui_dirty = true;
                    self.broadcast_settings();
                }
            }
            "profile_delete" => {
                if let Some(pid) = v["id"].as_str() {
                    match self.profiles.delete(&self.base_dir, pid) {
                        Ok(()) => {
                            if self.profile_id == pid {
                                self.profile_id = self.profiles.active.clone();
                            }
                            self.toast(self.i18n.t("toast.profile_deleted").to_string());
                        }
                        Err(e) => self.toast(e.to_string()),
                    }
                    self.broadcast_settings();
                }
            }
            "profile_switch" => {
                if let Some(pid) = v["id"].as_str() {
                    if self.profiles.get(pid).is_some() {
                        self.save_all();
                        self.spawn_instance(pid, false);
                        self.quit = true;
                    }
                }
            }
            "profile_open_window" => {
                if let Some(pid) = v["id"].as_str() {
                    if self.profiles.get(pid).is_some() {
                        self.spawn_instance(pid, false);
                    }
                }
            }
            "open_url" => {
                if let Some(u) = v["url"].as_str() {
                    self.open_tab(u, None, true);
                }
            }
            "bm_get" => self.send_bookmarks(id, None),
            "bm_add" => {
                let parent = Self::id_of(v, "parent");
                let title = v["title"].as_str().unwrap_or("");
                let url = v["url"].as_str().unwrap_or("");
                self.bookmarks.add(parent, title, url);
                self.bookmarks_dirty = true;
                if !self.private {
                    self.bookmarks.save(&self.profile);
                    self.bookmarks_dirty = false;
                }
                self.ui_dirty = true;
                let msg = self.i18n.t("toast.bm_added").to_string();
                self.send_bookmarks(id, Some(&msg));
            }
            "bm_update" => {
                if let Some(bid) = Self::id_of(v, "id") {
                    if let Some(b) = self.bookmarks.get_mut(bid) {
                        if let Some(t) = v["title"].as_str() {
                            b.title = t.to_string();
                        }
                        if let Some(u) = v["url"].as_str() {
                            b.url = u.to_string();
                        }
                    }
                    if v.get("parent").is_some() {
                        self.bookmarks.move_to(bid, Self::id_of(v, "parent"));
                    }
                    self.bookmarks_dirty = true;
                    if !self.private {
                        self.bookmarks.save(&self.profile);
                        self.bookmarks_dirty = false;
                    }
                    self.ui_dirty = true;
                    let msg = self.i18n.t("toast.bm_updated").to_string();
                    self.send_bookmarks(id, Some(&msg));
                }
            }
            "bm_remove" => {
                if let Some(bid) = Self::id_of(v, "id") {
                    self.bookmarks.remove(bid);
                    self.bookmarks_dirty = true;
                    if !self.private {
                        self.bookmarks.save(&self.profile);
                        self.bookmarks_dirty = false;
                    }
                    self.ui_dirty = true;
                    let msg = self.i18n.t("toast.bm_deleted").to_string();
                    self.send_bookmarks(id, Some(&msg));
                }
            }
            "bm_bar_toggle" => {
                self.cfg.show_bookmarks_bar = v["on"].as_bool().unwrap_or(false);
                self.config_dirty = true;
                self.relayout();
                self.send_bookmarks(id, None);
            }
            "bm_import_source" => {
                let kind = v["kind"].as_str().unwrap_or("");
                let path = PathBuf::from(v["path"].as_str().unwrap_or(""));
                let imported = match kind {
                    "chromium" => std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|s| bookmarks::parse_chromium(&s))
                        .map(|t| {
                            let label = if path.to_string_lossy().contains("Edge") {
                                "Edge"
                            } else if path.to_string_lossy().contains("Brave") {
                                "Brave"
                            } else if path.to_string_lossy().contains("Vivaldi") {
                                "Vivaldi"
                            } else {
                                "Chrome"
                            };
                            self.bookmarks.import(label, t)
                        }),
                    "firefox" => std::fs::read(&path)
                        .ok()
                        .and_then(|b| bookmarks::mozlz4_decode(&b))
                        .and_then(|b| String::from_utf8(b).ok())
                        .and_then(|s| bookmarks::parse_firefox(&s))
                        .map(|t| self.bookmarks.import("Firefox", t)),
                    _ => None,
                };
                match imported {
                    Some(n) => {
                        self.bookmarks.save(&self.profile);
                        self.ui_dirty = true;
                        let msg = self.i18n.tf("toast.bm_imported", &[("count", &n.to_string())]);
                        self.send_bookmarks(id, Some(&msg));
                    }
                    None => {
                        let msg = self.i18n.t("toast.bm_read_err").to_string();
                        self.send_bookmarks(id, Some(&msg));
                    }
                }
            }
            "bm_import_file" => {
                let name = v["name"].as_str().unwrap_or("favoris.html").to_ascii_lowercase();
                let data = v["data"].as_str().unwrap_or("");
                let imported = blocker::decode_data_url(data).and_then(|(_, bytes)| {
                    if name.ends_with(".jsonlz4") {
                        let dec = bookmarks::mozlz4_decode(&bytes)?;
                        let s = String::from_utf8(dec).ok()?;
                        Some(self.bookmarks.import("Firefox", bookmarks::parse_firefox(&s)?))
                    } else if name.ends_with(".json") {
                        let s = String::from_utf8(bytes).ok()?;
                        let tree = bookmarks::parse_chromium(&s).or_else(|| bookmarks::parse_firefox(&s))?;
                        Some(self.bookmarks.import("JSON", tree))
                    } else {
                        let s = String::from_utf8_lossy(&bytes);
                        Some(self.bookmarks.import("HTML", bookmarks::parse_html(&s)))
                    }
                });
                match imported {
                    Some(n) => {
                        self.bookmarks.save(&self.profile);
                        self.ui_dirty = true;
                        let msg = self.i18n.tf("toast.bm_imported", &[("count", &n.to_string())]);
                        self.send_bookmarks(id, Some(&msg));
                    }
                    None => {
                        let msg = self.i18n.t("toast.bm_format_err").to_string();
                        self.send_bookmarks(id, Some(&msg));
                    }
                }
            }
            "bm_export_html" => {
                let html = self.bookmarks.export_html();
                let out = dirs::download_dir().unwrap_or_else(|| self.profile.clone()).join("ferrum-favoris.html");
                match std::fs::write(&out, html) {
                    Ok(()) => {
                        let p = out.to_string_lossy().to_string();
                        let msg = self.i18n.tf("toast.bm_exported", &[("path", &p)]);
                        self.send_bookmarks(id, Some(&msg));
                    }
                    Err(e) => {
                        let es = e.to_string();
                        let msg = self.i18n.tf("toast.fail", &[("err", &es)]);
                        self.send_bookmarks(id, Some(&msg));
                    }
                }
            }
            "hist_get" => {
                let q = v["q"].as_str().unwrap_or("");
                let from = v["from"].as_u64();
                let to = v["to"].as_u64();
                self.send_history(id, q, from, to);
            }
            "hist_delete" => {
                if let Some(u) = v["url"].as_str() {
                    self.history.remove_url(u);
                    if !self.private {
                        self.history.save(&self.profile);
                    }
                }
                self.send_history(id, v["q"].as_str().unwrap_or(""), v["from"].as_u64(), v["to"].as_u64());
            }
            "hist_delete_range" => {
                let from = v["from"].as_u64().unwrap_or(0);
                let to = v["to"].as_u64().unwrap_or(u64::MAX);
                let n = self.history.remove_range(from, to);
                if !self.private {
                    self.history.save(&self.profile);
                }
                self.toast(self.i18n.tf("toast.history_deleted_n", &[("count", &n.to_string())]));
                self.send_history(id, v["q"].as_str().unwrap_or(""), v["filter_from"].as_u64(), v["filter_to"].as_u64());
            }
            _ => {}
        }
    }
}

impl Config {
    fn browser_args_changed(&self, other: &Config) -> bool {
        browser_args(self, 0) != browser_args(other, 0) || self.user_agent != other.user_agent
    }
}

fn set_clipboard(text: &str) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                let _ = GlobalUnlock(h);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(h.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

/// Une WebView d'interface a pris le focus : annule le re-focus automatique de la page.
fn install_got_focus(view: &WebView, proxy: EventLoopProxy<UserEvent>) {
    let mut t = 0i64;
    unsafe {
        let _ = view.controller().add_GotFocus(
            &webview2_com::FocusChangedEventHandler::create(Box::new(move |_, _| {
                let _ = proxy.send_event(UserEvent::UiFocused);
                Ok(())
            })),
            &mut t,
        );
    }
}

/// Ferme la palette / la popup d'extension quand elle perd le focus.
fn install_lost_focus(view: &WebView, proxy: EventLoopProxy<UserEvent>, which: &'static str) {
    let mut t = 0i64;
    unsafe {
        let _ = view.controller().add_LostFocus(
            &webview2_com::FocusChangedEventHandler::create(Box::new(move |_, _| {
                let _ = proxy.send_event(UserEvent::PopupFocusLost(which));
                Ok(())
            })),
            &mut t,
        );
    }
}

/// Chrome Web Store : le bouton « Ajouter à Chrome » appelle une API privée de Chrome
/// (chrome.webstorePrivate) absente de WebView2. On intercepte le clic pour installer
/// l'extension avec Ferrum (téléchargement du CRX, décompression, AddBrowserExtension).
const CWS_HOOK: &str = r#"(()=>{
if(window.__ferrumCws)return;window.__ferrumCws=1;
const re=/^\s*(ajouter|add to|installer|install|obtenir|get)(\s|$)/i;
document.addEventListener('click',(e)=>{
 const b=e.target.closest&&e.target.closest('button,[role=button]');
 if(!b)return;const t=(b.innerText||b.getAttribute('aria-label')||'').trim();
 if(!re.test(t)||!/\/detail\//.test(location.pathname))return;
 e.preventDefault();e.stopImmediatePropagation();
 window.ipc&&window.ipc.postMessage(JSON.stringify({cmd:'cws_install'}));
},true);
})();"#;

/// Script injecté dans les pages : collecte classes/ids pour les règles cosmétiques génériques.
const COSMETIC_COLLECTOR: &str = r#"(()=>{
if(window.__ferrumCosmetic)return;window.__ferrumCosmetic=1;
const seenC=new Set(),seenI=new Set();
const scan=(root)=>{const c=[],i=[];
 (root.querySelectorAll?root.querySelectorAll('[class],[id]'):[]).forEach(e=>{
  if(e.id&&!seenI.has(e.id)){seenI.add(e.id);i.push(e.id);}
  if(e.classList)for(const k of e.classList){if(!seenC.has(k)){seenC.add(k);c.push(k);}}
 });
 if((c.length||i.length)&&window.ipc)window.ipc.postMessage(JSON.stringify({cmd:'cosmetic',classes:c,ids:i}));};
scan(document);
let t=null;new MutationObserver(()=>{if(t)return;t=setTimeout(()=>{t=null;scan(document);},800);})
 .observe(document.documentElement,{childList:true,subtree:true});
})();"#;

/// Sonde légère pour le widget lecteur média de la page d'accueil.
const MEDIA_PROBE_JS: &str = r#"(()=>{
const els=[...document.querySelectorAll('video,audio')];
const active=els.find(e=>!e.paused&&!e.ended&&e.readyState>0)||els.find(e=>e.currentSrc||e.src||e.readyState>0);
const ms=navigator.mediaSession&&navigator.mediaSession.metadata;
if(!active&&!ms)return null;
const art=ms&&ms.artwork&&ms.artwork.length?ms.artwork[ms.artwork.length-1].src:'';
return {
 title:(ms&&ms.title)||document.title||location.hostname,
 artist:(ms&&ms.artist)||location.hostname.replace(/^www\./,''),
 album:(ms&&ms.album)||'',
 artwork:art||'',
 paused:active?!!active.paused:(navigator.mediaSession?navigator.mediaSession.playbackState!=='playing':true),
 duration:active&&isFinite(active.duration)?active.duration:0,
 currentTime:active&&isFinite(active.currentTime)?active.currentTime:0
};
})()"#;

const MEDIA_TOGGLE_JS: &str = r#"(()=>{
const els=[...document.querySelectorAll('video,audio')];
const playing=els.find(e=>!e.paused&&!e.ended);
if(playing){playing.pause();return;}
const btn=document.querySelector('.ytp-play-button,[data-testid="control-button-playpause"],button[aria-label*="Play" i],button[aria-label*="Lire" i],button[aria-label*="Pause" i]');
const target=els.find(e=>e.currentSrc||e.src||e.readyState>0);
if(target){target.play().catch(()=>{if(btn)btn.click();});return;}
if(btn)btn.click();
})()"#;

const MEDIA_PREV_JS: &str = r#"(()=>{
const btn=document.querySelector('.ytp-prev-button,[data-testid="control-button-skip-back"],button[aria-label*="Previous" i],button[aria-label*="Précédent" i]');
if(btn){btn.click();return;}
const el=[...document.querySelectorAll('video,audio')].find(e=>e.readyState>0);
if(el)el.currentTime=Math.max(0,(el.currentTime||0)-10);
})()"#;

const MEDIA_NEXT_JS: &str = r#"(()=>{
const btn=document.querySelector('.ytp-next-button,[data-testid="control-button-skip-forward"],button[aria-label*="Next" i],button[aria-label*="Suivant" i]');
if(btn){btn.click();return;}
const el=[...document.querySelectorAll('video,audio')].find(e=>e.readyState>0);
if(el&&isFinite(el.duration))el.currentTime=Math.min(el.duration,(el.currentTime||0)+10);
})()"#;

fn main() {
    if let Err(e) = run() {
        let i = i18n::I18n::load("auto", &std::env::temp_dir());
        let text = i.tf("err.startup", &[("err", &e.to_string())]);
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (t, c) = (wide(&text), wide("Ferrum"));
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
            MessageBoxW(None, windows::core::PCWSTR(t.as_ptr()), windows::core::PCWSTR(c.as_ptr()), MB_OK | MB_ICONERROR);
        }
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let opts = parse_launch_opts();
    let cfg = Config::load(&opts.profile_dir);
    let boot_i18n = i18n::I18n::load(&cfg.language, &opts.profile_dir);
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let (r, g, b, _) = parse_hex_color(&cfg.theme.bg);
    let win_title = if opts.private {
        format!("Ferrum ({})", boot_i18n.t("page.private_suffix"))
    } else {
        "Ferrum".to_string()
    };
    let window = WindowBuilder::new()
        .with_title(&win_title)
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_inner_size(LogicalSize::new(1400.0, 900.0))
        .with_min_inner_size(LogicalSize::new(520.0, 360.0))
        .with_theme(Some(if cfg.theme.mode == "light" { tao::window::Theme::Light } else { tao::window::Theme::Dark }))
        .with_background_color((r, g, b, 255))
        .with_window_icon(load_icon())
        .build(&event_loop)?;

    // Coins arrondis Windows 11 pour la fenêtre sans bordure native.
    unsafe {
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
        let hwnd = windows::Win32::Foundation::HWND(window.hwnd() as _);
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const _ as _, std::mem::size_of_val(&pref) as u32);
    }

    let palette_win = WindowBuilder::new()
        .with_title("Ferrum Palette")
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_minimizable(false)
        .with_maximizable(false)
        .with_closable(false)
        .with_visible(false)
        .with_skip_taskbar(true)
        .with_undecorated_shadow(false)
        .with_owner_window(window.hwnd())
        .with_inner_size(LogicalSize::new(720.0, 480.0))
        .build(&event_loop)?;

    let main_win_id = window.id();
    let pal_win_id = palette_win.id();
    let mut app = App::new(window, palette_win, proxy.clone(), opts)?;

    // Horloge pour la mise en veille des onglets et les sauvegardes.
    let tick = proxy.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(10));
        if tick.send_event(UserEvent::Tick).is_err() {
            break;
        }
    });

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { window_id, event, .. } => {
                if window_id == pal_win_id {
                    match event {
                        WindowEvent::CloseRequested => app.close_palette(true),
                        WindowEvent::Focused(false) => {
                            if app.palette_open && app.palette_loaded && app.palette_opened_at.elapsed() > Duration::from_millis(350) {
                                app.close_palette(false);
                            }
                        }
                        _ => {}
                    }
                } else if window_id == main_win_id {
                    match event {
                        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => app.relayout(),
                        WindowEvent::Moved(_) => {
                            for l in app.views.values() {
                                unsafe {
                                    let _ = l.wv.controller().NotifyParentWindowPositionChanged();
                                }
                            }
                            if app.palette_open {
                                app.position_palette();
                            }
                        }
                        WindowEvent::CloseRequested => app.quit = true,
                        // La fenêtre native ne traite pas le clavier : on redonne le focus à la page,
                        // avec un léger délai pour ne pas voler un clic en cours dans une WebView.
                        WindowEvent::Focused(true) => {
                            if app.palette_open && app.palette_opened_at.elapsed() > Duration::from_millis(350) {
                                app.close_palette(false);
                            } else {
                                app.refocus_at = Some(Instant::now() + Duration::from_millis(150));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::UserEvent(e) => app.handle(e),
            Event::MainEventsCleared => app.wake = app.flush(),
            _ => {}
        }
        // Réveil programmé (rafraîchissement limité, re-focus, déplacement de fenêtre en cours)
        if let Some(at) = app.wake {
            *control_flow = if at <= Instant::now() { ControlFlow::Poll } else { ControlFlow::WaitUntil(at) };
        }
        if app.quit {
            app.palette_win.set_visible(false);
            if app.private {
                for l in app.views.values() {
                    let _ = l.wv.clear_all_browsing_data();
                }
                if let Some(h) = &app.home {
                    let _ = h.clear_all_browsing_data();
                }
                if let Some(td) = app.private_temp_dir.take() {
                    app.views.clear();
                    app.home = None;
                    app.sidebar_overlay = None;
                    app.palette = None;
                    app.popup = None;
                    app.devtools_wv = None;
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    // ping est utilisé à la place de timeout (qui échoue sans console interactive)
                    let path_str = td.to_string_lossy().replace('"', "");
                    let _ = std::process::Command::new("cmd.exe")
                        .raw_arg(format!("/C ping 127.0.0.1 -n 4 >nul & rmdir /s /q \"{path_str}\""))
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn();
                }
            } else {
                app.save_all();
            }
            *control_flow = ControlFlow::Exit;
        }
    });
}

/// Ouvre un sélecteur natif Windows (images, GIF et vidéos MP4/WebM/OGG/MOV)
/// et copie le fichier sélectionné dans `backgrounds/` sans charger tout le fichier en base64.
fn pick_bg_file(target: String, profile: PathBuf, proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        use windows::core::w;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
        use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH};
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let uninit = hr.is_ok();
            let chosen = (|| -> Option<PathBuf> {
                let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
                let specs = [
                    COMDLG_FILTERSPEC {
                        pszName: w!("Images et vidéos"),
                        pszSpec: w!("*.png;*.jpg;*.jpeg;*.gif;*.webp;*.avif;*.svg;*.mp4;*.m4v;*.webm;*.ogg;*.ogv;*.mov"),
                    },
                    COMDLG_FILTERSPEC { pszName: w!("Tous les fichiers"), pszSpec: w!("*.*") },
                ];
                let _ = dlg.SetFileTypes(&specs);
                let _ = dlg.SetOptions(FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
                dlg.Show(None).ok()?;
                let item = dlg.GetResult().ok()?;
                let pw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                let s = pw.to_string().ok();
                CoTaskMemFree(Some(pw.0 as *const _));
                s.map(PathBuf::from)
            })();
            if uninit {
                CoUninitialize();
            }
            if let Some(src) = chosen {
                let ext: String = src
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("bin")
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .take(5)
                    .collect::<String>()
                    .to_ascii_lowercase();
                let safe_target: String = target.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect();
                let file = format!("{}-{}.{}", if safe_target.is_empty() { "bg" } else { &safe_target }, session::now_secs(), ext);
                let dir = backgrounds_dir(&profile);
                if std::fs::create_dir_all(&dir).is_ok() && std::fs::copy(&src, dir.join(&file)).is_ok() {
                    let _ = proxy.send_event(UserEvent::BgPicked(target, file));
                }
            }
        }
    });
}

/// Icône embarquée dans l'exécutable par build.rs (ressource n°1, assets/ferrum.ico).
fn load_icon() -> Option<tao::window::Icon> {
    use tao::platform::windows::IconExtWindows;
    tao::window::Icon::from_resource(1, None).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_byte_ranges() {
        assert_eq!(parse_byte_range("bytes=0-15", 100), Some((0, 15)));
        assert_eq!(parse_byte_range("bytes=10-999", 100), Some((10, 99)));
        assert_eq!(parse_byte_range("bytes=-20", 100), Some((80, 99)));
        assert_eq!(parse_byte_range("bytes=50-", 100), Some((50, 99)));
        assert_eq!(parse_byte_range("bytes=100-120", 100), None);
        assert_eq!(parse_byte_range("bytes=-0", 100), None);
        assert_eq!(parse_byte_range("bytes=0-0", 0), None);
        assert_eq!(parse_byte_range("invalid", 100), None);
        assert_eq!(media_mime("clip.MP4"), "video/mp4");
        assert_eq!(media_mime("anim.webm"), "video/webm");
        assert_eq!(media_mime("loop.gif"), "image/gif");
    }
}
