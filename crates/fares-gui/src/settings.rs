//! Small window to choose the shortcuts that open the menu and that go back.

use eframe::egui::{self, Event, PointerButton, RichText, ViewportCommand};

use crate::nav::{is_fixed, OwnKeys, OWN};
#[cfg(windows)]
use crate::platform;
use crate::shortcut::{key_name, virtual_key, Button, Shortcut, Shortcuts};
use crate::theme::{self, ERROR, INK, MUTED};
use crate::window;

const TITLE: &str = "Fares - Shortcut";
const SIZE: [f32; 2] = [460.0, if cfg!(windows) { 660.0 } else { 320.0 }];
/// Title while waiting for a shortcut. Tells the launcher to leave the buttons to this window.
pub const RECORDING: &str = "Fares - Recording";

/// `taken`: the key to open (false) or go back (true) belongs to another program.
pub fn run(taken: Option<bool>) -> eframe::Result<()> {
    let mut options = window::options();
    options.viewport = options.viewport.with_title(TITLE).with_min_inner_size(SIZE).with_inner_size(SIZE).with_resizable(false);
    eframe::run_native(
        "Fares - Shortcut",
        options,
        Box::new(move |cc| {
            window::soften(cc);
            cc.egui_ctx.set_theme(egui::Theme::Light);
            cc.egui_ctx.set_visuals(theme::visuals());
            let current = Shortcuts::load();
            let message = taken.map(|back| {
                let key = if back { current.back_key } else { current.key };
                let key = key.map(|k| k.to_string()).unwrap_or_default();
                (false, format!("{key} is used by another program. Choose a different one."))
            });
            Ok(Box::new(Settings { current, recording: taken.map(|back| Slot { back, mouse: false }), ring: None, message }))
        }),
    )
}

#[cfg(windows)]
use platform::is_available;

/// The desktop has the shortcuts there.
#[cfg(not(windows))]
fn is_available(_: Shortcut) -> bool {
    true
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
    /// Waiting for a key for the ring, by its number in `OWN`
    ring: Option<usize>,
    message: Option<(bool, String)>,
}

/// Ready-made keys for the ring: up, down, left, right.
const PRESETS: [(&str, Option<[u8; 4]>); 3] = [("Arrows only", None), ("W A S D", Some(*b"WSAD")), ("H J K L", Some(*b"KJHL"))];

fn preset(keys: Option<[u8; 4]>) -> OwnKeys {
    let mut out = [None; 6];
    for (to, k) in out.iter_mut().zip(keys.into_iter().flatten()) {
        *to = Some(k as u16);
    }
    out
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
        } else if !same && !is_available(new) {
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
                (self.recording, self.ring) = (None, None);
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
                self.ring = None;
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

    /// A key for the ring was pressed.
    fn apply_ring(&mut self, i: usize, key: u16) {
        let taken = self.current.ring.iter().position(|k| *k == Some(key)).filter(|n| *n != i);
        if is_fixed(key) {
            self.message = Some((false, format!("{} always works in the ring. Choose another key.", key_name(key))));
        } else if let Some(n) = taken {
            self.message = Some((false, format!("{} is already for {}.", key_name(key), OWN[n].1)));
        } else {
            let mut all = self.current;
            all.ring[i] = Some(key);
            self.save(all, format!("Saved. {} is for {} in the ring.", key_name(key), OWN[i].1));
        }
    }

    fn ring_keys(&mut self, ui: &mut egui::Ui) {
        ui.label("Move around the ring with");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (name, keys) in PRESETS {
                let keys = preset(keys);
                let mut all = self.current;
                if ui.selectable_label(all.ring == keys, name).clicked() {
                    all.ring = keys;
                    self.save(all, format!("Saved. {name}."));
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (i, (_, name)) in OWN.into_iter().enumerate() {
                ui.vertical(|ui| {
                    ui.set_width(62.0);
                    ui.weak(name);
                    let text = match self.current.ring[i] {
                        _ if self.ring == Some(i) => "Key…".into(),
                        Some(k) => key_name(k),
                        None => "+".into(),
                    };
                    let button = egui::Button::new(text).min_size([62.0, 28.0].into());
                    if ui.add(button).on_hover_text("Click, then press a key").clicked() {
                        self.ring = (self.ring != Some(i)).then_some(i);
                        self.recording = None;
                        self.message = None;
                    }
                });
            }
        });
        ui.add_space(6.0);
        ui.weak("Arrows, Enter, Backspace, Tab and the numbers 1 to 6 always work. In every window F1 shows its keys.");
    }

    fn frame(&mut self, ctx: &egui::Context) {
        let before = self.recording;
        let waiting = self.recording.is_some() || self.ring.is_some();
        if window::escape(ctx, waiting) {
            if !waiting {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            (self.recording, self.ring) = (None, None);
        }
        if let Some(i) = self.ring {
            let key = |e: &Event| match e {
                Event::Key { key, pressed: true, repeat: false, modifiers, .. } if !modifiers.any() => virtual_key(*key),
                _ => None,
            };
            if let Some(key) = ctx.input(|input| input.events.iter().find_map(key)) {
                self.apply_ring(i, key);
            }
        }
        if let Some(slot) = self.recording {
            let new = ctx.input(|i| i.events.iter().filter_map(recorded).find(|s| s.is_mouse() == slot.mouse));
            if let Some(new) = new {
                self.apply(slot, new);
            }
        }
        egui::CentralPanel::default()
            .frame(window::surface(ctx))
            .show(ctx, |ui| {
                let whole = ui.max_rect();
                let mut inside = whole.shrink(24.0);
                inside.min.y = whole.min.y + window::BAR + 12.0;
                let used = ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inside), |ui| self.content(ui)).response.rect.max.to_vec2();
                let _ = used;
                #[cfg(test)]
                ctx.data_mut(|d| d.insert_temp("used".into(), used));
                window::chrome_fixed(ui, whole);
            });
        window::help(ctx, &[("Enter", "Press a button")]);
        if self.recording != before {
            let title = if self.recording.is_some() { RECORDING } else { TITLE };
            ctx.send_viewport_cmd(ViewportCommand::Title(title.into()));
        }
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        if cfg!(not(windows)) {
            ui.label("Open the Fares menu with");
            ui.weak("The key is in the settings of your desktop: Keyboard > Shortcuts > Fares. The installer uses Ctrl+Alt+F.");
            ui.add_space(14.0);
            self.ring_keys(ui);
            ui.add_space(8.0);
            if let Some((ok, message)) = &self.message {
                ui.colored_label(if *ok { INK } else { ERROR }, message);
            }
            return;
        }
        for (back, title) in [(false, "Open the Fares menu with"), (true, "Go back with")] {
            ui.label(title);
            ui.add_space(4.0);
            self.row(ui, Slot { back, mouse: false });
            self.row(ui, Slot { back, mouse: true });
            ui.add_space(8.0);
        }
        self.ring_keys(ui);
        ui.add_space(12.0);
        ui.weak("Back returns to the previous ring. With the menu closed, it opens the ring you used last and closes the Fares window in use.");
        ui.add_space(8.0);
        ui.weak("Examples: Ctrl+Alt+F or F9; middle button, side buttons or Ctrl+middle button.");
        ui.add_space(8.0);
        if let Some((ok, message)) = &self.message {
            ui.colored_label(if *ok { INK } else { ERROR }, message);
        }
    }
}

impl eframe::App for Settings {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        window::clear_color()
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Key;

    fn frame(ui: &mut Settings, ctx: &egui::Context, events: Vec<Event>) -> Vec<ViewportCommand> {
        let out = ctx.run(egui::RawInput { events, ..Default::default() }, |c| ui.frame(c));
        out.viewport_output[&egui::ViewportId::ROOT].commands.clone()
    }

    #[test]
    fn everything_fits_in_the_window() {
        let ctx = egui::Context::default();
        ctx.set_visuals(theme::visuals());
        let message = Some((false, "Ctrl+Alt+F is used by another program. Choose a different one.".into()));
        let mut ui = Settings { current: Shortcuts::default(), recording: None, ring: None, message };
        for _ in 0..3 {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE.into()));
            let _ = ctx.run(egui::RawInput { screen_rect, ..Default::default() }, |c| ui.frame(c));
        }
        let used = ctx.data(|d| d.get_temp::<egui::Vec2>("used".into())).unwrap();
        assert!(used.x <= SIZE[0] - 24.0 && used.y <= SIZE[1] - 20.0, "{used:?}");
    }

    #[test]
    fn one_shortcut_cannot_do_two_things() {
        let (ctx, slot) = (egui::Context::default(), Slot { back: true, mouse: true });
        let current = Shortcuts { mouse: "Mouse5".parse().ok(), ..Default::default() };
        let mut ui = Settings { current, recording: Some(slot), ring: None, message: None };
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
        let mut ui = Settings { current: Shortcuts::default(), recording: Some(slot), ring: None, message: None };
        let modifiers = egui::Modifiers::NONE;
        let key = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers };
        let commands = frame(&mut ui, &ctx, vec![key(true), key(false)]);
        assert!(ui.recording.is_none() && commands.contains(&ViewportCommand::Title(TITLE.into())));
        assert!(!commands.contains(&ViewportCommand::Close));
        assert!(frame(&mut ui, &ctx, vec![key(true)]).contains(&ViewportCommand::Close));
    }

    #[test]
    fn keys_of_the_ring_cannot_mean_two_things() {
        let mut current = Shortcuts::default();
        current.ring = preset(Some(*b"KJHL"));
        let mut ui = Settings { current, recording: None, ring: Some(4), message: None };
        for key in [b'K', b'1', b' '] {
            ui.apply_ring(4, key as u16);
            assert!(ui.message.take().is_some_and(|m| !m.0) && ui.ring == Some(4) && ui.current == current);
        }
        // Esc stops waiting, and only then closes.
        let ctx = egui::Context::default();
        let modifiers = egui::Modifiers::NONE;
        let esc = || vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers }];
        assert!(!frame(&mut ui, &ctx, esc()).contains(&ViewportCommand::Close) && ui.ring.is_none());
        assert!(frame(&mut ui, &ctx, esc()).contains(&ViewportCommand::Close));
    }
}
