//! Parts shared by the image, video and PDF windows: the frame with its three
//! buttons, messages, the save button and the "Save as" window.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

use eframe::egui::{
    self, pos2, vec2, Align2, Area, Color32, CursorIcon, Id, Key, Modifiers, Order, Rect, ResizeDirection, RichText,
    Sense, Stroke, Ui, Vec2, ViewportCommand,
};

use crate::theme::{self, shadow, ERROR, INK, LINE, SURFACE};

pub const BAR: f32 = 32.0;
/// Space around the picture, so its corner handles are easy to grab.
pub const MARGIN: f32 = 20.0;
const MIN_SIZE: Vec2 = vec2(400.0, 440.0);
/// Behind selected text
const MARKED: Color32 = Color32::from_gray(200);
const TOAST_SECONDS: f64 = 5.0;

pub fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/fares.png")).unwrap_or_default()
}

pub fn options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fares")
            .with_icon(icon())
            .with_inner_size([920.0, 680.0])
            .with_min_inner_size(MIN_SIZE)
            .with_decorations(false)
            // Seen through the round corners, where the system does not cut them
            .with_transparent(cfg!(not(windows))),
        centered: true,
        ..Default::default()
    }
}

/// Round corners of the windows, like the ones Windows 11 gives.
const CORNER: f32 = if cfg!(windows) { 8.0 } else { 12.0 };

fn soft_id() -> Id {
    Id::new("the system draws the border")
}

/// Ask the system for round corners and a shadow. To be called once per window.
pub fn soften(cc: &eframe::CreationContext) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(RawWindowHandle::Win32(h)) = cc.window_handle().map(|h| h.as_raw()) {
            let done = crate::platform::soften(h.hwnd.get(), LINE);
            cc.egui_ctx.data_mut(|d| d.insert_temp(soft_id(), done));
        }
    }
    #[cfg(not(windows))]
    let _ = cc;
}

fn maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Of the corners drawn here: none where the system cuts them, or with the window maximized.
fn corner(ctx: &egui::Context) -> f32 {
    if cfg!(windows) || maximized(ctx) { 0.0 } else { CORNER }
}

/// The white behind everything in a window.
pub fn surface(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::none().fill(SURFACE).rounding(corner(ctx))
}

/// For a part that reaches the left corners of the window, or the two at the bottom.
pub fn corners(ctx: &egui::Context, left: bool, bottom: bool) -> egui::Rounding {
    let c = corner(ctx);
    let on = |round: bool| if round { c } else { 0.0 };
    egui::Rounding { nw: on(left), sw: on(left || bottom), ne: 0.0, se: on(bottom) }
}

/// What is there before drawing.
pub fn clear_color() -> [f32; 4] {
    if cfg!(windows) { [1.0; 4] } else { [0.0; 4] }
}

/// Make the window hug a picture of `size` pixels, centered on the monitor.
/// `panel` is the extra height below it. False if it has to be tried again.
pub fn fit(ctx: &egui::Context, size: [u32; 2], panel: f32) -> bool {
    let Some(monitor) = ctx.input(|i| i.viewport().monitor_size) else { return false };
    let chrome = vec2(2.0 * MARGIN, 2.0 * MARGIN + BAR + panel);
    let room = monitor * 0.85 - chrome;
    let image = vec2(size[0] as f32, size[1] as f32) / ctx.pixels_per_point();
    let scale = (room.x / image.x).min(room.y / image.y).min(1.0);
    let window = (image * scale + chrome).max(MIN_SIZE).round();
    ctx.send_viewport_cmd(ViewportCommand::InnerSize(window));
    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(((monitor - window) / 2.0).to_pos2()));
    true
}

// ------------------------------------------------------------------- keyboard

/// For places that are only for the mouse, which Tab leaves out.
pub const CLICK: Sense = Sense { click: true, drag: false, focusable: false };
pub const CLICK_AND_DRAG: Sense = Sense { click: true, drag: true, focusable: false };

fn busy_id() -> Id {
    Id::new("keyboard was busy")
}

fn help_id() -> Id {
    Id::new("help is open")
}

/// Whether Esc closes the window now. First it leaves the list of keys, then a field or
/// button reached with Tab. With `typing` there is a field that always has the keyboard.
pub fn escape(ctx: &egui::Context, typing: bool) -> bool {
    if !ctx.input(|i| i.key_pressed(Key::Escape)) {
        return false;
    }
    let was = |id| ctx.data_mut(|d| d.remove_temp::<bool>(id)).unwrap_or(false);
    // Both, so that nothing is left for the next time.
    let (help, busy) = (was(help_id()), was(busy_id()));
    !help && (typing || !busy)
}

/// The list of keys, shown and hidden with F1. Has to be called at the end of each frame.
pub fn help(ctx: &egui::Context, rows: &[(&str, &str)]) {
    let busy = ctx.wants_keyboard_input() || ctx.memory(|m| m.any_popup_open());
    let mut open = ctx.data(|d| d.get_temp::<bool>(help_id())).unwrap_or(false);
    if ctx.input(|i| i.key_pressed(Key::F1)) {
        open = !open;
    }
    ctx.data_mut(|d| {
        d.insert_temp(busy_id(), busy);
        d.insert_temp(help_id(), open);
    });
    if !open {
        return;
    }
    let place = Area::new(Id::new("help")).order(Order::Tooltip).interactable(false);
    place.anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
        theme::panel().inner_margin(18.0).show(ui, |ui| {
            egui::Grid::new("keys").num_columns(2).spacing(vec2(22.0, 7.0)).show(ui, |ui| {
                for (key, what) in rows.iter().chain(&[("Tab", "Buttons and fields"), ("F1", "This list"), ("Esc", "Back, or close")]) {
                    ui.label(RichText::new(*key).size(13.5).strong().color(INK));
                    ui.label(RichText::new(*what).size(13.5).color(theme::MUTED));
                    ui.end_row();
                }
            });
        });
    });
}

/// Keys pressed for the window itself. With a field or button in use only Ctrl+S, as the
/// others are for that one.
pub fn pressed(ctx: &egui::Context) -> Vec<(Key, Modifiers)> {
    let busy = ctx.wants_keyboard_input();
    ctx.input(|i| {
        let key = |e: &egui::Event| match e {
            egui::Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                let saves = modifiers.command && *key == Key::S;
                // Holding others down must not do it again and again.
                let again = arrow(*key).is_some() || *key == Key::Z;
                (!(busy && !saves || *repeat && !again)).then_some((*key, *modifiers))
            }
            _ => None,
        };
        i.events.iter().filter_map(key).collect()
    })
}

/// x and y of an arrow key.
pub fn arrow(key: Key) -> Option<[i32; 2]> {
    Some(match key {
        Key::ArrowLeft => [-1, 0],
        Key::ArrowRight => [1, 0],
        Key::ArrowUp => [0, -1],
        Key::ArrowDown => [0, 1],
        _ => return None,
    })
}

/// The one after `now` in `all`, or before it.
pub fn cycle<T: PartialEq + Copy>(all: &[T], now: T, back: bool) -> T {
    let at = all.iter().position(|t| *t == now).unwrap_or(0);
    all[(at + if back { all.len() - 1 } else { 1 }) % all.len()]
}

/// Fields whose selected text can be read: the usual color is black, like the text.
pub fn marked<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let before = std::mem::replace(&mut ui.visuals_mut().selection.bg_fill, MARKED);
    let result = add(ui);
    ui.visuals_mut().selection.bg_fill = before;
    result
}

/// A number that can be typed. Reached with Tab, or with `type_now` at once, typing
/// replaces what is there.
pub fn number(ui: &mut Ui, field: egui::DragValue, type_now: bool) -> egui::Response {
    use egui::text::{CCursor, CCursorRange};
    // Black behind black digits would hide them.
    let before = std::mem::replace(&mut ui.visuals_mut().selection.bg_fill, MARKED);
    let resp = ui.add(field);
    ui.visuals_mut().selection.bg_fill = before;
    if type_now {
        resp.request_focus();
    }
    if type_now || resp.gained_focus() {
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), resp.id).unwrap_or_default();
        // More than any number has, so all of it
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::default(), CCursor::new(99))));
        state.store(ui.ctx(), resp.id);
    }
    resp
}

/// Show that a button of our own has the keyboard.
pub fn focus_line(ui: &Ui, resp: &egui::Response, rounding: f32) {
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.expand(1.5), rounding, Stroke::new(1.8_f32, INK));
    }
}

/// A short message at the top that goes away by itself.
#[derive(Default)]
pub struct Toast(Option<(bool, String, f64)>);

impl Toast {
    pub fn say(&mut self, ctx: &egui::Context, ok: bool, text: impl Into<String>) {
        self.0 = Some((ok, text.into(), ctx.input(|i| i.time)));
    }

    #[cfg(test)]
    pub fn is_shown(&self) -> bool {
        self.0.is_some()
    }

    /// With `busy` it goes away now.
    pub fn show(&mut self, ctx: &egui::Context, busy: bool) {
        let Some((ok, text, since)) = &self.0 else { return };
        let left = TOAST_SECONDS - (ctx.input(|i| i.time) - since);
        if left <= 0.0 || busy {
            self.0 = None;
            return;
        }
        Area::new(Id::new("toast"))
            .order(Order::Tooltip)
            .interactable(false)
            .anchor(Align2::CENTER_TOP, vec2(0.0, BAR + 10.0))
            .show(ctx, |ui| {
                theme::panel().show(ui, |ui| {
                    ui.set_max_width(ctx.screen_rect().width() - 36.0);
                    let color = if *ok { INK } else { ERROR };
                    ui.label(RichText::new(text).color(color));
                });
            });
        ctx.request_repaint_after(Duration::from_secs_f64(left));
    }
}

/// A search field that always has the keyboard.
pub fn search(ui: &mut Ui, area: Rect, text: &mut String, hint: &str) {
    let r = Rect::from_center_size(area.center(), vec2(area.width() - 2.0 * MARGIN, 34.0));
    ui.painter().rect_filled(r, 9.0, Color32::from_gray(244));
    let edit = egui::TextEdit::singleline(text)
        .hint_text(hint)
        .frame(false)
        .font(egui::FontId::proportional(15.0))
        .text_color(INK)
        .vertical_align(egui::Align::Center)
        .lock_focus(true)
        .margin(vec2(0.0, 0.0));
    let before = std::mem::replace(&mut ui.visuals_mut().selection.bg_fill, MARKED);
    ui.put(r.shrink2(vec2(12.0, 4.0)), edit).request_focus();
    ui.visuals_mut().selection.bg_fill = before;
}

/// The main button: round ends and a shadow. True when clicked.
pub fn pill(ui: &mut Ui, text: &str) -> bool {
    let text = RichText::new(text).size(15.0).strong().color(INK);
    ui.spacing_mut().button_padding.x = 18.0;
    let button = egui::Button::new(text)
        .fill(SURFACE)
        .rounding(18.0)
        .min_size(vec2(150.0, 36.0))
        .wrap_mode(egui::TextWrapMode::Extend);
    // The shadow goes below the button, whose size is known only after it.
    let below = ui.painter().add(egui::Shape::Noop);
    let resp = ui.add(button);
    ui.painter().set(below, shadow(18.0, 0.45).as_shape(resp.rect, 18.0));
    focus_line(ui, &resp, 19.0);
    resp.clicked()
}

/// The system "Save as" window; `types` are names and extensions, the first
/// one preselected. None = cancelled.
pub fn choose_output(
    window: &eframe::Frame,
    suggestion: &Path,
    types: &[(&str, &str)],
) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_parent(window).set_title("Save as");
    if let Some(dir) = suggestion.parent() {
        dialog = dialog.set_directory(dir);
    }
    if let Some(name) = suggestion.file_name() {
        dialog = dialog.set_file_name(name.to_string_lossy());
    }
    for (name, extension) in types {
        dialog = dialog.add_filter(*name, &[extension]);
    }
    dialog.save_file()
}

pub fn choose_folder(window: &eframe::Frame, suggestion: &Path) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_parent(window).set_title("Folder for the new files");
    if let Some(dir) = suggestion.parent() {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_folder()
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Minimize, maximize, close; drag the top strip to move, the borders to resize.
pub fn chrome(ui: &mut Ui, window: Rect) {
    draw_chrome(ui, window, true);
}

/// For windows that keep their size: only close and minimize.
pub fn chrome_fixed(ui: &mut Ui, window: Rect) {
    draw_chrome(ui, window, false);
}

fn draw_chrome(ui: &mut Ui, window: Rect, resizable: bool) {
    let ctx = ui.ctx().clone();
    let maximized = maximized(&ctx);
    let toggle = ViewportCommand::Maximized(!maximized);

    let bar = Rect::from_min_size(window.min, vec2(window.width(), BAR));
    let strip = ui.interact(bar, Id::new("bar"), CLICK_AND_DRAG);
    let edge = if maximized || !resizable { None } else { window_edge(&ctx, window) };
    if let Some(direction) = edge {
        ctx.set_cursor_icon(match direction {
            ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
            ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
            ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
            _ => CursorIcon::ResizeNeSw,
        });
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    } else if resizable && strip.double_clicked() {
        ctx.send_viewport_cmd(toggle.clone());
    } else if strip.drag_started_by(egui::PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }

    // Without it a white window has no visible border on a white background.
    if !maximized && !ctx.data(|d| d.get_temp::<bool>(soft_id())).unwrap_or(false) {
        ui.painter().rect_stroke(window.shrink(0.5), corner(&ctx), Stroke::new(1.0_f32, LINE));
    }

    let commands = [ViewportCommand::Close, toggle, ViewportCommand::Minimized(true)];
    let shown = commands.into_iter().enumerate().filter(|(i, _)| resizable || *i != 1);
    for (place, (i, command)) in shown.enumerate() {
        let size = vec2(40.0, BAR);
        let min = pos2(bar.right() - 2.0 - size.x * (place + 1) as f32, bar.top());
        let rect = Rect::from_min_size(min, size);
        let resp = ui.interact(rect, Id::new(("window button", i)), CLICK);
        if resp.hovered() {
            let fill = if i == 0 { Color32::from_rgb(196, 43, 28) } else { Color32::from_black_alpha(18) };
            ui.painter().rect_filled(rect.shrink2(vec2(2.0, 4.0)).translate(vec2(0.0, 1.0)), CORNER - 2.0, fill);
        }
        let ink = if i == 0 && resp.hovered() { SURFACE } else { INK };
        let line = Stroke::new(1.2_f32, ink);
        let icon = Rect::from_center_size(rect.center() + vec2(0.0, 1.0), Vec2::splat(10.0));
        match i {
            0 => {
                ui.painter().line_segment([icon.left_top(), icon.right_bottom()], line);
                ui.painter().line_segment([icon.right_top(), icon.left_bottom()], line);
            }
            1 => {
                ui.painter().rect_stroke(icon, 1.0, line);
            }
            _ => {
                ui.painter().hline(icon.x_range(), icon.center().y, line);
            }
        }
        if resp.clicked() {
            ctx.send_viewport_cmd(command);
        }
    }
}

fn window_edge(ctx: &egui::Context, window: Rect) -> Option<ResizeDirection> {
    let p = ctx.input(|i| i.pointer.hover_pos())?;
    let near = 5.0;
    let west = p.x < window.left() + near;
    let east = p.x > window.right() - near;
    let north = p.y < window.top() + near;
    let south = p.y > window.bottom() - near;
    Some(match (north, south, west, east) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (true, _, _, true) => ResizeDirection::NorthEast,
        (_, true, true, _) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::North,
        (_, true, ..) => ResizeDirection::South,
        (_, _, true, _) => ResizeDirection::West,
        (_, _, _, true) => ResizeDirection::East,
        _ => return None,
    })
}

// --------------------------------------------------------------------- saving

/// A file being written on its own thread.
pub struct Job {
    result: mpsc::Receiver<Result<PathBuf, String>>,
    cancel: Arc<AtomicBool>,
    percent: Arc<AtomicU32>,
    /// Close the window when it is done.
    close: bool,
    thread: Option<JoinHandle<()>>,
}

impl Job {
    pub fn start(
        ctx: &egui::Context,
        close: bool,
        work: impl FnOnce(&AtomicBool, &AtomicU32) -> Result<PathBuf, String> + Send + 'static,
    ) -> Self {
        let (tx, result) = mpsc::channel();
        let (cancel, percent) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU32::new(0)));
        let (c, p, ctx) = (cancel.clone(), percent.clone(), ctx.clone());
        let thread = std::thread::spawn(move || {
            let _ = tx.send(work(&c, &p));
            ctx.request_repaint();
        });
        Self { result, cancel, percent, close, thread: Some(thread) }
    }

    /// The file written or what went wrong, and whether to close the window.
    pub fn done(&self) -> Option<(Result<PathBuf, String>, bool)> {
        self.result.try_recv().ok().map(|r| (r, self.close))
    }

    pub fn percent(&self) -> u32 {
        self.percent.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Wait, so no unfinished file is left behind.
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
