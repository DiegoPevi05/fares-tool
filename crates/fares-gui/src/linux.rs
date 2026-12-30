//! The ring on Linux. The desktop starts this program for its shortcut, which works with X11
//! and Wayland alike; it shows the ring in the middle of the screen once and ends.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;

use arboard::SetExtLinux;
use eframe::egui::{self, Color32, Key, ViewportCommand};
use tool_code::generate;
use tool_code::projects::{List, Project};
use winit::platform::x11::EventLoopBuilderExtX11;

use crate::projects::{self, side};
use crate::radial::{Action, Outcome, RadialMenu, Ring, Value, DISC, RECENT};
use crate::shortcut::Shortcuts;

const WINDOW_SIZE: f32 = DISC * 2.0 + 56.0;

pub fn run() -> eframe::Result<()> {
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fares Menu")
            .with_app_id("fares")
            .with_icon(crate::window::icon())
            .with_inner_size([WINDOW_SIZE; 2])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_always_on_top()
            .with_window_type(egui::X11WindowType::Utility),
        centered: true,
        ..Default::default()
    };
    // Wayland does not let a program choose where its window is. Its X11 side does.
    if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) {
        options.event_loop_builder = Some(Box::new(|b| {
            b.with_x11();
        }));
    }
    let list = List::of_user();
    let mut projects = list.as_ref().map(recent).unwrap_or_default();
    projects.truncate(RECENT);
    let (tx, found) = mpsc::channel();
    let result = eframe::run_native(
        "Fares Menu",
        options,
        Box::new(move |cc| {
            let mut menu = RadialMenu::new(Ring::Main, 0.0);
            menu.keys = Shortcuts::load().ring;
            menu.shown = crate::options::Shown::load();
            menu.use_keys();
            let ctx = cc.egui_ctx.clone();
            // It ends by itself soon after the ring, and is then up to date for the next time.
            let look = list.map(|list| {
                std::thread::spawn(move || {
                    tool_code::projects::refresh(&list, true);
                    let _ = tx.send(recent(&list));
                    ctx.request_repaint();
                })
            });
            let mut app = Menu { menu, projects: vec![], found, look, focused: false };
            app.show_projects(projects);
            Ok(Box::new(app))
        }),
    );
    result
}

fn recent(list: &List) -> Vec<Project> {
    list.load().into_iter().take(RECENT).map(|k| k.project).collect()
}

struct Menu {
    menu: RadialMenu,
    projects: Vec<Project>,
    found: mpsc::Receiver<Vec<Project>>,
    look: Option<std::thread::JoinHandle<()>>,
    /// It had the keyboard, so losing it means that something else is being used.
    focused: bool,
}

impl Drop for Menu {
    fn drop(&mut self) {
        if let Some(t) = self.look.take() {
            let _ = t.join();
        }
    }
}

impl Menu {
    fn show_projects(&mut self, projects: Vec<Project>) {
        self.menu.projects = projects.iter().map(|p| [p.name().to_owned(), side(&p.place)]).collect();
        self.projects = projects;
    }

    fn run(&self, action: Action) {
        match action {
            Action::Tool(tool) => spawn(&["--tool", tool.id()]),
            Action::Projects => spawn(&["--projects"]),
            Action::Ports => spawn(&["--ports"]),
            Action::Notes => spawn(&["--notes"]),
            Action::Options => spawn(&["--options"]),
            Action::Shortcut => spawn(&["--settings"]),
            Action::Project(n, app) => {
                let (Some(project), Some(list)) = (self.projects.get(n), List::of_user()) else { return };
                if let Err(e) = projects::open(&list, project, app) {
                    rfd::MessageDialog::new().set_title("Fares").set_description(e).show();
                }
            }
            Action::Generate(value) => {
                let text = match value {
                    Value::Uuid => generate::uuid(),
                    Value::Password => generate::password(),
                    Value::UnixTime => generate::unix_time(),
                    Value::Date => generate::date(),
                };
                if let Err(e) = copy(&text) {
                    eprintln!("cannot copy: {e}");
                }
            }
            // Nothing stays behind that could be ended.
            Action::Quit => {}
            // Shown as "soon"
            Action::Video(_) | Action::Pdf(_) | Action::Clip(_) | Action::Clipboard | Action::Screenshot | Action::Color => {}
        }
    }
}

impl eframe::App for Menu {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        // Another order while one of them is being chosen would open the wrong one.
        if !matches!(self.menu.place().0, Ring::Projects | Ring::Project) || self.projects.is_empty() {
            if let Ok(projects) = self.found.try_recv() {
                self.show_projects(projects);
            }
        }
        if self.menu.is_closed(now) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let focused = ctx.input(|i| i.viewport().focused == Some(true));
        if self.focused && !focused {
            self.menu.close(now);
        } else if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.menu.go_back(now);
        }
        self.focused |= focused;
        let outcome = egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let center = ui.max_rect().center();
                self.menu.show(ui, center)
            })
            .inner;
        if outcome != Outcome::None {
            self.menu.close(now);
        }
        if let Outcome::Chosen(action) = outcome {
            self.run(action);
        }
    }
}

/// Another copy of this program, which goes on when this one ends.
fn command(args: &[&str]) -> std::io::Result<Command> {
    let mut c = Command::new(std::env::current_exe()?);
    c.args(args.iter().map(OsStr::new)).process_group(0);
    Ok(c)
}

fn spawn(args: &[&str]) {
    if let Err(e) = command(args).and_then(|mut c| c.spawn()) {
        eprintln!("cannot start fares: {e}");
    }
}

/// On Linux the program that copied something has to hand it out, so another one stays for it.
pub fn copy(text: &str) -> std::io::Result<()> {
    command(&["--copy"]).and_then(|mut c| {
        let mut child = c.stdin(Stdio::piped()).spawn()?;
        // Not as an argument, which everybody could read.
        child.stdin.take().map_or(Ok(()), |mut to| to.write_all(text.as_bytes()))
    })
}

/// Copy the text from the standard input, and wait until something else is copied.
pub fn keep_copied() {
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() {
        return;
    }
    let result = arboard::Clipboard::new().and_then(|mut c| c.set().exclude_from_history().wait().text(text));
    if let Err(e) = result {
        eprintln!("cannot copy: {e}");
    }
}
