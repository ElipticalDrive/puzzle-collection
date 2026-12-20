//! Finding the mistakes a board marks: the client's Mistake button goes from
//! one to the next.
//!
//! Only what the puzzle itself shows as wrong is found, by looking at what it
//! draws: windows of the board are drawn in full detail and the commands in
//! the error colours of the [`Theme`] are kept. Marks that touch are one
//! mistake; [`Rules::wrong_with`] joins what lies apart (two equal digits of a
//! row), [`Rules::is_mistake`] leaves out what is no mistake.
//!
//! A mistake belongs to the window its first mark (the topmost, of those the
//! leftmost) begins in, so that each is found once. One that reaches further
//! than [`WIDE`] cells out of its window may be found in pieces, unless
//! `wrong_with` names one cell for all of it.

use crate::work::tick;
use crate::{Canvas, Rules, Theme, View};
use std::collections::{HashMap, HashSet};

/// The side of a window, in world units.
pub const WINDOW: usize = 32;
/// How far around a window it is drawn, and how far if a mistake reaches there.
const NEAR: usize = 2;
const WIDE: usize = 32;
/// Marks this close touch.
const TOUCH: f32 = 0.05;
/// The scale windows are drawn at: above every puzzle's threshold of detail.
const SCALE: f32 = 48.0;
/// The most cells of a window [`Rules::wrong_with`] is asked about, and the
/// most it may name in all.
const ASKED: usize = 128;
const NAMED: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mistake {
    pub window: usize,
    /// Where its first mark begins, (y, x): the order within a window.
    pub first: (f32, f32),
    /// All of it: (x0, y0, x1, y1).
    pub rect: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Found(Mistake),
    /// Nothing before this window.
    GoOn(usize),
    /// Nothing up to the end of the board.
    End,
}

/// The next mistake after the one that is `after` in `window`, looking through at most
/// `windows` windows.
pub(crate) fn next<R: Rules + ?Sized>(rules: &R, window: usize, after: Option<(f32, f32)>, windows: usize) -> Look {
    let (cols, rows) = grid(rules);
    for k in window..(cols * rows).min(window.saturating_add(windows)) {
        let after = after.filter(|_| k == window);
        if let Some(&m) = all_in(rules, k).iter().find(|m| after.is_none_or(|a| m.first > a)) {
            return Look::Found(m);
        }
    }
    let on = window.saturating_add(windows);
    if on < cols * rows { Look::GoOn(on) } else { Look::End }
}

/// What is left of a mistake found earlier: the one that begins where it did,
/// or one within it. `None`: it is no longer marked.
pub(crate) fn still<R: Rules + ?Sized>(rules: &R, was: &Mistake) -> Option<Mistake> {
    let (cols, rows) = grid(rules);
    if was.window >= cols * rows {
        return None;
    }
    let [x0, y0, x1, y1] = was.rect;
    let within = |[a, b, c, d]: [f32; 4]| a > x0 - TOUCH && b > y0 - TOUCH && c < x1 + TOUCH && d < y1 + TOUCH;
    let now = all_in(rules, was.window);
    now.iter().find(|m| m.first == was.first).or_else(|| now.iter().find(|m| within(m.rect))).copied()
}

fn grid<R: Rules + ?Sized>(rules: &R) -> (usize, usize) {
    let (w, h) = rules.size();
    let count = |side: f32| (side.ceil() as usize).div_ceil(WINDOW).max(1);
    (count(w), count(h))
}

/// The mistakes of window `k`, in order.
fn all_in<R: Rules + ?Sized>(rules: &R, k: usize) -> Vec<Mistake> {
    let (found, cut) = look(rules, k, NEAR);
    if cut { look(rules, k, WIDE).0 } else { found }
}

/// Marks in groups, and by the unit squares they lie in.
#[derive(Default)]
struct Marks {
    boxes: Vec<[f32; 4]>,
    /// Each mark's way to the one its group goes by.
    parent: Vec<usize>,
    by_cell: HashMap<(i32, i32), Vec<usize>>,
}

impl Marks {
    fn root(&mut self, mut i: usize) -> usize {
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    /// Add a mark to the group of all that it touches.
    fn add(&mut self, b: [f32; 4]) -> usize {
        let i = self.boxes.len();
        self.boxes.push(b);
        self.parent.push(i);
        let cell = |v: f32| v.floor() as i32;
        for y in cell(b[1] - TOUCH)..=cell(b[3] + TOUCH) {
            for x in cell(b[0] - TOUCH)..=cell(b[2] + TOUCH) {
                let here = self.by_cell.entry((x, y)).or_default();
                // Marks of one group in one square: the last few stand for all.
                let near: Vec<usize> = here.iter().rev().take(16).copied().collect();
                here.push(i);
                tick(near.len() + 1);
                for j in near {
                    let o = self.boxes[j];
                    if b[0] <= o[2] + TOUCH && o[0] <= b[2] + TOUCH && b[1] <= o[3] + TOUCH && o[1] <= b[3] + TOUCH {
                        self.join(i, j);
                    }
                }
            }
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.parent[a.max(b)] = a.min(b);
    }

    /// Join mark `i` with cell (x, y), by a mark there if it has one.
    fn join_cell(&mut self, i: usize, x: usize, y: usize) {
        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
        let there = self.by_cell.get(&(x as i32, y as i32)).and_then(|here| {
            here.iter().copied().find(|&j| {
                let b = self.boxes[j];
                b[0] <= cx && cx <= b[2] && b[1] <= cy && cy <= b[3]
            })
        });
        // A cell out of sight stands for its mark; it touches nothing.
        let j = there.unwrap_or_else(|| {
            let new = self.boxes.len();
            self.boxes.push([x as f32, y as f32, x as f32 + 1.0, y as f32 + 1.0]);
            self.parent.push(new);
            self.by_cell.entry((x as i32, y as i32)).or_default().push(new);
            new
        });
        self.join(i, j);
    }
}

/// The mistakes of window `k` as a drawing reaching `around` cells out of it
/// shows them, in order, and whether one may go on outside that.
fn look<R: Rules + ?Sized>(rules: &R, k: usize, around: usize) -> (Vec<Mistake>, bool) {
    let (w, h) = rules.size();
    let cols = grid(rules).0;
    let (left, top) = ((k % cols * WINDOW) as f32, (k / cols * WINDOW) as f32);
    let (side, out) = (WINDOW as f32, around as f32);
    let view = View { x0: left - out, y0: top - out, x1: left + side + out, y1: top + side + out, scale: SCALE };
    let mut canvas = Canvas { plain: true, ..Canvas::default() };
    let theme = &Theme::LIGHT;
    rules.draw(&view, theme, &mut canvas);
    tick(canvas.cmds.len());

    let mut marks = Marks::default();
    for (colour, at) in canvas.boxes() {
        let seen = at[0] < view.x1 && at[2] > view.x0 && at[1] < view.y1 && at[3] > view.y0;
        if (colour == theme.err || colour == theme.err_bg) && seen && rules.is_mistake(at) {
            marks.add(at);
        }
    }
    let drawn = marks.boxes.len();
    if drawn == 0 {
        return (Vec::new(), false);
    }
    let (mut i, mut named, mut asked) = (0, 0, HashSet::new());
    while i < marks.boxes.len() && asked.len() < ASKED && named < NAMED {
        let [x0, y0, x1, y1] = marks.boxes[i];
        let (x, y) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        if x >= 0.0 && y >= 0.0 && asked.insert((x as usize, y as usize)) {
            for (cx, cy) in rules.wrong_with(x as usize, y as usize) {
                marks.join_cell(i, cx, cy);
                named += 1;
                tick(1);
            }
        }
        i += 1;
    }

    // Each group, by the mark it goes by: its mistake and whether it is cut.
    let mut groups: HashMap<usize, (Mistake, bool)> = HashMap::new();
    for i in 0..marks.boxes.len() {
        let [x0, y0, x1, y1] = marks.boxes[i];
        let cut = i < drawn
            && (x0 < view.x0 + 1.0 && view.x0 > 0.0
                || y0 < view.y0 + 1.0 && view.y0 > 0.0
                || x1 > view.x1 - 1.0 && view.x1 < w
                || y1 > view.y1 - 1.0 && view.y1 < h);
        let here = Mistake { window: k, first: (y0, x0), rect: [x0, y0, x1, y1] };
        let (m, is_cut) = groups.entry(marks.root(i)).or_insert((here, false));
        *is_cut |= cut;
        if here.first < m.first {
            m.first = here.first;
        }
        m.rect = [m.rect[0].min(x0), m.rect[1].min(y0), m.rect[2].max(x1), m.rect[3].max(y1)];
    }
    // The window a place is in; what reaches over the board's edge is in the last one.
    let begins = |v: f32, size: f32| ((v + TOUCH).max(0.0).min(size.ceil() - 1.0) as usize / WINDOW * WINDOW) as f32;
    let mut cut = false;
    let mut found = Vec::new();
    for (m, is_cut) in groups.into_values() {
        // The start of one that is cut may lie outside what was drawn.
        cut |= is_cut;
        if begins(m.first.1, w) == left && begins(m.first.0, h) == top {
            found.push(m);
        }
    }
    found.sort_by(|a, b| a.first.partial_cmp(&b.first).expect("places are numbers"));
    (found, cut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::counted;
    use crate::{Act, Input};

    /// A board whose cells are right, wrong, or wrong together with another.
    struct Dots {
        w: usize,
        h: usize,
        bad: Vec<usize>,
        pairs: Vec<(usize, usize)>,
        /// Every cell is wrong.
        every: bool,
    }

    impl Rules for Dots {
        type Move = ();
        fn size(&self) -> (f32, f32) {
            (self.w as f32, self.h as f32)
        }
        fn input(&mut self, _: &Input) -> Act<()> {
            Act::None
        }
        fn apply(&mut self, _: ()) {}
        fn solved(&self) -> bool {
            false
        }
        fn solve_move(&self) {}
        fn status(&self) -> String {
            String::new()
        }
        fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
            let (x0, y0, x1, y1, _) = v.cells(self.w, self.h);
            for (y, x) in (y0..y1).flat_map(|y| (x0..x1).map(move |x| (y, x))) {
                if self.every || self.bad.contains(&(y * self.w + x)) {
                    c.rect(x as f32, y as f32, 1.0, 1.0, t.err_bg);
                }
            }
        }
        fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
            let i = y * self.w + x;
            let other = self.pairs.iter().find_map(|&(a, b)| match i {
                _ if i == a => Some(b),
                _ if i == b => Some(a),
                _ => None,
            });
            other.map(|j| (j % self.w, j / self.w)).into_iter().collect()
        }
    }

    fn all(rules: &Dots) -> Vec<[f32; 4]> {
        let (mut out, mut window, mut after) = (Vec::new(), 0, None);
        loop {
            match next(rules, window, after, 1) {
                Look::Found(m) => {
                    out.push(m.rect);
                    assert_eq!(still(rules, &m), Some(m));
                    (window, after) = (m.window, Some(m.first));
                }
                Look::GoOn(k) => (window, after) = (k, None),
                Look::End => return out,
            }
        }
    }

    #[test]
    fn each_mistake_is_found_once_wherever_the_windows_meet() {
        let w = 100;
        let at = |x: usize, y: usize| y * w + x;
        // A corner where four windows meet, a row over two borders, a column
        // longer than what is drawn at first, and a pair far apart.
        let square = [at(31, 31), at(32, 31), at(31, 32), at(32, 32)];
        let row = (25..60).map(|x| at(x, 5));
        let column = (40..62).map(|y| at(90, y));
        let pair = [at(80, 10), at(3, 95)];
        let bad = square.into_iter().chain(row).chain(column).chain(pair).collect();
        let dots = Dots { w, h: 100, bad, pairs: vec![(pair[0], pair[1])], every: false };
        let mut found = all(&dots);
        found.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let want =
            [[3.0, 10.0, 81.0, 96.0], [25.0, 5.0, 60.0, 6.0], [31.0, 31.0, 33.0, 33.0], [90.0, 40.0, 91.0, 62.0]];
        assert_eq!(found, want);
    }

    #[test]
    fn one_put_right_is_no_longer_there() {
        let mut dots = Dots { w: 9, h: 9, bad: vec![0, 1, 40], pairs: Vec::new(), every: false };
        let Look::Found(m) = next(&dots, 0, None, 1) else { panic!("none") };
        assert_eq!(m.rect, [0.0, 0.0, 2.0, 1.0]);
        dots.bad.remove(0);
        assert_eq!(still(&dots, &m).map(|m| m.rect), Some([1.0, 0.0, 2.0, 1.0]));
        dots.bad.remove(0);
        assert_eq!(still(&dots, &m), None);
        assert!(all(&Dots { bad: Vec::new(), ..dots }).is_empty());
    }

    /// A look into one window costs the same on any board, and no more than a
    /// few frames of one where all is wrong.
    #[test]
    fn a_window_of_a_large_board_is_bounded_work() {
        for every in [false, true] {
            let dots = Dots { w: 2000, h: 2000, bad: vec![1_999_999], pairs: Vec::new(), every };
            let last = 63 * 63 - 1;
            for k in [0, 1984, last] {
                let (_, done) = counted(|| next(&dots, k, None, 1));
                let cells = (WINDOW + 2 * WIDE) * (WINDOW + 2 * WIDE);
                assert!(done <= 100 * cells as u64, "{done} units of work in window {k}");
                assert!(!every || done > 0, "nothing was counted");
            }
            assert_eq!(next(&dots, last, Some((2e6, 0.0)), 1), Look::End);
        }
    }
}
