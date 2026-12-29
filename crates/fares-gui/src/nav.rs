//! Moving around the ring with the keyboard: which key does what. The same list serves
//! the menu, which gets its keys from the system, and the rings inside our windows.

use eframe::egui::{self, Key};

use crate::shortcut::virtual_key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    Choose,
    Back,
    Next,
    Previous,
    /// Choose this slice at once, 0 = the first.
    Number(usize),
}

impl Nav {
    /// Whether holding the key down repeats it.
    pub fn repeats(self) -> bool {
        !matches!(self, Self::Choose | Self::Back | Self::Number(_))
    }
}

/// The ones that can get another key too, with their names in the settings file.
pub const OWN: [(Nav, &str); 6] = [
    (Nav::Up, "Up"),
    (Nav::Down, "Down"),
    (Nav::Left, "Left"),
    (Nav::Right, "Right"),
    (Nav::Choose, "Choose"),
    (Nav::Back, "Back"),
];

/// Keys chosen by the user, in the order of `OWN`. The usual ones keep working.
pub type OwnKeys = [Option<u16>; 6];

const FIXED: [(u16, bool, Nav); 9] = [
    (0x26, false, Nav::Up),
    (0x28, false, Nav::Down),
    (0x25, false, Nav::Left),
    (0x27, false, Nav::Right),
    (0x0D, false, Nav::Choose),
    (0x20, false, Nav::Choose),
    (0x08, false, Nav::Back),
    (0x09, false, Nav::Next),
    (0x09, true, Nav::Previous),
];

/// Windows key code, whether with Shift, and what it does.
pub fn all(own: &OwnKeys) -> Vec<(u16, bool, Nav)> {
    let mut out: Vec<_> = own.iter().zip(OWN).filter_map(|(k, (nav, _))| Some(((*k)?, false, nav))).collect();
    // Also those of the number pad
    let numbers = (0..8).flat_map(|n| [0x31, 0x61].map(|first| (first + n as u16, false, Nav::Number(n))));
    for key in FIXED.into_iter().chain(numbers) {
        if !out.iter().any(|k| (k.0, k.1) == (key.0, key.1)) {
            out.push(key);
        }
    }
    out
}

/// Whether the key always does something in the ring, so it cannot be chosen.
pub fn is_fixed(key: u16) -> bool {
    all(&[None; 6]).iter().any(|k| k.0 == key)
}

fn code(key: Key) -> Option<u16> {
    Some(match key {
        Key::ArrowUp => 0x26,
        Key::ArrowDown => 0x28,
        Key::ArrowLeft => 0x25,
        Key::ArrowRight => 0x27,
        Key::Enter => 0x0D,
        Key::Backspace => 0x08,
        Key::Tab => 0x09,
        other => return virtual_key(other),
    })
}

/// Pressed in one of our windows since the last frame.
pub fn pressed(ctx: &egui::Context, own: &OwnKeys) -> Vec<Nav> {
    let keys = all(own);
    ctx.input(|i| {
        let nav = |e: &egui::Event| {
            let egui::Event::Key { key, pressed: true, repeat, modifiers, .. } = e else { return None };
            if modifiers.ctrl || modifiers.alt || modifiers.command {
                return None;
            }
            let code = code(*key)?;
            let nav = keys.iter().find(|k| (k.0, k.1) == (code, modifiers.shift))?.2;
            (!repeat || nav.repeats()).then_some(nav)
        };
        i.events.iter().filter_map(nav).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_keys_come_on_top_of_the_usual_ones() {
        let mut own = [None; 6];
        own[0] = Some(b'K' as u16);
        let keys = all(&own);
        assert_eq!(keys.iter().filter(|k| k.2 == Nav::Up).count(), 2);
        assert!(keys.contains(&(0x33, false, Nav::Number(2))) && keys.contains(&(0x63, false, Nav::Number(2))));
        for (i, a) in keys.iter().enumerate() {
            assert!(keys[i + 1..].iter().all(|b| (a.0, a.1) != (b.0, b.1)), "{a:?} twice");
        }
        assert!(is_fixed(0x26) && is_fixed(b'1' as u16) && !is_fixed(b'K' as u16));
    }
}
