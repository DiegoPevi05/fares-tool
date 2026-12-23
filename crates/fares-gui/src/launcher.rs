//! The floating menu window. It normally stays hidden in the background and
//! starts the editor as a separate process, so the two cannot disturb each other.

use std::path::{Path, PathBuf};
use std::process::Command;

use eframe::egui::{self, Color32, ViewportCommand};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tool_image::ImageConverter;
use tool_video::is_supported_video;

use crate::platform::{self, Event, Overlay};
use crate::radial::{Action, Outcome, RadialMenu, Ring, DISC};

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
    selection: Option<PathBuf>,
    /// Set when started for one file (Explorer's right-click menu).
    one_shot: Option<PathBuf>,
    /// Take a screenshot as soon as the menu is gone from the screen.
    screenshot: bool,
}

impl Launcher {
    fn new(cc: &eframe::CreationContext<'_>, one_shot: Option<PathBuf>, open: bool) -> Result<Self, String> {
        let hwnd = match cc.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => h.hwnd.get(),
            other => return Err(format!("unexpected window handle {other:?}")),
        };
        let overlay = Overlay::start(cc.egui_ctx.clone(), hwnd, WINDOW_SIZE, one_shot.is_none(), open);
        Ok(Self { overlay, menu: None, selection: None, one_shot, screenshot: false })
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
            Action::Screenshot => self.screenshot = true,
            Action::Shortcut => spawn(&["--settings".as_ref()]),
            Action::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
    }

    fn file(&self) -> Option<&Path> {
        self.one_shot.as_deref().or(self.selection.as_deref())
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
                Event::Opened => {
                    self.overlay.reset_clicks();
                    self.selection = None;
                    let root = match &self.one_shot {
                        Some(file) if is_supported_video(file) => Ring::Video,
                        Some(_) => Ring::Edit,
                        None => Ring::Main,
                    };
                    self.menu = Some(RadialMenu::new(root, now));
                }
                Event::CloseRequested => {
                    if let Some(menu) = &mut self.menu {
                        menu.close(now);
                    }
                }
                Event::Selection(path) => {
                    self.selection = path;
                }
                Event::ShortcutTaken => {
                    spawn(&["--settings".as_ref(), "--taken".as_ref()]);
                }
            }
        }

        let Some(menu) = &mut self.menu else { return };

        if menu.is_closed(now) {
            // The last painted frame was fully transparent, so nothing stale
            // flashes the next time the window is shown.
            self.menu = None;
            self.overlay.hide();
            if std::mem::take(&mut self.screenshot) {
                spawn(&["--screenshot".as_ref()]);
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
        match outcome {
            Outcome::None => {}
            Outcome::Dismissed => menu.close(now),
            Outcome::Chosen(action) => {
                menu.close(now);
                self.run_action(ctx, action);
            }
        }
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
