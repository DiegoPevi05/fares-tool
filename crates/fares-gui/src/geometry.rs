//! Pure math behind dragging the crop and resize handles, in image pixels.

use eframe::egui::{vec2, Pos2, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// What a drag started on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grab {
    /// Side per axis: -1 left/top, 1 right/bottom, 0 not affected.
    Handle(i8, i8),
    Move,
    /// Draw a new selection.
    New,
}

/// Crop area after dragging from `from` to `to`. Always inside the image and
/// at least one pixel. `ratio` applies to corners and new selections.
pub fn drag_crop(
    start: PixelRect,
    grab: Grab,
    from: Pos2,
    to: Pos2,
    image: Vec2,
    ratio: Option<(u32, u32)>,
) -> PixelRect {
    let (x0, y0) = (start.x as f32, start.y as f32);
    let (x1, y1) = (x0 + start.w as f32, y0 + start.h as f32);
    let delta = to - from;
    // Per axis: the side that stays and the side that follows the mouse.
    let axis = |side: i8, lo: f32, hi: f32, d: f32| match side {
        -1 => (hi, lo + d),
        1 => (lo, hi + d),
        _ => (lo, hi),
    };
    let ((ax, bx), (ay, by), corner) = match grab {
        Grab::Move => {
            let x = (x0 + delta.x).round().clamp(0.0, image.x - start.w as f32);
            let y = (y0 + delta.y).round().clamp(0.0, image.y - start.h as f32);
            return PixelRect { x: x as u32, y: y as u32, ..start };
        }
        Grab::New => {
            let a = from.clamp(Pos2::ZERO, image.to_pos2());
            ((a.x, to.x), (a.y, to.y), true)
        }
        Grab::Handle(sx, sy) => {
            (axis(sx, x0, x1, delta.x), axis(sy, y0, y1, delta.y), sx != 0 && sy != 0)
        }
    };
    let (mut bx, mut by) = (bx.clamp(0.0, image.x), by.clamp(0.0, image.y));
    if let (Some((rw, rh)), true) = (ratio, corner) {
        let r = rw as f32 / rh as f32;
        let sign = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
        let (sx, sy) = (sign(bx - ax), sign(by - ay));
        let room = vec2(
            if sx < 0.0 { ax } else { image.x - ax },
            if sy < 0.0 { ay } else { image.y - ay },
        );
        let w = (bx - ax).abs().max((by - ay).abs() * r).min(room.x).min(room.y * r);
        (bx, by) = (ax + sx * w, ay + sy * w / r);
    }
    let span = |a: f32, b: f32, max: f32| {
        let lo = a.min(b).round().clamp(0.0, max - 1.0);
        let hi = a.max(b).round().clamp(lo + 1.0, max);
        (lo as u32, (hi - lo) as u32)
    };
    let ((x, w), (y, h)) = (span(ax, bx, image.x), span(ay, by, image.y));
    PixelRect { x, y, w, h }
}

/// Size after dragging a handle. The image stays centered on screen, so each
/// side moves by `delta` and the size changes by twice that.
pub fn drag_resize(start: [u32; 2], side: (i8, i8), delta: Vec2, keep: bool, max: u32) -> [u32; 2] {
    let (w, h) = (start[0] as f32, start[1] as f32);
    let fx = (w + 2.0 * delta.x * side.0 as f32) / w;
    let fy = (h + 2.0 * delta.y * side.1 as f32) / h;
    let (fx, fy) = match (side, keep) {
        (_, false) => (fx, fy),
        ((_, 0), _) => (fx, fx),
        ((0, _), _) => (fy, fy),
        _ => (fx.max(fy), fx.max(fy)),
    };
    let (fx, fy) = if keep {
        // Limit both together, or hitting the maximum would distort the image.
        let f = fx.min(max as f32 / w.max(h));
        (f, f)
    } else {
        (fx, fy)
    };
    let side = |v: f32| (v.round().max(1.0) as u32).min(max);
    [side(w * fx), side(h * fy)]
}

/// Largest area with the given ratio inside `r`, centered in it.
pub fn fit_ratio(r: PixelRect, (rw, rh): (u32, u32)) -> PixelRect {
    let (w, h, rw, rh) = (r.w as u64, r.h as u64, rw as u64, rh as u64);
    let nw = w.min(h * rw / rh).max(1) as u32;
    let nh = h.min(w * rh / rw).max(1) as u32;
    PixelRect { x: r.x + (r.w - nw) / 2, y: r.y + (r.h - nh) / 2, w: nw, h: nh }
}

/// After typing a new width (or height) into `r`, set the other side to match
/// the ratio. Near a border the area moves to make room; if the image is too
/// small for it, both sides shrink together.
pub fn match_ratio(r: PixelRect, (rw, rh): (u32, u32), by_width: bool, image: [u32; 2]) -> PixelRect {
    let ratio = rw as f64 / rh as f64;
    let (w, h) = if by_width {
        (r.w as f64, r.w as f64 / ratio)
    } else {
        (r.h as f64 * ratio, r.h as f64)
    };
    let shrink = (image[0] as f64 / w).min(image[1] as f64 / h).min(1.0);
    let w = ((w * shrink).round() as u32).clamp(1, image[0]);
    let h = ((h * shrink).round() as u32).clamp(1, image[1]);
    PixelRect { x: r.x.min(image[0] - w), y: r.y.min(image[1] - h), w, h }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    const IMAGE: Vec2 = vec2(400.0, 300.0);

    fn rect(x: u32, y: u32, w: u32, h: u32) -> PixelRect {
        PixelRect { x, y, w, h }
    }

    fn crop(start: PixelRect, grab: Grab, to: Pos2, ratio: Option<(u32, u32)>) -> PixelRect {
        drag_crop(start, grab, Pos2::ZERO, to, IMAGE, ratio)
    }

    #[test]
    fn corner_and_edge_keep_the_opposite_side() {
        let s = rect(100, 100, 100, 100);
        assert_eq!(crop(s, Grab::Handle(-1, -1), pos2(10.0, 20.0), None), rect(110, 120, 90, 80));
        assert_eq!(crop(s, Grab::Handle(1, 0), pos2(50.0, 99.0), None), rect(100, 100, 150, 100));
    }

    #[test]
    fn move_stops_at_the_border() {
        let s = rect(100, 100, 100, 100);
        assert_eq!(crop(s, Grab::Move, pos2(999.0, -999.0), None), rect(300, 0, 100, 100));
    }

    #[test]
    fn new_selection_works_in_any_direction() {
        let full = rect(0, 0, 400, 300);
        let r = drag_crop(full, Grab::New, pos2(200.0, 200.0), pos2(150.0, 100.0), IMAGE, None);
        assert_eq!(r, rect(150, 100, 50, 100));
    }

    #[test]
    fn crop_is_always_valid() {
        let starts = [rect(0, 0, 400, 300), rect(399, 299, 1, 1), rect(50, 60, 70, 80)];
        for s in starts {
            for sx in -1..=1 {
                for sy in -1..=1 {
                    for grab in [Grab::Handle(sx, sy), Grab::Move, Grab::New] {
                        for ratio in [None, Some((16, 9)), Some((9, 16))] {
                            for x in (-900..=900).step_by(150) {
                                for y in (-900..=900).step_by(150) {
                                    let r = crop(s, grab, pos2(x as f32, y as f32), ratio);
                                    assert!(r.w >= 1 && r.h >= 1, "{r:?}");
                                    assert!(r.x + r.w <= 400 && r.y + r.h <= 300, "{r:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn ratio_is_kept_at_the_border() {
        let s = rect(100, 100, 50, 50);
        assert_eq!(crop(s, Grab::Handle(1, 1), pos2(900.0, 900.0), Some((1, 1))), rect(100, 100, 200, 200));
        assert_eq!(fit_ratio(rect(0, 0, 400, 300), (1, 1)), rect(50, 0, 300, 300));
    }

    #[test]
    fn typed_size_follows_the_ratio() {
        let image = [400, 300];
        let wide = (16, 9);
        assert_eq!(match_ratio(rect(10, 20, 160, 5), wide, true, image), rect(10, 20, 160, 90));
        assert_eq!(match_ratio(rect(10, 20, 5, 90), wide, false, image), rect(10, 20, 160, 90));
        // Moves up to make room below.
        assert_eq!(match_ratio(rect(0, 250, 160, 5), wide, true, image), rect(0, 210, 160, 90));
        // 400 wide would need a height of 400.
        assert_eq!(match_ratio(rect(0, 0, 400, 5), (1, 1), true, image), rect(0, 0, 300, 300));
    }

    #[test]
    fn resize_keeps_or_changes_proportions() {
        let s = [400, 200];
        assert_eq!(drag_resize(s, (1, 1), vec2(-100.0, -50.0), true, 9999), [200, 100]);
        assert_eq!(drag_resize(s, (1, 0), vec2(100.0, 0.0), true, 9999), [600, 300]);
        assert_eq!(drag_resize(s, (1, 0), vec2(100.0, 0.0), false, 9999), [600, 200]);
        assert_eq!(drag_resize(s, (1, 1), vec2(9e6, 9e6), true, 1000), [1000, 500]);
        assert_eq!(drag_resize(s, (1, 1), vec2(-9e6, -9e6), true, 1000), [1, 1]);
    }
}
