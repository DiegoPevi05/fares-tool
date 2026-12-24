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

/// Shorter drags count as a click. In pixels.
const MIN_DRAG: f32 = 6.0;

/// With `color`, copy the color of one pixel instead.
pub fn run(color: bool) -> eframe::Result<()> {
    // Before any window of ours exists, so none is in the picture.
    let Some(capture) = platform::capture_screens() else {
        report("Could not take a picture of the screen.");
        return Ok(());
    };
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
            Ok(Box::new(Picker { capture, hwnd, tiles, color, from: None, done: false }))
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
        let pointer = pointer.map(|p| screen.clamp(p));
        if pressed && resp.contains_pointer() {
            self.from = pointer;
        }
        let monitor = platform::monitor_at_cursor().map(|[l, t, r, b]| {
            let [x, y, ..] = self.capture.area;
            Rect::from_min_max(pos2((l - x) as f32, (t - y) as f32), pos2((r - x) as f32, (b - y) as f32))
                .intersect(screen)
        });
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
                    note(p, at, Align2::CENTER_CENTER, "Drag to select  ·  Click for the whole screen  ·  Esc to cancel");
                }
            }
        }
        if !released {
            return None;
        }
        self.from.take()?;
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
        let at = at?;
        let pixel = [(at.x * scale).floor() as i32, (at.y * scale).floor() as i32];
        let color = self.capture.color(pixel[0], pixel[1])?;
        let monitor = platform::monitor_at_cursor().map_or(ui.max_rect(), |[l, t, r, b]| {
            let [x, y, ..] = self.capture.area;
            Rect::from_min_max(pos2((l - x) as f32, (t - y) as f32), pos2((r - x) as f32, (b - y) as f32)) / scale
        });
        magnifier(p, at, monitor, pixel, color, |x, y| self.capture.color(x, y));
        if pressed {
            self.from = Some(at);
        }
        (released && self.from.take().is_some()).then(|| if shift { rgb(color) } else { hex(color) })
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
    let hint = "Click HEX  ·  Shift RGB";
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

    #[test]
    fn writes_colors() {
        assert_eq!(hex([255, 8, 0]), "#FF0800");
        assert_eq!(rgb([255, 8, 0]), "rgb(255, 8, 0)");
    }
}
