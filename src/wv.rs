//! Accès bas niveau à WebView2 : évènements, filtrage réseau, z-order, mémoire.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use tao::event_loop::EventLoopProxy;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Interface, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, HWND_BOTTOM, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
};
use wry::{WebView, WebViewExtWindows};

use crate::blocker::{self, Blocker, Verdict};
use windows::Win32::UI::Shell::SHCreateMemStream;
use crate::config::AdblockConfig;
use crate::session::Id;
use crate::shortcuts::{self, Combo, Keymap};
use crate::UserEvent;

/// État partagé du bloqueur entre la boucle principale et les gestionnaires WebView2.
#[derive(Default)]
pub struct AdblockShared {
    pub blocker: RefCell<Option<Blocker>>,
    pub cfg: RefCell<AdblockConfig>,
    pub counts: RefCell<HashMap<Id, u32>>,
    pub total: RefCell<u64>,
    /// URL de la navigation principale en cours, par onglet (pour distinguer les iframes)
    pub main_nav: RefCell<HashMap<Id, String>>,
    /// Script injecté au début du document, par onglet (id WebView2)
    pub early_scripts: RefCell<HashMap<Id, String>>,
    /// Exceptions cosmétiques et `generichide` de la page courante, par onglet
    pub cosmetic: RefCell<HashMap<Id, (HashSet<String>, bool)>>,
    /// userContent.css (injecté dans toutes les pages)
    pub user_content: RefCell<String>,
}

impl AdblockShared {
    /// Script exécuté à la création du document : CSS (cosmétique + userContent) et scriptlets.
    fn early_script(&self, id: Id, url: &str) -> String {
        let mut css = self.user_content.borrow().clone();
        let mut scriptlets = String::new();
        let cfg = self.cfg.borrow();
        let web = url.starts_with("http://") || url.starts_with("https://");
        if web && cfg.enabled && !url.starts_with(crate::INTERNAL) && !blocker::is_allowlisted(&cfg, url) {
            if let Some(b) = self.blocker.borrow().as_ref() {
                let (hide, script, exceptions, generichide) = b.early_payload(url);
                if cfg.cosmetic {
                    css.push('\n');
                    css.push_str(&hide);
                }
                scriptlets = script;
                self.cosmetic.borrow_mut().insert(id, (exceptions, generichide));
            }
        } else {
            self.cosmetic.borrow_mut().insert(id, (HashSet::new(), true));
        }
        if css.trim().is_empty() && scriptlets.trim().is_empty() {
            return String::new();
        }
        let css_js = serde_json::to_string(&css).unwrap_or_else(|_| "\"\"".into());
        format!(
            "(()=>{{if(window.top!==window)return;\
             const css={css_js};\
             if(css){{const add=()=>{{const s=document.createElement('style');s.id='__ferrum_css';s.textContent=css;(document.head||document.documentElement).appendChild(s);}};\
             if(document.documentElement)add();else document.addEventListener('readystatechange',add,{{once:true}});}}\
             {scriptlets}\
             }})();"
        )
    }
}

pub fn take(p: PWSTR) -> String {
    webview2_com::take_pwstr(p)
}

fn container(wv: &WebView) -> Option<HWND> {
    let mut hwnd = HWND::default();
    unsafe { wv.controller().ParentWindow(&mut hwnd).ok()? };
    (!hwnd.is_invalid()).then_some(hwnd)
}

/// Place la WebView au premier plan (au-dessus des autres WebViews enfants).
pub fn raise(wv: &WebView) {
    if let Some(h) = container(wv) {
        unsafe {
            let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

/// Envoie la WebView à l'arrière-plan (l'interface Ferrum est dessinée derrière les pages).
pub fn lower(wv: &WebView) {
    if let Some(h) = container(wv) {
        unsafe {
            let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

/// Raccourcis : intercepte les combinaisons avant la page.
pub fn install_accelerators(wv: &WebView, keymap: Rc<RefCell<Keymap>>, proxy: EventLoopProxy<UserEvent>) {
    let controller = wv.controller();
    let mut token = 0i64;
    let _ = unsafe {
        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                let down = kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN;
                let mut vk = 0u32;
                args.VirtualKey(&mut vk)?;
                if shortcuts::track_modifier(vk, down) || !down {
                    return Ok(());
                }
                let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                let _ = args.PhysicalKeyStatus(&mut status);
                let combo = Combo { mods: shortcuts::effective_mods(status.IsMenuKeyDown.as_bool()), vk };
                if let Some(action) = keymap.borrow().lookup(combo) {
                    args.SetHandled(true)?;
                    let _ = proxy.send_event(UserEvent::Action(action.to_string()));
                }
                Ok(())
            })),
            &mut token,
        )
    };
}

/// Évènements d'un onglet : titre, URL, favicon, chargement, plein écran, audio.
pub fn install_tab_hooks(wv: &WebView, id: Id, proxy: EventLoopProxy<UserEvent>, adblock: Rc<AdblockShared>) {
    let core = wv.webview();
    let mut t = 0i64;
    unsafe {
        let p = proxy.clone();
        let _ = core.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |_, _| {
                let _ = p.send_event(UserEvent::TabState(id));
                Ok(())
            })),
            &mut t,
        );
        let p = proxy.clone();
        let _ = core.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |_, _| {
                let _ = p.send_event(UserEvent::TabState(id));
                Ok(())
            })),
            &mut t,
        );
        let p = proxy.clone();
        let _ = core.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |_, _| {
                let _ = p.send_event(UserEvent::TabState(id));
                Ok(())
            })),
            &mut t,
        );
        let p = proxy.clone();
        let ab = adblock.clone();
        let _ = core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |sender, args| {
                let mut uri = PWSTR::null();
                if let Some(a) = &args {
                    let _ = a.Uri(&mut uri);
                }
                let uri = take(uri);
                let mut redirected = BOOL::default();
                if let Some(a) = &args {
                    let _ = a.IsRedirected(&mut redirected);
                }
                if !redirected.as_bool() {
                    ab.counts.borrow_mut().insert(id, 0);
                }
                ab.main_nav.borrow_mut().insert(id, uri.clone());
                // Remplace le script de début de document par celui du nouveau site.
                if let Some(core) = sender {
                    if let Some(old) = ab.early_scripts.borrow_mut().remove(&id) {
                        let _ = core.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(old));
                    }
                    let js = ab.early_script(id, &uri);
                    if !js.is_empty() {
                        let ab2 = ab.clone();
                        let _ = core.AddScriptToExecuteOnDocumentCreated(
                            &HSTRING::from(js),
                            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, sid| {
                                ab2.early_scripts.borrow_mut().insert(id, sid);
                                Ok(())
                            })),
                        );
                    }
                }
                let _ = p.send_event(UserEvent::Loading(id, true));
                Ok(())
            })),
            &mut t,
        );
        let p = proxy.clone();
        let _ = core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                let _ = p.send_event(UserEvent::Loading(id, false));
                Ok(())
            })),
            &mut t,
        );
        let p = proxy.clone();
        let _ = core.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |wv, _| {
                let mut fs = BOOL::default();
                if let Some(wv) = wv {
                    let _ = wv.ContainsFullScreenElement(&mut fs);
                }
                let _ = p.send_event(UserEvent::Fullscreen(id, fs.as_bool()));
                Ok(())
            })),
            &mut t,
        );
        if let Ok(c15) = core.cast::<ICoreWebView2_15>() {
            let p = proxy.clone();
            let _ = c15.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |_, _| {
                    let _ = p.send_event(UserEvent::TabState(id));
                    Ok(())
                })),
                &mut t,
            );
        }
        if let Ok(c8) = core.cast::<ICoreWebView2_8>() {
            let p = proxy.clone();
            let _ = c8.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |_, _| {
                    let _ = p.send_event(UserEvent::TabState(id));
                    Ok(())
                })),
                &mut t,
            );
        }
        if let Ok(c2) = core.cast::<ICoreWebView2_2>() {
            let p = proxy.clone();
            let _ = c2.add_DOMContentLoaded(
                &DOMContentLoadedEventHandler::create(Box::new(move |_, _| {
                    let _ = p.send_event(UserEvent::DomReady(id));
                    Ok(())
                })),
                &mut t,
            );
        }
        let p = proxy.clone();
        let _ = wv.controller().add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                let _ = p.send_event(UserEvent::Focused(id));
                Ok(())
            })),
            &mut t,
        );
        let p = proxy.clone();
        let _ = core.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                let _ = p.send_event(UserEvent::Crashed(id));
                Ok(())
            })),
            &mut t,
        );
    }
}

/// Filtrage réseau : chaque requête de la page passe par le moteur adblock.
pub fn install_adblock(wv: &WebView, id: Id, shared: Rc<AdblockShared>, proxy: EventLoopProxy<UserEvent>) {
    let core = wv.webview();
    let env = wv.environment();
    unsafe {
        // On ne filtre QUE les sous-ressources « passives ». Une requête qui passe par
        // WebResourceRequested perd son corps (POST) : intercepter les documents casse les
        // formulaires et interrompt les téléchargements (« Download interrupted »), et
        // intercepter XHR/fetch casse les API en POST (ex. consentement Google).
        // Les iframes publicitaires sont bloquées via FrameNavigationStarting ; les XHR de
        // pistage sont laissés à uBlock Origin Lite (declarativeNetRequest, sans ce défaut).
        let filter = HSTRING::from("*");
        let c22 = core.cast::<ICoreWebView2_22>().ok();
        let mut ok = false;
        for ctx in FILTERED_CONTEXTS {
            ok |= match &c22 {
                Some(c22) => c22
                    .AddWebResourceRequestedFilterWithRequestSourceKinds(&filter, ctx, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)
                    .is_ok(),
                None => core.AddWebResourceRequestedFilter(&filter, ctx).is_ok(),
            };
        }
        if !ok {
            return;
        }
        install_frame_blocking(&core, id, shared.clone(), proxy.clone());
        let mut t = 0i64;
        let _ = core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
                let (Some(args), Some(sender)) = (args, sender) else { return Ok(()) };
                let cfg = shared.cfg.borrow();
                if !cfg.enabled {
                    return Ok(());
                }
                let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                args.ResourceContext(&mut ctx)?;
                let req = args.Request()?;
                let mut uri = PWSTR::null();
                req.Uri(&mut uri)?;
                let uri = take(uri);
                if !(uri.starts_with("http://") || uri.starts_with("https://") || uri.starts_with("ws")) {
                    return Ok(());
                }
                let kind = request_type(ctx);
                let mut src = PWSTR::null();
                sender.Source(&mut src)?;
                let mut src = take(src);
                // Pendant une navigation, Source() est encore l'ancienne page : on prend la nouvelle.
                if let Some(m) = shared.main_nav.borrow().get(&id) {
                    if !m.is_empty() {
                        src = m.clone();
                    }
                }
                if src.starts_with(crate::INTERNAL) || blocker::is_allowlisted(&cfg, &src) {
                    return Ok(());
                }
                let verdict = match shared.blocker.borrow().as_ref() {
                    Some(b) => b.check(&uri, &src, kind),
                    None => Verdict::Allow,
                };
                let resp = match verdict {
                    Verdict::Allow => None,
                    Verdict::Block => Some(env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?),
                    Verdict::Redirect(data) => match blocker::decode_data_url(&data) {
                        Some((mime, bytes)) => {
                            let stream = SHCreateMemStream(Some(&bytes));
                            Some(env.CreateWebResourceResponse(
                                stream.as_ref(),
                                200,
                                &HSTRING::from("OK"),
                                &HSTRING::from(format!("Content-Type: {mime}\nAccess-Control-Allow-Origin: *")),
                            )?)
                        }
                        None => Some(env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?),
                    },
                };
                if let Some(resp) = resp {
                    args.SetResponse(&resp)?;
                    *shared.counts.borrow_mut().entry(id).or_insert(0) += 1;
                    *shared.total.borrow_mut() += 1;
                    let _ = proxy.send_event(UserEvent::Blocked(id));
                }
                Ok(())
            })),
            &mut t,
        );
    }
}

const FILTERED_CONTEXTS: [COREWEBVIEW2_WEB_RESOURCE_CONTEXT; 9] = [
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
];

/// Iframes publicitaires : la navigation du cadre est annulée avant toute requête.
fn install_frame_blocking(core: &ICoreWebView2, id: Id, shared: Rc<AdblockShared>, proxy: EventLoopProxy<UserEvent>) {
    let mut t = 0i64;
    unsafe {
        let _ = core.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let cfg = shared.cfg.borrow();
                if !cfg.enabled {
                    return Ok(());
                }
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                let uri = take(uri);
                if !(uri.starts_with("http://") || uri.starts_with("https://")) {
                    return Ok(());
                }
                let src = shared.main_nav.borrow().get(&id).cloned().unwrap_or_default();
                if src.is_empty() || src.starts_with(crate::INTERNAL) || blocker::is_allowlisted(&cfg, &src) {
                    return Ok(());
                }
                let blocked = shared
                    .blocker
                    .borrow()
                    .as_ref()
                    .is_some_and(|b| !matches!(b.check(&uri, &src, "subdocument"), Verdict::Allow));
                if blocked {
                    args.SetCancel(true)?;
                    *shared.counts.borrow_mut().entry(id).or_insert(0) += 1;
                    *shared.total.borrow_mut() += 1;
                    let _ = proxy.send_event(UserEvent::Blocked(id));
                }
                Ok(())
            })),
            &mut t,
        );
    }
}

/// Type de ressource WebView2 -> type de requête adblock.
fn request_type(ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match ctx {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xmlhttprequest",
        _ => "other",
    }
}

#[derive(Default, Debug, Clone)]
pub struct Snapshot {
    pub url: String,
    pub title: String,
    pub favicon: String,
    pub can_back: bool,
    pub can_fwd: bool,
    pub audible: bool,
    pub muted: bool,
}

pub fn snapshot(wv: &WebView) -> Snapshot {
    let core = wv.webview();
    let mut s = Snapshot::default();
    unsafe {
        let mut p = PWSTR::null();
        if core.Source(&mut p).is_ok() {
            s.url = take(p);
        }
        let mut p = PWSTR::null();
        if core.DocumentTitle(&mut p).is_ok() {
            s.title = take(p);
        }
        let mut b = BOOL::default();
        let _ = core.CanGoBack(&mut b);
        s.can_back = b.as_bool();
        let mut b = BOOL::default();
        let _ = core.CanGoForward(&mut b);
        s.can_fwd = b.as_bool();
        if let Ok(c15) = core.cast::<ICoreWebView2_15>() {
            let mut p = PWSTR::null();
            if c15.FaviconUri(&mut p).is_ok() {
                s.favicon = take(p);
            }
        }
        if let Ok(c8) = core.cast::<ICoreWebView2_8>() {
            let mut b = BOOL::default();
            let _ = c8.IsDocumentPlayingAudio(&mut b);
            s.audible = b.as_bool();
            let mut b = BOOL::default();
            let _ = c8.IsMuted(&mut b);
            s.muted = b.as_bool();
        }
    }
    s
}

pub fn set_muted(wv: &WebView, muted: bool) {
    if let Ok(c8) = wv.webview().cast::<ICoreWebView2_8>() {
        let _ = unsafe { c8.SetIsMuted(muted) };
    }
}

/// Onglet caché : on demande à Chromium de réduire sa mémoire puis de suspendre le rendu.
pub fn set_low_memory(wv: &WebView, low: bool) {
    let core = wv.webview();
    unsafe {
        if let Ok(c19) = core.cast::<ICoreWebView2_19>() {
            let _ = c19.SetMemoryUsageTargetLevel(if low {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            });
        }
        if let Ok(c3) = core.cast::<ICoreWebView2_3>() {
            if low {
                let _ = c3.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            } else {
                let _ = c3.Resume();
            }
        }
    }
}

pub fn set_color_scheme(wv: &WebView, dark: bool) {
    unsafe {
        if let Ok(c13) = wv.webview().cast::<ICoreWebView2_13>() {
            if let Ok(profile) = c13.Profile() {
                let _ = profile.SetPreferredColorScheme(if dark {
                    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK
                } else {
                    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT
                });
            }
        }
    }
}

pub fn hard_reload(wv: &WebView) {
    unsafe {
        // Contourne le cache via le protocole DevTools
        let _ = wv.webview().CallDevToolsProtocolMethod(
            &HSTRING::from("Page.reload"),
            &HSTRING::from("{\"ignoreCache\":true}"),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        );
    }
}

/// Version de Chromium embarquée (pour télécharger des CRX compatibles).
pub fn browser_version(wv: &WebView) -> String {
    let mut p = PWSTR::null();
    unsafe {
        if wv.environment().BrowserVersionString(&mut p).is_ok() {
            let v = take(p);
            return v.split_whitespace().next().unwrap_or("130.0.0.0").to_string();
        }
    }
    "130.0.0.0".into()
}

/// Récupère l'identifiant cible CDP (`targetId`) d'une WebView pour y attacher les DevTools intégrés.
pub fn get_target_id(wv: &WebView, done: impl FnOnce(Option<String>) + 'static) {
    let mut done = Some(done);
    let res = unsafe {
        wv.webview().CallDevToolsProtocolMethod(
            &HSTRING::from("Target.getTargetInfo"),
            &HSTRING::from("{}"),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, json| {
                let id = if hr.is_ok() {
                    serde_json::from_str::<serde_json::Value>(&json)
                        .ok()
                        .and_then(|v| v["targetInfo"]["targetId"].as_str().map(String::from))
                } else {
                    None
                };
                if let Some(d) = done.take() {
                    d(id);
                }
                Ok(())
            })),
        )
    };
    if res.is_err() {
        // CallDevToolsProtocolMethod refused synchronously
    }
}
