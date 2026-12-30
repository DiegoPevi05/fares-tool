//! Ports in use, in Windows and WSL, with a button to stop the program.

use std::sync::{mpsc, Arc};
use std::time::Duration;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Id, Key, Rect, ScrollArea, Sense, Stroke, Ui,
    ViewportCommand,
};
use tool_code::ports::{self, Port};

use crate::projects::side;
use crate::theme::{self, ERROR, INK, LINE, MUTED, SURFACE};
use crate::window::{self, Toast, BAR, MARGIN};

const ROW: f32 = 48.0;
const SEARCH: f32 = 48.0;
/// Seconds between looks
const EVERY: f64 = 2.5;
/// Seconds to confirm
const SURE: f64 = 5.0;

type Look = Arc<dyn Fn() -> Result<Vec<Port>, String> + Send + Sync>;
type Stop = Arc<dyn Fn(&Port, bool) -> Result<(), String> + Send + Sync>;

pub fn run() -> eframe::Result<()> {
    let mut options = window::options();
    options.viewport = options.viewport.with_title("Ports").with_inner_size([560.0, 620.0]);
    eframe::run_native(
        "Fares Ports",
        options,
        Box::new(|cc| {
            window::soften(cc);
            let sides: [Look; 2] = [Arc::new(|| Ok(ports::windows())), Arc::new(ports::wsl)];
            Ok(Box::new(Ports::new(&cc.egui_ctx, sides, Arc::new(ports::stop))))
        }),
    )
}

enum Message {
    List(usize, Result<Vec<Port>, String>),
    Stopped(Port, Result<(), String>),
}

struct Ports {
    /// Windows and WSL. The second is slower, so each has its own thread.
    sides: [Look; 2],
    stop: Stop,
    lists: [Option<Vec<Port>>; 2],
    looking: [bool; 2],
    looked: f64,
    search: String,
    /// The next click on its button does it, until this time.
    sure: Option<(Port, f64)>,
    stopping: Option<Port>,
    /// Did not want to end when asked.
    stubborn: Option<Port>,
    messages: (mpsc::Sender<Message>, mpsc::Receiver<Message>),
    toast: Toast,
    /// Port for the keys, once they were used
    current: Option<Port>,
    follow: bool,
}

impl Ports {
    fn new(ctx: &egui::Context, sides: [Look; 2], stop: Stop) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(theme::visuals());
        Self {
            sides,
            stop,
            lists: [None, None],
            looking: [false; 2],
            looked: f64::MIN,
            search: String::new(),
            sure: None,
            stopping: None,
            stubborn: None,
            messages: mpsc::channel(),
            toast: Toast::default(),
            current: None,
            follow: false,
        }
    }

    fn look(&mut self, ctx: &egui::Context) {
        self.looked = ctx.input(|i| i.time);
        for i in 0..2 {
            if std::mem::replace(&mut self.looking[i], true) {
                continue;
            }
            let (look, tx, ctx) = (self.sides[i].clone(), self.messages.0.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Message::List(i, look()));
                ctx.request_repaint();
            });
        }
    }

    /// Programs that can be stopped first.
    fn shown(&self) -> Vec<Port> {
        let search = self.search.trim().to_lowercase();
        let fits = |p: &&Port| {
            p.number.to_string().starts_with(&search)
                || format!("{} {} {}", p.name, p.detail, side(&p.place)).to_lowercase().contains(&search)
        };
        let mut out: Vec<Port> = self.lists.iter().flatten().flatten().filter(fits).cloned().collect();
        out.sort_by_key(|p| (!p.can_stop, p.number));
        out
    }

    fn frame(&mut self, ctx: &egui::Context) {
        if window::escape(ctx, true) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        while let Ok(message) = self.messages.1.try_recv() {
            match message {
                Message::List(i, list) => {
                    self.looking[i] = false;
                    match list {
                        Ok(list) => self.lists[i] = Some(list),
                        Err(e) => {
                            // Said once, not at every look.
                            if self.lists[i].replace(vec![]).is_none_or(|l| !l.is_empty()) {
                                self.toast.say(ctx, false, e);
                            }
                        }
                    }
                }
                Message::Stopped(port, result) => {
                    self.stopping = None;
                    match result {
                        Ok(()) => {
                            for l in self.lists.iter_mut().flatten() {
                                l.retain(|p| (&p.place, p.pid) != (&port.place, port.pid));
                            }
                            self.toast.say(ctx, true, format!("Port {} is free.", port.number));
                        }
                        Err(e) => {
                            self.toast.say(ctx, false, e);
                            self.stubborn = Some(port);
                        }
                    }
                    self.looked = f64::MIN;
                }
            }
        }
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        if ctx.input(|i| i.time) - self.looked > EVERY && !minimized {
            self.look(ctx);
        }
        ctx.request_repaint_after(Duration::from_secs_f64(EVERY));
        self.keys(ctx);

        egui::CentralPanel::default().frame(window::surface(ctx)).show(ctx, |ui| {
            let whole = ui.max_rect();
            let top = Rect::from_min_size(whole.min + vec2(0.0, BAR), vec2(whole.width(), SEARCH));
            window::search(ui, top, &mut self.search, "Port or program");
            let area = Rect::from_min_max(top.left_bottom(), whole.max - vec2(0.0, 6.0));
            self.rows(ui, area);
            window::chrome(ui, whole);
        });
        self.toast.show(ctx, false);
        window::help(ctx, &[
            ("Type", "Search a port or program"),
            ("Up, Down", "Choose"),
            ("Enter", "Stop it, asks once more"),
        ]);
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let all: Vec<Port> = self.shown().into_iter().filter(|p| p.can_stop).collect();
        let at = self.current.as_ref().and_then(|c| all.iter().position(|p| same(c, p)));
        // Gone, or not among the results any more
        self.current = at.map(|i| all[i].clone());
        let typed = ctx.input(|i| {
            let key = |e: &egui::Event| match e {
                egui::Event::Key { key, pressed: true, repeat, .. } if !repeat || *key != Key::Enter => Some(*key),
                _ => None,
            };
            i.events.iter().filter_map(key).collect::<Vec<_>>()
        });
        for key in typed {
            let to = match (key, at) {
                (Key::ArrowDown, Some(i)) => i + 1,
                (Key::ArrowUp, Some(i)) => i.saturating_sub(1),
                (Key::ArrowDown | Key::ArrowUp, None) => 0,
                (Key::Enter, _) => {
                    match self.current.clone() {
                        Some(port) => self.press(ctx, &port),
                        None => self.current = all.first().cloned(),
                    }
                    continue;
                }
                _ => continue,
            };
            if let Some(p) = all.get(to) {
                (self.current, self.follow) = (Some(p.clone()), true);
            }
        }
    }

    /// The button of a port: asks first, and does it the second time.
    fn press(&mut self, ctx: &egui::Context, port: &Port) {
        if self.stopping.is_some() {
            return;
        }
        let now = ctx.input(|i| i.time);
        if !self.sure.as_ref().is_some_and(|(p, until)| same(p, port) && now < *until) {
            self.sure = Some((port.clone(), now + SURE));
            ctx.request_repaint_after(Duration::from_secs_f64(SURE));
            return;
        }
        let force = self.stubborn.as_ref().is_some_and(|p| same(p, port));
        self.sure = None;
        self.stopping = Some(port.clone());
        let (stop, port) = (self.stop.clone(), port.clone());
        let (tx, ctx) = (self.messages.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = stop(&port, force);
            let _ = tx.send(Message::Stopped(port, result));
            ctx.request_repaint();
        });
    }

    fn rows(&mut self, ui: &mut Ui, area: Rect) {
        let shown = self.shown();
        if shown.is_empty() {
            let text = if self.lists.iter().any(Option::is_none) { "Looking…" } else { "Nothing is using it" };
            ui.painter().text(area.center(), Align2::CENTER_CENTER, text, FontId::proportional(16.0), MUTED);
            return;
        }
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        ScrollArea::vertical().auto_shrink(false).show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let first_fixed = shown.iter().position(|p| !p.can_stop);
            for (i, port) in shown.iter().enumerate() {
                if Some(i) == first_fixed {
                    let (r, _) = ui.allocate_exact_size(vec2(area.width(), 34.0), Sense::hover());
                    let at = r.left_bottom() + vec2(MARGIN, -8.0);
                    let text = "System and other users";
                    ui.painter().text(at, Align2::LEFT_BOTTOM, text, FontId::proportional(12.5), MUTED);
                }
                let (r, _) = ui.allocate_exact_size(vec2(area.width(), ROW), Sense::hover());
                if self.current.as_ref().is_some_and(|c| same(c, port)) {
                    if std::mem::take(&mut self.follow) {
                        ui.scroll_to_rect(r.expand(10.0), None);
                    }
                    let mark = r.shrink2(vec2(MARGIN - 10.0, 2.0));
                    ui.painter().rect(mark, 8.0, Color32::from_gray(248), Stroke::new(1.5_f32, INK));
                }
                if ui.is_rect_visible(r) {
                    self.row(ui, r.shrink2(vec2(MARGIN, 0.0)), port);
                }
            }
        });
    }

    fn row(&mut self, ui: &mut Ui, r: Rect, port: &Port) {
        let p = ui.painter().clone();
        p.hline(r.x_range(), r.max.y, Stroke::new(1.0_f32, LINE));
        let ink = if port.can_stop { INK } else { MUTED };
        p.text(r.left_center(), Align2::LEFT_CENTER, port.number, FontId::proportional(19.0), ink);
        let button = stop_place(r);
        let tag = p.text(
            pos2(button.min.x - 14.0, r.center().y),
            Align2::RIGHT_CENTER,
            side(&port.place),
            FontId::proportional(12.0),
            MUTED,
        );
        let left = r.min.x + 74.0;
        let room = tag.min.x - left - 12.0;
        let small = |text: &str, size: f32, color| {
            ui.fonts(|f| f.layout_job(crate::clip::lines(text, size, color, room, 1, false)))
        };
        let name = small(&port.name, 14.5, ink);
        if port.detail.is_empty() {
            p.galley(pos2(left, r.center().y - name.size().y / 2.0), name, ink);
        } else {
            p.galley(pos2(left, r.min.y + 6.0), name, ink);
            p.galley(pos2(left, r.min.y + 26.0), small(&port.detail, 11.5, MUTED), MUTED);
        }
        if !port.can_stop {
            return;
        }
        let is = |other: &Option<Port>| other.as_ref().is_some_and(|o| same(o, port));
        if is(&self.stopping) {
            p.text(button.center(), Align2::CENTER_CENTER, "Stopping…", FontId::proportional(13.0), MUTED);
            return;
        }
        let id = Id::new(("stop", port.number, port.pid, side(&port.place)));
        // Also dragging, or the list would take a click with a slip of the mouse as scrolling.
        let resp = ui.interact(button, id, window::CLICK_AND_DRAG).on_hover_cursor(CursorIcon::PointingHand);
        let clicked = resp.clicked() || resp.drag_stopped() && resp.contains_pointer();
        let now = ui.input(|i| i.time);
        let sure = self.sure.as_ref().is_some_and(|(p, until)| same(p, port) && now < *until);
        let force = is(&self.stubborn);
        let fill = match (sure, resp.hovered()) {
            (true, _) => ERROR,
            (_, true) => Color32::from_gray(225),
            _ => Color32::from_gray(240),
        };
        p.rect_filled(button, 7.0, fill);
        let text = if sure { "Sure?" } else if force { "Force" } else { "Stop" };
        let color = if sure { SURFACE } else { INK };
        p.text(button.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), color);
        if clicked {
            self.press(ui.ctx(), port);
        }
    }
}

fn same(a: &Port, b: &Port) -> bool {
    (a.number, a.pid, &a.place) == (b.number, b.pid, &b.place)
}

fn stop_place(row: Rect) -> Rect {
    Rect::from_center_size(row.right_center() - vec2(34.0, 0.0), vec2(64.0, 28.0))
}

impl eframe::App for Ports {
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
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Vec2};
    use std::sync::Mutex;
    use tool_code::Place;

    const WINDOW: Vec2 = vec2(560.0, 620.0);

    fn port(number: u16, name: &str, detail: &str, place: Place, can_stop: bool) -> Port {
        Port { number, pid: number as u32, name: name.into(), detail: detail.into(), place, can_stop }
    }

    #[test]
    fn asks_before_stopping_and_forces_only_afterwards() {
        let ctx = egui::Context::default();
        let win = vec![port(135, "svchost", "", Place::Windows, false), port(8080, "java", "", Place::Windows, true)];
        let linux = vec![port(5173, "node", "~/web", Place::Wsl("U".into()), true)];
        let calls = Arc::new(Mutex::new(vec![]));
        let log = calls.clone();
        let stop: Stop = Arc::new(move |p, force| {
            log.lock().unwrap().push((p.number, force));
            if force { Ok(()) } else { Err("still running".into()) }
        });
        let mut ui = Ports::new(&ctx, [Arc::new(move || Ok(win.clone())), Arc::new(move || Ok(linux.clone()))], stop);
        let mut time = 0.0;
        let mut send = |ui: &mut Ports, step: f64, events: Vec<Event>| {
            time += step;
            std::thread::sleep(Duration::from_millis(5));
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, WINDOW));
            let _ = ctx.run(RawInput { screen_rect, time: Some(time), events, ..Default::default() }, |c| ui.frame(c));
        };
        for _ in 0..1000 {
            send(&mut ui, 0.02, vec![]);
            if ui.lists.iter().all(Option::is_some) {
                break;
            }
        }
        assert_eq!(ui.shown().iter().map(|p| p.number).collect::<Vec<_>>(), [5173, 8080, 135]);
        let row = Rect::from_min_size(pos2(MARGIN, BAR + SEARCH), vec2(WINDOW.x - 2.0 * MARGIN, ROW));
        let at = stop_place(row).center();
        // Slips a little while the button is down, for `held` seconds
        let mut click = |ui: &mut Ports, slip: f32, held: f64| {
            let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let end = at + vec2(slip, 0.0);
            send(ui, 0.02, vec![Event::PointerMoved(at)]);
            send(ui, 0.02, vec![press(at, true)]);
            send(ui, 0.02, vec![Event::PointerMoved(end)]);
            send(ui, held, vec![]);
            send(ui, 0.02, vec![press(end, false)]);
            send(ui, 0.02, vec![]);
            // The answer comes from another thread.
            for _ in 0..1000 {
                if ui.stopping.is_none() {
                    break;
                }
                send(ui, 0.001, vec![]);
            }
        };
        click(&mut ui, 0.0, 0.1);
        assert!(ui.sure.is_some() && calls.lock().unwrap().is_empty(), "asks first");
        click(&mut ui, -90.0, 0.1);
        assert!(calls.lock().unwrap().is_empty(), "released elsewhere");
        click(&mut ui, 0.0, 6.0);
        assert!(calls.lock().unwrap().is_empty(), "too late, asks again");
        click(&mut ui, 10.0, 0.1);
        assert_eq!(*calls.lock().unwrap(), [(5173, false)]);
        click(&mut ui, 10.0, 0.1);
        click(&mut ui, 0.0, 1.0);
        assert_eq!(*calls.lock().unwrap(), [(5173, false), (5173, true)]);
        // The same with the keyboard, for the other one
        let mut key = |ui: &mut Ports, key, repeat: bool| {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            // egui itself notices that a key was not released.
            if !repeat {
                send(ui, 0.02, vec![event(false)]);
            }
            send(ui, 0.02, vec![event(true)]);
            for _ in 0..1000 {
                if ui.stopping.is_none() {
                    break;
                }
                send(ui, 0.001, vec![]);
            }
        };
        // The first press marks one, whatever is left on top.
        ui.search = "80".into();
        for k in [Key::ArrowDown, Key::ArrowDown, Key::Enter] {
            key(&mut ui, k, false);
        }
        assert_eq!(ui.current.as_ref().map(|p| p.number), Some(8080), "135 cannot be stopped");
        key(&mut ui, Key::Enter, true);
        assert_eq!(calls.lock().unwrap().len(), 2, "held down is not an answer");
        key(&mut ui, Key::Enter, false);
        assert_eq!(calls.lock().unwrap().last(), Some(&(8080, false)));
        ui.search = "81".into();
        assert!(ui.shown().is_empty());
        ui.search = "80".into();
        assert_eq!(ui.shown().len(), 1);
    }
}
