//! PDF window: the pages as small pictures. Pages arranges them, Merge
//! arranges whole files, Split and Images write chosen pages.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Area, Color32, ColorImage, CursorIcon, FontId, Id, Key, Layout, Mesh, Modifiers, Order,
    Painter, Pos2, Rect, ScrollArea, Sense, Shape, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
    ViewportCommand,
};
use tool_pdf::{Page, Picture, Viewer};

use crate::draw::{button, separator, trash_icon, undo_icon};
use crate::radial::{Action, Outcome, RadialMenu, Ring, DISC};
use crate::theme::{self, shadow, ERROR, INK, LINE, MUTED, SURFACE};
use crate::window::{self, arrow, choose_output, cycle, pill, same_file, Job, Toast, BAR, MARGIN};
use crate::PdfTool;

/// Height of controls and button below the pages.
const PANEL: f32 = 124.0;
/// A page with its number, and the room for the page alone.
const CELL: Vec2 = vec2(172.0, 232.0);
const PAPER: Vec2 = vec2(144.0, 188.0);
/// Longer side in pixels of pages in the list, and of one page alone.
const SMALL: u32 = 420;
const LARGE: u32 = 2000;
/// Small pictures kept in memory.
const KEEP: usize = 300;

pub fn run(files: Vec<PathBuf>, tool: PdfTool) -> eframe::Result<()> {
    eframe::run_native(
        "Fares",
        window::options(),
        Box::new(move |cc| {
            window::soften(cc);
            Ok(Box::new(PdfEditor::new(&cc.egui_ctx, files, tool)))
        }),
    )
}

// ------------------------------------------------------------- drawing pages

/// Source, page, and longer side in pixels
type Wish = (usize, usize, u32);

#[derive(Default)]
struct Wanted {
    open: VecDeque<PathBuf>,
    pages: Vec<Wish>,
    /// Taken by the thread and not yet received by the window
    busy: Vec<Wish>,
    stop: bool,
}

struct FileInfo {
    path: PathBuf,
    sizes: Vec<[f32; 2]>,
    locked: bool,
}

enum Message {
    Opened(FileInfo),
    Failed(PathBuf, String),
    Drawn(Wish, Option<Picture>),
}

/// Opens files and draws pages on its own thread. Only the pages asked for
/// last are drawn, so scrolling never has to wait for pages that are gone.
struct Loader {
    wanted: Arc<(Mutex<Wanted>, Condvar)>,
    messages: mpsc::Receiver<Message>,
    thread: Option<JoinHandle<()>>,
}

impl Loader {
    fn start(ctx: &egui::Context) -> Self {
        let wanted = Arc::new((Mutex::new(Wanted::default()), Condvar::new()));
        let (tx, messages) = mpsc::channel();
        let (requests, ctx) = (wanted.clone(), ctx.clone());
        let thread = std::thread::spawn(move || {
            let mut viewers: Vec<Viewer> = vec![];
            let (lock, wake) = &*requests;
            loop {
                let mut w = lock.lock().unwrap();
                while !w.stop && w.open.is_empty() && w.pages.is_empty() {
                    w = wake.wait(w).unwrap();
                }
                if w.stop {
                    return;
                }
                let message = if let Some(path) = w.open.pop_front() {
                    drop(w);
                    match Viewer::open(&path) {
                        Ok(v) => {
                            let info = FileInfo { path, sizes: v.sizes().to_vec(), locked: v.locked() };
                            viewers.push(v);
                            Message::Opened(info)
                        }
                        Err(e) => Message::Failed(path, e.to_string()),
                    }
                } else {
                    let wish = w.pages.remove(0);
                    w.busy.push(wish);
                    drop(w);
                    Message::Drawn(wish, viewers.get(wish.0).and_then(|v| v.draw(wish.1, 0, wish.2).ok()))
                };
                if tx.send(message).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self { wanted, messages, thread: Some(thread) }
    }

    fn change(&self, change: impl FnOnce(&mut Wanted)) {
        change(&mut self.wanted.0.lock().unwrap());
        self.wanted.1.notify_one();
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.change(|w| w.stop = true);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// --------------------------------------------------------------------- window

#[derive(Clone, Copy, PartialEq)]
struct Item {
    page: Page,
    on: bool,
}

/// What is shown and moved as one: a page, or in Merge a whole file.
struct Card {
    /// Numbers in the list of items
    items: Vec<usize>,
    on: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SplitInto {
    One,
    Each,
}

struct PdfEditor {
    tool: PdfTool,
    loader: Loader,
    /// Files asked for that are not open yet
    opening: usize,
    files: Vec<FileInfo>,
    items: Vec<Item>,
    undo: Vec<Vec<Item>>,
    /// None = cannot be drawn
    small: HashMap<(usize, usize), Option<TextureHandle>>,
    large: Option<((usize, usize), Option<TextureHandle>)>,
    /// Item shown alone
    alone: Option<usize>,
    /// Card clicked last, for Shift
    anchor: usize,
    dragged: Option<usize>,
    /// Card for the keys, and whether it is marked
    cursor: usize,
    keyed: bool,
    /// Scroll to it.
    follow: bool,
    columns: usize,
    error: Option<String>,
    split: SplitInto,
    png: bool,
    dots: u32,
    job: Option<Job>,
    menu: Option<RadialMenu>,
    menu_pos: Option<Pos2>,
    toast: Toast,
    ask_where: bool,
    ask_files: bool,
}

impl PdfEditor {
    fn new(ctx: &egui::Context, files: Vec<PathBuf>, tool: PdfTool) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(theme::visuals());
        let mut e = Self {
            tool,
            loader: Loader::start(ctx),
            opening: 0,
            files: vec![],
            items: vec![],
            undo: vec![],
            small: HashMap::new(),
            large: None,
            alone: None,
            anchor: 0,
            dragged: None,
            cursor: 0,
            keyed: false,
            follow: false,
            columns: 1,
            error: None,
            split: SplitInto::One,
            png: true,
            dots: 200,
            job: None,
            menu: None,
            menu_pos: None,
            toast: Toast::default(),
            ask_where: false,
            ask_files: false,
        };
        e.add(files);
        e
    }

    fn add(&mut self, files: Vec<PathBuf>) {
        self.opening += files.len();
        self.loader.change(|w| w.open.extend(files));
    }

    /// Whether the order can be changed.
    fn arranges(&self) -> bool {
        matches!(self.tool, PdfTool::Pages | PdfTool::Merge)
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.loader.messages.try_recv() {
            match m {
                Message::Opened(info) => {
                    self.opening -= 1;
                    self.error = None;
                    if self.files.is_empty() {
                        let name = info.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        ctx.send_viewport_cmd(ViewportCommand::Title(name));
                        self.toast.say(ctx, true, self.hint());
                    }
                    if info.locked && self.tool != PdfTool::Images {
                        self.toast.say(ctx, false, LOCKED);
                    }
                    let source = self.files.len();
                    let pages = (0..info.sizes.len()).map(|page| Page { source, page, turns: 0 });
                    self.items.extend(pages.map(|page| Item { page, on: false }));
                    self.files.push(info);
                    self.undo.clear();
                }
                Message::Failed(path, e) => {
                    self.opening -= 1;
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let text = format!("{name}: {e}");
                    if self.files.is_empty() {
                        self.error = Some(text);
                    } else {
                        self.toast.say(ctx, false, text);
                    }
                }
                Message::Drawn(wish @ (source, page, long), picture) => {
                    self.loader.change(|w| w.busy.retain(|b| *b != wish));
                    let texture = picture.map(|p| {
                        let pixels = ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.rgba);
                        ctx.load_texture("page", pixels, TextureOptions::LINEAR)
                    });
                    if long == SMALL {
                        self.small.insert((source, page), texture);
                    } else {
                        self.large = Some(((source, page), texture));
                    }
                }
            }
        }
        if let Some((result, close)) = self.job.as_ref().and_then(Job::done) {
            self.job = None;
            match result {
                Ok(_) if close => ctx.send_viewport_cmd(ViewportCommand::Close),
                Ok(path) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    self.toast.say(ctx, true, format!("Saved {name}"));
                }
                Err(e) => self.toast.say(ctx, false, e),
            }
        }
    }

    fn hint(&self) -> &'static str {
        match self.tool {
            PdfTool::Pages => "Click to select  ·  Drag to move  ·  Double-click to look closer  ·  F1 for keys",
            PdfTool::Merge => "Drag to change the order  ·  Drop more files here  ·  F1 for keys",
            PdfTool::Split | PdfTool::Images => "Click to select pages  ·  Double-click to look closer  ·  F1 for keys",
        }
    }

    // ---------------------------------------------------------------- arranging

    fn cards(&self) -> Vec<Card> {
        if self.tool != PdfTool::Merge {
            return self.items.iter().enumerate().map(|(i, it)| Card { items: vec![i], on: it.on }).collect();
        }
        let mut cards: Vec<Card> = vec![];
        for (i, it) in self.items.iter().enumerate() {
            match cards.iter_mut().find(|c| self.items[c.items[0]].page.source == it.page.source) {
                Some(c) => {
                    c.items.push(i);
                    c.on &= it.on;
                }
                None => cards.push(Card { items: vec![i], on: it.on }),
            }
        }
        cards
    }

    fn remember(&mut self) {
        self.undo.push(self.items.clone());
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
    }

    fn undo(&mut self) {
        if let Some(items) = self.undo.pop() {
            self.items = items;
        }
    }

    fn selected(&self) -> usize {
        self.items.iter().filter(|i| i.on).count()
    }

    fn select_all(&mut self) {
        let on = self.selected() < self.items.len();
        self.items.iter_mut().for_each(|i| i.on = on);
    }

    /// With `range` everything from the card clicked before.
    fn click(&mut self, card: usize, range: bool) {
        let cards = self.cards();
        let Some(c) = cards.get(card) else { return };
        let (on, from) = if range { (true, self.anchor.min(cards.len() - 1)) } else { (!c.on, card) };
        for c in &cards[from.min(card)..=from.max(card)] {
            c.items.iter().for_each(|&i| self.items[i].on = on);
        }
        self.anchor = card;
    }

    fn turn(&mut self, turns: u8) {
        self.remember();
        for i in self.items.iter_mut().filter(|i| i.on) {
            i.page.turns = (i.page.turns + turns) % 4;
        }
    }

    fn delete(&mut self, ctx: &egui::Context) {
        if self.selected() == self.items.len() {
            return self.toast.say(ctx, false, "A PDF needs at least one page.");
        }
        self.remember();
        self.items.retain(|i| !i.on);
    }

    /// Put the dragged card, or all selected ones if it is one of them,
    /// before the card now at `to`.
    fn move_to(&mut self, dragged: usize, to: usize) {
        let cards = self.cards();
        let Some(d) = cards.get(dragged) else { return };
        let moves = |i: usize, c: &Card| i == dragged || d.on && c.on;
        let (mut before, mut moved, mut after) = (vec![], vec![], vec![]);
        for (i, c) in cards.iter().enumerate() {
            let part = if moves(i, c) {
                &mut moved
            } else if i < to {
                &mut before
            } else {
                &mut after
            };
            part.extend(c.items.iter().map(|&i| self.items[i]));
        }
        let new: Vec<Item> = [before, moved, after].concat();
        if new != self.items {
            self.remember();
            self.items = new;
        }
    }

    // ------------------------------------------------------------------- saving

    /// What the button writes. Empty if pages have to be selected first.
    fn output_pages(&self) -> Vec<Page> {
        let all = self.arranges() || self.selected() == 0 && !(self.tool == PdfTool::Split && self.split == SplitInto::One);
        self.items.iter().filter(|i| all || i.on).map(|i| i.page).collect()
    }

    fn many_files(&self, pages: &[Page]) -> bool {
        pages.len() > 1 && (self.tool == PdfTool::Images || self.tool == PdfTool::Split && self.split == SplitInto::Each)
    }

    fn extension(&self) -> &'static str {
        match self.tool {
            PdfTool::Images if self.png => "png",
            PdfTool::Images => "jpg",
            _ => "pdf",
        }
    }

    /// `<file>_<page>`, with zeros so that they sort well.
    fn page_name(&self, page: Page) -> String {
        let file = &self.files[page.source];
        let digits = file.sizes.len().to_string().len();
        let stem = file.path.file_stem().unwrap_or_default().to_string_lossy();
        format!("{stem}_page_{:0digits$}", page.page + 1)
    }

    fn suggested_output(&self) -> PathBuf {
        let pages = self.output_pages();
        let first = pages.first().map_or(0, |p| p.source);
        let input = &self.files[first].path;
        let single = self.tool == PdfTool::Images || self.tool == PdfTool::Split && self.split == SplitInto::Each;
        if self.many_files(&pages) {
            let stem = input.file_stem().unwrap_or_default().to_string_lossy();
            let name = if self.tool == PdfTool::Images { "images" } else { "pages" };
            return unused(input.with_file_name(format!("{stem}_{name}")));
        }
        let name = match self.tool {
            _ if single => self.page_name(pages[0]),
            tool => {
                let what = match tool {
                    PdfTool::Merge => "merged",
                    PdfTool::Split => "part",
                    _ => "edited",
                };
                format!("{}_{what}", input.file_stem().unwrap_or_default().to_string_lossy())
            }
        };
        unused(input.with_file_name(format!("{name}.{}", self.extension())))
    }

    /// Says so if it is not possible now.
    fn can_save(&mut self, ctx: &egui::Context) -> bool {
        if self.items.is_empty() || self.job.is_some() || self.opening > 0 {
            return false;
        }
        let pages = self.output_pages();
        let problem = if pages.is_empty() {
            "Click the pages to keep first."
        } else if self.tool != PdfTool::Images && pages.iter().any(|p| self.files[p.source].locked) {
            LOCKED
        } else {
            return true;
        };
        self.toast.say(ctx, false, problem);
        false
    }

    /// Save where the user chose, then close. For several files that is a folder.
    fn save_as(&mut self, ctx: &egui::Context, chosen: PathBuf) {
        if self.many_files(&self.output_pages()) {
            return self.save(ctx, chosen, true);
        }
        let ending = chosen.extension().map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        let known = match self.tool {
            PdfTool::Images => ending == "png" || ending == "jpg" || ending == "jpeg",
            _ => ending == "pdf",
        };
        let mut out = chosen;
        if !known {
            let mut name = out.into_os_string();
            name.push(format!(".{}", self.extension()));
            out = name.into();
            // The window only asked about replacing the name without extension.
            if out.exists() {
                return self.toast.say(ctx, false, "That file already exists. Choose another name.");
            }
        }
        if self.files.iter().any(|f| same_file(&out, &f.path)) {
            return self.toast.say(ctx, false, "That file is open here. Choose another name.");
        }
        self.save(ctx, out, true);
    }

    fn save(&mut self, ctx: &egui::Context, out: PathBuf, close: bool) {
        let pages = self.output_pages();
        let files: Vec<PathBuf> = self.files.iter().map(|f| f.path.clone()).collect();
        let (many, tool, dots) = (self.many_files(&pages), self.tool, self.dots);
        let names: Vec<String> = pages.iter().map(|&p| self.page_name(p)).collect();
        let (ending, repaint) = (self.extension(), ctx.clone());
        self.job = Some(Job::start(ctx, close, move |cancel, percent| {
            let progress = |p: f32| {
                percent.store((p * 100.0) as u32, Ordering::Relaxed);
                repaint.request_repaint();
            };
            let mut outputs = vec![out.clone()];
            let new_folder = many && !out.exists();
            if many {
                std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                let mut used = HashSet::new();
                outputs = names.iter().map(|n| free_name(&out, n, ending, &mut used)).collect();
            }
            let result = match tool {
                PdfTool::Images => tool_pdf::export(&files, &pages, &outputs, dots, cancel, progress),
                _ if many => tool_pdf::split(&files, &pages, &outputs, cancel, progress),
                _ => tool_pdf::save(&files, &pages, &out),
            };
            if result.is_err() && new_folder {
                // Only works if it is empty.
                let _ = std::fs::remove_dir(&out);
            }
            result.map(|()| out).map_err(|e| e.to_string())
        }));
    }

    // -------------------------------------------------------------------- frame

    fn frame(&mut self, ctx: &egui::Context) {
        if window::escape(ctx, false) && self.menu.take().is_none() && self.alone.take().is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        let dropped: Vec<PathBuf> = dropped.into_iter().filter(|f| tool_pdf::is_supported(f)).collect();
        if !dropped.is_empty() && self.job.is_none() {
            if self.arranges() {
                self.add(dropped);
            } else {
                *self = Self::new(ctx, dropped, self.tool);
            }
        }
        self.receive(ctx);
        if self.menu.is_none() && !self.items.is_empty() {
            for (key, m) in window::pressed(ctx) {
                self.key(ctx, key, m);
            }
        }

        let mut wishes = vec![];
        egui::CentralPanel::default()
            .frame(window::surface(ctx))
            .show(ctx, |ui| {
                let whole = ui.max_rect();
                let mut canvas = whole;
                canvas.min.y += BAR;
                if self.items.is_empty() {
                    let (text, color) = match &self.error {
                        Some(e) => (e.as_str(), ERROR),
                        None => ("Opening…", MUTED),
                    };
                    let width = canvas.width() - 2.0 * MARGIN;
                    let galley = ui.painter().layout(text.into(), FontId::proportional(16.0), color, width);
                    ui.painter().galley(canvas.center() - galley.size() / 2.0, galley, color);
                } else if self.alone.is_some() {
                    self.one_page(ui, canvas, &mut wishes);
                } else {
                    let mut list = canvas;
                    list.max.y -= PANEL;
                    self.grid(ui, list, &mut wishes);
                    let edge = Rect::from_x_y_ranges(list.x_range(), list.max.y..=canvas.max.y);
                    ui.painter().rect_filled(edge, 0.0, SURFACE);
                    ui.painter().hline(list.x_range(), list.max.y, Stroke::new(1.0_f32, LINE));
                }
                let clicked = ui.input(|i| i.pointer.secondary_clicked().then(|| i.pointer.interact_pos()).flatten());
                if let (Some(p), true, false) = (clicked, self.menu.is_none(), self.items.is_empty()) {
                    if canvas.contains(p) {
                        self.dragged = None;
                        self.menu_pos = Some(p);
                        self.menu = Some(RadialMenu::in_window(Ring::Pdf, ui.input(|i| i.time), false));
                    }
                }
                if let Some(menu) = &mut self.menu {
                    ui.painter().rect_filled(canvas, window::corners(ctx, false, true), Color32::from_white_alpha(170));
                    let center = canvas.shrink(DISC).clamp(self.menu_pos.unwrap_or(canvas.center()));
                    match menu.show(ui, center) {
                        Outcome::Chosen(Action::Pdf(tool)) => {
                            self.menu = None;
                            self.alone = None;
                            self.tool = tool;
                            (self.anchor, self.cursor) = (0, 0);
                            self.toast.say(ctx, true, self.hint());
                        }
                        Outcome::Dismissed => self.menu = None,
                        _ => {}
                    }
                }
                window::chrome(ui, whole);
            });
        self.loader.change(|w| {
            wishes.retain(|p| !w.busy.contains(p));
            w.pages = wishes;
        });
        if self.menu.is_none() && self.alone.is_none() && !self.items.is_empty() {
            self.controls(ctx);
        }
        self.toast.show(ctx, false);
        window::help(ctx, self.help());
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        if self.alone.is_some() {
            return &[("Arrows", "Other pages"), ("V, Space", "Back to all pages")];
        }
        match self.tool {
            PdfTool::Pages => &[
                ("Arrows", "Go to a page"),
                ("Space", "Select it"),
                ("Shift + arrows", "Select several"),
                ("Ctrl + arrows", "Move it, or the selected ones"),
                ("L  R", "Turn left, right"),
                ("Del, Ctrl + Z", "Remove, undo"),
                ("V", "Look closer"),
                ("Ctrl + O", "Add files"),
                ("Ctrl + A", "Select all or none"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
            ],
            PdfTool::Merge => &[
                ("Arrows", "Go to a file"),
                ("Ctrl + arrows", "Move it"),
                ("Del, Ctrl + Z", "Remove, undo"),
                ("V", "Look closer"),
                ("Ctrl + O", "Add files"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the first one"),
                ("Enter", "Save as, and close"),
            ],
            PdfTool::Split => &[
                ("Arrows", "Go to a page"),
                ("Space", "Select it"),
                ("Shift + arrows", "Select several"),
                ("Ctrl + A", "Select all or none"),
                ("F", "One PDF, or one per page"),
                ("V", "Look closer"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
                ("Backspace", "Cancel saving"),
            ],
            PdfTool::Images => &[
                ("Arrows", "Go to a page"),
                ("Space", "Select it"),
                ("Shift + arrows", "Select several"),
                ("Ctrl + A", "Select all or none"),
                ("F", "PNG or JPG"),
                ("D", "Size of the images"),
                ("V", "Look closer"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
                ("Backspace", "Cancel saving"),
            ],
        }
    }

    fn key(&mut self, ctx: &egui::Context, key: Key, m: Modifiers) {
        let way = arrow(key);
        if let Some(i) = self.alone {
            match way {
                Some([x, y]) if x + y > 0 => self.alone = Some((i + 1).min(self.items.len() - 1)),
                Some(_) => self.alone = Some(i.saturating_sub(1)),
                None if matches!(key, Key::V | Key::Space) => self.alone = None,
                None => {}
            }
            return;
        }
        if let Some(j) = &self.job {
            // Nothing may change meanwhile.
            if key == Key::Backspace {
                j.cancel();
            }
            return;
        }
        if let Some([x, y]) = way {
            return self.go(x as isize + y as isize * self.columns as isize, m);
        }
        let cards = self.cards();
        let here = cards.get(self.cursor).map(|c| c.items.clone()).unwrap_or_default();
        match key {
            Key::A if m.command => self.select_all(),
            Key::O if m.command && self.arranges() => self.ask_files = true,
            Key::Z if m.command && self.arranges() => self.undo(),
            Key::S if m.command => {
                if self.can_save(ctx) {
                    let out = self.suggested_output();
                    self.save(ctx, out, false);
                }
            }
            Key::Space => {
                (self.keyed, self.follow) = (true, true);
                self.click(self.cursor, m.shift);
            }
            Key::V => self.alone = here.first().copied(),
            Key::L | Key::R if self.tool == PdfTool::Pages => {
                self.on_chosen(&here, |e| e.turn(if key == Key::R { 1 } else { 3 }));
            }
            Key::Delete | Key::Backspace if self.arranges() => self.on_chosen(&here, |e| e.delete(ctx)),
            Key::F if self.tool == PdfTool::Split => {
                self.split = cycle(&[SplitInto::One, SplitInto::Each], self.split, false);
            }
            Key::F if self.tool == PdfTool::Images => self.png = !self.png,
            Key::D if self.tool == PdfTool::Images => self.dots = cycle(&[100, 200, 300], self.dots, m.shift),
            Key::T => {
                self.dragged = None;
                self.menu_pos = None;
                self.menu = Some(RadialMenu::in_window(Ring::Pdf, ctx.input(|i| i.time), true));
            }
            Key::Enter => self.ask_where = self.can_save(ctx),
            _ => {}
        }
    }

    /// The selected pages, or if there are none the one marked with the arrows.
    fn on_chosen(&mut self, here: &[usize], act: impl FnOnce(&mut Self)) {
        if self.selected() > 0 {
            return act(self);
        }
        if !self.keyed {
            return;
        }
        let before = self.undo.len();
        here.iter().for_each(|&i| self.items[i].on = true);
        act(self);
        self.items.iter_mut().for_each(|i| i.on = false);
        // Undoing does not bring back a selection that was never made.
        if let Some(items) = self.undo.get_mut(before) {
            items.iter_mut().for_each(|i| i.on = false);
        }
    }

    /// Arrow keys. With Shift they select, with Ctrl they move what is marked.
    fn go(&mut self, by: isize, m: Modifiers) {
        let cards = self.cards();
        let last = cards.len().saturating_sub(1);
        self.follow = true;
        if !std::mem::replace(&mut self.keyed, true) && !m.shift && !m.command {
            // The first time it only shows where it is.
            return;
        }
        let Some(to) = self.cursor.checked_add_signed(by).map(|to| to.min(last)) else { return };
        if m.command {
            if !self.arranges() || to == self.cursor {
                return;
            }
            let moved = self.items[cards[self.cursor].items[0]].page;
            // In front of the card there, or behind it when going forwards
            self.move_to(self.cursor, if by > 0 { to + 1 } else { to });
            let same = |c: &Card| self.items[c.items[0]].page == moved;
            self.cursor = self.cards().iter().position(same).unwrap_or(to);
            return;
        }
        if m.shift && self.tool != PdfTool::Merge {
            if self.selected() == 0 {
                self.anchor = self.cursor;
            }
            self.cursor = to;
            let anchor = self.anchor;
            self.click(to, true);
            self.anchor = anchor;
            return;
        }
        self.cursor = to;
    }

    fn grid(&mut self, ui: &mut Ui, area: Rect, wishes: &mut Vec<Wish>) {
        let cards = self.cards();
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        ScrollArea::vertical().auto_shrink(false).drag_to_scroll(false).show(&mut ui, |ui| {
            let width = area.width() - 12.0;
            let columns = ((width / CELL.x) as usize).max(1);
            let rows = cards.len().div_ceil(columns);
            let (space, _) = ui.allocate_exact_size(vec2(width, rows as f32 * CELL.y + 24.0), Sense::hover());
            let used = columns.min(cards.len()) as f32 * CELL.x;
            let corner = pos2(space.min.x + ((width - used) / 2.0).max(0.0) + 6.0, space.min.y + 12.0);
            let cell = |i: usize| {
                Rect::from_min_size(corner + vec2((i % columns) as f32, (i / columns) as f32) * CELL, CELL)
            };
            let from = ((area.min.y - corner.y) / CELL.y).floor().max(0.0) as usize * columns;
            let to = (((area.max.y - corner.y) / CELL.y).ceil().max(0.0) as usize * columns).min(cards.len());
            let mut visible = HashSet::new();
            self.columns = columns;
            self.cursor = self.cursor.min(cards.len().saturating_sub(1));
            if std::mem::take(&mut self.follow) {
                ui.scroll_to_rect(cell(self.cursor).expand(8.0), None);
            }
            for i in from..to {
                let page = self.items[cards[i].items[0]].page;
                visible.insert((page.source, page.page));
                if !self.small.contains_key(&(page.source, page.page)) {
                    wishes.push((page.source, page.page, SMALL));
                }
                self.card(ui, cell(i), i, &cards[i]);
            }
            if self.small.len() > KEEP {
                self.small.retain(|k, _| visible.contains(k));
            }
            self.drag(ui, area, &cards, |p| {
                // The gap between two cards that is closest.
                let row = ((p.y - corner.y) / CELL.y).floor().clamp(0.0, rows as f32 - 1.0) as usize;
                let column = ((p.x - corner.x) / CELL.x).round().clamp(0.0, columns as f32) as usize;
                let at = (row * columns + column).min(cards.len());
                let y = corner.y + row as f32 * CELL.y;
                let x = corner.x + (at - row * columns) as f32 * CELL.x;
                (at, Rect::from_min_size(pos2(x - 1.5, y + 8.0), vec2(3.0, PAPER.y + 8.0)))
            });
        });
    }

    fn card(&mut self, ui: &mut Ui, cell: Rect, i: usize, card: &Card) {
        let first = self.items[card.items[0]].page;
        let resp = ui.interact(cell.shrink(3.0), Id::new(("card", i)), window::CLICK_AND_DRAG);
        if self.menu.is_none() {
            if resp.double_clicked() {
                // The two clicks selected it and took that back.
                self.alone = Some(card.items[0]);
            }
            if resp.clicked() {
                self.click(i, ui.input(|i| i.modifiers.shift));
                (self.cursor, self.keyed) = (i, false);
            }
            if resp.drag_started_by(egui::PointerButton::Primary) && self.arranges() && self.job.is_none() {
                self.dragged = Some(i);
            }
        }
        let p = ui.painter();
        let faded = self.dragged.is_some_and(|d| d == i || card.on && self.cards().get(d).is_some_and(|d| d.on));
        let paper = Rect::from_center_size(pos2(cell.center().x, cell.min.y + 12.0 + PAPER.y / 2.0), PAPER);
        if card.on || resp.hovered() {
            let gray = if card.on { 226 } else { 244 };
            p.rect_filled(cell.shrink(3.0), 10.0, Color32::from_gray(gray));
        }
        if self.keyed && i == self.cursor {
            p.rect_stroke(cell.shrink(3.0), 10.0, Stroke::new(1.8_f32, INK));
        }
        let r = self.paint_page(p, paper, first, if faded { 0.35 } else { 1.0 }, card.items.len() > 1);
        if card.on {
            p.rect_stroke(r, 2.0, Stroke::new(2.0_f32, INK));
            let c = r.right_top() + vec2(-2.0, 2.0);
            p.circle(c, 10.0, INK, Stroke::new(2.0_f32, SURFACE));
            let check = vec![c + vec2(-4.0, 0.0), c + vec2(-1.0, 3.5), c + vec2(4.5, -3.0)];
            p.add(Shape::line(check, Stroke::new(1.8_f32, SURFACE)));
        }
        let label = if self.tool == PdfTool::Merge {
            let name = self.files[first.source].path.file_name().unwrap_or_default().to_string_lossy();
            format!("{name}  ·  {}", card.items.len())
        } else {
            (i + 1).to_string()
        };
        let mut job = egui::text::LayoutJob::simple(label, FontId::proportional(13.0), INK, CELL.x - 20.0);
        job.wrap = egui::text::TextWrapping::truncate_at_width(CELL.x - 20.0);
        let galley = ui.fonts(|f| f.layout_job(job));
        ui.painter().galley(pos2(cell.center().x - galley.size().x / 2.0, cell.max.y - 24.0), galley, INK);
    }

    /// Returns where the paper is.
    fn paint_page(&self, p: &Painter, room: Rect, page: Page, opacity: f32, pile: bool) -> Rect {
        let [w, h] = self.files[page.source].sizes[page.page];
        let size = if page.turns % 2 == 1 { vec2(h, w) } else { vec2(w, h) };
        let size = size.max(Vec2::splat(0.1));
        let r = Rect::from_center_size(room.center(), size * (room.width() / size.x).min(room.height() / size.y));
        if pile {
            for k in [6.0, 3.0] {
                p.rect(r.translate(vec2(k, k)), 1.0, SURFACE, Stroke::new(1.0_f32, Color32::from_gray(200)));
            }
        }
        p.add(shadow(9.0, 0.3 * opacity).as_shape(r, 1.0));
        p.rect_filled(r, 1.0, SURFACE);
        let key = (page.source, page.page);
        let large = self.large.as_ref().filter(|l| self.alone.is_some() && l.0 == key).map(|l| &l.1);
        match large.or(self.small.get(&key)) {
            Some(Some(texture)) => paint_turned(p, texture, r, page.turns, opacity),
            Some(None) => {
                p.text(r.center(), Align2::CENTER_CENTER, "?", FontId::proportional(28.0), MUTED);
            }
            None => {}
        }
        r
    }

    fn drag(&mut self, ui: &mut Ui, area: Rect, cards: &[Card], gap: impl Fn(Pos2) -> (usize, Rect)) {
        let Some(dragged) = self.dragged else { return };
        let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) else { return };
        let (to, line) = gap(pointer);
        if !ui.input(|i| i.pointer.primary_down()) {
            self.dragged = None;
            self.move_to(dragged, to);
            return;
        }
        // Near the upper and lower edge the list moves.
        let speed = (area.min.y + 40.0 - pointer.y).max(0.0) - (pointer.y - area.max.y + 40.0).max(0.0);
        if speed != 0.0 {
            ui.scroll_with_delta(vec2(0.0, speed.clamp(-60.0, 60.0) * 0.4));
            ui.ctx().request_repaint();
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let p = ui.painter();
        p.rect_filled(line, 1.5, INK);
        let Some(card) = cards.get(dragged) else { return };
        let count = if card.on { cards.iter().filter(|c| c.on).count() } else { 1 };
        let room = Rect::from_center_size(pointer + vec2(34.0, 40.0), PAPER * 0.45);
        let r = self.paint_page(p, room, self.items[card.items[0]].page, 1.0, count > 1);
        if count > 1 {
            p.circle_filled(r.right_top(), 11.0, INK);
            p.text(r.right_top(), Align2::CENTER_CENTER, count, FontId::proportional(12.0), SURFACE);
        }
    }

    fn one_page(&mut self, ui: &mut Ui, canvas: Rect, wishes: &mut Vec<Wish>) {
        let Some(item) = self.alone.and_then(|i| self.items.get(i)).copied() else {
            self.alone = None;
            return;
        };
        let key = (item.page.source, item.page.page);
        if self.large.as_ref().map_or(true, |l| l.0 != key) {
            wishes.push((key.0, key.1, LARGE));
        }
        self.paint_page(ui.painter(), canvas.shrink(MARGIN), item.page, 1.0, false);
        let clicked = ui.interact(canvas, Id::new("alone"), window::CLICK).clicked();
        if clicked && self.menu.is_none() {
            self.alone = None;
        }
    }

    fn controls(&mut self, ctx: &egui::Context) {
        let mut save = false;
        Area::new(Id::new("save"))
            .sense(window::CLICK)
            .order(Order::Middle)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -14.0))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    theme::panel().inner_margin(8.0).show(ui, |ui| {
                        // As high as the buttons, so that text is in the middle.
                        let (size, layout) = (vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center));
                        ui.allocate_ui_with_layout(size, layout, |ui| self.row(ui));
                    });
                    ui.add_space(8.0);
                    save = pill(ui, &self.button_text());
                });
            });
        if !save {
            return;
        }
        match &self.job {
            Some(j) => j.cancel(),
            None => {
                if self.can_save(ctx) {
                    let out = self.suggested_output();
                    self.save(ctx, out, false);
                }
            }
        }
    }

    fn button_text(&self) -> String {
        let pages = self.output_pages();
        if let Some(j) = &self.job {
            return match self.many_files(&pages) {
                true => format!("Saving {}%  ·  Cancel", j.percent()),
                false => "Saving…".into(),
            };
        }
        let n = |count: usize, what: &str| format!("{count} {what}{}", if count == 1 { "" } else { "s" });
        match self.tool {
            PdfTool::Pages => format!("Save PDF  {}", n(pages.len(), "page")),
            PdfTool::Merge => format!("Merge {}  {}", n(self.cards().len(), "file"), n(pages.len(), "page")),
            PdfTool::Split if pages.is_empty() => "Click the pages to keep".into(),
            PdfTool::Split if self.split == SplitInto::One => format!("Save {} as PDF", n(pages.len(), "page")),
            PdfTool::Split => format!("Split into {}", n(pages.len(), "file")),
            PdfTool::Images => format!("Save {}  {}", n(pages.len(), "image"), if self.png { "PNG" } else { "JPG" }),
        }
    }

    fn row(&mut self, ui: &mut Ui) {
        let selected = self.selected();
        let idle = self.job.is_none();
        match self.tool {
            PdfTool::Pages | PdfTool::Merge => {
                if button(ui, false, idle, "Add files (or drop them here)", plus_icon) {
                    self.ask_files = true;
                }
                separator(ui);
                if self.tool == PdfTool::Pages {
                    for (turns, name) in [(3, "Turn left"), (1, "Turn right")] {
                        if button(ui, false, idle && selected > 0, name, |p, c, ink| turn_icon(p, c, turns == 1, ink)) {
                            self.turn(turns);
                        }
                    }
                }
                if button(ui, false, idle && selected > 0, "Remove (Del)", trash_icon) {
                    self.delete(&ui.ctx().clone());
                }
                if button(ui, false, idle && !self.undo.is_empty(), "Undo (Ctrl+Z)", undo_icon) {
                    self.undo();
                }
            }
            PdfTool::Split => {
                ui.selectable_value(&mut self.split, SplitInto::One, "One PDF");
                ui.selectable_value(&mut self.split, SplitInto::Each, "One per page");
            }
            PdfTool::Images => {
                ui.selectable_value(&mut self.png, true, "PNG");
                ui.selectable_value(&mut self.png, false, "JPG");
                separator(ui);
                for (dots, name) in [(100, "Small"), (200, "Medium"), (300, "Large")] {
                    ui.selectable_value(&mut self.dots, dots, name).on_hover_text(format!("{dots} dots per inch"));
                }
            }
        }
        separator(ui);
        if self.tool == PdfTool::Merge {
            return drop(ui.label(format!("{} pages", self.items.len())));
        }
        let text = if selected == 0 { "Select all".into() } else { format!("{selected} selected") };
        if ui.selectable_label(false, text).on_hover_text("All or none (Ctrl+A)").clicked() {
            match selected {
                0 => self.select_all(),
                _ => self.items.iter_mut().for_each(|i| i.on = false),
            }
        }
    }
}

const LOCKED: &str = "This PDF is protected against changes. Only To images works with it.";

impl eframe::App for PdfEditor {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        window::clear_color()
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.frame(ctx);
        if std::mem::take(&mut self.ask_where) {
            let suggestion = self.suggested_output();
            let chosen = if self.many_files(&self.output_pages()) {
                window::choose_folder(frame, &suggestion)
            } else {
                let types: &[_] = match self.tool {
                    PdfTool::Images if self.png => &[("PNG", "png"), ("JPG", "jpg")],
                    PdfTool::Images => &[("JPG", "jpg"), ("PNG", "png")],
                    _ => &[("PDF", "pdf")],
                };
                choose_output(frame, &suggestion, types)
            };
            if let Some(path) = chosen {
                self.save_as(ctx, path);
            }
            ctx.request_repaint();
        }
        if std::mem::take(&mut self.ask_files) {
            self.add(crate::pick_pdfs(true));
            ctx.request_repaint();
        }
    }
}

/// `path`, with a number at the end if it is taken.
fn unused(path: PathBuf) -> PathBuf {
    let mut free = path.clone();
    let (stem, end) = (path.file_stem().unwrap_or_default(), path.extension());
    // A folder called "a.b_pages" has no real ending.
    let (stem, end) = match end {
        Some(e) if ["pdf", "png", "jpg"].iter().any(|k| e == *k) => (stem, format!(".{}", e.to_string_lossy())),
        _ => (path.file_name().unwrap_or_default(), String::new()),
    };
    let mut n = 2;
    while free.exists() {
        free = path.with_file_name(format!("{}_{n}{end}", stem.to_string_lossy()));
        n += 1;
    }
    free
}

/// A file in `folder` that does not exist and is not in `used`.
fn free_name(folder: &Path, name: &str, ending: &str, used: &mut HashSet<PathBuf>) -> PathBuf {
    let mut n = 1;
    loop {
        let more = if n == 1 { String::new() } else { format!("_{n}") };
        let path = folder.join(format!("{name}{more}.{ending}"));
        if !path.exists() && used.insert(path.clone()) {
            return path;
        }
        n += 1;
    }
}

fn paint_turned(p: &Painter, texture: &TextureHandle, r: Rect, turns: u8, opacity: f32) {
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let uv = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];
    let mut mesh = Mesh::with_texture(texture.id());
    for (i, corner) in corners.into_iter().enumerate() {
        // Turned clockwise, the lower left corner of the page comes to the upper left.
        let uv = uv[(i + 4 - turns as usize % 4) % 4];
        mesh.vertices.push(egui::epaint::Vertex { pos: corner, uv, color: Color32::WHITE.gamma_multiply(opacity) });
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    p.add(Shape::mesh(mesh));
}

fn plus_icon(p: &Painter, c: Pos2, ink: Color32) {
    let st = Stroke::new(2.0_f32, ink);
    p.line_segment([c - vec2(7.0, 0.0), c + vec2(7.0, 0.0)], st);
    p.line_segment([c - vec2(0.0, 7.0), c + vec2(0.0, 7.0)], st);
}

fn turn_icon(p: &Painter, c: Pos2, right: bool, ink: Color32) {
    let st = Stroke::new(1.8_f32, ink);
    let side = if right { 1.0 } else { -1.0 };
    let at = |a: f32| c + vec2(a.cos() * side, a.sin()) * 6.5;
    // Three quarters of a circle, open at the upper outer side.
    p.add(Shape::line((0..=16).map(|i| at(0.1 + 4.9 * i as f32 / 16.0)).collect(), st));
    let tip = at(5.0);
    p.add(Shape::line(vec![tip + vec2(-3.5 * side, -4.0), tip + vec2(0.8 * side, 0.3), tip + vec2(-4.0 * side, 3.5)], st));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput, ViewportId};
    use std::time::{Duration, Instant};
    use tool_pdf::sample;

    const WINDOW: Vec2 = vec2(920.0, 680.0);

    /// The window without a screen.
    struct Driver {
        ctx: egui::Context,
        editor: Option<PdfEditor>,
        dir: PathBuf,
        time: f64,
        modifiers: Modifiers,
        closed: bool,
    }

    impl Driver {
        /// With a.pdf (pages 10 to 15), and in Merge b.pdf (20 to 21) and c.pdf (30).
        fn new(name: &str, tool: PdfTool) -> Self {
            let dir = std::env::temp_dir().join(format!("fares-pdfs-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut files = vec![];
            for (name, first, count) in [("a.pdf", 10, 6), ("b.pdf", 20, 2), ("c.pdf", 30, 1)] {
                sample::make(&dir.join(name), first, count);
                files.push(dir.join(name));
            }
            files.truncate(if tool == PdfTool::Merge { 3 } else { 1 });
            let ctx = egui::Context::default();
            let editor = Some(PdfEditor::new(&ctx, files, tool));
            let mut d = Self { ctx, editor, dir, time: 0.0, modifiers: Modifiers::NONE, closed: false };
            d.until("the pages", |e| e.opening == 0 && e.small.len() == e.cards().len());
            d
        }

        fn ed(&mut self) -> &mut PdfEditor {
            self.editor.as_mut().unwrap()
        }

        fn send(&mut self, events: Vec<Event>) -> egui::FullOutput {
            self.time += 0.05;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.time),
                modifiers: self.modifiers,
                events,
                ..Default::default()
            };
            let editor = self.editor.as_mut().unwrap();
            let out = self.ctx.run(input, |ctx| editor.frame(ctx));
            self.closed |= out.viewport_output[&ViewportId::ROOT].commands.contains(&ViewportCommand::Close);
            out
        }

        fn until(&mut self, what: &str, done: impl Fn(&PdfEditor) -> bool) {
            let begun = Instant::now();
            while !done(self.ed()) {
                assert!(begun.elapsed() < Duration::from_secs(20), "waited too long for {what}");
                std::thread::sleep(Duration::from_millis(5));
                self.send(vec![]);
            }
            self.send(vec![]);
        }

        fn press(&mut self, pos: Pos2, pressed: bool) {
            let (button, modifiers) = (PointerButton::Primary, self.modifiers);
            self.send(vec![Event::PointerButton { pos, button, pressed, modifiers }]);
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.send(vec![Event::PointerMoved(from)]);
            self.press(from, true);
            for i in 1..=5 {
                self.send(vec![Event::PointerMoved(from + (to - from) * (i as f32 / 5.0))]);
            }
            self.press(to, false);
            self.send(vec![]);
        }

        fn click(&mut self, p: Pos2) {
            self.time += 1.0;
            self.drag(p, p);
        }

        fn key(&mut self, key: Key) {
            let modifiers = self.modifiers;
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            self.send(vec![event(true), event(false)]);
        }

        fn card(&self, i: usize) -> Pos2 {
            let columns = ((WINDOW.x - 12.0) / CELL.x) as usize;
            let cards = self.editor.as_ref().unwrap().cards().len();
            let left = (WINDOW.x - 12.0 - columns.min(cards) as f32 * CELL.x) / 2.0 + 6.0;
            let at = vec2((i % columns) as f32 + 0.5, (i / columns) as f32 + 0.5) * CELL;
            pos2(left, BAR + 12.0) + at
        }

        fn save(&mut self) {
            let r = self.ctx.memory(|m| m.area_rect("save")).unwrap();
            self.click(r.center_bottom() - vec2(0.0, 15.0));
            assert!(self.ed().job.is_some());
            self.until("the file", |e| e.job.is_none());
        }

        /// Numbers of the pages in a new file.
        fn pages(&self, name: &str) -> Vec<(usize, u8)> {
            let v = Viewer::open(&self.dir.join(name)).unwrap();
            let read = |i| {
                let p = v.draw(i, 0, 400).unwrap();
                sample::read(p.width, p.height, &p.rgba)
            };
            (0..v.sizes().len()).map(read).collect()
        }

        fn numbers(&self, name: &str) -> Vec<usize> {
            self.pages(name).into_iter().map(|p| p.0).collect()
        }

        fn files(&self, folder: &str) -> Vec<String> {
            let name = |f: std::io::Result<std::fs::DirEntry>| f.unwrap().file_name().into_string().unwrap();
            let mut all: Vec<_> = std::fs::read_dir(self.dir.join(folder)).unwrap().map(name).collect();
            all.sort();
            all
        }
    }

    impl Drop for Driver {
        fn drop(&mut self) {
            self.editor = None;
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn arranges_pages_with_the_mouse_only() {
        let mut d = Driver::new("pages", PdfTool::Pages);
        // The first page behind the third.
        d.drag(d.card(0), d.card(2) + vec2(50.0, 0.0));
        d.save();
        assert_eq!(d.numbers("a_edited.pdf"), [11, 12, 10, 13, 14, 15]);
        // Two selected pages move together to the front.
        d.click(d.card(3));
        d.click(d.card(5));
        d.drag(d.card(5), d.card(0) - vec2(50.0, 0.0));
        let bar = d.ctx.memory(|m| m.area_rect("save")).unwrap();
        assert!(bar.width() <= 400.0, "wider than the smallest window: {}", bar.width());
        // The buttons: add, a line, left, right, remove, undo.
        let button = |i: f32| bar.left_top() + vec2(8.0 + 15.0 + 13.0 + i * 38.0, 22.0);
        d.click(button(2.0));
        assert!(d.ed().items[..2].iter().all(|i| i.on && i.page.turns == 1), "turn right");
        d.save();
        let turned = d.pages("a_edited_2.pdf");
        assert_eq!(turned, [(13, 2), (15, 2), (11, 0), (12, 0), (10, 0), (14, 1)]);
        d.key(Key::Delete);
        assert_eq!(d.ed().items.len(), 4);
        d.modifiers = Modifiers::COMMAND | Modifiers::CTRL;
        d.key(Key::Z);
        d.key(Key::Z);
        d.key(Key::Z);
        d.key(Key::Z);
        d.modifiers = Modifiers::NONE;
        assert_eq!(d.ed().items.iter().map(|i| i.page.page).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
        // All pages cannot be removed.
        d.ed().items.iter_mut().for_each(|i| i.on = true);
        d.key(Key::Delete);
        assert_eq!(d.ed().items.len(), 6);
        assert_eq!(d.numbers("a.pdf"), [10, 11, 12, 13, 14, 15]);
        assert!(!d.closed);
    }

    #[test]
    fn arranges_pages_with_the_keyboard_only() {
        let mut d = Driver::new("pagekeys", PdfTool::Pages);
        let pages = |d: &mut Driver| d.ed().items.iter().map(|i| i.page.page).collect::<Vec<_>>();
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let key = |d: &mut Driver, key, modifiers| {
            d.modifiers = modifiers;
            d.key(key);
            d.modifiers = Modifiers::NONE;
        };
        // The first time it only shows where it is. Five columns, two rows.
        d.key(Key::ArrowDown);
        assert_eq!(d.ed().cursor, 0);
        key(&mut d, Key::ArrowRight, ctrl);
        assert_eq!((pages(&mut d), d.ed().cursor), (vec![1, 0, 2, 3, 4, 5], 1));
        key(&mut d, Key::ArrowDown, ctrl);
        assert_eq!((pages(&mut d), d.ed().cursor), (vec![1, 2, 3, 4, 5, 0], 5));
        key(&mut d, Key::ArrowLeft, ctrl);
        assert_eq!((pages(&mut d), d.ed().cursor), (vec![1, 2, 3, 4, 0, 5], 4));
        // Without a selection the marked one is turned, and stays unselected.
        d.key(Key::R);
        assert_eq!((d.ed().items[4].page.turns, d.ed().selected()), (1, 0));
        d.key(Key::ArrowUp);
        assert_eq!(d.ed().cursor, 4, "nothing above");
        d.key(Key::ArrowLeft);
        key(&mut d, Key::ArrowLeft, Modifiers::SHIFT);
        key(&mut d, Key::ArrowLeft, Modifiers::SHIFT);
        assert_eq!(d.ed().items.iter().map(|i| i.on).collect::<Vec<_>>(), [false, true, true, true, false, false]);
        d.key(Key::Delete);
        assert_eq!(pages(&mut d), [1, 0, 5]);
        d.key(Key::V);
        assert!(d.ed().alone.is_some());
        d.key(Key::V);
        key(&mut d, Key::S, ctrl);
        d.until("the file", |e| e.job.is_none());
        assert_eq!(d.pages("a_edited.pdf"), [(11, 0), (10, 1), (15, 1)], "15 is stored lying");
        d.key(Key::T);
        d.key(Key::Num4);
        d.key(Key::F);
        assert!(d.ed().tool == PdfTool::Images && !d.ed().png);
        d.key(Key::Escape);
        assert!(d.closed);
    }

    #[test]
    fn looks_closer_and_back() {
        let mut d = Driver::new("closer", PdfTool::Pages);
        let p = d.card(1);
        d.send(vec![Event::PointerMoved(p)]);
        for pressed in [true, false, true, false] {
            d.press(p, pressed);
        }
        assert_eq!((d.ed().alone, d.ed().selected()), (Some(1), 0));
        d.until("the page", |e| e.large.is_some());
        d.key(Key::ArrowRight);
        assert_eq!(d.ed().alone, Some(2));
        d.key(Key::Escape);
        assert!(d.ed().alone.is_none() && !d.closed);
        d.key(Key::Escape);
        assert!(d.closed);
    }

    #[test]
    fn merges_files_in_the_chosen_order() {
        let mut d = Driver::new("merge", PdfTool::Merge);
        d.drag(d.card(2), d.card(0) - vec2(50.0, 0.0));
        d.save();
        assert_eq!(d.numbers("c_merged.pdf"), [30, 10, 11, 12, 13, 14, 15, 20, 21]);
        // Without the second file, under another name.
        d.click(d.card(1));
        d.key(Key::Delete);
        d.key(Key::Enter);
        assert!(std::mem::take(&mut d.ed().ask_where));
        let (ctx, dir) = (d.ctx.clone(), d.dir.clone());
        d.ed().save_as(&ctx, dir.join("B.PDF"));
        assert!(d.ed().job.is_none(), "an open file is never replaced");
        d.ed().save_as(&ctx, dir.join("mine"));
        d.until("the file", |e| e.job.is_none());
        assert_eq!(d.numbers("mine.pdf"), [30, 20, 21]);
        assert!(d.closed);
    }

    #[test]
    fn splits_the_selected_pages() {
        let mut d = Driver::new("split", PdfTool::Split);
        let ctx = d.ctx.clone();
        assert!(!d.ed().can_save(&ctx), "nothing is selected");
        d.click(d.card(1));
        d.modifiers = Modifiers::SHIFT;
        d.click(d.card(3));
        d.modifiers = Modifiers::NONE;
        d.save();
        assert_eq!(d.numbers("a_part.pdf"), [11, 12, 13]);
        d.ed().split = SplitInto::Each;
        d.save();
        assert_eq!(d.files("a_pages"), ["a_page_2.pdf", "a_page_3.pdf", "a_page_4.pdf"]);
        assert_eq!(d.numbers("a_pages/a_page_3.pdf"), [12]);
        // Again, into the same folder: nothing is replaced.
        let dir = d.dir.clone();
        d.ed().save_as(&ctx, dir.join("a_pages"));
        d.until("the files", |e| e.job.is_none());
        assert_eq!(d.files("a_pages").len(), 6);
    }

    #[test]
    fn saves_pages_as_images() {
        let mut d = Driver::new("images", PdfTool::Images);
        d.ed().dots = 100;
        d.save();
        assert_eq!(d.files("a_images").len(), 6);
        let p = tool_image::ImageConverter::load_preview(&d.dir.join("a_images/a_page_2.png"), 4096).unwrap();
        assert_eq!([p.width, p.height], [833, 1111]);
        assert_eq!(sample::read(833, 1111, &p.rgba), (11, 0));
        d.click(d.card(4));
        let ctx = d.ctx.clone();
        let out = d.dir.join("one.jpg");
        d.ed().save_as(&ctx, out);
        d.until("the image", |e| e.job.is_none());
        let p = tool_image::ImageConverter::load_preview(&d.dir.join("one.jpg"), 4096).unwrap();
        assert_eq!(sample::read(p.width as usize, p.height as usize, &p.rgba), (14, 1));
        let bar = d.ctx.memory(|m| m.area_rect("save")).unwrap();
        assert!(bar.width() <= 400.0, "wider than the smallest window: {}", bar.width());
    }

    #[test]
    fn explains_files_it_cannot_read() {
        let mut d = Driver::new("bad", PdfTool::Pages);
        let bad = d.dir.join("bad.pdf");
        std::fs::write(&bad, "text").unwrap();
        d.ed().add(vec![bad.clone()]);
        d.until("the message", |e| e.opening == 0);
        assert_eq!((d.ed().items.len(), d.ed().error.is_none()), (6, true));
        let ctx = d.ctx.clone();
        d.editor = Some(PdfEditor::new(&ctx, vec![bad], PdfTool::Pages));
        d.until("the message", |e| e.error.is_some());
        d.key(Key::Enter);
        assert!(!d.ed().ask_where);
    }
}
