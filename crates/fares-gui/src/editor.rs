//! Image editor: a frameless window with just the image. Crop and resize by
//! dragging handles; clicking a corner opens exact values and the file format.

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, pos2, vec2, Align2, Area, Color32, ColorImage, CursorIcon, DragValue, FontId, Id, Key,
    Modifiers, Order, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Ui,
    Vec2, ViewportCommand,
};
use tool_image::{unused_output, ImageConverter, ImageFormat};

use crate::copy_path::{self, CopyPath};
use crate::draw::{self, Marks};
use crate::geometry::{drag_crop, drag_resize, fit_ratio, match_ratio, Grab, PixelRect};
use crate::radial::{Action, Outcome, RadialMenu, Ring, DISC};
use crate::theme::{self, circle_shadow, shadow, INK, SURFACE};
use crate::window::{self, arrow, choose_output, cycle, number, pill, same_file, Toast, BAR, MARGIN};
use crate::Tool;

const MAX_PIXELS: u32 = 16384;
const HANDLE_REACH: f32 = 14.0;

const CORNERS: [(i8, i8); 4] = [(-1, -1), (1, -1), (1, 1), (-1, 1)];
const EDGES: [(i8, i8); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

const RATIOS: [(&str, Option<(u32, u32)>); 7] = [
    ("Free", None),
    ("1:1", Some((1, 1))),
    ("16:9", Some((16, 9))),
    ("9:16", Some((9, 16))),
    ("4:3", Some((4, 3))),
    ("3:4", Some((3, 4))),
    ("3:2", Some((3, 2))),
];

/// With `temp`, `file` is a screenshot that is deleted when the editor closes.
pub fn run(file: Option<PathBuf>, tool: Option<Tool>, temp: bool) -> eframe::Result<()> {
    eframe::run_native(
        "Fares",
        window::options(),
        Box::new(move |cc| {
            window::soften(cc);
            let temp = file.clone().filter(|_| temp);
            let mut editor = Editor::new(&cc.egui_ctx, file, tool);
            editor.temp = temp;
            Ok(Box::new(editor))
        }),
    )
}

struct Loaded {
    path: PathBuf,
    size: [u32; 2],
    source_format: ImageFormat,
    texture: TextureHandle,
}

struct Drag {
    grab: Grab,
    from: Pos2,
    crop: PixelRect,
    size: [u32; 2],
    /// Screen pixels per image pixel, frozen so the image does not refit mid-drag.
    scale: f32,
}

/// Exact-values box, opened by clicking a corner.
struct Popup {
    pos: Pos2,
    pivot: Align2,
    /// Opened with the keyboard: start typing in the first field.
    type_now: bool,
}

struct Editor {
    loaded: Option<Loaded>,
    tool: Tool,
    menu: Option<RadialMenu>,
    /// Where the ring was opened; None = centered
    menu_pos: Option<Pos2>,
    crop: PixelRect,
    ratio: Option<(u32, u32)>,
    size: [u32; 2],
    keep_ratio: bool,
    format: ImageFormat,
    drag: Option<Drag>,
    popup: Option<Popup>,
    toast: Toast,
    window_fitted: bool,
    /// Enter was pressed: open the "Save as" window after this frame.
    ask_where: bool,
    /// E was pressed: open the exact values when the corners are known.
    ask_values: bool,
    marks: Marks,
    /// Unsaved screenshot, deleted at the end.
    temp: Option<PathBuf>,
    copy_path: CopyPath,
    /// Instead of the clipboard of whoever runs the tests
    #[cfg(test)]
    copied: Option<String>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        if let Some(file) = &self.temp {
            let _ = std::fs::remove_file(file);
        }
    }
}

impl Editor {
    fn new(ctx: &egui::Context, file: Option<PathBuf>, tool: Option<Tool>) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.set_visuals(theme::visuals());

        let mut app = Self {
            loaded: None,
            tool: tool.unwrap_or(Tool::Crop),
            menu: None,
            menu_pos: None,
            crop: PixelRect { x: 0, y: 0, w: 1, h: 1 },
            ratio: None,
            size: [1, 1],
            keep_ratio: true,
            format: ImageFormat::Png,
            drag: None,
            popup: None,
            toast: Toast::default(),
            window_fitted: false,
            ask_where: false,
            ask_values: false,
            marks: Marks::new(),
            temp: None,
            copy_path: CopyPath::load(),
            #[cfg(test)]
            copied: None,
        };
        if let Some(path) = file {
            if app.load(ctx, path) {
                if tool.is_none() {
                    app.menu = Some(RadialMenu::in_window(Ring::Edit, 0.0, true));
                }
                let first = match app.tool {
                    Tool::Draw => "Drag to draw",
                    _ => "Click a corner for exact values",
                };
                app.say(ctx, true, format!("{first}  ·  Right-click for tools  ·  F1 for keys"));
            }
        }
        app
    }

    fn say(&mut self, ctx: &egui::Context, ok: bool, text: impl Into<String>) {
        self.toast.say(ctx, ok, text);
    }

    fn load(&mut self, ctx: &egui::Context, path: PathBuf) -> bool {
        let format = path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(|e| e.parse::<ImageFormat>().ok());
        let Some(source_format) = format else {
            self.say(ctx, false, "Not a supported image (png, jpg, webp, bmp, gif, tiff)");
            return false;
        };
        let max_side = ctx.input(|i| i.max_texture_side).min(4096) as u32;
        match ImageConverter::load_preview(&path, max_side) {
            Ok(p) => {
                let pixels = ColorImage::from_rgba_unmultiplied(p.preview_size, &p.rgba);
                let texture = ctx.load_texture("image", pixels, TextureOptions::LINEAR);
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                ctx.send_viewport_cmd(ViewportCommand::Title(name));
                self.loaded = Some(Loaded { path, size: [p.width, p.height], source_format, texture });
                self.marks.reset([p.width, p.height]);
                self.start(self.tool);
                true
            }
            Err(e) => {
                self.say(ctx, false, e.to_string());
                false
            }
        }
    }

    /// Switch to `tool` with fresh settings for the current image. Drawings stay.
    fn start(&mut self, tool: Tool) {
        let Some(l) = &self.loaded else { return };
        self.tool = tool;
        self.crop = PixelRect { x: 0, y: 0, w: l.size[0], h: l.size[1] };
        self.size = l.size;
        self.ratio = None;
        self.keep_ratio = true;
        self.drag = None;
        self.popup = None;
        self.marks.deselect();
        self.format = match (tool, l.source_format) {
            (Tool::Convert, ImageFormat::Png) => ImageFormat::Jpeg,
            (Tool::Convert, _) => ImageFormat::Png,
            (_, own) => own,
        };
    }

    /// A free name next to the current image, or in the Screenshots folder.
    fn suggested_output(&self) -> Option<PathBuf> {
        let l = self.loaded.as_ref()?;
        let suffix = match self.tool {
            Tool::Crop => "cropped",
            Tool::Resize => "resized",
            Tool::Convert => "converted",
            Tool::Draw => "marked",
        };
        #[cfg(windows)]
        if self.temp.as_ref() == Some(&l.path) {
            let dir = crate::platform::screenshots_dir()?;
            let path = dir.join(l.path.file_name()?).with_extension(self.format.extension());
            return Some(if path.exists() { unused_output(&path, suffix, self.format) } else { path });
        }
        Some(unused_output(&l.path, suffix, self.format))
    }

    /// Save to the place and name chosen in the "Save as" window, then close
    /// the editor. The file extension decides the format.
    fn save_as(&mut self, ctx: &egui::Context, chosen: PathBuf) {
        let Some(l) = &self.loaded else { return };
        if same_file(&chosen, &l.path) {
            self.say(ctx, false, "That is the open image. Choose another name.");
            return;
        }
        let typed = chosen.extension().and_then(|e| e.to_str()).and_then(|e| e.parse().ok());
        let out = match typed {
            Some(format) => {
                self.format = format;
                chosen
            }
            None => {
                let mut name = chosen.into_os_string();
                name.push(format!(".{}", self.format.extension()));
                let out = PathBuf::from(name);
                // The window only asked about replacing the name without extension.
                if out.exists() {
                    self.say(ctx, false, "That file already exists. Choose another name.");
                    return;
                }
                out
            }
        };
        if let Some(path) = self.save(ctx, out) {
            match self.copy(self.copy_path, &path) {
                Err(e) => self.say(ctx, false, format!("Saved, but: {e}")),
                Ok(_) => ctx.send_viewport_cmd(ViewportCommand::Close),
            }
        }
    }

    /// Copy the path of `file`. Returns the copied text, if any.
    fn copy(&mut self, what: CopyPath, file: &Path) -> Result<Option<String>, String> {
        let Some(text) = what.text(file) else { return Ok(None) };
        #[cfg(test)]
        {
            self.copied = Some(text.clone());
        }
        #[cfg(not(test))]
        copy_path::put(&text)?;
        Ok(Some(text))
    }

    /// Copy where the open image is.
    fn copy_now(&mut self, ctx: &egui::Context, what: CopyPath) {
        let Some(path) = self.loaded.as_ref().map(|l| l.path.clone()) else { return };
        if self.temp.as_ref() == Some(&path) {
            return self.say(ctx, false, "Save the screenshot first, then it has a path.");
        }
        match self.copy(what, &path) {
            Ok(text) => self.say(ctx, true, format!("Copied  {}", text.unwrap_or_default())),
            Err(e) => self.say(ctx, false, e),
        }
    }

    fn remember_copy_path(&mut self, ctx: &egui::Context) {
        if let Err(e) = self.copy_path.save() {
            self.say(ctx, false, format!("Cannot remember this choice: {e}"));
        }
    }

    /// Returns the file written; errors are shown to the user.
    fn save(&mut self, ctx: &egui::Context, out: PathBuf) -> Option<PathBuf> {
        let l = self.loaded.as_ref()?;
        let (converter, c, marks) = (ImageConverter::new(), self.crop, self.marks.list());
        let apply = |input: &Path| match self.tool {
            Tool::Crop => converter.crop(input, c.x, c.y, c.w, c.h, Some(&out)),
            Tool::Resize => {
                let [w, h] = self.size;
                converter.resize(input, Some(w), Some(h), true, Some(&out))
            }
            Tool::Convert => converter.convert(input, self.format, Some(&out)),
            Tool::Draw => converter.annotate(input, marks, &out),
        };
        let result = if self.tool == Tool::Draw || marks.is_empty() {
            apply(&l.path)
        } else {
            // Drawn before switching to another tool: paint first.
            let name = format!("fares-marked-{}.png", std::process::id());
            let painted = std::env::temp_dir().join(name);
            let result = converter.annotate(&l.path, marks, &painted).and_then(|p| apply(&p));
            let _ = std::fs::remove_file(&painted);
            result
        };
        match result {
            Ok(path) => Some(path),
            Err(e) => {
                self.say(ctx, false, e.to_string());
                None
            }
        }
    }
}

impl eframe::App for Editor {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        window::clear_color()
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.frame(ctx);
        if std::mem::take(&mut self.ask_where) {
            let chosen = self.suggested_output().and_then(|p| {
                // The first type is the preselected one.
                let others = ImageFormat::ALL.into_iter().filter(|&f| f != self.format);
                let types: Vec<_> = std::iter::once(self.format).chain(others).map(|f| (f.label(), f.extension())).collect();
                choose_output(frame, &p, &types)
            });
            if let Some(path) = chosen {
                self.save_as(ctx, path);
            }
            ctx.request_repaint();
        }
    }
}

impl Editor {
    fn frame(&mut self, ctx: &egui::Context) {
        if window::escape(ctx, false) && self.menu.take().is_none() && self.popup.take().is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if let (false, Some(l)) = (self.window_fitted, &self.loaded) {
            let panel = if self.tool == Tool::Draw { draw::PANEL } else { 0.0 };
            self.window_fitted = window::fit(ctx, l.size, panel);
        }
        // While a number is being typed, Enter only confirms that number.
        let (mut enter, mut save) = (false, false);
        if self.menu.is_none() && self.loaded.is_some() {
            for (key, m) in window::pressed(ctx) {
                match key {
                    Key::Enter => enter = true,
                    Key::S if m.command => save = true,
                    _ => self.key(ctx, key, m),
                }
            }
            // The system's Ctrl+C arrives as this instead of as a key.
            if !ctx.wants_keyboard_input() && ctx.input(|i| i.events.contains(&egui::Event::Copy)) {
                let full = ctx.input(|i| i.modifiers.shift);
                self.copy_now(ctx, if full { CopyPath::Full } else { CopyPath::Relative });
            }
        }

        if let Some(path) = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone())) {
            self.menu = None;
            self.load(ctx, path);
        }

        egui::CentralPanel::default()
            .frame(window::surface(ctx))
            .show(ctx, |ui| {
                let whole = ui.max_rect();
                let mut canvas = whole;
                canvas.min.y += BAR;
                self.canvas(ui, canvas);
                if let Some(menu) = &mut self.menu {
                    ui.painter().rect_filled(canvas, window::corners(ctx, false, true), Color32::from_white_alpha(170));
                    // MIN_SIZE guarantees the ring fits.
                    let center = canvas.shrink(DISC).clamp(self.menu_pos.unwrap_or(canvas.center()));
                    match menu.show(ui, center) {
                        Outcome::Chosen(Action::Tool(tool)) => {
                            self.menu = None;
                            self.start(tool);
                        }
                        Outcome::Dismissed => self.menu = None,
                        _ => {}
                    }
                }
                window::chrome(ui, whole);
            });

        if self.menu.is_none() && self.loaded.is_some() {
            self.show_popup(ctx);
            if copy_path::choice(ctx, &mut self.copy_path) {
                self.remember_copy_path(ctx);
            }
            if self.show_save_button(ctx) || save {
                let saved = self.suggested_output().and_then(|out| self.save(ctx, out));
                // Continue on the result, so crop + resize can be chained.
                if let Some(path) = saved {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let copied = self.copy(self.copy_path, &path);
                    let folder = path.parent().unwrap_or(&path).display().to_string();
                    if self.load(ctx, path) {
                        match copied {
                            Ok(None) => self.say(ctx, true, format!("Saved {name}\nin {folder}")),
                            Ok(Some(text)) => self.say(ctx, true, format!("Saved {name}\nin {folder}\n\nCopied  {text}")),
                            Err(e) => self.say(ctx, false, format!("Saved {name}, but: {e}")),
                        }
                    }
                }
            } else if enter {
                self.ask_where = true;
            }
        }
        // Never cover what the user is working on.
        let busy = self.popup.is_some() || self.drag.is_some() || self.marks.dragging();
        self.toast.show(ctx, busy);
        window::help(ctx, self.help());
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        match self.tool {
            Tool::Crop => &[
                ("Shift + arrows", "Size of the area"),
                ("Arrows", "Move it"),
                ("+ Ctrl", "By one pixel"),
                ("R", "Next ratio (Shift: previous)"),
                ("E", "Type exact values"),
                ("F", "Next format"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
                ("Y", "Path to copy after saving"),
                ("Ctrl + C", "Copy the path now (Shift: full)"),
            ],
            Tool::Resize => &[
                ("Arrows", "Larger or smaller"),
                ("+ Ctrl", "By one pixel"),
                ("P", "Keep the proportions or not"),
                ("E", "Type exact values"),
                ("F", "Next format"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
                ("Y", "Path to copy after saving"),
                ("Ctrl + C", "Copy the path now (Shift: full)"),
            ],
            Tool::Convert => &[
                ("Left, Right", "Format"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
                ("Y", "Path to copy after saving"),
                ("Ctrl + C", "Copy the path now (Shift: full)"),
            ],
            Tool::Draw => &[
                ("1  2  3", "Rectangle, circle, arrow"),
                ("Space", "Put it in the middle"),
                ("Arrows", "Move it"),
                ("Shift + arrows", "Size, or tip of the arrow"),
                ("+ Ctrl", "By one pixel"),
                ("N", "Select the next one"),
                ("C  W  B", "Color, width, filled or not"),
                ("Del, Ctrl + Z", "Delete, undo"),
                ("F", "Next format"),
                ("T", "Other tools"),
                ("Ctrl + S", "Save next to the original"),
                ("Enter", "Save as, and close"),
                ("Y", "Path to copy after saving"),
                ("Ctrl + C", "Copy the path now (Shift: full)"),
            ],
        }
    }

    /// Everything the mouse can do.
    fn key(&mut self, ctx: &egui::Context, key: Key, m: Modifiers) {
        let Some(size) = self.loaded.as_ref().map(|l| l.size) else { return };
        let now = ctx.input(|i| i.time);
        match key {
            Key::T => {
                self.popup = None;
                self.menu_pos = None;
                self.menu = Some(RadialMenu::in_window(Ring::Edit, now, true));
                return;
            }
            Key::Y => {
                self.copy_path = cycle(&CopyPath::ALL, self.copy_path, m.shift);
                return self.remember_copy_path(ctx);
            }
            Key::F => return self.format = cycle(&ImageFormat::ALL, self.format, m.shift),
            _ => {}
        }
        let way = arrow(key);
        let step = |side: u32| if m.command { 1 } else { (side / 50).max(1) } as i64;
        match self.tool {
            Tool::Crop => {
                if let Some([x, y]) = way {
                    let (x, y) = (x as i64 * step(size[0]), y as i64 * step(size[1]));
                    self.move_crop(ctx, x, y, m.shift);
                } else if key == Key::R {
                    self.set_ratio(cycle(&RATIOS.map(|r| r.1), self.ratio, m.shift));
                }
            }
            Tool::Resize => {
                if let Some([x, y]) = way {
                    let i = usize::from(y != 0);
                    let new = self.size[i] as i64 + (x + y) as i64 * step(self.size[i]);
                    self.size[i] = new.clamp(1, MAX_PIXELS as i64) as u32;
                    if self.keep_ratio {
                        self.size[1 - i] = scaled(self.size[i], size[1 - i], size[i]);
                    }
                } else if key == Key::P {
                    self.keep_ratio = !self.keep_ratio;
                    if self.keep_ratio {
                        self.size[1] = scaled(self.size[0], size[1], size[0]);
                    }
                    let text = if self.keep_ratio { "Proportions are kept" } else { "Width and height are separate" };
                    self.say(ctx, true, text);
                }
            }
            Tool::Convert => match way {
                Some([x, 0]) => self.format = cycle(&ImageFormat::ALL, self.format, x < 0),
                _ => return,
            },
            Tool::Draw => return self.marks.key(key, m, now),
        }
        if key == Key::E && self.tool != Tool::Convert {
            self.ask_values = true;
        }
    }

    /// Move the area to keep, or with `resize` its lower right corner.
    fn move_crop(&mut self, ctx: &egui::Context, x: i64, y: i64, resize: bool) {
        let Some([iw, ih]) = self.loaded.as_ref().map(|l| l.size) else { return };
        let add = |v: u32, by: i64, min: u32, max: u32| (v as i64 + by).clamp(min as i64, max as i64) as u32;
        let c = &mut self.crop;
        if !resize {
            if [c.w, c.h] == [iw, ih] {
                return self.say(ctx, true, "Shift + arrows make the area smaller first");
            }
            (c.x, c.y) = (add(c.x, x, 0, iw - c.w), add(c.y, y, 0, ih - c.h));
        } else if let Some(r) = self.ratio {
            (c.w, c.h) = (add(c.w, x, 1, iw), add(c.h, y, 1, ih));
            *c = match_ratio(*c, r, x != 0, [iw, ih]);
        } else {
            (c.w, c.h) = (add(c.w, x, 1, iw - c.x), add(c.h, y, 1, ih - c.y));
        }
    }

    fn set_ratio(&mut self, ratio: Option<(u32, u32)>) {
        self.ratio = ratio;
        if let Some(r) = ratio {
            self.crop = fit_ratio(self.crop, r);
        }
    }

    /// Draw the image and handle dragging, corner clicks and right-click.
    fn canvas(&mut self, ui: &mut Ui, canvas: Rect) {
        let Some(l) = &self.loaded else {
            ui.painter().text(
                canvas.center(),
                Align2::CENTER_CENTER,
                "Drop an image here",
                FontId::proportional(16.0),
                Color32::GRAY,
            );
            return;
        };
        let original = vec2(l.size[0] as f32, l.size[1] as f32);
        let texture = l.texture.id();
        let mut area = canvas.shrink(MARGIN);
        if self.tool == Tool::Draw {
            area.max.y -= draw::PANEL;
        }
        // Small images are enlarged a little so their handles stay usable.
        let limit = (240.0 / original.max_elem()).max(1.0 / ui.ctx().pixels_per_point());
        let fit = |s: Vec2| (area.width() / s.x).min(area.height() / s.y).min(limit);

        // When resizing, the picture shows the new size at the original's
        // scale, until it outgrows the window.
        let shown = match self.tool {
            Tool::Resize => vec2(self.size[0] as f32, self.size[1] as f32),
            _ => original,
        };
        let scale = self.drag.as_ref().map_or(fit(original).min(fit(shown)), |d| d.scale);
        let image = Rect::from_center_size(area.center(), shown * scale);
        let selection = match self.tool {
            Tool::Crop => Rect::from_min_size(
                image.min + vec2(self.crop.x as f32, self.crop.y as f32) * scale,
                vec2(self.crop.w as f32, self.crop.h as f32) * scale,
            ),
            _ => image,
        };

        let painter = ui.painter().with_clip_rect(canvas);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        painter.add(shadow(16.0, 0.35).as_shape(image, 0.0));
        painter.image(texture, image, uv, Color32::WHITE);
        let image_painter = painter.with_clip_rect(image.intersect(canvas));
        self.marks.paint(&image_painter, image, image.size() / original);
        if self.menu.is_some() {
            return;
        }

        let resp = ui.interact(canvas, Id::new("canvas"), window::CLICK_AND_DRAG);
        let handles = self.handles();
        let handle_at = |p: Pos2| {
            handles
                .iter()
                .copied()
                .find(|&h| handle_pos(selection, h).distance(p) <= HANDLE_REACH)
        };
        let whole = [self.crop.w as f32, self.crop.h as f32] == [original.x, original.y];
        let tool = self.tool;
        let grab_at = |p: Pos2| match (handle_at(p), tool) {
            (Some(h), Tool::Crop | Tool::Resize) => Some(Grab::Handle(h.0, h.1)),
            (None, Tool::Crop) if image.contains(p) => {
                Some(if selection.contains(p) && !whole { Grab::Move } else { Grab::New })
            }
            _ => None,
        };

        if resp.secondary_clicked() {
            self.popup = None;
            self.menu_pos = resp.interact_pointer_pos();
            self.menu = Some(RadialMenu::in_window(Ring::Edit, ui.input(|i| i.time), false));
            return;
        }
        if self.tool == Tool::Draw {
            self.marks.interact(ui, &resp, image, scale);
            self.marks.paint_selection(&painter, image, scale);
            return;
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(from) = ui.input(|i| i.pointer.press_origin()) {
                self.drag = grab_at(from)
                    .map(|grab| Drag { grab, from, crop: self.crop, size: self.size, scale });
                self.popup = None;
            }
        }
        if let (Some(d), Some(to)) = (&self.drag, resp.interact_pointer_pos()) {
            match self.tool {
                Tool::Crop => {
                    let px = |p: Pos2| ((p - image.min) / d.scale).to_pos2();
                    self.crop = drag_crop(d.crop, d.grab, px(d.from), px(to), original, self.ratio);
                }
                Tool::Resize => {
                    if let Grab::Handle(sx, sy) = d.grab {
                        let delta = (to - d.from) / d.scale;
                        self.size = drag_resize(d.size, (sx, sy), delta, self.keep_ratio, MAX_PIXELS);
                    }
                }
                Tool::Convert | Tool::Draw => {}
            }
        }
        if resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
        if resp.clicked() {
            let corner = resp
                .interact_pointer_pos()
                .and_then(handle_at)
                .filter(|h| CORNERS.contains(h));
            self.popup = corner.map(|h| popup_at(selection, h, false));
        }
        if std::mem::take(&mut self.ask_values) {
            self.popup = Some(popup_at(selection, (-1, -1), true));
        }
        let grab = self.drag.as_ref().map(|d| d.grab);
        if let Some(grab) = grab.or_else(|| resp.hover_pos().and_then(grab_at)) {
            ui.ctx().set_cursor_icon(cursor(grab));
        }

        if self.tool == Tool::Crop {
            let shade = Color32::from_white_alpha(175);
            let (i, s) = (image, selection);
            for r in [
                Rect::from_min_max(i.min, pos2(i.max.x, s.min.y)),
                Rect::from_min_max(pos2(i.min.x, s.max.y), i.max),
                Rect::from_min_max(pos2(i.min.x, s.min.y), pos2(s.min.x, s.max.y)),
                Rect::from_min_max(pos2(s.max.x, s.min.y), pos2(i.max.x, s.max.y)),
            ] {
                painter.rect_filled(r, 0.0, shade);
            }
            if self.drag.is_some() {
                let line = Stroke::new(1.0_f32, Color32::from_white_alpha(80));
                for t in [1.0 / 3.0, 2.0 / 3.0] {
                    painter.vline(s.left() + s.width() * t, s.y_range(), line);
                    painter.hline(s.x_range(), s.top() + s.height() * t, line);
                }
            }
        }
        // Black next to white stays visible on any picture.
        painter.rect_stroke(selection.expand(1.0), 0.0, Stroke::new(1.0_f32, INK));
        painter.rect_stroke(selection, 0.0, Stroke::new(1.0_f32, SURFACE));
        let hot = resp.hover_pos().and_then(handle_at);
        for h in handles {
            let radius = if hot == Some(h) { 8.0 } else if CORNERS.contains(&h) { 6.0 } else { 4.0 };
            circle_shadow(&painter, handle_pos(selection, h), radius, 8.0, 0.6);
            painter.circle_filled(handle_pos(selection, h), radius, SURFACE);
        }
    }

    /// Edges change one side only, so they are hidden while the ratio is fixed.
    fn handles(&self) -> Vec<(i8, i8)> {
        let edges = match self.tool {
            Tool::Crop => self.ratio.is_none(),
            Tool::Resize => true,
            Tool::Convert => false,
            Tool::Draw => return vec![],
        };
        CORNERS.into_iter().chain(EDGES.into_iter().filter(|_| edges)).collect()
    }

    fn show_popup(&mut self, ctx: &egui::Context) {
        let (Some(popup), Some(l)) = (&mut self.popup, &self.loaded) else { return };
        let type_now = std::mem::take(&mut popup.type_now);
        let [iw, ih] = l.size;
        Area::new(Id::new("values"))
            .sense(window::CLICK)
            .order(Order::Foreground)
            .pivot(popup.pivot)
            .fixed_pos(popup.pos)
            .show(ctx, |ui| {
                theme::panel().show(ui, |ui| {
                    ui.set_max_width(250.0);
                    match self.tool {
                        Tool::Crop => self.crop_fields(ui, iw, ih, type_now),
                        Tool::Resize => self.resize_fields(ui, iw, ih, type_now),
                        Tool::Convert | Tool::Draw => {}
                    }
                    ui.horizontal_wrapped(|ui| {
                        for f in ImageFormat::ALL {
                            ui.selectable_value(&mut self.format, f, f.label());
                        }
                    });
                });
            });
    }

    fn crop_fields(&mut self, ui: &mut Ui, iw: u32, ih: u32, type_now: bool) {
        let ratio = self.ratio;
        let c = &mut self.crop;
        egui::Grid::new("crop").num_columns(4).show(ui, |ui| {
            ui.label("X");
            // With a ratio, moving must not squeeze the size.
            let (max_x, max_y) = if ratio.is_some() { (iw - c.w, ih - c.h) } else { (iw - 1, ih - 1) };
            number(ui, DragValue::new(&mut c.x).range(0..=max_x), false);
            ui.label("Y");
            number(ui, DragValue::new(&mut c.y).range(0..=max_y), false);
            ui.end_row();
            c.w = c.w.min(iw - c.x);
            c.h = c.h.min(ih - c.y);
            // With a ratio, the area moves to make room for a larger size.
            let (max_w, max_h) = if ratio.is_some() { (iw, ih) } else { (iw - c.x, ih - c.y) };
            ui.label("Width");
            let w = number(ui, DragValue::new(&mut c.w).range(1..=max_w), type_now).changed();
            ui.label("Height");
            let h = number(ui, DragValue::new(&mut c.h).range(1..=max_h), false).changed();
            ui.end_row();
            if let (Some(r), true) = (ratio, w || h) {
                *c = match_ratio(*c, r, w, [iw, ih]);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (label, ratio) in RATIOS {
                if ui.selectable_label(self.ratio == ratio, label).clicked() {
                    self.set_ratio(ratio);
                }
            }
        });
        ui.separator();
    }

    fn resize_fields(&mut self, ui: &mut Ui, iw: u32, ih: u32, type_now: bool) {
        ui.horizontal(|ui| {
            let [w, h] = &mut self.size;
            ui.label("Width");
            if number(ui, DragValue::new(w).range(1..=MAX_PIXELS), type_now).changed() && self.keep_ratio {
                *h = scaled(*w, ih, iw);
            }
            ui.label("Height");
            if number(ui, DragValue::new(h).range(1..=MAX_PIXELS), false).changed() && self.keep_ratio {
                *w = scaled(*h, iw, ih);
            }
        });
        ui.horizontal(|ui| {
            for percent in [25, 50, 100, 200] {
                if ui.button(format!("{percent}%")).clicked() {
                    self.size = [scaled(iw, percent, 100), scaled(ih, percent, 100)];
                }
            }
        });
        if ui.checkbox(&mut self.keep_ratio, "Keep proportions").changed() && self.keep_ratio {
            self.size[1] = scaled(self.size[0], ih, iw);
        }
        ui.separator();
    }

    /// The only permanent control: what will be saved, and the button to do it.
    /// Returns true when clicked.
    fn show_save_button(&mut self, ctx: &egui::Context) -> bool {
        let format = self.format.label();
        let text = match self.tool {
            Tool::Crop => format!("Crop  {} × {}  {format}", self.crop.w, self.crop.h),
            Tool::Resize => format!("Resize  {} × {}  {format}", self.size[0], self.size[1]),
            Tool::Convert => format!("Convert to {format}"),
            Tool::Draw => format!("Save  {format}"),
        };
        // Out of the way while dragging.
        if self.drag.is_some() || self.marks.dragging() {
            return false;
        }
        Area::new(Id::new("save"))
            .sense(window::CLICK)
            .order(Order::Middle)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -MARGIN - 14.0))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    if self.tool == Tool::Draw {
                        self.marks.panel(ui);
                        ui.add_space(8.0);
                    }
                    if self.tool == Tool::Convert && self.popup.is_none() {
                        theme::panel().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for f in ImageFormat::ALL {
                                    ui.selectable_value(&mut self.format, f, f.label());
                                }
                            });
                        });
                        ui.add_space(6.0);
                    }
                    pill(ui, &text)
                })
                .inner
            })
            .inner
    }
}

fn popup_at(selection: Rect, h: (i8, i8), type_now: bool) -> Popup {
    let inward = vec2(-h.0 as f32, -h.1 as f32) * 16.0;
    Popup { pos: handle_pos(selection, h) + inward, pivot: pivot(h), type_now }
}

fn scaled(v: u32, num: u32, den: u32) -> u32 {
    let v = (v as f64 * num as f64 / den as f64).round() as u32;
    v.clamp(1, MAX_PIXELS)
}

fn handle_pos(r: Rect, (sx, sy): (i8, i8)) -> Pos2 {
    r.center() + vec2(sx as f32 * r.width(), sy as f32 * r.height()) / 2.0
}

/// Grow the popup from the clicked corner towards the inside of the image.
fn pivot(corner: (i8, i8)) -> Align2 {
    match corner {
        (-1, -1) => Align2::LEFT_TOP,
        (1, -1) => Align2::RIGHT_TOP,
        (1, 1) => Align2::RIGHT_BOTTOM,
        _ => Align2::LEFT_BOTTOM,
    }
}

fn cursor(grab: Grab) -> CursorIcon {
    match grab {
        Grab::Handle(0, _) => CursorIcon::ResizeVertical,
        Grab::Handle(_, 0) => CursorIcon::ResizeHorizontal,
        Grab::Handle(a, b) if a == b => CursorIcon::ResizeNwSe,
        Grab::Handle(..) => CursorIcon::ResizeNeSw,
        Grab::Move => CursorIcon::Move,
        Grab::New => CursorIcon::Crosshair,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, Modifiers, PointerButton, RawInput, ViewportId};
    use tool_image::MarkShape;

    const WINDOW: Vec2 = vec2(543.0, 918.0);

    /// Runs the editor without a window, on a copy of a test image, feeding
    /// it the same events a real mouse and keyboard produce.
    struct Driver {
        ctx: egui::Context,
        editor: Editor,
        dir: PathBuf,
        time: f64,
        commands: Vec<ViewportCommand>,
    }

    impl Driver {
        fn new(name: &str, tool: Tool) -> Self {
            let dir = std::env::temp_dir().join(format!("fares-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("a.png");
            let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/diego_vertical_video_sc.png");
            std::fs::copy(source, &file).unwrap();
            let ctx = egui::Context::default();
            let editor = Editor::new(&ctx, Some(file), Some(tool));
            let mut d = Self { ctx, editor, dir, time: 0.0, commands: vec![] };
            assert_eq!(d.editor.loaded.as_ref().unwrap().size, [780, 1312]);
            d.settle();
            d
        }

        fn send(&mut self, events: Vec<Event>) {
            self.time += 0.05;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let editor = &mut self.editor;
            let out = self.ctx.run(input, |ctx| editor.frame(ctx));
            self.commands.extend(out.viewport_output[&ViewportId::ROOT].commands.clone());
        }

        fn settle(&mut self) {
            for _ in 0..10 {
                self.send(vec![]);
            }
        }

        fn button(&mut self, pos: Pos2, button: PointerButton, pressed: bool) {
            self.send(vec![Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }]);
        }

        fn click_with(&mut self, pos: Pos2, button: PointerButton) {
            self.send(vec![Event::PointerMoved(pos)]);
            self.button(pos, button, true);
            self.button(pos, button, false);
            self.settle();
        }

        fn click(&mut self, pos: Pos2) {
            self.click_with(pos, PointerButton::Primary);
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.send(vec![Event::PointerMoved(from)]);
            self.button(from, PointerButton::Primary, true);
            for i in 1..=5 {
                self.send(vec![Event::PointerMoved(from + (to - from) * (i as f32 / 5.0))]);
            }
            self.button(to, PointerButton::Primary, false);
            self.settle();
        }

        fn key(&mut self, key: Key) {
            self.key_with(key, Modifiers::NONE);
        }

        /// Ctrl + `key`
        fn shortcut(&mut self, key: Key) {
            self.key_with(key, Modifiers { ctrl: true, command: true, ..Modifiers::NONE });
        }

        fn key_with(&mut self, key: Key, modifiers: Modifiers) {
            let event = |pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            self.send(vec![event(true), event(false)]);
        }

        /// The whole image as drawn in the window.
        fn image(&self) -> Rect {
            let mut area = Rect::from_min_max(pos2(0.0, BAR), WINDOW.to_pos2()).shrink(MARGIN);
            if self.editor.tool == Tool::Draw {
                area.max.y -= draw::PANEL;
            }
            let scale = (area.width() / 780.0).min(area.height() / 1312.0);
            Rect::from_center_size(area.center(), vec2(780.0, 1312.0) * scale)
        }

        /// Where an image pixel is in the window.
        fn at(&self, x: f32, y: f32) -> Pos2 {
            let image = self.image();
            image.min + vec2(x, y) * image.width() / 780.0
        }

        /// Middle of a button in the drawing panel: row 0 or 1, x from its left.
        fn panel(&self, row: usize, x: f32) -> Pos2 {
            let area = self.ctx.memory(|m| m.area_rect("save")).unwrap();
            pos2(area.min.x + 8.0 + x, area.min.y + 8.0 + 14.0 + 32.0 * row as f32)
        }

        fn pixel(&self, name: &str, x: usize, y: usize) -> [u8; 3] {
            let p = ImageConverter::load_preview(&self.dir.join(name), 4096).unwrap();
            let i = (y * p.width as usize + x) * 4;
            [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
        }

        fn save_button(&self) -> Pos2 {
            self.ctx.memory(|m| m.area_rect("save")).unwrap().center_bottom() - vec2(0.0, 15.0)
        }

        fn saved(&self, name: &str) -> [u32; 2] {
            let p = ImageConverter::load_preview(&self.dir.join(name), 4096).unwrap();
            [p.width, p.height]
        }

        fn closed(&self) -> bool {
            self.commands.contains(&ViewportCommand::Close)
        }
    }

    impl Drop for Driver {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn crop_with_the_mouse_only() {
        let mut d = Driver::new("crop", Tool::Crop);
        let image = d.image();
        d.drag(image.min, image.center());
        let c = d.editor.crop;
        assert!(c.x.abs_diff(390) <= 1 && c.y.abs_diff(656) <= 1, "{c:?}");
        // The rest now moves as a whole.
        d.drag(image.center() + image.size() / 4.0, image.center());
        let m = d.editor.crop;
        assert_eq!((m.w, m.h), (c.w, c.h));
        assert!(m.x.abs_diff(195) <= 1 && m.y.abs_diff(328) <= 1, "{m:?}");
        d.click(d.save_button());
        assert_eq!(d.saved("a_cropped.png"), [c.w, c.h]);
        // The result becomes the current image; the original is untouched.
        assert_eq!(d.editor.loaded.as_ref().unwrap().size, [c.w, c.h]);
        assert_eq!(d.saved("a.png"), [780, 1312]);
        assert!(!d.closed());
    }

    #[test]
    fn every_corner_opens_the_exact_values() {
        for tool in [Tool::Crop, Tool::Resize, Tool::Convert] {
            let mut d = Driver::new("corner", tool);
            let image = d.image();
            for corner in CORNERS {
                d.click(handle_pos(image, corner));
                assert!(d.editor.popup.is_some(), "{tool:?} {corner:?}");
                let r = d.ctx.memory(|m| m.area_rect("values")).unwrap();
                assert!(Rect::from_min_size(Pos2::ZERO, WINDOW).contains_rect(r), "{r:?}");
                // Clicking elsewhere closes it.
                d.click(pos2(image.center().x, if corner.1 < 0 { image.max.y - 150.0 } else { image.min.y + 150.0 }));
                assert!(d.editor.popup.is_none(), "{tool:?} {corner:?}");
            }
        }
    }

    #[test]
    fn typing_an_exact_crop_width() {
        let mut d = Driver::new("typing", Tool::Crop);
        d.click(d.image().min);
        // Find the width field: the only place that takes the keyboard on row 2.
        let r = d.ctx.memory(|m| m.area_rect("values")).unwrap();
        d.click(r.min + vec2(78.0, 42.0));
        assert!(d.ctx.wants_keyboard_input(), "width field not under the pointer");
        d.send(vec![Event::Text("300".into())]);
        d.key(Key::Enter);
        d.settle();
        assert_eq!(d.editor.crop, PixelRect { x: 0, y: 0, w: 300, h: 1312 });
        assert!(!d.dir.join("a_cropped.png").exists(), "Enter in a field must not save");
        assert!(!d.editor.ask_where, "Enter in a field must not open Save as");
        d.click(d.save_button());
        assert_eq!(d.saved("a_cropped.png"), [300, 1312]);
    }

    #[test]
    fn typing_a_width_keeps_the_chosen_ratio() {
        let mut d = Driver::new("ratio", Tool::Crop);
        d.editor.ratio = Some((16, 9));
        d.editor.crop = fit_ratio(d.editor.crop, (16, 9));
        d.settle();
        let corner = d.image().min + vec2(0.0, d.editor.crop.y as f32 * d.image().height() / 1312.0);
        d.click(corner);
        let r = d.ctx.memory(|m| m.area_rect("values")).unwrap();
        d.click(r.min + vec2(78.0, 42.0));
        assert!(d.ctx.wants_keyboard_input(), "width field not under the pointer");
        d.send(vec![Event::Text("320".into())]);
        d.key(Key::Enter);
        d.settle();
        assert_eq!(d.editor.ratio, Some((16, 9)));
        assert_eq!((d.editor.crop.w, d.editor.crop.h), (320, 180));
        d.click(d.save_button());
        assert_eq!(d.saved("a_cropped.png"), [320, 180]);
    }

    #[test]
    fn resize_by_dragging_a_corner() {
        let mut d = Driver::new("resize", Tool::Resize);
        let image = d.image();
        d.drag(image.max, image.max - image.size() / 4.0);
        let [w, h] = d.editor.size;
        assert!(w.abs_diff(390) <= 2 && h.abs_diff(656) <= 2, "{w}x{h}");
        d.click(d.save_button());
        assert_eq!(d.saved("a_resized.png"), [w, h]);
    }

    #[test]
    fn convert_writes_another_format() {
        let mut d = Driver::new("convert", Tool::Convert);
        d.click(d.save_button());
        assert_eq!(d.saved("a_converted.jpg"), [780, 1312]);
    }

    #[test]
    fn enter_saves_to_the_chosen_place_and_name() {
        for tool in [Tool::Crop, Tool::Resize, Tool::Convert] {
            let mut d = Driver::new("saveas", tool);
            d.editor.crop = PixelRect { x: 10, y: 20, w: 300, h: 200 };
            d.editor.size = [300, 200];
            d.key(Key::Enter);
            assert!(d.editor.ask_where);
            std::fs::create_dir_all(d.dir.join("other")).unwrap();
            let ctx = d.ctx.clone();
            d.editor.save_as(&ctx, d.dir.join("other/my photo.jpg"));
            let size = if tool == Tool::Convert { [780, 1312] } else { [300, 200] };
            assert_eq!(d.saved("other/my photo.jpg"), size, "{tool:?}");
            let bytes = std::fs::read(d.dir.join("other/my photo.jpg")).unwrap();
            assert_eq!(bytes[..2], [0xFF, 0xD8], "the extension decides the format");
            assert_eq!(d.saved("a.png"), [780, 1312]);
            d.settle();
            assert!(d.closed(), "saving with Enter closes the editor");
        }
    }

    #[test]
    fn save_as_protects_existing_files() {
        let mut d = Driver::new("protect", Tool::Crop);
        d.editor.crop = PixelRect { x: 0, y: 0, w: 50, h: 50 };
        let ctx = d.ctx.clone();
        // The open image, also when spelled differently.
        d.editor.save_as(&ctx, d.dir.join("a.png"));
        #[cfg(windows)]
        d.editor.save_as(&ctx, d.dir.join("A.PNG"));
        // "a" would become a.png without the window having asked.
        d.editor.save_as(&ctx, d.dir.join("a"));
        assert_eq!(d.saved("a.png"), [780, 1312]);
        d.settle();
        assert!(!d.closed(), "nothing was saved, so the editor stays open");
        // Unknown extensions get the current format added.
        d.editor.save_as(&ctx, d.dir.join("photo.v2"));
        assert_eq!(d.saved("photo.v2.png"), [50, 50]);
    }

    const RED: [u8; 3] = [229, 38, 38];
    const BLUE: [u8; 3] = [37, 99, 235];
    /// x of panel buttons, for `Driver::panel`.
    const CIRCLE: f32 = 49.0;
    const ARROW: f32 = 83.0;
    const FILLED: f32 = 160.0;
    const BLUE_X: f32 = 11.0 + 4.0 * 26.0;

    #[test]
    fn drawing_and_restyling_shapes() {
        let mut d = Driver::new("draw", Tool::Draw);
        let inside = d.pixel("a.png", 300, 300);
        d.drag(d.at(200.0, 200.0), d.at(400.0, 400.0));
        let m = d.editor.marks.list()[0];
        assert_eq!((m.shape, m.color, m.filled), (MarkShape::Rect, RED, false));
        assert!((m.points[0][0] - 200.0).abs() < 2.0 && (m.points[1][1] - 400.0).abs() < 2.0, "{m:?}");
        // The new shape is selected, so the panel changes it.
        d.click(d.panel(1, BLUE_X));
        assert_eq!(d.editor.marks.list()[0].color, BLUE);
        d.click(d.panel(0, FILLED));
        assert!(d.editor.marks.list()[0].filled);
        d.click(d.panel(0, FILLED - 34.0));
        assert!(!d.editor.marks.list()[0].filled);
        // A filled circle and an arrow, in the color chosen last.
        d.click(d.panel(0, CIRCLE));
        d.click(d.panel(0, FILLED));
        d.drag(d.at(450.0, 600.0), d.at(700.0, 800.0));
        d.click(d.panel(0, ARROW));
        d.drag(d.at(100.0, 1000.0), d.at(500.0, 1200.0));
        let shapes: Vec<_> = d.editor.marks.list().iter().map(|m| m.shape).collect();
        assert_eq!(shapes, [MarkShape::Rect, MarkShape::Ellipse, MarkShape::Arrow]);

        d.click(d.save_button());
        assert_eq!(d.saved("a_marked.png"), [780, 1312]);
        assert_eq!(d.pixel("a_marked.png", 300, 300), inside, "border only");
        assert_eq!(d.pixel("a_marked.png", 200, 300), BLUE, "border");
        assert_eq!(d.pixel("a_marked.png", 575, 700), BLUE, "filled circle");
        assert_eq!(d.pixel("a_marked.png", 300, 1100), BLUE, "arrow");
        assert_eq!(d.saved("a.png"), [780, 1312]);
        assert!(d.editor.marks.list().is_empty(), "now part of the image");
    }

    #[test]
    fn shapes_can_be_moved_resized_undone_and_deleted() {
        let mut d = Driver::new("edit", Tool::Draw);
        let points = |d: &Driver| d.editor.marks.list()[0].points.map(|p| p.map(|v| v.round()));
        let near = |a: [[f32; 2]; 2], b: [[f32; 2]; 2]| {
            a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() <= 3.0)
        };
        d.drag(d.at(200.0, 200.0), d.at(400.0, 400.0));
        // By a corner, then by its border.
        d.drag(d.at(400.0, 400.0), d.at(500.0, 600.0));
        assert!(near(points(&d), [[200.0, 200.0], [500.0, 600.0]]), "{:?}", points(&d));
        d.drag(d.at(200.0, 400.0), d.at(250.0, 450.0));
        assert!(near(points(&d), [[250.0, 250.0], [550.0, 650.0]]), "{:?}", points(&d));
        // It cannot leave the image.
        d.drag(d.at(250.0, 450.0), d.at(2000.0, 450.0));
        assert!(near(points(&d), [[480.0, 250.0], [780.0, 650.0]]), "{:?}", points(&d));
        d.shortcut(Key::Z);
        assert!(near(points(&d), [[250.0, 250.0], [550.0, 650.0]]), "{:?}", points(&d));
        // Clicking the border selects it again, clicking elsewhere does not.
        d.click(d.at(50.0, 50.0));
        d.key(Key::Delete);
        assert_eq!(d.editor.marks.list().len(), 1);
        d.click(d.at(250.0, 450.0));
        d.key(Key::Delete);
        assert!(d.editor.marks.list().is_empty());
        d.shortcut(Key::Z);
        assert_eq!(d.editor.marks.list().len(), 1);
        // A plain click draws nothing.
        d.click(d.at(700.0, 1200.0));
        assert_eq!(d.editor.marks.list().len(), 1);
    }

    #[test]
    fn drawings_survive_switching_to_crop() {
        let mut d = Driver::new("drawcrop", Tool::Draw);
        d.click(d.panel(0, FILLED));
        d.drag(d.at(200.0, 200.0), d.at(400.0, 400.0));
        d.editor.start(Tool::Crop);
        d.editor.crop = PixelRect { x: 150, y: 150, w: 200, h: 200 };
        d.settle();
        d.click(d.save_button());
        assert_eq!(d.saved("a_cropped.png"), [200, 200]);
        assert_eq!(d.pixel("a_cropped.png", 150, 150), RED);
        assert_ne!(d.pixel("a_cropped.png", 10, 10), RED);
    }

    #[test]
    fn a_screenshot_file_is_removed_at_the_end() {
        let mut d = Driver::new("temp", Tool::Draw);
        let file = d.dir.join("a.png");
        d.editor.temp = Some(file.clone());
        let ctx = d.ctx.clone();
        #[cfg(windows)]
        {
            let out = d.editor.suggested_output().unwrap();
            assert_eq!(out.parent(), crate::platform::screenshots_dir().as_deref());
        }
        assert!(d.editor.save(&ctx, d.dir.join("kept.jpg")).is_some());
        d.editor = Editor::new(&ctx, None, None);
        assert!(!file.exists());
        assert_eq!(d.saved("kept.jpg"), [780, 1312]);
    }

    #[test]
    fn right_click_opens_the_ring_to_switch_tools() {
        let mut d = Driver::new("ring", Tool::Crop);
        d.click_with(d.image().center(), PointerButton::Secondary);
        assert!(d.editor.menu.is_some());
        // Resize is the lower right slice.
        d.click(d.image().center() + Vec2::angled(0.5) * 95.0);
        assert!(d.editor.menu.is_none());
        assert_eq!(d.editor.tool, Tool::Resize);
    }

    const SHIFT: Modifiers = Modifiers::SHIFT;
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

    #[test]
    fn crop_with_the_keyboard_only() {
        let mut d = Driver::new("cropkeys", Tool::Crop);
        d.key(Key::ArrowRight);
        assert_eq!(d.editor.crop.x, 0, "there is no room to move yet");
        for _ in 0..10 {
            d.key_with(Key::ArrowLeft, SHIFT);
        }
        d.key_with(Key::ArrowUp, SHIFT | CTRL);
        d.key(Key::ArrowRight);
        d.key_with(Key::ArrowDown, CTRL);
        assert_eq!(d.editor.crop, PixelRect { x: 15, y: 1, w: 630, h: 1311 });
        // Exact values: the width comes first, and Tab goes on to the height.
        d.key(Key::E);
        d.settle();
        assert!(d.ctx.wants_keyboard_input());
        d.send(vec![Event::Text("300".into())]);
        d.key(Key::Tab);
        d.settle();
        d.send(vec![Event::Text("200".into())]);
        d.key(Key::Enter);
        d.settle();
        assert_eq!((d.editor.crop.w, d.editor.crop.h), (300, 200));
        // Esc leaves the field, the values, and then the window.
        d.key(Key::E);
        d.settle();
        d.key(Key::Escape);
        assert!(d.editor.popup.is_some() && !d.closed());
        d.key(Key::Escape);
        assert!(d.editor.popup.is_none() && !d.closed());
        d.key(Key::R);
        assert_eq!(d.editor.ratio, Some((1, 1)));
        assert_eq!((d.editor.crop.w, d.editor.crop.h), (200, 200));
        d.key_with(Key::ArrowRight, SHIFT);
        assert_eq!((d.editor.crop.w, d.editor.crop.h), (215, 215));
        d.key(Key::F);
        d.shortcut(Key::S);
        assert_eq!(d.saved("a_cropped.jpg"), [215, 215]);
        d.key(Key::Escape);
        assert!(d.closed());
    }

    #[test]
    fn resize_and_other_tools_with_the_keyboard_only() {
        let mut d = Driver::new("resizekeys", Tool::Crop);
        // T opens the ring, 2 is Resize.
        d.key(Key::T);
        d.key(Key::Num2);
        assert!(d.editor.menu.is_none() && d.editor.tool == Tool::Resize);
        d.key(Key::ArrowLeft);
        assert_eq!(d.editor.size, [765, 1287]);
        d.key(Key::P);
        d.key_with(Key::ArrowDown, CTRL);
        assert_eq!(d.editor.size, [765, 1288]);
        // Choosing with Enter does not also save.
        d.key(Key::T);
        d.key(Key::ArrowDown);
        d.key(Key::ArrowDown);
        d.key(Key::Enter);
        assert_eq!((d.editor.tool, d.editor.ask_where), (Tool::Convert, false));
        d.key(Key::T);
        d.key(Key::Escape);
        assert!(d.editor.menu.is_none() && !d.closed());
        assert_eq!(d.editor.format, ImageFormat::Jpeg);
        d.key(Key::ArrowLeft);
        assert_eq!(d.editor.format, ImageFormat::Png);
        d.key(Key::Enter);
        assert!(d.editor.ask_where);
    }

    #[test]
    fn draw_with_the_keyboard_only() {
        let mut d = Driver::new("drawkeys", Tool::Draw);
        let points = |d: &Driver, i: usize| d.editor.marks.list()[i].points;
        d.key(Key::Space);
        assert_eq!(points(&d, 0), [[292.5, 492.0], [487.5, 820.0]]);
        for _ in 0..3 {
            d.key(Key::ArrowLeft);
        }
        d.key_with(Key::ArrowDown, SHIFT);
        assert_eq!(points(&d, 0), [[226.5, 492.0], [421.5, 842.0]]);
        // All of that is undone at once, as it was quick.
        d.shortcut(Key::Z);
        assert_eq!(points(&d, 0)[0], [292.5, 492.0]);
        for key in [Key::Num3, Key::Space, Key::C, Key::W] {
            d.key(key);
        }
        let arrow = d.editor.marks.list()[1];
        assert_eq!((arrow.shape, arrow.color), (MarkShape::Arrow, [249, 130, 22]));
        d.key(Key::N);
        d.key(Key::B);
        assert!(d.editor.marks.list()[0].filled && d.editor.marks.list()[0].color == RED);
        for _ in 0..100 {
            d.key(Key::ArrowRight);
        }
        assert_eq!(points(&d, 0)[1][0], 780.0, "not out of the image");
        d.key(Key::Delete);
        assert_eq!(d.editor.marks.list().len(), 1);
        d.shortcut(Key::S);
        assert_eq!(d.saved("a_marked.png"), [780, 1312]);
    }

    #[test]
    fn tab_reaches_the_buttons() {
        let mut d = Driver::new("tab", Tool::Crop);
        // The only one is the one that saves.
        d.key(Key::Tab);
        d.settle();
        assert!(d.ctx.wants_keyboard_input());
        d.key(Key::Escape);
        assert!(!d.closed());
        d.settle();
        d.key(Key::Tab);
        d.settle();
        d.key(Key::Enter);
        d.settle();
        assert_eq!(d.saved("a_cropped.png"), [780, 1312]);
        assert!(!d.editor.ask_where);
    }

    #[test]
    fn copies_the_path_after_saving() {
        let mut d = Driver::new("copypath", Tool::Crop);
        std::fs::create_dir_all(d.dir.join(".git")).unwrap();
        let full = |d: &Driver, name: &str| d.dir.join(name).to_str().unwrap().replace('\\', "/");
        d.key_with(Key::Y, Modifiers::SHIFT);
        d.shortcut(Key::S);
        d.settle();
        assert_eq!((d.editor.copy_path, &d.editor.copied), (CopyPath::Off, &None));
        d.key(Key::Y);
        d.shortcut(Key::S);
        d.settle();
        assert_eq!(d.editor.copied.take().unwrap(), "a_cropped_cropped.png");
        // With the mouse: the last of the three choices
        let area = d.ctx.memory(|m| m.area_rect("copy path")).unwrap();
        assert!(area.max.x < 400.0 - 3.0 * 44.0 && area.max.y <= BAR, "{area:?}");
        d.click(pos2(area.max.x - 10.0, 16.0));
        assert_eq!(d.editor.copy_path, CopyPath::Full);
        // Also with a place chosen after Enter, before it closes
        std::fs::create_dir_all(d.dir.join("img")).unwrap();
        let ctx = d.ctx.clone();
        d.editor.save_as(&ctx, d.dir.join("img/my photo.png"));
        assert_eq!(d.editor.copied.take().unwrap(), full(&d, "img/my photo.png"));
        // At any time, whatever was chosen
        d.send(vec![Event::Copy]);
        assert_eq!(d.editor.copied.take().unwrap(), "a_cropped_cropped.png");
        // An unsaved screenshot has none.
        d.editor.temp = d.editor.loaded.as_ref().map(|l| l.path.clone());
        d.send(vec![Event::Copy]);
        assert_eq!(d.editor.copied, None);
        d.editor.temp = None;
    }

    #[test]
    fn window_buttons_and_escape() {
        let mut d = Driver::new("window", Tool::Crop);
        d.click(pos2(WINDOW.x - 110.0, 16.0));
        assert!(d.commands.contains(&ViewportCommand::Minimized(true)));
        d.click(pos2(WINDOW.x - 66.0, 16.0));
        assert!(d.commands.contains(&ViewportCommand::Maximized(true)));
        assert!(!d.closed());
        d.click(pos2(WINDOW.x - 22.0, 16.0));
        assert!(d.closed());
        d.commands.clear();
        d.key(Key::Escape);
        assert!(d.closed());
    }
}
