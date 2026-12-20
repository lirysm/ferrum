//! Modèle des onglets, dossiers et panneaux (split view) + persistance.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub type Id = u64;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Tab {
    pub id: Id,
    pub url: String,
    pub title: String,
    pub favicon: String,
    /// Dossier contenant l'onglet
    pub folder: Option<Id>,
    /// Onglet « essentiel » (grille d'icônes en haut de la barre latérale)
    pub pinned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Folder {
    pub id: Id,
    pub name: String,
    pub color: String,
    pub icon: String,
    pub collapsed: bool,
    /// Dossier parent (dossiers imbriqués)
    pub parent: Option<Id>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub next_id: Id,
    pub tabs: Vec<Tab>,
    pub folders: Vec<Folder>,
    /// Onglets affichés côte à côte (1 à 4)
    pub panes: Vec<Id>,
    pub focused_pane: usize,
    /// Poids de chaque colonne/ligne pour les dispositions "cols"/"rows"
    pub weights: Vec<f64>,
    /// Séparations (0..1) pour les dispositions "grid"/"main"
    pub split_x: f64,
    pub split_y: f64,
    #[serde(skip)]
    pub closed: Vec<Tab>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            next_id: 1,
            tabs: vec![],
            folders: vec![],
            panes: vec![],
            focused_pane: 0,
            weights: vec![],
            split_x: 0.5,
            split_y: 0.5,
            closed: vec![],
        }
    }
}

pub const MAX_PANES: usize = 4;

impl Session {
    pub fn load(profile: &Path) -> Self {
        let mut s: Session = std::fs::read_to_string(profile.join("session.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        s.sanitize();
        s
    }

    pub fn save(&self, profile: &Path) {
        if let Ok(s) = serde_json::to_string(self) {
            let tmp = profile.join("session.json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(tmp, profile.join("session.json"));
            }
        }
    }

    pub fn alloc_id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Répare un état incohérent (fichier modifié à la main, versions antérieures…).
    pub fn sanitize(&mut self) {
        let max = self
            .tabs
            .iter()
            .map(|t| t.id)
            .chain(self.folders.iter().map(|f| f.id))
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(max + 1);
        let folder_ids: Vec<Id> = self.folders.iter().map(|f| f.id).collect();
        for t in &mut self.tabs {
            if t.folder.is_some_and(|f| !folder_ids.contains(&f)) {
                t.folder = None;
            }
        }
        for f in &mut self.folders {
            if f.parent.is_some_and(|p| !folder_ids.contains(&p) || p == f.id) {
                f.parent = None;
            }
        }
        let tabs: Vec<Id> = self.tabs.iter().map(|t| t.id).collect();
        self.panes.retain(|p| tabs.contains(p));
        self.panes.dedup();
        self.panes.truncate(MAX_PANES);
        if self.focused_pane >= self.panes.len() {
            self.focused_pane = 0;
        }
        self.fix_weights();
    }

    pub fn fix_weights(&mut self) {
        let n = self.panes.len().max(1);
        if self.weights.len() != n {
            self.weights = vec![1.0; n];
        }
        self.split_x = self.split_x.clamp(0.1, 0.9);
        self.split_y = self.split_y.clamp(0.1, 0.9);
    }

    pub fn tab(&self, id: Id) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn tab_mut(&mut self, id: Id) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn folder_mut(&mut self, id: Id) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|f| f.id == id)
    }

    pub fn active_tab(&self) -> Option<Id> {
        self.panes.get(self.focused_pane).copied()
    }

    /// Ordre visuel des onglets dans la barre latérale (épinglés, dossiers, puis libres)
    pub fn visual_order(&self) -> Vec<Id> {
        let mut out: Vec<Id> = self.tabs.iter().filter(|t| t.pinned).map(|t| t.id).collect();
        fn walk(s: &Session, parent: Option<Id>, out: &mut Vec<Id>) {
            for f in s.folders.iter().filter(|f| f.parent == parent) {
                walk(s, Some(f.id), out);
                out.extend(s.tabs.iter().filter(|t| !t.pinned && t.folder == Some(f.id)).map(|t| t.id));
            }
        }
        walk(self, None, &mut out);
        out.extend(self.tabs.iter().filter(|t| !t.pinned && t.folder.is_none()).map(|t| t.id));
        out
    }

    pub fn add_tab(&mut self, url: &str, folder: Option<Id>, after: Option<Id>) -> Id {
        let id = self.alloc_id();
        let tab = Tab { id, url: url.to_string(), title: String::new(), favicon: String::new(), folder, pinned: false };
        let pos = after
            .and_then(|a| self.tabs.iter().position(|t| t.id == a))
            .map(|p| p + 1)
            .unwrap_or(self.tabs.len());
        self.tabs.insert(pos, tab);
        id
    }

    /// Affiche un onglet dans le panneau actif (ou focalise son panneau s'il est déjà visible).
    pub fn show_tab(&mut self, id: Id) {
        if let Some(i) = self.panes.iter().position(|p| *p == id) {
            self.focused_pane = i;
        } else if self.panes.is_empty() {
            self.panes.push(id);
            self.focused_pane = 0;
            self.fix_weights();
        } else {
            let i = self.focused_pane.min(self.panes.len() - 1);
            self.panes[i] = id;
        }
    }

    /// Ajoute un panneau affichant l'onglet `id`. Renvoie false si 4 panneaux déjà ouverts.
    pub fn split_with(&mut self, id: Id) -> bool {
        if let Some(i) = self.panes.iter().position(|p| *p == id) {
            self.focused_pane = i;
            return true;
        }
        if self.panes.len() >= MAX_PANES {
            return false;
        }
        let at = (self.focused_pane + 1).min(self.panes.len());
        self.panes.insert(at, id);
        self.focused_pane = at;
        self.weights = vec![1.0; self.panes.len()];
        true
    }

    pub fn close_pane(&mut self, index: usize) {
        if self.panes.len() <= 1 || index >= self.panes.len() {
            return;
        }
        self.panes.remove(index);
        if self.focused_pane >= self.panes.len() || self.focused_pane > index {
            self.focused_pane = self.focused_pane.saturating_sub(1);
        }
        self.weights = vec![1.0; self.panes.len()];
    }

    /// Ferme un onglet ; renvoie l'onglet à afficher à sa place s'il était visible.
    pub fn close_tab(&mut self, id: Id) -> Option<Id> {
        let order = self.visual_order();
        let pos = self.tabs.iter().position(|t| t.id == id)?;
        let tab = self.tabs.remove(pos);
        self.closed.push(tab);
        if self.closed.len() > 30 {
            self.closed.remove(0);
        }
        let pane = self.panes.iter().position(|p| *p == id)?;
        // Remplace par l'onglet voisin non visible, sinon retire le panneau.
        let vis = order.iter().position(|t| *t == id).unwrap_or(0);
        let candidates = order[vis + 1..].iter().chain(order[..vis].iter().rev());
        let replacement = candidates.copied().find(|t| *t != id && !self.panes.contains(t) && self.tab(*t).is_some());
        match replacement {
            Some(r) if self.panes.len() == 1 => {
                self.panes[pane] = r;
                Some(r)
            }
            _ if self.panes.len() > 1 => {
                self.panes.remove(pane);
                if self.focused_pane >= self.panes.len() {
                    self.focused_pane = self.panes.len() - 1;
                }
                self.weights = vec![1.0; self.panes.len()];
                None
            }
            _ => {
                self.panes.clear();
                None
            }
        }
    }

    pub fn add_folder(&mut self, name: &str, parent: Option<Id>) -> Id {
        let id = self.alloc_id();
        const COLORS: [&str; 8] = ["#ff7a45", "#4cc2ff", "#7fd18b", "#a78bfa", "#f472b6", "#facc15", "#2dd4bf", "#f87171"];
        let color = COLORS[(self.folders.len()) % COLORS.len()].to_string();
        self.folders.push(Folder { id, name: name.into(), color, icon: String::new(), collapsed: false, parent });
        id
    }

    /// Supprime un dossier ; ses onglets et sous-dossiers remontent d'un niveau
    /// (ou sont fermés si `close_tabs`). Renvoie les onglets fermés.
    pub fn remove_folder(&mut self, id: Id, close_tabs: bool) -> Vec<Id> {
        let parent = self.folders.iter().find(|f| f.id == id).and_then(|f| f.parent);
        let mut closed = vec![];
        if close_tabs {
            // Ferme récursivement
            let mut stack = vec![id];
            let mut all = vec![];
            while let Some(f) = stack.pop() {
                all.push(f);
                stack.extend(self.folders.iter().filter(|c| c.parent == Some(f)).map(|c| c.id));
            }
            closed = self.tabs.iter().filter(|t| t.folder.is_some_and(|f| all.contains(&f))).map(|t| t.id).collect();
            self.folders.retain(|f| !all.contains(&f.id));
        } else {
            for t in self.tabs.iter_mut().filter(|t| t.folder == Some(id)) {
                t.folder = parent;
            }
            for f in self.folders.iter_mut().filter(|f| f.parent == Some(id)) {
                f.parent = parent;
            }
            self.folders.retain(|f| f.id != id);
        }
        closed
    }

    /// Déplace un onglet avant `before` (ou en fin du dossier cible).
    pub fn move_tab(&mut self, id: Id, before: Option<Id>, folder: Option<Id>, pinned: bool) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else { return };
        let mut tab = self.tabs.remove(pos);
        tab.folder = if pinned { None } else { folder };
        tab.pinned = pinned;
        let at = before
            .and_then(|b| self.tabs.iter().position(|t| t.id == b))
            .unwrap_or(self.tabs.len());
        self.tabs.insert(at, tab);
    }

    pub fn move_folder(&mut self, id: Id, before: Option<Id>, parent: Option<Id>) {
        // Interdit de déplacer un dossier dans l'un de ses descendants
        let mut p = parent;
        while let Some(x) = p {
            if x == id {
                return;
            }
            p = self.folders.iter().find(|f| f.id == x).and_then(|f| f.parent);
        }
        let Some(pos) = self.folders.iter().position(|f| f.id == id) else { return };
        let mut f = self.folders.remove(pos);
        f.parent = parent;
        let at = before
            .and_then(|b| self.folders.iter().position(|x| x.id == b))
            .unwrap_or(self.folders.len());
        self.folders.insert(at, f);
    }
}

/// Historique minimal pour la barre d'adresse.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last: u64,
}

#[derive(Default, Serialize, Deserialize)]
pub struct History {
    pub entries: Vec<HistoryEntry>,
}

impl History {
    pub fn load(profile: &Path) -> Self {
        std::fs::read_to_string(profile.join("history.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, profile: &Path) {
        if let Ok(s) = serde_json::to_string(self) {
            let _ = std::fs::write(profile.join("history.json"), s);
        }
    }

    pub fn visit(&mut self, url: &str, title: &str) {
        if !(url.starts_with("http://") || url.starts_with("https://")) || url.starts_with("http://ferrum.localhost") {
            return;
        }
        let now = now_secs();
        if let Some(e) = self.entries.iter_mut().find(|e| e.url == url) {
            e.visits += 1;
            e.last = now;
            if !title.is_empty() {
                e.title = title.to_string();
            }
        } else {
            self.entries.push(HistoryEntry { url: url.into(), title: title.into(), visits: 1, last: now });
            if self.entries.len() > 5000 {
                self.entries.sort_by_key(|e| std::cmp::Reverse(e.last));
                self.entries.truncate(4000);
            }
        }
    }

    pub fn set_title(&mut self, url: &str, title: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.url == url) {
            e.title = title.to_string();
        }
    }

    pub fn search(&self, q: &str, limit: usize) -> Vec<&HistoryEntry> {
        let q = q.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut hits: Vec<(f64, &HistoryEntry)> = self
            .entries
            .iter()
            .filter_map(|e| {
                let hay = format!("{} {}", e.url.to_lowercase(), e.title.to_lowercase());
                if words.iter().all(|w| hay.contains(w)) {
                    let host_bonus = if e.url.to_lowercase().contains(&format!("//{q}")) || e.url.contains(&format!("//www.{q}")) { 50.0 } else { 0.0 };
                    Some((e.visits as f64 + host_bonus + (e.last as f64 / 1e9), e))
                } else {
                    None
                }
            })
            .collect();
        hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        hits.into_iter().take(limit).map(|(_, e)| e).collect()
    }

    pub fn remove_url(&mut self, url: &str) {
        self.entries.retain(|e| e.url != url);
    }

    /// Supprime les entrées dont la dernière visite se situe dans `[from, to]`. Renvoie le nombre supprimé.
    pub fn remove_range(&mut self, from: u64, to: u64) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| e.last < from || e.last > to);
        before - self.entries.len()
    }

    /// Recherche chronologique avec filtre optionnel de dates (`from` / `to` en secondes Unix).
    pub fn query(&self, q: &str, from: Option<u64>, to: Option<u64>, limit: usize) -> Vec<&HistoryEntry> {
        let q = q.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut hits: Vec<&HistoryEntry> = self
            .entries
            .iter()
            .filter(|e| from.is_none_or(|f| e.last >= f) && to.is_none_or(|t| e.last <= t))
            .filter(|e| {
                if words.is_empty() {
                    return true;
                }
                let hay = format!("{} {}", e.url.to_lowercase(), e.title.to_lowercase());
                words.iter().all(|w| hay.contains(w))
            })
            .collect();
        hits.sort_by_key(|e| std::cmp::Reverse(e.last));
        hits.truncate(limit);
        hits
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_close() {
        let mut s = Session::default();
        let a = s.add_tab("a", None, None);
        let b = s.add_tab("b", None, None);
        let c = s.add_tab("c", None, None);
        s.show_tab(a);
        assert!(s.split_with(b));
        assert!(s.split_with(c));
        assert_eq!(s.panes, vec![a, b, c]);
        assert_eq!(s.active_tab(), Some(c));
        s.close_tab(b);
        assert_eq!(s.panes, vec![a, c]);
        s.close_pane(1);
        assert_eq!(s.panes, vec![a]);
        let d = s.add_tab("d", None, None);
        assert_eq!(s.close_tab(a), Some(c));
        assert!(s.tab(d).is_some());
    }

    #[test]
    fn max_four_panes() {
        let mut s = Session::default();
        let ids: Vec<_> = (0..5).map(|i| s.add_tab(&i.to_string(), None, None)).collect();
        s.show_tab(ids[0]);
        for id in &ids[1..4] {
            assert!(s.split_with(*id));
        }
        assert!(!s.split_with(ids[4]));
        assert_eq!(s.panes.len(), 4);
    }

    #[test]
    fn folders() {
        let mut s = Session::default();
        let f = s.add_folder("Travail", None);
        let g = s.add_folder("Sous", Some(f));
        let t = s.add_tab("x", Some(g), None);
        s.move_folder(f, None, Some(g)); // cycle refusé
        assert_eq!(s.folders.iter().find(|x| x.id == f).unwrap().parent, None);
        s.remove_folder(g, false);
        assert_eq!(s.tab(t).unwrap().folder, Some(f));
        let closed = s.remove_folder(f, true);
        assert_eq!(closed, vec![t]);
    }

    #[test]
    fn history_ops() {
        let mut h = History::default();
        h.entries.push(HistoryEntry { url: "https://a.test".into(), title: "Alpha".into(), visits: 2, last: 100 });
        h.entries.push(HistoryEntry { url: "https://b.test".into(), title: "Beta".into(), visits: 1, last: 200 });
        h.entries.push(HistoryEntry { url: "https://c.test".into(), title: "Gamma".into(), visits: 5, last: 300 });
        assert_eq!(h.query("", Some(150), Some(250), 10).len(), 1);
        assert_eq!(h.query("alpha", None, None, 10)[0].url, "https://a.test");
        h.remove_url("https://b.test");
        assert_eq!(h.entries.len(), 2);
        assert_eq!(h.remove_range(100, 150), 1);
        assert_eq!(h.entries.len(), 1);
        assert_eq!(h.entries[0].url, "https://c.test");
    }
}
