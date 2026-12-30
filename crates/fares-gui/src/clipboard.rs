//! Clipboard history: remembers what is copied, for the ring and for the
//! window with everything. A click copies an entry again.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, ColorImage, CursorIcon, FontId, Id,
    Key, Painter, Pos2, Rect, ScrollArea, Shape, Stroke, TextureOptions, Ui, Vec2,
    ViewportCommand,
};
use tool_clipboard::{Content, Entry, Store};

pub use crate::clip::{lines, Clip};
use crate::clip::{image_in, FULL};
use crate::draw::trash_icon;
use crate::theme::{self, ERROR, INK, LINE, MUTED, SURFACE};
use crate::window::{self, Toast, BAR, MARGIN};

/// Longest text used for showing an entry.
const PREVIEW: usize = 600;
const TEXT_HEIGHT: f32 = 74.0;
const IMAGE_HEIGHT: f32 = 116.0;
const FOOT: f32 = 46.0;
/// Seconds to confirm
const SURE: f64 = 5.0;

/// An entry as it is shown.
pub enum Preview {
    Text(String),
    Image { full: [u32; 2], pixels: ColorImage },
}

pub fn preview(store: &Store, entry: &Entry, max: [u32; 2]) -> Option<Preview> {
    match store.read(entry)? {
        Content::Text(t) => {
            // Empty lines and indentation would leave little to see.
            let lines = t.lines().map(str::trim).filter(|l| !l.is_empty());
            let short = lines.take(12).collect::<Vec<_>>().join("\n");
            Some(Preview::Text(short.chars().take(PREVIEW).collect()))
        }
        Content::Image(png) => {
            let t = tool_clipboard::thumbnail(&png, max)?;
            Some(Preview::Image { full: t.full, pixels: ColorImage::from_rgba_unmultiplied(t.size, &t.rgba) })
        }
    }
}

impl Clip {
    pub fn new(ctx: &egui::Context, preview: Preview) -> Self {
        match preview {
            Preview::Text(t) => Self::Text(t),
            Preview::Image { full, pixels } => {
                Self::Image(full, ctx.load_texture("clip", pixels, TextureOptions::LINEAR))
            }
        }
    }
}

/// Make an entry the current clipboard again.
pub fn copy(store: &Store, entry: &Entry) -> Result<(), String> {
    let content = store.read(entry).ok_or("This entry is not there any more.")?;
    tool_clipboard::write(&content).map_err(|e| e.to_string())
}

/// Remember everything that is copied while this program runs.
pub fn remember() {
    std::thread::spawn(|| {
        let Ok(store) = Store::of_user() else { return };
        store.tidy();
        tool_clipboard::watch(|content| {
            let _ = store.add(&content);
        });
    });
}

// --------------------------------------------------------------------- window

pub fn run() -> eframe::Result<()> {
    let mut options = window::options();
    options.viewport = options.viewport.with_title("Clipboard").with_inner_size([460.0, 620.0]);
    eframe::run_native(
        "Fares Clipboard",
        options,
        Box::new(|cc| {
            window::soften(cc);
            Ok(Box::new(History::new(&cc.egui_ctx, Store::of_user().map_err(|e| e.to_string())?)))
        }),
    )
}

struct History {
    store: Store,
    entries: Vec<Entry>,
    /// By time of copying. None = cannot be shown
    clips: HashMap<u64, Option<Clip>>,
    loaded: (mpsc::Sender<(u64, Option<Preview>)>, mpsc::Receiver<(u64, Option<Preview>)>),
    looked: f64,
    /// Entry for the keys
    current: usize,
    follow: bool,
    /// The next click on "Clear" does it.
    sure: bool,
    /// The same for Ctrl+Delete, until this time
    sure_until: f64,
    toast: Toast,
}

enum Do {
    Copy(usize),
    Pin(usize),
    Remove(usize),
}

impl History {
    fn new(ctx: &egui::Context, store: Store) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(theme::visuals());
        let mut h = Self {
            store,
            entries: vec![],
            clips: HashMap::new(),
            loaded: mpsc::channel(),
            looked: 0.0,
            current: 0,
            follow: false,
            sure: false,
            sure_until: 0.0,
            toast: Toast::default(),
        };
        h.look(ctx);
        h
    }

    /// Notice new and removed entries.
    fn look(&mut self, ctx: &egui::Context) {
        self.looked = ctx.input(|i| i.time);
        self.entries = self.store.list();
        self.current = self.current.min(self.entries.len().saturating_sub(1));
        self.clips.retain(|id, _| self.entries.iter().any(|e| e.id == *id));
        let new: Vec<Entry> = self.entries.iter().filter(|e| !self.clips.contains_key(&e.id)).copied().collect();
        if new.is_empty() {
            return;
        }
        // Until they arrive they count as known.
        self.clips.extend(new.iter().map(|e| (e.id, None)));
        let (store, tx, ctx) = (self.store.clone(), self.loaded.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            for e in new {
                if tx.send((e.id, preview(&store, &e, [800, 200]))).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
    }

    fn act(&mut self, ctx: &egui::Context, what: Do) {
        let at = |i: usize| self.entries.get(i).copied();
        match what {
            Do::Copy(i) => {
                let Some(e) = at(i) else { return };
                match copy(&self.store, &e) {
                    Ok(()) => ctx.send_viewport_cmd(ViewportCommand::Close),
                    Err(e) => self.toast.say(ctx, false, e),
                }
            }
            Do::Pin(i) => {
                let Some(e) = at(i) else { return };
                self.store.pin(&e, !e.pinned);
                self.look(ctx);
                // It has another place now.
                if let Some(i) = self.entries.iter().position(|n| n.id == e.id) {
                    (self.current, self.follow) = (i, true);
                }
            }
            Do::Remove(i) => {
                let Some(e) = at(i) else { return };
                self.store.remove(&e);
                self.look(ctx);
            }
        }
    }

    fn frame(&mut self, ctx: &egui::Context) {
        if window::escape(ctx, false) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        while let Ok((id, preview)) = self.loaded.1.try_recv() {
            self.clips.insert(id, preview.map(|p| Clip::new(ctx, p)));
        }
        if ctx.input(|i| i.time) - self.looked > 0.7 {
            self.look(ctx);
        }
        ctx.request_repaint_after(Duration::from_millis(750));

        let mut todo = self.keys(ctx);
        egui::CentralPanel::default().frame(window::surface(ctx)).show(ctx, |ui| {
            let whole = ui.max_rect();
            let mut area = whole;
            area.min.y += BAR;
            if self.entries.is_empty() {
                let text = "Copy text or an image, and it will be here.";
                let font = FontId::proportional(16.0);
                let galley = ui.painter().layout(text.into(), font, MUTED, area.width() - 2.0 * MARGIN);
                ui.painter().galley(area.center() - galley.size() / 2.0, galley, MUTED);
            } else {
                let mut list = area;
                list.max.y -= FOOT;
                if let Some(d) = self.list(ui, list) {
                    todo = Some(d);
                }
                self.foot(ui, Rect::from_x_y_ranges(area.x_range(), list.max.y..=area.max.y));
            }
            window::chrome(ui, whole);
        });
        if let Some(what) = todo {
            self.act(ctx, what);
        }
        self.toast.show(ctx, false);
        window::help(ctx, &[
            ("Up, Down", "Choose"),
            ("Enter", "Copy, and close"),
            ("P", "Keep it, or not"),
            ("Del", "Remove"),
            ("Ctrl + Del, twice", "Clear all but the kept ones"),
        ]);
    }

    fn keys(&mut self, ctx: &egui::Context) -> Option<Do> {
        let now = ctx.input(|i| i.time);
        let last = self.entries.len().saturating_sub(1);
        let before = self.current;
        let mut todo = None;
        for (key, m) in window::pressed(ctx) {
            match key {
                Key::ArrowDown => self.current = (self.current + 1).min(last),
                Key::ArrowUp => self.current = self.current.saturating_sub(1),
                Key::Home => self.current = 0,
                Key::End => self.current = last,
                Key::Enter => todo = Some(Do::Copy(self.current)),
                Key::P => todo = Some(Do::Pin(self.current)),
                Key::Delete if m.command && self.entries.iter().any(|e| !e.pinned) => {
                    if now >= self.sure_until {
                        self.sure_until = now + SURE;
                    } else {
                        self.sure_until = 0.0;
                        self.store.clear();
                        self.look(ctx);
                    }
                }
                Key::Delete if !m.command => todo = Some(Do::Remove(self.current)),
                _ => {}
            }
        }
        self.follow |= self.current != before;
        todo
    }

    fn list(&mut self, ui: &mut Ui, area: Rect) -> Option<Do> {
        let mut todo = None;
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        ScrollArea::vertical().auto_shrink(false).show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(4.0);
            for i in 0..self.entries.len() {
                let height = if self.entries[i].image { IMAGE_HEIGHT } else { TEXT_HEIGHT };
                let (r, resp) = ui.allocate_exact_size(vec2(area.width(), height), window::CLICK);
                let r = r.shrink2(vec2(MARGIN, 0.0));
                if i == self.current && std::mem::take(&mut self.follow) {
                    ui.scroll_to_rect(r.expand(10.0), None);
                }
                if ui.is_rect_visible(r) {
                    todo = self.entry(ui, r, i, &resp).or(todo.take());
                }
            }
            ui.add_space(8.0);
        });
        todo
    }

    fn entry(&mut self, ui: &mut Ui, r: Rect, i: usize, resp: &egui::Response) -> Option<Do> {
        let entry = self.entries[i];
        // Also over its buttons
        let hot = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| r.contains(p) && ui.clip_rect().contains(p));
        if hot && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.current = i;
        }
        let current = i == self.current;
        let p = ui.painter().clone();
        let edge = if current { Stroke::new(1.5_f32, INK) } else { Stroke::new(1.0_f32, LINE) };
        p.rect(r, 10.0, if current { Color32::from_gray(248) } else { SURFACE }, edge);
        let mut room = r.shrink(12.0);
        room.max.x -= 34.0;
        match self.clips.get(&entry.id) {
            Some(Some(Clip::Text(t))) => {
                let galley = ui.fonts(|f| f.layout_job(lines(t, 13.5, INK, room.width(), 3, false)));
                p.galley(pos2(room.min.x, room.center().y - galley.size().y / 2.0), galley, INK);
            }
            Some(Some(Clip::Image([w, h], texture))) => {
                let fit = image_in(room, texture.size_vec2(), Align2::LEFT_CENTER);
                p.rect_stroke(fit, 2.0, Stroke::new(1.0_f32, LINE));
                p.image(texture.id(), fit, FULL, Color32::WHITE);
                let text = format!("{w} × {h}");
                if fit.max.x + 90.0 < room.max.x {
                    p.text(room.right_center(), Align2::RIGHT_CENTER, text, FontId::proportional(12.0), MUTED);
                }
            }
            _ => {}
        }
        if hot {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let mut todo = resp.clicked().then_some(Do::Copy(i));
        for (k, name) in ["Keep", "Remove"].into_iter().enumerate() {
            let shown = current || k == 0 && entry.pinned;
            if !shown {
                continue;
            }
            let center = pos2(r.max.x - 22.0, r.center().y + if k == 0 { -16.0 } else { 16.0 });
            let place = Rect::from_center_size(center, vec2(28.0, 28.0));
            let b = ui.interact(place, Id::new(("clip", entry.id, k)), window::CLICK);
            if b.hovered() {
                p.rect_filled(place, 6.0, Color32::from_gray(232));
            }
            if k == 0 {
                pin_icon(&p, center, entry.pinned, INK);
            } else {
                trash_icon(&p, center, INK);
            }
            let name = if k == 0 && entry.pinned { "Do not keep" } else { name };
            if b.on_hover_text(name).clicked() {
                todo = Some(if k == 0 { Do::Pin(i) } else { Do::Remove(i) });
            }
        }
        todo
    }

    fn foot(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        p.hline(r.x_range(), r.min.y, Stroke::new(1.0_f32, LINE));
        let hint = "Click or Enter to copy  ·  F1 for keys";
        p.text(r.left_center() + vec2(MARGIN, 0.0), Align2::LEFT_CENTER, hint, FontId::proportional(12.5), MUTED);
        if self.entries.iter().all(|e| e.pinned) {
            return;
        }
        let place = Rect::from_center_size(r.right_center() - vec2(MARGIN + 40.0, 0.0), vec2(80.0, 28.0));
        let resp = ui.interact(place, Id::new("clear"), window::CLICK);
        if resp.hovered() {
            p.rect_filled(place, 6.0, Color32::from_gray(240));
        } else {
            self.sure = false;
        }
        let sure = self.sure || ui.input(|i| i.time) < self.sure_until;
        let (text, color) = if sure { ("Sure?", ERROR) } else { ("Clear all", INK) };
        p.text(place.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), color);
        if resp.clicked() {
            if std::mem::replace(&mut self.sure, true) {
                self.store.clear();
                self.sure = false;
                self.look(ui.ctx());
            }
        }
    }
}

impl eframe::App for History {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        window::clear_color()
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.frame(ctx);
    }
}

fn pin_icon(p: &Painter, c: Pos2, on: bool, ink: Color32) {
    let at = |x: f32, y: f32| c + vec2(x, y);
    let st = Stroke::new(1.6_f32, ink);
    let head = vec![at(-3.5, -7.0), at(3.5, -7.0), at(3.5, -1.5), at(6.0, 2.0), at(-6.0, 2.0), at(-3.5, -1.5)];
    p.add(Shape::Path(egui::epaint::PathShape {
        points: head,
        closed: true,
        fill: if on { ink } else { Color32::TRANSPARENT },
        stroke: st.into(),
    }));
    p.line_segment([at(0.0, 2.0), at(0.0, 8.0)], st);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput, ViewportId};
    use std::path::PathBuf;

    struct Driver {
        ctx: egui::Context,
        ui: History,
        dir: PathBuf,
        time: f64,
        closed: bool,
    }

    const WINDOW: Vec2 = vec2(460.0, 620.0);

    impl Driver {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("fares-clips-{name}-{}", std::process::id()));
            let store = Store::open(&dir).unwrap();
            for t in ["one", "two", "three\n\n   more", "four"] {
                store.add(&Content::Text(t.into())).unwrap();
            }
            let ctx = egui::Context::default();
            let mut d = Self { ui: History::new(&ctx, store), ctx, dir, time: 0.0, closed: false };
            for _ in 0..400 {
                d.send(vec![]);
                if d.ui.clips.values().all(Option::is_some) {
                    return d;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("not loaded");
        }

        fn send(&mut self, events: Vec<Event>) {
            self.time += 0.05;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let ui = &mut self.ui;
            let out = self.ctx.run(input, |ctx| ui.frame(ctx));
            self.closed |= out.viewport_output[&ViewportId::ROOT].commands.contains(&ViewportCommand::Close);
        }

        fn click(&mut self, pos: Pos2) {
            let press = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            // The first position ever is not a movement yet.
            self.send(vec![Event::PointerMoved(pos - vec2(9.0, 0.0))]);
            self.send(vec![Event::PointerMoved(pos)]);
            self.send(vec![]);
            self.send(vec![press(true)]);
            self.send(vec![press(false)]);
            self.send(vec![]);
        }

        fn texts(&self) -> Vec<String> {
            let text = |e: &Entry| match self.ui.store.read(e) {
                Some(Content::Text(t)) => t.split('\n').next().unwrap().to_owned(),
                _ => panic!(),
            };
            self.ui.entries.iter().map(text).collect()
        }

        /// Middle of an entry, or its two buttons.
        fn at(&self, i: usize, button: Option<usize>) -> Pos2 {
            let y = BAR + 4.0 + i as f32 * (TEXT_HEIGHT + 8.0) + TEXT_HEIGHT / 2.0;
            match button {
                None => pos2(150.0, y),
                Some(k) => pos2(WINDOW.x - MARGIN - 22.0, y + [-16.0, 16.0][k]),
            }
        }
    }

    impl Drop for Driver {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    // Copying itself is tested in tool-clipboard, on a clipboard that is not the user's.
    #[test]
    fn keeps_and_removes_with_the_mouse() {
        let mut d = Driver::new("mouse");
        assert_eq!(d.texts(), ["four", "three", "two", "one"]);
        d.click(d.at(2, Some(0)));
        assert_eq!(d.texts(), ["two", "four", "three", "one"]);
        d.click(d.at(1, Some(1)));
        assert_eq!(d.texts(), ["two", "three", "one"]);
        let clear = pos2(WINDOW.x - MARGIN - 40.0, WINDOW.y - FOOT / 2.0);
        d.click(clear);
        assert_eq!(d.texts().len(), 3, "asks first");
        d.click(clear);
        assert_eq!(d.texts(), ["two"]);
        assert!(!d.closed);
        // Something copied meanwhile appears by itself.
        d.ui.store.add(&Content::Text("new".into())).unwrap();
        d.time += 1.0;
        d.send(vec![]);
        assert_eq!(d.texts(), ["two", "new"]);
    }

    #[test]
    fn works_with_the_keyboard_only() {
        let mut d = Driver::new("keys");
        // egui itself notices that a key was not released.
        let event = |key, modifiers, pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let key = |d: &mut Driver, key, modifiers, repeat: bool| {
            if !repeat {
                d.send(vec![event(key, modifiers, false)]);
            }
            d.send(vec![event(key, modifiers, true)]);
        };
        let (none, ctrl) = (Modifiers::NONE, Modifiers::CTRL | Modifiers::COMMAND);
        for _ in 0..2 {
            key(&mut d, Key::ArrowDown, none, false);
        }
        key(&mut d, Key::P, none, false);
        assert_eq!((d.texts(), d.ui.current), (["two", "four", "three", "one"].map(String::from).to_vec(), 0));
        key(&mut d, Key::ArrowDown, none, false);
        key(&mut d, Key::Delete, none, false);
        assert_eq!(d.texts(), ["two", "three", "one"]);
        key(&mut d, Key::Delete, ctrl, false);
        key(&mut d, Key::Delete, ctrl, true);
        assert_eq!(d.texts().len(), 3, "held down is not an answer");
        d.time += SURE;
        key(&mut d, Key::Delete, ctrl, false);
        assert_eq!(d.texts().len(), 3, "too late, asks again");
        key(&mut d, Key::Delete, ctrl, false);
        assert_eq!(d.texts(), ["two"]);
        // The list of keys goes away first.
        key(&mut d, Key::F1, none, false);
        key(&mut d, Key::Escape, none, false);
        assert!(!d.closed);
        key(&mut d, Key::Escape, none, false);
        assert!(d.closed);
    }

    #[test]
    fn long_text_is_shortened() {
        let d = Driver::new("long");
        let entry = d.ui.store.add(&Content::Text("  a\n\n\tb\n".repeat(5000))).unwrap();
        let Some(Preview::Text(t)) = preview(&d.ui.store, &entry, [9, 9]) else { panic!() };
        assert_eq!(t, vec!["a", "b"].repeat(6).join("\n"));
    }
}
