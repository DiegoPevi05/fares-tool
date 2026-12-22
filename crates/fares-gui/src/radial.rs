//! The radial menu: a circle cut into slices around a small hub, plus the
//! animation between its rings. It knows nothing about windows or tools, it only reports what
//! was chosen. To add an option, add an `Item` to the right ring in `items`.

use std::f32::consts::{FRAC_PI_2, TAU};

use eframe::egui::{Align2, Color32, FontId, Mesh, Painter, Pos2, Stroke, Ui, Vec2};

use crate::theme::{circle_shadow, INK, MUTED, SURFACE};
use crate::Tool;

/// Radius of the whole menu. The overlay window must be at least twice this.
pub const DISC: f32 = 150.0;
const HUB: f32 = 30.0;
/// Distance from the center to the icon and label of a slice.
const LABEL: f32 = 95.0;
const LINE: f32 = 2.5;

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
    App,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Tool(Tool),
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

pub struct Item {
    icon: &'static str,
    label: &'static str,
    kind: Kind,
}

const fn item(icon: &'static str, label: &'static str, kind: Kind) -> Item {
    Item { icon, label, kind }
}

fn items(ring: Ring) -> &'static [Item] {
    match ring {
        Ring::Main => {
            const {
                &[
                    item("🖼", "Image", Kind::Open(Ring::Image)),
                    item("🎬", "Video", Kind::Soon),
                    item("📕", "PDF", Kind::Soon),
                    item("📄", "Docs", Kind::Soon),
                ]
            }
        }
        Ring::Image => {
            const {
                &[
                    item("✂", "Crop", Kind::Run(Action::Tool(Tool::Crop))),
                    item("📐", "Resize", Kind::Run(Action::Tool(Tool::Resize))),
                    item("🔄", "Convert", Kind::Run(Action::Tool(Tool::Convert))),
                ]
            }
        }
        Ring::App => {
            const {
                &[
                    item("⌨", "Shortcut", Kind::Run(Action::Shortcut)),
                    item("🚪", "Quit", Kind::Run(Action::Quit)),
                ]
            }
        }
    }
}

fn parent(ring: Ring) -> Option<Ring> {
    match ring {
        Ring::Main => None,
        Ring::Image | Ring::App => Some(Ring::Main),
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

        let hot = hovered == Some(Target::Hub);
        let (fill, ink) = if hot { (INK, SURFACE) } else { (SURFACE, INK) };
        p.circle(
            c,
            HUB,
            fill.gamma_multiply(fade),
            Stroke::new(LINE, INK.gamma_multiply(fade)),
        );
        let icon = match self.ring {
            Ring::Main => "⚙",
            ring if ring == self.root => "✖",
            _ => "⬅",
        };
        p.text(c, Align2::CENTER_CENTER, icon, FontId::proportional(20.0), ink.gamma_multiply(fade));
    }
}

fn paint_ring(p: &Painter, c: Pos2, ring: Ring, radius: f32, alpha: f32, glow: &[f32; 8]) {
    p.circle_filled(c, radius, SURFACE.gamma_multiply(alpha));
    let half = slice_width(ring) / 2.0;
    // Labels keep their size, so they only appear once there is room.
    let text = alpha * ((radius / DISC - 0.6) / 0.4).clamp(0.0, 1.0);
    for (i, it) in items(ring).iter().enumerate() {
        let middle = angle(ring, i);
        let soon = it.kind == Kind::Soon;
        // Hovering inverts a slice to white on black.
        let hot = if soon { 0.0 } else { glow[i] };
        if hot > 0.01 {
            let fill = lerp_color(SURFACE, INK, hot).gamma_multiply(alpha);
            paint_slice(p, c, radius, middle - half, middle + half, fill);
        }
        let ink = if soon { MUTED } else { lerp_color(INK, SURFACE, hot) }.gamma_multiply(text);
        let pos = c + Vec2::angled(middle) * LABEL * (radius / DISC);
        let line = |dy: f32, s: &str, size: f32| {
            let at = pos + Vec2::new(0.0, dy);
            p.text(at, Align2::CENTER_CENTER, s, FontId::proportional(size), ink);
        };
        line(-10.0, it.icon, 26.0);
        line(14.0, it.label, 14.0);
        if soon {
            line(28.0, "soon", 10.0);
        }
    }
    let stroke = Stroke::new(LINE, INK.gamma_multiply(alpha));
    for i in 0..items(ring).len() {
        let edge = Vec2::angled(angle(ring, i) + half);
        p.line_segment([c + edge * HUB.min(radius), c + edge * radius], stroke);
    }
    p.circle_stroke(c, radius, stroke);
}

/// Filled from the center; the hub is painted on top later.
fn paint_slice(p: &Painter, c: Pos2, radius: f32, from: f32, to: f32, fill: Color32) {
    const STEPS: u32 = 48;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, fill);
    for i in 0..=STEPS {
        let a = from + (to - from) * i as f32 / STEPS as f32;
        mesh.colored_vertex(c + Vec2::angled(a) * radius, fill);
        if i > 0 {
            mesh.add_triangle(0, i, i + 1);
        }
    }
    p.add(mesh);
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

    const ALL: [Ring; 3] = [Ring::Main, Ring::Image, Ring::App];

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
        let mut m = RadialMenu::new(Ring::Image, 0.0);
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
