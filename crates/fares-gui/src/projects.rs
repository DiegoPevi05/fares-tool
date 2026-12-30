//! All projects: search, choose one, and open it with a click.

use std::path::Path;
use std::sync::mpsc;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Id, Key, Rect, ScrollArea, Stroke, Ui, Vec2,
    ViewportCommand,
};
use tool_code::projects::{self, App, Known, List, Project};
use tool_code::Place;

use crate::theme::{self, INK, LINE, MUTED, SURFACE};
use crate::window::{self, Toast, BAR, MARGIN};

const CLOSED: f32 = 46.0;
const OPEN: f32 = 92.0;
const FOOT: f32 = 46.0;
const SEARCH: f32 = 48.0;
const BUTTON: Vec2 = vec2(78.0, 30.0);

/// Open a project and remember it as the last one used.
pub fn open(list: &List, project: &Project, app: App) -> Result<(), String> {
    #[cfg(windows)]
    crate::platform::allow_foreground_any();
    project.open(app)?;
    list.used(project);
    Ok(())
}

pub fn run() -> eframe::Result<()> {
    let mut options = window::options();
    options.viewport = options.viewport.with_title("Projects").with_inner_size([600.0, 640.0]);
    eframe::run_native(
        "Fares Projects",
        options,
        Box::new(|cc| {
            window::soften(cc);
            let list = List::of_user().ok_or("the folder for data is unknown")?;
            let mut p = Projects::new(&cc.egui_ctx, list);
            p.refresh(&cc.egui_ctx);
            Ok(Box::new(p))
        }),
    )
}

enum Message {
    /// Everything was looked at.
    List(Vec<Known>),
    Opened(Result<(), String>),
}

struct Projects {
    list: List,
    all: Vec<Known>,
    search: String,
    /// The one showing its buttons
    current: Option<Project>,
    app: usize,
    follow: bool,
    looking: bool,
    opening: bool,
    messages: (mpsc::Sender<Message>, mpsc::Receiver<Message>),
    toast: Toast,
}

impl Projects {
    fn new(ctx: &egui::Context, list: List) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(theme::visuals());
        Self {
            all: list.load(),
            list,
            search: String::new(),
            current: None,
            app: 0,
            follow: false,
            looking: false,
            opening: false,
            messages: mpsc::channel(),
            toast: Toast::default(),
        }
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        self.looking = true;
        let (list, tx, ctx) = (self.list.clone(), self.messages.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::List(projects::refresh(&list, false)));
            ctx.request_repaint();
        });
    }

    fn open(&mut self, ctx: &egui::Context, app: App) {
        let Some(project) = self.current.clone().filter(|_| !self.opening) else { return };
        self.opening = true;
        let (list, tx, ctx) = (self.list.clone(), self.messages.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::Opened(open(&list, &project, app)));
            ctx.request_repaint();
        });
    }

    /// Every word typed has to be somewhere in the path or place.
    fn shown(&self) -> Vec<Known> {
        let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let fits = |k: &&Known| {
            let text = format!("{} {}", k.project.path, side(&k.project.place)).to_lowercase();
            words.iter().all(|w| text.contains(w))
        };
        self.all.iter().filter(fits).cloned().collect()
    }

    /// True if a folder has to be chosen.
    fn frame(&mut self, ctx: &egui::Context) -> bool {
        if window::escape(ctx, true) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return false;
        }
        while let Ok(message) = self.messages.1.try_recv() {
            match message {
                Message::List(all) => (self.all, self.looking) = (all, false),
                Message::Opened(Ok(())) => ctx.send_viewport_cmd(ViewportCommand::Close),
                Message::Opened(Err(e)) => {
                    self.opening = false;
                    self.toast.say(ctx, false, e);
                }
            }
        }
        let shown = self.shown();
        if !shown.iter().any(|k| Some(&k.project) == self.current.as_ref()) {
            self.current = shown.first().map(|k| k.project.clone());
        }
        let mut add = self.keys(ctx, &shown);
        egui::CentralPanel::default().frame(window::surface(ctx)).show(ctx, |ui| {
            let whole = ui.max_rect();
            let top = Rect::from_min_size(whole.min + vec2(0.0, BAR), vec2(whole.width(), SEARCH));
            window::search(ui, top, &mut self.search, "Search a project");
            let area = Rect::from_min_max(top.left_bottom(), whole.max - vec2(0.0, FOOT));
            if shown.is_empty() {
                let text = if self.looking { "Looking for projects…" } else { "No project found" };
                ui.painter().text(area.center(), Align2::CENTER_CENTER, text, FontId::proportional(16.0), MUTED);
            } else {
                self.cards(ui, area, &shown);
            }
            add |= self.foot(ui, Rect::from_min_max(area.left_bottom(), whole.max));
            window::chrome(ui, whole);
        });
        self.toast.show(ctx, false);
        window::help(ctx, &[
            ("Type", "Search"),
            ("Up, Down", "Choose a project"),
            ("Tab, Shift + Tab", "Choose how to open it"),
            ("Enter", "Open"),
            ("Ctrl + 1 to 6", "Open at once"),
            ("Ctrl + O", "Add a folder"),
            ("Ctrl + Del", "Remove an added one"),
        ]);
        add
    }

    /// True if a folder has to be chosen.
    fn keys(&mut self, ctx: &egui::Context, shown: &[Known]) -> bool {
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        let m = ctx.input(|i| i.modifiers);
        let at = shown.iter().position(|k| Some(&k.project) == self.current.as_ref()).unwrap_or(0);
        let to = if pressed(Key::ArrowDown) {
            at + 1
        } else if pressed(Key::ArrowUp) {
            at.saturating_sub(1)
        } else {
            at
        };
        if let Some(k) = shown.get(to).filter(|_| to != at) {
            self.current = Some(k.project.clone());
            self.follow = true;
        }
        if pressed(Key::Tab) {
            let more = if m.shift { App::ALL.len() - 1 } else { 1 };
            self.app = (self.app + more) % App::ALL.len();
        }
        if pressed(Key::Enter) {
            self.open(ctx, App::ALL[self.app]);
        }
        if !m.command {
            return false;
        }
        let numbers = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6];
        if let Some(i) = numbers.into_iter().position(pressed) {
            self.app = i;
            self.open(ctx, App::ALL[i]);
        }
        if let (true, Some(k)) = (pressed(Key::Delete), shown.get(to).filter(|k| k.added)) {
            self.all = self.list.remove(&k.project);
        }
        pressed(Key::O)
    }

    fn cards(&mut self, ui: &mut Ui, area: Rect, shown: &[Known]) {
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        ScrollArea::vertical().auto_shrink(false).show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add_space(2.0);
            let current = self.current.clone();
            for k in shown {
                let open = Some(&k.project) == current.as_ref();
                let size = vec2(area.width(), if open { OPEN } else { CLOSED });
                let (r, resp) = ui.allocate_exact_size(size, window::CLICK);
                let r = r.shrink2(vec2(MARGIN, 0.0));
                if open && std::mem::take(&mut self.follow) {
                    ui.scroll_to_rect(r.expand(10.0), None);
                }
                if ui.is_rect_visible(r) {
                    self.card(ui, r, k, open, &resp);
                }
                if resp.clicked() {
                    self.current = Some(k.project.clone());
                }
            }
            ui.add_space(8.0);
        });
    }

    fn card(&mut self, ui: &mut Ui, r: Rect, k: &Known, open: bool, resp: &egui::Response) {
        let p = ui.painter().clone();
        let edge = if open { Stroke::new(1.5_f32, INK) } else { Stroke::new(1.0_f32, LINE) };
        p.rect(r, 10.0, if open || resp.hovered() { Color32::from_gray(248) } else { SURFACE }, edge);
        if resp.hovered() && !open {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let row = Rect::from_min_size(r.min, vec2(r.width(), CLOSED)).shrink2(vec2(14.0, 0.0));
        let tag = p.text(row.right_center(), Align2::RIGHT_CENTER, side(&k.project.place), FontId::proportional(12.0), MUTED);
        let mut right = tag.min.x - 12.0;
        if open && k.added {
            let place = Rect::from_center_size(pos2(right - 30.0, row.center().y), vec2(60.0, 24.0));
            right = place.min.x - 8.0;
            if text_button(ui, place, "remove", "Remove", false).clicked() {
                self.all = self.list.remove(&k.project);
            }
        }
        let name = p.text(row.left_center(), Align2::LEFT_CENTER, k.project.name(), FontId::proportional(15.0), INK);
        // The folder it is in, as far as there is room.
        let path = &k.project.path;
        let folder = path[..path.len() - k.project.name().len().min(path.len())].trim_end_matches(['/', '\\']);
        let room = right - name.max.x - 12.0;
        if room > 40.0 {
            let job = crate::clip::lines(folder, 12.0, MUTED, room, 1, false);
            let galley = ui.fonts(|f| f.layout_job(job));
            p.galley(pos2(name.max.x + 12.0, row.center().y - galley.size().y / 2.0 + 1.0), galley, MUTED);
        }
        if !open {
            return;
        }
        for (i, app) in App::ALL.into_iter().enumerate() {
            let place = button_place(r, i);
            if text_button(ui, place, app.name(), app.name(), i == self.app).clicked() {
                self.open(ui.ctx(), app);
            }
        }
    }

    fn foot(&mut self, ui: &mut Ui, r: Rect) -> bool {
        let p = ui.painter().clone();
        p.hline(r.x_range(), r.min.y, Stroke::new(1.0_f32, LINE));
        let hint = if self.opening {
            "Opening…"
        } else if self.looking {
            "Looking for projects…"
        } else {
            "Up/Down choose  ·  Tab and Enter open  ·  F1 for keys"
        };
        p.text(r.left_center() + vec2(MARGIN, 0.0), Align2::LEFT_CENTER, hint, FontId::proportional(12.5), MUTED);
        let place = Rect::from_center_size(r.right_center() - vec2(MARGIN + 48.0, 0.0), vec2(96.0, 28.0));
        text_button(ui, place, "add", "Add folder…", false).clicked()
    }

    fn add(&mut self, folder: &Path) {
        if let Some(project) = Project::from_folder(folder) {
            self.all = self.list.add(project.clone());
            self.search.clear();
            (self.current, self.follow) = (Some(project), true);
        }
    }
}

fn button_place(card: Rect, i: usize) -> Rect {
    let gap = (card.width() - 28.0 - 6.0 * BUTTON.x) / 5.0;
    Rect::from_min_size(card.min + vec2(14.0 + i as f32 * (BUTTON.x + gap), CLOSED + 2.0), BUTTON)
}

fn text_button(ui: &Ui, place: Rect, id: &str, text: &str, marked: bool) -> egui::Response {
    let resp = ui.interact(place, Id::new(("button", id)), window::CLICK).on_hover_cursor(CursorIcon::PointingHand);
    let fill = if resp.hovered() { Color32::from_gray(225) } else { Color32::from_gray(240) };
    let edge = if marked { Stroke::new(1.5_f32, INK) } else { Stroke::NONE };
    ui.painter().rect(place, 7.0, fill, edge);
    ui.painter().text(place.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), INK);
    resp
}

/// Short name of where something is.
pub fn side(place: &Place) -> String {
    match place {
        Place::Windows => "Windows".into(),
        Place::Wsl(name) if cfg!(not(windows)) => name.clone(),
        Place::Wsl(name) => format!("WSL · {name}"),
    }
}

impl eframe::App for Projects {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        window::clear_color()
    }

    fn update(&mut self, ctx: &egui::Context, window: &mut eframe::Frame) {
        if self.frame(ctx) {
            let folder = rfd::FileDialog::new().set_parent(&*window).set_title("Folder of the project").pick_folder();
            if let Some(folder) = folder {
                self.add(&folder);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, Pos2, RawInput};

    const WINDOW: Vec2 = vec2(600.0, 640.0);

    #[test]
    #[cfg(windows)]
    fn searches_and_chooses() {
        let file = std::env::temp_dir().join(format!("fares-list-{}.txt", std::process::id()));
        std::fs::write(&file, "0\t9\t0\twsl:Ubuntu\t/home/me/shop\n0\t5\t0\twindows\tC:\\dev\\shop\n0\t3\t0\twindows\tC:\\dev\\blog\n").unwrap();
        let ctx = egui::Context::default();
        let mut ui = Projects::new(&ctx, List::at(file.clone()));
        let time = std::cell::Cell::new(0.0);
        let send = |ui: &mut Projects, events: Vec<Event>| {
            time.set(time.get() + 0.05);
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, WINDOW));
            let _ = ctx.run(RawInput { screen_rect, time: Some(time.get()), events, ..Default::default() }, |c| {
                ui.frame(c);
            });
        };
        let path = |ui: &Projects| ui.current.as_ref().unwrap().path.clone();
        send(&mut ui, vec![]);
        assert_eq!(path(&ui), "/home/me/shop", "the most recent one");
        let click = |ui: &mut Projects, pos: Pos2| {
            let press = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for e in [vec![Event::PointerMoved(pos)], vec![], vec![press(true)], vec![press(false)], vec![]] {
                send(ui, e);
            }
        };
        let list = BAR + SEARCH + 2.0;
        click(&mut ui, pos2(200.0, list + OPEN + 6.0 + CLOSED + 6.0 + 20.0));
        assert_eq!(path(&ui), r"C:\dev\blog");
        send(&mut ui, vec![Event::Text("win SHOP".into())]);
        send(&mut ui, vec![]);
        assert_eq!((ui.shown().len(), path(&ui)), (1, r"C:\dev\shop".into()));
        // Keys only: the other way to open it, and another project
        ui.search.clear();
        let key = |key, modifiers| vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
        let press_key = |ui: &mut Projects, k, modifiers| {
            time.set(time.get() + 0.05);
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, WINDOW));
            let mut add = false;
            let input = RawInput { screen_rect, time: Some(time.get()), modifiers, events: key(k, modifiers), ..Default::default() };
            let _ = ctx.run(input, |c| add = ui.frame(c));
            add
        };
        press_key(&mut ui, Key::Tab, Modifiers::SHIFT);
        assert_eq!(App::ALL[ui.app], App::Web);
        press_key(&mut ui, Key::Tab, Modifiers::NONE);
        press_key(&mut ui, Key::ArrowUp, Modifiers::NONE);
        assert_eq!((path(&ui), ui.app), ("/home/me/shop".into(), 0));
        assert!(press_key(&mut ui, Key::O, Modifiers::CTRL | Modifiers::COMMAND), "asks for a folder");
        ui.search.clear();
        ui.add(Path::new(r"\\wsl.localhost\Ubuntu\srv\new"));
        send(&mut ui, vec![]);
        assert_eq!((ui.all.len(), path(&ui)), (4, "/srv/new".into()));
        // A folder that does not exist says so, and the window stays.
        ui.add(Path::new(r"C:\surely\not\here"));
        send(&mut ui, vec![]);
        let at = ui.shown().iter().position(|k| Some(&k.project) == ui.current.as_ref()).unwrap() as f32;
        let card = Rect::from_min_size(pos2(MARGIN, list + at * (CLOSED + 6.0)), vec2(WINDOW.x - 2.0 * MARGIN, OPEN));
        let press = |ui: &mut Projects, pos: Pos2| {
            let press = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            for e in [vec![Event::PointerMoved(pos)], vec![], vec![press(true)], vec![press(false)]] {
                send(ui, e);
            }
        };
        press(&mut ui, button_place(card, 3).center());
        assert!(ui.opening);
        std::thread::sleep(std::time::Duration::from_millis(300));
        send(&mut ui, vec![]);
        assert!(!ui.opening && ui.toast.is_shown());
        std::fs::remove_file(file).unwrap();
    }
}
