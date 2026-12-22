#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Pos2, Rect, Sense, Stroke, TextureHandle,
    TextureOptions, Vec2, ViewportCommand,
};
use tool_image::{ImageConverter, ImageFormat};

const POPUP_SIZE: [f32; 2] = [360.0, 360.0];
const EDITOR_SIZE: [f32; 2] = [920.0, 680.0];

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let initial_path = args.get(1).map(PathBuf::from);
    let has_initial_file = initial_path.is_some();

    // When invoked from Windows Explorer right-click with a file path, start as a
    // compact, frameless, always-on-top radial Sunflower popup right over the desktop.
    let viewport = if has_initial_file {
        egui::ViewportBuilder::default()
            .with_title("Fares Sunflower")
            .with_inner_size(POPUP_SIZE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
    } else {
        egui::ViewportBuilder::default()
            .with_title("Fares — Tool Hub")
            .with_inner_size(EDITOR_SIZE)
            .with_min_inner_size([640.0, 480.0])
    };

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Fares",
        options,
        Box::new(move |cc| Ok(Box::new(FaresGuiApp::new(cc, initial_path)))),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveView {
    /// Radial "FARES" sunflower menu
    Sunflower,
    /// Convert format + output filename
    Convert,
    /// Resize width/height + aspect ratio presets or custom ratio
    Resize,
    /// Interactive mouse-drag crop over the image canvas
    Crop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AspectPreset {
    Original,
    Free,
    Ratio1x1,
    Ratio16x9,
    Ratio4x3,
    Ratio3x2,
    Ratio9x16,
    Custom,
}

impl AspectPreset {
    const ALL: [Self; 8] = [
        Self::Original,
        Self::Free,
        Self::Ratio1x1,
        Self::Ratio16x9,
        Self::Ratio4x3,
        Self::Ratio3x2,
        Self::Ratio9x16,
        Self::Custom,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Original => "Original Ratio",
            Self::Free => "Free (Exact)",
            Self::Ratio1x1 => "1 : 1 (Square)",
            Self::Ratio16x9 => "16 : 9 (Widescreen)",
            Self::Ratio4x3 => "4 : 3 (Standard)",
            Self::Ratio3x2 => "3 : 2 (Photo)",
            Self::Ratio9x16 => "9 : 16 (Vertical)",
            Self::Custom => "Custom Ratio",
        }
    }

    fn ratio(self, orig_w: u32, orig_h: u32, custom_w: u32, custom_h: u32) -> Option<(u32, u32)> {
        match self {
            Self::Original => Some((orig_w.max(1), orig_h.max(1))),
            Self::Free => None,
            Self::Ratio1x1 => Some((1, 1)),
            Self::Ratio16x9 => Some((16, 9)),
            Self::Ratio4x3 => Some((4, 3)),
            Self::Ratio3x2 => Some((3, 2)),
            Self::Ratio9x16 => Some((9, 16)),
            Self::Custom => Some((custom_w.max(1), custom_h.max(1))),
        }
    }
}

struct LoadedImage {
    path: PathBuf,
    width: u32,
    height: u32,
    texture: TextureHandle,
}

struct FaresGuiApp {
    converter: ImageConverter,
    path_input: String,
    loaded: Option<LoadedImage>,
    view: ActiveView,
    /// True when the window is currently in compact frameless sunflower overlay mode
    compact_popup_mode: bool,
    /// Center of the sunflower menu on the canvas (None = centered in panel)
    sunflower_origin: Option<Pos2>,

    // Convert tool state
    convert_format: ImageFormat,
    convert_output_name: String,

    // Resize tool state
    resize_width: u32,
    resize_height: u32,
    resize_preset: AspectPreset,
    custom_ratio_w: u32,
    custom_ratio_h: u32,
    resize_output_name: String,

    // Crop tool state (in image pixel coordinates)
    crop_x: u32,
    crop_y: u32,
    crop_w: u32,
    crop_h: u32,
    crop_preset: AspectPreset,
    crop_custom_w: u32,
    crop_custom_h: u32,
    crop_drag_start_px: Option<(u32, u32)>,
    crop_output_name: String,

    status_msg: Option<(bool, String)>,
}

impl FaresGuiApp {
    fn new(cc: &eframe::CreationContext<'_>, initial_path: Option<PathBuf>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = Color32::TRANSPARENT;
        visuals.panel_fill = Color32::from_rgb(24, 26, 33);
        cc.egui_ctx.set_visuals(visuals);

        let compact_popup_mode = initial_path.is_some();

        let mut app = Self {
            converter: ImageConverter::new(),
            path_input: String::new(),
            loaded: None,
            view: ActiveView::Sunflower,
            compact_popup_mode,
            sunflower_origin: None,
            convert_format: ImageFormat::Webp,
            convert_output_name: String::new(),
            resize_width: 800,
            resize_height: 600,
            resize_preset: AspectPreset::Original,
            custom_ratio_w: 16,
            custom_ratio_h: 9,
            resize_output_name: String::new(),
            crop_x: 0,
            crop_y: 0,
            crop_w: 100,
            crop_h: 100,
            crop_preset: AspectPreset::Free,
            crop_custom_w: 1,
            crop_custom_h: 1,
            crop_drag_start_px: None,
            crop_output_name: String::new(),
            status_msg: None,
        };

        if let Some(p) = initial_path {
            app.load_image(&cc.egui_ctx, p);
        }
        app
    }

    fn switch_to_tool_view(&mut self, ctx: &egui::Context, target: ActiveView) {
        self.view = target;
        if self.compact_popup_mode && target != ActiveView::Sunflower {
            self.compact_popup_mode = false;
            ctx.send_viewport_cmd(ViewportCommand::Decorations(true));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::from(EDITOR_SIZE)));
        }
    }

    fn load_image(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.path_input = path.display().to_string();
        if !ImageConverter::is_supported_image(&path) {
            self.status_msg = Some((
                false,
                format!(
                    "Unsupported file type for '{}'. Expected png, jpg, webp, bmp, gif, or tiff.",
                    path.display()
                ),
            ));
            return;
        }

        match ImageConverter::load_rgba(&path) {
            Ok((w, h, rgba)) => {
                let color_img = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                let texture = ctx.load_texture(
                    path.display().to_string(),
                    color_img,
                    TextureOptions::LINEAR,
                );

                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("output");
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("png");

                self.convert_output_name =
                    format!("{stem}_converted.{}", self.convert_format.extension());
                self.resize_width = w;
                self.resize_height = h;
                self.resize_output_name = format!("{stem}_resized.{ext}");
                self.crop_x = 0;
                self.crop_y = 0;
                self.crop_w = w;
                self.crop_h = h;
                self.crop_output_name = format!("{stem}_cropped.{ext}");

                self.loaded = Some(LoadedImage {
                    path,
                    width: w,
                    height: h,
                    texture,
                });
                self.view = ActiveView::Sunflower;
                self.status_msg = Some((
                    true,
                    format!("Loaded image ({w}×{h} px). Left-click a petal or right-click anywhere."),
                ));
            }
            Err(e) => {
                self.status_msg = Some((false, format!("Error loading image: {e}")));
            }
        }
    }

    fn resolve_output_path(&self, base_input: &Path, filename_or_path: &str) -> PathBuf {
        let candidate = PathBuf::from(filename_or_path.trim());
        if candidate.is_absolute() || candidate.components().count() > 1 {
            candidate
        } else {
            base_input.with_file_name(candidate)
        }
    }

    fn apply_resize_ratio_from_width(&mut self, orig_w: u32, orig_h: u32) {
        if let Some((rw, rh)) = self.resize_preset.ratio(
            orig_w,
            orig_h,
            self.custom_ratio_w,
            self.custom_ratio_h,
        ) {
            self.resize_height = ((self.resize_width as u64 * rh as u64 + rw as u64 / 2)
                / rw as u64)
                .max(1) as u32;
        }
    }

    fn apply_resize_ratio_from_height(&mut self, orig_w: u32, orig_h: u32) {
        if let Some((rw, rh)) = self.resize_preset.ratio(
            orig_w,
            orig_h,
            self.custom_ratio_w,
            self.custom_ratio_h,
        ) {
            self.resize_width = ((self.resize_height as u64 * rw as u64 + rh as u64 / 2)
                / rh as u64)
                .max(1) as u32;
        }
    }
}

impl eframe::App for FaresGuiApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.compact_popup_mode && self.view == ActiveView::Sunflower {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [0.07, 0.075, 0.094, 1.0]
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Press Escape to close when in compact popup mode
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }

        // If we are in compact Sunflower popup mode (launched from right-click in Explorer),
        // render ONLY the floating sunflower circle with a transparent background!
        if self.compact_popup_mode && self.view == ActiveView::Sunflower && self.loaded.is_some() {
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
                .show(ctx, |ui| {
                    let rect = ui.available_rect_before_wrap();
                    self.draw_sunflower_overlay(ui, rect, false);
                });
            return;
        }

        // Support drag-and-drop image files onto the window
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(first) = dropped.into_iter().next() {
            self.load_image(ctx, first);
        }

        // Top bar: file selector & active tool indicator
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(28, 31, 40))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        Color32::from_rgb(245, 194, 43),
                        egui::RichText::new("🌻 FARES").strong().size(18.0),
                    );
                    ui.separator();
                    ui.label("Image Path:");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.path_input)
                            .desired_width(380.0)
                            .hint_text("Drop an image file or type path here..."),
                    );
                    if (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        || ui.button("Load").clicked()
                    {
                        let p = PathBuf::from(self.path_input.trim());
                        self.load_image(ctx, p);
                    }

                    if self.loaded.is_some() && self.view != ActiveView::Sunflower {
                        ui.separator();
                        if ui
                            .button("🌻 Back to Sunflower Menu (or Right-Click)")
                            .clicked()
                        {
                            self.view = ActiveView::Sunflower;
                            self.sunflower_origin = None;
                        }
                    }
                });
            });

        // Bottom status bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgb(22, 24, 30))
                    .inner_margin(egui::Margin::symmetric(14.0, 8.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some((ok, msg)) = &self.status_msg {
                        let color = if *ok {
                            Color32::from_rgb(110, 231, 183)
                        } else {
                            Color32::from_rgb(248, 113, 113)
                        };
                        ui.colored_label(color, msg);
                    } else {
                        ui.label("Tip: Right-click anywhere on the image to pop up the FARES Sunflower menu.");
                    }
                });
            });

        // Right-hand options panel when Convert, Resize, or Crop is active
        if self.loaded.is_some() && self.view != ActiveView::Sunflower {
            egui::SidePanel::right("tool_options_panel")
                .resizable(false)
                .default_width(310.0)
                .frame(
                    egui::Frame::none()
                        .fill(Color32::from_rgb(28, 31, 40))
                        .inner_margin(egui::Margin::same(16.0)),
                )
                .show(ctx, |ui| {
                    self.draw_tool_side_panel(ui);
                });
        }

        // Main central canvas (Image preview + Sunflower overlay or Crop interactive box)
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::from_rgb(18, 19, 24)))
            .show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();

                // Right-click anywhere in the central area pops up the FARES sunflower at the cursor
                if ui.input(|i| i.pointer.secondary_clicked()) {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        if rect.contains(pos) {
                            self.view = ActiveView::Sunflower;
                            self.sunflower_origin = Some(pos);
                        }
                    }
                }

                if self.loaded.is_none() {
                    self.draw_empty_state(ui, rect);
                } else {
                    let img_screen_rect = self.draw_image_preview(ui, rect);
                    match self.view {
                        ActiveView::Sunflower => {
                            self.draw_sunflower_overlay(ui, rect, true);
                        }
                        ActiveView::Crop => {
                            self.draw_crop_interactive(ui, img_screen_rect);
                        }
                        ActiveView::Convert | ActiveView::Resize => {}
                    }
                }
            });
    }
}

impl FaresGuiApp {
    fn draw_empty_state(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let painter = ui.painter();
        let center = rect.center();
        painter.circle_filled(center, 68.0, Color32::from_rgb(245, 194, 43));
        painter.circle_stroke(
            center,
            72.0,
            Stroke::new(3.0_f32, Color32::from_rgb(180, 125, 18)),
        );
        painter.text(
            center,
            Align2::CENTER_CENTER,
            "FARES",
            FontId::proportional(24.0),
            Color32::from_rgb(35, 25, 10),
        );
        painter.text(
            center + Vec2::new(0.0, 105.0),
            Align2::CENTER_CENTER,
            "Drop an image here, enter a path above, or right-click an image in Windows Explorer -> Open with Fares",
            FontId::proportional(15.0),
            Color32::from_rgb(190, 195, 210),
        );
    }

    fn draw_image_preview(&self, ui: &mut egui::Ui, available: Rect) -> Rect {
        let Some(loaded) = &self.loaded else {
            return available;
        };
        let pad = 24.0;
        let inner = available.shrink(pad);
        let img_w = loaded.width as f32;
        let img_h = loaded.height as f32;
        let scale = (inner.width() / img_w).min(inner.height() / img_h).min(1.0);
        let draw_size = Vec2::new(img_w * scale, img_h * scale);
        let img_rect = Rect::from_center_size(inner.center(), draw_size);

        ui.painter().rect_stroke(
            img_rect.expand(1.5),
            2.0,
            Stroke::new(1.0_f32, Color32::from_rgb(65, 70, 88)),
        );
        ui.painter().image(
            loaded.texture.id(),
            img_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        img_rect
    }

    fn draw_sunflower_overlay(&mut self, ui: &mut egui::Ui, available: Rect, dim_bg: bool) {
        if dim_bg {
            ui.painter()
                .rect_filled(available, 0.0, Color32::from_black_alpha(150));
        }

        let raw_center = self.sunflower_origin.unwrap_or_else(|| available.center());
        let margin = 165.0;
        let center = if available.width() > margin * 2.0 && available.height() > margin * 2.0 {
            Pos2::new(
                raw_center
                    .x
                    .clamp(available.left() + margin, available.right() - margin),
                raw_center
                    .y
                    .clamp(available.top() + margin, available.bottom() - margin),
            )
        } else {
            available.center()
        };

        let orbit_radius = 108.0;
        let petal_radius = 44.0;
        let hub_radius = 52.0;

        // Soft circular backdrop disk behind the sunflower so it stands out cleanly over desktop
        ui.painter().circle_filled(
            center,
            orbit_radius + petal_radius + 12.0,
            Color32::from_rgba_unmultiplied(18, 19, 24, 225),
        );

        // Decorative sunflower rays behind the hub
        let num_rays = 16;
        for i in 0..num_rays {
            let angle = (i as f32) * std::f32::consts::TAU / (num_rays as f32);
            let dir = Vec2::new(angle.cos(), angle.sin());
            let tip = center + dir * (hub_radius + 14.0);
            ui.painter()
                .circle_filled(tip, 10.0, Color32::from_rgba_unmultiplied(234, 179, 8, 90));
        }

        // Petals: (Label, Subtitle, Angle in radians, Target Action)
        let petals: [(&str, &str, f32, Option<ActiveView>); 4] = [
            (
                "Convert",
                "Format",
                -std::f32::consts::FRAC_PI_2,
                Some(ActiveView::Convert),
            ),
            ("Resize", "Pixels / Ratio", 0.0, Some(ActiveView::Resize)),
            (
                "Crop",
                "Select Area",
                std::f32::consts::FRAC_PI_2,
                Some(ActiveView::Crop),
            ),
            ("Close", "Exit", std::f32::consts::PI, None),
        ];

        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        let clicked = ui.input(|i| i.pointer.primary_clicked());
        let mut chosen_action: Option<Option<ActiveView>> = None;

        for (title, sub, angle, target_view) in petals {
            let dir = Vec2::new(angle.cos(), angle.sin());
            let petal_center = center + dir * orbit_radius;
            let hovered = pointer_pos.is_some_and(|p| p.distance(petal_center) <= petal_radius);

            // Stem connecting hub to petal
            ui.painter().line_segment(
                [center + dir * hub_radius, petal_center - dir * petal_radius],
                Stroke::new(4.0_f32, Color32::from_rgb(202, 138, 4)),
            );

            let fill = if hovered {
                Color32::from_rgb(253, 224, 71)
            } else {
                Color32::from_rgb(245, 194, 43)
            };
            let stroke_col = if hovered {
                Color32::WHITE
            } else {
                Color32::from_rgb(161, 98, 7)
            };

            ui.painter().circle(
                petal_center,
                if hovered {
                    petal_radius + 3.0
                } else {
                    petal_radius
                },
                fill,
                Stroke::new(2.5_f32, stroke_col),
            );

            ui.painter().text(
                petal_center - Vec2::new(0.0, 7.0),
                Align2::CENTER_CENTER,
                title,
                FontId::proportional(15.5),
                Color32::from_rgb(30, 20, 5),
            );
            ui.painter().text(
                petal_center + Vec2::new(0.0, 11.0),
                Align2::CENTER_CENTER,
                sub,
                FontId::proportional(11.0),
                Color32::from_rgb(75, 50, 12),
            );

            if hovered && clicked {
                chosen_action = Some(target_view);
            }
        }

        // Center sunflower disk ("FARES") — also allow dragging the popup window by dragging the center hub
        let hub_hovered = pointer_pos.is_some_and(|p| p.distance(center) <= hub_radius);
        if hub_hovered && ui.input(|i| i.pointer.primary_pressed()) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }

        ui.painter().circle(
            center,
            hub_radius,
            Color32::from_rgb(66, 32, 6),
            Stroke::new(4.0_f32, Color32::from_rgb(245, 194, 43)),
        );
        ui.painter().text(
            center - Vec2::new(0.0, 5.0),
            Align2::CENTER_CENTER,
            "FARES",
            FontId::proportional(20.0),
            Color32::from_rgb(253, 224, 71),
        );
        if let Some(loaded) = &self.loaded {
            ui.painter().text(
                center + Vec2::new(0.0, 14.0),
                Align2::CENTER_CENTER,
                format!("{}×{}", loaded.width, loaded.height),
                FontId::proportional(11.0),
                Color32::from_rgb(210, 180, 140),
            );
        }

        if let Some(action) = chosen_action {
            match action {
                Some(view) => {
                    let ctx = ui.ctx().clone();
                    self.switch_to_tool_view(&ctx, view);
                }
                None => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
            }
        }
    }

    fn draw_crop_interactive(&mut self, ui: &mut egui::Ui, img_rect: Rect) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let img_w = loaded.width.max(1) as f32;
        let img_h = loaded.height.max(1) as f32;

        // Allocate interactive region over the image
        let resp = ui.allocate_rect(img_rect, Sense::drag());

        let to_img_px = |pos: Pos2| -> (u32, u32) {
            let rel_x = ((pos.x - img_rect.left()) / img_rect.width()).clamp(0.0, 1.0);
            let rel_y = ((pos.y - img_rect.top()) / img_rect.height()).clamp(0.0, 1.0);
            (
                (rel_x * img_w).round() as u32,
                (rel_y * img_h).round() as u32,
            )
        };

        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(pos) = resp.interact_pointer_pos() {
                let start = to_img_px(pos);
                self.crop_drag_start_px = Some(start);
                self.crop_x = start.0.min(loaded.width.saturating_sub(1));
                self.crop_y = start.1.min(loaded.height.saturating_sub(1));
                self.crop_w = 1;
                self.crop_h = 1;
            }
        }

        if resp.dragged_by(egui::PointerButton::Primary) {
            if let (Some(start), Some(pos)) = (self.crop_drag_start_px, resp.interact_pointer_pos())
            {
                let cur = to_img_px(pos);
                let x0 = start.0.min(cur.0);
                let y0 = start.1.min(cur.1);
                let mut w = start.0.abs_diff(cur.0).max(1);
                let mut h = start.1.abs_diff(cur.1).max(1);

                if let Some((rw, rh)) = self.crop_preset.ratio(
                    loaded.width,
                    loaded.height,
                    self.crop_custom_w,
                    self.crop_custom_h,
                ) {
                    h = ((w as u64 * rh as u64) / rw.max(1) as u64).max(1) as u32;
                    if y0 + h > loaded.height {
                        h = loaded.height.saturating_sub(y0).max(1);
                        w = ((h as u64 * rw as u64) / rh.max(1) as u64).max(1) as u32;
                    }
                }

                self.crop_x = x0.min(loaded.width.saturating_sub(1));
                self.crop_y = y0.min(loaded.height.saturating_sub(1));
                self.crop_w = w.min(loaded.width.saturating_sub(self.crop_x)).max(1);
                self.crop_h = h.min(loaded.height.saturating_sub(self.crop_y)).max(1);
            }
        }

        if resp.drag_stopped() {
            self.crop_drag_start_px = None;
        }

        // Convert current crop rectangle back to screen coordinates
        let sx0 = img_rect.left() + (self.crop_x as f32 / img_w) * img_rect.width();
        let sy0 = img_rect.top() + (self.crop_y as f32 / img_h) * img_rect.height();
        let sw = (self.crop_w as f32 / img_w) * img_rect.width();
        let sh = (self.crop_h as f32 / img_h) * img_rect.height();
        let crop_rect = Rect::from_min_size(Pos2::new(sx0, sy0), Vec2::new(sw, sh));

        let painter = ui.painter();
        let shade = Color32::from_black_alpha(140);
        painter.rect_filled(
            Rect::from_min_max(img_rect.min, Pos2::new(img_rect.max.x, crop_rect.min.y)),
            0.0,
            shade,
        );
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(img_rect.min.x, crop_rect.max.y), img_rect.max),
            0.0,
            shade,
        );
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(img_rect.min.x, crop_rect.min.y),
                Pos2::new(crop_rect.min.x, crop_rect.max.y),
            ),
            0.0,
            shade,
        );
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(crop_rect.max.x, crop_rect.min.y),
                Pos2::new(img_rect.max.x, crop_rect.max.y),
            ),
            0.0,
            shade,
        );

        // Golden crop frame + rule-of-thirds grid
        painter.rect_stroke(
            crop_rect,
            0.0,
            Stroke::new(2.0_f32, Color32::from_rgb(245, 194, 43)),
        );
        for i in 1..=2 {
            let t = i as f32 / 3.0;
            let vx = egui::lerp(crop_rect.left()..=crop_rect.right(), t);
            let hy = egui::lerp(crop_rect.top()..=crop_rect.bottom(), t);
            painter.line_segment(
                [Pos2::new(vx, crop_rect.top()), Pos2::new(vx, crop_rect.bottom())],
                Stroke::new(1.0_f32, Color32::from_white_alpha(70)),
            );
            painter.line_segment(
                [Pos2::new(crop_rect.left(), hy), Pos2::new(crop_rect.right(), hy)],
                Stroke::new(1.0_f32, Color32::from_white_alpha(70)),
            );
        }

        painter.text(
            crop_rect.left_top() + Vec2::new(6.0, 6.0),
            Align2::LEFT_TOP,
            format!("{}×{} px", self.crop_w, self.crop_h),
            FontId::proportional(13.0),
            Color32::from_rgb(253, 224, 71),
        );
    }

    fn draw_tool_side_panel(&mut self, ui: &mut egui::Ui) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let input_path = loaded.path.clone();
        let orig_w = loaded.width;
        let orig_h = loaded.height;

        match self.view {
            ActiveView::Sunflower => {}
            ActiveView::Convert => {
                ui.heading("🔄 Convert Image");
                ui.add_space(8.0);
                ui.label(format!("Source: {} ({orig_w}×{orig_h})", input_path.display()));
                ui.separator();

                ui.label("Target Format:");
                let prev_fmt = self.convert_format;
                ui.horizontal_wrapped(|ui| {
                    for fmt in ImageFormat::ALL {
                        ui.selectable_value(&mut self.convert_format, fmt, fmt.label());
                    }
                });
                if self.convert_format != prev_fmt {
                    let stem = Path::new(&self.convert_output_name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("output")
                        .to_string();
                    self.convert_output_name =
                        format!("{stem}.{}", self.convert_format.extension());
                }

                ui.add_space(12.0);
                ui.label("Save as (file name or path):");
                ui.text_edit_singleline(&mut self.convert_output_name);

                ui.add_space(16.0);
                if ui
                    .add_sized(
                        [ui.available_width(), 36.0],
                        egui::Button::new(
                            egui::RichText::new("💾 Convert & Save").strong().size(15.0),
                        ),
                    )
                    .clicked()
                {
                    let out = self.resolve_output_path(&input_path, &self.convert_output_name);
                    match self
                        .converter
                        .convert(&input_path, self.convert_format, Some(&out))
                    {
                        Ok(written) => {
                            self.status_msg = Some((
                                true,
                                format!("Saved converted image to {}", written.display()),
                            ));
                        }
                        Err(e) => {
                            self.status_msg = Some((false, format!("Convert failed: {e}")));
                        }
                    }
                }
            }
            ActiveView::Resize => {
                ui.heading("📐 Resize Image");
                ui.add_space(8.0);
                ui.label(format!("Original size: {orig_w} × {orig_h} px"));
                ui.separator();

                ui.label("Aspect Ratio:");
                let prev_preset = self.resize_preset;
                egui::ComboBox::from_id_salt("resize_aspect_combo")
                    .selected_text(self.resize_preset.label())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for preset in AspectPreset::ALL {
                            ui.selectable_value(&mut self.resize_preset, preset, preset.label());
                        }
                    });
                if self.resize_preset != prev_preset {
                    self.apply_resize_ratio_from_width(orig_w, orig_h);
                }

                if self.resize_preset == AspectPreset::Custom {
                    ui.add_space(6.0);
                    ui.label("Custom Aspect Ratio (W : H):");
                    ui.horizontal(|ui| {
                        let w_changed = ui
                            .add(egui::DragValue::new(&mut self.custom_ratio_w).range(1..=10000))
                            .changed();
                        ui.label(":");
                        let h_changed = ui
                            .add(egui::DragValue::new(&mut self.custom_ratio_h).range(1..=10000))
                            .changed();
                        if w_changed || h_changed {
                            self.apply_resize_ratio_from_width(orig_w, orig_h);
                        }
                    });
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.label("Width (px): ");
                    if ui
                        .add(egui::DragValue::new(&mut self.resize_width).range(1..=32768))
                        .changed()
                    {
                        self.apply_resize_ratio_from_width(orig_w, orig_h);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Height (px):");
                    if ui
                        .add(egui::DragValue::new(&mut self.resize_height).range(1..=32768))
                        .changed()
                    {
                        self.apply_resize_ratio_from_height(orig_w, orig_h);
                    }
                });

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("50%").clicked() {
                        self.resize_width = (orig_w / 2).max(1);
                        self.apply_resize_ratio_from_width(orig_w, orig_h);
                    }
                    if ui.button("100% (Reset)").clicked() {
                        self.resize_width = orig_w;
                        self.resize_height = orig_h;
                    }
                    if ui.button("1920w").clicked() {
                        self.resize_width = 1920;
                        self.apply_resize_ratio_from_width(orig_w, orig_h);
                    }
                    if ui.button("1080w").clicked() {
                        self.resize_width = 1080;
                        self.apply_resize_ratio_from_width(orig_w, orig_h);
                    }
                });

                ui.add_space(12.0);
                ui.label("Save as (file name or path):");
                ui.text_edit_singleline(&mut self.resize_output_name);

                ui.add_space(16.0);
                if ui
                    .add_sized(
                        [ui.available_width(), 36.0],
                        egui::Button::new(
                            egui::RichText::new("💾 Resize & Save").strong().size(15.0),
                        ),
                    )
                    .clicked()
                {
                    let out = self.resolve_output_path(&input_path, &self.resize_output_name);
                    match self.converter.resize(
                        &input_path,
                        Some(self.resize_width),
                        Some(self.resize_height),
                        true,
                        Some(&out),
                    ) {
                        Ok(written) => {
                            self.status_msg = Some((
                                true,
                                format!(
                                    "Saved resized image ({}×{}) to {}",
                                    self.resize_width,
                                    self.resize_height,
                                    written.display()
                                ),
                            ));
                        }
                        Err(e) => {
                            self.status_msg = Some((false, format!("Resize failed: {e}")));
                        }
                    }
                }
            }
            ActiveView::Crop => {
                ui.heading("✂ Crop Image");
                ui.add_space(6.0);
                ui.label("Drag with Left Mouse Button directly on the image to select the crop area.");
                ui.separator();

                ui.label("Crop Aspect Lock:");
                egui::ComboBox::from_id_salt("crop_aspect_combo")
                    .selected_text(self.crop_preset.label())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for preset in AspectPreset::ALL {
                            ui.selectable_value(&mut self.crop_preset, preset, preset.label());
                        }
                    });

                if self.crop_preset == AspectPreset::Custom {
                    ui.horizontal(|ui| {
                        ui.label("Ratio W:H");
                        ui.add(egui::DragValue::new(&mut self.crop_custom_w).range(1..=10000));
                        ui.label(":");
                        ui.add(egui::DragValue::new(&mut self.crop_custom_h).range(1..=10000));
                    });
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label("X:");
                    ui.add(
                        egui::DragValue::new(&mut self.crop_x)
                            .range(0..=orig_w.saturating_sub(1)),
                    );
                    ui.label("Y:");
                    ui.add(
                        egui::DragValue::new(&mut self.crop_y)
                            .range(0..=orig_h.saturating_sub(1)),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Width:");
                    ui.add(
                        egui::DragValue::new(&mut self.crop_w)
                            .range(1..=orig_w.saturating_sub(self.crop_x).max(1)),
                    );
                    ui.label("Height:");
                    ui.add(
                        egui::DragValue::new(&mut self.crop_h)
                            .range(1..=orig_h.saturating_sub(self.crop_y).max(1)),
                    );
                });

                ui.add_space(12.0);
                ui.label("Save as (file name or path):");
                ui.text_edit_singleline(&mut self.crop_output_name);

                ui.add_space(16.0);
                if ui
                    .add_sized(
                        [ui.available_width(), 36.0],
                        egui::Button::new(
                            egui::RichText::new("💾 Crop & Save").strong().size(15.0),
                        ),
                    )
                    .clicked()
                {
                    let out = self.resolve_output_path(&input_path, &self.crop_output_name);
                    match self.converter.crop(
                        &input_path,
                        self.crop_x,
                        self.crop_y,
                        self.crop_w,
                        self.crop_h,
                        Some(&out),
                    ) {
                        Ok(written) => {
                            self.status_msg = Some((
                                true,
                                format!("Saved cropped image to {}", written.display()),
                            ));
                        }
                        Err(e) => {
                            self.status_msg = Some((false, format!("Crop failed: {e}")));
                        }
                    }
                }
            }
        }
    }
}
