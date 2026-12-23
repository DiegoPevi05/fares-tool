//! Parts shared by the image and video windows: the frame with its three
//! buttons, messages, the save button and the "Save as" window.

use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui::{
    self, pos2, vec2, Align2, Area, Color32, CursorIcon, Id, Order, Rect, ResizeDirection, RichText,
    Sense, Stroke, Ui, Vec2, ViewportCommand,
};

use crate::theme::{self, shadow, ERROR, INK, LINE, SURFACE};

pub const BAR: f32 = 32.0;
/// Space around the picture, so its corner handles are easy to grab.
pub const MARGIN: f32 = 20.0;
const MIN_SIZE: Vec2 = vec2(400.0, 440.0);
const TOAST_SECONDS: f64 = 5.0;

pub fn options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fares")
            .with_inner_size([920.0, 680.0])
            .with_min_inner_size(MIN_SIZE)
            .with_decorations(false),
        centered: true,
        ..Default::default()
    }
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

/// A short message at the top that goes away by itself.
#[derive(Default)]
pub struct Toast(Option<(bool, String, f64)>);

impl Toast {
    pub fn say(&mut self, ctx: &egui::Context, ok: bool, text: impl Into<String>) {
        self.0 = Some((ok, text.into(), ctx.input(|i| i.time)));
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
                    let color = if *ok { INK } else { ERROR };
                    ui.label(RichText::new(text).color(color));
                });
            });
        ctx.request_repaint_after(Duration::from_secs_f64(left));
    }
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

pub fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Minimize, maximize, close; drag the top strip to move, the borders to resize.
pub fn chrome(ui: &mut Ui, window: Rect) {
    let ctx = ui.ctx().clone();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let toggle = ViewportCommand::Maximized(!maximized);

    let bar = Rect::from_min_size(window.min, vec2(window.width(), BAR));
    let strip = ui.interact(bar, Id::new("bar"), Sense::click_and_drag());
    let edge = if maximized { None } else { window_edge(&ctx, window) };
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
    } else if strip.double_clicked() {
        ctx.send_viewport_cmd(toggle.clone());
    } else if strip.drag_started_by(egui::PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }

    // Without it a white window has no visible border on a white background.
    ui.painter().rect_stroke(window.shrink(0.5), 0.0, Stroke::new(1.0_f32, LINE));

    let commands = [ViewportCommand::Close, toggle, ViewportCommand::Minimized(true)];
    for (i, command) in commands.into_iter().enumerate() {
        let size = vec2(44.0, BAR);
        let min = pos2(bar.right() - size.x * (i + 1) as f32, bar.top());
        let rect = Rect::from_min_size(min, size);
        let resp = ui.interact(rect, Id::new(("window button", i)), Sense::click());
        if resp.hovered() {
            let fill = if i == 0 { Color32::from_rgb(196, 43, 28) } else { Color32::from_black_alpha(18) };
            ui.painter().rect_filled(rect, 0.0, fill);
        }
        let ink = if i == 0 && resp.hovered() { SURFACE } else { INK };
        let line = Stroke::new(1.2_f32, ink);
        let icon = Rect::from_center_size(rect.center(), Vec2::splat(10.0));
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
