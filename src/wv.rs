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

use serde::Serialize;

/// Entrée détaillée d'un élément bloqué (moteur natif ou extension Chrome).
#[derive(Clone, Debug, Serialize)]
pub struct BlockedEntry {
    pub url: String,
    pub domain: String,
    pub kind: String,
    pub rule: String,
    pub source: String,
    pub redirected: bool,
    pub by_extension: bool,
    pub count: u32,
}

/// État partagé du bloqueur entre la boucle principale et les gestionnaires WebView2.
#[derive(Default)]
pub struct AdblockShared {
    pub blocker: RefCell<Option<Blocker>>,
    pub cfg: RefCell<AdblockConfig>,
    pub counts: RefCell<HashMap<Id, u32>>,
    pub total: RefCell<u64>,
    /// Détail des éléments bloqués par onglet (plafonné à 200 entrées uniques)
    pub blocked_items: RefCell<HashMap<Id, Vec<BlockedEntry>>>,
    /// URLs déjà bloquées par le moteur natif (pour éviter les doublons avec l'observateur CDP)
    pub blocked_urls: RefCell<HashMap<Id, HashSet<String>>>,
    /// Extensions actives connues pour bloquer des requêtes : (id, nom)
    pub ext_blockers: RefCell<Vec<(String, String)>>,
    /// URL de la navigation principale en cours, par onglet (pour distinguer les iframes)
    pub main_nav: RefCell<HashMap<Id, String>>,
    /// Script injecté au début du document, par onglet (id WebView2)
    pub early_scripts: RefCell<HashMap<Id, String>>,
    /// Exceptions cosmétiques et `generichide` de la page courante, par onglet
    pub cosmetic: RefCell<HashMap<Id, (HashSet<String>, bool)>>,
    /// userContent.css (injecté dans toutes les pages)
    pub user_content: RefCell<String>,
    /// CSS scrollbar optionnel (injecté dans les pages web quand `theme.scrollbar_web` est actif)
    pub scrollbar_css: RefCell<String>,
}

impl AdblockShared {
    pub fn record_blocked(&self, id: Id, entry: BlockedEntry) {
        self.blocked_urls.borrow_mut().entry(id).or_default().insert(entry.url.clone());
        let mut map = self.blocked_items.borrow_mut();
        let list = map.entry(id).or_default();
        if let Some(ex) = list.iter_mut().find(|e| {
            e.domain == entry.domain
                && e.kind == entry.kind
                && e.rule == entry.rule
                && e.source == entry.source
                && e.by_extension == entry.by_extension
        }) {
            ex.count += 1;
            return;
        }
        if list.len() < 200 {
            list.push(entry);
        }
    }

    pub fn clear_tab(&self, id: Id) {
        self.counts.borrow_mut().insert(id, 0);
        self.blocked_items.borrow_mut().remove(&id);
        self.blocked_urls.borrow_mut().remove(&id);
    }

    /// Script exécuté à la création du document : CSS (cosmétique + userContent) et scriptlets.
    fn early_script(&self, id: Id, url: &str) -> String {
        let mut css = self.user_content.borrow().clone();
        let mut scriptlets = String::new();
        let cfg = self.cfg.borrow();
        let web = url.starts_with("http://") || url.starts_with("https://");
        if web {
            let sb = self.scrollbar_css.borrow();
            if !sb.trim().is_empty() {
                css.push('\n');
                css.push_str(&sb);
            }
        }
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

/// Découpe une WebView enfant avec des coins arrondis natifs GDI (`SetWindowRgn`).
/// Quand `round_top` vaut `false`, seuls les coins inférieurs sont arrondis (la barre d'outils gère le haut).
pub fn set_rounded_corners(wv: &WebView, radius_px: i32, round_top: bool) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, RGN_OR};
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

    let Some(hwnd) = container(wv) else { return };
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_err() {
            return;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if radius_px <= 0 || w <= 0 || h <= 0 {
            let _ = SetWindowRgn(hwnd, None, true);
            return;
        }
        let r = radius_px.min(w / 2).min(h / 2);
        let d = r * 2;
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, d, d);
        if rgn.is_invalid() {
            return;
        }
        if !round_top {
            let top = CreateRectRgn(0, 0, w, r.min(h));
            if !top.is_invalid() {
                let _ = CombineRgn(Some(rgn), Some(rgn), Some(top), RGN_OR);
                let _ = DeleteObject(top.into());
            }
        }
        if SetWindowRgn(hwnd, Some(rgn), true) == 0 {
            let _ = DeleteObject(rgn.into());
        }
    }
}

/// Active ou désactive le fond Acrylic (flou d'arrière-plan natif Windows) sur une fenêtre
/// popup sans bordure transparente (`palette_win`).
/// - Ne pose jamais de `SetWindowRgn` GDI (cela casse la composition Acrylic sur Windows 11).
/// - `blur == true` : conserve le blur-behind régional vide de `tao`, applique les coins arrondis
///   natifs DWM et active `ACCENT_ENABLE_ACRYLICBLURBEHIND`.
/// - `blur == false` : désactive l'acrylique et rétablit la transparence par pixel nette (sans flou),
///   avec `border-radius` CSS anti-aliasé.
/// Retire uniquement `WS_SYSMENU` (sans ajouter `WS_POPUP`) pour empêcher Windows 11 de dessiner
/// un bouton de fermeture fantôme lorsque `DWMSBT_TRANSIENTWINDOW` (Acrylic) est actif.
pub fn strip_sysmenu(hwnd: HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_SYSMENU,
    };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        if (style & WS_SYSMENU.0 as isize) != 0 {
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_SYSMENU.0 as isize));
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

pub fn set_window_backdrop(hwnd: HWND, blur: bool, dark: bool, radius_px: i32) {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use windows::Win32::Graphics::Dwm::{
        DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL,
        DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
    };
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn, HRGN};
    use windows::Win32::UI::Controls::MARGINS;

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }
    #[repr(C)]
    struct WindowCompositionAttribData {
        attrib: u32,
        pv_data: *mut c_void,
        cb_data: usize,
    }
    type SwcaFn = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    }

    static SWCA: OnceLock<Option<SwcaFn>> = OnceLock::new();
    let swca = *SWCA.get_or_init(|| unsafe {
        let mod_name: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let hmod = GetModuleHandleW(mod_name.as_ptr());
        if hmod.is_null() {
            return None;
        }
        let proc = GetProcAddress(hmod, b"SetWindowCompositionAttribute\0".as_ptr());
        if proc.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*mut c_void, SwcaFn>(proc))
        }
    });

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_DISABLED: u32 = 0;

    unsafe {
        let _ = SetWindowRgn(hwnd, None, true);
        if let Some(f) = swca {
            let mut policy = AccentPolicy {
                accent_state: ACCENT_DISABLED,
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            };
            let mut data = WindowCompositionAttribData {
                attrib: WCA_ACCENT_POLICY,
                pv_data: (&mut policy as *mut AccentPolicy).cast(),
                cb_data: std::mem::size_of::<AccentPolicy>(),
            };
            let _ = f(hwnd, &mut data);
        }

        if blur {
            strip_sysmenu(hwnd);
            let bb = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE,
                fEnable: false.into(),
                hRgnBlur: HRGN::default(),
                fTransitionOnMaximized: false.into(),
            };
            let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
            let dark_val: i32 = if dark { 1 } else { 0 };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_val as *const _ as _,
                std::mem::size_of_val(&dark_val) as u32,
            );
            let pref = if radius_px <= 0 {
                DWMWCP_DONOTROUND
            } else if radius_px <= 6 {
                DWMWCP_ROUNDSMALL
            } else {
                DWMWCP_ROUND
            };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as _,
                std::mem::size_of_val(&pref) as u32,
            );
            let backdrop = DWMSBT_TRANSIENTWINDOW;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop as *const _ as _,
                std::mem::size_of_val(&backdrop) as u32,
            );
        } else {
            let backdrop = DWMSBT_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop as *const _ as _,
                std::mem::size_of_val(&backdrop) as u32,
            );
            let margins = MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 0,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
            let pref = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as _,
                std::mem::size_of_val(&pref) as u32,
            );
            let region = CreateRectRgn(0, 0, -1, -1);
            let bb = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                fEnable: true.into(),
                hRgnBlur: region,
                fTransitionOnMaximized: false.into(),
            };
            let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
            let _ = DeleteObject(region.into());
        }
    }
}

/// Indique si les animations d'interface sont activées dans les paramètres Windows.
pub fn animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut on: i32 = 1;
    unsafe {
        if SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
        {
            return on != 0;
        }
    }
    true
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
                    ab.clear_tab(id);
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
                if src.starts_with(crate::INTERNAL) || blocker::is_allowlisted(&cfg, &src) || blocker::is_item_allowed(&cfg, &src, &uri, kind) {
                    return Ok(());
                }
                let res = match shared.blocker.borrow().as_ref() {
                    Some(b) => b.check(&uri, &src, kind),
                    None => blocker::CheckResult { verdict: Verdict::Allow, rule: String::new(), source: String::new() },
                };
                let mut redirected = false;
                let resp = match res.verdict {
                    Verdict::Allow => None,
                    Verdict::Block => Some(env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?),
                    Verdict::Redirect(data) => {
                        redirected = true;
                        match blocker::decode_data_url(&data) {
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
                        }
                    }
                };
                if let Some(resp) = resp {
                    args.SetResponse(&resp)?;
                    let domain = blocker::host_of(&uri);
                    shared.record_blocked(
                        id,
                        BlockedEntry {
                            url: uri,
                            domain,
                            kind: kind.into(),
                            rule: res.rule,
                            source: res.source,
                            redirected,
                            by_extension: false,
                            count: 1,
                        },
                    );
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
                if src.is_empty()
                    || src.starts_with(crate::INTERNAL)
                    || blocker::is_allowlisted(&cfg, &src)
                    || blocker::is_item_allowed(&cfg, &src, &uri, "subdocument")
                {
                    return Ok(());
                }
                let res = shared.blocker.borrow().as_ref().map(|b| b.check(&uri, &src, "subdocument"));
                if let Some(res) = res.filter(|r| !matches!(r.verdict, Verdict::Allow)) {
                    args.SetCancel(true)?;
                    let domain = blocker::host_of(&uri);
                    shared.record_blocked(
                        id,
                        BlockedEntry {
                            url: uri,
                            domain,
                            kind: "subdocument".into(),
                            rule: res.rule,
                            source: res.source,
                            redirected: false,
                            by_extension: false,
                            count: 1,
                        },
                    );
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

/// Demande à Windows de libérer les pages mémoire privées inutilisées de `ferrum.exe`.
pub fn trim_working_set() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Énumère les familles de polices installées (système + utilisateur Windows).
pub fn installed_fonts() -> Vec<String> {
    use std::collections::BTreeSet;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Graphics::Gdi::{EnumFontFamiliesExW, GetDC, ReleaseDC, DEFAULT_CHARSET, LOGFONTW, TEXTMETRICW};

    unsafe extern "system" fn cb(lf: *const LOGFONTW, _tm: *const TEXTMETRICW, _ft: u32, lparam: LPARAM) -> i32 {
        unsafe {
            let set = &mut *(lparam.0 as *mut BTreeSet<String>);
            let name_u16 = &(*lf).lfFaceName;
            let len = name_u16.iter().position(|&c| c == 0).unwrap_or(name_u16.len());
            let name = String::from_utf16_lossy(&name_u16[..len]).trim().to_string();
            if !name.is_empty() && !name.starts_with('@') {
                set.insert(name);
            }
        }
        1
    }

    let mut set = BTreeSet::new();
    unsafe {
        let hdc = GetDC(None);
        if !hdc.is_invalid() {
            let mut lf = LOGFONTW::default();
            lf.lfCharSet = DEFAULT_CHARSET;
            let _ = EnumFontFamiliesExW(hdc, &lf, Some(cb), LPARAM(&mut set as *mut _ as isize), 0);
            let _ = ReleaseDC(None, hdc);
        }
    }
    let mut fonts: Vec<String> = set.into_iter().collect();
    fonts.sort_by_key(|f| f.to_ascii_lowercase());
    fonts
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

/// Observateur réseau CDP : détecte les requêtes bloquées par les extensions Chrome MV3
/// (`net::ERR_BLOCKED_BY_CLIENT`, ex. uBlock Origin Lite / Privacy Badger) afin de les afficher
/// dans le panneau de transparence du bloqueur.
pub fn install_network_observer(wv: &WebView, id: Id, shared: Rc<AdblockShared>, proxy: EventLoopProxy<UserEvent>) {
    let core = wv.webview();
    let reqs: Rc<RefCell<HashMap<String, (String, String)>>> = Rc::new(RefCell::new(HashMap::new()));
    unsafe {
        let _ = core.CallDevToolsProtocolMethod(
            &HSTRING::from("Network.enable"),
            &HSTRING::from("{\"maxTotalBufferSize\":0,\"maxResourceBufferSize\":0}"),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        );
        if let Ok(recv) = core.GetDevToolsProtocolEventReceiver(&HSTRING::from("Network.requestWillBeSent")) {
            let mut t = 0i64;
            let reqs_c = reqs.clone();
            let _ = recv.add_DevToolsProtocolEventReceived(
                &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut p = PWSTR::null();
                    if args.ParameterObjectAsJson(&mut p).is_err() {
                        return Ok(());
                    }
                    let json = take(p);
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) {
                        if let (Some(rid), Some(url)) = (v["requestId"].as_str(), v["request"]["url"].as_str()) {
                            let kind = v["type"].as_str().unwrap_or("other").to_ascii_lowercase();
                            let mut m = reqs_c.borrow_mut();
                            if m.len() > 1000 {
                                m.clear();
                            }
                            m.insert(rid.to_string(), (url.to_string(), kind));
                        }
                    }
                    Ok(())
                })),
                &mut t,
            );
        }
        if let Ok(recv) = core.GetDevToolsProtocolEventReceiver(&HSTRING::from("Network.loadingFailed")) {
            let mut t = 0i64;
            let _ = recv.add_DevToolsProtocolEventReceived(
                &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut p = PWSTR::null();
                    if args.ParameterObjectAsJson(&mut p).is_err() {
                        return Ok(());
                    }
                    let json = take(p);
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) {
                        let err = v["errorText"].as_str().unwrap_or("");
                        let rid = v["requestId"].as_str().unwrap_or("");
                        let req_info = reqs.borrow_mut().remove(rid);
                        if err.contains("ERR_BLOCKED_BY_CLIENT") {
                            if let Some((url, kind)) = req_info {
                                if url.starts_with(crate::INTERNAL) || !(url.starts_with("http://") || url.starts_with("https://")) {
                                    return Ok(());
                                }
                                let already = shared.blocked_urls.borrow().get(&id).is_some_and(|s| s.contains(&url));
                                if !already {
                                    let ext_names: Vec<String> = shared.ext_blockers.borrow().iter().map(|(_, n)| n.clone()).collect();
                                    let source = if ext_names.is_empty() {
                                        "Extension Chrome".into()
                                    } else {
                                        ext_names.join(" / ")
                                    };
                                    let domain = blocker::host_of(&url);
                                    shared.record_blocked(
                                        id,
                                        BlockedEntry {
                                            url,
                                            domain,
                                            kind,
                                            rule: "ERR_BLOCKED_BY_CLIENT".into(),
                                            source,
                                            redirected: false,
                                            by_extension: true,
                                            count: 1,
                                        },
                                    );
                                    *shared.counts.borrow_mut().entry(id).or_insert(0) += 1;
                                    *shared.total.borrow_mut() += 1;
                                    let _ = proxy.send_event(UserEvent::Blocked(id));
                                }
                            }
                        }
                    }
                    Ok(())
                })),
                &mut t,
            );
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_system_fonts() {
        let fonts = installed_fonts();
        assert!(!fonts.is_empty(), "expected at least one installed system font");
        assert!(fonts.iter().all(|f| !f.is_empty() && !f.starts_with('@')));
    }
}
