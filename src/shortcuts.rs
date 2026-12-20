//! Raccourcis clavier configurables.
//!
//! Les touches sont interceptées *avant* la page via l'évènement WebView2
//! `AcceleratorKeyPressed`, donc elles fonctionnent même si le site capture le clavier.

use std::collections::{BTreeMap, HashMap};

pub const MOD_CTRL: u8 = 1;
pub const MOD_SHIFT: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_WIN: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Combo {
    pub mods: u8,
    pub vk: u32,
}

fn key_vk(name: &str) -> Option<u32> {
    let n = name.trim();
    let up = n.to_ascii_uppercase();
    if up.len() == 1 {
        let c = up.as_bytes()[0];
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    if let Some(num) = up.strip_prefix('F') {
        if let Ok(f) = num.parse::<u32>() {
            if (1..=24).contains(&f) {
                return Some(0x70 + f - 1);
            }
        }
    }
    if let Some(num) = up.strip_prefix("NUM") {
        if let Ok(d) = num.parse::<u32>() {
            if d <= 9 {
                return Some(0x60 + d);
            }
        }
    }
    Some(match up.as_str() {
        "TAB" => 0x09,
        "ENTER" | "RETURN" => 0x0D,
        "ESC" | "ESCAPE" => 0x1B,
        "SPACE" => 0x20,
        "PAGEUP" => 0x21,
        "PAGEDOWN" => 0x22,
        "END" => 0x23,
        "HOME" => 0x24,
        "LEFT" => 0x25,
        "UP" => 0x26,
        "RIGHT" => 0x27,
        "DOWN" => 0x28,
        "INSERT" => 0x2D,
        "DELETE" | "DEL" => 0x2E,
        "BACKSPACE" => 0x08,
        "COMMA" | "," => 0xBC,
        "PERIOD" | "." => 0xBE,
        "MINUS" | "-" => 0xBD,
        "PLUS" | "EQUAL" | "=" => 0xBB,
        "SLASH" | "/" => 0xBF,
        "SEMICOLON" | ";" => 0xBA,
        "BACKQUOTE" | "`" => 0xC0,
        "BRACKETLEFT" | "[" => 0xDB,
        "BRACKETRIGHT" | "]" => 0xDD,
        "BACKSLASH" | "\\" => 0xDC,
        "QUOTE" | "'" => 0xDE,
        "BROWSERBACK" => 0xA6,
        "BROWSERFORWARD" => 0xA7,
        "BROWSERREFRESH" => 0xA8,
        "BROWSERHOME" => 0xAC,
        _ => return None,
    })
}

pub fn parse(spec: &str) -> Option<Combo> {
    let mut mods = 0u8;
    let mut vk = None;
    for part in spec.split('+') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmdorctrl" => mods |= MOD_CTRL,
            "shift" => mods |= MOD_SHIFT,
            "alt" | "option" => mods |= MOD_ALT,
            "win" | "meta" | "super" => mods |= MOD_WIN,
            _ => vk = key_vk(p),
        }
    }
    vk.map(|vk| Combo { mods, vk })
}

#[derive(Default, Clone)]
pub struct Keymap {
    map: HashMap<Combo, String>,
}

impl Keymap {
    pub fn from_config(bindings: &BTreeMap<String, Vec<String>>) -> Self {
        let mut map = HashMap::new();
        for (action, specs) in bindings {
            for s in specs {
                if let Some(c) = parse(s) {
                    map.insert(c, action.clone());
                }
            }
        }
        Self { map }
    }

    pub fn lookup(&self, combo: Combo) -> Option<&str> {
        self.map.get(&combo).map(|s| s.as_str())
    }
}

thread_local! {
    /// Dernier appui vu pour Ctrl / Shift / Alt / Win (via les évènements WebView2 eux-mêmes).
    static SEEN: std::cell::Cell<[Option<std::time::Instant>; 4]> = const { std::cell::Cell::new([None; 4]) };
}

fn mod_index(vk: u32) -> Option<usize> {
    match vk {
        0x11 | 0xA2 | 0xA3 => Some(0),
        0x10 | 0xA0 | 0xA1 => Some(1),
        0x12 | 0xA4 | 0xA5 => Some(2),
        0x5B | 0x5C => Some(3),
        _ => None,
    }
}

/// Mémorise l'appui / le relâchement d'un modificateur. Renvoie true si `vk` est un modificateur.
pub fn track_modifier(vk: u32, down: bool) -> bool {
    let Some(i) = mod_index(vk) else { return false };
    SEEN.with(|s| {
        let mut v = s.get();
        v[i] = down.then(std::time::Instant::now);
        s.set(v);
    });
    true
}

/// Modificateurs actifs : état physique OU appui récent vu dans les évènements
/// (les évènements WebView2 arrivent de façon asynchrone, la touche peut déjà être relâchée).
pub fn effective_mods(alt_from_event: bool) -> u8 {
    let mut m = current_mods();
    if alt_from_event {
        m |= MOD_ALT;
    }
    let seen = SEEN.with(|s| s.get());
    let bits = [MOD_CTRL, MOD_SHIFT, MOD_ALT, MOD_WIN];
    for (i, t) in seen.iter().enumerate() {
        if t.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(400)) {
            m |= bits[i];
        }
    }
    // Les appuis mémorisés ne servent qu'à une seule combinaison : sans cela, taper du texte
    // juste après Ctrl+L serait interprété comme Ctrl+lettre.
    SEEN.with(|s| s.set([None; 4]));
    m
}

/// Lit l'état physique des modificateurs.
pub fn current_mods() -> u8 {
    // GetAsyncKeyState : le clavier est reçu par le processus de rendu de WebView2,
    // l'état « par thread » de GetKeyState ne verrait donc pas les modificateurs.
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let down = |vk: i32| unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 };
    let mut m = 0;
    if down(0x11) {
        m |= MOD_CTRL;
    }
    if down(0x10) {
        m |= MOD_SHIFT;
    }
    if down(0x12) {
        m |= MOD_ALT;
    }
    if down(0x5B) || down(0x5C) {
        m |= MOD_WIN;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses() {
        assert_eq!(parse("Ctrl+Shift+T"), Some(Combo { mods: MOD_CTRL | MOD_SHIFT, vk: b'T' as u32 }));
        assert_eq!(parse("F12"), Some(Combo { mods: 0, vk: 0x7B }));
        assert_eq!(parse("Ctrl+Comma"), Some(Combo { mods: MOD_CTRL, vk: 0xBC }));
        assert_eq!(parse("Alt+Left"), Some(Combo { mods: MOD_ALT, vk: 0x25 }));
        assert!(parse("Ctrl+Nope").is_none());
    }
}
