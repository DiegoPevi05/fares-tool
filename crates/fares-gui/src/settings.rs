//! Small window to choose the shortcut that opens the menu.

use eframe::egui::{self, Event, Key, PointerButton, RichText};

use crate::platform;
use crate::shortcut::{Button, Shortcut};
use crate::theme::{self, ERROR, INK, SURFACE};

pub fn run(taken: bool) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fares - Shortcut")
            .with_inner_size([420.0, 270.0])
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
            let current = Shortcut::load();
            let message = taken.then(|| {
                (false, format!("{current} is used by another program. Choose a different one."))
            });
            Ok(Box::new(Settings { current, recording: taken, message }))
        }),
    )
}

struct Settings {
    current: Shortcut,
    recording: bool,
    message: Option<(bool, String)>,
}

impl Settings {
    fn apply(&mut self, new: Shortcut) {
        self.message = Some(if !new.is_safe() {
            (false, "Add Ctrl or Alt to that key, or use F1-F24.".into())
        } else if new != self.current && !platform::is_available(new) {
            (false, format!("{new} is used by another program."))
        } else {
            match new.save() {
                Ok(()) => {
                    self.current = new;
                    self.recording = false;
                    (true, format!("Saved. {new} opens the menu."))
                }
                Err(e) => (false, format!("Could not save: {e}")),
            }
        });
    }
}

impl eframe::App for Settings {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.recording {
            if let Some(new) = ctx.input(|i| i.events.iter().find_map(recorded)) {
                self.apply(new);
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(SURFACE).inner_margin(24.0))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label("Open the Fares menu with");
                    ui.add_space(10.0);
                    let text = if self.recording {
                        "Press keys or a mouse button…".to_owned()
                    } else {
                        self.current.to_string()
                    };
                    ui.label(RichText::new(text).size(24.0).strong().color(INK));
                    ui.add_space(14.0);
                    if ui.button(if self.recording { "Cancel" } else { "Change shortcut" }).clicked() {
                        self.recording = !self.recording;
                        self.message = None;
                    }
                    ui.add_space(14.0);
                    ui.weak("Examples: Ctrl+Alt+F, F9, middle button, side buttons, Ctrl+middle button.");
                    ui.add_space(10.0);
                    if let Some((ok, message)) = &self.message {
                        let color = if *ok {
                            INK
                        } else {
                            ERROR
                        };
                        ui.colored_label(color, message);
                    }
                });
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
