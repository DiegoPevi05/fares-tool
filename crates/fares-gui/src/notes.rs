//! Notes: a list of .txt files and an editor for them. Lines that calculate show their result
//! next to them, and boxes and arrows are drawn with the mouse or the arrow keys.

use std::path::{Path, PathBuf};
use std::process::Command;

use eframe::egui::{
    self, pos2, text::CCursor, text::LayoutJob, vec2, Align2, Color32, CursorIcon, Event, FontId, Id, Key, Modifiers, Pos2,
    Rect, ScrollArea, Sense, Stroke, TextEdit, TextFormat, Ui, ViewportCommand,
};
use tool_notes::calc;
use tool_notes::sketch::{is_drawn, Cell, Frame, Sketch};
use tool_notes::store::{self, Content, Error, Note, Store};

use crate::draw::trash_icon;
use crate::theme::{self, INK, LINE, MUTED, SURFACE};
use crate::window::{self, Toast, BAR, CLICK, MARGIN};

const SIDE: f32 = 230.0;
const ROW: f32 = 52.0;
/// Name and buttons above the text
const HEAD: f32 = 46.0;
const FOOT: f32 = 30.0;
/// Saved so long after the last change
const WAIT: f64 = 0.6;
const FONT: FontId = FontId::monospace(14.5);
/// The lines of drawings touch each other.
const LINE_HEIGHT: f32 = 17.0;
/// Results of calculations
const RESULT: Color32 = Color32::from_rgb(20, 130, 90);
const ACCENT: Color32 = Color32::from_rgb(52, 92, 220);

pub fn run() -> eframe::Result<()> {
    let mut options = window::options();
    options.viewport = options.viewport.with_title("Notes").with_inner_size([940.0, 640.0]).with_min_inner_size([620.0, 420.0]);
    eframe::run_native(
        "Fares Notes",
        options,
        Box::new(|cc| {
            window::soften(cc);
            let folder = documents().ok_or("the folder for documents is unknown")?.join("Fares Notes");
            Ok(Box::new(Notes::new(&cc.egui_ctx, Store::new(folder))))
        }),
    )
}

#[cfg(windows)]
fn documents() -> Option<PathBuf> {
    crate::platform::documents_dir()
}

#[cfg(not(windows))]
fn documents() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    // It answers with the home folder if there is none.
    let named = Command::new("xdg-user-dir").arg("DOCUMENTS").output().ok();
    let named = named.and_then(|o| String::from_utf8(o.stdout).ok()).map(|s| PathBuf::from(s.trim_end()));
    Some(named.filter(|p| p.is_absolute() && *p != home).unwrap_or(home.join("Documents")))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Text,
    Box,
    Arrow,
    Erase,
}

const TOOLS: [(Tool, &str, &str); 4] = [
    (Tool::Text, "Text", "Write  (Ctrl+D)"),
    (Tool::Box, "Box", "Drag to draw a box, then type its label  (Ctrl+D, 1)"),
    (Tool::Arrow, "Arrow", "Drag from one box to another  (Ctrl+D, 2)"),
    (Tool::Erase, "Erase", "Drag over what has to go  (Ctrl+D, 3)"),
];

/// The note in the editor
#[derive(Default)]
struct Open {
    /// None until there is something to save.
    file: Option<(PathBuf, Content)>,
    /// Without the results of its calculations
    text: String,
    name: String,
    /// Named after its first line when leaving it, unless the user names it.
    unnamed: bool,
    changed_at: Option<f64>,
}

struct Label {
    frame: Frame,
    text: String,
}

struct Notes {
    store: Store,
    all: Vec<Note>,
    search: String,
    open: Open,
    tool: Tool,
    /// Where the mouse button or Space went down
    from: Option<Cell>,
    /// Marked with the arrow keys
    cell: Cell,
    with_keys: bool,
    label: Option<Label>,
    /// Texts before each change of the drawing
    undo: Vec<String>,
    /// Focus this field in the next frame.
    focus: Option<&'static str>,
    focused: bool,
    follow: bool,
    /// Closing was refused once, as the note could not be saved.
    warned: bool,
    toast: Toast,
}

enum Do {
    Open(PathBuf),
    Delete(PathBuf),
}

impl Notes {
    fn new(ctx: &egui::Context, store: Store) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(theme::visuals());
        let mut app = Self {
            all: store.list(),
            store,
            search: String::new(),
            open: Open { unnamed: true, ..Default::default() },
            tool: Tool::Text,
            from: None,
            cell: [0, 0],
            with_keys: false,
            label: None,
            undo: vec![],
            focus: Some("note"),
            focused: true,
            follow: false,
            warned: false,
            toast: Toast::default(),
        };
        if let Some(path) = app.all.first().map(|n| n.path.clone()) {
            app.load(ctx, path);
        }
        app
    }

    // ------------------------------------------------------------------ files

    fn load(&mut self, ctx: &egui::Context, path: PathBuf) {
        match store::read(&path) {
            Ok(content) => {
                let name = stem(&path);
                self.open = Open { text: calc::without_results(&content.text), name, file: Some((path, content)), ..Default::default() };
                self.reset(ctx);
            }
            Err(e) => self.toast.say(ctx, false, format!("Cannot open {}: {e}", stem(&path))),
        }
    }

    /// Forget what belongs to the note that was open before.
    fn reset(&mut self, ctx: &egui::Context) {
        (self.from, self.label, self.cell) = (None, None, [0, 0]);
        self.undo.clear();
        // Its cursor, and above all its own undo
        ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(Id::new("note")));
    }

    fn touch(&mut self, ctx: &egui::Context) {
        self.open.changed_at = Some(ctx.input(|i| i.time));
    }

    /// Write the open note if it has changes. False if that failed, which is shown.
    fn save(&mut self, ctx: &egui::Context) -> bool {
        if self.open.changed_at.is_none() {
            return true;
        }
        let text = calc::with_results(&self.open.text);
        let result = match &self.open.file {
            None if text.trim().is_empty() => {
                self.open.changed_at = None;
                return true;
            }
            None => {
                let name = if self.open.name.trim().is_empty() { "Note" } else { &self.open.name };
                self.store.create(name, &text).map_err(Error::Io)
            }
            Some((path, known)) => match self.store.save(path, &text, known) {
                Err(Error::Changed) => {
                    // Both stay.
                    let copy = self.store.create(&format!("{} - mine", stem(path)), &text);
                    if copy.is_ok() {
                        self.toast.say(ctx, false, "Another program changed this note. Yours is saved next to it, as \"mine\".");
                    }
                    copy.map_err(Error::Io)
                }
                other => other.map(|content| (path.clone(), content)),
            },
        };
        match result {
            Ok((path, content)) => {
                if !self.open.unnamed {
                    self.open.name = stem(&path);
                }
                self.open.file = Some((path, content));
                self.open.changed_at = None;
                self.all = self.store.list();
                true
            }
            Err(e) => {
                let e = if let Error::Io(e) = e { e.to_string() } else { String::new() };
                self.toast.say(ctx, false, format!("This note could not be saved: {e}"));
                // Not again and again
                self.open.changed_at = Some(ctx.input(|i| i.time) + 5.0);
                false
            }
        }
    }

    /// Save, and give a new note its name.
    fn leave(&mut self, ctx: &egui::Context) -> bool {
        if !self.save(ctx) {
            return false;
        }
        if self.open.unnamed {
            if let Some(name) = store::title(&calc::without_results(&self.open.text)) {
                self.rename(ctx, &name);
            }
        }
        true
    }

    fn rename(&mut self, ctx: &egui::Context, name: &str) {
        self.open.unnamed = false;
        let Some((path, _)) = &mut self.open.file else {
            self.open.name = name.into();
            return;
        };
        match self.store.rename(path, name) {
            Ok(new) => *path = new,
            Err(e) => self.toast.say(ctx, false, format!("Cannot rename: {e}")),
        }
        self.open.name = stem(path);
        self.all = self.store.list();
    }

    fn new_note(&mut self, ctx: &egui::Context) {
        if self.leave(ctx) {
            self.open = Open { unnamed: true, ..Default::default() };
            self.reset(ctx);
            self.search.clear();
            self.tool = Tool::Text;
            self.focus = Some("note");
        }
    }

    fn act(&mut self, ctx: &egui::Context, todo: Do) {
        match todo {
            Do::Open(path) if self.is_open(&path) => {}
            Do::Open(path) => {
                if self.leave(ctx) {
                    self.load(ctx, path);
                }
            }
            Do::Delete(path) => {
                // What was typed last goes along with it.
                if self.is_open(&path) && !self.save(ctx) {
                    return;
                }
                let shown = self.shown();
                let at = shown.iter().position(|&i| self.all[i].path == path).unwrap_or(0);
                let next = shown.get(at + 1).or(at.checked_sub(1).and_then(|i| shown.get(i))).map(|&i| self.all[i].path.clone());
                if let Err(e) = self.store.delete(&path) {
                    return self.toast.say(ctx, false, format!("Cannot delete: {e}"));
                }
                self.toast.say(ctx, true, format!("{} is in the folder \"Deleted\" now", stem(&path)));
                if self.is_open(&path) {
                    self.open = Open { unnamed: true, ..Default::default() };
                    self.reset(ctx);
                    if let Some(next) = next {
                        self.load(ctx, next);
                    }
                }
                self.all = self.store.list();
            }
        }
    }

    fn is_open(&self, path: &Path) -> bool {
        self.open.file.as_ref().is_some_and(|f| f.0 == path)
    }

    /// Notes with every word that is searched for, by their place in `all`
    fn shown(&self) -> Vec<usize> {
        let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let fits = |n: &Note| {
            let text = format!("{}\n{}", n.name, n.text).to_lowercase();
            words.iter().all(|w| text.contains(w))
        };
        (0..self.all.len()).filter(|&i| words.is_empty() || fits(&self.all[i])).collect()
    }

    // --------------------------------------------------------------- keyboard

    fn has_focus(ctx: &egui::Context, field: &str) -> bool {
        ctx.memory(|m| m.has_focus(Id::new(field)))
    }

    fn keys(&mut self, ctx: &egui::Context) {
        const CTRL: Modifiers = Modifiers::COMMAND;
        let take = |m, key| ctx.input_mut(|i| i.consume_key(m, key));
        if take(CTRL, Key::N) {
            self.new_note(ctx);
        }
        if take(CTRL, Key::D) {
            self.choose(if self.tool == Tool::Text { Tool::Box } else { Tool::Text });
            self.with_keys = self.tool != Tool::Text;
        }
        if take(CTRL, Key::F) {
            self.focus = Some("search");
        }
        if take(Modifiers::NONE, Key::F2) {
            self.focus = Some("name");
        }
        if take(CTRL, Key::O) {
            self.show_folder(ctx);
        }
        if take(CTRL, Key::S) && self.save(ctx) {
            let text = match &self.open.file {
                Some((path, _)) => format!("Saved\n{}", path.display()),
                None => "Write something first".into(),
            };
            self.toast.say(ctx, true, text);
        }
        if Self::has_focus(ctx, "search") {
            let step = if take(Modifiers::NONE, Key::ArrowDown) {
                1
            } else if take(Modifiers::NONE, Key::ArrowUp) {
                -1
            } else {
                0
            };
            let shown = self.shown();
            let at = shown.iter().position(|&i| self.is_open(&self.all[i].path));
            if step != 0 && !shown.is_empty() {
                let to = at.map_or(0, |a| (a as i32 + step).clamp(0, shown.len() as i32 - 1) as usize);
                self.follow = true;
                self.act(ctx, Do::Open(self.all[shown[to]].path.clone()));
            }
            if take(CTRL, Key::Delete) {
                if let Some(at) = at {
                    self.act(ctx, Do::Delete(self.all[shown[at]].path.clone()));
                }
            }
            if take(Modifiers::NONE, Key::Enter) {
                if let (None, Some(&first)) = (at, shown.first()) {
                    self.act(ctx, Do::Open(self.all[first].path.clone()));
                }
                self.focus = Some("note");
            }
        } else if self.tool != Tool::Text && !ctx.wants_keyboard_input() {
            self.draw_keys(ctx);
        }
    }

    fn draw_keys(&mut self, ctx: &egui::Context) {
        if self.label.is_some() {
            return self.label_keys(ctx);
        }
        for (key, m) in window::pressed(ctx) {
            match key {
                Key::Num1 => self.choose(Tool::Box),
                Key::Num2 => self.choose(Tool::Arrow),
                Key::Num3 => self.choose(Tool::Erase),
                Key::Z if m.command => {
                    if let Some(text) = self.undo.pop() {
                        self.open.text = text;
                        self.from = None;
                        self.touch(ctx);
                    }
                }
                Key::Space | Key::Enter => {
                    self.with_keys = true;
                    match self.from.take() {
                        None => self.from = Some(self.cell),
                        Some(from) => self.finish(ctx, from, self.cell),
                    }
                }
                _ => {
                    if let Some(way) = window::arrow(key) {
                        self.with_keys = true;
                        self.follow = true;
                        for i in 0..2 {
                            let step = if m.shift { [10, 5][i] } else { 1 };
                            self.cell[i] = self.cell[i].saturating_add_signed(way[i] as isize * step).min(500);
                        }
                    }
                }
            }
        }
    }

    /// Type the label of a box.
    fn label_keys(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            let Some(label) = &mut self.label else { return };
            let mut new = label.text.clone();
            match e {
                Event::Text(t) => new.push_str(&t),
                Event::Paste(t) => new.push_str(&t),
                Event::Key { key: Key::Backspace, pressed: true, .. } => drop(new.pop()),
                Event::Key { key: Key::Enter, pressed: true, .. } => {
                    self.label = None;
                    return;
                }
                _ => continue,
            }
            let mut sketch = Sketch::new(&self.open.text);
            if sketch.set_label(label.frame, &new) {
                label.text = new;
                self.open.text = sketch.text();
                self.touch(ctx);
            } else {
                self.toast.say(ctx, false, "The box is too small for more.");
            }
        }
    }

    fn choose(&mut self, tool: Tool) {
        (self.tool, self.from, self.label) = (tool, None, None);
        self.focus = (tool == Tool::Text).then_some("note");
    }

    // ---------------------------------------------------------------- drawing

    /// What the tool makes between two cells, and the box if it is one.
    fn apply(&self, from: Cell, to: Cell) -> (Sketch, bool, Option<Frame>) {
        let mut s = Sketch::new(&self.open.text);
        let (done, frame) = match self.tool {
            Tool::Box => {
                let f = s.frame(from, to);
                (f.is_some(), f)
            }
            Tool::Arrow => (s.arrow(from, to), None),
            Tool::Erase => {
                s.erase(from, to);
                (true, None)
            }
            Tool::Text => (false, None),
        };
        (s, done, frame)
    }

    fn finish(&mut self, ctx: &egui::Context, from: Cell, to: Cell) {
        self.label = None;
        let sketch = Sketch::new(&self.open.text);
        // Without moving: write in this box.
        if from == to && self.tool != Tool::Erase {
            if let Some(frame) = sketch.frame_at(to) {
                self.undo.push(self.open.text.clone());
                self.label = Some(Label { frame, text: sketch.label(frame) });
            }
            return;
        }
        let (sketch, done, frame) = self.apply(from, to);
        if done {
            self.undo.push(std::mem::replace(&mut self.open.text, sketch.text()));
            self.label = frame.map(|frame| Label { frame, text: sketch.label(frame) });
            self.touch(ctx);
        }
    }

    // ---------------------------------------------------------------- windows

    fn show_folder(&mut self, ctx: &egui::Context) {
        self.save(ctx);
        let _ = std::fs::create_dir_all(self.store.folder());
        let program = if cfg!(windows) { "explorer.exe" } else { "xdg-open" };
        #[cfg(windows)]
        crate::platform::allow_foreground_any();
        if let Err(e) = Command::new(program).arg(self.store.folder()).spawn() {
            self.toast.say(ctx, false, format!("Cannot open the folder: {e}"));
        }
    }

    fn copy_all(&mut self, ctx: &egui::Context) {
        #[cfg(not(test))]
        let result = crate::copy_path::put(&calc::with_results(&self.open.text));
        #[cfg(test)]
        let result: Result<(), String> = Ok(());
        match result {
            Ok(()) => self.toast.say(ctx, true, "Note copied, with its results"),
            Err(e) => self.toast.say(ctx, false, e),
        }
    }

    fn frame(&mut self, ctx: &egui::Context) {
        if window::escape(ctx, true) {
            if self.label.take().is_some() || self.from.take().is_some() {
            } else if self.tool != Tool::Text {
                self.choose(Tool::Text);
            } else if self.leave(ctx) || std::mem::replace(&mut self.warned, true) {
                return ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.leave(ctx) && !std::mem::replace(&mut self.warned, true) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        // Coming back, another program may have changed something.
        let focused = ctx.input(|i| i.focused);
        if focused && !std::mem::replace(&mut self.focused, focused) {
            self.look_again(ctx);
        }
        self.focused = focused;
        // Ctrl+Shift+C arrives as this event, like Ctrl+C.
        if ctx.input(|i| i.modifiers.shift && i.events.contains(&Event::Copy)) {
            ctx.input_mut(|i| i.events.retain(|e| *e != Event::Copy));
            self.copy_all(ctx);
        }
        self.keys(ctx);

        egui::CentralPanel::default().frame(window::surface(ctx)).show(ctx, |ui| {
            let whole = ui.max_rect();
            let mut side = whole;
            side.max.x = side.min.x + SIDE;
            let mut main = whole;
            main.min.x = side.max.x;
            ui.painter().rect_filled(side, window::corners(ctx, true, false), Color32::from_gray(249));
            ui.painter().vline(side.max.x, whole.y_range(), Stroke::new(1.0_f32, LINE));
            let todo = self.side(ui, side);
            let head = Rect::from_min_size(main.min + vec2(0.0, BAR), vec2(main.width(), HEAD));
            self.head(ui, head);
            let mut body = main;
            body.min.y = head.max.y;
            body.max.y -= FOOT;
            if self.tool == Tool::Text {
                self.text(ui, body);
            } else {
                self.canvas(ui, body);
            }
            self.foot(ui, Rect::from_min_max(pos2(main.min.x, body.max.y), main.max));
            window::chrome(ui, whole);
            if let Some(todo) = todo {
                self.act(ctx, todo);
            }
        });
        if let Some(field) = self.focus.take() {
            ctx.memory_mut(|m| m.request_focus(Id::new(field)));
            ctx.request_repaint();
        }
        if let Some(at) = self.open.changed_at {
            let left = at + WAIT - ctx.input(|i| i.time);
            if left <= 0.0 {
                self.save(ctx);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            }
        }
        self.toast.show(ctx, self.from.is_some());
        window::help(ctx, &[
            ("Ctrl + N", "New note"),
            ("Ctrl + F", "Search; Up, Down and Enter open"),
            ("Ctrl + Del", "There: delete the note"),
            ("F2", "Its name"),
            ("Ctrl + Shift + C", "Copy all, with the results"),
            ("Ctrl + O", "Folder with the .txt files"),
            ("Ctrl + D", "Draw, or write again"),
            ("1  2  3", "Drawing: box, arrow, erase"),
            ("Arrows", "Drawing: move (Shift: far)"),
            ("Space", "Drawing: start, and finish"),
            ("Ctrl + Z", "Undo"),
        ]);
    }

    fn look_again(&mut self, ctx: &egui::Context) {
        self.all = self.store.list();
        if let (Some((path, known)), None) = (&self.open.file, self.open.changed_at) {
            match store::read(path) {
                Ok(now) if now.text != known.text => {
                    let path = path.clone();
                    self.load(ctx, path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.toast.say(ctx, false, "The file of this note is not there any more. It is written again when you change it.");
                }
                _ => {}
            }
        }
    }

    fn side(&mut self, ui: &mut Ui, area: Rect) -> Option<Do> {
        let ctx = ui.ctx().clone();
        let mut todo = None;
        let field = Rect::from_min_size(area.min + vec2(12.0, 14.0), vec2(SIDE - 24.0, 30.0));
        ui.painter().rect_filled(field, 8.0, Color32::from_gray(238));
        let edit = TextEdit::singleline(&mut self.search)
            .id(Id::new("search"))
            .hint_text("Search")
            .frame(false)
            .font(FontId::proportional(14.0))
            .text_color(INK)
            .vertical_align(egui::Align::Center);
        window::marked(ui, |ui| ui.put(field.shrink2(vec2(10.0, 4.0)), edit));

        let new = Rect::from_min_size(pos2(area.min.x + 12.0, field.max.y + 8.0), vec2(SIDE - 24.0, 30.0));
        let resp = ui.interact(new, Id::new("new"), CLICK).on_hover_text("Ctrl+N");
        if resp.hovered() {
            ui.painter().rect_filled(new, 8.0, Color32::from_gray(238));
        }
        ui.painter().text(new.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, "+  New note", FontId::proportional(14.0), INK);
        if resp.clicked() {
            self.new_note(&ctx);
        }

        let list = Rect::from_min_max(pos2(area.min.x, new.max.y + 6.0), area.max - vec2(1.0, 6.0));
        let shown = self.shown();
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(list));
        ui.set_clip_rect(list);
        ScrollArea::vertical().id_salt("list").auto_shrink(false).show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for &i in &shown {
                let (r, resp) = ui.allocate_exact_size(vec2(SIDE - 1.0, ROW), CLICK);
                let r = r.shrink2(vec2(8.0, 0.0));
                let note = &self.all[i];
                let current = self.is_open(&note.path);
                if current && self.tool == Tool::Text && std::mem::take(&mut self.follow) {
                    ui.scroll_to_rect(r, None);
                }
                let p = ui.painter();
                let hot = ui.rect_contains_pointer(r);
                if current || hot {
                    p.rect_filled(r, 8.0, Color32::from_gray(if current { 230 } else { 241 }));
                }
                let room = r.width() - if hot { 44.0 } else { 20.0 };
                // The first line is its name, usually.
                let preview = note.text.lines().map(str::trim).find(|l| !l.is_empty() && store::clean(l) != note.name && !is_drawn(l));
                // Its font has no arrow.
                let preview = preview.unwrap_or_default().replace('→', "=");
                for (text, size, ink, y) in [(note.name.as_str(), 14.0, INK, -9.0), (preview.as_str(), 12.0, MUTED, 10.0)] {
                    let galley = p.layout_job(crate::clip::lines(text, size, ink, room, 1, false));
                    p.galley(pos2(r.min.x + 10.0, r.center().y + y - galley.size().y / 2.0), galley, ink);
                }
                if hot {
                    let center = pos2(r.max.x - 18.0, r.center().y);
                    let place = Rect::from_center_size(center, vec2(26.0, 26.0));
                    let b = ui.interact(place, Id::new(("delete", &note.path)), CLICK);
                    if b.hovered() {
                        ui.painter().rect_filled(place, 6.0, Color32::from_gray(215));
                    }
                    trash_icon(ui.painter(), center, INK);
                    if b.on_hover_text("Move to the folder \"Deleted\"").clicked() {
                        todo = Some(Do::Delete(note.path.clone()));
                    }
                }
                if resp.clicked() && todo.is_none() {
                    todo = Some(Do::Open(note.path.clone()));
                    self.focus = (self.tool == Tool::Text).then_some("note");
                }
            }
            if shown.is_empty() {
                ui.add_space(20.0);
                let text = if self.all.is_empty() { "Your notes appear here" } else { "Nothing found" };
                ui.vertical_centered(|ui| ui.weak(text));
            }
        });
        todo
    }

    fn head(&mut self, ui: &mut Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        let tools = 4.0 * 58.0;
        let field = Rect::from_min_max(area.min + vec2(MARGIN, 4.0), area.max - vec2(MARGIN + tools + 12.0, 8.0));
        let hint = if self.open.unnamed { "Named after its first line" } else { "Name" };
        let edit = TextEdit::singleline(&mut self.open.name)
            .id(Id::new("name"))
            .hint_text(hint)
            .frame(false)
            .font(FontId::proportional(20.0))
            .text_color(INK)
            .margin(vec2(0.0, 0.0))
            .vertical_align(egui::Align::Center);
        let resp = window::marked(ui, |ui| ui.put(field, edit));
        if resp.changed() {
            self.open.unnamed = false;
        }
        if resp.lost_focus() {
            let name = self.open.name.trim().to_owned();
            if name.is_empty() {
                self.open.unnamed = self.open.file.is_none();
                self.open.name = self.open.file.as_ref().map(|f| stem(&f.0)).unwrap_or_default();
            } else if !self.open.unnamed {
                self.rename(&ctx, &name);
            }
            if ctx.input(|i| i.key_pressed(Key::Enter)) {
                self.focus = Some("note");
            }
        }
        for (i, (tool, name, about)) in TOOLS.into_iter().enumerate() {
            let min = pos2(area.max.x - MARGIN - tools + 58.0 * i as f32, area.min.y + 7.0);
            let r = Rect::from_min_size(min, vec2(54.0, 28.0));
            let resp = ui.interact(r, Id::new(("tool", i)), CLICK).on_hover_text(about);
            let on = tool == self.tool;
            let fill = if on { INK } else { Color32::from_gray(if resp.hovered() { 232 } else { 244 }) };
            ui.painter().rect_filled(r, 7.0, fill);
            let ink = if on { SURFACE } else { INK };
            ui.painter().text(r.center(), Align2::CENTER_CENTER, name, FontId::proportional(13.0), ink);
            if resp.clicked() {
                self.choose(tool);
                self.with_keys = false;
            }
        }
    }

    fn foot(&self, ui: &Ui, area: Rect) {
        let text = match (self.tool, &self.label) {
            (_, Some(_)) => "Type the label, Enter to finish",
            (Tool::Text, _) => "2 * 3 shows its result  ·  price = 50 can be used below  ·  total adds the lines above  ·  F1 for keys",
            (Tool::Box, _) => "Drag to draw a box  ·  Click one to change its label  ·  Esc to write",
            (Tool::Arrow, _) => "Drag from one box to another  ·  Esc to write",
            (Tool::Erase, _) => "Drag over what has to go  ·  Ctrl+Z to undo  ·  Esc to write",
        };
        ui.painter().text(area.left_center() + vec2(MARGIN, -4.0), Align2::LEFT_CENTER, text, FontId::proportional(12.0), MUTED);
    }

    fn text(&mut self, ui: &mut Ui, area: Rect) {
        let area = area.shrink2(vec2(MARGIN, 0.0));
        // Lines of a drawing have to stay whole.
        let wrap = !is_drawn(&self.open.text);
        let width = if wrap { area.width() - 90.0 } else { f32::INFINITY };
        let results = calc::results(&self.open.text);
        let mut layouter = |ui: &Ui, text: &str, _: f32| ui.fonts(|f| f.layout_job(job(text, width)));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        let output = ScrollArea::both().id_salt("text").auto_shrink(false).show(&mut ui, |ui| {
            let edit = TextEdit::multiline(&mut self.open.text)
                .id(Id::new("note"))
                .hint_text("Write here")
                .font(FONT)
                .text_color(INK)
                .frame(false)
                .margin(vec2(0.0, 4.0))
                .lock_focus(true)
                .desired_width(if wrap { area.width() } else { f32::INFINITY })
                .min_size(vec2(area.width(), area.height() - 4.0))
                .layouter(&mut layouter);
            let output = window::marked(ui, |ui| edit.show(ui));
            // At the end of each line that has a result
            let mut end = 0;
            for (line, result) in output.galley.text().split('\n').zip(&results) {
                end += line.chars().count();
                if let Some(result) = result {
                    let at = output.galley.pos_from_ccursor(CCursor::new(end));
                    paint_result(ui, output.galley_pos + vec2(at.max.x, at.min.y), result);
                }
                end += 1;
            }
            output
        });
        if output.inner.response.changed() {
            self.touch(ui.ctx());
        }
    }

    fn canvas(&mut self, ui: &mut Ui, area: Rect) {
        let area = area.shrink2(vec2(MARGIN, 0.0));
        let wide = ui.fonts(|f| f.layout_no_wrap("─".repeat(100), FONT, INK).size().x) / 100.0;
        let cell = vec2(wide, LINE_HEIGHT);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        child.set_clip_rect(area);
        ScrollArea::both().id_salt("text").auto_shrink(false).drag_to_scroll(false).show(&mut child, |ui| {
            // Room to go on drawing, to the right and below
            let [columns, rows] = Sketch::new(&self.open.text).size();
            let used = [columns.max(self.cell[0]) + 12, rows.max(self.cell[1]) + 6];
            let size = area.size().max(vec2(used[0] as f32 * cell.x, used[1] as f32 * cell.y));
            let sense = Sense { click: true, drag: true, focusable: false };
            let (r, resp) = ui.allocate_exact_size(size, sense);
            let origin = r.min + vec2(0.0, 4.0);
            let at = |p: Pos2| -> Cell {
                let v = (p - origin) / cell;
                [v.x.max(0.0) as usize, v.y.max(0.0) as usize]
            };
            let place = |c: Cell| Rect::from_min_size(origin + vec2(c[0] as f32, c[1] as f32) * cell, cell);
            let pointer = resp.interact_pointer_pos().map(at);
            if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
                // Leave a field, so that the label can be typed.
                ui.memory_mut(|m| {
                    if let Some(id) = m.focused() {
                        m.surrender_focus(id);
                    }
                });
                (self.from, self.with_keys, self.label) = (pointer, false, None);
            }
            if let (Some(p), false) = (pointer, self.with_keys) {
                self.cell = p;
            }
            if ui.input(|i| i.pointer.primary_released()) && !self.with_keys {
                if let Some(from) = self.from.take() {
                    self.finish(ui.ctx(), from, self.cell);
                }
            }
            let erased = self.from.filter(|_| self.tool == Tool::Erase);
            let text = match self.from {
                Some(from) if erased.is_none() && from != self.cell => self.apply(from, self.cell).0.text(),
                _ => self.open.text.replace('\t', "    "),
            };
            let p = ui.painter();
            let galley = ui.fonts(|f| f.layout_job(job(&text, f32::INFINITY)));
            p.galley(origin, galley, INK);
            for (y, (line, result)) in text.split('\n').zip(calc::results(&text)).enumerate() {
                if let Some(result) = result {
                    paint_result(ui, origin + vec2(line.chars().count() as f32, y as f32) * cell, &result);
                }
            }
            if let Some(from) = erased {
                p.rect(place(from).union(place(self.cell)), 2.0, Color32::from_black_alpha(20), Stroke::new(1.0_f32, INK));
            }
            if let Some(label) = &self.label {
                p.rect_stroke(place(label.frame.min).union(place(label.frame.max)), 4.0, Stroke::new(1.5_f32, ACCENT));
            } else if self.with_keys {
                p.rect(place(self.cell), 1.0, ACCENT.gamma_multiply(0.25), Stroke::new(1.5_f32, ACCENT));
            }
            if std::mem::take(&mut self.follow) {
                ui.scroll_to_rect(place(self.cell).expand(20.0), None);
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
        });
    }
}

/// `end` is the upper end of its line.
fn paint_result(ui: &Ui, end: Pos2, result: &str) {
    let mut job = job(&format!("→ {result}"), f32::INFINITY);
    job.sections[0].format.color = RESULT;
    let galley = ui.fonts(|f| f.layout_job(job));
    ui.painter().galley(end + vec2(12.0, 0.0), galley, RESULT);
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn job(text: &str, width: f32) -> LayoutJob {
    let format = TextFormat { font_id: FONT, color: INK, line_height: Some(LINE_HEIGHT), ..Default::default() };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = width;
    job
}

impl eframe::App for Notes {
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
    use eframe::egui::{PointerButton, RawInput, Vec2};

    const WINDOW: Vec2 = vec2(940.0, 640.0);

    struct Driver {
        ctx: egui::Context,
        ui: Notes,
        time: f64,
        closed: bool,
    }

    impl Driver {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("fares-notes-window-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self::at(dir)
        }

        fn at(dir: PathBuf) -> Self {
            let ctx = egui::Context::default();
            let ui = Notes::new(&ctx, Store::new(dir));
            let mut d = Self { ctx, ui, time: 0.0, closed: false };
            d.wait();
            d
        }

        fn send(&mut self, events: Vec<Event>, modifiers: Modifiers) {
            self.time += 0.05;
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, WINDOW));
            let input = RawInput { screen_rect, time: Some(self.time), events, modifiers, focused: true, ..Default::default() };
            let ui = &mut self.ui;
            let out = self.ctx.run(input, |ctx| ui.frame(ctx));
            self.closed |= out.viewport_output[&egui::ViewportId::ROOT].commands.contains(&ViewportCommand::Close);
        }

        fn wait(&mut self) {
            for _ in 0..20 {
                self.send(vec![], Modifiers::NONE);
            }
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            self.send(vec![event(true)], modifiers);
            self.send(vec![event(false)], Modifiers::NONE);
        }

        fn ctrl(&mut self, key: Key) {
            self.key(key, Modifiers { ctrl: true, command: true, ..Modifiers::NONE });
        }

        fn write(&mut self, text: &str) {
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    self.key(Key::Enter, Modifiers::NONE);
                }
                self.send(vec![Event::Text(line.into())], Modifiers::NONE);
            }
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.send(vec![Event::PointerMoved(from)], Modifiers::NONE);
            self.send(vec![button(from, true)], Modifiers::NONE);
            for i in 1..=4 {
                self.send(vec![Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))], Modifiers::NONE);
            }
            self.send(vec![button(to, false)], Modifiers::NONE);
            self.send(vec![], Modifiers::NONE);
        }

        fn click(&mut self, at: Pos2) {
            self.drag(at, at);
        }

        /// Middle of a cell of the drawing
        fn cell(&self, x: usize, y: usize) -> Pos2 {
            let wide = self.ctx.fonts(|f| f.layout_no_wrap("─".repeat(100), FONT, INK).size().x) / 100.0;
            pos2(SIDE + MARGIN, BAR + HEAD + 4.0) + vec2((x as f32 + 0.5) * wide, (y as f32 + 0.5) * LINE_HEIGHT)
        }

        fn file(&self, name: &str) -> String {
            let path = self.ui.store.folder().join(format!("{name}.txt"));
            store::read(&path).unwrap_or_else(|e| panic!("{name}: {e}")).text
        }

        fn names(&self) -> Vec<String> {
            self.ui.store.list().into_iter().map(|n| n.name).collect()
        }

        fn done(self) {
            std::fs::remove_dir_all(self.ui.store.folder()).unwrap();
        }
    }

    #[test]
    fn the_font_has_what_drawings_need() {
        let ctx = egui::Context::default();
        let _ = ctx.run(RawInput::default(), |ctx| {
            ctx.fonts(|f| {
                assert!(f.has_glyphs(&FONT, "─│┌┐└┘├┤┬┴┼►◄▲▼→"));
                let wide = |c: char| f.glyph_width(&FONT, c);
                for c in "─│┌►◄▲▼".chars() {
                    assert!((wide(c) - wide('a')).abs() < 0.1, "{c} is {} instead of {}", wide(c), wide('a'));
                }
            });
        });
    }

    #[test]
    fn writes_calculates_and_saves_by_itself() {
        let mut d = Driver::new("write");
        d.write("Trip to Cusco\nhotel = 80 * 3\nhotel + 10%");
        assert!(d.names().is_empty() || d.ui.open.changed_at.is_some());
        d.wait();
        assert_eq!(d.file("Note"), "Trip to Cusco\nhotel = 80 * 3 → 240\nhotel + 10% → 264");
        // Leaving names it.
        d.ctrl(Key::N);
        assert_eq!(d.names(), ["Trip to Cusco"]);
        d.write("Shop");
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.closed);
        assert_eq!(d.names().len(), 2);
        assert_eq!(d.file("Shop"), "Shop");
        // Open again: the last one, without the results in the text
        let mut d = Driver::at(d.ui.store.folder().into());
        d.ctrl(Key::F);
        d.send(vec![Event::Text("cusco".into())], Modifiers::NONE);
        d.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(d.ui.open.text, "Trip to Cusco\nhotel = 80 * 3\nhotel + 10%");
        d.wait();
        assert_eq!(d.ui.open.changed_at, None, "looking changes nothing");
        // Another name
        d.key(Key::F2, Modifiers::NONE);
        d.ctrl(Key::A);
        d.send(vec![Event::Text("Peru".into())], Modifiers::NONE);
        d.key(Key::Enter, Modifiers::NONE);
        d.wait();
        assert!(d.names().contains(&"Peru".to_owned()), "{:?}", d.names());
        d.ctrl(Key::F);
        d.ctrl(Key::Delete);
        assert_eq!(d.names(), ["Shop"]);
        assert!(d.ui.store.folder().join("Deleted/Peru.txt").exists());
        d.done();
    }

    #[test]
    fn draws_with_the_mouse() {
        let mut d = Driver::new("mouse");
        d.write("Map");
        d.click(pos2(WINDOW.x - MARGIN - 4.0 * 58.0 + 58.0 + 20.0, BAR + 20.0));
        assert_eq!(d.ui.tool, Tool::Box);
        d.drag(d.cell(0, 2), d.cell(10, 4));
        d.write("Login 1");
        d.key(Key::Enter, Modifiers::NONE);
        d.drag(d.cell(20, 2), d.cell(28, 4));
        d.write("Home");
        d.click(pos2(WINDOW.x - MARGIN - 4.0 * 58.0 + 116.0 + 20.0, BAR + 20.0));
        d.drag(d.cell(5, 3), d.cell(24, 3));
        d.wait();
        let expected = "Map\n\n┌─────────┐         ┌───────┐\n│ Login 1 ├────────►│ Home  │\n└─────────┘         └───────┘";
        assert_eq!(d.file("Note"), expected);
        // A click changes a label, and undo goes back.
        d.click(d.cell(24, 3));
        for _ in 0..4 {
            d.key(Key::Backspace, Modifiers::NONE);
        }
        d.write("End");
        d.key(Key::Enter, Modifiers::NONE);
        assert!(d.ui.open.text.contains("►│  End  │"), "{}", d.ui.open.text);
        d.ctrl(Key::Z);
        assert_eq!(d.ui.open.text, expected);
        d.key(Key::Num3, Modifiers::NONE);
        d.drag(d.cell(0, 2), d.cell(40, 6));
        assert_eq!(d.ui.open.text.trim(), "Map");
        // Esc: first writing again, then closing
        d.key(Key::Escape, Modifiers::NONE);
        assert!(!d.closed && d.ui.tool == Tool::Text);
        d.key(Key::Escape, Modifiers::NONE);
        assert!(d.closed);
        d.done();
    }

    #[test]
    fn draws_with_the_keyboard_only() {
        let mut d = Driver::new("keys");
        let go = |d: &mut Driver, key, n| (0..n).for_each(|_| d.key(key, Modifiers::NONE));
        d.ctrl(Key::D);
        d.key(Key::Space, Modifiers::NONE);
        go(&mut d, Key::ArrowRight, 6);
        go(&mut d, Key::ArrowDown, 2);
        d.key(Key::Space, Modifiers::NONE);
        d.write("A 1");
        d.key(Key::Enter, Modifiers::NONE);
        d.key(Key::Num2, Modifiers::NONE);
        d.key(Key::ArrowUp, Modifiers::NONE);
        d.key(Key::Space, Modifiers::NONE);
        d.key(Key::ArrowRight, Modifiers::SHIFT);
        d.key(Key::Space, Modifiers::NONE);
        assert_eq!(d.ui.open.text, "┌─────┐\n│ A 1 ├─────────►\n└─────┘");
        // Write below it
        d.ctrl(Key::D);
        d.wait();
        assert!(Notes::has_focus(&d.ctx, "note"));
        d.done();
    }

    #[test]
    fn never_overwrites_what_others_wrote() {
        let mut d = Driver::new("others");
        d.write("mine");
        d.wait();
        let path = d.ui.store.folder().join("Note.txt");
        std::fs::write(&path, "theirs").unwrap();
        d.write(" too");
        d.wait();
        assert_eq!((d.file("Note"), d.file("Note - mine")), ("theirs".into(), "mine too".into()));
        // Nothing typed: theirs is shown when coming back.
        std::fs::write(d.ui.store.folder().join("Note - mine.txt"), "newer").unwrap();
        d.ui.focused = false;
        d.wait();
        assert_eq!(d.ui.open.text, "newer");
        d.done();
    }
}
