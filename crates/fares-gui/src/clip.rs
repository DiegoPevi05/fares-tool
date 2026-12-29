//! Something that was copied, small enough for a slice of the ring, and shortened text.

use eframe::egui::{
    self, pos2, text::LayoutJob, text::TextWrapping, Align2, Color32, FontId, Painter, Pos2, Rect, Stroke,
    TextureHandle, Vec2,
};

/// A preview ready for painting.
#[derive(Clone)]
pub enum Clip {
    Text(String),
    Image([u32; 2], TextureHandle),
}

pub const FULL: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };

/// At most `rows` lines, with "…" if there is more.
pub fn lines(text: &str, size: f32, color: Color32, width: f32, rows: usize, center: bool) -> LayoutJob {
    let mut job = LayoutJob::simple(text.into(), FontId::proportional(size), color, width);
    job.wrap = TextWrapping { max_width: width, max_rows: rows, break_anywhere: false, ..Default::default() };
    if center {
        job.halign = egui::Align::Center;
    }
    job
}

/// Place for an image inside `room`, never larger than it is.
pub fn image_in(room: Rect, size: Vec2, align: Align2) -> Rect {
    let scale = (room.width() / size.x).min(room.height() / size.y).min(1.0);
    align.align_size_within_rect(size * scale, room)
}

/// In a slice of the ring.
pub fn paint_small(p: &Painter, center: Pos2, room: Vec2, clip: &Clip, ink: Color32, opacity: f32) {
    let room = Rect::from_center_size(center, room);
    match clip {
        Clip::Text(t) => {
            let galley = p.layout_job(lines(t, 12.0, ink, room.width(), 3, true));
            p.galley(pos2(center.x, center.y - galley.size().y / 2.0), galley, ink);
        }
        Clip::Image(_, texture) => {
            let r = image_in(room, texture.size_vec2(), Align2::CENTER_CENTER);
            p.image(texture.id(), r, FULL, Color32::WHITE.gamma_multiply(opacity));
            p.rect_stroke(r, 1.0, Stroke::new(1.0_f32, Color32::from_gray(205).gamma_multiply(opacity)));
        }
    }
}
