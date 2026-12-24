//! Small window to choose the shortcuts that open the menu and that go back.

use eframe::egui::{self, Event, Key, PointerButton, RichText, ViewportCommand};

use crate::platform;
use crate::shortcut::{Button, Shortcut, Shortcuts};
use crate::theme::{self, ERROR, INK, MUTED, SURFACE};

const TITLE: &str = "Fares - Shortcut";
/// Title while waiting for a shortcut. Tells the launcher to leave the buttons to this window.
pub const RECORDING: &str = "Fares - Recording";

/// `taken`: the key to open (false) or go back (true) belongs to another program.
pub fn run(taken: Option<bool>) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([460.0, 430.0])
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
            let message = taken.map(|back| {
                let key = if back { current.back_key } else { current.key };
                let key = key.map(|k| k.to_string()).unwrap_or_default();
                (false, format!("{key} is used by another program. Choose a different one."))
            });
            Ok(Box::new(Settings { current, recording: taken.map(|back| Slot { back, mouse: false }), message }))
        }),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Slot {
    back: bool,
    mouse: bool,
}

impl Slot {
    fn of(self, all: &mut Shortcuts) -> &mut Option<Shortcut> {
        match (self.back, self.mouse) {
            (false, false) => &mut all.key,
            (false, true) => &mut all.mouse,
            (true, false) => &mut all.back_key,
            (true, true) => &mut all.back_mouse,
        }
    }
}

struct Settings {
    current: Shortcuts,
    /// Waiting for a key or a mouse button for this one
    recording: Option<Slot>,
    message: Option<(bool, String)>,
}

impl Settings {
    fn apply(&mut self, slot: Slot, new: Shortcut) {
        let mut all = self.current;
        let same = *slot.of(&mut all) == Some(new);
        if !new.is_safe() {
            self.message = Some((false, "Add Ctrl or Alt to that key, or use F1-F24.".into()));
        } else if !same && all.all().contains(&Some(new)) {
            let what = if slot.back { "opens the menu" } else { "goes back" };
            self.message = Some((false, format!("{new} already {what}.")));
        } else if !same && !platform::is_available(new) {
            self.message = Some((false, format!("{new} is used by another program.")));
        } else {
            *slot.of(&mut all) = Some(new);
            let what = if slot.back { "goes back" } else { "opens the menu" };
            self.save(all, format!("Saved. {new} {what}."));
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

    fn row(&mut self, ui: &mut egui::Ui, slot: Slot) {
        let now = *slot.of(&mut self.current);
        let recording = self.recording == Some(slot);
        ui.horizontal(|ui| {
            ui.set_height(44.0);
            ui.add_sized([76.0, 30.0], egui::Label::new(if slot.mouse { "Mouse" } else { "Keyboard" }));
            let text = match now {
                _ if recording && slot.mouse => "Press a button…".into(),
                _ if recording => "Press keys…".into(),
                Some(s) => s.to_string(),
                None => "None".into(),
            };
            let text = RichText::new(text).size(19.0).strong().color(if now.is_some() || recording { INK } else { MUTED });
            ui.add_sized([180.0, 30.0], egui::Label::new(text));
            if ui.button(if recording { "Cancel" } else { "Change" }).clicked() {
                self.recording = (!recording).then_some(slot);
                self.message = None;
            }
            // One that opens the menu has to stay.
            let needed = !slot.back && (self.current.key.is_none() || self.current.mouse.is_none());
            if now.is_some() && !needed && !recording && ui.button("Remove").clicked() {
                let mut all = self.current;
                *slot.of(&mut all) = None;
                self.save(all, "Removed.".into());
            }
        });
    }

    fn frame(&mut self, ctx: &egui::Context) {
        let before = self.recording;
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.recording.take().is_none() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
        }
        if let Some(slot) = self.recording {
            let new = ctx.input(|i| i.events.iter().filter_map(recorded).find(|s| s.is_mouse() == slot.mouse));
            if let Some(new) = new {
                self.apply(slot, new);
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(SURFACE).inner_margin(24.0))
            .show(ctx, |ui| {
                for (back, title) in [(false, "Open the Fares menu with"), (true, "Go back with")] {
                    ui.label(title);
                    ui.add_space(4.0);
                    self.row(ui, Slot { back, mouse: false });
                    self.row(ui, Slot { back, mouse: true });
                    ui.add_space(8.0);
                }
                ui.weak("Back returns to the previous ring. With the menu closed, it opens the ring you used last and closes the Fares window in use.");
                ui.add_space(8.0);
                ui.weak("Examples: Ctrl+Alt+F or F9; middle button, side buttons or Ctrl+middle button.");
                ui.add_space(8.0);
                if let Some((ok, message)) = &self.message {
                    ui.colored_label(if *ok { INK } else { ERROR }, message);
                }
            });
        if self.recording != before {
            let title = if self.recording.is_some() { RECORDING } else { TITLE };
            ctx.send_viewport_cmd(ViewportCommand::Title(title.into()));
        }
    }
}

impl eframe::App for Settings {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.frame(ctx);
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

    fn frame(ui: &mut Settings, ctx: &egui::Context, events: Vec<Event>) -> Vec<ViewportCommand> {
        let out = ctx.run(egui::RawInput { events, ..Default::default() }, |c| ui.frame(c));
        out.viewport_output[&egui::ViewportId::ROOT].commands.clone()
    }

    #[test]
    fn one_shortcut_cannot_do_two_things() {
        let (ctx, slot) = (egui::Context::default(), Slot { back: true, mouse: true });
        let current = Shortcuts { mouse: "Mouse5".parse().ok(), ..Default::default() };
        let mut ui = Settings { current, recording: Some(slot), message: None };
        let modifiers = egui::Modifiers::NONE;
        let (pos, button) = (egui::Pos2::ZERO, PointerButton::Extra2);
        frame(&mut ui, &ctx, vec![Event::PointerButton { pos, button, pressed: true, modifiers }]);
        assert_eq!(ui.message, Some((false, "Mouse5 already opens the menu.".into())));
        assert!(ui.current == current && ui.recording == Some(slot));
    }

    #[test]
    fn escape_stops_waiting_and_then_closes() {
        let ctx = egui::Context::default();
        let slot = Slot { back: true, mouse: false };
        let mut ui = Settings { current: Shortcuts::default(), recording: Some(slot), message: None };
        let modifiers = egui::Modifiers::NONE;
        let key = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers };
        let commands = frame(&mut ui, &ctx, vec![key(true), key(false)]);
        assert!(ui.recording.is_none() && commands.contains(&ViewportCommand::Title(TITLE.into())));
        assert!(!commands.contains(&ViewportCommand::Close));
        assert!(frame(&mut ui, &ctx, vec![key(true)]).contains(&ViewportCommand::Close));
    }

    #[test]
    fn maps_egui_keys() {
        assert_eq!(virtual_key(Key::F), Some(0x46));
        assert_eq!(virtual_key(Key::Num3), Some(0x33));
        assert_eq!(virtual_key(Key::F9), Some(0x78));
        assert_eq!(virtual_key(Key::Space), Some(0x20));
        assert_eq!(virtual_key(Key::Escape), None);
    }
}
