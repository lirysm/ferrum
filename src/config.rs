//! Configuration utilisateur : thème, comportement, raccourcis, adblock.
//! Tout est sérialisé dans `config.json` du profil et modifiable à chaud
//! depuis `ferrum://settings` ou directement dans le fichier.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const CONFIG_VERSION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    /// "dark" | "light" — utilisé pour le thème natif de WebView2 (scrollbars, formulaires…)
    pub mode: String,
    pub accent: String,
    pub bg: String,
    /// Image ou dégradé derrière l'interface (valeur CSS `background-image`, vide = aucun)
    pub bg_image: String,
    pub surface: String,
    pub surface_hover: String,
    pub text: String,
    pub text_muted: String,
    pub border: String,
    pub font_family: String,
    pub font_size: f64,
    /// Rayon des coins (px)
    pub radius: f64,
    /// Espace entre les panneaux et autour du contenu (px)
    pub gap: f64,
    pub sidebar_width: f64,
    /// "left" | "right"
    pub sidebar_position: String,
    pub toolbar_height: f64,
    pub tab_height: f64,
    /// "fill" (fond plein) | "bar" (trait à gauche) | "outline"
    pub tab_style: String,
    /// "flat" (même fond que la fenêtre) | "card" (fond de surface)
    pub sidebar_style: String,
    /// Bordure des panneaux (px, 0 = aucune)
    pub pane_border: f64,
    /// Personnalisation de la barre de défilement
    pub scrollbar_width: f64,
    pub scrollbar_radius: f64,
    /// Couleur du curseur (hex, vide = auto selon le texte du thème)
    pub scrollbar_color: String,
    /// Opacité du curseur (0.05..=1.0)
    pub scrollbar_opacity: f64,
    /// Couleur du rail (hex, vide = transparent)
    pub scrollbar_track: String,
    /// Appliquer aussi la barre de défilement personnalisée aux sites web
    pub scrollbar_web: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            name: "Graphite".into(),
            mode: "dark".into(),
            accent: "#7ea6e0".into(),
            bg: "#141414".into(),
            bg_image: String::new(),
            surface: "#1d1d1d".into(),
            surface_hover: "#262626".into(),
            text: "#e4e4e4".into(),
            text_muted: "#8a8a8a".into(),
            border: "#2a2a2a".into(),
            font_family: "\"Segoe UI Variable Text\", \"Segoe UI\", system-ui, sans-serif".into(),
            font_size: 13.0,
            radius: 7.0,
            gap: 6.0,
            sidebar_width: 248.0,
            sidebar_position: "left".into(),
            toolbar_height: 36.0,
            tab_height: 32.0,
            tab_style: "fill".into(),
            sidebar_style: "flat".into(),
            pane_border: 1.0,
            scrollbar_width: 8.0,
            scrollbar_radius: 8.0,
            scrollbar_color: String::new(),
            scrollbar_opacity: 0.22,
            scrollbar_track: String::new(),
            scrollbar_web: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct SiteException {
    pub page_host: String,
    pub domain: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AdblockConfig {
    pub enabled: bool,
    /// URLs des listes de filtres (format ABP/uBO ou hosts)
    pub lists: Vec<String>,
    /// Règles perso, une par ligne
    pub custom_rules: String,
    /// Domaines sur lesquels le bloqueur est désactivé
    pub allowlist: Vec<String>,
    /// Exceptions granulaires par élément (page + domaine bloqué + type éventuel)
    #[serde(default)]
    pub exceptions: Vec<SiteException>,
    pub cosmetic: bool,
    pub update_interval_hours: u64,
}

impl Default for AdblockConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            lists: vec![
                "https://easylist.to/easylist/easylist.txt".into(),
                "https://easylist.to/easylist/easyprivacy.txt".into(),
                "https://ublockorigin.github.io/uAssets/filters/filters.txt".into(),
                "https://ublockorigin.github.io/uAssets/filters/privacy.txt".into(),
                "https://ublockorigin.github.io/uAssets/filters/badware.txt".into(),
                "https://ublockorigin.github.io/uAssets/filters/unbreak.txt".into(),
                "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt".into(),
                "https://easylist-downloads.adblockplus.org/liste_fr.txt".into(),
                "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=0&mimetype=plaintext".into(),
            ],
            custom_rules: String::new(),
            allowlist: vec![],
            exceptions: vec![],
            cosmetic: true,
            update_interval_hours: 48,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SpeedDial {
    pub title: String,
    pub url: String,
}

pub fn default_element_order() -> Vec<String> {
    vec!["hero".into(), "search".into(), "dial".into(), "widgets".into()]
}

pub fn default_widget_order() -> Vec<String> {
    vec!["calendar".into(), "media".into(), "stats".into(), "notes".into(), "custom".into()]
}

fn normalize_order(input: &[String], defaults: &[&str]) -> Vec<String> {
    let mut out = Vec::with_capacity(defaults.len());
    for item in input {
        if defaults.contains(&item.as_str()) && !out.iter().any(|x: &String| x == item) {
            out.push(item.clone());
        }
    }
    for &d in defaults {
        if !out.iter().any(|x| x == d) {
            out.push(d.to_string());
        }
    }
    out
}

/// Page de nouvel onglet.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NewTabConfig {
    /// Image de fond : URL, `ferrum://localhost/bg/…`, ou valeur CSS (dégradé). Vide = couleur du thème.
    pub background: String,
    /// Assombrissement de l'image (0..0.9)
    pub dim: f64,
    /// Flou de l'image (px)
    pub blur: f64,
    pub show_clock: bool,
    /// "digital" | "analog" | "both"
    pub clock_style: String,
    /// Aiguille des secondes fluide (horloge analogique)
    pub clock_smooth: bool,
    pub clock_24h: bool,
    pub clock_seconds: bool,
    pub clock_size: f64,
    pub show_date: bool,
    pub show_calendar: bool,
    pub show_media: bool,
    pub show_stats: bool,
    pub show_notes: bool,
    pub notes_title: String,
    pub notes_content: String,
    pub show_custom_widget: bool,
    /// Conservé pour rétrocompatibilité (v0.2.2)
    pub custom_widget_mode: String,
    pub custom_widget_title: String,
    /// Conservé pour rétrocompatibilité (v0.2.2)
    pub custom_widget_notes: String,
    pub custom_widget_html: String,
    pub custom_widget_height: f64,
    pub show_search: bool,
    pub show_dial: bool,
    pub greeting: String,
    /// "top" | "center" | "bottom"
    pub align: String,
    /// "left" | "center" | "right"
    pub align_x: String,
    pub max_width: f64,
    pub element_order: Vec<String>,
    pub widget_order: Vec<String>,
    /// 0 = auto, 1..=4 = nombre fixe de colonnes
    pub widget_cols: u32,
}

impl Default for NewTabConfig {
    fn default() -> Self {
        Self {
            background: String::new(),
            dim: 0.35,
            blur: 0.0,
            show_clock: true,
            clock_style: "digital".into(),
            clock_smooth: true,
            clock_24h: true,
            clock_seconds: false,
            clock_size: 64.0,
            show_date: true,
            show_calendar: false,
            show_media: false,
            show_stats: false,
            show_notes: false,
            notes_title: String::new(),
            notes_content: String::new(),
            show_custom_widget: false,
            custom_widget_mode: "html".into(),
            custom_widget_title: String::new(),
            custom_widget_notes: String::new(),
            custom_widget_html: String::new(),
            custom_widget_height: 160.0,
            show_search: true,
            show_dial: true,
            greeting: String::new(),
            align: "center".into(),
            align_x: "center".into(),
            max_width: 960.0,
            element_order: default_element_order(),
            widget_order: default_widget_order(),
            widget_cols: 0,
        }
    }
}

/// Personnalisation de la popup de recherche (`Ctrl+T` / `Ctrl+L` / `Ctrl+K`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PaletteConfig {
    /// "top" | "upper" | "center"
    pub position: String,
    pub width: f64,
    pub max_height: f64,
    pub radius: f64,
    pub font_size: f64,
    pub compact: bool,
    pub bg: String,
    /// Fond translucide (nécessite une fenêtre transparente dédiée)
    pub transparent: bool,
    /// Opacité du fond en mode transparent (0.08..=1.0)
    pub bg_opacity: f64,
    /// Flou d'arrière-plan natif Windows (Acrylic) quand `transparent` est actif
    pub blur: bool,
    pub border_color: String,
    pub border_width: f64,
    pub accent: String,
    pub text_color: String,
    pub icon_color: String,
    pub url_color: String,
    pub url_size: f64,
    /// Séparateur entre titre et URL (ex. "—", "·", "|", vide = aucun)
    pub url_separator: String,
    /// "inline" | "below"
    pub url_layout: String,
    pub placeholder: String,
    /// Affiche le badge de mode à droite (« Nouvel onglet », « Commandes »…)
    pub show_mode_badge: bool,
    pub show_search_icon: bool,
    pub show_group_headers: bool,
    pub show_icons: bool,
    pub show_urls: bool,
    pub show_hints: bool,
    pub show_tabs: bool,
    pub show_bookmarks: bool,
    pub show_history: bool,
    pub show_commands: bool,
}

impl Default for PaletteConfig {
    fn default() -> Self {
        Self {
            position: "upper".into(),
            width: 720.0,
            max_height: 480.0,
            radius: 10.0,
            font_size: 15.0,
            compact: false,
            bg: String::new(),
            transparent: false,
            bg_opacity: 0.78,
            blur: true,
            border_color: String::new(),
            border_width: 1.0,
            accent: String::new(),
            text_color: String::new(),
            icon_color: String::new(),
            url_color: String::new(),
            url_size: 12.0,
            url_separator: "—".into(),
            url_layout: "inline".into(),
            placeholder: String::new(),
            show_mode_badge: false,
            show_search_icon: true,
            show_group_headers: true,
            show_icons: true,
            show_urls: true,
            show_hints: true,
            show_tabs: true,
            show_bookmarks: true,
            show_history: true,
            show_commands: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(default)]
    pub version: u32,
    pub theme: Theme,
    pub search_url: String,
    pub search_name: String,
    /// Langue de l'interface : "auto" (système) | "fr" | "en" | code communautaire
    pub language: String,
    pub restore_session: bool,
    /// Décharge les onglets non affichés après N minutes (0 = jamais)
    pub sleep_after_minutes: u64,
    /// Réduit l'empreinte mémoire des onglets cachés (MemoryUsageTargetLevel LOW + TrySuspend)
    pub low_memory_hidden_tabs: bool,
    /// Masque la barre d'outils de chaque panneau (mode compact)
    pub compact: bool,
    /// "full" | "icons" | "hidden"
    pub sidebar_mode: String,
    /// "cols" | "rows" | "grid" | "main"
    pub split_layout: String,
    pub new_tab_url: String,
    pub newtab: NewTabConfig,
    pub palette: PaletteConfig,
    pub speed_dial: Vec<SpeedDial>,
    /// Image de fond de la page des paramètres (même format que `newtab.background`)
    pub settings_background: String,
    pub settings_dim: f64,
    pub settings_blur: f64,
    /// Utiliser le même fond (et dim/blur) pour les paramètres et l'accueil
    pub settings_same_background: bool,
    /// Raccorder visuellement le fond entre la barre d'onglets et l'accueil/les paramètres
    pub link_sidebar_background: bool,
    /// Quand la barre est masquée, la superposer au-dessus de la page au survol (sinon décaler la page)
    pub sidebar_hover_overlay: bool,
    pub user_agent: String,
    pub smooth_scrolling: bool,
    pub force_dark_pages: bool,
    /// "auto" | "low_power" | "high_performance"
    pub gpu_preference: String,
    /// Vérifier automatiquement les mises à jour au démarrage
    pub check_updates: bool,
    /// Version ignorée par l'utilisateur pour ne plus afficher le bandeau
    pub dismissed_update_version: String,
    /// Afficher la barre de favoris
    pub show_bookmarks_bar: bool,
    /// Position des DevTools intégrés : "bottom" | "right"
    pub devtools_dock: String,
    /// Part de la fenêtre occupée par les DevTools (0.15..0.75)
    pub devtools_size: f64,
    pub extra_browser_args: String,
    pub adblock: AdblockConfig,
    /// action -> liste de raccourcis (ex. "Ctrl+Shift+T")
    pub keybindings: BTreeMap<String, Vec<String>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            theme: Theme::default(),
            search_url: "https://duckduckgo.com/?q=%s".into(),
            search_name: "DuckDuckGo".into(),
            language: "auto".into(),
            restore_session: true,
            sleep_after_minutes: 30,
            low_memory_hidden_tabs: true,
            compact: false,
            sidebar_mode: "full".into(),
            split_layout: "cols".into(),
            new_tab_url: "ferrum://newtab".into(),
            newtab: NewTabConfig::default(),
            palette: PaletteConfig::default(),
            speed_dial: vec![
                SpeedDial { title: "YouTube".into(), url: "https://www.youtube.com".into() },
                SpeedDial { title: "GitHub".into(), url: "https://github.com".into() },
                SpeedDial { title: "Wikipédia".into(), url: "https://fr.wikipedia.org".into() },
                SpeedDial { title: "Reddit".into(), url: "https://www.reddit.com".into() },
            ],
            settings_background: String::new(),
            settings_dim: 0.5,
            settings_blur: 0.0,
            settings_same_background: true,
            link_sidebar_background: false,
            sidebar_hover_overlay: true,
            user_agent: String::new(),
            smooth_scrolling: true,
            force_dark_pages: false,
            gpu_preference: "auto".into(),
            check_updates: true,
            dismissed_update_version: String::new(),
            show_bookmarks_bar: false,
            devtools_dock: "bottom".into(),
            devtools_size: 0.38,
            extra_browser_args: String::new(),
            adblock: AdblockConfig::default(),
            keybindings: default_keybindings(),
        }
    }
}

/// Toutes les actions disponibles : (id, libellé, raccourcis par défaut)
pub const ACTIONS: &[(&str, &str, &[&str])] = &[
    ("palette", "Barre d'adresse", &["Ctrl+L", "Alt+D", "F6"]),
    ("new_tab", "Nouvel onglet", &["Ctrl+T"]),
    ("command_palette", "Commandes", &["Ctrl+K", "Ctrl+Shift+P"]),
    ("close_tab", "Fermer l'onglet", &["Ctrl+W", "Ctrl+F4"]),
    ("reopen_closed", "Rouvrir l'onglet fermé", &["Ctrl+Shift+T"]),
    ("next_tab", "Onglet suivant", &["Ctrl+Tab", "Ctrl+PageDown"]),
    ("prev_tab", "Onglet précédent", &["Ctrl+Shift+Tab", "Ctrl+PageUp"]),
    ("duplicate_tab", "Dupliquer l'onglet", &["Ctrl+Shift+D"]),
    ("pin_tab", "Épingler / désépingler", &["Ctrl+Alt+P"]),
    ("copy_url", "Copier l'adresse", &["Ctrl+Shift+C"]),
    ("reload", "Recharger", &["Ctrl+R", "F5"]),
    ("hard_reload", "Recharger sans le cache", &["Ctrl+Shift+R", "Ctrl+F5"]),
    ("back", "Page précédente", &["Alt+Left", "BrowserBack"]),
    ("forward", "Page suivante", &["Alt+Right", "BrowserForward"]),
    ("home", "Page d'accueil", &["Alt+Home"]),
    ("split_new", "Nouveau panneau", &["Ctrl+Alt+S"]),
    ("split_close", "Fermer le panneau", &["Ctrl+Alt+W"]),
    ("split_unsplit", "Un seul panneau", &["Ctrl+Alt+U"]),
    ("pane_next", "Panneau suivant", &["Ctrl+Alt+Right"]),
    ("pane_prev", "Panneau précédent", &["Ctrl+Alt+Left"]),
    ("cycle_layout", "Disposition suivante", &["Ctrl+Alt+L"]),
    ("toggle_sidebar", "Barre latérale : complète / icônes / masquée", &["Ctrl+B"]),
    ("sidebar_hide", "Masquer / afficher la barre latérale", &["Ctrl+Shift+B"]),
    ("toggle_compact", "Mode compact", &["Ctrl+Alt+C"]),
    ("new_folder", "Nouveau dossier", &["Ctrl+Alt+N"]),
    ("new_private_window", "Nouvelle fenêtre privée", &["Ctrl+Shift+N"]),
    ("bookmark_tab", "Ajouter aux favoris", &["Ctrl+D"]),
    ("bookmarks", "Favoris", &["Ctrl+Shift+O"]),
    ("toggle_bookmarks_bar", "Afficher / masquer la barre de favoris", &["Ctrl+Alt+F"]),
    ("history", "Historique", &["Ctrl+H"]),
    ("toggle_adblock_site", "Bloqueur sur ce site", &["Ctrl+Alt+B"]),
    ("extensions", "Extensions", &["Ctrl+Shift+E"]),
    ("settings", "Paramètres", &["Ctrl+Comma"]),
    ("devtools", "Outils de développement", &["F12", "Ctrl+Shift+I"]),
    ("fullscreen", "Plein écran", &["F11"]),
    ("tab_1", "Onglet 1", &["Ctrl+1"]),
    ("tab_2", "Onglet 2", &["Ctrl+2"]),
    ("tab_3", "Onglet 3", &["Ctrl+3"]),
    ("tab_4", "Onglet 4", &["Ctrl+4"]),
    ("tab_5", "Onglet 5", &["Ctrl+5"]),
    ("tab_6", "Onglet 6", &["Ctrl+6"]),
    ("tab_7", "Onglet 7", &["Ctrl+7"]),
    ("tab_8", "Onglet 8", &["Ctrl+8"]),
    ("tab_last", "Dernier onglet", &["Ctrl+9"]),
    ("sleep_tab", "Endormir l'onglet", &["Ctrl+Alt+Z"]),
    ("quit", "Quitter", &["Ctrl+Q"]),
];

pub fn default_keybindings() -> BTreeMap<String, Vec<String>> {
    ACTIONS
        .iter()
        .map(|(id, _, keys)| (id.to_string(), keys.iter().map(|k| k.to_string()).collect()))
        .collect()
}

impl Config {
    pub fn path(profile: &Path) -> PathBuf {
        profile.join("config.json")
    }

    pub fn load(profile: &Path) -> Self {
        let raw: Option<serde_json::Value> = std::fs::read_to_string(Self::path(profile))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        let mut cfg: Config = raw.clone().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        if let Some(raw) = raw {
            if cfg.version < 2 {
                // v1 -> v2 : nouveau thème par défaut, barre « masquée » au lieu de « repliée »
                let width = cfg.theme.sidebar_width;
                let side = cfg.theme.sidebar_position.clone();
                cfg.theme = Theme { sidebar_width: width, sidebar_position: side, ..Theme::default() };
                if raw["sidebar_collapsed"].as_bool() == Some(true) {
                    cfg.sidebar_mode = "hidden".into();
                }
                cfg.version = CONFIG_VERSION;
            }
        }
        if !matches!(cfg.sidebar_mode.as_str(), "full" | "icons" | "hidden") {
            cfg.sidebar_mode = "full".into();
        }
        // Migration douce des anciennes notes v0.2.2 -> bloc-notes indépendant du widget HTML.
        if !cfg.newtab.custom_widget_notes.is_empty() && cfg.newtab.notes_content.is_empty() {
            cfg.newtab.notes_content = cfg.newtab.custom_widget_notes.clone();
        }
        if cfg.newtab.show_custom_widget
            && cfg.newtab.custom_widget_mode == "notes"
            && !cfg.newtab.show_notes
            && cfg.newtab.custom_widget_html.trim().is_empty()
        {
            cfg.newtab.show_notes = true;
            cfg.newtab.show_custom_widget = false;
            cfg.newtab.custom_widget_mode = "html".into();
            if cfg.newtab.notes_title.is_empty() && !cfg.newtab.custom_widget_title.is_empty() {
                cfg.newtab.notes_title = cfg.newtab.custom_widget_title.clone();
            }
        }
        cfg.newtab.element_order = normalize_order(&cfg.newtab.element_order, &["hero", "search", "dial", "widgets"]);
        cfg.newtab.widget_order = normalize_order(&cfg.newtab.widget_order, &["calendar", "media", "stats", "notes", "custom"]);
        // Ajoute les actions apparues dans une nouvelle version sans écraser les choix existants.
        for (id, _, keys) in ACTIONS {
            cfg.keybindings
                .entry(id.to_string())
                .or_insert_with(|| keys.iter().map(|k| k.to_string()).collect());
        }
        cfg
    }

    pub fn save(&self, profile: &Path) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(profile), s);
        }
    }

    pub fn search(&self, q: &str) -> String {
        self.search_url.replace("%s", &url_encode(q))
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Thèmes prédéfinis proposés dans les paramètres (seules les couleurs changent).
pub fn theme_presets() -> Vec<Theme> {
    let base = Theme::default();
    let t = |name: &str, mode: &str, accent: &str, bg: &str, surface: &str, hover: &str, text: &str, muted: &str, border: &str| Theme {
        name: name.into(),
        mode: mode.into(),
        accent: accent.into(),
        bg: bg.into(),
        bg_image: String::new(),
        surface: surface.into(),
        surface_hover: hover.into(),
        text: text.into(),
        text_muted: muted.into(),
        border: border.into(),
        ..base.clone()
    };
    vec![
        base.clone(),
        t("Encre", "dark", "#6cb6c9", "#10141a", "#171c23", "#1f252e", "#dde3ea", "#7d8896", "#232a33"),
        t("Mousse", "dark", "#9cb88a", "#131512", "#1b1e19", "#242822", "#e1e4dc", "#878d80", "#272b25"),
        t("Brique", "dark", "#d98b6a", "#171312", "#201a18", "#2a2220", "#ebe2de", "#958781", "#2e2623"),
        t("Noir", "dark", "#ffffff", "#000000", "#0e0e0e", "#181818", "#f0f0f0", "#7a7a7a", "#1c1c1c"),
        t("Sable", "light", "#a0623a", "#ebe6dd", "#f6f3ee", "#e2dcd1", "#2a2520", "#7b7168", "#d9d2c6"),
        t("Craie", "light", "#3b6fb6", "#e9ecef", "#f8f9fa", "#dfe3e8", "#1d2329", "#6b7580", "#d5dae0"),
    ]
}

/// Parse `#RGB` ou `#RRGGBB` en `(r, g, b)`.
pub fn parse_hex_rgb(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.trim().trim_start_matches('#');
    if h.len() == 3 {
        let ch = |i: usize| {
            let d = u8::from_str_radix(h.get(i..i + 1)?, 16).ok()?;
            Some(d * 17)
        };
        Some((ch(0)?, ch(1)?, ch(2)?))
    } else if h.len() >= 6 {
        let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
        Some((byte(0)?, byte(2)?, byte(4)?))
    } else {
        None
    }
}

/// Luminance relative sRGB (WCAG 2.1, dans `0.0..=1.0`).
pub fn relative_luminance(r: u8, g: u8, b: u8) -> f64 {
    let lin = |c: u8| {
        let s = c as f64 / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// Rapport de contraste WCAG 2.1 (dans `1.0..=21.0`).
pub fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let la = relative_luminance(a.0, a.1, a.2);
    let lb = relative_luminance(b.0, b.1, b.2);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Calcule des variables CSS adaptées pour le texte, les icônes et les états de survol de la barre.
pub fn adaptive_sidebar_vars(theme: &Theme) -> [(&'static str, String); 6] {
    let bg_hex = if theme.sidebar_style == "card" { &theme.surface } else { &theme.bg };
    let bg = parse_hex_rgb(bg_hex).unwrap_or((20, 20, 20));
    let text = parse_hex_rgb(&theme.text).unwrap_or((228, 228, 228));
    let muted = parse_hex_rgb(&theme.text_muted).unwrap_or((138, 138, 138));
    let bg_lum = relative_luminance(bg.0, bg.1, bg.2);
    let contrast_dark = contrast_ratio((0x11, 0x13, 0x18), bg);
    let contrast_light = contrast_ratio((0xf5, 0xf7, 0xfa), bg);
    let is_light = contrast_dark > contrast_light;

    let sb_text = if contrast_ratio(text, bg) < 4.5 {
        if is_light { "#111318".to_string() } else { "#f5f7fa".to_string() }
    } else {
        theme.text.clone()
    };
    let sb_muted = if contrast_ratio(muted, bg) < 4.5 {
        if is_light {
            if bg_lum >= 0.35 { "#232832".to_string() } else { "#111318".to_string() }
        } else if bg_lum <= 0.10 {
            "#d8dee9".to_string()
        } else {
            "#eef2f7".to_string()
        }
    } else {
        theme.text_muted.clone()
    };

    if is_light {
        [
            ("--sb-text", sb_text),
            ("--sb-text-muted", sb_muted),
            ("--sb-hover", "rgba(0,0,0,0.09)".into()),
            ("--sb-press", "rgba(0,0,0,0.16)".into()),
            ("--sb-border", "rgba(0,0,0,0.18)".into()),
            ("--sb-active-bg", "rgba(0,0,0,0.13)".into()),
        ]
    } else {
        [
            ("--sb-text", sb_text),
            ("--sb-text-muted", sb_muted),
            ("--sb-hover", "rgba(255,255,255,0.10)".into()),
            ("--sb-press", "rgba(255,255,255,0.16)".into()),
            ("--sb-border", "rgba(255,255,255,0.16)".into()),
            ("--sb-active-bg", "rgba(255,255,255,0.14)".into()),
        ]
    }
}

/// Calcule les variables CSS des barres de défilement (width, radius, thumb, thumb-hover, track).
pub fn scrollbar_vars(theme: &Theme) -> [(&'static str, String); 5] {
    let w = theme.scrollbar_width.clamp(0.0, 16.0);
    let r = theme.scrollbar_radius.clamp(0.0, 12.0);
    let op = theme.scrollbar_opacity.clamp(0.05, 1.0);
    let hover_op = (op + 0.16).min(1.0);
    let (cr, cg, cb) = parse_hex_rgb(&theme.scrollbar_color)
        .or_else(|| parse_hex_rgb(&theme.text))
        .unwrap_or((228, 228, 228));
    let track = if theme.scrollbar_track.trim().is_empty() {
        "transparent".to_string()
    } else {
        theme.scrollbar_track.trim().to_string()
    };
    [
        ("--sbw", format!("{w}px")),
        ("--sbr", format!("{r}px")),
        ("--sb-thumb", format!("rgba({cr},{cg},{cb},{op:.2})")),
        ("--sb-thumb-hover", format!("rgba({cr},{cg},{cb},{hover_op:.2})")),
        ("--sb-track", track),
    ]
}

/// Génère le CSS `::-webkit-scrollbar*` injectable dans les sites web si `theme.scrollbar_web` est actif.
pub fn scrollbar_css(theme: &Theme) -> String {
    let vars = scrollbar_vars(theme);
    let sbw = &vars[0].1;
    let sbr = &vars[1].1;
    let thumb = &vars[2].1;
    let hover = &vars[3].1;
    let track = &vars[4].1;
    if theme.scrollbar_width <= 0.0 {
        return "::-webkit-scrollbar{width:0!important;height:0!important;display:none!important}".into();
    }
    format!(
        "::-webkit-scrollbar{{width:{sbw}!important;height:{sbw}!important}}\
         ::-webkit-scrollbar-thumb{{background:{thumb}!important;border-radius:{sbr}!important;border:2px solid transparent!important;background-clip:content-box!important}}\
         ::-webkit-scrollbar-thumb:hover{{background-color:{hover}!important}}\
         ::-webkit-scrollbar-track,::-webkit-scrollbar-corner{{background:{track}!important}}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_sidebar_contrast_light_bg_fixes_light_text() {
        let t = Theme { bg: "#f5f5f0".into(), text: "#e4e4e4".into(), text_muted: "#d8d8d8".into(), ..Theme::default() };
        let vars = adaptive_sidebar_vars(&t);
        assert_eq!(vars[0], ("--sb-text", "#111318".into()));
        assert_eq!(vars[1], ("--sb-text-muted", "#232832".into()));
    }

    #[test]
    fn adaptive_sidebar_contrast_mid_and_pastel_bg() {
        for hex in ["#8fb8de", "#999999"] {
            let t = Theme { bg: hex.into(), text: "#e4e4e4".into(), text_muted: "#bbbbbb".into(), ..Theme::default() };
            let bg = parse_hex_rgb(hex).unwrap();
            let vars = adaptive_sidebar_vars(&t);
            let txt = parse_hex_rgb(&vars[0].1).unwrap();
            let mut_c = parse_hex_rgb(&vars[1].1).unwrap();
            assert!(contrast_ratio(txt, bg) >= 4.5, "text contrast too low on {hex}: {}", vars[0].1);
            assert!(contrast_ratio(mut_c, bg) >= 4.5, "muted contrast too low on {hex}: {}", vars[1].1);
        }
    }

    #[test]
    fn adaptive_sidebar_contrast_dark_bg_fixes_dark_text() {
        let t = Theme { bg: "#141414".into(), text: "#222222".into(), text_muted: "#262626".into(), ..Theme::default() };
        let vars = adaptive_sidebar_vars(&t);
        assert_eq!(vars[0], ("--sb-text", "#f5f7fa".into()));
        assert_eq!(vars[1], ("--sb-text-muted", "#d8dee9".into()));
    }

    #[test]
    fn adaptive_sidebar_keeps_default_graphite_text() {
        let t = Theme::default();
        let vars = adaptive_sidebar_vars(&t);
        assert_eq!(vars[0], ("--sb-text", t.text));
        assert_eq!(vars[1], ("--sb-text-muted", t.text_muted));
    }

    #[test]
    fn newtab_config_backwards_compat() {
        let legacy = r#"{"background":"https://example.com/bg.jpg","dim":0.4,"blur":4,"show_clock":true,"show_search":false,"show_dial":true,"greeting":"Salut","align":"top"}"#;
        let n: NewTabConfig = serde_json::from_str(legacy).unwrap();
        assert_eq!(n.background, "https://example.com/bg.jpg");
        assert!(!n.show_search);
        assert_eq!(n.greeting, "Salut");
        assert_eq!(n.align, "top");
        assert!(n.clock_24h);
        assert!(!n.clock_seconds);
        assert_eq!(n.clock_size, 64.0);
        assert!(n.show_date);
        assert!(!n.show_calendar);
        assert!(!n.show_media);
        assert!(!n.show_stats);
        assert!(!n.show_custom_widget);
        assert_eq!(n.custom_widget_mode, "html");
        assert!(n.custom_widget_title.is_empty());
        assert!(n.custom_widget_notes.is_empty());
        assert!(n.custom_widget_html.is_empty());
        assert_eq!(n.clock_style, "digital");
        assert!(n.clock_smooth);
        assert!(!n.show_notes);
        assert_eq!(n.align_x, "center");
        assert_eq!(n.max_width, 960.0);
        assert_eq!(n.widget_cols, 0);
    }

    #[test]
    fn palette_and_order_normalization() {
        let p: PaletteConfig = serde_json::from_str(r#"{"width":600,"compact":true}"#).unwrap();
        assert_eq!(p.width, 600.0);
        assert!(p.compact);
        assert_eq!(p.position, "upper");
        assert!(p.show_icons && p.show_tabs && p.show_bookmarks && p.show_history && p.show_commands);
        // Rétrocompatibilité v0.2.3 -> nouveaux champs v0.3.0
        assert!(!p.show_mode_badge);
        assert!(!p.transparent);
        assert_eq!(p.bg_opacity, 0.78);
        assert!(p.blur);
        assert_eq!(p.border_width, 1.0);
        assert_eq!(p.url_separator, "—");
        assert_eq!(p.url_layout, "inline");
        assert_eq!(p.url_size, 12.0);
        assert!(p.show_search_icon && p.show_group_headers);

        let ord = normalize_order(&["widgets".into(), "bad".into(), "widgets".into()], &["hero", "search", "dial", "widgets"]);
        assert_eq!(ord, vec!["widgets", "hero", "search", "dial"]);
    }

    #[test]
    fn notes_migration_from_v022() {
        let tmp = std::env::temp_dir().join(format!("ferrum-cfg-mig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let old = r#"{"version":2,"newtab":{"show_custom_widget":true,"custom_widget_mode":"notes","custom_widget_title":"Bloc","custom_widget_notes":"Bonjour"}}"#;
        std::fs::write(Config::path(&tmp), old).unwrap();
        let loaded = Config::load(&tmp);
        assert!(loaded.newtab.show_notes);
        assert!(!loaded.newtab.show_custom_widget);
        assert_eq!(loaded.newtab.custom_widget_mode, "html");
        assert_eq!(loaded.newtab.notes_title, "Bloc");
        assert_eq!(loaded.newtab.notes_content, "Bonjour");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn scrollbar_css_generation() {
        let mut t = Theme::default();
        t.scrollbar_width = 10.0;
        t.scrollbar_radius = 4.0;
        t.scrollbar_color = "#ff0000".into();
        t.scrollbar_opacity = 0.5;
        let css = scrollbar_css(&t);
        assert!(css.contains("width:10px"));
        assert!(css.contains("border-radius:4px"));
        assert!(css.contains("rgba(255,0,0,0.50)"));
        t.scrollbar_width = 0.0;
        assert!(scrollbar_css(&t).contains("display:none"));
    }
}
