//! Boxes and arrows made of characters.

/// Column and row
pub type Cell = [usize; 2];

const UP: u8 = 1;
const DOWN: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;

/// Which sides a line character reaches.
const LINES: [(char, u8); 11] = [
    ('─', LEFT | RIGHT),
    ('│', UP | DOWN),
    ('┌', RIGHT | DOWN),
    ('┐', LEFT | DOWN),
    ('└', RIGHT | UP),
    ('┘', LEFT | UP),
    ('├', UP | DOWN | RIGHT),
    ('┤', UP | DOWN | LEFT),
    ('┬', LEFT | RIGHT | DOWN),
    ('┴', LEFT | RIGHT | UP),
    ('┼', UP | DOWN | LEFT | RIGHT),
];

/// Whether the text has a drawing, which must not be wrapped.
pub fn is_drawn(text: &str) -> bool {
    text.chars().any(|c| sides(c) != 0)
}

fn sides(c: char) -> u8 {
    LINES.iter().find(|l| l.0 == c).map_or(0, |l| l.1)
}

fn line(sides: u8) -> char {
    let sides = match sides {
        UP | DOWN => UP | DOWN,
        LEFT | RIGHT => LEFT | RIGHT,
        s => s,
    };
    LINES.iter().find(|l| l.1 == sides).map_or(' ', |l| l.0)
}

/// Corners of a box: the upper left and the lower right one
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub min: Cell,
    pub max: Cell,
}

impl Frame {
    fn has(&self, [x, y]: Cell) -> bool {
        (self.min[0]..=self.max[0]).contains(&x) && (self.min[1]..=self.max[1]).contains(&y)
    }

    fn area(&self) -> usize {
        (self.max[0] - self.min[0]) * (self.max[1] - self.min[1])
    }
}

/// Text as rows of characters, all of the same width.
#[derive(Clone)]
pub struct Sketch {
    rows: Vec<Vec<char>>,
}

impl Sketch {
    pub fn new(text: &str) -> Self {
        Self { rows: text.split('\n').map(|l| l.replace('\t', "    ").chars().collect()).collect() }
    }

    pub fn text(&self) -> String {
        self.rows.iter().map(|r| r.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    /// Columns and rows
    pub fn size(&self) -> Cell {
        [self.rows.iter().map(Vec::len).max().unwrap_or(0), self.rows.len()]
    }

    fn get(&self, [x, y]: Cell) -> char {
        self.rows.get(y).and_then(|r| r.get(x)).copied().unwrap_or(' ')
    }

    fn set(&mut self, [x, y]: Cell, c: char) {
        if c == ' ' && self.rows.get(y).is_none_or(|r| r.len() <= x) {
            return;
        }
        if self.rows.len() <= y {
            self.rows.resize(y + 1, vec![]);
        }
        let row = &mut self.rows[y];
        if row.len() <= x {
            row.resize(x + 1, ' ');
        }
        row[x] = c;
        while row.last() == Some(&' ') {
            row.pop();
        }
    }

    fn join(&mut self, at: Cell, to: u8) {
        self.set(at, line(sides(self.get(at)) | to));
    }

    /// Draw a box around what is there. None if it would be only a line.
    pub fn frame(&mut self, a: Cell, b: Cell) -> Option<Frame> {
        let f = Frame { min: [a[0].min(b[0]), a[1].min(b[1])], max: [a[0].max(b[0]), a[1].max(b[1])] };
        let ([x0, y0], [x1, y1]) = (f.min, f.max);
        if x0 == x1 || y0 == y1 {
            return None;
        }
        for (y, corner) in [(y0, DOWN), (y1, UP)] {
            self.join([x0, y], RIGHT | corner);
            self.join([x1, y], LEFT | corner);
            for x in x0 + 1..x1 {
                self.join([x, y], LEFT | RIGHT);
            }
        }
        for x in [x0, x1] {
            for y in y0 + 1..y1 {
                self.join([x, y], UP | DOWN);
            }
        }
        Some(f)
    }

    /// Draw an arrow. From or to somewhere in a box it starts or ends at its border.
    /// False if there is no room for it.
    pub fn arrow(&mut self, a: Cell, b: Cell) -> bool {
        let mut path = route(a, b);
        let around = |c: Cell, other: Cell| self.frame_where(|f| f.has(c) && !f.has(other), c);
        let (from, to) = (around(a, b), around(b, a));
        if let Some(f) = from {
            let inside = path.iter().take_while(|c| f.has(**c)).count();
            path.drain(..inside - 1);
        }
        if let Some(f) = to {
            path.truncate(path.iter().take_while(|c| !f.has(**c)).count());
        }
        let n = path.len();
        if n < 2 {
            return false;
        }
        for (i, &at) in path.iter().enumerate().take(n - 1) {
            let before = if i > 0 { side(at, path[i - 1]) } else { 0 };
            self.join(at, before | side(at, path[i + 1]));
        }
        let head = match side(path[n - 2], path[n - 1]) {
            UP => '▲',
            DOWN => '▼',
            LEFT => '◄',
            _ => '►',
        };
        self.set(path[n - 1], head);
        true
    }

    /// Clear everything between two corners.
    pub fn erase(&mut self, a: Cell, b: Cell) {
        for y in a[1].min(b[1])..=a[1].max(b[1]) {
            for x in a[0].min(b[0])..=a[0].max(b[0]) {
                self.set([x, y], ' ');
            }
        }
    }

    /// The smallest box around `at`, or with it on its border.
    pub fn frame_at(&self, at: Cell) -> Option<Frame> {
        self.frame_where(|f| f.has(at), at)
    }

    fn frame_where(&self, fits: impl Fn(&Frame) -> bool, at: Cell) -> Option<Frame> {
        let reach = |c: Cell, to: u8| sides(self.get(c)) & to == to;
        let mut best: Option<Frame> = None;
        for y0 in 0..=at[1].min(self.rows.len().saturating_sub(1)) {
            for x0 in 0..=at[0].min(self.rows[y0].len().saturating_sub(1)) {
                if !reach([x0, y0], RIGHT | DOWN) {
                    continue;
                }
                let rights = (x0 + 1..self.rows[y0].len()).take_while(|&x| reach([x, y0], LEFT));
                for x1 in rights.filter(|&x| x >= at[0] && reach([x, y0], DOWN)) {
                    let downs = (y0 + 1..self.rows.len()).take_while(|&y| reach([x0, y], UP) && reach([x1, y], UP));
                    for y1 in downs.filter(|&y| y >= at[1] && reach([x0, y], RIGHT) && reach([x1, y], LEFT)) {
                        let f = Frame { min: [x0, y0], max: [x1, y1] };
                        let closed = (x0 + 1..x1).all(|x| reach([x, y1], LEFT | RIGHT));
                        if closed && fits(&f) && best.is_none_or(|b| f.area() < b.area()) {
                            best = Some(f);
                        }
                    }
                }
            }
        }
        best
    }

    /// Rows and columns inside of a box where its label goes: not where other things are drawn.
    fn room(&self, f: Frame) -> (Vec<usize>, std::ops::Range<usize>) {
        let columns = f.min[0] + 1..f.max[0];
        let empty = |y: &usize| columns.clone().all(|x| sides(self.get([x, *y])) == 0 && !"►◄▲▼".contains(self.get([x, *y])));
        ((f.min[1] + 1..f.max[1]).take_while(empty).collect(), columns)
    }

    pub fn label(&self, f: Frame) -> String {
        let (rows, columns) = self.room(f);
        let row = |y: usize| columns.clone().map(|x| self.get([x, y])).collect::<String>().trim().to_owned();
        rows.into_iter().map(row).filter(|r| !r.is_empty()).collect::<Vec<_>>().join(" ")
    }

    /// Write `text` in the middle of a box, instead of what it says. False if it does not fit.
    pub fn set_label(&mut self, f: Frame, text: &str) -> bool {
        let (rows, columns) = self.room(f);
        let width = columns.len();
        let mut lines: Vec<String> = vec![];
        for word in text.split_whitespace() {
            let length = word.chars().count();
            match lines.last_mut() {
                Some(l) if l.chars().count() + 1 + length <= width => *l = format!("{l} {word}"),
                _ if length <= width => lines.push(word.into()),
                _ => return false,
            }
        }
        if lines.len() > rows.len() {
            return false;
        }
        let above = (rows.len() - lines.len()) / 2;
        for (i, y) in rows.into_iter().enumerate() {
            let line = i.checked_sub(above).and_then(|i| lines.get(i)).map_or("", String::as_str);
            let left = (width - line.chars().count()) / 2;
            let mut chars = std::iter::repeat_n(' ', left).chain(line.chars());
            for x in columns.clone() {
                self.set([x, y], chars.next().unwrap_or(' '));
            }
        }
        true
    }
}

/// The side of `a` where its neighbour `b` is.
fn side(a: Cell, b: Cell) -> u8 {
    match (a[0].cmp(&b[0]), a[1].cmp(&b[1])) {
        (std::cmp::Ordering::Less, _) => RIGHT,
        (std::cmp::Ordering::Greater, _) => LEFT,
        (_, std::cmp::Ordering::Less) => DOWN,
        _ => UP,
    }
}

/// All cells from `a` to `b`, turning halfway if they are not in line.
fn route(a: Cell, b: Cell) -> Vec<Cell> {
    let (dx, dy) = (a[0].abs_diff(b[0]), a[1].abs_diff(b[1]));
    // Characters are twice as high as wide.
    let turns = if dx >= 2 * dy {
        let middle = (a[0] + b[0]) / 2;
        [[middle, a[1]], [middle, b[1]]]
    } else {
        let middle = (a[1] + b[1]) / 2;
        [[a[0], middle], [b[0], middle]]
    };
    let mut path = vec![a];
    let mut at = a;
    for to in turns.into_iter().chain([b]) {
        while at != to {
            for i in 0..2 {
                at[i] = if at[i] < to[i] { at[i] + 1 } else { at[i] - usize::from(at[i] > to[i]) };
            }
            path.push(at);
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_with_labels_and_arrows() {
        let mut s = Sketch::new("Plan");
        let login = s.frame([0, 2], [8, 4]).unwrap();
        let home = s.frame([24, 6], [16, 4]).unwrap();
        assert!(s.set_label(login, "Login") && s.set_label(home, "Home"));
        // From inside of one to inside of the other
        assert!(s.arrow([4, 3], [20, 5]));
        let expected = "
Plan

┌───────┐
│ Login ├───┐
└───────┘   │   ┌───────┐
            └──►│ Home  │
                └───────┘";
        assert_eq!(s.text(), expected[1..]);
        assert_eq!(s.frame_at([20, 5]), Some(home));
        assert_eq!(s.frame_at([12, 4]), None);
        assert_eq!(s.label(home), "Home");
        // Read again from the file
        let mut again = Sketch::new(&s.text());
        assert!(again.set_label(again.frame_at([1, 3]).unwrap(), "Out") && again.text().contains("│  Out  ├───┐"));
        assert!(is_drawn(&s.text()) && !is_drawn("a - b | c"));
    }

    #[test]
    fn arrows_in_every_direction() {
        for (to, text) in [([4, 2], "\n\n  ──►"), ([0, 2], "\n\n◄──"), ([2, 0], "  ▲\n  │\n  │"), ([2, 4], "\n\n  │\n  │\n  ▼")] {
            let mut s = Sketch::new("");
            assert!(s.arrow([2, 2], to));
            assert_eq!(s.text(), text);
        }
        let mut s = Sketch::new("");
        assert!(!s.arrow([2, 2], [2, 2]));
        // One below the other, not in line
        assert!(s.arrow([0, 0], [3, 3]));
        assert_eq!(s.text(), "│\n└──┐\n   │\n   ▼");
    }

    #[test]
    fn every_way_between_two_boxes_ends_at_them() {
        for x in 0..40 {
            for y in 0..14 {
                let mut s = Sketch::new("");
                s.frame([18, 5], [24, 8]);
                let before = s.text();
                let f = s.frame_at([20, 6]).unwrap();
                if f.has([x, y]) {
                    continue;
                }
                for (a, b) in [([x, y], [20, 6]), ([20, 6], [x, y])] {
                    let mut s = Sketch::new(&before);
                    if s.arrow(a, b) {
                        assert_eq!(s.text().chars().filter(|c| "►◄▲▼".contains(*c)).count(), 1);
                        assert_eq!(s.frame_at([20, 6]), Some(f), "{a:?} {b:?}\n{}", s.text());
                        assert_eq!(s.label(f), "", "{}", s.text());
                    }
                }
            }
        }
    }

    #[test]
    fn labels_that_do_not_fit_change_nothing() {
        let mut s = Sketch::new("");
        let f = s.frame([0, 0], [6, 3]).unwrap();
        let before = s.text();
        assert!(!s.set_label(f, "longer") && !s.set_label(f, "one two three") && s.text() == before);
        assert!(s.set_label(f, "one two"));
        assert_eq!(s.text(), "┌─────┐\n│ one │\n│ two │\n└─────┘");
        assert!(s.set_label(f, ""));
        assert_eq!(s.text(), before);
    }

    #[test]
    fn boxes_go_around_and_next_to_others() {
        let mut s = Sketch::new("");
        s.frame([2, 1], [6, 3]);
        let outer = s.frame([0, 0], [8, 6]).unwrap();
        s.frame([8, 0], [12, 6]);
        assert_eq!(s.frame_at([1, 5]), Some(outer));
        assert_eq!(s.frame_at([4, 2]).unwrap().min, [2, 1]);
        assert!(s.text().starts_with("┌───────┬───┐\n│ ┌───┐ │   │"));
        // Its label would go over the inner one.
        assert!(!s.set_label(outer, "x"));
        assert_eq!(s.frame([1, 1], [1, 5]), None);
        s.erase([0, 0], [20, 20]);
        assert_eq!(s.text().trim(), "");
    }
}
