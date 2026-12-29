//! Copying where an image was saved, to paste it in code.

use std::path::{Path, PathBuf};

use eframe::egui::{self, pos2, Align2, Area, FontId, Id, Order, Rounding};
use tool_code::projects::{self, List};

use crate::shortcut::Shortcuts;
use crate::theme::{INK, MUTED, SURFACE};
use crate::window::{BAR, CLICK};

/// What is copied after saving.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CopyPath {
    Off,
    /// From the folder of the project, or the full one outside of projects
    #[default]
    Relative,
    Full,
}

impl CopyPath {
    pub const ALL: [Self; 3] = [Self::Off, Self::Relative, Self::Full];

    fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Relative => "Relative",
            Self::Full => "Full",
        }
    }

    fn file() -> Option<PathBuf> {
        // Tests leave the choice of the user alone.
        if cfg!(test) { None } else { Some(Shortcuts::file()?.with_file_name("copy-path.txt")) }
    }

    /// The choice of the last time.
    pub fn load() -> Self {
        Self::file().and_then(|f| std::fs::read_to_string(f).ok()).map_or_else(Self::default, |s| Self::parse(&s))
    }

    fn parse(text: &str) -> Self {
        Self::ALL.into_iter().find(|c| c.label().eq_ignore_ascii_case(text.trim())).unwrap_or_default()
    }

    pub fn save(self) -> std::io::Result<()> {
        let Some(file) = Self::file() else { return Ok(()) };
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(file, self.label())
    }

    /// The text to copy for `file`.
    pub fn text(self, file: &Path) -> Option<String> {
        if self == Self::Off {
            return None;
        }
        let known = List::of_user().map(|l| l.load()).unwrap_or_default();
        let (full, relative) = projects::paths(file, &known)?;
        Some(relative.filter(|_| self == Self::Relative).unwrap_or(full))
    }
}

/// The choice, at the left of the title bar. True when it was changed.
pub fn choice(ctx: &egui::Context, now: &mut CopyPath) -> bool {
    let before = *now;
    Area::new(Id::new("copy path")).sense(CLICK).order(Order::Middle).fixed_pos(pos2(14.0, 7.0)).show(ctx, |ui| {
        ui.set_height(BAR - 10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let font = FontId::proportional(12.5);
            let title = ui.painter().layout_no_wrap("Copy path (Y)".into(), font.clone(), MUTED);
            let (r, _) = ui.allocate_exact_size(title.size() + egui::vec2(6.0, 0.0), egui::Sense::hover());
            ui.painter().galley(r.min, title, MUTED);
            for c in CopyPath::ALL {
                let width = ui.painter().layout_no_wrap(c.label().into(), font.clone(), INK).size().x;
                let (r, resp) = ui.allocate_exact_size(egui::vec2(width + 12.0, 19.0), CLICK);
                let resp = resp.on_hover_text(match c {
                    CopyPath::Off => "Copy nothing after saving  (Y)",
                    CopyPath::Relative => "After saving, copy the path from the project folder,\nor the whole path outside of projects  (Y)",
                    CopyPath::Full => "After saving, copy the whole path  (Y)",
                });
                let ink = if c == *now { SURFACE } else if resp.hovered() { INK } else { MUTED };
                if c == *now {
                    ui.painter().rect_filled(r, Rounding::same(5.0), INK);
                }
                ui.painter().text(r.center(), Align2::CENTER_CENTER, c.label(), font.clone(), ink);
                if resp.clicked() {
                    *now = c;
                }
            }
        });
    });
    *now != before
}

#[cfg_attr(test, allow(dead_code))]
pub fn put(text: &str) -> Result<(), String> {
    #[cfg(windows)]
    return tool_clipboard::write(&tool_clipboard::Content::Text(text.into())).map_err(|e| e.to_string());
    #[cfg(not(windows))]
    crate::linux::copy(text).map_err(|e| format!("Cannot copy: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_read_again() {
        for c in CopyPath::ALL {
            assert_eq!(CopyPath::parse(&format!("{}\n", c.label())), c);
        }
        assert_eq!(CopyPath::parse("something else"), CopyPath::Relative);
    }
}
