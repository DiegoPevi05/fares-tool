//! Drawing on the image: rectangles, ellipses and arrows that stay editable
//! (move, resize, recolor, delete) until the image is saved.

use eframe::egui::{
    epaint::EllipseShape, pos2, vec2, Color32, CursorIcon, Key, Modifiers, Painter, PointerButton,
    Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2,
};
use tool_image::{Mark, MarkShape, Point};

use crate::theme::{self, circle_shadow, INK, LINE, SURFACE};
use crate::window::{arrow, cycle, focus_line};

/// Room the tool panel needs below the image.
pub const PANEL: f32 = 144.0;
const REACH: f32 = 12.0;
const BUTTON: Vec2 = vec2(30.0, 28.0);

const COLORS: [(&str, [u8; 3]); 8] = [
    ("Red", [229, 38, 38]),
    ("Orange", [249, 130, 22]),
    ("Yellow", [250, 204, 21]),
    ("Green", [34, 170, 84]),
    ("Blue", [37, 99, 235]),
    ("Violet", [139, 63, 232]),
    ("Black", [17, 17, 17]),
    ("White", [255, 255, 255]),
];
const WIDTHS: [(&str, f32); 3] = [("Thin", 3.0), ("Medium", 6.0), ("Thick", 12.0)];

#[derive(Clone, Copy, PartialEq)]
struct Style {
    shape: MarkShape,
    color: [u8; 3],
    filled: bool,
    /// Index in `WIDTHS`
    width: usize,
}

#[derive(Clone, Copy)]
enum Grab {
    New,
    Move,
    /// Which of the two points gives the x and the y of the dragged handle.
    Handle(usize, usize),
}

struct Drag {
    grab: Grab,
    from: Point,
    /// The mark before dragging
    mark: Mark,
}

pub struct Marks {
    list: Vec<Mark>,
    undo: Vec<Vec<Mark>>,
    selected: Option<usize>,
    style: Style,
    drag: Option<Drag>,
    size: Point,
    /// Moved with the keyboard last, and when
    nudged: Option<(usize, f64)>,
}

/// Moves with the keyboard closer together than this are undone together.
const TOGETHER: f64 = 1.0;

impl Marks {
    pub fn new() -> Self {
        let style = Style { shape: MarkShape::Rect, color: COLORS[0].1, filled: false, width: 1 };
        Self { list: vec![], undo: vec![], selected: None, style, drag: None, size: [1.0; 2], nudged: None }
    }

    /// Start over on another image; color and shape stay chosen.
    pub fn reset(&mut self, [w, h]: [u32; 2]) {
        *self = Self { style: self.style, size: [w as f32, h as f32], ..Self::new() };
    }

    pub fn list(&self) -> &[Mark] {
        &self.list
    }

    pub fn deselect(&mut self) {
        self.selected = None;
        self.drag = None;
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Lines keep a similar look on small captures and on large photos.
    fn width(&self, i: usize) -> f32 {
        WIDTHS[i].1 * (self.size[0].max(self.size[1]) / 1200.0).max(1.0)
    }

    fn remember(&mut self) {
        self.undo.push(self.list.clone());
    }

    fn undo(&mut self) {
        if let Some(list) = self.undo.pop() {
            self.list = list;
            self.nudged = None;
            self.deselect();
        }
    }

    fn delete(&mut self) {
        if let Some(i) = self.selected {
            self.remember();
            self.list.remove(i);
            self.deselect();
        }
    }

    fn select(&mut self, i: usize) {
        self.selected = Some(i);
        let m = self.list[i];
        let width = (0..WIDTHS.len())
            .min_by(|&a, &b| {
                let off = |i| (self.width(i) - m.width).abs();
                off(a).total_cmp(&off(b))
            })
            .unwrap_or(1);
        self.style = Style { shape: m.shape, color: m.color, filled: m.filled, width };
    }

    /// Drawing without the mouse.
    pub fn key(&mut self, key: Key, m: Modifiers, now: f64) {
        if self.drag.is_some() || m.command && arrow(key).is_none() {
            return;
        }
        let mut style = self.style;
        match key {
            Key::Num1 => style.shape = MarkShape::Rect,
            Key::Num2 => style.shape = MarkShape::Ellipse,
            Key::Num3 => style.shape = MarkShape::Arrow,
            Key::C => style.color = cycle(&COLORS.map(|c| c.1), style.color, m.shift),
            Key::B => style.filled = !style.filled,
            Key::W => style.width = cycle(&[0, 1, 2], style.width, m.shift),
            Key::Space => return self.add_in_the_middle(),
            Key::N if !self.list.is_empty() => {
                let all: Vec<usize> = (0..self.list.len()).collect();
                let next = self.selected.map_or(all.len() - 1, |i| cycle(&all, i, m.shift));
                return self.select(next);
            }
            _ => {
                if let Some(way) = arrow(key) {
                    let step = if m.command { 1.0 } else { (self.size[0].max(self.size[1]) / 60.0).round().max(1.0) };
                    self.nudge(way.map(|v| v as f32 * step), m.shift, now);
                }
                return;
            }
        }
        if style != self.style {
            self.restyle(style);
        }
    }

    fn add_in_the_middle(&mut self) {
        self.remember();
        let (s, [w, h]) = (self.style, self.size);
        let mut points = [[w * 0.375, h * 0.375], [w * 0.625, h * 0.625]];
        if s.shape == MarkShape::Arrow {
            // Pointing up to the right, at the middle
            points = [[w * 0.3, h * 0.7], [w * 0.5, h * 0.5]];
        }
        let width = self.width(s.width);
        self.list.push(Mark { shape: s.shape, points, color: s.color, filled: s.filled, width });
        self.selected = Some(self.list.len() - 1);
        self.nudged = None;
    }

    /// Move the selected one, or with `resize` its second corner or the tip.
    fn nudge(&mut self, by: Point, resize: bool, now: f64) {
        let Some(i) = self.selected else { return };
        if !self.nudged.is_some_and(|(n, t)| n == i && now - t < TOGETHER) {
            self.remember();
        }
        self.nudged = Some((i, now));
        let [min, max] = self.list[i].bounds();
        let points = &mut self.list[i].points;
        for axis in 0..2 {
            if resize {
                points[1][axis] = (points[1][axis] + by[axis]).clamp(0.0, self.size[axis]);
            } else {
                let delta = by[axis].clamp(-min[axis], (self.size[axis] - max[axis]).max(-min[axis]));
                points[0][axis] += delta;
                points[1][axis] += delta;
            }
        }
    }

    /// Mouse and keyboard. `image` is where the picture is on screen, `scale`
    /// the screen points per image pixel.
    pub fn interact(&mut self, ui: &Ui, resp: &Response, image: Rect, scale: f32) {
        if !ui.ctx().wants_keyboard_input() {
            let pressed = |m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));
            if pressed(Modifiers::COMMAND, Key::Z) && self.drag.is_none() {
                self.undo();
            }
            if (pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace))
                && self.drag.is_none()
            {
                self.delete();
            }
        }

        let [w, h] = self.size;
        let px = |p: Pos2| {
            let v = (p - image.min) / scale;
            [v.x.clamp(0.0, w), v.y.clamp(0.0, h)]
        };
        let screen = |p: Point| image.min + vec2(p[0], p[1]) * scale;

        if resp.drag_started_by(PointerButton::Primary) {
            if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
                let grab = self.grab_at(origin, px(origin), screen, scale);
                self.remember();
                if let Some((i, _)) = grab {
                    self.select(i);
                } else {
                    let s = self.style;
                    self.list.push(Mark {
                        shape: s.shape,
                        points: [px(origin); 2],
                        color: s.color,
                        filled: s.filled,
                        width: self.width(s.width),
                    });
                    self.selected = Some(self.list.len() - 1);
                }
                let i = self.selected.unwrap_or(0);
                let grab = grab.map_or(Grab::New, |g| g.1);
                self.drag = Some(Drag { grab, from: px(origin), mark: self.list[i] });
            }
        }
        if let (Some(d), Some(i), Some(to)) =
            (&self.drag, self.selected, resp.interact_pointer_pos().map(px))
        {
            let (mut points, square) = (d.mark.points, ui.input(|i| i.modifiers.shift));
            match d.grab {
                Grab::Move => {
                    let [min, max] = d.mark.bounds();
                    for axis in 0..2 {
                        let delta = (to[axis] - d.from[axis])
                            .clamp(-min[axis], (self.size[axis] - max[axis]).max(-min[axis]));
                        points[0][axis] += delta;
                        points[1][axis] += delta;
                    }
                }
                Grab::New => points[1] = to,
                Grab::Handle(x, y) => {
                    points[x][0] = to[0];
                    points[y][1] = to[1];
                }
            }
            if square && matches!(d.grab, Grab::New) && d.mark.shape != MarkShape::Arrow {
                points[1] = square_corner(points, self.size);
            }
            self.list[i].points = points;
        }
        if self.drag.is_some() && (resp.drag_stopped() || !ui.input(|i| i.pointer.primary_down())) {
            let d = self.drag.take();
            if let (Some(Grab::New), Some(i)) = (d.map(|d| d.grab), self.selected) {
                // Too small to be meant.
                let [a, b] = self.list[i].points;
                if (a[0] - b[0]).hypot(a[1] - b[1]) * scale < 5.0 {
                    self.undo();
                }
            }
        }
        if resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                match self.grab_at(p, px(p), screen, scale) {
                    Some((i, _)) => self.select(i),
                    None => self.selected = None,
                }
            }
        }
        if let Some(p) = resp.hover_pos() {
            let over = self.grab_at(p, px(p), screen, scale).map(|g| g.1);
            ui.ctx().set_cursor_icon(match self.drag.as_ref().map(|d| d.grab).or(over) {
                Some(Grab::Move) => CursorIcon::Move,
                Some(Grab::Handle(..)) => CursorIcon::Grab,
                _ => CursorIcon::Crosshair,
            });
        }
    }

    /// The handle of the selected mark, or the topmost mark, under the pointer.
    fn grab_at(
        &self,
        at: Pos2,
        px: Point,
        screen: impl Fn(Point) -> Pos2,
        scale: f32,
    ) -> Option<(usize, Grab)> {
        if let Some(i) = self.selected {
            let near = handles(&self.list[i]).into_iter().find(|(p, _)| screen(*p).distance(at) <= REACH);
            if let Some((_, (x, y))) = near {
                return Some((i, Grab::Handle(x, y)));
            }
        }
        let i = self.list.iter().rposition(|m| m.covers(px, 4.0 / scale))?;
        Some((i, Grab::Move))
    }

    /// Paint the marks as they will be saved. `scale` may differ per axis
    /// while the image is being resized.
    pub fn paint(&self, p: &Painter, image: Rect, scale: Vec2) {
        let screen = |q: Point| image.min + vec2(q[0], q[1]) * scale;
        for m in &self.list {
            let color = rgb(m.color);
            let width = m.width * (scale.x + scale.y) / 2.0;
            let line = Stroke::new(width, color);
            let [min, max] = m.bounds();
            let r = Rect::from_min_max(screen(min), screen(max));
            // egui paints borders outside of the shape; saved ones are centered.
            let (inner, outer) = (r.shrink(width / 2.0), r.expand(width / 2.0));
            let solid = m.filled || inner.width() <= 0.0 || inner.height() <= 0.0;
            let (area, fill, border) =
                if solid { (outer, color, Stroke::NONE) } else { (inner, Color32::TRANSPARENT, line) };
            match m.shape {
                MarkShape::Rect => {
                    p.rect(area, 0.0, fill, border);
                }
                MarkShape::Ellipse => {
                    let radius = area.size() / 2.0;
                    p.add(EllipseShape { center: area.center(), radius, fill, stroke: border });
                }
                MarkShape::Arrow => {
                    let ([a, b], head) = m.arrow();
                    p.circle_filled(screen(a), width / 2.0, color);
                    p.line_segment([screen(a), screen(b)], line);
                    p.add(Shape::convex_polygon(head.map(screen).to_vec(), color, Stroke::NONE));
                }
            }
        }
    }

    /// Handles of the selected mark.
    pub fn paint_selection(&self, p: &Painter, image: Rect, scale: f32) {
        let Some(m) = self.selected.map(|i| &self.list[i]) else { return };
        let screen = |q: Point| image.min + vec2(q[0], q[1]) * scale;
        if m.shape == MarkShape::Ellipse {
            let [min, max] = m.bounds();
            let r = Rect::from_min_max(screen(min), screen(max));
            p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, Color32::from_black_alpha(110)));
        }
        for (q, _) in handles(m) {
            circle_shadow(p, screen(q), 5.0, 8.0, 0.6);
            p.circle_filled(screen(q), 5.0, SURFACE);
        }
    }

    /// Shape, fill, width, color, undo and delete.
    pub fn panel(&mut self, ui: &mut Ui) {
        let mut style = self.style;
        let (mut undo, mut delete) = (false, false);
        theme::panel().inner_margin(8.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            // Both rows are equally wide: 8 buttons, and 8 colors + 2 buttons.
            ui.horizontal(|ui| {
                for (shape, name) in [
                    (MarkShape::Rect, "Rectangle"),
                    (MarkShape::Ellipse, "Circle"),
                    (MarkShape::Arrow, "Arrow"),
                ] {
                    if button(ui, style.shape == shape, true, name, |p, c, ink| shape_icon(p, c, shape, ink)) {
                        style.shape = shape;
                    }
                }
                separator(ui);
                let fillable = style.shape != MarkShape::Arrow;
                for (filled, name) in [(false, "Border only"), (true, "Filled")] {
                    let on = fillable && style.filled == filled;
                    let clicked = button(ui, on, fillable, name, |p, c, ink| {
                        let r = Rect::from_center_size(c, vec2(15.0, 13.0));
                        if filled {
                            p.rect_filled(r, 2.0, ink);
                        } else {
                            p.rect_stroke(r, 2.0, Stroke::new(1.6_f32, ink));
                        }
                    });
                    if clicked {
                        style.filled = filled;
                    }
                }
                separator(ui);
                for (i, (name, w)) in WIDTHS.into_iter().enumerate() {
                    let clicked = button(ui, style.width == i, true, name, |p, c, ink| {
                        p.hline(c.x - 8.0..=c.x + 8.0, c.y, Stroke::new(w * 0.5, ink));
                    });
                    if clicked {
                        style.width = i;
                    }
                }
            });
            ui.horizontal(|ui| {
                for (name, color) in COLORS {
                    if swatch(ui, style.color == color, name, color) {
                        style.color = color;
                    }
                }
                separator(ui);
                undo = button(ui, false, !self.undo.is_empty(), "Undo (Ctrl+Z)", undo_icon);
                delete = button(ui, false, self.selected.is_some(), "Delete (Del)", trash_icon);
            });
        });
        if style != self.style {
            self.restyle(style);
        }
        if undo {
            self.undo();
        }
        if delete {
            self.delete();
        }
    }

    /// Use `style` from now on, and for the selected mark.
    fn restyle(&mut self, style: Style) {
        if style.shape != self.style.shape {
            // Another shape means drawing a new one.
            self.selected = None;
        }
        self.style = style;
        if let Some(i) = self.selected {
            self.remember();
            let width = self.width(style.width);
            let m = &mut self.list[i];
            (m.color, m.filled, m.width) = (style.color, style.filled, width);
        }
    }
}

fn handles(m: &Mark) -> Vec<(Point, (usize, usize))> {
    let corners: &[(usize, usize)] = match m.shape {
        MarkShape::Arrow => &[(0, 0), (1, 1)],
        _ => &[(0, 0), (1, 0), (1, 1), (0, 1)],
    };
    corners.iter().map(|&(x, y)| ([m.points[x][0], m.points[y][1]], (x, y))).collect()
}

/// Second corner moved so both sides are equal, inside the image.
fn square_corner([a, b]: [Point; 2], size: Point) -> Point {
    let sign = [0, 1].map(|i| if b[i] < a[i] { -1.0 } else { 1.0 });
    let room = |i: usize| if sign[i] < 0.0 { a[i] } else { size[i] - a[i] };
    let side = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).min(room(0)).min(room(1));
    [a[0] + sign[0] * side, a[1] + sign[1] * side]
}

fn rgb([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub fn separator(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(5.0, BUTTON.y), Sense::hover());
    ui.painter().vline(r.center().x, r.y_range().shrink(5.0), Stroke::new(1.0_f32, LINE));
}

pub fn button(
    ui: &mut Ui,
    on: bool,
    enabled: bool,
    name: &str,
    icon: impl FnOnce(&Painter, Pos2, Color32),
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (r, resp) = ui.allocate_exact_size(BUTTON, sense);
    let (fill, ink) = match (on, enabled && resp.hovered()) {
        _ if !enabled => (SURFACE, Color32::from_gray(195)),
        (true, _) => (INK, SURFACE),
        (false, true) => (Color32::from_gray(232), INK),
        (false, false) => (SURFACE, INK),
    };
    ui.painter().rect_filled(r, 6.0, fill);
    icon(ui.painter(), r.center(), ink);
    focus_line(ui, &resp, 7.0);
    resp.on_hover_text(name).clicked()
}

fn swatch(ui: &mut Ui, on: bool, name: &str, color: [u8; 3]) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(22.0, BUTTON.y), Sense::click());
    let (c, p) = (r.center(), ui.painter());
    if on || resp.hovered() {
        let ring = if on { INK } else { Color32::from_gray(190) };
        p.circle_stroke(c, 10.0, Stroke::new(1.6_f32, ring));
    }
    p.circle(c, 7.0, rgb(color), Stroke::new(1.0_f32, Color32::from_black_alpha(50)));
    focus_line(ui, &resp, 7.0);
    resp.on_hover_text(name).clicked()
}

fn shape_icon(p: &Painter, c: Pos2, shape: MarkShape, ink: Color32) {
    let st = Stroke::new(1.8_f32, ink);
    match shape {
        MarkShape::Rect => {
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 13.0)), 1.0, st);
        }
        MarkShape::Ellipse => {
            p.circle_stroke(c, 7.5, st);
        }
        MarkShape::Arrow => {
            let (a, b) = (c + vec2(-7.0, 7.0), c + vec2(7.0, -7.0));
            p.line_segment([a, b], st);
            p.add(Shape::line(vec![b + vec2(-7.5, 0.0), b, b + vec2(0.0, 7.5)], st));
        }
    }
}

pub fn undo_icon(p: &Painter, c: Pos2, ink: Color32) {
    let st = Stroke::new(1.8_f32, ink);
    let mut line = vec![c + vec2(-7.0, -3.0), c + vec2(2.0, -3.0)];
    line.extend((0..=8).map(|i| {
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 8.0;
        c + vec2(2.0, 1.5) + Vec2::angled(a) * 4.5
    }));
    line.push(c + vec2(-3.0, 6.0));
    p.add(Shape::line(line, st));
    p.add(Shape::line(vec![c + vec2(-3.5, -7.0), c + vec2(-7.5, -3.0), c + vec2(-3.5, 1.0)], st));
}

pub fn trash_icon(p: &Painter, c: Pos2, ink: Color32) {
    let st = Stroke::new(1.6_f32, ink);
    let at = |x: f32, y: f32| pos2(c.x + x, c.y + y);
    p.line_segment([at(-7.0, -4.5), at(7.0, -4.5)], st);
    p.line_segment([at(-2.5, -7.0), at(2.5, -7.0)], st);
    p.add(Shape::line(vec![at(-5.0, -4.5), at(-4.0, 7.0), at(4.0, 7.0), at(5.0, -4.5)], st));
    p.line_segment([at(-1.5, -1.0), at(-1.5, 4.0)], st);
    p.line_segment([at(1.5, -1.0), at(1.5, 4.0)], st);
}
