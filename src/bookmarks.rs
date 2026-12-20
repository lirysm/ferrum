//! Favoris : arbre de dossiers et de liens, persistés dans `bookmarks.json` du profil,
//! avec import depuis Chrome / Edge / Brave / Vivaldi (JSON), Firefox (sauvegardes
//! `.jsonlz4`) et tout navigateur via un export HTML (format « Netscape »).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::session::{now_secs, Id};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Bookmark {
    pub id: Id,
    pub parent: Option<Id>,
    /// Dossier si `url` est vide
    pub url: String,
    pub title: String,
    pub added: u64,
}

impl Bookmark {
    pub fn is_folder(&self) -> bool {
        self.url.is_empty()
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Bookmarks {
    pub next_id: Id,
    pub items: Vec<Bookmark>,
}

impl Bookmarks {
    pub fn load(profile: &Path) -> Self {
        let mut b: Bookmarks = std::fs::read_to_string(profile.join("bookmarks.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        b.next_id = b.next_id.max(b.items.iter().map(|i| i.id).max().unwrap_or(0) + 1).max(1);
        b
    }

    pub fn save(&self, profile: &Path) {
        if let Ok(s) = serde_json::to_string(self) {
            let _ = std::fs::write(profile.join("bookmarks.json"), s);
        }
    }

    pub fn find_url(&self, url: &str) -> Option<&Bookmark> {
        self.items.iter().find(|b| !b.is_folder() && b.url == url)
    }

    pub fn add(&mut self, parent: Option<Id>, title: &str, url: &str) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(Bookmark { id, parent, url: url.into(), title: title.into(), added: now_secs() });
        id
    }

    /// Supprime un favori ou un dossier et tout son contenu.
    pub fn remove(&mut self, id: Id) {
        let mut stack = vec![id];
        let mut gone = vec![];
        while let Some(x) = stack.pop() {
            gone.push(x);
            stack.extend(self.items.iter().filter(|b| b.parent == Some(x)).map(|b| b.id));
        }
        self.items.retain(|b| !gone.contains(&b.id));
    }

    pub fn get_mut(&mut self, id: Id) -> Option<&mut Bookmark> {
        self.items.iter_mut().find(|b| b.id == id)
    }

    /// Déplace un élément dans un dossier (refuse de le placer dans l'un de ses descendants).
    pub fn move_to(&mut self, id: Id, parent: Option<Id>) {
        let mut p = parent;
        while let Some(x) = p {
            if x == id {
                return;
            }
            p = self.items.iter().find(|b| b.id == x).and_then(|b| b.parent);
        }
        if let Some(b) = self.get_mut(id) {
            b.parent = parent;
        }
    }

    pub fn search(&self, q: &str, limit: usize) -> Vec<&Bookmark> {
        let q = q.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        self.items
            .iter()
            .filter(|b| !b.is_folder())
            .filter(|b| {
                let hay = format!("{} {}", b.title.to_lowercase(), b.url.to_lowercase());
                words.iter().all(|w| hay.contains(w))
            })
            .take(limit)
            .collect()
    }

    /// Ajoute un arbre importé sous un nouveau dossier « Importés de … ». Renvoie le nombre de liens.
    pub fn import(&mut self, source: &str, tree: Vec<Node>) -> usize {
        let root = self.add(None, &format!("Importés de {source}"), "");
        let mut n = 0;
        fn walk(b: &mut Bookmarks, parent: Id, nodes: Vec<Node>, n: &mut usize) {
            for node in nodes {
                match node {
                    Node::Link { title, url } => {
                        if url.starts_with("http") || url.starts_with("file") || url.starts_with("ftp") {
                            b.add(Some(parent), &title, &url);
                            *n += 1;
                        }
                    }
                    Node::Folder { title, children } => {
                        if children.is_empty() {
                            continue;
                        }
                        let id = b.add(Some(parent), &title, "");
                        walk(b, id, children, n);
                    }
                }
            }
        }
        walk(self, root, tree, &mut n);
        if n == 0 {
            self.remove(root);
        }
        n
    }

    /// Exporte les favoris au format HTML Netscape standard.
    pub fn export_html(&self) -> String {
        fn escape(s: &str) -> String {
            s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
        }
        fn walk(items: &[Bookmark], parent: Option<Id>, indent: usize, out: &mut String) {
            let pad = "    ".repeat(indent);
            for b in items.iter().filter(|x| x.parent == parent) {
                if b.is_folder() {
                    out.push_str(&format!("{pad}<DT><H3 ADD_DATE=\"{}\">{}</H3>\n{pad}<DL><p>\n", b.added, escape(&b.title)));
                    walk(items, Some(b.id), indent + 1, out);
                    out.push_str(&format!("{pad}</DL><p>\n"));
                } else {
                    out.push_str(&format!("{pad}<DT><A HREF=\"{}\" ADD_DATE=\"{}\">{}</A>\n", escape(&b.url), b.added, escape(&b.title)));
                }
            }
        }
        let mut out = String::from(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Favoris Ferrum</TITLE>\n<H1>Favoris</H1>\n<DL><p>\n",
        );
        walk(&self.items, None, 1, &mut out);
        out.push_str("</DL><p>\n");
        out
    }
}

/// Arbre neutre produit par les importeurs.
#[derive(Debug, PartialEq)]
pub enum Node {
    Folder { title: String, children: Vec<Node> },
    Link { title: String, url: String },
}

// ------------------------------------------------------------------ Chrome / Edge / Brave / Vivaldi

/// Fichiers de favoris des navigateurs Chromium installés (profils « Default » et « Profile 1..5 »).
pub fn chromium_sources() -> Vec<(String, PathBuf)> {
    let Some(local) = dirs::data_local_dir() else { return vec![] };
    let browsers = [
        ("Chrome", "Google/Chrome/User Data"),
        ("Edge", "Microsoft/Edge/User Data"),
        ("Brave", "BraveSoftware/Brave-Browser/User Data"),
        ("Vivaldi", "Vivaldi/User Data"),
    ];
    let profiles = ["Default", "Profile 1", "Profile 2", "Profile 3", "Profile 4", "Profile 5"];
    let mut out = vec![];
    for (name, rel) in browsers {
        for prof in profiles {
            let p = local.join(rel).join(prof).join("Bookmarks");
            if p.exists() {
                let label = if prof == "Default" { name.to_string() } else { format!("{name} ({prof})") };
                out.push((label, p));
            }
        }
    }
    out
}

pub fn parse_chromium(json: &str) -> Option<Vec<Node>> {
    let v: Value = serde_json::from_str(json).ok()?;
    fn node(v: &Value) -> Option<Node> {
        let title = v["name"].as_str().unwrap_or("").to_string();
        match v["type"].as_str()? {
            "url" => Some(Node::Link { title, url: v["url"].as_str()?.to_string() }),
            "folder" => Some(Node::Folder { title, children: v["children"].as_array()?.iter().filter_map(node).collect() }),
            _ => None,
        }
    }
    let roots = v["roots"].as_object()?;
    let mut out = vec![];
    for key in ["bookmark_bar", "other", "synced"] {
        if let Some(r) = roots.get(key) {
            if let Some(n) = node(r) {
                out.push(n);
            }
        }
    }
    Some(out)
}

// ------------------------------------------------------------------ Firefox

/// Dernière sauvegarde de favoris de chaque profil Firefox.
pub fn firefox_sources() -> Vec<PathBuf> {
    let Some(roaming) = dirs::data_dir() else { return vec![] };
    let Ok(profiles) = std::fs::read_dir(roaming.join("Mozilla/Firefox/Profiles")) else { return vec![] };
    let mut out = vec![];
    for p in profiles.flatten() {
        let Ok(backups) = std::fs::read_dir(p.path().join("bookmarkbackups")) else { continue };
        let latest = backups
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonlz4"))
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
        if let Some(e) = latest {
            out.push(e.path());
        }
    }
    out
}

/// Décompresse le format « mozlz4 » de Firefox (en-tête + bloc LZ4).
pub fn mozlz4_decode(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 12 || &data[..8] != b"mozLz40\0" {
        return None;
    }
    let size = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
    lz4_block_decode(&data[12..], size)
}

fn lz4_block_decode(src: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(size);
    let mut i = 0;
    while i < src.len() {
        let token = src[i];
        i += 1;
        let mut lit = (token >> 4) as usize;
        if lit == 15 {
            loop {
                let b = *src.get(i)?;
                i += 1;
                lit += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(src.get(i..i + lit)?);
        i += lit;
        if i >= src.len() {
            break; // dernière séquence : littéraux seuls
        }
        let offset = u16::from_le_bytes([*src.get(i)?, *src.get(i + 1)?]) as usize;
        i += 2;
        if offset == 0 || offset > out.len() {
            return None;
        }
        let mut len = (token & 15) as usize;
        if len == 15 {
            loop {
                let b = *src.get(i)?;
                i += 1;
                len += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        len += 4;
        let start = out.len() - offset;
        for k in 0..len {
            let b = out[start + k];
            out.push(b);
        }
    }
    Some(out)
}

pub fn parse_firefox(json: &str) -> Option<Vec<Node>> {
    let v: Value = serde_json::from_str(json).ok()?;
    fn node(v: &Value) -> Option<Node> {
        let title = v["title"].as_str().unwrap_or("").to_string();
        match v["type"].as_str()? {
            "text/x-moz-place" => Some(Node::Link { title, url: v["uri"].as_str()?.to_string() }),
            "text/x-moz-place-container" => Some(Node::Folder {
                title: match v["root"].as_str() {
                    Some("toolbarFolder") => "Barre personnelle".into(),
                    Some("bookmarksMenuFolder") => "Menu des marque-pages".into(),
                    Some("unfiledBookmarksFolder") => "Autres marque-pages".into(),
                    Some("mobileFolder") => "Mobile".into(),
                    _ => title,
                },
                children: v["children"].as_array().map(|c| c.iter().filter_map(node).collect()).unwrap_or_default(),
            }),
            _ => None,
        }
    }
    match node(&v)? {
        Node::Folder { children, .. } => Some(children),
        link => Some(vec![link]),
    }
}

// ------------------------------------------------------------------ export HTML (tous navigateurs)

/// Analyse un fichier d'export de favoris HTML (format Netscape, produit par tous les navigateurs).
pub fn parse_html(html: &str) -> Vec<Node> {
    // Pile de dossiers ouverts ; un <H3> annonce le dossier ouvert par le <DL> suivant.
    let mut stack: Vec<(String, Vec<Node>)> = vec![(String::new(), vec![])];
    let mut pending: Option<String> = None;
    let lower = html.to_ascii_lowercase();
    let mut i = 0;
    while let Some(off) = lower[i..].find('<') {
        let at = i + off;
        let rest = &lower[at..];
        if rest.starts_with("<h3") {
            let (title, end) = tag_text(html, &lower, at, "</h3>");
            pending = Some(title);
            i = end;
        } else if rest.starts_with("<a ") || rest.starts_with("<a\t") {
            let close = lower[at..].find('>').map(|c| at + c).unwrap_or(at);
            let attrs = &html[at..close];
            let url = attr(attrs, "href").unwrap_or_default();
            let (title, end) = tag_text(html, &lower, at, "</a>");
            stack.last_mut().unwrap().1.push(Node::Link { title, url });
            i = end;
        } else if rest.starts_with("<dl") {
            stack.push((pending.take().unwrap_or_default(), vec![]));
            i = at + 3;
        } else if rest.starts_with("</dl") {
            if stack.len() > 1 {
                let (title, children) = stack.pop().unwrap();
                stack.last_mut().unwrap().1.push(Node::Folder { title, children });
            }
            i = at + 4;
        } else {
            i = at + 1;
        }
    }
    while stack.len() > 1 {
        let (title, children) = stack.pop().unwrap();
        stack.last_mut().unwrap().1.push(Node::Folder { title, children });
    }
    // Le premier <DL> englobe tout : on le déplie.
    let mut root = stack.pop().map(|s| s.1).unwrap_or_default();
    if root.len() == 1 {
        if let Some(Node::Folder { title, .. }) = root.first() {
            if title.is_empty() {
                if let Some(Node::Folder { children, .. }) = root.pop() {
                    return children;
                }
            }
        }
    }
    root
}

fn tag_text(html: &str, lower: &str, at: usize, closing: &str) -> (String, usize) {
    let start = lower[at..].find('>').map(|c| at + c + 1).unwrap_or(at);
    let end = lower[start..].find(closing).map(|c| start + c).unwrap_or(start);
    (unescape(html[start..end].trim()), end + closing.len().min(lower.len() - end))
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let pos = lower.find(&format!("{name}="))? + name.len() + 1;
    let rest = &tag[pos..];
    let (q, body) = match rest.chars().next()? {
        '"' => ('"', &rest[1..]),
        '\'' => ('\'', &rest[1..]),
        _ => (' ', rest),
    };
    Some(unescape(body.split(q).next().unwrap_or("")))
}

fn unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium() {
        let j = r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Barre","children":[
            {"type":"url","name":"Rust","url":"https://rust-lang.org"},
            {"type":"folder","name":"Dev","children":[{"type":"url","name":"GH","url":"https://github.com"}]}]},
            "other":{"type":"folder","name":"Autres","children":[]}}}"#;
        let t = parse_chromium(j).unwrap();
        let mut b = Bookmarks::default();
        assert_eq!(b.import("Chrome", t), 2);
        assert!(b.find_url("https://github.com").is_some());
        assert_eq!(b.items.iter().filter(|i| i.is_folder()).count(), 3); // racine importée + Barre + Dev
    }

    #[test]
    fn html() {
        let h = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p>
            <DT><H3>Travail</H3><DL><p><DT><A HREF="https://a.test/?x=1&amp;y=2" ADD_DATE="1">A &amp; B</A></DL><p>
            <DT><A HREF='https://b.test'>B</A></DL>"#;
        let t = parse_html(h);
        assert_eq!(
            t,
            vec![
                Node::Folder { title: "Travail".into(), children: vec![Node::Link { title: "A & B".into(), url: "https://a.test/?x=1&y=2".into() }] },
                Node::Link { title: "B".into(), url: "https://b.test".into() },
            ]
        );
    }

    #[test]
    fn lz4() {
        // « abcabcabcabc » : 3 littéraux puis une copie de 9 octets à distance 3
        let block = [0x35, b'a', b'b', b'c', 3, 0, 0x00];
        let mut data = b"mozLz40\0".to_vec();
        data.extend(12u32.to_le_bytes());
        data.extend(block);
        assert_eq!(mozlz4_decode(&data).unwrap(), b"abcabcabcabc");
    }

    #[test]
    fn tree_ops() {
        let mut b = Bookmarks { next_id: 1, items: vec![] };
        let f = b.add(None, "F", "");
        let g = b.add(Some(f), "G", "");
        let l = b.add(Some(g), "L", "https://l.test");
        b.move_to(f, Some(g)); // cycle refusé
        assert_eq!(b.items.iter().find(|i| i.id == f).unwrap().parent, None);
        b.remove(f);
        assert!(b.items.iter().all(|i| i.id != l));
    }
}
