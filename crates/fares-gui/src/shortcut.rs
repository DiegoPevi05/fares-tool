//! The shortcut that opens the menu: parsing, display, and where it is saved.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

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

    pub fn file() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")?;
        Some(PathBuf::from(base).join("fares").join("shortcut.txt"))
    }

    /// The saved shortcut, or the default if there is none or it is invalid.
    pub fn load() -> Self {
        Self::file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| s.parse().ok())
            .unwrap_or_default()
    }

    pub fn save(self) -> std::io::Result<()> {
        let path = Self::file().ok_or_else(|| std::io::Error::other("APPDATA is not set"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_string())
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
    fn rejects_unusable_shortcuts() {
        for s in ["", "f", "Shift+A", "Ctrl+", "F25", "Hyper+A", "Ctrl+é"] {
            assert!(s.parse::<Shortcut>().is_err(), "{s}");
        }
    }
}
