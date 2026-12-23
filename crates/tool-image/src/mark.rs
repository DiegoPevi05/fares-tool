//! Shapes drawn on top of an image: rectangles, ellipses and arrows.
//! All positions and widths are in image pixels.

use image::{Rgba, RgbaImage};

pub type Point = [f32; 2];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkShape {
    Rect,
    Ellipse,
    Arrow,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub shape: MarkShape,
    /// Two opposite corners, or the start and the tip of an arrow.
    pub points: [Point; 2],
    pub color: [u8; 3],
    /// Painted inside too, or only the border. Arrows ignore it.
    pub filled: bool,
    /// Line width, centered on the border.
    pub width: f32,
}

impl Mark {
    /// Upper left and lower right corner, without the line width.
    pub fn bounds(&self) -> [Point; 2] {
        let [a, b] = self.points;
        [[a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])]]
    }

    /// Shaft (start, end) and head (tip and the two back corners).
    pub fn arrow(&self) -> ([Point; 2], [Point; 3]) {
        let [a, tip] = self.points;
        let (dx, dy) = (tip[0] - a[0], tip[1] - a[1]);
        let len = dx.hypot(dy).max(0.001);
        let (ux, uy) = (dx / len, dy / len);
        let head = (self.width * 4.5).min(len);
        let half = head * 0.5;
        let back = [tip[0] - ux * head, tip[1] - uy * head];
        let corners = [
            tip,
            [back[0] - uy * half, back[1] + ux * half],
            [back[0] + uy * half, back[1] - ux * half],
        ];
        // End the shaft inside the head, so no gap shows between them.
        let end = [tip[0] - ux * head * 0.8, tip[1] - uy * head * 0.8];
        ([a, end], corners)
    }

    /// Whether the painted area, enlarged by `slack`, contains the point.
    pub fn covers(&self, [x, y]: Point, slack: f32) -> bool {
        let grow = self.width / 2.0 + slack;
        let [min, max] = self.bounds();
        match self.shape {
            MarkShape::Rect => {
                let inside = |g: f32| {
                    x >= min[0] - g && x <= max[0] + g && y >= min[1] - g && y <= max[1] + g
                };
                inside(grow) && (self.filled || !inside(-grow))
            }
            MarkShape::Ellipse => {
                let (cx, cy) = ((min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0);
                let (rx, ry) = ((max[0] - min[0]) / 2.0, (max[1] - min[1]) / 2.0);
                let inside = |g: f32| {
                    let (rx, ry) = (rx + g, ry + g);
                    rx > 0.0 && ry > 0.0 && ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0
                };
                inside(grow) && (self.filled || !inside(-grow))
            }
            MarkShape::Arrow => {
                let ([a, b], [t, l, r]) = self.arrow();
                let p = [x, y];
                let side = |a: Point, b: Point| {
                    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
                };
                let (s1, s2, s3) = (side(t, l), side(l, r), side(r, t));
                distance(p, a, b) <= grow
                    || (s1 >= 0.0 && s2 >= 0.0 && s3 >= 0.0)
                    || (s1 <= 0.0 && s2 <= 0.0 && s3 <= 0.0)
                    || (slack > 0.0
                        && [(t, l), (l, r), (r, t)].iter().any(|&(a, b)| distance(p, a, b) <= slack))
            }
        }
    }

    pub(crate) fn draw(&self, img: &mut RgbaImage) {
        let [min, max] = self.bounds();
        // Arrow heads reach further than the line.
        let reach = self.width * 2.5 + 1.0;
        let range = |lo: f32, hi: f32, size: u32| {
            (lo - reach).max(0.0) as u32..((hi + reach).max(0.0).ceil() as u32).min(size)
        };
        let (xs, ys) = (range(min[0], max[0], img.width()), range(min[1], max[1], img.height()));
        for y in ys {
            for x in xs.clone() {
                let share = self.coverage(x as f32, y as f32);
                if share > 0.0 {
                    blend(img.get_pixel_mut(x, y), self.color, share);
                }
            }
        }
    }

    /// Covered share of the pixel at (x, y), for smooth edges.
    fn coverage(&self, x: f32, y: f32) -> f32 {
        let at = |dx: f32, dy: f32| self.covers([x + dx, y + dy], 0.0);
        let center = at(0.5, 0.5);
        if [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].iter().all(|&(a, b)| at(a, b) == center) {
            return f32::from(u8::from(center));
        }
        let steps = [0.125, 0.375, 0.625, 0.875];
        let hits = steps.iter().flat_map(|&a| steps.iter().map(move |&b| (a, b)));
        hits.filter(|&(a, b)| at(a, b)).count() as f32 / 16.0
    }
}

fn distance(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let t = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy).max(1e-6);
    let t = t.clamp(0.0, 1.0);
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// Opaque `color` over `under`, limited to `share` of the pixel.
fn blend(under: &mut Rgba<u8>, color: [u8; 3], share: f32) {
    let below = under[3] as f32 / 255.0 * (1.0 - share);
    let alpha = share + below;
    for (channel, color) in under.0.iter_mut().zip(color) {
        *channel = ((color as f32 * share + *channel as f32 * below) / alpha).round() as u8;
    }
    under[3] = (alpha * 255.0).round() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba<u8> = Rgba([255, 0, 0, 255]);
    const WHITE: Rgba<u8> = Rgba([255; 4]);

    fn drawn(shape: MarkShape, filled: bool) -> RgbaImage {
        let mut img = RgbaImage::from_pixel(100, 80, WHITE);
        let points = [[80.0, 60.0], [20.0, 20.0]];
        Mark { shape, points, color: [255, 0, 0], filled, width: 4.0 }.draw(&mut img);
        img
    }

    #[test]
    fn border_only_keeps_the_inside() {
        for shape in [MarkShape::Rect, MarkShape::Ellipse] {
            let (empty, full) = (drawn(shape, false), drawn(shape, true));
            assert_eq!(*empty.get_pixel(50, 40), WHITE, "{shape:?}");
            assert_eq!(*full.get_pixel(50, 40), RED, "{shape:?}");
            for img in [empty, full] {
                assert_eq!(*img.get_pixel(20, 40), RED, "{shape:?} left border");
                assert_eq!(*img.get_pixel(50, 60), RED, "{shape:?} lower border");
                assert_eq!(*img.get_pixel(10, 40), WHITE);
                assert_eq!(*img.get_pixel(50, 70), WHITE);
            }
        }
        assert_eq!(*drawn(MarkShape::Rect, true).get_pixel(20, 20), RED);
        assert_eq!(*drawn(MarkShape::Ellipse, true).get_pixel(22, 22), WHITE);
    }

    #[test]
    fn arrow_points_at_its_end() {
        let img = drawn(MarkShape::Arrow, false);
        assert_eq!(*img.get_pixel(78, 58), RED, "start");
        assert_eq!(*img.get_pixel(50, 40), RED, "shaft");
        assert_eq!(*img.get_pixel(23, 22), RED, "tip");
        let red = |x: u32| (0..80).filter(|&y| *img.get_pixel(x, y) == RED).count();
        assert!(red(33) > 2 * red(60), "the head is wider than the shaft");
    }

    #[test]
    fn marks_may_leave_the_image_and_cover_transparency() {
        let mut img = RgbaImage::from_pixel(10, 10, Rgba([0; 4]));
        let points = [[-50.0, -50.0], [50.0, 50.0]];
        Mark { shape: MarkShape::Rect, points, color: [255, 0, 0], filled: true, width: 3.0 }.draw(&mut img);
        assert!(img.pixels().all(|p| *p == RED));
    }
}
