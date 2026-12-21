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
    pub show_search: bool,
    pub show_dial: bool,
    pub greeting: String,
    /// "center" | "top"
    pub align: String,
}

impl Default for NewTabConfig {
    fn default() -> Self {
        Self {
            background: String::new(),
            dim: 0.35,
            blur: 0.0,
            show_clock: true,
            show_search: true,
            show_dial: true,
            greeting: String::new(),
            align: "center".into(),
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
    pub speed_dial: Vec<SpeedDial>,
    /// Image de fond de la page des paramètres (même format que `newtab.background`)
    pub settings_background: String,
    pub settings_dim: f64,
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
            speed_dial: vec![
                SpeedDial { title: "YouTube".into(), url: "https://www.youtube.com".into() },
                SpeedDial { title: "GitHub".into(), url: "https://github.com".into() },
                SpeedDial { title: "Wikipédia".into(), url: "https://fr.wikipedia.org".into() },
                SpeedDial { title: "Reddit".into(), url: "https://www.reddit.com".into() },
            ],
            settings_background: String::new(),
            settings_dim: 0.5,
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
