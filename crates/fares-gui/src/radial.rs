//! The radial menu: a circle cut into slices around a small hub, plus the
//! animation between its rings. It knows nothing about windows or tools, it only reports what
//! was chosen. To add an option, add an `Item` to the right ring in `items`.

use std::f32::consts::{FRAC_PI_2, TAU};

use eframe::egui::{
    epaint::PathShape, pos2, vec2, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Rounding, Shape, Stroke, Ui,
    Vec2,
};

use crate::theme::{circle_shadow, SURFACE};
use crate::{Tool, VideoTool};

/// Radius of the whole menu. The overlay window must be at least twice this.
pub const DISC: f32 = 150.0;
const HUB: f32 = 30.0;
/// Distance from the center to the icon and label of a slice.
const LABEL: f32 = 95.0;
/// Soft "glass" look: a pale base disc holding separate white tiles with rounded corners.
const BASE: Color32 = Color32::from_rgb(238, 240, 245);
const BASE_EDGE: Color32 = Color32::from_rgb(226, 229, 237);
const TILE_EDGE: Color32 = Color32::from_rgb(224, 227, 235);
const TEXT: Color32 = Color32::from_rgb(28, 34, 48);
const SOFT_TEXT: Color32 = Color32::from_rgb(92, 101, 120);
/// The dark round button in the middle, and its color under the mouse.
const HUB_FILL: Color32 = Color32::from_rgb(31, 41, 55);
const HUB_HOT: Color32 = Color32::from_rgb(51, 63, 82);
const PILL: Color32 = Color32::from_rgb(234, 236, 242);
const ACCENT: Color32 = Color32::from_rgb(88, 86, 238);
const ACCENT_TEXT: Color32 = Color32::from_rgb(52, 92, 220);
const ACCENT_FILL: Color32 = Color32::from_rgb(238, 240, 255);
/// Gap between the tiles and between the tiles and the hub, and tile corner radius.
const GAP: f32 = 7.0;
const TILE_INNER: f32 = HUB + 13.0;
const TILE_OUTER: f32 = DISC - 9.0;
const CORNER: f32 = 12.0;

/// Hovering this long opens a sub-ring (or goes back, over the hub).
const HOVER_OPEN: f64 = 0.16;
const HOVER_BACK: f64 = 0.35;
/// Ring change animation. Input is ignored while it runs, so a click aimed at
/// the old ring cannot land on the new one.
const TRANSITION: f64 = 0.30;
/// The pointer usually rests on a slice of the new ring. A click only counts
/// after it moved or this long, in case it was meant for the previous ring.
const SETTLE: f64 = 0.7;
const CLOSING: f64 = 0.12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ring {
    Main,
    Image,
    /// What can be done with an image that is already open.
    Edit,
    Video,
    App,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Tool(Tool),
    Video(VideoTool),
    Screenshot,
    Shortcut,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Open(Ring),
    Run(Action),
    /// Shown dimmed: not implemented yet.
    Soon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Image,
    Video,
    Pdf,
    Docs,
    Crop,
    Resize,
    Convert,
    Draw,
    Screenshot,
    Cut,
    Frame,
    Keyboard,
    Power,
}

pub struct Item {
    icon: Icon,
    label: &'static str,
    kind: Kind,
}

const fn item(icon: Icon, label: &'static str, kind: Kind) -> Item {
    Item { icon, label, kind }
}

fn items(ring: Ring) -> &'static [Item] {
    match ring {
        Ring::Main => {
            const {
                &[
                    item(Icon::Image, "Image", Kind::Open(Ring::Image)),
                    item(Icon::Video, "Video", Kind::Open(Ring::Video)),
                    item(Icon::Pdf, "PDF", Kind::Soon),
                    item(Icon::Docs, "Docs", Kind::Soon),
                ]
            }
        }
        Ring::Image => {
            const {
                &[
                    item(Icon::Crop, "Crop", Kind::Run(Action::Tool(Tool::Crop))),
                    item(Icon::Resize, "Resize", Kind::Run(Action::Tool(Tool::Resize))),
                    item(Icon::Convert, "Convert", Kind::Run(Action::Tool(Tool::Convert))),
                    item(Icon::Draw, "Draw", Kind::Run(Action::Tool(Tool::Draw))),
                    item(Icon::Screenshot, "Screenshot", Kind::Run(Action::Screenshot)),
                ]
            }
        }
        // The same without Screenshot, which comes last.
        Ring::Edit => items(Ring::Image).split_last().map_or(&[], |(_, rest)| rest),
        Ring::Video => {
            const {
                &[
                    item(Icon::Cut, "Cut", Kind::Run(Action::Video(VideoTool::Cut))),
                    item(Icon::Frame, "Frame", Kind::Run(Action::Video(VideoTool::Frame))),
                    item(Icon::Convert, "Convert", Kind::Run(Action::Video(VideoTool::Convert))),
                ]
            }
        }
        Ring::App => {
            const {
                &[
                    item(Icon::Keyboard, "Shortcut", Kind::Run(Action::Shortcut)),
                    item(Icon::Power, "Quit", Kind::Run(Action::Quit)),
                ]
            }
        }
    }
}

fn parent(ring: Ring) -> Option<Ring> {
    match ring {
        Ring::Main | Ring::Edit => None,
        Ring::Image | Ring::Video | Ring::App => Some(Ring::Main),
    }
}

/// Middle of slice `i`. The first one points up, the rest follow clockwise.
fn angle(ring: Ring, i: usize) -> f32 {
    -FRAC_PI_2 + slice_width(ring) * i as f32
}

fn slice_width(ring: Ring) -> f32 {
    TAU / items(ring).len() as f32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Hub,
    Slice(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    None,
    Chosen(Action),
    Dismissed,
}

pub struct RadialMenu {
    root: Ring,
    ring: Ring,
    /// Ring being animated out, and whether we went deeper (true) or back.
    previous: Option<(Ring, bool)>,
    previous_glow: [f32; 8],
    changed_at: f64,
    hover: Option<(Target, f64)>,
    /// Pointer position when the ring changed; hovering counts once it moves.
    rest: Option<Vec2>,
    moved: bool,
    closing_at: Option<f64>,
    glow: [f32; 8],
    last_time: f64,
}

impl RadialMenu {
    pub fn new(root: Ring, now: f64) -> Self {
        Self {
            root,
            ring: root,
            previous: None,
            previous_glow: [0.0; 8],
            changed_at: now,
            hover: None,
            rest: None,
            moved: false,
            closing_at: None,
            glow: [0.0; 8],
            last_time: now,
        }
    }

    pub fn close(&mut self, now: f64) {
        self.closing_at.get_or_insert(now);
    }

    pub fn is_closing(&self) -> bool {
        self.closing_at.is_some()
    }

    pub fn is_closed(&self, now: f64) -> bool {
        self.closing_at.is_some_and(|t| now - t >= CLOSING)
    }

    fn go(&mut self, ring: Ring, deeper: bool, now: f64) {
        self.previous = Some((self.ring, deeper));
        self.ring = ring;
        self.changed_at = now;
        self.hover = None;
        self.rest = None;
        self.moved = false;
        self.previous_glow = std::mem::take(&mut self.glow);
    }

    /// Click on the center: settings on the main ring, otherwise back or close.
    fn hub(&mut self, now: f64) -> Outcome {
        if self.ring == Ring::Main {
            self.go(Ring::App, true, now);
            return Outcome::None;
        }
        self.back(now)
    }

    fn back(&mut self, now: f64) -> Outcome {
        match parent(self.ring) {
            Some(p) if self.ring != self.root => {
                self.go(p, false, now);
                Outcome::None
            }
            _ => Outcome::Dismissed,
        }
    }

    fn target_at(&self, pointer: Vec2) -> Option<Target> {
        let r = pointer.length();
        if r <= HUB {
            return Some(Target::Hub);
        }
        if r > DISC {
            return None;
        }
        let width = slice_width(self.ring);
        let from_first = (pointer.angle() + FRAC_PI_2 + width / 2.0).rem_euclid(TAU);
        let i = (from_first / width) as usize;
        Some(Target::Slice(i.min(items(self.ring).len() - 1)))
    }

    /// Advance the menu. `pointer` is relative to the menu center.
    fn step(&mut self, now: f64, pointer: Option<Vec2>, clicked: bool) -> Outcome {
        if self.is_closing() {
            return Outcome::None;
        }
        if let Some(p) = pointer {
            let rest = *self.rest.get_or_insert(p);
            self.moved |= (p - rest).length() > 4.0;
        }
        if now - self.changed_at < TRANSITION {
            return Outcome::None;
        }
        let target = pointer.and_then(|p| self.target_at(p));

        let settled = self.moved || self.previous.is_none() || now - self.changed_at >= SETTLE;
        if clicked && settled {
            return match target {
                Some(Target::Hub) => self.hub(now),
                Some(Target::Slice(i)) => match items(self.ring)[i].kind {
                    Kind::Open(ring) => {
                        self.go(ring, true, now);
                        Outcome::None
                    }
                    Kind::Run(action) => Outcome::Chosen(action),
                    Kind::Soon => Outcome::None,
                },
                None if pointer.is_some_and(|p| p.length() > DISC) => Outcome::Dismissed,
                None => Outcome::None,
            };
        }

        match (target, self.hover) {
            (None, _) => self.hover = None,
            (Some(t), Some((old, _))) if t == old => {}
            (Some(t), _) => self.hover = Some((t, now)),
        }
        if let (true, Some((target, since))) = (self.moved, self.hover) {
            match target {
                Target::Slice(i) if now - since >= HOVER_OPEN => {
                    if let Kind::Open(ring) = items(self.ring)[i].kind {
                        self.go(ring, true, now);
                    }
                }
                Target::Hub if now - since >= HOVER_BACK && self.ring != self.root => {
                    self.back(now);
                }
                _ => {}
            }
        }
        Outcome::None
    }

    /// Handle input and paint.
    pub fn show(&mut self, ui: &mut Ui, center: Pos2) -> Outcome {
        let (now, pointer, clicked) = ui.input(|i| {
            (
                i.time,
                i.pointer.latest_pos().map(|p| p - center),
                i.pointer.primary_released(),
            )
        });
        let outcome = self.step(now, pointer, clicked);
        self.paint(ui.painter(), center, now, pointer);
        ui.ctx().request_repaint();
        outcome
    }

    fn paint(&mut self, p: &Painter, c: Pos2, now: f64, pointer: Option<Vec2>) {
        let fade = self
            .closing_at
            .map_or(1.0, |t| 1.0 - ((now - t) / CLOSING).clamp(0.0, 1.0) as f32);
        let t = ((now - self.changed_at) / TRANSITION).clamp(0.0, 1.0) as f32;
        let e = ease_out(t);

        // Smooth hover highlight, independent of frame rate.
        let dt = (now - self.last_time).clamp(0.0, 0.1) as f32;
        self.last_time = now;
        let hovered = pointer.and_then(|v| self.target_at(v)).filter(|_| t >= 1.0);
        for (i, glow) in self.glow.iter_mut().enumerate() {
            let goal = f32::from(u8::from(hovered == Some(Target::Slice(i))));
            *glow += (goal - *glow) * (1.0 - (-18.0 * dt).exp());
        }

        // Rings are stacked: a sub-ring grows out of the hub over its parent,
        // and shrinks back into it.
        let full = DISC * (0.9 + 0.1 * fade);
        let grown = HUB + (full - HUB) * e;
        let shrunk = full - (full - HUB) * e;
        let bottom = if self.previous.is_none() { grown } else { full };
        circle_shadow(p, c, bottom, 24.0, 0.45 * fade * (bottom / DISC));
        match self.previous.filter(|_| t < 1.0) {
            None => paint_ring(p, c, self.ring, bottom, fade, &self.glow),
            Some((old, true)) => {
                paint_ring(p, c, old, full, fade, &self.previous_glow);
                paint_ring(p, c, self.ring, grown, fade, &self.glow);
            }
            Some((old, false)) => {
                paint_ring(p, c, self.ring, full, fade, &self.glow);
                paint_ring(p, c, old, shrunk, fade, &self.previous_glow);
            }
        }

        // Dark hub floating in the base's well, like a soft button.
        let hot = hovered == Some(Target::Hub);
        let hub = HUB * (0.9 + 0.1 * fade);
        circle_shadow(p, c, hub, 14.0, 0.35 * fade);
        let fill = if hot { HUB_HOT } else { HUB_FILL };
        p.circle_filled(c, hub, fill.gamma_multiply(fade));
        if hot {
            p.circle_stroke(c, hub + 2.0, Stroke::new(4.0_f32, ACCENT.gamma_multiply(0.18 * fade)));
            p.circle_stroke(c, hub, Stroke::new(2.0_f32, ACCENT.gamma_multiply(fade)));
        }
        let ink = SURFACE.gamma_multiply(fade);
        match self.ring {
            Ring::Main => gear(p, c, 11.0, ink),
            ring if ring == self.root => cross(p, c, 8.0, ink),
            _ => back_arrow(p, c, 10.0, ink),
        }
    }
}

fn paint_ring(p: &Painter, c: Pos2, ring: Ring, radius: f32, alpha: f32, glow: &[f32; 8]) {
    let k = radius / DISC;
    p.circle(c, radius, BASE.gamma_multiply(alpha), Stroke::new(1.0_f32, BASE_EDGE.gamma_multiply(alpha)));
    let half = slice_width(ring) / 2.0;
    // Labels keep their size, so they only appear once there is room.
    let text = alpha * ((k - 0.6) / 0.4).clamp(0.0, 1.0);
    let n = items(ring).len();
    for (i, it) in items(ring).iter().enumerate() {
        let middle = angle(ring, i);
        let soon = it.kind == Kind::Soon;
        let hot = if soon { 0.0 } else { glow[i] };
        let tile = |grow: f32| tile_outline(c, middle - half, middle + half, n, k, grow);

        // soft drop shadow, then the tile itself
        for (grow, a) in [(5.0, 0.025), (2.5, 0.04), (1.0, 0.05)] {
            let pts: Vec<Pos2> = tile(grow).into_iter().map(|q| q + vec2(0.0, 2.5 * k)).collect();
            fill_tile(p, &pts, Color32::from_black_alpha((a * 255.0 * alpha) as u8));
        }
        let outline = tile(0.0);
        let fill = lerp_color(SURFACE, ACCENT_FILL, hot).gamma_multiply(alpha);
        fill_tile(p, &outline, fill);
        if hot > 0.01 {
            // glowing accent rim
            p.add(PathShape::closed_line(tile(1.5), Stroke::new(5.0_f32, ACCENT.gamma_multiply(0.15 * hot * alpha))));
            p.add(PathShape::closed_line(outline, Stroke::new(2.2_f32, ACCENT.gamma_multiply(hot * alpha))));
        } else {
            p.add(PathShape::closed_line(outline, Stroke::new(1.0_f32, TILE_EDGE.gamma_multiply(alpha))));
        }

        let label_ink = if soon { SOFT_TEXT } else { lerp_color(TEXT, ACCENT_TEXT, hot) }.gamma_multiply(text);
        let icon_ink = if soon { SOFT_TEXT } else { lerp_color(TEXT, ACCENT_TEXT, hot) }.gamma_multiply(text);
        let pos = c + Vec2::angled(middle) * LABEL * k;
        let dy = if soon { -6.0 } else { 0.0 };
        draw_icon(p, pos + vec2(0.0, dy - 12.0), it.icon, icon_ink);
        p.text(pos + vec2(0.0, dy + 13.0), Align2::CENTER_CENTER, it.label, FontId::proportional(14.0), label_ink);
        if soon {
            let at = pos + vec2(0.0, dy + 31.0);
            let pill = Rect::from_center_size(at, vec2(36.0, 15.0));
            p.rect_filled(pill, Rounding::same(7.5), PILL.gamma_multiply(text));
            p.text(at, Align2::CENTER_CENTER, "soon", FontId::proportional(10.0), SOFT_TEXT.gamma_multiply(text));
        }
    }
}

/// Outline of one tile: an annular sector between `from` and `to` with straight gaps of
/// constant width to its neighbours and rounded corners. `grow` inflates it (for shadows).
fn tile_outline(c: Pos2, from: f32, to: f32, count: usize, k: f32, grow: f32) -> Vec<Pos2> {
    let ri = TILE_INNER * k - grow;
    let ro = TILE_OUTER * k + grow;
    let g = if count > 1 { (GAP * k / 2.0 - grow).max(0.0) } else { 0.0 };
    let r = (CORNER * k + grow).min((ro - ri) / 3.0);
    let full_circle = count <= 1;
    // point at radius `rho` on the straight edge parallel to the ray at `edge`, pushed inward
    let side = |edge: f32, sign: f32, rho: f32| {
        let a = edge + sign * (g / rho.max(1.0)).clamp(-1.0, 1.0).asin();
        c + Vec2::angled(a) * rho
    };
    let arc = |rho: f32, a0: f32, a1: f32, out: &mut Vec<Pos2>| {
        let steps = ((a1 - a0).abs() * rho / 4.0).ceil().max(2.0) as usize;
        for s in 0..=steps {
            let a = a0 + (a1 - a0) * s as f32 / steps as f32;
            out.push(c + Vec2::angled(a) * rho);
        }
    };
    if full_circle {
        let mut pts = Vec::new();
        arc(ro, 0.0, TAU, &mut pts);
        return pts;
    }
    let quad = |a: Pos2, ctrl: Pos2, b: Pos2, out: &mut Vec<Pos2>| {
        for s in 1..8 {
            let t = s as f32 / 8.0;
            let u = 1.0 - t;
            out.push(pos2(
                u * u * a.x + 2.0 * u * t * ctrl.x + t * t * b.x,
                u * u * a.y + 2.0 * u * t * ctrl.y + t * t * b.y,
            ));
        }
    };
    let angle_at = |p: Pos2| (p - c).angle();
    // corners (sharp) and the points where the rounding starts on each edge
    let o0 = side(from, 1.0, ro);
    let o1 = side(to, -1.0, ro);
    let i0 = side(from, 1.0, ri);
    let i1 = side(to, -1.0, ri);
    let oa0 = angle_at(o0) + r / ro;
    let oa1 = unwrap_after(angle_at(o1), oa0) - r / ro;
    let ia1 = unwrap_after(angle_at(i1), angle_at(i0)) - r / ri;
    let ia0 = angle_at(i0) + r / ri;

    let mut pts = Vec::new();
    arc(ro, oa0, oa1, &mut pts);
    quad(c + Vec2::angled(oa1) * ro, o1, side(to, -1.0, ro - r), &mut pts);
    pts.push(side(to, -1.0, ri + r));
    quad(side(to, -1.0, ri + r), i1, c + Vec2::angled(ia1) * ri, &mut pts);
    arc(ri, ia1, ia0, &mut pts);
    quad(c + Vec2::angled(ia0) * ri, i0, side(from, 1.0, ri + r), &mut pts);
    pts.push(side(from, 1.0, ro - r));
    quad(side(from, 1.0, ro - r), o0, c + Vec2::angled(oa0) * ro, &mut pts);
    pts
}

/// `a` shifted by whole turns so it is not smaller than `base`.
fn unwrap_after(a: f32, base: f32) -> f32 {
    let mut a = a;
    while a < base {
        a += TAU;
    }
    while a - base > TAU {
        a -= TAU;
    }
    a
}

/// Fill a tile outline. Tiles are not convex (the inner edge curves in), so split the outline
/// into its outer and inner halves and stitch a triangle strip between them.
fn fill_tile(p: &Painter, pts: &[Pos2], fill: Color32) {
    if pts.len() < 4 || fill.a() == 0 {
        return;
    }
    let c = pts.iter().fold(Vec2::ZERO, |acc, q| acc + q.to_vec2()) / pts.len() as f32;
    let center = c.to_pos2();
    // closed full ring (single tile): a simple fan works
    let n = pts.len();
    let far = |q: &Pos2| (*q - center).length();
    let max_r = pts.iter().map(far).fold(0.0, f32::max);
    let min_r = pts.iter().map(far).fold(f32::MAX, f32::min);
    let mut mesh = Mesh::default();
    if max_r - min_r < 1.0 {
        mesh.colored_vertex(center, fill);
        for (i, q) in pts.iter().enumerate() {
            mesh.colored_vertex(*q, fill);
            mesh.add_triangle(0, i as u32 + 1, ((i + 1) % n) as u32 + 1);
        }
        p.add(mesh);
        return;
    }
    // Two chains from the middle of one straight side to the middle of the other.
    // The straight sides are the points `ro - r` and `ri + r` pushed explicitly: find the
    // longest two segments, they are the straight sides.
    let mut seg: Vec<(f32, usize)> = (0..n).map(|i| ((pts[(i + 1) % n] - pts[i]).length(), i)).collect();
    seg.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut s1, mut s2) = (seg[0].1, seg[1].1);
    if s1 > s2 {
        std::mem::swap(&mut s1, &mut s2);
    }
    let mid = |i: usize| pts[i] + (pts[(i + 1) % n] - pts[i]) * 0.5;
    let mut a = vec![mid(s1)];
    a.extend_from_slice(&pts[s1 + 1..=s2]);
    a.push(mid(s2));
    let mut b = vec![mid(s1)];
    b.extend(pts[..=s1].iter().rev().copied());
    b.extend(pts[s2 + 1..].iter().rev().copied());
    b.push(mid(s2));
    let (a, b) = (resample(&a, 64), resample(&b, 64));
    for i in 0..a.len() {
        mesh.colored_vertex(a[i], fill);
        mesh.colored_vertex(b[i], fill);
        if i > 0 {
            let j = 2 * i as u32;
            mesh.add_triangle(j - 2, j - 1, j);
            mesh.add_triangle(j - 1, j + 1, j);
        }
    }
    p.add(mesh);
}

fn resample(line: &[Pos2], count: usize) -> Vec<Pos2> {
    let mut len = vec![0.0];
    for w in line.windows(2) {
        len.push(len.last().unwrap() + (w[1] - w[0]).length());
    }
    let total = *len.last().unwrap();
    let mut out = Vec::with_capacity(count);
    let mut j = 0;
    for s in 0..count {
        let d = total * s as f32 / (count - 1) as f32;
        while j + 2 < len.len() && len[j + 1] < d {
            j += 1;
        }
        let span = (len[j + 1] - len[j]).max(1e-4);
        out.push(line[j] + (line[j + 1] - line[j]) * ((d - len[j]) / span).clamp(0.0, 1.0));
    }
    out
}

// ---------------------------------------------------------------------------- line icons

fn draw_icon(p: &Painter, c: Pos2, icon: Icon, ink: Color32) {
    let st = Stroke::new(2.0_f32, ink);
    let rr = |p: &Painter, r: Rect| p.rect_stroke(r, Rounding::same(3.5), st);
    match icon {
        Icon::Image => {
            let r = Rect::from_center_size(c, vec2(26.0, 21.0));
            rr(p, r);
            p.circle_filled(r.min + vec2(7.5, 7.0), 2.4, ink);
            // Two filled mountains.
            for shape in [
                [(-12.0, 9.5), (-12.0, 5.5), (-6.0, 0.0), (1.0, 6.5), (1.0, 9.5)],
                [(-3.0, 9.5), (-3.0, 7.5), (6.0, -1.5), (12.0, 4.5), (12.0, 9.5)],
            ] {
                let points = shape.iter().map(|&(x, y)| c + vec2(x, y)).collect();
                p.add(Shape::convex_polygon(points, ink, Stroke::NONE));
            }
        }
        Icon::Video => {
            let body = Rect::from_min_size(c + vec2(-12.0, -4.0), vec2(24.0, 15.0));
            rr(p, body);
            let a = c + vec2(-12.0, -6.0);
            let b = c + vec2(11.0, -12.0);
            p.add(Shape::convex_polygon(vec![a, b, b + vec2(0.8, 4.5), a + vec2(0.8, 4.5)], Color32::TRANSPARENT, st));
            for t in [0.3f32, 0.55, 0.8] {
                let q = a + (b - a) * t;
                p.line_segment([q + vec2(0.0, 4.4), q + vec2(3.0, 0.0)], st);
            }
            p.line_segment([body.min + vec2(0.0, 5.0), body.right_top() + vec2(0.0, 5.0)], Stroke::new(1.4_f32, ink));
        }
        Icon::Docs | Icon::Pdf => {
            let (w, h, fold) = (20.0, 25.0, 7.0);
            let tl = c + vec2(-w / 2.0, -h / 2.0);
            let pts = vec![
                tl,
                tl + vec2(w - fold, 0.0),
                tl + vec2(w, fold),
                tl + vec2(w, h),
                tl + vec2(0.0, h),
            ];
            p.add(PathShape::closed_line(pts, st));
            p.add(Shape::line(vec![tl + vec2(w - fold, 0.0), tl + vec2(w - fold, fold), tl + vec2(w, fold)], st));
            if icon == Icon::Docs {
                for (y, len) in [(12.0, 11.0), (16.5, 11.0), (21.0, 7.0)] {
                    p.line_segment([tl + vec2(4.5, y), tl + vec2(4.5 + len, y)], Stroke::new(1.6_f32, ink));
                }
            } else {
                p.text(c + vec2(0.0, 4.0), Align2::CENTER_CENTER, "PDF", FontId::proportional(7.5), ink);
            }
        }
        Icon::Crop => {
            p.add(Shape::line(vec![c + vec2(-7.0, -13.0), c + vec2(-7.0, 7.0), c + vec2(13.0, 7.0)], st));
            p.add(Shape::line(vec![c + vec2(-13.0, -7.0), c + vec2(7.0, -7.0), c + vec2(7.0, 13.0)], st));
        }
        Icon::Resize => {
            p.rect_stroke(Rect::from_center_size(c + vec2(-4.0, 4.0), vec2(14.0, 14.0)), Rounding::same(2.5), st);
            let (a, b) = (c + vec2(0.0, 0.0), c + vec2(11.0, -11.0));
            p.line_segment([a, b], st);
            p.add(Shape::line(vec![b + vec2(-6.5, 0.0), b, b + vec2(0.0, 6.5)], st));
        }
        Icon::Convert => {
            arc_arrow(p, c, 10.0, -2.6, -0.2, ink);
            arc_arrow(p, c, 10.0, 0.55, 2.95, ink);
        }
        Icon::Draw => {
            // A pencil: body, then its sharpened end.
            let at = |along: f32, across: f32| c + vec2(along + across, across - along) * std::f32::consts::FRAC_1_SQRT_2;
            p.add(PathShape::closed_line(
                vec![at(14.0, -4.0), at(14.0, 4.0), at(-8.0, 4.0), at(-15.0, 0.0), at(-8.0, -4.0)],
                st,
            ));
            p.line_segment([at(9.0, -4.0), at(9.0, 4.0)], st);
        }
        Icon::Screenshot => {
            let r = Rect::from_center_size(c + vec2(0.0, 1.5), vec2(27.0, 19.0));
            rr(p, r);
            p.add(Shape::line(
                vec![r.min + vec2(8.0, 0.0), r.min + vec2(10.5, -4.0), r.min + vec2(16.5, -4.0), r.min + vec2(19.0, 0.0)],
                st,
            ));
            p.circle_stroke(r.center(), 5.0, st);
        }
        Icon::Cut => {
            // Scissors
            for side in [-1.0f32, 1.0] {
                p.circle_stroke(c + vec2(side * 7.0, 8.5), 4.0, st);
                p.line_segment([c + vec2(side * 4.8, 5.0), c + vec2(-side * 6.5, -13.0)], st);
            }
        }
        Icon::Frame => {
            // A strip of film
            let r = Rect::from_center_size(c, vec2(27.0, 21.0));
            rr(p, r);
            for x in [r.min.x + 6.0, r.max.x - 6.0] {
                p.vline(x, r.y_range(), Stroke::new(1.6_f32, ink));
            }
            for y in [-5.0, 0.0, 5.0] {
                for x in [r.min.x + 3.0, r.max.x - 3.0] {
                    p.circle_filled(pos2(x, c.y + y), 1.1, ink);
                }
            }
        }
        Icon::Keyboard => {
            let r = Rect::from_center_size(c, vec2(28.0, 18.0));
            rr(p, r);
            for row in 0..2 {
                for col in 0..5 {
                    p.circle_filled(r.min + vec2(5.5 + col as f32 * 4.3, 5.5 + row as f32 * 4.0), 1.1, ink);
                }
            }
            p.line_segment([r.min + vec2(8.0, 13.5), r.min + vec2(20.0, 13.5)], st);
        }
        Icon::Power => {
            let pts: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let a = -1.0f32 + (TAU - 2.0 * 0.95) * i as f32 / 24.0 - FRAC_PI_2 + 2.0 * 0.95 - 1.0;
                    c + Vec2::angled(a) * 11.0
                })
                .collect();
            p.add(Shape::line(pts, st));
            p.line_segment([c + vec2(0.0, -13.0), c + vec2(0.0, -2.0)], st);
        }
    }
}

fn arc_arrow(p: &Painter, c: Pos2, r: f32, a0: f32, a1: f32, ink: Color32) {
    let st = Stroke::new(2.0_f32, ink);
    let pts: Vec<Pos2> = (0..=16).map(|i| c + Vec2::angled(a0 + (a1 - a0) * i as f32 / 16.0) * r).collect();
    let tip = *pts.last().unwrap();
    let dir = (tip - pts[pts.len() - 2]).normalized();
    let n = vec2(-dir.y, dir.x);
    p.add(Shape::line(pts, st));
    p.add(Shape::line(vec![tip - dir * 5.0 + n * 4.0, tip, tip - dir * 5.0 - n * 4.0], st));
}

fn gear(p: &Painter, c: Pos2, r: f32, ink: Color32) {
    let st = Stroke::new(2.0_f32, ink);
    // outline alternating between tooth tips and the body
    let teeth = 8;
    let mut pts = Vec::new();
    for i in 0..teeth {
        let base = TAU * i as f32 / teeth as f32;
        let w = TAU / teeth as f32;
        for (da, rad) in [(-0.30, r * 0.78), (-0.17, r), (0.17, r), (0.30, r * 0.78)] {
            pts.push(c + Vec2::angled(base + da * w * 1.6) * rad);
        }
    }
    p.add(PathShape::closed_line(pts, st));
    p.circle_stroke(c, r * 0.36, st);
}

fn cross(p: &Painter, c: Pos2, r: f32, ink: Color32) {
    let st = Stroke::new(2.2_f32, ink);
    p.line_segment([c + vec2(-r, -r), c + vec2(r, r)], st);
    p.line_segment([c + vec2(-r, r), c + vec2(r, -r)], st);
}

fn back_arrow(p: &Painter, c: Pos2, r: f32, ink: Color32) {
    let st = Stroke::new(2.2_f32, ink);
    p.line_segment([c + vec2(-r, 0.0), c + vec2(r, 0.0)], st);
    p.add(Shape::line(vec![c + vec2(-r * 0.3, -r * 0.7), c + vec2(-r, 0.0), c + vec2(-r * 0.3, r * 0.7)], st));
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Ring; 5] = [Ring::Main, Ring::Image, Ring::Edit, Ring::Video, Ring::App];

    /// Menu whose opening animation is over, pointer resting on the hub.
    fn ready() -> RadialMenu {
        let mut m = RadialMenu::new(Ring::Main, 0.0);
        m.step(0.0, Some(Vec2::ZERO), false);
        m
    }

    fn find(ring: Ring, label: &str) -> Vec2 {
        let i = items(ring).iter().position(|it| it.label == label).unwrap();
        Vec2::angled(angle(ring, i)) * LABEL
    }

    #[test]
    fn slices_cover_the_circle_without_gaps() {
        for ring in ALL {
            assert!(items(ring).len() <= 8, "glow has 8 slots");
            let m = RadialMenu::new(ring, 0.0);
            for i in 0..items(ring).len() {
                let near = slice_width(ring) / 2.0 - 0.01;
                for a in [-near, 0.0, near] {
                    for r in [HUB + 1.0, LABEL, DISC - 1.0] {
                        let p = Vec2::angled(angle(ring, i) + a) * r;
                        assert_eq!(m.target_at(p), Some(Target::Slice(i)), "{ring:?} {i} {a}");
                    }
                }
            }
            assert_eq!(m.target_at(Vec2::ZERO), Some(Target::Hub));
            assert_eq!(m.target_at(Vec2::new(DISC + 1.0, 0.0)), None);
        }
    }

    #[test]
    fn late_click_on_the_old_slice_does_not_run_an_action() {
        let mut m = ready();
        let image = Some(find(Ring::Main, "Image"));
        m.step(1.0, image, false);
        m.step(1.2, image, false);
        assert_eq!(m.ring, Ring::Image);
        // Still aiming at "Image", but Crop is under the pointer now.
        assert_eq!(m.step(1.6, image, true), Outcome::None);
        // Waiting makes it a deliberate click.
        assert_eq!(m.step(2.0, image, true), Outcome::Chosen(Action::Tool(Tool::Crop)));
    }

    #[test]
    fn hover_opens_after_a_short_dwell() {
        let mut m = ready();
        let image = Some(find(Ring::Main, "Image"));
        m.step(1.0, image, false);
        assert_eq!(m.ring, Ring::Main);
        m.step(1.2, image, false);
        assert_eq!(m.ring, Ring::Image);
    }

    #[test]
    fn hover_never_runs_an_action() {
        let mut m = ready();
        m.step(1.0, Some(find(Ring::Main, "Image")), true);
        let crop = Some(find(Ring::Image, "Crop"));
        for i in 0..100 {
            assert_eq!(m.step(2.0 + i as f64 * 0.05, crop, false), Outcome::None);
        }
        assert_eq!(m.step(9.0, crop, true), Outcome::Chosen(Action::Tool(Tool::Crop)));
    }

    #[test]
    fn click_during_transition_is_ignored() {
        let mut m = ready();
        m.step(1.0, Some(find(Ring::Main, "Image")), true);
        assert_eq!(m.step(1.1, Some(find(Ring::Image, "Crop")), true), Outcome::None);
    }

    #[test]
    fn hub_goes_back_and_opens_settings() {
        let mut m = ready();
        m.step(1.0, Some(find(Ring::Main, "Image")), true);
        m.step(1.4, Some(find(Ring::Image, "Resize")), false);
        assert_eq!(m.step(2.0, Some(Vec2::ZERO), true), Outcome::None);
        assert_eq!(m.ring, Ring::Main);
        assert_eq!(m.step(3.0, Some(Vec2::ZERO), true), Outcome::None);
        assert_eq!(m.ring, Ring::App);
    }

    #[test]
    fn hub_closes_a_menu_that_started_deeper() {
        let mut m = RadialMenu::new(Ring::Edit, 0.0);
        assert!(items(Ring::Edit).iter().all(|it| it.kind != Kind::Run(Action::Screenshot)));
        assert_eq!(m.step(1.0, Some(Vec2::ZERO), true), Outcome::Dismissed);
    }

    #[test]
    fn resting_pointer_does_not_open_anything() {
        // Near a screen edge the menu is shifted and may appear under the pointer.
        let mut m = RadialMenu::new(Ring::Main, 0.0);
        let image = Some(find(Ring::Main, "Image"));
        for i in 0..50 {
            m.step(i as f64 * 0.1, image, false);
        }
        assert_eq!(m.ring, Ring::Main);
    }

    #[test]
    fn unfinished_options_do_nothing() {
        let mut m = ready();
        assert_eq!(m.step(1.0, Some(find(Ring::Main, "PDF")), true), Outcome::None);
        assert_eq!(m.ring, Ring::Main);
    }
}
