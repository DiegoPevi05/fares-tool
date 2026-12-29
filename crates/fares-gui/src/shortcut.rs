//! The shortcuts that open the menu and that go back, each with one of the keyboard and one of
//! the mouse: parsing, display, and where they are saved.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use eframe::egui::Key;

use crate::nav::{is_fixed, OwnKeys, OWN};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Windows virtual-key code (letters, digits, F1-F24, Space, Insert).
    Key(u16),
    Middle,
    /// The side buttons, usually "back" and "forward".
    Mouse4,
    Mouse5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub button: Button,
}

const VK_SPACE: u16 = 0x20;
const VK_INSERT: u16 = 0x2D;
const VK_F1: u16 = 0x70;

impl Default for Shortcut {
    fn default() -> Self {
        Self { ctrl: true, alt: true, shift: false, win: false, button: Button::Key(b'F' as u16) }
    }
}

impl Shortcut {
    pub fn is_mouse(self) -> bool {
        !matches!(self.button, Button::Key(_))
    }

    /// A bare letter or Shift+letter would make normal typing impossible.
    pub fn is_safe(self) -> bool {
        match self.button {
            Button::Key(vk) => self.ctrl || self.alt || self.win || vk >= VK_F1,
            _ => true,
        }
    }

}

/// At least one of those that open the menu is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcuts {
    pub key: Option<Shortcut>,
    pub mouse: Option<Shortcut>,
    /// To the previous ring, or to the last one with the menu closed.
    pub back_key: Option<Shortcut>,
    pub back_mouse: Option<Shortcut>,
    /// More keys to move around the ring
    pub ring: OwnKeys,
}

const BACK: Shortcut = Shortcut { ctrl: false, alt: false, shift: false, win: false, button: Button::Mouse4 };

impl Default for Shortcuts {
    fn default() -> Self {
        Self { key: Some(Shortcut::default()), mouse: None, back_key: None, back_mouse: Some(BACK), ring: [None; 6] }
    }
}

impl Shortcuts {
    pub fn file() -> Option<PathBuf> {
        #[cfg(windows)]
        let base = PathBuf::from(std::env::var_os("APPDATA")?);
        #[cfg(not(windows))]
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
        Some(base.join("fares").join("shortcut.txt"))
    }

    /// The saved shortcuts, or the default if there are none or they are invalid.
    pub fn load() -> Self {
        Self::file().and_then(|p| std::fs::read_to_string(p).ok()).map_or_else(Self::default, |s| Self::parse(&s))
    }

    pub fn save(self) -> std::io::Result<()> {
        let path = Self::file().ok_or_else(|| std::io::Error::other("the settings folder is unknown"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_string())
    }

    pub fn all(self) -> [Option<Shortcut>; 4] {
        [self.key, self.mouse, self.back_key, self.back_mouse]
    }

    fn parse(text: &str) -> Self {
        let mut out = Self { key: None, mouse: None, ..Self::default() };
        for line in text.lines() {
            let (name, value) = line.split_once('=').unwrap_or(("", line));
            let new = value.parse::<Shortcut>().ok();
            let (key, mouse) = (new.filter(|s| !s.is_mouse()), new.filter(|s| s.is_mouse()));
            match name.trim() {
                // Written when there was only one. The keyboard works as well now.
                "" if new.is_some() => (out.key, out.mouse) = (key.or(Some(Shortcut::default())), mouse),
                "keyboard" => out.key = key,
                "mouse" => out.mouse = mouse,
                "back-keyboard" => out.back_key = key,
                "back-mouse" => out.back_mouse = mouse,
                other => {
                    let ring = other.strip_prefix("ring-");
                    if let Some(i) = ring.and_then(|n| OWN.iter().position(|o| o.1.eq_ignore_ascii_case(n))) {
                        out.ring[i] = key_code(value).filter(|k| !is_fixed(*k) && !out.ring.contains(&Some(*k)));
                    }
                }
            }
        }
        if out.key.is_none() && out.mouse.is_none() {
            out.key = Some(Shortcut::default());
        }
        // Opening is more important.
        out.back_key = out.back_key.filter(|s| out.key != Some(*s));
        out.back_mouse = out.back_mouse.filter(|s| out.mouse != Some(*s));
        out
    }
}

impl fmt::Display for Shortcuts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, s) in ["keyboard", "mouse", "back-keyboard", "back-mouse"].into_iter().zip(self.all()) {
            match s {
                Some(s) => writeln!(f, "{name}={s}")?,
                None => writeln!(f, "{name}=none")?,
            }
        }
        for (key, (_, name)) in self.ring.iter().zip(OWN) {
            if let Some(key) = key {
                writeln!(f, "ring-{}={}", name.to_lowercase(), key_name(*key))?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.win, "Win+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        match self.button {
            Button::Middle => f.write_str("Middle"),
            Button::Mouse4 => f.write_str("Mouse4"),
            Button::Mouse5 => f.write_str("Mouse5"),
            Button::Key(VK_SPACE) => f.write_str("Space"),
            Button::Key(VK_INSERT) => f.write_str("Insert"),
            Button::Key(vk) if vk >= VK_F1 => write!(f, "F{}", vk - VK_F1 + 1),
            Button::Key(vk) => write!(f, "{}", vk as u8 as char),
        }
    }
}

impl FromStr for Shortcut {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut out = Self { ctrl: false, alt: false, shift: false, win: false, button: Button::Middle };
        let parts: Vec<String> = s.trim().split('+').map(|p| p.trim().to_ascii_lowercase()).collect();
        let (last, modifiers) = parts.split_last().ok_or("empty shortcut")?;
        for m in modifiers {
            match m.as_str() {
                "ctrl" => out.ctrl = true,
                "alt" => out.alt = true,
                "shift" => out.shift = true,
                "win" => out.win = true,
                other => return Err(format!("unknown modifier '{other}'")),
            }
        }
        let bytes = last.as_bytes();
        out.button = match last.as_str() {
            "middle" => Button::Middle,
            "mouse4" => Button::Mouse4,
            "mouse5" => Button::Mouse5,
            "space" => Button::Key(VK_SPACE),
            "insert" => Button::Key(VK_INSERT),
            _ if bytes.len() == 1 && bytes[0].is_ascii_alphanumeric() => {
                Button::Key(bytes[0].to_ascii_uppercase() as u16)
            }
            _ => match last.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
                Some(n @ 1..=24) => Button::Key(VK_F1 + n - 1),
                _ => return Err(format!("unknown key '{last}'")),
            },
        };
        if out.is_safe() {
            Ok(out)
        } else {
            Err("add Ctrl, Alt or Win to this key".into())
        }
    }
}

/// One key by itself, such as "K" or "F9".
pub fn key_code(name: &str) -> Option<u16> {
    // The modifier only makes a bare letter acceptable.
    match format!("Ctrl+{}", name.trim()).parse::<Shortcut>().ok()?.button {
        Button::Key(vk) => Some(vk),
        _ => None,
    }
}

pub fn key_name(vk: u16) -> String {
    Shortcut { ctrl: false, alt: false, shift: false, win: false, button: Button::Key(vk) }.to_string()
}

/// egui names letters, digits, F-keys, Space and Insert the same way we do.
pub fn virtual_key(key: Key) -> Option<u16> {
    key_code(key.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for s in ["Ctrl+Alt+F", "Mouse4", "Ctrl+Middle", "Shift+F9", "F24", "Alt+Space", "Win+Shift+3"] {
            let parsed: Shortcut = s.parse().unwrap();
            assert_eq!(parsed.to_string().parse::<Shortcut>().unwrap(), parsed, "{s}");
        }
        assert_eq!(Shortcut::default().to_string(), "Ctrl+Alt+F");
    }

    #[test]
    fn one_for_the_keyboard_and_one_for_the_mouse() {
        let s = |t: &str| t.parse::<Shortcut>().ok();
        let both = Shortcuts { key: s("Ctrl+Alt+F"), mouse: s("Mouse5"), ..Default::default() };
        assert_eq!(Shortcuts::parse("Mouse5"), both, "the file of earlier versions");
        assert_eq!(Shortcuts::parse("F9"), Shortcuts { key: s("F9"), ..Default::default() });
        for t in [both, Shortcuts { key: None, ..both }, Shortcuts { mouse: None, ..both }] {
            assert_eq!(Shortcuts::parse(&t.to_string()), t);
        }
        for t in ["", "keyboard=none\nmouse=none\n", "keyboard=Mouse4", "nonsense"] {
            assert_eq!(Shortcuts::parse(t), Shortcuts::default(), "{t}");
        }
    }

    #[test]
    fn going_back_has_its_own_shortcuts() {
        let s = |t: &str| t.parse::<Shortcut>().ok();
        let old = Shortcuts::parse("keyboard=Ctrl+Alt+F\nmouse=Mouse5\n");
        assert_eq!((old.back_key, old.back_mouse), (None, s("Mouse4")), "files without it");
        assert_eq!(Shortcuts::parse("Mouse4").back_mouse, None, "opens the menu already");
        for (back_key, back_mouse) in [(None, None), (s("Ctrl+Alt+B"), None), (s("F9"), s("Ctrl+Middle"))] {
            let t = Shortcuts { back_key, back_mouse, ..old };
            assert_eq!(Shortcuts::parse(&t.to_string()), t);
        }
    }

    #[test]
    fn keys_for_the_ring_are_saved_too() {
        let mut s = Shortcuts::default();
        s.ring = [Some(b'K' as u16), Some(b'J' as u16), Some(b'H' as u16), Some(b'L' as u16), Some(0x78), None];
        assert!(s.to_string().contains("ring-up=K\n") && s.to_string().contains("ring-choose=F9\n"));
        assert_eq!(Shortcuts::parse(&s.to_string()), s);
        // Not twice, and not one that does something already
        let odd = Shortcuts::parse("ring-up=K\nring-down=K\nring-left=1\nring-right=Mouse4\nring-wrong=X\n");
        assert_eq!(odd.ring, [Some(b'K' as u16), None, None, None, None, None]);
    }

    #[test]
    fn maps_egui_keys() {
        assert_eq!(virtual_key(Key::F), Some(0x46));
        assert_eq!(virtual_key(Key::Num3), Some(0x33));
        assert_eq!(virtual_key(Key::F9), Some(0x78));
        assert_eq!(virtual_key(Key::Space), Some(0x20));
        assert_eq!(virtual_key(Key::Escape), None);
    }

    #[test]
    fn rejects_unusable_shortcuts() {
        for s in ["", "f", "Shift+A", "Ctrl+", "F25", "Hyper+A", "Ctrl+é"] {
            assert!(s.parse::<Shortcut>().is_err(), "{s}");
        }
    }
}
