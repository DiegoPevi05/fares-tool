//! Colors shared by every window: white surfaces, black text, soft black shadows.

use eframe::egui::{
    self, epaint::Shadow, vec2, Color32, Painter, Pos2, Rect, Rounding, Stroke, Vec2,
};

pub const SURFACE: Color32 = Color32::WHITE;
pub const INK: Color32 = Color32::from_rgb(17, 17, 17);
/// Secondary text
pub const MUTED: Color32 = Color32::from_rgb(120, 120, 120);
pub const LINE: Color32 = Color32::from_rgb(222, 222, 222);
pub const ERROR: Color32 = Color32::from_rgb(190, 30, 30);

pub fn shadow(blur: f32, opacity: f32) -> Shadow {
    Shadow {
        offset: vec2(0.0, blur * 0.2),
        blur,
        spread: 0.0,
        color: Color32::from_black_alpha((opacity.clamp(0.0, 1.0) * 255.0) as u8),
    }
}

pub fn circle_shadow(p: &Painter, center: Pos2, radius: f32, blur: f32, opacity: f32) {
    let rect = Rect::from_center_size(center, Vec2::splat(2.0 * radius));
    p.add(shadow(blur, opacity).as_shape(rect, Rounding::same(radius)));
}

pub fn panel() -> egui::Frame {
    egui::Frame::none()
        .fill(SURFACE)
        .rounding(12.0)
        .inner_margin(12.0)
        .shadow(shadow(18.0, 0.35))
}

pub fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    v.panel_fill = SURFACE;
    v.window_fill = SURFACE;
    v.override_text_color = None;
    v.selection.bg_fill = INK;
    v.selection.stroke = Stroke::new(1.0_f32, SURFACE);
    let w = &mut v.widgets;
    for (state, fill) in [
        (&mut w.noninteractive, SURFACE),
        (&mut w.inactive, Color32::from_gray(242)),
        (&mut w.hovered, Color32::from_gray(230)),
        (&mut w.active, Color32::from_gray(215)),
        (&mut w.open, Color32::from_gray(230)),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.fg_stroke = Stroke::new(1.0_f32, INK);
        state.bg_stroke = Stroke::NONE;
        state.rounding = Rounding::same(6.0);
        state.expansion = 0.0;
    }
    // Also where the keyboard is, after Tab
    w.active.bg_stroke = Stroke::new(1.5_f32, INK);
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    v
}
