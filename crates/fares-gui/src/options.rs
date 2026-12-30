//! Small window to choose which options the first ring shows, and where that is saved.

use std::path::{Path, PathBuf};

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Id, Key, Rect, Rounding, ViewportCommand};

use crate::shortcut::Shortcuts;
use crate::theme::{self, ERROR, INK, MUTED, SURFACE};
use crate::window::{self, BAR, CLICK, MARGIN};

/// The options of the first ring, in its order.
pub const OPTIONS: [&str; 6] = ["Image", "Video", "PDF", "Clipboard", "Code", "Notes"];
const ABOUT: [&str; 6] = [
    "Crop, resize, convert, draw, screenshot, color",
    "Cut, save a frame, convert",
    "Pages, merge, split, to images",
    "What you copied before",
    "Projects, ports, generated values",
    "Text that calculates, with boxes and arrows",
];
const ROW: f32 = 50.0;

/// Which ones are shown. There is always one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shown(pub [bool; 6]);

impl Default for Shown {
    fn default() -> Self {
        Self([true; 6])
    }
}

impl Shown {
    fn file() -> Option<PathBuf> {
        Some(Shortcuts::file()?.with_file_name("options.txt"))
    }

    pub fn load() -> Self {
        Self::file().map_or_else(Self::default, |f| Self::read(&f))
    }

    /// The file has a line for each hidden one, so that new ones are shown.
    fn read(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let hidden = |name: &str| text.lines().any(|l| l.trim().strip_prefix("hide=").is_some_and(|n| n.eq_ignore_ascii_case(name)));
        let shown = Self(OPTIONS.map(|o| !hidden(o)));
        if shown.0.contains(&true) { shown } else { Self::default() }
    }

    fn write(self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let hidden = OPTIONS.iter().zip(self.0).filter(|o| !o.1).map(|o| format!("hide={}\n", o.0));
        std::fs::write(file, hidden.collect::<String>())
    }
}

pub fn run() -> eframe::Result<()> {
    let mut options = window::options();
    let size = [400.0, BAR + 46.0 + ROW * 6.0 + 62.0];
    options.viewport = options.viewport.with_title("Options").with_inner_size(size).with_resizable(false);
    eframe::run_native(
        "Fares Options",
        options,
        Box::new(|cc| {
            window::soften(cc);
            let file = Shown::file().ok_or("the settings folder is unknown")?;
            Ok(Box::new(Options::new(&cc.egui_ctx, file)))
        }),
    )
}

struct Options {
    file: PathBuf,
    shown: Shown,
    current: usize,
    message: Option<String>,
}

impl Options {
    fn new(ctx: &egui::Context, file: PathBuf) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(theme::visuals());
        Self { shown: Shown::read(&file), file, current: 0, message: None }
    }

    fn switch(&mut self, i: usize) {
        let mut new = self.shown;
        new.0[i] = !new.0[i];
        self.current = i;
        self.message = if !new.0.contains(&true) {
            Some("One option has to stay.".into())
        } else if let Err(e) = new.write(&self.file) {
            Some(format!("Could not save: {e}"))
        } else {
            self.shown = new;
            None
        };
    }

    fn frame(&mut self, ctx: &egui::Context) {
        if window::escape(ctx, false) {
            return ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        for (key, _) in window::pressed(ctx) {
            match key {
                Key::ArrowDown => self.current = (self.current + 1) % 6,
                Key::ArrowUp => self.current = (self.current + 5) % 6,
                Key::Space | Key::Enter => self.switch(self.current),
                _ => {
                    let numbers = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6];
                    if let Some(i) = numbers.iter().position(|k| *k == key) {
                        self.switch(i);
                    }
                }
            }
        }
        egui::CentralPanel::default().frame(window::surface(ctx)).show(ctx, |ui| {
            let whole = ui.max_rect();
            let p = ui.painter().clone();
            let top = whole.min + vec2(MARGIN + 4.0, BAR + 14.0);
            p.text(top, Align2::LEFT_CENTER, "Show in the ring", FontId::proportional(18.0), INK);
            for (i, name) in OPTIONS.into_iter().enumerate() {
                let min = pos2(whole.min.x + MARGIN - 8.0, whole.min.y + BAR + 38.0 + ROW * i as f32);
                let r = Rect::from_min_size(min, vec2(whole.width() - 2.0 * MARGIN + 16.0, ROW - 4.0));
                let resp = ui.interact(r, Id::new(("option", i)), CLICK);
                if resp.clicked() {
                    self.switch(i);
                }
                if i == self.current || resp.hovered() {
                    p.rect_filled(r, 10.0, Color32::from_gray(if i == self.current { 244 } else { 249 }));
                }
                let on = self.shown.0[i];
                let left = r.left_center() + vec2(12.0, 0.0);
                p.text(left - vec2(0.0, 9.0), Align2::LEFT_CENTER, name, FontId::proportional(15.0), if on { INK } else { MUTED });
                p.text(left + vec2(0.0, 9.0), Align2::LEFT_CENTER, ABOUT[i], FontId::proportional(11.5), MUTED);
                let switch = Rect::from_center_size(r.right_center() - vec2(32.0, 0.0), vec2(38.0, 21.0));
                p.rect_filled(switch, Rounding::same(10.5), if on { INK } else { Color32::from_gray(205) });
                let x = if on { switch.max.x - 10.5 } else { switch.min.x + 10.5 };
                p.circle_filled(pos2(x, switch.center().y), 7.5, SURFACE);
            }
            let (text, color) = match &self.message {
                Some(m) => (m.as_str(), ERROR),
                None => ("Used the next time the ring opens  ·  F1 for keys", MUTED),
            };
            p.text(whole.center_bottom() - vec2(0.0, 26.0), Align2::CENTER_CENTER, text, FontId::proportional(12.5), color);
            window::chrome_fixed(ui, whole);
        });
        window::help(ctx, &[("Up, Down", "Choose"), ("Space", "Show or hide"), ("1 to 6", "Show or hide that one")]);
    }
}

impl eframe::App for Options {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        window::clear_color()
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.frame(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_and_remembers_but_never_everything() {
        let file = std::env::temp_dir().join(format!("fares-options-{}/options.txt", std::process::id()));
        let ctx = egui::Context::default();
        let mut o = Options::new(&ctx, file.clone());
        assert_eq!(o.shown, Shown::default());
        let press = |o: &mut Options, key| {
            let modifiers = egui::Modifiers::NONE;
            let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            let _ = ctx.run(egui::RawInput { events: vec![event(true), event(false)], ..Default::default() }, |c| o.frame(c));
        };
        press(&mut o, Key::Num2);
        press(&mut o, Key::ArrowDown);
        press(&mut o, Key::Space);
        assert_eq!(Shown::read(&file).0, [true, false, false, true, true, true]);
        for key in [Key::Num1, Key::Num4, Key::Num5, Key::Num6] {
            press(&mut o, key);
        }
        assert!(o.message.is_some());
        assert_eq!(Shown::read(&file).0, [false, false, false, false, false, true]);
        press(&mut o, Key::Num2);
        assert!(o.message.is_none() && Shown::read(&file).0[1]);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
