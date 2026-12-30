//! The radial menu: a circle cut into slices around a small hub, plus the
//! animation between its rings. It knows nothing about windows or tools, it only reports what
//! was chosen. To add an option, add an `Item` to the right ring in `items`.

use std::f32::consts::{FRAC_PI_2, TAU};

use eframe::egui::{
    epaint::{self, PathShape}, pos2, vec2, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Rounding, Shape, Stroke, Ui,
    Vec2,
};

use tool_code::projects::App;

use crate::clip::{lines, paint_small, Clip};
use crate::nav::{self, Nav, OwnKeys};
use crate::options::Shown;
use crate::theme::{circle_shadow, SURFACE};
use crate::{PdfTool, Tool, VideoTool};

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
const PILL: Color32 = Color32::from_rgb(234, 236, 242);
const ACCENT: Color32 = Color32::from_rgb(88, 86, 238);
const ACCENT_TEXT: Color32 = Color32::from_rgb(52, 92, 220);
const ACCENT_FILL: Color32 = Color32::from_rgb(238, 240, 255);
/// Gap between the tiles and between the tiles and the hub, and tile corner radius.
const GAP: f32 = 7.0;
const TILE_INNER: f32 = HUB + 13.0;
const TILE_OUTER: f32 = DISC - 9.0;
const CORNER: f32 = 12.0;
/// Room for copied text or an image in a slice.
const CLIP_ROOM: Vec2 = vec2(74.0, 50.0);

/// Ring change animation. Input is ignored while it runs, so a click aimed at
/// the old ring cannot land on the new one.
const TRANSITION: f64 = 0.30;
const CLOSING: f64 = 0.12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ring {
    Main,
    Image,
    /// What can be done with an image that is already open.
    Edit,
    Video,
    Pdf,
    /// What was copied last, and the way to the rest
    Clipboard,
    Code,
    /// The projects used last, and the way to the rest
    Projects,
    /// How to open the chosen project
    Project,
    Generate,
    App,
}

/// Something that is made and copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Uuid,
    Password,
    UnixTime,
    Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Tool(Tool),
    Video(VideoTool),
    Pdf(PdfTool),
    /// Copy one of the last things again, 0 = the newest.
    Clip(usize),
    Clipboard,
    Screenshot,
    Color,
    /// Open the project chosen before, by its number in the ring.
    Project(usize, App),
    Projects,
    Ports,
    Generate(Value),
    Notes,
    /// Choose the options of the first ring
    Options,
    Shortcut,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Open(Ring),
    Run(Action),
    /// Go on to the ways to open this project.
    Project(usize),
    /// Shown dimmed: not implemented yet.
    Soon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Image,
    Video,
    Pdf,
    Notes,
    Crop,
    Resize,
    Convert,
    Draw,
    Screenshot,
    Cut,
    Frame,
    Pages,
    Merge,
    Split,
    Clipboard,
    More,
    Color,
    Code,
    Folder,
    Ports,
    Generate,
    Editor,
    Spark,
    Rocket,
    Terminal,
    Web,
    Hash,
    Key,
    Clock,
    Calendar,
    Keyboard,
    Switches,
    Power,
}

pub struct Item {
    icon: Icon,
    label: &'static str,
    kind: Kind,
}

/// Not on Linux yet
const fn windows(kind: Kind) -> Kind {
    if cfg!(windows) { kind } else { Kind::Soon }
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
                    item(Icon::Video, "Video", windows(Kind::Open(Ring::Video))),
                    item(Icon::Pdf, "PDF", windows(Kind::Open(Ring::Pdf))),
                    item(Icon::Clipboard, "Clipboard", windows(Kind::Open(Ring::Clipboard))),
                    item(Icon::Code, "Code", Kind::Open(Ring::Code)),
                    item(Icon::Notes, "Notes", Kind::Run(Action::Notes)),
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
                    item(Icon::Screenshot, "Screenshot", windows(Kind::Run(Action::Screenshot))),
                    item(Icon::Color, "Color", windows(Kind::Run(Action::Color))),
                ]
            }
        }
        // The same without Screenshot and Color, which come last.
        Ring::Edit => &items(Ring::Image)[..4],
        Ring::Video => {
            const {
                &[
                    item(Icon::Cut, "Cut", Kind::Run(Action::Video(VideoTool::Cut))),
                    item(Icon::Frame, "Frame", Kind::Run(Action::Video(VideoTool::Frame))),
                    item(Icon::Convert, "Convert", Kind::Run(Action::Video(VideoTool::Convert))),
                ]
            }
        }
        Ring::Pdf => {
            const {
                &[
                    item(Icon::Pages, "Pages", Kind::Run(Action::Pdf(PdfTool::Pages))),
                    item(Icon::Merge, "Merge", Kind::Run(Action::Pdf(PdfTool::Merge))),
                    item(Icon::Split, "Split", Kind::Run(Action::Pdf(PdfTool::Split))),
                    item(Icon::Image, "To images", Kind::Run(Action::Pdf(PdfTool::Images))),
                ]
            }
        }
        Ring::Clipboard => {
            const {
                &[
                    item(Icon::Clipboard, "", Kind::Run(Action::Clip(0))),
                    item(Icon::Clipboard, "", Kind::Run(Action::Clip(1))),
                    item(Icon::Clipboard, "", Kind::Run(Action::Clip(2))),
                    item(Icon::Clipboard, "", Kind::Run(Action::Clip(3))),
                    item(Icon::Clipboard, "", Kind::Run(Action::Clip(4))),
                    item(Icon::More, "See more", Kind::Run(Action::Clipboard)),
                ]
            }
        }
        Ring::Code => {
            const {
                &[
                    item(Icon::Folder, "Projects", Kind::Open(Ring::Projects)),
                    item(Icon::Ports, "Ports", Kind::Run(Action::Ports)),
                    item(Icon::Generate, "Generate", Kind::Open(Ring::Generate)),
                ]
            }
        }
        Ring::Projects => {
            const {
                &[
                    item(Icon::Folder, "", Kind::Project(0)),
                    item(Icon::Folder, "", Kind::Project(1)),
                    item(Icon::Folder, "", Kind::Project(2)),
                    item(Icon::Folder, "", Kind::Project(3)),
                    item(Icon::Folder, "", Kind::Project(4)),
                    item(Icon::More, "See more", Kind::Run(Action::Projects)),
                ]
            }
        }
        // The number is filled in when it is chosen.
        Ring::Project => {
            const {
                &[
                    item(Icon::Editor, "Neovim", Kind::Run(Action::Project(0, App::Neovim))),
                    item(Icon::Spark, "Claude", Kind::Run(Action::Project(0, App::Claude))),
                    item(Icon::Rocket, "Antigravity", Kind::Run(Action::Project(0, App::Antigravity))),
                    item(Icon::Terminal, "Terminal", Kind::Run(Action::Project(0, App::Terminal))),
                    item(Icon::Folder, "Folder", Kind::Run(Action::Project(0, App::Folder))),
                    item(Icon::Web, "GitHub", Kind::Run(Action::Project(0, App::Web))),
                ]
            }
        }
        Ring::Generate => {
            const {
                &[
                    item(Icon::Hash, "UUID", Kind::Run(Action::Generate(Value::Uuid))),
                    item(Icon::Key, "Password", Kind::Run(Action::Generate(Value::Password))),
                    item(Icon::Clock, "Unix time", Kind::Run(Action::Generate(Value::UnixTime))),
                    item(Icon::Calendar, "Date", Kind::Run(Action::Generate(Value::Date))),
                ]
            }
        }
        Ring::App => {
            const {
                &[
                    item(Icon::Keyboard, "Shortcut", Kind::Run(Action::Shortcut)),
                    item(Icon::Switches, "Options", Kind::Run(Action::Options)),
                    item(Icon::Power, "Quit", Kind::Run(Action::Quit)),
                ]
            }
        }
    }
}

fn parent(ring: Ring) -> Option<Ring> {
    match ring {
        Ring::Main | Ring::Edit => None,
        Ring::Image | Ring::Video | Ring::Pdf | Ring::Clipboard | Ring::Code | Ring::App => Some(Ring::Main),
        Ring::Projects | Ring::Generate => Some(Ring::Code),
        Ring::Project => Some(Ring::Projects),
    }
}

/// The items without those the user has hidden, which are only some of the first ring.
fn visible(ring: Ring, shown: Shown) -> Vec<&'static Item> {
    let hidden = |i: usize| ring == Ring::Main && !shown.0[i];
    items(ring).iter().enumerate().filter(|(i, _)| !hidden(*i)).map(|(_, item)| item).collect()
}

/// Middle of slice `i` of `n`. The first one points up, the rest follow clockwise.
fn angle(n: usize, i: usize) -> f32 {
    -FRAC_PI_2 + slice_width(n) * i as f32
}

fn slice_width(n: usize) -> f32 {
    TAU / n as f32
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
    closing_at: Option<f64>,
    glow: [f32; 8],
    last_time: f64,
    /// What the clipboard ring offers, newest first
    pub clips: Vec<Clip>,
    /// Name and place of the projects offered
    pub projects: Vec<[String; 2]>,
    /// The one chosen
    project: usize,
    /// Marked with the keyboard, until the mouse moves
    selected: Option<Target>,
    /// Show the numbers to press, once the keyboard was used.
    numbers: bool,
    pointer: Option<Vec2>,
    opened_at: f64,
    pub keys: OwnKeys,
    pub shown: Shown,
}

/// Slices of the rings for things copied before and for projects.
pub const RECENT: usize = 5;

impl RadialMenu {
    pub fn new(root: Ring, now: f64) -> Self {
        Self {
            root,
            ring: root,
            previous: None,
            previous_glow: [0.0; 8],
            changed_at: now,
            closing_at: None,
            glow: [0.0; 8],
            last_time: now,
            clips: vec![],
            projects: vec![],
            project: 0,
            selected: None,
            numbers: false,
            pointer: None,
            opened_at: now,
            keys: [None; 6],
            shown: Shown::default(),
        }
    }

    /// In one of our windows, with the keys the user chose.
    pub fn in_window(root: Ring, now: f64, with_keys: bool) -> Self {
        let mut menu = Self::new(root, now);
        // Tests must not depend on the settings of whoever runs them.
        #[cfg(not(test))]
        {
            menu.keys = crate::shortcut::Shortcuts::load().ring;
        }
        if with_keys {
            menu.use_keys();
        }
        menu
    }

    /// Mark the first slice, as it was opened with the keyboard.
    pub fn use_keys(&mut self) {
        self.numbers = true;
        self.selected = Some(self.first());
    }

    pub fn uses_keys(&self) -> bool {
        self.selected.is_some()
    }

    fn items(&self) -> Vec<&'static Item> {
        visible(self.ring, self.shown)
    }

    fn usable(&self, i: usize) -> bool {
        match self.items()[i].kind {
            Kind::Soon => false,
            Kind::Run(Action::Clip(n)) => n < self.clips.len(),
            Kind::Project(n) => n < self.projects.len(),
            _ => true,
        }
    }

    fn first(&self) -> Target {
        (0..self.items().len()).find(|&i| self.usable(i)).map_or(Target::Hub, Target::Slice)
    }

    /// A key was pressed. Unlike clicks this also counts while the ring changes, so
    /// that several can be pressed quickly one after the other.
    pub fn press(&mut self, key: Nav, now: f64) -> Outcome {
        if self.is_closing() {
            return Outcome::None;
        }
        self.numbers = true;
        let n = self.items().len();
        match key {
            Nav::Number(i) if i < n && self.usable(i) => {
                self.selected = Some(Target::Slice(i));
                return self.choose(Target::Slice(i), now);
            }
            Nav::Number(_) => {}
            Nav::Choose => match self.selected {
                Some(target) => return self.choose(target, now),
                None => self.selected = Some(self.first()),
            },
            Nav::Back => {
                self.selected.get_or_insert(Target::Hub);
                return self.back(now);
            }
            Nav::Next | Nav::Previous => {
                let forward = key == Nav::Next;
                let from = match self.selected {
                    Some(Target::Slice(i)) => i,
                    _ if forward => n - 1,
                    _ => 0,
                };
                let at = |k: usize| if forward { (from + k) % n } else { (from + n - k) % n };
                self.selected = (1..=n).map(at).find(|&i| self.usable(i)).map(Target::Slice).or(self.selected);
            }
            Nav::Up => self.towards(vec2(0.0, -1.0)),
            Nav::Down => self.towards(vec2(0.0, 1.0)),
            Nav::Left => self.towards(vec2(-1.0, 0.0)),
            Nav::Right => self.towards(vec2(1.0, 0.0)),
        }
        Outcome::None
    }

    /// Mark what is closest in this direction. The center is one step on the way.
    fn towards(&mut self, direction: Vec2) {
        let place = |t: Target| match t {
            Target::Hub => Vec2::ZERO,
            Target::Slice(i) => Vec2::angled(angle(self.items().len(), i)) * LABEL,
        };
        let from = self.selected.map_or(Vec2::ZERO, place);
        let slices = (0..self.items().len()).filter(|&i| self.usable(i)).map(Target::Slice);
        let mut best: Option<(f32, Target)> = None;
        for t in slices.chain([Target::Hub]) {
            let way = place(t) - from;
            let along = way.dot(direction);
            if along < 1.0 {
                continue;
            }
            let aside = (way - direction * along).length();
            // Slices are more useful than the center.
            let far = along + aside + if t == Target::Hub { 20.0 } else { 0.0 };
            if best.is_none_or(|b| far < b.0 - 0.1) {
                best = Some((far, t));
            }
        }
        if let Some((_, t)) = best {
            self.selected = Some(t);
        }
    }

    /// Start at `ring`, with the way back to the first one. `project` is the
    /// one chosen, for the ring that opens it.
    pub fn start_at(&mut self, ring: Ring, project: usize) {
        // Its option may have been hidden in the meantime.
        let mut option = ring;
        while let Some(p) = parent(option).filter(|p| *p != Ring::Main) {
            option = p;
        }
        let is_there = |r: Ring| self.items().iter().any(|it| it.kind == Kind::Open(r));
        if option != Ring::App && option != self.ring && !is_there(option) {
            return;
        }
        (self.ring, self.project) = (ring, project);
        if self.selected.is_some() {
            self.selected = Some(self.first());
        }
    }

    pub fn place(&self) -> (Ring, usize) {
        (self.ring, self.project)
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
        let from = std::mem::replace(&mut self.ring, ring);
        if self.selected.is_some() {
            // Coming back, what was opened is marked again.
            let leads = |k: Kind| match k {
                Kind::Open(r) => r == from,
                Kind::Project(n) => from == Ring::Project && n == self.project,
                _ => false,
            };
            let opened = self.items().iter().position(|it| leads(it.kind)).filter(|_| !deeper);
            self.selected = Some(match opened {
                Some(i) => Target::Slice(i),
                None if from == Ring::App => Target::Hub,
                None => self.first(),
            });
        }
        self.changed_at = now;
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

    /// Open the ring of slice `i`, if it has one.
    fn deeper(&mut self, i: usize, now: f64) {
        match self.items()[i].kind {
            Kind::Open(ring) => self.go(ring, true, now),
            Kind::Project(n) if n < self.projects.len() => {
                self.project = n;
                self.go(Ring::Project, true, now);
            }
            _ => {}
        }
    }

    /// The "back" shortcut: the previous ring, or close the first one.
    pub fn go_back(&mut self, now: f64) {
        if !self.is_closing() && self.back(now) == Outcome::Dismissed {
            self.close(now);
        }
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
        let width = slice_width(self.items().len());
        let from_first = (pointer.angle() + FRAC_PI_2 + width / 2.0).rem_euclid(TAU);
        let i = (from_first / width) as usize;
        Some(Target::Slice(i.min(self.items().len() - 1)))
    }

    /// Advance the menu. Only clicks change something, never hovering.
    /// `pointer` is relative to the menu center.
    fn step(&mut self, now: f64, pointer: Option<Vec2>, clicked: bool) -> Outcome {
        if self.is_closing() {
            return Outcome::None;
        }
        if now - self.changed_at < TRANSITION {
            return Outcome::None;
        }
        let target = pointer.and_then(|p| self.target_at(p));

        if clicked {
            self.selected = None;
            return match target {
                Some(target) => self.choose(target, now),
                None if pointer.is_some_and(|p| p.length() > DISC) => Outcome::Dismissed,
                None => Outcome::None,
            };
        }

        Outcome::None
    }

    fn choose(&mut self, target: Target, now: f64) -> Outcome {
        let Target::Slice(i) = target else { return self.hub(now) };
        if !self.usable(i) {
            return Outcome::None;
        }
        match self.items()[i].kind {
            Kind::Open(_) | Kind::Project(_) => {
                self.deeper(i, now);
                Outcome::None
            }
            Kind::Run(Action::Project(_, app)) => Outcome::Chosen(Action::Project(self.project, app)),
            Kind::Run(action) => Outcome::Chosen(action),
            Kind::Soon => Outcome::None,
        }
    }

    /// Moving the mouse takes over from the keyboard. Not right after opening, when the
    /// window has just appeared below a mouse that stands still.
    fn follow_mouse(&mut self, now: f64, pointer: Option<Vec2>) {
        let moved = self.pointer.zip(pointer).is_some_and(|(a, b)| (a - b).length() > 2.0);
        if now - self.opened_at < TRANSITION {
            self.pointer = pointer;
        } else if moved || self.pointer.is_none() {
            if moved {
                self.selected = None;
            }
            self.pointer = pointer;
        }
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
        self.follow_mouse(now, pointer);
        let mut outcome = self.step(now, pointer, clicked);
        // The key that opened it is not for the ring.
        if now > self.opened_at {
            for key in nav::pressed(ui.ctx(), &self.keys) {
                if outcome == Outcome::None {
                    outcome = self.press(key, now);
                }
            }
        }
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
        let hovered = self.selected.or_else(|| pointer.and_then(|v| self.target_at(v)).filter(|_| t >= 1.0));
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
        let own = Own { clips: &self.clips, projects: &self.projects, numbers: self.numbers, shown: self.shown };
        match self.previous.filter(|_| t < 1.0) {
            None => paint_ring(p, c, self.ring, bottom, fade, &self.glow, own),
            Some((old, true)) => {
                paint_ring(p, c, old, full, fade, &self.previous_glow, own);
                paint_ring(p, c, self.ring, grown, fade, &self.glow, own);
            }
            Some((old, false)) => {
                paint_ring(p, c, self.ring, full, fade, &self.glow, own);
                paint_ring(p, c, old, shrunk, fade, &self.previous_glow, own);
            }
        }

        // White hub floating in the base's well, like a soft button.
        let hot = hovered == Some(Target::Hub);
        let hub = HUB * (0.9 + 0.1 * fade);
        circle_shadow(p, c, hub, 14.0, 0.35 * fade);
        let fill = if hot { ACCENT_FILL } else { SURFACE };
        p.circle(c, hub, fill.gamma_multiply(fade), Stroke::new(1.0_f32, TILE_EDGE.gamma_multiply(fade)));
        if hot {
            p.circle_stroke(c, hub + 2.0, Stroke::new(4.0_f32, ACCENT.gamma_multiply(0.18 * fade)));
            p.circle_stroke(c, hub, Stroke::new(2.0_f32, ACCENT.gamma_multiply(fade)));
        }
        let ink = if hot { ACCENT_TEXT } else { TEXT }.gamma_multiply(fade);
        match self.ring {
            Ring::Main => gear(p, c, 11.0, ink),
            ring if ring == self.root => cross(p, c, 8.0, ink),
            _ => back_arrow(p, c, 10.0, ink),
        }
    }
}

fn paint_ring(p: &Painter, c: Pos2, ring: Ring, radius: f32, alpha: f32, glow: &[f32; 8], own: Own) {
    let k = radius / DISC;
    p.circle(c, radius, BASE.gamma_multiply(alpha), Stroke::new(1.0_f32, BASE_EDGE.gamma_multiply(alpha)));
    let items = visible(ring, own.shown);
    let n = items.len();
    let half = slice_width(n) / 2.0;
    // Labels keep their size, so they only appear once there is room.
    let text = alpha * ((k - 0.6) / 0.4).clamp(0.0, 1.0);
    for (i, it) in items.into_iter().enumerate() {
        let middle = angle(n, i);
        let soon = it.kind == Kind::Soon;
        let clip = match it.kind {
            Kind::Run(Action::Clip(n)) => Some(own.clips.get(n).map(Content::Clip)),
            Kind::Project(n) => Some(own.projects.get(n).map(Content::Project)),
            _ => None,
        };
        let hot = if soon || matches!(clip, Some(None)) { 0.0 } else { glow[i] };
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
        if own.numbers && !soon && !matches!(clip, Some(None)) {
            // In the corner of the tile, clear of any label
            let at = c + Vec2::angled(middle - half + 24.0 / 129.0) * 129.0 * k;
            let color = lerp_color(SOFT_TEXT, ACCENT_TEXT, hot).gamma_multiply(text);
            p.text(at, Align2::CENTER_CENTER, i + 1, FontId::proportional(11.0), color);
        }
        if let Some(clip) = clip {
            match clip {
                Some(Content::Clip(clip)) => paint_small(p, pos, CLIP_ROOM, clip, label_ink, text),
                Some(Content::Project([name, place])) => {
                    let name = p.layout_job(lines(name, 13.0, label_ink, 84.0, 2, true));
                    let height = name.size().y + 15.0;
                    p.galley(pos - vec2(0.0, height / 2.0), name, label_ink);
                    let at = pos + vec2(0.0, height / 2.0);
                    p.text(at, Align2::CENTER_BOTTOM, place, FontId::proportional(10.5), SOFT_TEXT.gamma_multiply(text));
                }
                None => drop(p.text(pos, Align2::CENTER_CENTER, "–", FontId::proportional(14.0), SOFT_TEXT.gamma_multiply(text))),
            }
            continue;
        }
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

/// What the slices of the user's own things show.
#[derive(Clone, Copy)]
struct Own<'a> {
    clips: &'a [Clip],
    projects: &'a [[String; 2]],
    numbers: bool,
    shown: Shown,
}

enum Content<'a> {
    Clip(&'a Clip),
    Project(&'a [String; 2]),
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
        Icon::Notes | Icon::Pdf => {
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
            if icon == Icon::Notes {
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
        Icon::Pages => {
            // Four sheets
            for (x, y) in [(-6.5, -7.5), (6.5, -7.5), (-6.5, 7.5), (6.5, 7.5)] {
                p.rect_stroke(Rect::from_center_size(c + vec2(x, y), vec2(9.0, 11.0)), 1.5, st);
            }
        }
        Icon::Merge | Icon::Split => {
            // Two sheets, with arrows towards each other or apart
            let inwards = icon == Icon::Merge;
            for side in [-1.0f32, 1.0] {
                let at = |x: f32, y: f32| c + vec2(side * x, y);
                p.rect_stroke(Rect::from_center_size(at(9.0, -4.0), vec2(9.0, 14.0)), 1.5, st);
                let (tip, end) = if inwards { (2.0, 13.0) } else { (13.0, 2.0) };
                let back = if inwards { 4.0 } else { -4.0 };
                p.line_segment([at(tip, 10.0), at(end, 10.0)], st);
                p.add(Shape::line(vec![at(tip + back, 6.5), at(tip, 10.0), at(tip + back, 13.5)], st));
            }
        }
        Icon::Clipboard => {
            let r = Rect::from_center_size(c + vec2(0.0, 1.5), vec2(20.0, 24.0));
            rr(p, r);
            let clip = Rect::from_center_size(pos2(c.x, r.min.y), vec2(10.0, 5.5));
            p.rect_filled(clip, 2.0, ink);
            for (y, w) in [(-2.0, 10.0), (3.0, 10.0), (8.0, 6.0)] {
                p.line_segment([c + vec2(-5.0, y), c + vec2(-5.0 + w, y)], Stroke::new(1.6_f32, ink));
            }
        }
        Icon::More => {
            for x in [-8.0, 0.0, 8.0] {
                p.circle_filled(c + vec2(x, 0.0), 2.6, ink);
            }
        }
        Icon::Color => {
            // A pipette
            let at = |along: f32, across: f32| c + vec2(along + across, across - along) * std::f32::consts::FRAC_1_SQRT_2;
            p.add(PathShape::closed_line(
                vec![at(4.0, -3.5), at(4.0, 3.5), at(-9.0, 3.5), at(-14.0, 0.0), at(-9.0, -3.5)],
                st,
            ));
            p.line_segment([at(4.0, -6.5), at(4.0, 6.5)], Stroke::new(3.0_f32, ink));
            p.line_segment([at(5.0, 0.0), at(12.0, 0.0)], Stroke::new(8.0_f32, ink));
        }
        Icon::Code => {
            for side in [-1.0f32, 1.0] {
                p.add(Shape::line(vec![c + vec2(side * 7.0, -7.0), c + vec2(side * 14.0, 0.0), c + vec2(side * 7.0, 7.0)], st));
            }
            p.line_segment([c + vec2(3.0, -10.0), c + vec2(-3.0, 10.0)], st);
        }
        Icon::Folder => {
            let points = [(-13.0, 10.0), (-13.0, -9.0), (-4.0, -9.0), (-1.0, -5.5), (13.0, -5.5), (13.0, 10.0)];
            p.add(PathShape::closed_line(points.iter().map(|&(x, y)| c + vec2(x, y)).collect(), st));
        }
        Icon::Ports => {
            // A plug
            let r = Rect::from_center_size(c + vec2(0.0, -1.0), vec2(18.0, 11.0));
            rr(p, r);
            for x in [-4.5, 4.5] {
                p.line_segment([c + vec2(x, -13.0), c + vec2(x, -6.5)], st);
            }
            p.line_segment([c + vec2(0.0, 4.5), c + vec2(0.0, 13.0)], st);
        }
        Icon::Generate => {
            // A die
            let r = Rect::from_center_size(c, vec2(23.0, 23.0));
            p.rect_stroke(r, Rounding::same(5.0), st);
            for (x, y) in [(-5.5, -5.5), (5.5, -5.5), (0.0, 0.0), (-5.5, 5.5), (5.5, 5.5)] {
                p.circle_filled(c + vec2(x, y), 2.0, ink);
            }
        }
        Icon::Editor => {
            // Lines of code and a cursor
            for (y, w) in [(-8.0, 14.0), (0.0, 20.0), (8.0, 9.0)] {
                p.line_segment([c + vec2(-12.0, y), c + vec2(-12.0 + w, y)], st);
            }
            p.rect_filled(Rect::from_center_size(c + vec2(4.0, 8.0), vec2(6.0, 9.0)), 0.0, ink);
        }
        Icon::Spark => {
            for i in 0..8 {
                let d = Vec2::angled(TAU * i as f32 / 8.0);
                p.line_segment([c + d * 4.0, c + d * if i % 2 == 0 { 13.0 } else { 10.0 }], st);
            }
        }
        Icon::Rocket => {
            // Pointing up, with two fins
            let points = [(0.0, -13.0), (5.0, -6.0), (5.0, 6.0), (-5.0, 6.0), (-5.0, -6.0)];
            p.add(PathShape::closed_line(points.iter().map(|&(x, y)| c + vec2(x, y)).collect(), st));
            for side in [-1.0f32, 1.0] {
                p.add(Shape::line(vec![c + vec2(side * 5.0, 0.0), c + vec2(side * 10.0, 7.0), c + vec2(side * 5.0, 6.0)], st));
            }
            p.circle_stroke(c + vec2(0.0, -3.0), 1.8, st);
            p.line_segment([c + vec2(0.0, 9.0), c + vec2(0.0, 13.0)], st);
        }
        Icon::Terminal => {
            rr(p, Rect::from_center_size(c, vec2(28.0, 22.0)));
            p.add(Shape::line(vec![c + vec2(-8.5, -5.0), c + vec2(-3.5, 0.0), c + vec2(-8.5, 5.0)], st));
            p.line_segment([c + vec2(0.0, 5.5), c + vec2(8.0, 5.5)], st);
        }
        Icon::Web => {
            p.circle_stroke(c, 12.0, st);
            p.add(epaint::EllipseShape::stroke(c, vec2(5.0, 12.0), st));
            p.line_segment([c + vec2(-12.0, 0.0), c + vec2(12.0, 0.0)], st);
        }
        Icon::Hash => {
            for d in [-4.5, 4.5] {
                p.line_segment([c + vec2(-11.0, d), c + vec2(11.0, d)], st);
                p.line_segment([c + vec2(d + 2.0, -11.0), c + vec2(d - 2.0, 11.0)], st);
            }
        }
        Icon::Key => {
            p.circle_stroke(c + vec2(-7.0, 0.0), 5.5, st);
            p.add(Shape::line(vec![c + vec2(-1.5, 0.0), c + vec2(13.0, 0.0), c + vec2(13.0, 6.0)], st));
            p.line_segment([c + vec2(7.5, 0.0), c + vec2(7.5, 4.5)], st);
        }
        Icon::Clock => {
            p.circle_stroke(c, 12.0, st);
            p.add(Shape::line(vec![c + vec2(0.0, -7.0), c, c + vec2(5.0, 3.5)], st));
        }
        Icon::Calendar => {
            let r = Rect::from_center_size(c + vec2(0.0, 1.5), vec2(24.0, 21.0));
            rr(p, r);
            p.line_segment([r.min + vec2(0.0, 7.0), r.right_top() + vec2(0.0, 7.0)], st);
            for x in [-5.5, 5.5] {
                p.line_segment([c + vec2(x, -12.5), c + vec2(x, -6.0)], st);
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
        Icon::Switches => {
            for (y, x) in [(-6.5f32, 5.0f32), (6.5, -5.0)] {
                rr(p, Rect::from_center_size(c + vec2(0.0, y), vec2(24.0, 10.0)));
                p.circle_filled(c + vec2(x + x.signum() * 1.5, y), 2.8, ink);
            }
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

    const ALL: [Ring; 11] = [Ring::Code, Ring::Projects, Ring::Project, Ring::Generate, Ring::Clipboard, Ring::Main, Ring::Image, Ring::Edit, Ring::Video, Ring::Pdf, Ring::App];

    /// Menu whose opening animation is over, pointer resting on the hub.
    fn ready() -> RadialMenu {
        let mut m = RadialMenu::new(Ring::Main, 0.0);
        m.step(0.0, Some(Vec2::ZERO), false);
        m
    }

    fn find(ring: Ring, label: &str) -> Vec2 {
        let i = items(ring).iter().position(|it| it.label == label).unwrap();
        Vec2::angled(angle(items(ring).len(), i)) * LABEL
    }

    #[test]
    fn slices_cover_the_circle_without_gaps() {
        for ring in ALL {
            assert!(items(ring).len() <= 8, "glow has 8 slots");
            let m = RadialMenu::new(ring, 0.0);
            for i in 0..items(ring).len() {
                let near = slice_width(items(ring).len()) / 2.0 - 0.01;
                for a in [-near, 0.0, near] {
                    for r in [HUB + 1.0, LABEL, DISC - 1.0] {
                        let p = Vec2::angled(angle(items(ring).len(), i) + a) * r;
                        assert_eq!(m.target_at(p), Some(Target::Slice(i)), "{ring:?} {i} {a}");
                    }
                }
            }
            assert_eq!(m.target_at(Vec2::ZERO), Some(Target::Hub));
            assert_eq!(m.target_at(Vec2::new(DISC + 1.0, 0.0)), None);
        }
    }

    #[test]
    fn hovering_never_opens_or_runs_anything() {
        let mut m = ready();
        let image = find(Ring::Main, "Image");
        // Resting, and moving a little within the slice
        for i in 0..100 {
            let p = image + vec2((i % 10) as f32, 0.0);
            assert_eq!(m.step(1.0 + i as f64 * 0.05, Some(p), false), Outcome::None);
            assert_eq!(m.ring, Ring::Main);
        }
        m.step(7.0, Some(image), true);
        assert_eq!(m.ring, Ring::Image);
        for (i, p) in [find(Ring::Image, "Crop"), Vec2::ZERO].into_iter().enumerate() {
            for n in 0..50 {
                assert_eq!(m.step(8.0 + i as f64 * 5.0 + n as f64 * 0.05, Some(p), false), Outcome::None);
                assert_eq!(m.ring, Ring::Image);
            }
        }
    }

    #[test]
    fn double_click_opens_only_the_first_ring() {
        let mut m = ready();
        let image = Some(find(Ring::Main, "Image"));
        m.step(1.0, image, true);
        assert_eq!(m.step(1.2, image, true), Outcome::None);
        assert_eq!(m.ring, Ring::Image);
        assert_eq!(m.step(1.6, image, true), Outcome::Chosen(Action::Tool(Tool::Crop)));
    }

    #[test]
    fn hidden_options_leave_no_gap() {
        for (shown, labels) in [
            ([true, false, false, false, true, true], vec!["Image", "Code", "Notes"]),
            ([false, false, false, false, true, false], vec!["Code"]),
        ] {
            let mut m = ready();
            m.shown = Shown(shown);
            assert_eq!(m.items().iter().map(|i| i.label).collect::<Vec<_>>(), labels);
            let code = labels.iter().position(|l| *l == "Code").unwrap();
            let at = Vec2::angled(angle(labels.len(), code)) * LABEL;
            m.step(1.0, Some(at), true);
            assert_eq!(m.ring, Ring::Code);
            // The keys count only what is there. Coming back marks it again.
            m.go_back(2.0);
            m.use_keys();
            m.press(Nav::Number(code), 3.0);
            assert_eq!(m.ring, Ring::Code);
            m.press(Nav::Back, 4.0);
            assert_eq!(m.selected, Some(Target::Slice(code)));
            // The ring used last, when it is hidden now
            m.start_at(Ring::Video, 0);
            assert_eq!(m.ring, Ring::Main);
            m.start_at(Ring::Project, 0);
            assert_eq!(m.ring, Ring::Project);
        }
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
    fn back_shortcut_returns_ring_by_ring_and_then_closes() {
        let mut m = ready();
        m.step(1.0, Some(find(Ring::Main, "Code")), true);
        m.step(2.0, Some(find(Ring::Code, "Generate")), true);
        assert_eq!(m.ring, Ring::Generate);
        m.go_back(3.0);
        assert_eq!(m.ring, Ring::Code);
        m.go_back(3.1);
        assert_eq!((m.ring, m.is_closing()), (Ring::Main, false));
        m.go_back(4.0);
        assert!(m.is_closing());
    }

    #[test]
    fn starting_at_a_ring_keeps_the_way_back() {
        let mut m = RadialMenu::new(Ring::Main, 0.0);
        m.start_at(Ring::Project, 2);
        assert_eq!(m.place(), (Ring::Project, 2));
        let claude = Some(find(Ring::Project, "Claude"));
        assert_eq!(m.step(1.0, claude, true), Outcome::Chosen(Action::Project(2, App::Claude)));
        for ring in [Ring::Projects, Ring::Code, Ring::Main] {
            m.go_back(2.0);
            assert_eq!((m.ring, m.is_closing()), (ring, false));
        }
    }

    #[test]
    fn hub_closes_a_menu_that_started_deeper() {
        let mut m = RadialMenu::new(Ring::Edit, 0.0);
        assert!(items(Ring::Edit).iter().all(|it| it.kind != Kind::Run(Action::Screenshot)));
        assert_eq!(m.step(1.0, Some(Vec2::ZERO), true), Outcome::Dismissed);
    }

    #[test]
    #[cfg(windows)]
    fn copied_things_can_be_chosen() {
        let mut m = ready();
        m.clips = vec![Clip::Text("new".into()), Clip::Text("old".into())];
        m.step(1.0, Some(find(Ring::Main, "Clipboard")), true);
        assert_eq!(m.ring, Ring::Clipboard);
        assert_eq!(items(Ring::Clipboard).len(), RECENT + 1);
        let slice = |i| Some(Vec2::angled(angle(items(Ring::Clipboard).len(), i)) * LABEL);
        assert_eq!(m.step(3.0, slice(0), true), Outcome::Chosen(Action::Clip(0)));
        assert_eq!(m.step(4.0, slice(1), true), Outcome::Chosen(Action::Clip(1)));
        assert_eq!(m.step(5.0, slice(2), true), Outcome::None, "nothing there");
        assert_eq!(m.step(6.0, slice(5), true), Outcome::Chosen(Action::Clipboard));
    }

    #[test]
    fn a_project_is_chosen_and_then_how_to_open_it() {
        let mut m = ready();
        m.projects = vec![["one".into(), "WSL".into()], ["two".into(), "Windows".into()]];
        m.step(1.0, Some(find(Ring::Main, "Code")), true);
        m.step(3.0, Some(find(Ring::Code, "Projects")), true);
        assert_eq!((m.ring, items(m.ring).len()), (Ring::Projects, RECENT + 1));
        let slice = |i| Some(Vec2::angled(angle(items(Ring::Projects).len(), i)) * LABEL);
        m.step(5.0, slice(2), true);
        assert_eq!(m.ring, Ring::Projects, "nothing there");
        m.step(6.0, slice(1), true);
        assert_eq!(m.ring, Ring::Project);
        let claude = find(Ring::Project, "Claude");
        assert_eq!(m.step(8.0, Some(claude), true), Outcome::Chosen(Action::Project(1, App::Claude)));
        m.step(9.0, Some(Vec2::ZERO), true);
        assert_eq!(m.ring, Ring::Projects);
    }

    #[test]
    fn arrows_reach_everything() {
        for ring in ALL {
            let start = || {
                let mut m = RadialMenu::new(ring, 0.0);
                m.clips = vec![Clip::Text("a".into()); RECENT];
                m.projects = vec![Default::default(); RECENT];
                m.use_keys();
                m
            };
            let arrows = [Nav::Up, Nav::Down, Nav::Left, Nav::Right];
            let mut seen = vec![start().selected];
            let mut next = 0;
            while let Some(&from) = seen.get(next) {
                next += 1;
                for key in arrows {
                    let mut m = start();
                    m.selected = from;
                    m.press(key, 1.0);
                    if !seen.contains(&m.selected) {
                        seen.push(m.selected);
                    }
                }
            }
            let usable = (0..items(ring).len()).filter(|&i| start().usable(i)).count();
            assert_eq!(seen.len(), usable + 1, "{ring:?}: {seen:?}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn arrows_go_where_they_point() {
        let mut m = ready();
        m.use_keys();
        let slice = |label: &str| Some(Target::Slice(items(Ring::Main).iter().position(|i| i.label == label).unwrap()));
        assert_eq!(m.selected, slice("Image"));
        for (key, label) in [(Nav::Right, "Video"), (Nav::Down, "PDF"), (Nav::Left, "Clipboard"), (Nav::Left, "Code")] {
            m.press(key, 1.0);
            assert_eq!(m.selected, slice(label), "{key:?}");
        }
        m.press(Nav::Next, 1.0);
        assert_eq!(m.selected, slice("Notes"));
        m.press(Nav::Previous, 1.0);
        assert_eq!(m.selected, slice("Code"));
        m.press(Nav::Up, 1.0);
        assert_eq!(m.selected, slice("Notes"));
    }

    #[test]
    fn numbers_work_without_waiting() {
        let mut m = ready();
        m.use_keys();
        assert_eq!(m.press(Nav::Number(0), 1.0), Outcome::None);
        assert_eq!(m.press(Nav::Number(3), 1.01), Outcome::Chosen(Action::Tool(Tool::Draw)));
        assert_eq!(m.press(Nav::Number(7), 1.02), Outcome::None, "there is no eighth");
        // Back again, where it came from is marked, and once more leaves.
        m.press(Nav::Back, 1.1);
        m.press(Nav::Number(4), 1.2);
        m.press(Nav::Number(2), 1.3);
        assert_eq!(m.ring, Ring::Generate);
        m.press(Nav::Back, 1.4);
        assert_eq!((m.ring, m.selected), (Ring::Code, Some(Target::Slice(2))));
        m.press(Nav::Back, 1.5);
        assert_eq!(m.press(Nav::Back, 1.6), Outcome::Dismissed);
        // Without a mark the first key only shows it.
        let mut m = ready();
        assert_eq!(m.press(Nav::Choose, 1.0), Outcome::None);
        assert_eq!((m.ring, m.selected), (Ring::Main, Some(Target::Slice(0))));
        m.press(Nav::Choose, 1.1);
        assert_eq!(m.ring, Ring::Image);
    }

    #[test]
    fn a_mouse_that_stands_still_does_not_disturb_the_keys() {
        let mut m = RadialMenu::new(Ring::Main, 0.0);
        m.use_keys();
        m.follow_mouse(0.0, Some(vec2(900.0, 0.0)));
        m.follow_mouse(0.1, Some(vec2(20.0, 20.0)));
        m.follow_mouse(1.0, Some(vec2(20.5, 20.0)));
        assert!(m.selected.is_some());
        m.follow_mouse(1.1, Some(vec2(28.0, 20.0)));
        assert!(m.selected.is_none());
    }

    #[test]
    fn notes_and_options_can_be_chosen() {
        let mut m = ready();
        assert_eq!(m.step(1.0, Some(find(Ring::Main, "Notes")), true), Outcome::Chosen(Action::Notes));
        m.step(1.0, Some(Vec2::ZERO), true);
        assert_eq!(m.step(2.0, Some(find(Ring::App, "Options")), true), Outcome::Chosen(Action::Options));
    }
}
