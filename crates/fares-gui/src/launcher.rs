//! The floating menu window. It normally stays hidden in the background and
//! starts the editor as a separate process, so the two cannot disturb each other.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ViewportCommand};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tool_image::ImageConverter;
use tool_video::is_supported_video;

use tool_clipboard::{Content, Entry, Store};
use tool_code::projects::{List, Project};
use tool_code::{generate, Place};

use crate::clipboard::{self, Clip, Preview};
use crate::options::Shown;
use crate::platform::{self, Event, Overlay};
use crate::radial::{Action, Outcome, RadialMenu, Ring, Value, DISC, RECENT};
use crate::{projects, PdfTool};

/// Leaves room around the ring for its shadow.
const WINDOW_SIZE: f32 = DISC * 2.0 + 56.0;

/// Run the menu. With `file`, show the image tools once for that file and exit;
/// otherwise stay resident and wait for the shortcut, opening the menu now if
/// `open` is true.
pub fn run(file: Option<PathBuf>, open: bool) -> eframe::Result<()> {
    if file.is_none() && !platform::claim_single_instance() {
        // Already running: show how to open it instead of doing nothing.
        if open {
            spawn(&["--settings".as_ref()]);
        }
        return Ok(());
    }
    if file.is_none() {
        clipboard::remember();
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fares Menu")
            .with_inner_size([WINDOW_SIZE; 2])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(false),
        ..Default::default()
    };
    eframe::run_native(
        "Fares Menu",
        options,
        Box::new(move |cc| Ok(Box::new(Launcher::new(cc, file, open)?))),
    )
}

struct Launcher {
    overlay: Overlay,
    menu: Option<RadialMenu>,
    selection: Vec<PathBuf>,
    /// Set when started for one file (Explorer's right-click menu).
    one_shot: Option<PathBuf>,
    /// Take a screenshot as soon as the menu is gone from the screen.
    /// ... with this argument.
    screenshot: Option<&'static str>,
    /// The keyboard was used last.
    keys: bool,
    /// The last things copied, newest first
    clips: Vec<(Entry, Clip)>,
    new_clips: (mpsc::Sender<NewClips>, mpsc::Receiver<NewClips>),
    /// The projects used last
    projects: Vec<Project>,
    /// The ring used last, and the project if it is about one
    last: (Ring, Option<Project>),
    /// When projects were last looked for
    looked: Option<Instant>,
}

/// Looking for projects again before this would rarely find anything.
const LOOK_AGAIN: Duration = Duration::from_secs(600);

/// The list as it is now. Previews only for entries that were not known.
type NewClips = Vec<(Entry, Option<Preview>)>;

impl Launcher {
    fn new(cc: &eframe::CreationContext<'_>, one_shot: Option<PathBuf>, open: bool) -> Result<Self, String> {
        let hwnd = match cc.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => h.hwnd.get(),
            other => return Err(format!("unexpected window handle {other:?}")),
        };
        let overlay = Overlay::start(cc.egui_ctx.clone(), hwnd, WINDOW_SIZE, one_shot.is_none(), open);
        let mut launcher = Self {
            overlay,
            menu: None,
            selection: vec![],
            one_shot,
            screenshot: None,
            keys: false,
            clips: vec![],
            new_clips: mpsc::channel(),
            projects: vec![],
            last: (Ring::Main, None),
            looked: None,
        };
        if launcher.one_shot.is_none() {
            launcher.load_projects();
        }
        Ok(launcher)
    }

    fn finish(&mut self, ctx: &egui::Context, now: f64, outcome: Outcome) {
        if let (Some(menu), true) = (&mut self.menu, outcome != Outcome::None) {
            menu.close(now);
        }
        if let Outcome::Chosen(action) = outcome {
            self.run_action(ctx, action);
        }
    }

    fn run_action(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Tool(tool) => {
                let mut args = vec!["--tool".as_ref(), tool.id().as_ref()];
                if let Some(file) = self.file().filter(|f| ImageConverter::is_supported_image(f)) {
                    args.push(file.as_os_str());
                }
                spawn(&args);
            }
            Action::Video(tool) => {
                let mut args = vec!["--video".as_ref(), tool.id().as_ref()];
                if let Some(file) = self.file().filter(|f| is_supported_video(f)) {
                    args.push(file.as_os_str());
                }
                spawn(&args);
            }
            Action::Pdf(tool) => {
                let mut args = vec!["--pdf".as_ref(), tool.id().as_ref()];
                // Images can be put into a PDF.
                let merge = tool == PdfTool::Merge;
                let fits = |f: &&PathBuf| tool_pdf::is_pdf(f) || merge && tool_pdf::is_supported(f);
                let files = self.one_shot.iter().chain(&self.selection).filter(fits);
                args.extend(files.take(if merge { 100 } else { 1 }).map(|f| f.as_os_str()));
                spawn(&args);
            }
            Action::Clip(n) => {
                if let Some(&(entry, _)) = self.clips.get(n) {
                    std::thread::spawn(move || Store::of_user().map(|s| clipboard::copy(&s, &entry)));
                }
            }
            Action::Clipboard => spawn(&["--clipboard".as_ref()]),
            Action::Screenshot => self.screenshot = Some("--screenshot"),
            Action::Color => self.screenshot = Some("--color"),
            Action::Projects => spawn(&["--projects".as_ref()]),
            Action::Ports => spawn(&["--ports".as_ref()]),
            Action::Project(n, app) => {
                let Some(project) = self.projects.get(n).cloned() else { return };
                std::thread::spawn(move || {
                    let Some(list) = List::of_user() else { return };
                    if let Err(e) = projects::open(&list, &project, app) {
                        rfd::MessageDialog::new().set_title("Fares").set_description(e).show();
                    }
                });
            }
            Action::Generate(value) => {
                std::thread::spawn(move || match value {
                    Value::Uuid => tool_clipboard::write(&Content::Text(generate::uuid())),
                    Value::Password => tool_clipboard::write_private(generate::password()),
                    Value::UnixTime => tool_clipboard::write(&Content::Text(generate::unix_time())),
                    Value::Date => tool_clipboard::write(&Content::Text(generate::date())),
                });
            }
            Action::Notes => spawn(&["--notes".as_ref()]),
            Action::Options => spawn(&["--options".as_ref()]),
            Action::Shortcut => spawn(&["--settings".as_ref()]),
            Action::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
    }

    /// Read what was copied last. Takes a moment with large images.
    fn load_clips(&self, ctx: &egui::Context) {
        let known: Vec<u64> = self.clips.iter().map(|c| c.0.id).collect();
        let (tx, ctx) = (self.new_clips.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let Ok(store) = Store::of_user() else { return };
            let mut last = store.list();
            last.sort_by_key(|e| std::cmp::Reverse(e.id));
            last.truncate(RECENT);
            let load = |e: Entry| {
                let preview = if known.contains(&e.id) { None } else { clipboard::preview(&store, &e, [160, 120]) };
                (e, preview)
            };
            let _ = tx.send(last.into_iter().map(load).collect());
            ctx.request_repaint();
        });
    }

    /// Read the projects, and look for new ones now and then, for the next time.
    /// Does not start WSL.
    fn load_projects(&mut self) {
        let Some(list) = List::of_user() else { return };
        self.projects = list.load().into_iter().take(RECENT).map(|k| k.project).collect();
        if self.looked.is_none_or(|t| t.elapsed() > LOOK_AGAIN) {
            self.looked = Some(Instant::now());
            std::thread::spawn(move || tool_code::projects::refresh(&list, true));
        }
        if let Some(menu) = &mut self.menu {
            let side = |p: &Project| if p.place == Place::Windows { "Windows" } else { "WSL" }.to_owned();
            menu.projects = self.projects.iter().map(|p| [p.name().to_owned(), side(p)]).collect();
        }
    }

    fn start_at_last(&mut self) {
        let Some(menu) = &mut self.menu else { return };
        // Their order changes when one is opened.
        let at = |p: &Project| self.projects.iter().position(|q| q == p);
        match (self.last.0, self.last.1.as_ref().and_then(at)) {
            (Ring::Project, None) => menu.start_at(Ring::Projects, 0),
            (ring, project) => menu.start_at(ring, project.unwrap_or(0)),
        }
    }

    fn receive_clips(&mut self, ctx: &egui::Context) {
        while let Ok(new) = self.new_clips.1.try_recv() {
            let old = std::mem::take(&mut self.clips);
            self.clips = new
                .into_iter()
                .filter_map(|(e, preview)| {
                    let clip = match preview {
                        Some(p) => Clip::new(ctx, p),
                        None => old.iter().find(|o| o.0.id == e.id)?.1.clone(),
                    };
                    Some((e, clip))
                })
                .collect();
            if let Some(menu) = &mut self.menu {
                menu.clips = self.clips.iter().map(|c| c.1.clone()).collect();
            }
        }
    }

    fn file(&self) -> Option<&Path> {
        self.one_shot.as_deref().or(self.selection.first().map(PathBuf::as_path))
    }
}

impl eframe::App for Launcher {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        while let Ok(event) = self.overlay.events.try_recv() {
            match event {
                Event::Opened { last, keys } => {
                    self.overlay.reset_clicks();
                    self.selection.clear();
                    let root = match &self.one_shot {
                        Some(file) if is_supported_video(file) => Ring::Video,
                        Some(file) if tool_pdf::is_pdf(file) => Ring::Pdf,
                        Some(_) => Ring::Edit,
                        None => Ring::Main,
                    };
                    let mut menu = RadialMenu::new(root, now);
                    menu.shown = Shown::load();
                    menu.clips = self.clips.iter().map(|c| c.1.clone()).collect();
                    if keys {
                        menu.use_keys();
                    }
                    self.menu = Some(menu);
                    if self.one_shot.is_none() {
                        self.load_clips(ctx);
                        self.load_projects();
                    }
                    if last {
                        self.start_at_last();
                    }
                }
                Event::CloseRequested => {
                    if let Some(menu) = &mut self.menu {
                        menu.close(now);
                    }
                }
                Event::Back => {
                    if let Some(menu) = &mut self.menu {
                        menu.go_back(now);
                    }
                }
                Event::Key(key) => {
                    let outcome = self.menu.as_mut().map(|m| m.press(key, now));
                    self.finish(ctx, now, outcome.unwrap_or(Outcome::None));
                }
                Event::Selection(files) => {
                    self.selection = files;
                }
                Event::ShortcutTaken(back) => {
                    let which = if back { "--back-taken" } else { "--taken" };
                    spawn(&["--settings".as_ref(), which.as_ref()]);
                }
            }
        }

        self.receive_clips(ctx);
        let Some(menu) = &mut self.menu else { return };

        if menu.is_closed(now) {
            // The last painted frame was fully transparent, so nothing stale
            // flashes the next time the window is shown.
            let (ring, project) = menu.place();
            self.keys = menu.uses_keys();
            // Leaving through the first ring does not forget the last one.
            if ring != Ring::Main {
                let project = self.projects.get(project).filter(|_| ring == Ring::Project);
                self.last = (ring, project.cloned());
            }
            self.menu = None;
            self.overlay.hide();
            if let Some(what) = self.screenshot.take() {
                let keys = self.keys.then_some("--keys".as_ref());
                spawn(&[what.as_ref()].into_iter().chain(keys).collect::<Vec<_>>());
            }
            if self.one_shot.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        if self.overlay.pressed_outside() {
            menu.close(now);
        }
        let outcome = egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let center = ui.max_rect().center();
                menu.show(ui, center)
            })
            .inner;
        self.finish(ctx, now, outcome);
    }
}

/// Start another copy of this program.
pub fn spawn(args: &[&std::ffi::OsStr]) {
    let child = std::env::current_exe().and_then(|exe| Command::new(exe).args(args).spawn());
    match child {
        Ok(child) => platform::allow_foreground(child.id()),
        Err(e) => eprintln!("cannot start fares: {e}"),
    }
}
