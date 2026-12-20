//! Gestion multi-profils : chaque profil dispose de son propre dossier contenant
//! ses cookies, sessions, extensions, favoris, historique et paramètres.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProfileInfo {
    pub id: String,
    pub name: String,
    pub color: String,
    pub icon: String,
    /// Chemin relatif au dossier de base (`""` = dossier de base lui-même pour compatibilité)
    pub dir: String,
}

impl Default for ProfileInfo {
    fn default() -> Self {
        Self {
            id: "default".into(),
            name: "Personnel".into(),
            color: "#7ea6e0".into(),
            icon: "home".into(),
            dir: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileStore {
    pub active: String,
    pub profiles: Vec<ProfileInfo>,
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self {
            active: "default".into(),
            profiles: vec![ProfileInfo::default()],
        }
    }
}

/// Dossier racine de Ferrum (contient `profiles.json` et le sous-dossier `profiles/`).
pub fn base_dir() -> PathBuf {
    if let Ok(p) = std::env::var("FERRUM_BASE") {
        return PathBuf::from(p);
    }
    if let Ok(p) = std::env::var("FERRUM_PROFILE") {
        return PathBuf::from(p);
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Ferrum")
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in name.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let s = out.trim_matches('-').to_string();
    if s.is_empty() { "profil".into() } else { s.chars().take(24).collect() }
}

impl ProfileStore {
    fn path(base: &Path) -> PathBuf {
        base.join("profiles.json")
    }

    pub fn load(base: &Path) -> Self {
        let mut store: Self = std::fs::read_to_string(Self::path(base))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if store.profiles.is_empty() {
            store.profiles.push(ProfileInfo::default());
        }
        if !store.profiles.iter().any(|p| p.id == store.active) {
            store.active = store.profiles[0].id.clone();
        }
        store
    }

    pub fn save(&self, base: &Path) {
        let _ = std::fs::create_dir_all(base);
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path(base), s);
        }
    }

    pub fn get(&self, id: &str) -> Option<&ProfileInfo> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn current(&self, id: &str) -> &ProfileInfo {
        self.get(id)
            .or_else(|| self.get(&self.active))
            .unwrap_or(&self.profiles[0])
    }

    pub fn resolve_dir(&self, base: &Path, id: &str) -> PathBuf {
        let p = self.current(id);
        if p.dir.is_empty() {
            base.to_path_buf()
        } else {
            base.join(&p.dir)
        }
    }

    pub fn create(&mut self, base: &Path, name: &str, color: &str, icon: &str) -> ProfileInfo {
        let clean_name = if name.trim().is_empty() { "Nouveau profil" } else { name.trim() };
        let clean_color = if color.trim().is_empty() { "#7ea6e0" } else { color.trim() };
        let clean_icon: String = if icon.trim().is_empty() {
            "user".into()
        } else {
            icon.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(16).collect()
        };
        let base_slug = slugify(clean_name);
        let ts = crate::session::now_secs();
        let mut id = format!("{base_slug}-{ts}");
        let mut n = 1u32;
        while self.profiles.iter().any(|p| p.id == id) {
            n += 1;
            id = format!("{base_slug}-{ts}-{n}");
        }
        let dir = format!("profiles/{id}");
        let _ = std::fs::create_dir_all(base.join(&dir));
        let info = ProfileInfo {
            id,
            name: clean_name.to_string(),
            color: clean_color.to_string(),
            icon: clean_icon,
            dir,
        };
        self.profiles.push(info.clone());
        self.save(base);
        info
    }

    pub fn update(&mut self, id: &str, name: &str, color: &str, icon: &str) -> bool {
        let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) else { return false };
        if !name.trim().is_empty() {
            p.name = name.trim().to_string();
        }
        if !color.trim().is_empty() {
            p.color = color.trim().to_string();
        }
        if !icon.trim().is_empty() {
            p.icon = icon.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(16).collect();
        }
        true
    }

    pub fn delete(&mut self, base: &Path, id: &str) -> anyhow::Result<()> {
        if self.profiles.len() <= 1 {
            anyhow::bail!("Impossible de supprimer le dernier profil");
        }
        let Some(idx) = self.profiles.iter().position(|p| p.id == id) else {
            anyhow::bail!("Profil introuvable");
        };
        let removed = self.profiles.remove(idx);
        if !removed.dir.is_empty() {
            let full = base.join(&removed.dir);
            if full.starts_with(base.join("profiles")) && full.exists() {
                let _ = std::fs::remove_dir_all(full);
            }
        }
        if self.active == id {
            self.active = self.profiles[0].id.clone();
        }
        self.save(base);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_base(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ferrum-prof-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn default_and_create() {
        let base = temp_base("create");
        let mut s = ProfileStore::load(&base);
        assert_eq!(s.profiles.len(), 1);
        assert_eq!(s.resolve_dir(&base, "default"), base);
        let work = s.create(&base, "Travail", "#9cb88a", "work");
        assert!(work.id.starts_with("travail-"));
        assert!(base.join(&work.dir).exists());
        assert_eq!(s.resolve_dir(&base, &work.id), base.join(&work.dir));
        let reloaded = ProfileStore::load(&base);
        assert_eq!(reloaded.profiles.len(), 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn update_and_delete() {
        let base = temp_base("del");
        let mut s = ProfileStore::load(&base);
        let p = s.create(&base, "Perso", "#d98b6a", "heart");
        assert!(s.update(&p.id, "Loisirs", "#a78bfa", "game"));
        assert_eq!(s.get(&p.id).unwrap().name, "Loisirs");
        s.active = p.id.clone();
        s.save(&base);
        let pdir = base.join(&p.dir);
        assert!(pdir.exists());
        s.delete(&base, &p.id).unwrap();
        assert!(!pdir.exists());
        assert_eq!(s.active, "default");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cannot_delete_last() {
        let base = temp_base("last");
        let mut s = ProfileStore::load(&base);
        assert!(s.delete(&base, "default").is_err());
        assert_eq!(s.profiles.len(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }
}
