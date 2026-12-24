//! Small window to choose the shortcuts that open the menu.

use eframe::egui::{self, Event, Key, PointerButton, RichText};

use crate::platform;
use crate::shortcut::{Button, Shortcut, Shortcuts};
use crate::theme::{self, ERROR, INK, MUTED, SURFACE};

pub fn run(taken: bool) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fares - Shortcut")
            .with_inner_size([460.0, 270.0])
            .with_resizable(false),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Fares - Shortcut",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Light);
            cc.egui_ctx.set_visuals(theme::visuals());
            let current = Shortcuts::load();
            let key = current.key.map(|k| k.to_string()).unwrap_or_default();
            let message = taken.then(|| {
                (false, format!("{key} is used by another program. Choose a different one."))
            });
            Ok(Box::new(Settings { current, recording: taken.then_some(false), message }))
        }),
    )
}

struct Settings {
    current: Shortcuts,
    /// Waiting for a key (false) or a mouse button (true)
    recording: Option<bool>,
    message: Option<(bool, String)>,
}

impl Settings {
    fn apply(&mut self, new: Shortcut) {
        if !new.is_safe() {
            self.message = Some((false, "Add Ctrl or Alt to that key, or use F1-F24.".into()));
        } else if ![self.current.key, self.current.mouse].contains(&Some(new)) && !platform::is_available(new) {
            self.message = Some((false, format!("{new} is used by another program.")));
        } else {
            let mut all = self.current;
            *(if new.is_mouse() { &mut all.mouse } else { &mut all.key }) = Some(new);
            self.save(all, format!("Saved. {new} opens the menu."));
        }
    }

    fn save(&mut self, all: Shortcuts, done: String) {
        self.message = Some(match all.save() {
            Ok(()) => {
                self.current = all;
                self.recording = None;
                (true, done)
            }
            Err(e) => (false, format!("Could not save: {e}")),
        });
    }

    fn row(&mut self, ui: &mut egui::Ui, mouse: bool) {
        let now = if mouse { self.current.mouse } else { self.current.key };
        let recording = self.recording == Some(mouse);
        ui.horizontal(|ui| {
            ui.set_height(44.0);
            ui.add_sized([76.0, 30.0], egui::Label::new(if mouse { "Mouse" } else { "Keyboard" }));
            let text = match now {
                _ if recording && mouse => "Press a button…".into(),
                _ if recording => "Press keys…".into(),
                Some(s) => s.to_string(),
                None => "None".into(),
            };
            let text = RichText::new(text).size(19.0).strong().color(if now.is_some() || recording { INK } else { MUTED });
            ui.add_sized([180.0, 30.0], egui::Label::new(text));
            if ui.button(if recording { "Cancel" } else { "Change" }).clicked() {
                self.recording = (!recording).then_some(mouse);
                self.message = None;
            }
            // One has to stay.
            let other = if mouse { self.current.key } else { self.current.mouse };
            if now.is_some() && other.is_some() && !recording && ui.button("Remove").clicked() {
                let mut all = self.current;
                *(if mouse { &mut all.mouse } else { &mut all.key }) = None;
                self.save(all, "Removed.".into());
            }
        });
    }
}

impl eframe::App for Settings {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(mouse) = self.recording {
            let new = ctx.input(|i| i.events.iter().filter_map(recorded).find(|s| s.is_mouse() == mouse));
            if let Some(new) = new {
                self.apply(new);
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(SURFACE).inner_margin(24.0))
            .show(ctx, |ui| {
                ui.label("Open the Fares menu with");
                ui.add_space(8.0);
                self.row(ui, false);
                self.row(ui, true);
                ui.add_space(8.0);
                ui.weak("Examples: Ctrl+Alt+F or F9; middle button, side buttons or Ctrl+middle button.");
                ui.add_space(8.0);
                if let Some((ok, message)) = &self.message {
                    ui.colored_label(if *ok { INK } else { ERROR }, message);
                }
            });
    }
}

fn recorded(event: &Event) -> Option<Shortcut> {
    let (button, m) = match event {
        Event::Key { key, pressed: true, repeat: false, modifiers, .. } => {
            (Button::Key(virtual_key(*key)?), modifiers)
        }
        Event::PointerButton { button, pressed: true, modifiers, .. } => {
            let button = match button {
                PointerButton::Middle => Button::Middle,
                PointerButton::Extra1 => Button::Mouse4,
                PointerButton::Extra2 => Button::Mouse5,
                _ => return None,
            };
            (button, modifiers)
        }
        _ => return None,
    };
    Some(Shortcut { ctrl: m.ctrl, alt: m.alt, shift: m.shift, win: false, button })
}

/// Reuses the parser: egui names letters, digits, F-keys, Space and Insert
/// the same way we do. The modifier only makes a bare letter acceptable.
fn virtual_key(key: Key) -> Option<u16> {
    match format!("Ctrl+{}", key.name()).parse::<Shortcut>().ok()?.button {
        Button::Key(vk) => Some(vk),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_egui_keys() {
        assert_eq!(virtual_key(Key::F), Some(0x46));
        assert_eq!(virtual_key(Key::Num3), Some(0x33));
        assert_eq!(virtual_key(Key::F9), Some(0x78));
        assert_eq!(virtual_key(Key::Space), Some(0x20));
        assert_eq!(virtual_key(Key::Escape), None);
    }
}
