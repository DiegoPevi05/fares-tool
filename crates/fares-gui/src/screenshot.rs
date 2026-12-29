//! Screenshot: freezes all monitors, lets the user drag an area (or click for
//! a whole monitor), and opens the result in the editor. Also the color picker,
//! which freezes them the same way.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, ColorImage, CursorIcon, FontId, Key, Painter, PointerButton,
    Pos2, Rect, Sense, Stroke, TextureHandle, TextureOptions, ViewportCommand,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tool_image::ImageConverter;

use crate::launcher::spawn;
use crate::platform::{self, Capture};
use crate::theme::{shadow, INK, LINE, MUTED};
use crate::window;

/// Shorter drags count as a click. In pixels.
const MIN_DRAG: f32 = 6.0;

/// With `color`, copy the color of one pixel instead. With `keys` it starts in the middle of
/// the screen, as the mouse is not in use.
pub fn run(color: bool, keys: bool) -> eframe::Result<()> {
    // Before any window of ours exists, so none is in the picture.
    let Some(capture) = platform::capture_screens() else {
        report("Could not take a picture of the screen.");
        return Ok(());
    };
    let [left, top, ..] = capture.area;
    let start = platform::middle().filter(|_| keys);
    let at = start.map(|[x, y]| pos2((x - left) as f32, (y - top) as f32));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fares Screenshot")
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(true),
        ..Default::default()
    };
    eframe::run_native(
        "Fares Screenshot",
        options,
        Box::new(move |cc| {
            let hwnd = match cc.window_handle()?.as_raw() {
                RawWindowHandle::Win32(h) => h.hwnd.get(),
                other => return Err(format!("unexpected window handle {other:?}").into()),
            };
            platform::cover(hwnd, capture.area);
            let tiles = tiles(&cc.egui_ctx, &capture);
            Ok(Box::new(Picker { capture, hwnd, tiles, color, from: None, at, mouse: None, done: false }))
        }),
    )
}

fn report(text: &str) {
    rfd::MessageDialog::new().set_title("Fares").set_description(text).show();
}

/// The picture as textures, split because graphics cards limit their size.
fn tiles(ctx: &egui::Context, c: &Capture) -> Vec<(TextureHandle, Rect)> {
    let side = ctx.input(|i| i.max_texture_side).min(4096);
    let [w, h] = c.size();
    let mut out = vec![];
    for y in (0..h).step_by(side) {
        for x in (0..w).step_by(side) {
            let (tw, th) = (side.min(w - x), side.min(h - y));
            let pixels = ColorImage::from_rgba_unmultiplied([tw, th], &c.cut([x, y, tw, th]));
            let texture = ctx.load_texture(format!("screen {x} {y}"), pixels, TextureOptions::NEAREST);
            let min = pos2(x as f32, y as f32);
            out.push((texture, Rect::from_min_size(min, vec2(tw as f32, th as f32))));
        }
    }
    out
}

struct Picker {
    capture: Capture,
    hwnd: isize,
    tiles: Vec<(TextureHandle, Rect)>,
    color: bool,
    /// Where dragging started, in pixels.
    from: Option<Pos2>,
    /// Place chosen with the arrow keys, in pixels, until the mouse moves
    at: Option<Pos2>,
    /// Where the mouse was seen last on the screen
    mouse: Option<[i32; 2]>,
    done: bool,
}

impl eframe::App for Picker {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if self.done {
            return;
        }
        // Windows resizes the window when it spans monitors with other scales.
        platform::cover(self.hwnd, self.capture.area);
        let cancel = ctx.input(|i| {
            i.key_pressed(Key::Escape) || i.pointer.button_released(PointerButton::Secondary)
        });
        if cancel {
            self.done = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if self.color {
            let frame = egui::Frame::none();
            let chosen = egui::CentralPanel::default().frame(frame).show(ctx, |ui| self.pick_color(ui)).inner;
            if let Some(text) = chosen {
                self.done = true;
                platform::move_away(self.hwnd);
                if let Err(e) = tool_clipboard::write(&tool_clipboard::Content::Text(text)) {
                    report(&e.to_string());
                }
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        let chosen = egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| self.pick(ui))
            .inner;
        if let Some(area) = chosen {
            self.done = true;
            platform::move_away(self.hwnd);
            self.open(area);
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

impl Picker {
    /// Arrow keys move the place, starting where the mouse is.
    fn move_with_keys(&mut self, ctx: &egui::Context) {
        let scale = ctx.pixels_per_point();
        let mouse = ctx.input(|i| i.pointer.latest_pos()).map(|p| (p.to_vec2() * scale).to_pos2());
        // The first place it is seen at is not a movement.
        let real = platform::cursor();
        if self.mouse.zip(real).is_some_and(|(a, b)| a[0].abs_diff(b[0]) + a[1].abs_diff(b[1]) > 2) {
            self.at = None;
        }
        self.mouse = real;
        let [w, h] = self.capture.size().map(|v| v as f32);
        let limit = Rect::from_min_max(Pos2::ZERO, pos2(w - 1.0, h - 1.0));
        for (key, m) in window::pressed(ctx) {
            let Some([x, y]) = window::arrow(key) else { continue };
            let step = if m.command { 1.0 } else if m.shift { 100.0 } else { 10.0 };
            let from = self.at.or(mouse).unwrap_or(limit.center()).round();
            self.at = Some(limit.clamp(from + vec2(x as f32, y as f32) * step));
        }
    }

    fn monitor(&self) -> Option<Rect> {
        let [x, y, ..] = self.capture.area;
        let at = match self.at {
            Some(p) => [p.x as i32 + x, p.y as i32 + y],
            None => platform::cursor()?,
        };
        let [l, t, r, b] = platform::monitor_at(at)?;
        Some(Rect::from_min_max(pos2((l - x) as f32, (t - y) as f32), pos2((r - x) as f32, (b - y) as f32)))
    }

    /// Returns the chosen area in pixels: x, y, width, height.
    fn pick(&mut self, ui: &mut egui::Ui) -> Option<[usize; 4]> {
        let scale = ui.ctx().pixels_per_point();
        let [w, h] = self.capture.size().map(|v| v as f32);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
        let resp = ui.allocate_rect(ui.max_rect(), Sense::drag()).on_hover_cursor(CursorIcon::Crosshair);
        let p = ui.painter();
        let points = |r: Rect| r / scale;

        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        for (texture, r) in &self.tiles {
            p.image(texture.id(), points(*r), uv, Color32::WHITE);
        }

        let (pointer, pressed, released) = ui.input(|i| {
            let at = i.pointer.latest_pos().map(|p| (p.to_vec2() * scale).to_pos2());
            (at, i.pointer.primary_pressed(), i.pointer.primary_released())
        });
        self.move_with_keys(ui.ctx());
        let pointer = self.at.or(pointer).map(|p| screen.clamp(p));
        let (space, enter) = ui.input(|i| (i.key_pressed(Key::Space), i.key_pressed(Key::Enter)));
        if space {
            // The first corner, or start again
            self.from = if self.from.is_none() { pointer } else { None };
        }
        if pressed && resp.contains_pointer() {
            self.from = pointer;
        }
        let monitor = self.monitor().map(|m| m.intersect(screen));
        let dragged = self
            .from
            .zip(pointer)
            .filter(|(a, b)| a.distance(*b) >= MIN_DRAG)
            .map(|(a, b)| Rect::from_two_pos(a.round(), b.round()));

        let shade = Color32::from_black_alpha(110);
        match dragged {
            Some(r) => {
                for part in around(screen, r) {
                    p.rect_filled(points(part), 0.0, shade);
                }
                let line = points(r);
                p.rect_stroke(line.expand(1.0), 0.0, Stroke::new(1.0_f32, INK));
                p.rect_stroke(line, 0.0, Stroke::new(1.0_f32, Color32::WHITE));
                let below = line.left_bottom() + vec2(0.0, 18.0);
                let at = if below.y + 14.0 < screen.max.y / scale { below } else { line.left_bottom() - vec2(0.0, 18.0) };
                note(p, at, Align2::LEFT_CENTER, &format!("{} × {}", r.width(), r.height()));
            }
            None => {
                p.rect_filled(points(screen), 0.0, shade);
                if let Some(m) = monitor {
                    let at = points(m).center_top() + vec2(0.0, 48.0);
                    let text = match (self.at, self.from) {
                        (None, _) => "Drag to select  ·  Click for the whole screen  ·  Esc to cancel",
                        (_, None) => "Arrows move (Shift fast, Ctrl slow)  ·  Space marks a corner  ·  Enter for the whole screen",
                        _ => "Arrows to the other corner  ·  Enter to take it  ·  Space to start again",
                    };
                    note(p, at, Align2::CENTER_CENTER, text);
                }
            }
        }
        if let (Some(at), Some(m)) = (self.at, monitor) {
            let (at, m) = ((at.to_vec2() / scale).to_pos2(), points(m));
            for (width, color) in [(3.0_f32, Color32::from_black_alpha(120)), (1.0, Color32::WHITE)] {
                p.hline(m.x_range(), at.y, Stroke::new(width, color));
                p.vline(at.x, m.y_range(), Stroke::new(width, color));
            }
        }
        if !released && !enter {
            return None;
        }
        // Enter alone is for the whole screen, like a click.
        if self.from.take().is_none() && !enter {
            return None;
        }
        let r = dragged.or(monitor)?;
        let area = [r.min.x, r.min.y, r.width(), r.height()].map(|v| v as usize);
        (area[2] > 0 && area[3] > 0).then_some(area)
    }

    /// The color as text, once clicked.
    fn pick_color(&mut self, ui: &mut egui::Ui) -> Option<String> {
        let scale = ui.ctx().pixels_per_point();
        ui.allocate_rect(ui.max_rect(), Sense::click()).on_hover_cursor(CursorIcon::Crosshair);
        let p = ui.painter();
        for (texture, r) in &self.tiles {
            p.image(texture.id(), *r / scale, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
        let (at, pressed, released, shift) = ui.input(|i| {
            (i.pointer.latest_pos(), i.pointer.primary_pressed(), i.pointer.primary_released(), i.modifiers.shift)
        });
        self.move_with_keys(ui.ctx());
        let at = self.at.map(|p| ((p + vec2(0.5, 0.5)).to_vec2() / scale).to_pos2()).or(at)?;
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let pixel = [(at.x * scale).floor() as i32, (at.y * scale).floor() as i32];
        let color = self.capture.color(pixel[0], pixel[1])?;
        let monitor = self.monitor().map_or(ui.max_rect(), |m| m / scale);
        magnifier(p, at, monitor, pixel, color, |x, y| self.capture.color(x, y));
        if pressed {
            self.from = Some(at);
        }
        (enter || released && self.from.take().is_some()).then(|| if shift { rgb(color) } else { hex(color) })
    }

    fn open(&self, area: [usize; 4]) {
        let dir = std::env::temp_dir().join("fares");
        let file = dir.join(format!("screenshot_{}.png", platform::timestamp()));
        let result = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|()| {
            ImageConverter::write_pixels(&file, area[2] as u32, area[3] as u32, self.capture.cut(area))
                .map_err(|e| e.to_string())
        });
        match result {
            Ok(()) => spawn(&["--tool".as_ref(), "draw".as_ref(), file.as_os_str(), "--temp".as_ref()]),
            Err(e) => report(&format!("Could not save the screenshot: {e}")),
        }
    }
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn rgb([r, g, b]: [u8; 3]) -> String {
    format!("rgb({r}, {g}, {b})")
}

/// Pixels to each side of the middle one, and how large they are drawn.
const AROUND: i32 = 7;
const CELL: f32 = 10.0;

/// The pixels around the mouse, large, with the color below. Next to the mouse,
/// on the side where there is room.
fn magnifier(p: &Painter, at: Pos2, monitor: Rect, [x, y]: [i32; 2], color: [u8; 3], pixel: impl Fn(i32, i32) -> Option<[u8; 3]>) {
    let side = (2 * AROUND + 1) as f32 * CELL;
    let size = vec2(side + 16.0, side + 78.0);
    let place = |at: f32, size: f32, end: f32| if at + 24.0 + size < end { at + 24.0 } else { at - 24.0 - size };
    let r = Rect::from_min_size(pos2(place(at.x, size.x, monitor.max.x), place(at.y, size.y, monitor.max.y)), size);
    p.add(shadow(18.0, 0.45).as_shape(r, 12.0));
    p.rect_filled(r, 12.0, Color32::WHITE);
    let paint = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    let view = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(side, side));
    p.rect_filled(view, 0.0, Color32::from_gray(235));
    let cell = |i: i32, j: i32| {
        Rect::from_min_size(view.min + vec2((i + AROUND) as f32, (j + AROUND) as f32) * CELL, vec2(CELL, CELL))
    };
    for j in -AROUND..=AROUND {
        for i in -AROUND..=AROUND {
            if let Some(c) = pixel(x + i, y + j) {
                p.rect_filled(cell(i, j), 0.0, paint(c));
            }
        }
    }
    p.rect_stroke(cell(0, 0).expand(1.0), 0.0, Stroke::new(1.0_f32, Color32::WHITE));
    p.rect_stroke(cell(0, 0).expand(2.0), 0.0, Stroke::new(1.0_f32, INK));
    let sample = Rect::from_min_size(view.left_bottom() + vec2(0.0, 9.0), vec2(34.0, 34.0));
    p.rect(sample, 6.0, paint(color), Stroke::new(1.0_f32, LINE));
    p.text(sample.right_top() + vec2(9.0, 0.0), Align2::LEFT_TOP, hex(color), FontId::proportional(16.0), INK);
    p.text(sample.right_bottom() + vec2(9.0, 0.0), Align2::LEFT_BOTTOM, rgb(color), FontId::proportional(12.0), MUTED);
    let hint = "Click, Enter: HEX  ·  Shift: RGB";
    p.text(r.center_bottom() - vec2(0.0, 7.0), Align2::CENTER_BOTTOM, hint, FontId::proportional(11.5), MUTED);
}

/// `outer` without `hole`.
fn around(outer: Rect, hole: Rect) -> [Rect; 4] {
    let (o, h) = (outer, hole);
    [
        Rect::from_min_max(o.min, pos2(o.max.x, h.min.y)),
        Rect::from_min_max(pos2(o.min.x, h.max.y), o.max),
        Rect::from_min_max(pos2(o.min.x, h.min.y), pos2(h.min.x, h.max.y)),
        Rect::from_min_max(pos2(h.max.x, h.min.y), pos2(o.max.x, h.max.y)),
    ]
}

fn note(p: &Painter, at: Pos2, align: Align2, text: &str) {
    let text = p.layout_no_wrap(text.into(), FontId::proportional(14.0), INK);
    let pad = vec2(10.0, 6.0);
    let r = align.anchor_size(at, text.size() + pad * 2.0);
    p.rect_filled(r, 8.0, Color32::WHITE);
    p.galley(r.min + pad, text, INK);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keys on a small screen of one color. The result is what was chosen.
    fn choose(keys: &[(Key, egui::Modifiers)], color: bool) -> (Option<[usize; 4]>, Option<String>) {
        let capture = Capture::plain([0, 0, 300, 200], [255, 8, 0]);
        let at = Some(pos2(150.0, 100.0));
        let mut p = Picker { capture, hwnd: 0, tiles: vec![], color, from: None, at, mouse: None, done: false };
        let ctx = egui::Context::default();
        let mut out = (None, None);
        for &(key, modifiers) in keys {
            // Whoever is at this computer may be moving the mouse.
            p.mouse = None;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 200.0))),
                modifiers,
                events: vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }],
                ..Default::default()
            };
            let _ = ctx.run(input, |c| {
                egui::CentralPanel::default().frame(egui::Frame::none()).show(c, |ui| {
                    if color {
                        out.1 = p.pick_color(ui);
                    } else {
                        out.0 = p.pick(ui);
                    }
                });
            });
        }
        out
    }

    #[test]
    fn chooses_with_the_keyboard_only() {
        let (none, shift, ctrl) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT, egui::Modifiers::CTRL | egui::Modifiers::COMMAND);
        let area = [
            (Key::ArrowLeft, shift),
            (Key::ArrowUp, none),
            (Key::Space, none),
            (Key::ArrowRight, shift),
            (Key::ArrowDown, none),
            (Key::ArrowDown, ctrl),
            (Key::Enter, none),
        ];
        assert_eq!(choose(&area, false).0, Some([50, 90, 100, 11]));
        assert_eq!(choose(&area[..6], false).0, None, "not before Enter");
        assert_eq!(choose(&[(Key::ArrowLeft, none), (Key::Enter, none)], true).1.as_deref(), Some("#FF0800"));
        assert_eq!(choose(&[(Key::Enter, shift)], true).1.as_deref(), Some("rgb(255, 8, 0)"));
    }

    #[test]
    fn writes_colors() {
        assert_eq!(hex([255, 8, 0]), "#FF0800");
        assert_eq!(rgb([255, 8, 0]), "rgb(255, 8, 0)");
    }
}
