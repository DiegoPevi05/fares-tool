//! Video window: the picture, a timeline, and one button. Cut keeps the part
//! between two handles, Frame saves the picture being shown, Convert writes
//! another format.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use eframe::egui::{
    self, pos2, vec2, Align2, Area, Color32, ColorImage, ComboBox, CursorIcon, DragValue, FontId, Id, Key,
    Modifiers, Order, Painter, Pos2, Rect, Shape, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
    ViewportCommand,
};
use tool_image::{ImageConverter, ImageFormat};
use tool_video::{ffmpeg, unused_output, Format, Frame, Info, Player, VideoReader};

use crate::draw::{button, separator};
use crate::radial::{Action, Outcome, RadialMenu, Ring, DISC};
use crate::theme::{self, circle_shadow, shadow, ERROR, INK, LINE, MUTED, SURFACE};
use crate::window::{self, arrow, choose_output, cycle, pill, same_file, Job, Toast, BAR, MARGIN};
use crate::VideoTool;

/// Height of timeline, controls and button below the picture.
const PANEL: f32 = 164.0;
/// Larger pictures are reduced for display, never when saving.
const MAX_SIDE: usize = 1920;
const FORMATS: [ImageFormat; 3] = [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Webp];

pub fn run(file: PathBuf, tool: VideoTool) -> eframe::Result<()> {
    eframe::run_native(
        "Fares",
        window::options(),
        Box::new(move |cc| {
            window::soften(cc);
            Ok(Box::new(VideoEditor::new(&cc.egui_ctx, file, tool)))
        }),
    )
}

// ------------------------------------------------------------- reading frames

#[derive(Default)]
struct Wanted {
    time: Option<f64>,
    stop: bool,
}

enum Message {
    Opened(Info),
    Sound(Player),
    /// A picture and when the next one starts
    Frame(Frame, Option<f64>),
    Failed(String),
}

/// Reads frames on its own thread. Only the last request counts, so moving
/// along the timeline never falls behind.
struct Source {
    wanted: Arc<(Mutex<Wanted>, Condvar)>,
    messages: mpsc::Receiver<Message>,
    thread: Option<JoinHandle<()>>,
}

impl Source {
    fn open(ctx: &egui::Context, path: &Path) -> Self {
        let wanted = Arc::new((Mutex::new(Wanted::default()), Condvar::new()));
        let (tx, messages) = mpsc::channel();
        let (requests, ctx, path) = (wanted.clone(), ctx.clone(), path.to_owned());
        let thread = std::thread::spawn(move || {
            let send = |m| {
                let _ = tx.send(m);
                ctx.request_repaint();
            };
            let mut reader = match VideoReader::open(&path) {
                Ok(r) => r,
                Err(e) => return send(Message::Failed(e.to_string())),
            };
            send(Message::Opened(reader.info()));
            let (sound, sound_path, sound_ctx) = (tx.clone(), path.clone(), ctx.clone());
            let ffmpeg = reader.uses_ffmpeg();
            std::thread::spawn(move || {
                // Without sound the video still plays, silently.
                if let Ok(player) = Player::open(&sound_path, ffmpeg) {
                    let _ = sound.send(Message::Sound(player));
                    sound_ctx.request_repaint();
                }
            });
            let mut shown = None;
            let (lock, wake) = &*requests;
            loop {
                let time = {
                    let mut w = lock.lock().unwrap();
                    loop {
                        if w.stop {
                            return;
                        }
                        match w.time.take() {
                            Some(t) => break t,
                            None => w = wake.wait(w).unwrap(),
                        }
                    }
                };
                let result = reader.go(time).and_then(|start| {
                    if shown == Some(start) {
                        return Ok(None);
                    }
                    shown = Some(start);
                    reader.picture(Some(MAX_SIDE)).map(Some)
                });
                match result {
                    Ok(Some(frame)) => send(Message::Frame(frame, reader.next_time())),
                    Ok(None) => {}
                    Err(e) => send(Message::Failed(e.to_string())),
                }
            }
        });
        Self { wanted, messages, thread: Some(thread) }
    }

    fn request(&self, time: f64) {
        self.wanted.0.lock().unwrap().time = Some(time);
        self.wanted.1.notify_one();
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.wanted.0.lock().unwrap().stop = true;
        self.wanted.1.notify_one();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// --------------------------------------------------------------------- window

struct Shown {
    texture: TextureHandle,
    time: f64,
    next: Option<f64>,
}

struct Playing {
    from: f64,
    since: Instant,
}

#[derive(Clone, Copy, PartialEq)]
enum Grab {
    Start,
    End,
    Playhead,
}

struct VideoEditor {
    path: PathBuf,
    tool: VideoTool,
    source: Source,
    info: Option<Info>,
    player: Option<Player>,
    /// Why there is no picture
    error: Option<String>,
    shown: Option<Shown>,
    /// Playhead and the part to keep, in seconds
    at: f64,
    start: f64,
    end: f64,
    requested: Option<f64>,
    playing: Option<Playing>,
    grab: Option<Grab>,
    format: ImageFormat,
    /// What Convert makes
    target: Format,
    job: Option<Job>,
    menu: Option<RadialMenu>,
    menu_pos: Option<Pos2>,
    toast: Toast,
    window_fitted: bool,
    ask_where: bool,
    /// E was pressed: type the start.
    type_start: bool,
}

impl VideoEditor {
    fn new(ctx: &egui::Context, path: PathBuf, tool: VideoTool) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(theme::visuals());
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        ctx.send_viewport_cmd(ViewportCommand::Title(name));
        Self {
            source: Source::open(ctx, &path),
            path,
            tool,
            info: None,
            player: None,
            error: None,
            shown: None,
            at: 0.0,
            start: 0.0,
            end: 0.0,
            requested: None,
            playing: None,
            grab: None,
            format: ImageFormat::Png,
            target: Format::Mp4,
            job: None,
            menu: None,
            menu_pos: None,
            toast: Toast::default(),
            window_fitted: false,
            ask_where: false,
            type_start: false,
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.source.messages.try_recv() {
            match m {
                Message::Opened(info) => {
                    self.info = Some(info);
                    self.end = info.duration;
                    self.toast.say(ctx, true, "Space to play  ·  Right-click for tools  ·  F1 for keys");
                }
                Message::Sound(player) => self.player = Some(player),
                Message::Frame(f, next) => {
                    self.error = None;
                    let pixels = ColorImage::from_rgba_unmultiplied([f.width, f.height], &f.rgba);
                    match &mut self.shown {
                        Some(s) => {
                            s.texture.set(pixels, TextureOptions::LINEAR);
                            (s.time, s.next) = (f.time, next);
                        }
                        None => {
                            let texture = ctx.load_texture("video", pixels, TextureOptions::LINEAR);
                            self.shown = Some(Shown { texture, time: f.time, next });
                        }
                    }
                }
                Message::Failed(e) => self.error = Some(e),
            }
        }
        let done = self.job.as_ref().and_then(Job::done);
        if let Some((result, close)) = done {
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

    fn pause(&mut self) {
        if self.playing.take().is_some() {
            if let Some(p) = &self.player {
                p.pause();
            }
        }
    }

    fn toggle_play(&mut self) {
        if self.playing.is_some() {
            return self.pause();
        }
        let Some(info) = self.info else { return };
        // From the beginning if there is nothing left to play.
        if self.at >= self.play_end(info) - 1.5 / info.fps {
            self.at = if self.trims() { self.start } else { 0.0 };
        }
        if let Some(p) = &self.player {
            p.play(self.at);
        }
        self.playing = Some(Playing { from: self.at, since: Instant::now() });
    }

    /// Playing stops at the end of the part to keep.
    fn play_end(&self, info: Info) -> f64 {
        if self.trims() && self.at <= self.end { self.end } else { info.duration }
    }

    /// Whether the two handles are there.
    fn trims(&self) -> bool {
        self.tool != VideoTool::Frame
    }

    /// Start and end, or None for the whole video.
    fn part(&self) -> Option<(f64, f64)> {
        let whole = self.start <= 0.0 && self.info.is_some_and(|i| self.end >= i.duration);
        (!whole).then_some((self.start, self.end))
    }

    /// Says so if something needed is not installed.
    fn can_save(&mut self, ctx: &egui::Context) -> bool {
        let missing = self.tool == VideoTool::Convert && !ffmpeg::available();
        if missing {
            self.toast.say(ctx, false, ffmpeg::CONVERT_HINT);
        }
        !missing
    }

    fn advance(&mut self, ctx: &egui::Context) {
        let (Some(info), Some(p)) = (self.info, &self.playing) else { return };
        let waited = p.since.elapsed().as_secs_f64();
        let sound = self.player.as_ref().and_then(Player::position).filter(|t| *t >= p.from - 0.5);
        let end = self.play_end(info);
        self.at = match sound {
            Some(t) => t.max(p.from),
            // Sound needs a moment to start. If it does not, go on without.
            None if self.player.is_some() && waited < 1.0 => p.from,
            None => p.from + waited,
        };
        if self.at >= end {
            self.at = (end - 0.5 / info.fps).max(0.0);
            self.pause();
        }
        ctx.request_repaint();
    }

    /// Times on the grid of frames.
    fn snap(&self, t: f64) -> f64 {
        let Some(i) = self.info else { return t };
        ((t * i.fps).round() / i.fps).clamp(0.0, i.duration)
    }

    fn set(&mut self, what: Grab, t: f64) {
        let Some(info) = self.info else { return };
        self.pause();
        let frame = 1.0 / info.fps;
        match what {
            Grab::Playhead => self.at = t.clamp(0.0, info.duration),
            Grab::Start => {
                self.start = self.snap(t).min(self.end - frame).max(0.0);
                self.at = self.start;
            }
            Grab::End => {
                // Close to the end means all of it.
                let t = if info.duration - t < frame { info.duration } else { self.snap(t) };
                self.end = t.max(self.start + frame).min(info.duration);
                // The last frame that is kept.
                self.at = (self.end - frame / 2.0).max(0.0);
            }
        }
    }

    /// One frame forwards or back.
    fn step(&mut self, forward: bool) {
        self.pause();
        let Some(s) = &self.shown else { return };
        if !forward {
            self.at = (s.time - 0.002).max(0.0);
        } else if let Some(next) = s.next {
            self.at = next;
        }
    }

    fn suggested_output(&self) -> PathBuf {
        match self.tool {
            VideoTool::Cut => unused_output(&self.path, "cut", "mp4"),
            VideoTool::Convert => unused_output(&self.path, "converted", self.target.extension()),
            VideoTool::Frame => {
                let time = self.shown.as_ref().map_or(0.0, |s| s.time);
                let name = format!("frame_{}", time_text(time).replace(':', "-"));
                unused_output(&self.path, &name, self.format.extension())
            }
        }
    }

    fn types(&self) -> Vec<(&'static str, &'static str)> {
        match self.tool {
            VideoTool::Cut => vec![("MP4", "mp4")],
            VideoTool::Convert => {
                let others = Format::ALL.into_iter().filter(|&f| f != self.target);
                std::iter::once(self.target).chain(others).map(|f| (f.label(), f.extension())).collect()
            }
            VideoTool::Frame => {
                let others = FORMATS.into_iter().filter(|&f| f != self.format);
                std::iter::once(self.format).chain(others).map(|f| (f.label(), f.extension())).collect()
            }
        }
    }

    /// Save where the user chose in the "Save as" window, then close.
    fn save_as(&mut self, ctx: &egui::Context, chosen: PathBuf) {
        let types = self.types();
        let known = chosen.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            let e = if e.eq_ignore_ascii_case("jpeg") { "jpg" } else { e };
            types.iter().any(|t| t.1.eq_ignore_ascii_case(e))
        });
        let out = if known {
            chosen
        } else {
            let mut name = chosen.into_os_string();
            name.push(format!(".{}", types[0].1));
            let out = PathBuf::from(name);
            // The window only asked about replacing the name without extension.
            if out.exists() {
                self.toast.say(ctx, false, "That file already exists. Choose another name.");
                return;
            }
            out
        };
        if same_file(&out, &self.path) {
            self.toast.say(ctx, false, "That is the open video. Choose another name.");
            return;
        }
        // The name decides, also if it was typed with another ending.
        let ending = out.extension().unwrap_or_default();
        if let Some(f) = Format::ALL.into_iter().find(|f| ending.eq_ignore_ascii_case(f.extension())) {
            self.target = f;
        }
        self.save(ctx, out, true);
    }

    fn save(&mut self, ctx: &egui::Context, out: PathBuf, close: bool) {
        let input = self.path.clone();
        self.pause();
        self.job = Some(match self.tool {
            VideoTool::Cut => {
                let (start, end, repaint) = (self.start, self.end, ctx.clone());
                Job::start(ctx, close, move |cancel, percent| {
                    tool_video::cut(&input, start, end, &out, cancel, |p| {
                        percent.store((p * 100.0) as u32, Ordering::Relaxed);
                        repaint.request_repaint();
                    })
                    .map(|()| out)
                    .map_err(|e| e.to_string())
                })
            }
            VideoTool::Convert => {
                let (part, format, repaint) = (self.part(), self.target, ctx.clone());
                Job::start(ctx, close, move |cancel, percent| {
                    tool_video::convert(&input, part, format, &out, cancel, |p| {
                        percent.store((p * 100.0) as u32, Ordering::Relaxed);
                        repaint.request_repaint();
                    })
                    .map(|()| out)
                    .map_err(|e| e.to_string())
                })
            }
            VideoTool::Frame => {
                let Some(time) = self.shown.as_ref().map(|s| s.time) else { return };
                Job::start(ctx, close, move |_, _| {
                    // Read again in full size.
                    VideoReader::open(&input)
                        .and_then(|mut r| r.frame_at(time, None))
                        .and_then(|f| {
                            ImageConverter::write_pixels(&out, f.width as u32, f.height as u32, f.rgba)
                        })
                        .map(|()| out)
                        .map_err(|e| e.to_string())
                })
            }
        });
    }

    fn ready(&self) -> bool {
        self.info.is_some() && self.shown.is_some() && self.job.is_none()
    }

    fn frame(&mut self, ctx: &egui::Context) {
        if window::escape(ctx, false) && self.menu.take().is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone())) {
            *self = Self::new(ctx, path, self.tool);
        }
        self.receive(ctx);
        if let (false, Some(i)) = (self.window_fitted, self.info) {
            self.window_fitted = window::fit(ctx, [i.width, i.height], PANEL);
        }
        if self.menu.is_none() {
            for (key, m) in window::pressed(ctx) {
                self.key(ctx, key, m);
            }
        }
        self.advance(ctx);

        egui::CentralPanel::default()
            .frame(window::surface(ctx))
            .show(ctx, |ui| {
                let whole = ui.max_rect();
                let mut canvas = whole;
                canvas.min.y += BAR;
                self.picture(ui, canvas);
                if self.shown.is_some() {
                    self.timeline(ui, canvas);
                }
                if let Some(menu) = &mut self.menu {
                    ui.painter().rect_filled(canvas, window::corners(ctx, false, true), Color32::from_white_alpha(170));
                    let center = canvas.shrink(DISC).clamp(self.menu_pos.unwrap_or(canvas.center()));
                    match menu.show(ui, center) {
                        Outcome::Chosen(Action::Video(tool)) => {
                            self.menu = None;
                            self.tool = tool;
                        }
                        Outcome::Dismissed => self.menu = None,
                        _ => {}
                    }
                }
                window::chrome(ui, whole);
            });
        if self.menu.is_none() && self.shown.is_some() {
            self.controls(ctx);
        }
        self.toast.show(ctx, self.grab.is_some());
        window::help(ctx, self.help());

        if self.info.is_some() && self.requested != Some(self.at) {
            self.requested = Some(self.at);
            self.source.request(self.at);
        }
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        match self.tool {
            VideoTool::Cut => &[
                ("Space", "Play or pause"),
                ("Left, Right", "One frame (Shift: a second)"),
                ("Up, Down", "Five seconds"),
                ("Home, End", "Beginning, end"),
                ("I  O", "Start and end of the part, here"),
                ("Shift + I  O", "Back to the whole video"),
                ("E", "Type the times"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
                ("Backspace", "Cancel saving"),
            ],
            VideoTool::Convert => &[
                ("F", "Next format (Shift: previous)"),
                ("Space", "Play or pause"),
                ("Left, Right", "One frame (Shift: a second)"),
                ("Up, Down", "Five seconds"),
                ("I  O", "Start and end of the part, here"),
                ("Shift + I  O", "Back to the whole video"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
                ("Backspace", "Cancel saving"),
            ],
            VideoTool::Frame => &[
                ("Left, Right", "One frame (Shift: a second)"),
                ("Up, Down", "Five seconds"),
                ("Home, End", "Beginning, end"),
                ("Space", "Play or pause"),
                ("F", "Next format"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
            ],
        }
    }

    fn key(&mut self, ctx: &egui::Context, key: Key, m: Modifiers) {
        let Some(info) = self.info else { return };
        match key {
            Key::Space => self.toggle_play(),
            Key::ArrowLeft | Key::ArrowRight if !m.shift => self.step(key == Key::ArrowRight),
            Key::Home => self.set(Grab::Playhead, 0.0),
            // The last frame, not after it
            Key::End => self.set(Grab::Playhead, info.duration - 0.5 / info.fps),
            Key::I if self.trims() => {
                let shown = self.shown.as_ref().map_or(self.at, |s| s.time);
                self.set(Grab::Start, if m.shift { 0.0 } else { shown });
            }
            Key::O if self.trims() => {
                // The frame shown is the last one kept.
                let after = self.shown.as_ref().map_or(self.at, |s| s.next.unwrap_or(info.duration));
                self.set(Grab::End, if m.shift { info.duration } else { after });
            }
            Key::F if self.job.is_none() => match self.tool {
                VideoTool::Convert => self.target = cycle(&Format::ALL, self.target, m.shift),
                VideoTool::Frame => self.format = cycle(&FORMATS, self.format, m.shift),
                VideoTool::Cut => {}
            },
            Key::E if self.tool == VideoTool::Cut => self.type_start = true,
            Key::T => {
                self.pause();
                self.menu_pos = None;
                self.menu = Some(RadialMenu::in_window(Ring::Video, ctx.input(|i| i.time), true));
            }
            Key::Backspace => {
                if let Some(j) = &self.job {
                    j.cancel();
                }
            }
            Key::S if m.command => {
                if self.ready() && self.can_save(ctx) {
                    let out = self.suggested_output();
                    self.save(ctx, out, false);
                }
            }
            Key::Enter => {
                if self.ready() && self.can_save(ctx) {
                    self.pause();
                    self.ask_where = true;
                }
            }
            _ => {
                if let Some([x, y]) = arrow(key) {
                    // Up is forwards.
                    self.set(Grab::Playhead, self.at + x as f64 - 5.0 * y as f64);
                }
            }
        }
    }

    fn picture(&mut self, ui: &mut Ui, canvas: Rect) {
        let mut area = canvas.shrink(MARGIN);
        area.max.y -= PANEL;
        let p = ui.painter();
        let Some(s) = &self.shown else {
            let (text, color) = match &self.error {
                Some(e) => (e.as_str(), ERROR),
                None => ("Opening…", MUTED),
            };
            let galley = p.layout(text.into(), FontId::proportional(16.0), color, area.width());
            p.galley(canvas.center() - galley.size() / 2.0, galley, color);
            return;
        };
        let size = self.info.map_or(s.texture.size_vec2(), |i| vec2(i.width as f32, i.height as f32));
        let small = (240.0 / size.max_elem()).max(1.0 / ui.ctx().pixels_per_point());
        let scale = (area.width() / size.x).min(area.height() / size.y).min(small);
        let r = Rect::from_center_size(area.center(), size * scale);
        p.add(shadow(16.0, 0.35).as_shape(r, 0.0));
        p.image(s.texture.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        if self.menu.is_some() {
            return;
        }
        let resp = ui.interact(area, Id::new("video"), window::CLICK);
        if resp.clicked() {
            self.toggle_play();
        }
        if resp.secondary_clicked() {
            self.pause();
            self.menu_pos = resp.interact_pointer_pos();
            self.menu = Some(RadialMenu::in_window(Ring::Video, ui.input(|i| i.time), false));
        }
    }

    fn timeline_area(canvas: Rect) -> Rect {
        let top = canvas.max.y - PANEL;
        Rect::from_min_max(
            pos2(canvas.min.x + MARGIN + 8.0, top),
            pos2(canvas.max.x - MARGIN - 8.0, top + 34.0),
        )
    }

    fn timeline(&mut self, ui: &mut Ui, canvas: Rect) {
        let Some(info) = self.info else { return };
        let area = Self::timeline_area(canvas);
        let length = info.duration.max(0.001);
        let x = |t: f64| area.min.x + (t / length) as f32 * area.width();
        let time = |p: Pos2| ((p.x - area.min.x) / area.width()) as f64 * length;
        let cut = self.trims();

        if self.menu.is_none() {
            let resp = ui.interact(area.expand2(vec2(12.0, 0.0)), Id::new("timeline"), window::CLICK_AND_DRAG);
            let (start, end) = (x(self.start), x(self.end));
            let grab_at = |p: Pos2| {
                let (a, b) = ((p.x - start).abs(), (p.x - end).abs());
                match cut {
                    // On top of each other: the side the pointer is on decides.
                    true if a.min(b) <= 12.0 && (a < b || a == b && p.x < start) => Grab::Start,
                    true if a.min(b) <= 12.0 => Grab::End,
                    _ => Grab::Playhead,
                }
            };
            let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
            let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
            if let (true, true, Some(p)) = (pressed, resp.contains_pointer(), pointer) {
                self.grab = Some(grab_at(p));
            }
            if !down {
                self.grab = None;
            }
            if let (Some(g), Some(p)) = (self.grab, resp.interact_pointer_pos()) {
                self.set(g, time(p));
            }
            if let Some(p) = resp.hover_pos() {
                let on = self.grab.unwrap_or(grab_at(p));
                let icon = if on == Grab::Playhead { CursorIcon::PointingHand } else { CursorIcon::ResizeHorizontal };
                ui.ctx().set_cursor_icon(icon);
            }
        }

        let p = ui.painter();
        let track = Rect::from_center_size(area.center(), vec2(area.width(), 8.0));
        p.rect_filled(track, 4.0, LINE);
        let kept = if cut { x(self.start)..=x(self.end) } else { x(0.0)..=x(self.at.min(length)) };
        p.rect_filled(Rect::from_x_y_ranges(kept, track.y_range()), 4.0, INK);
        let at = x(self.at.clamp(0.0, length));
        if cut {
            let line = Rect::from_center_size(pos2(at, area.center().y), vec2(3.0, 26.0));
            p.rect_filled(line.expand(1.0), 2.0, SURFACE);
            p.rect_filled(line, 1.5, INK);
            for t in [self.start, self.end] {
                let c = pos2(x(t), area.center().y);
                circle_shadow(p, c, 9.0, 8.0, 0.6);
                p.circle(c, 9.0, SURFACE, Stroke::new(2.0_f32, INK));
            }
        } else {
            let c = pos2(at, area.center().y);
            circle_shadow(p, c, 8.0, 8.0, 0.6);
            p.circle(c, 8.0, SURFACE, Stroke::new(2.0_f32, INK));
        }
    }

    fn controls(&mut self, ctx: &egui::Context) {
        let Some(info) = self.info else { return };
        let mut save = false;
        Area::new(Id::new("save"))
            .sense(window::CLICK)
            .order(Order::Middle)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -MARGIN - 14.0))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    theme::panel().inner_margin(8.0).show(ui, |ui| {
                        ui.horizontal(|ui| self.row(ui, info));
                    });
                    ui.add_space(8.0);
                    let text = match (&self.job, self.tool) {
                        (Some(j), VideoTool::Cut) => {
                            format!("Cutting {}%  ·  Cancel", j.percent())
                        }
                        (Some(j), VideoTool::Convert) => {
                            format!("Converting {}%  ·  Cancel", j.percent())
                        }
                        (Some(_), VideoTool::Frame) => "Saving…".into(),
                        (None, VideoTool::Cut) => format!("Cut  {}  MP4", time_text(self.end - self.start)),
                        (None, VideoTool::Convert) => {
                            format!("Convert  {}  {}", time_text(self.end - self.start), self.target.label())
                        }
                        (None, VideoTool::Frame) => {
                            format!("Save frame  {} × {}  {}", info.width, info.height, self.format.label())
                        }
                    };
                    save = pill(ui, &text);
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

    fn row(&mut self, ui: &mut Ui, info: Info) {
        let playing = self.playing.is_some();
        if button(ui, false, true, "Play or pause (Space)", |p, c, ink| play_icon(p, c, playing, ink)) {
            self.toggle_play();
        }
        ui.label(format!("{} / {}", time_text(self.at), time_text(info.duration)));
        separator(ui);
        match self.tool {
            VideoTool::Cut => {
                for (what, name, value) in [(Grab::Start, "Start", self.start), (Grab::End, "End", self.end)] {
                    ui.label(name);
                    let mut v = value;
                    let field = DragValue::new(&mut v)
                        .speed(1.0 / info.fps)
                        .range(0.0..=info.duration)
                        .custom_formatter(|v, _| time_text(v))
                        .custom_parser(parse_time);
                    let type_now = what == Grab::Start && std::mem::take(&mut self.type_start);
                    if window::number(ui, field, type_now).changed() && v != value {
                        self.set(what, v);
                    }
                }
            }
            VideoTool::Convert => {
                ui.label("To");
                ComboBox::from_id_salt("target")
                    .selected_text(self.target.label())
                    .width(70.0)
                    .height(320.0)
                    .show_ui(ui, |ui| {
                        ui.set_min_width(210.0);
                        for f in Format::ALL {
                            let text = format!("{}  ·  {}", f.label(), f.purpose());
                            ui.selectable_value(&mut self.target, f, text);
                        }
                    });
            }
            VideoTool::Frame => {
                for (forward, name) in [(false, "Previous frame (Left)"), (true, "Next frame (Right)")] {
                    if button(ui, false, true, name, |p, c, ink| arrow_icon(p, c, forward, ink)) {
                        self.step(forward);
                    }
                }
                separator(ui);
                for f in FORMATS {
                    ui.selectable_value(&mut self.format, f, f.label());
                }
            }
        }
    }
}

impl eframe::App for VideoEditor {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        window::clear_color()
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.frame(ctx);
        if std::mem::take(&mut self.ask_where) {
            if let Some(path) = choose_output(frame, &self.suggested_output(), &self.types()) {
                self.save_as(ctx, path);
            }
            ctx.request_repaint();
        }
    }
}

/// 1:02.50, with hours only when needed.
fn time_text(seconds: f64) -> String {
    let hundredths = (seconds.max(0.0) * 100.0).round() as u64;
    let (s, m, h) = (hundredths / 100 % 60, hundredths / 6000 % 60, hundredths / 360_000);
    let rest = format!("{s:02}.{:02}", hundredths % 100);
    if h > 0 {
        format!("{h}:{m:02}:{rest}")
    } else {
        format!("{m}:{rest}")
    }
}

/// Seconds, m:ss or h:mm:ss, with a point or a comma.
fn parse_time(text: &str) -> Option<f64> {
    let text = text.trim().replace(',', ".");
    text.split(':').try_fold(0.0, |sum, part| {
        let v: f64 = part.trim().parse().ok()?;
        (v >= 0.0 && v.is_finite()).then_some(sum * 60.0 + v)
    })
}

fn play_icon(p: &Painter, c: Pos2, playing: bool, ink: Color32) {
    if playing {
        for x in [-3.5, 3.5] {
            p.rect_filled(Rect::from_center_size(c + vec2(x, 0.0), vec2(4.0, 13.0)), 1.0, ink);
        }
    } else {
        let points = vec![c + vec2(-4.5, -7.0), c + vec2(7.0, 0.0), c + vec2(-4.5, 7.0)];
        p.add(Shape::convex_polygon(points, ink, Stroke::NONE));
    }
}

fn arrow_icon(p: &Painter, c: Pos2, forward: bool, ink: Color32) {
    let d = if forward { 1.0 } else { -1.0 };
    let at = |v: Vec2| c + vec2(v.x * d, v.y);
    let points = vec![at(vec2(-3.0, -6.0)), at(vec2(3.0, 0.0)), at(vec2(-3.0, 6.0))];
    p.add(Shape::line(points, Stroke::new(2.0_f32, ink)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput, ViewportId};
    use std::time::Duration;
    use tool_video::sample::{self, number, FPS, FRAMES, H, W};

    const WINDOW: Vec2 = vec2(700.0, 620.0);

    /// The window without a screen, working on a generated video.
    struct Driver {
        ctx: egui::Context,
        editor: Option<VideoEditor>,
        dir: PathBuf,
        begun: Instant,
        closed: bool,
    }

    impl Driver {
        fn new(name: &str, tool: VideoTool) -> Self {
            let dir = std::env::temp_dir().join(format!("fares-window-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            sample::make(&dir.join("v.mp4"), 0).unwrap();
            let ctx = egui::Context::default();
            let editor = Some(VideoEditor::new(&ctx, dir.join("v.mp4"), tool));
            let mut d = Self { ctx, editor, dir, begun: Instant::now(), closed: false };
            d.until("a picture", |e| e.shown.is_some());
            d.idle();
            d
        }

        fn ed(&mut self) -> &mut VideoEditor {
            self.editor.as_mut().unwrap()
        }

        fn send(&mut self, events: Vec<Event>) {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.begun.elapsed().as_secs_f64()),
                events,
                ..Default::default()
            };
            let editor = self.editor.as_mut().unwrap();
            let out = self.ctx.run(input, |ctx| editor.frame(ctx));
            self.closed |= out.viewport_output[&ViewportId::ROOT].commands.contains(&ViewportCommand::Close);
        }

        fn until(&mut self, what: &str, done: impl Fn(&VideoEditor) -> bool) {
            let begun = Instant::now();
            while !done(self.ed()) {
                assert!(begun.elapsed() < Duration::from_secs(20), "waited too long for {what}");
                std::thread::sleep(Duration::from_millis(5));
                self.send(vec![]);
            }
        }

        /// Until the picture belongs to the playhead.
        fn idle(&mut self) {
            for _ in 0..3 {
                self.send(vec![]);
            }
            self.until("the frame", |e| {
                let s = e.shown.as_ref().unwrap();
                s.time <= e.at + 0.001 && s.next.map_or(true, |n| n > e.at + 0.0005)
            });
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.send(vec![Event::PointerMoved(from)]);
            self.send(vec![button(from, true)]);
            for i in 1..=5 {
                self.send(vec![Event::PointerMoved(from + (to - from) * (i as f32 / 5.0))]);
            }
            self.send(vec![button(to, false)]);
            self.idle();
        }

        fn click(&mut self, p: Pos2) {
            self.drag(p, p);
        }

        fn key(&mut self, key: Key) {
            self.key_with(key, Modifiers::NONE);
        }

        /// Ctrl + `key`
        fn command(&mut self, key: Key) {
            self.key_with(key, Modifiers::CTRL | Modifiers::COMMAND);
        }

        fn key_with(&mut self, key: Key, modifiers: Modifiers) {
            let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            self.send(vec![event(true), event(false)]);
        }

        /// Place of a frame number on the timeline.
        fn on_timeline(&mut self, frame: f32) -> Pos2 {
            let canvas = Rect::from_min_max(pos2(0.0, BAR), WINDOW.to_pos2());
            let area = VideoEditor::timeline_area(canvas);
            let length = self.ed().info.unwrap().duration as f32;
            pos2(area.min.x + frame / FPS as f32 / length * area.width(), area.center().y)
        }

        fn save_button(&self) -> Pos2 {
            self.ctx.memory(|m| m.area_rect("save")).unwrap().center_bottom() - vec2(0.0, 15.0)
        }

        fn frames(&self, name: &str) -> (usize, usize) {
            let mut r = VideoReader::open(&self.dir.join(name)).unwrap();
            let mut at = |t| {
                let f = r.frame_at(t, None).unwrap();
                number(f.width, f.height, &f.rgba)
            };
            (at(0.0), at(99.0))
        }

        fn picture(&self, name: &str) -> usize {
            let p = ImageConverter::load_preview(&self.dir.join(name), 4096).unwrap();
            assert_eq!([p.width as usize, p.height as usize], [W, H]);
            number(W, H, &p.rgba)
        }

        fn files(&self) -> Vec<String> {
            let name = |f: std::io::Result<std::fs::DirEntry>| f.unwrap().file_name().into_string().unwrap();
            let mut all: Vec<_> = std::fs::read_dir(&self.dir).unwrap().map(name).collect();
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
    fn cut_with_the_mouse_only() {
        let mut d = Driver::new("cut", VideoTool::Cut);
        let (a, b) = (d.on_timeline(0.0), d.on_timeline(60.0));
        d.drag(a, b);
        let (a, b) = (d.on_timeline(FRAMES as f32), d.on_timeline(120.0));
        d.drag(a, b);
        let (start, end) = (d.ed().start * FPS as f64, d.ed().end * FPS as f64);
        assert!((start - 60.0).abs() <= 1.01 && (end - 120.0).abs() <= 1.01, "{start} {end}");
        // The other handle was not moved, and the last kept frame is shown.
        let shown = d.ed().shown.as_ref().unwrap().time * FPS as f64;
        assert_eq!(shown.round(), end.round() - 1.0);
        d.click(d.save_button());
        d.until("the cut", |e| e.job.is_none());
        assert_eq!(d.frames("v_cut.mp4"), (start.round() as usize, end.round() as usize - 1));
        assert_eq!(d.frames("v.mp4"), (0, FRAMES - 1));
        assert!(!d.closed);
        // A second one gets its own name.
        d.click(d.save_button());
        d.until("the cut", |e| e.job.is_none());
        assert_eq!(d.files(), ["v.mp4", "v_cut.mp4", "v_cut_2.mp4"]);
    }

    #[test]
    fn saves_exactly_the_frame_shown() {
        let mut d = Driver::new("frame", VideoTool::Frame);
        let p = d.on_timeline(100.5);
        d.click(p);
        let first = (d.ed().shown.as_ref().unwrap().time * FPS as f64).round() as usize;
        assert!(first.abs_diff(100) <= 1);
        for (key, wanted) in [(Key::ArrowRight, first + 1), (Key::ArrowLeft, first), (Key::ArrowLeft, first - 1)] {
            d.key(key);
            d.idle();
            let n = (d.ed().shown.as_ref().unwrap().time * FPS as f64).round() as usize;
            assert_eq!(n, wanted, "{key:?}");
        }
        d.click(d.save_button());
        d.until("the picture", |e| e.job.is_none());
        let name = d.files().into_iter().find(|n| n != "v.mp4").unwrap();
        assert!(name.starts_with("v_frame_0-03.") && name.ends_with(".png"), "{name}");
        assert_eq!(d.picture(&name), first - 1);
        // "Save as" with another format closes the window.
        d.key(Key::Enter);
        assert!(std::mem::take(&mut d.ed().ask_where));
        let (ctx, out) = (d.ctx.clone(), d.dir.join("mine.jpg"));
        d.ed().save_as(&ctx, out);
        d.until("the picture", |e| e.job.is_none());
        assert_eq!(d.picture("mine.jpg"), first - 1);
        assert!(d.closed);
    }

    #[test]
    fn converts_with_the_mouse_only() {
        let mut d = Driver::new("convert", VideoTool::Convert);
        if !ffmpeg::available() {
            return;
        }
        d.click(d.save_button());
        d.until("the video", |e| e.job.is_none());
        assert_eq!(d.frames("v_converted.mp4"), (0, FRAMES - 1));
        // Choose from the list: everything in it must be inside the window.
        let panel = d.ctx.memory(|m| m.area_rect("save")).unwrap();
        assert!(panel.min.x >= 0.0 && panel.max.x <= 400.0_f32.max(WINDOW.x));
        assert!(panel.width() <= 400.0, "wider than the smallest window: {}", panel.width());
        let list = pos2(panel.max.x - 40.0, panel.min.y + 24.0);
        d.click(list);
        let popup = d.ctx.memory(|m| m.layer_id_at(list - vec2(20.0, 60.0))).unwrap();
        assert_eq!(popup.order, Order::Foreground, "the list opens upwards");
        let area = d.ctx.memory(|m| m.area_rect(popup.id)).unwrap();
        assert!(Rect::from_min_size(Pos2::ZERO, WINDOW).contains_rect(area), "{area:?}");
        d.click(area.left_bottom() + vec2(40.0, -15.0));
        assert_eq!(d.ed().target, Format::Wav);
        // A part, with the format taken from the name.
        let (a, b) = (d.on_timeline(0.0), d.on_timeline(60.0));
        d.drag(a, b);
        let start = (d.ed().start * FPS as f64).round() as usize;
        assert!(start.abs_diff(60) <= 1);
        let (ctx, out) = (d.ctx.clone(), d.dir.join("mine.mkv"));
        d.ed().save_as(&ctx, out);
        d.until("the video", |e| e.job.is_none());
        assert_eq!(d.frames("mine.mkv"), (start, FRAMES - 1));
        assert!(d.closed);
        assert_eq!(d.files(), ["mine.mkv", "v.mp4", "v_converted.mp4"]);
    }

    #[test]
    fn cut_with_the_keyboard_only() {
        let mut d = Driver::new("cutkeys", VideoTool::Cut);
        let shown = |d: &mut Driver| (d.ed().shown.as_ref().unwrap().time * FPS as f64).round() as usize;
        for _ in 0..3 {
            d.key(Key::ArrowRight);
            d.idle();
        }
        assert_eq!(shown(&mut d), 3);
        d.key(Key::I);
        d.idle();
        d.key(Key::End);
        d.idle();
        assert_eq!(shown(&mut d), FRAMES - 1);
        for _ in 0..2 {
            d.key(Key::ArrowLeft);
            d.idle();
        }
        d.key(Key::O);
        d.idle();
        assert_eq!(shown(&mut d), FRAMES - 3, "the frame shown is kept");
        d.key(Key::T);
        d.key(Key::Escape);
        assert!(!d.closed);
        d.command(Key::S);
        assert!(d.ed().job.is_some());
        d.until("the cut", |e| e.job.is_none());
        assert_eq!(d.frames("v_cut.mp4"), (3, FRAMES - 3));
        // The ring: 2 is Frame, 3 is Convert.
        d.key(Key::T);
        d.key(Key::Num2);
        d.key(Key::F);
        assert!(d.ed().tool == VideoTool::Frame && d.ed().format == ImageFormat::Jpeg);
    }

    #[test]
    fn plays_until_the_end_of_the_part() {
        let mut d = Driver::new("play", VideoTool::Cut);
        d.ed().set(Grab::End, 1.0);
        d.ed().set(Grab::Start, 0.5);
        d.key(Key::Space);
        assert!(d.ed().playing.is_some());
        d.until("the end", |e| e.playing.is_none());
        d.idle();
        assert_eq!((d.ed().shown.as_ref().unwrap().time * FPS as f64).round(), 29.0);
        // Again from the start of the part, and pause.
        d.key(Key::Space);
        assert_eq!(d.ed().at, 0.5);
        d.key(Key::Space);
        assert!(d.ed().playing.is_none());
    }

    #[test]
    fn closing_while_cutting_leaves_no_file() {
        let mut d = Driver::new("close", VideoTool::Cut);
        d.click(d.save_button());
        assert!(d.ed().job.is_some());
        d.key(Key::Escape);
        assert!(d.closed);
        d.editor = None;
        let left = d.files();
        assert!(left == ["v.mp4"] || left == ["v.mp4", "v_cut.mp4"], "{left:?}");
        // The open video can never be replaced.
        let mut d = Driver::new("same", VideoTool::Cut);
        let (ctx, same) = (d.ctx.clone(), d.dir.join("V.MP4"));
        d.ed().save_as(&ctx, same);
        assert!(d.ed().job.is_none());
    }

    #[test]
    fn files_that_are_not_videos_are_explained() {
        let file = std::env::temp_dir().join(format!("fares-not-a-video-{}.mp4", std::process::id()));
        std::fs::write(&file, "text").unwrap();
        let ctx = egui::Context::default();
        let editor = Some(VideoEditor::new(&ctx, file.clone(), VideoTool::Cut));
        let mut d = Driver { ctx, editor, dir: file.with_extension("dir"), begun: Instant::now(), closed: false };
        d.until("the error", |e| e.error.is_some());
        d.key(Key::Space);
        d.key(Key::Enter);
        assert!(!d.ed().ask_where && d.ed().playing.is_none());
        drop(d);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn reads_and_writes_times() {
        for (t, text) in [(0.0, "0:00.00"), (62.5, "1:02.50"), (59.999, "1:00.00"), (3725.04, "1:02:05.04")] {
            assert_eq!(time_text(t), text);
            assert!((parse_time(text).unwrap() - t).abs() < 0.01);
        }
        assert_eq!(parse_time("12,5"), Some(12.5));
        assert_eq!(parse_time(" 90 "), Some(90.0));
        for bad in ["", "a", "1:-2", "1::2"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }
}
