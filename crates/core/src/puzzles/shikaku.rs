//! Shikaku: divide the grid into rectangles, each holding exactly one number
//! equal to its area.
//!
//! Generation cuts the grid into rectangles by random splits with an explicit
//! stack, then puts one number in a random cell of each. Up to
//! [`PROVE_LIMIT`] cells a solver using the deductions a player would (a
//! number with one rectangle left; a cell only one rectangle can cover) must
//! finish the board alone: numbers of unresolved rectangles are moved within
//! their rectangles, and failing that the grid is cut again. Above the limit
//! any valid division wins.
//!
//! The player's state is a set of non-overlapping rectangles. Each is judged
//! when placed in constant time, from prefix sums of the number count and of
//! the number values over the grid.
//!
//! The game itself, [`Rects`], is shared with Side Lengths: what makes a
//! rectangle right is its [`Judge`].

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct Shikaku;

const MAX_SIDE: usize = 2000;
/// Up to this many cells the generator proves the solution unique.
const PROVE_LIMIT: usize = 10_000;
/// Rectangles are cut until their area is at most this (then stop at random).
const MAX_PIECE: usize = 12;
const NONE: u32 = u32::MAX;

static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 7), ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 7)];

impl Puzzle for Shikaku {
    fn id(&self) -> &'static str {
        "shikaku"
    }
    fn name(&self) -> &'static str {
        "Shikaku"
    }
    fn blurb(&self) -> &'static str {
        "Divide the grid into rectangles so that each holds exactly one number, equal to its area."
    }
    fn help(&self) -> &'static str {
        "Press on one corner cell and drag to the opposite corner to place a rectangle; it replaces any it \
         overlaps. Click inside a rectangle, or right-click it, to remove it. A rectangle turns green when it \
         holds exactly one number equal to its area. Up to 10000 cells the numbers allow exactly one \
         division (the generator keeps trying until it can prove it, and in the rare case it cannot, any valid \
         division wins); on larger boards any valid division wins. Keys: the arrows move a frame; Enter marks a \
         corner, the arrows stretch the rectangle from it and Enter places it (Enter twice on one cell is a click); \
         X drops the marked corner, or else removes the rectangle under the frame."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5 x 5", "w=5,h=5"),
            ("7 x 7", "w=7,h=7"),
            ("10 x 10", "w=10,h=10"),
            ("15 x 15", "w=15,h=15"),
            ("25 x 20", "w=25,h=20"),
            ("100 x 70", "w=100,h=70"),
            ("1000 x 700", "w=1000,h=700"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let (defs, _) = build(w, h, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(defs.len() as u64);
        for d in &defs {
            out.var(d.x as u64);
            out.var(d.y as u64);
            out.var(d.w as u64);
            out.var(d.h as u64);
            out.var(((d.ny - d.y) * d.w + (d.nx - d.x)) as u64);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, defs) = parse(desc)?;
        Ok(Session::boxed(game(w, h, &defs)))
    }
}

/// One rectangle of the intended division and where its number sits.
#[derive(Clone, Copy, Debug)]
struct Def {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    nx: u32,
    ny: u32,
}

impl Def {
    fn area(&self) -> usize {
        self.w as usize * self.h as usize
    }
}

fn parse(desc: &[u8]) -> Result<(usize, usize, Vec<Def>), String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(2, MAX_SIDE)?;
    let h = r.range(2, MAX_SIDE)?;
    let n = r.range(1, w * h)?;
    let mut defs = Vec::with_capacity(n);
    let mut covered = vec![false; w * h];
    let mut total = 0usize;
    for _ in 0..n {
        let x = r.range(0, w - 1)?;
        let y = r.range(0, h - 1)?;
        let rw = r.range(1, w - x)?;
        let rh = r.range(1, h - y)?;
        let at = r.range(0, rw * rh - 1)?;
        total += rw * rh;
        if total > w * h {
            return Err(bad());
        }
        for yy in y..y + rh {
            for xx in x..x + rw {
                if std::mem::replace(&mut covered[yy * w + xx], true) {
                    return Err(bad());
                }
            }
        }
        defs.push(Def {
            x: x as u32,
            y: y as u32,
            w: rw as u32,
            h: rh as u32,
            nx: (x + at % rw) as u32,
            ny: (y + at / rw) as u32,
        });
    }
    if total != w * h {
        return Err(bad());
    }
    Ok((w, h, defs))
}

/// Cut the grid into rectangles of at least two cells.
fn divide(w: usize, h: usize, rng: &mut Rng) -> Vec<Def> {
    let mut out = Vec::new();
    let mut stack = vec![(0usize, 0usize, w, h)];
    // Cut positions that leave both pieces at least two cells: first, last.
    let span = |len: usize, other: usize| -> Option<(usize, usize)> {
        let m = 2usize.div_ceil(other);
        (len >= 2 * m).then_some((m, len - m))
    };
    while let Some((x, y, rw, rh)) = stack.pop() {
        crate::work::tick(1);
        let area = rw * rh;
        let stop = area <= 3 || (area <= MAX_PIECE && rng.below(100) < 15 + 6 * (MAX_PIECE - area));
        let vert = span(rw, rh);
        let horiz = span(rh, rw);
        let cut_vertically = match (vert, horiz) {
            _ if stop => None,
            (None, None) => None,
            (Some(_), None) => Some(true),
            (None, Some(_)) => Some(false),
            (Some(_), Some(_)) => Some(if rw == rh { rng.below(2) == 0 } else { (rw > rh) == (rng.below(100) < 70) }),
        };
        match cut_vertically {
            None => out.push(Def {
                x: x as u32,
                y: y as u32,
                w: rw as u32,
                h: rh as u32,
                nx: (x + rng.below(rw)) as u32,
                ny: (y + rng.below(rh)) as u32,
            }),
            Some(true) => {
                let (lo, hi) = vert.unwrap();
                let k = lo + rng.below(hi - lo + 1);
                stack.push((x, y, k, rh));
                stack.push((x + k, y, rw - k, rh));
            }
            Some(false) => {
                let (lo, hi) = horiz.unwrap();
                let k = lo + rng.below(hi - lo + 1);
                stack.push((x, y, rw, k));
                stack.push((x, y + k, rw, rh - k));
            }
        }
    }
    out
}

/// Cumulative 2D sums of a (w+1)×(h+1) table whose entry (x+1, y+1) holds the value of cell (x, y).
fn accumulate(p: &mut [u32], w: usize, h: usize) {
    let s = w + 1;
    for y in 1..=h {
        for x in 1..=w {
            p[y * s + x] = p[y * s + x] + p[(y - 1) * s + x] + p[y * s + x - 1] - p[(y - 1) * s + x - 1];
        }
    }
}

/// Sum over the rectangle at (x, y) of size rw×rh in a table made by [`accumulate`].
fn rect_sum(p: &[u32], w: usize, x: usize, y: usize, rw: usize, rh: usize) -> u32 {
    let s = w + 1;
    p[(y + rh) * s + x + rw] + p[y * s + x] - p[y * s + x + rw] - p[(y + rh) * s + x]
}

struct Cand {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    num: u32,
}

/// Run the player's deductions. Returns the numbers (indices into `defs`)
/// that the deductions do not settle; empty means the division is unique.
fn unresolved(w: usize, h: usize, defs: &[Def]) -> Vec<u32> {
    let n = defs.len();
    let mut cnt = vec![0u32; (w + 1) * (h + 1)];
    for d in defs {
        cnt[(d.ny as usize + 1) * (w + 1) + d.nx as usize + 1] = 1;
    }
    accumulate(&mut cnt, w, h);

    // Every rectangle of the number's area around its cell that holds no other number.
    let mut cands: Vec<Cand> = Vec::new();
    let mut start = Vec::with_capacity(n + 1);
    for (i, d) in defs.iter().enumerate() {
        start.push(cands.len() as u32);
        let a = d.area();
        let (nx, ny) = (d.nx as usize, d.ny as usize);
        for cw in 1..=a.min(w) {
            if a % cw != 0 || a / cw > h {
                continue;
            }
            let ch = a / cw;
            for x in (nx + 1).saturating_sub(cw)..=nx.min(w - cw) {
                for y in (ny + 1).saturating_sub(ch)..=ny.min(h - ch) {
                    crate::work::tick(1);
                    if rect_sum(&cnt, w, x, y, cw, ch) == 1 {
                        cands.push(Cand { x: x as u32, y: y as u32, w: cw as u32, h: ch as u32, num: i as u32 });
                    }
                }
            }
        }
    }
    start.push(cands.len() as u32);

    // Candidates per cell, in compressed form.
    let mut off = vec![0u32; w * h + 1];
    for c in &cands {
        for y in c.y..c.y + c.h {
            let row = y as usize * w;
            for x in c.x..c.x + c.w {
                crate::work::tick(1);
                off[row + x as usize + 1] += 1;
            }
        }
    }
    for i in 0..w * h {
        off[i + 1] += off[i];
    }
    let mut next = off.clone();
    let mut list = vec![0u32; off[w * h] as usize];
    for (ci, c) in cands.iter().enumerate() {
        for y in c.y..c.y + c.h {
            let row = y as usize * w;
            for x in c.x..c.x + c.w {
                list[next[row + x as usize] as usize] = ci as u32;
                next[row + x as usize] += 1;
            }
        }
    }

    let mut s = Solver {
        w,
        cands: &cands,
        start: &start,
        off: &off,
        list: &list,
        alive: vec![true; cands.len()],
        cover: (0..w * h).map(|i| off[i + 1] - off[i]).collect(),
        left: (0..n).map(|i| start[i + 1] - start[i]).collect(),
        done: vec![false; n],
        queue: Vec::new(),
    };
    for i in 0..n {
        if s.left[i] == 1 {
            s.queue.push(i as u32);
        }
    }
    for i in 0..w * h {
        if s.cover[i] == 1 {
            s.queue.push((n + i) as u32);
        }
    }
    while let Some(item) = s.queue.pop() {
        let item = item as usize;
        if item < n {
            if !s.done[item] && s.left[item] == 1 {
                let c = (start[item]..start[item + 1]).find(|&c| s.alive[c as usize]).unwrap();
                s.assign(c);
            }
        } else {
            let cell = item - n;
            if s.cover[cell] == 1 {
                let c = (off[cell]..off[cell + 1]).map(|k| list[k as usize]).find(|&c| s.alive[c as usize]).unwrap();
                if !s.done[cands[c as usize].num as usize] {
                    s.assign(c);
                }
            }
        }
    }
    (0..n as u32).filter(|&i| !s.done[i as usize]).collect()
}

struct Solver<'a> {
    w: usize,
    cands: &'a [Cand],
    start: &'a [u32],
    off: &'a [u32],
    list: &'a [u32],
    alive: Vec<bool>,
    /// Live candidates covering each cell.
    cover: Vec<u32>,
    /// Live candidates of each number.
    left: Vec<u32>,
    done: Vec<bool>,
    /// Numbers `i < n`, and cells as `n + cell`, that may have become decided.
    queue: Vec<u32>,
}

impl Solver<'_> {
    fn kill(&mut self, c: u32) {
        if !self.alive[c as usize] {
            return;
        }
        self.alive[c as usize] = false;
        let cand = &self.cands[c as usize];
        let n = self.left.len() as u32;
        self.left[cand.num as usize] -= 1;
        if self.left[cand.num as usize] == 1 && !self.done[cand.num as usize] {
            self.queue.push(cand.num);
        }
        for y in cand.y..cand.y + cand.h {
            for x in cand.x..cand.x + cand.w {
                crate::work::tick(1);
                let cell = y as usize * self.w + x as usize;
                self.cover[cell] -= 1;
                if self.cover[cell] == 1 {
                    self.queue.push(n + cell as u32);
                }
            }
        }
    }

    /// Fix candidate `c` as its number's rectangle: drop the number's other
    /// candidates and every candidate of another number that overlaps it.
    fn assign(&mut self, c: u32) {
        let cand = &self.cands[c as usize];
        let i = cand.num as usize;
        self.done[i] = true;
        for d in self.start[i]..self.start[i + 1] {
            if d != c {
                self.kill(d);
            }
        }
        let cand = &self.cands[c as usize];
        for y in cand.y..cand.y + cand.h {
            for x in cand.x..cand.x + cand.w {
                let cell = y as usize * self.w + x as usize;
                for k in self.off[cell]..self.off[cell + 1] {
                    let d = self.list[k as usize];
                    if d != c {
                        self.kill(d);
                    }
                }
            }
        }
    }
}

/// A division with numbers placed; the flag says whether it is proven unique.
fn build(w: usize, h: usize, rng: &mut Rng) -> (Vec<Def>, bool) {
    let mut defs = divide(w, h, rng);
    if w * h > PROVE_LIMIT {
        return (defs, false);
    }
    // Work budget in solver passes, scaled so that big boards stay fast.
    let mut budget = (3_000_000 / (w * h)).clamp(60, 3000);
    let mut best: Option<(usize, Vec<Def>)> = None;
    while budget > 0 {
        let mut bad = unresolved(w, h, &defs);
        let mut stale = 0;
        while !bad.is_empty() && stale < 40 && budget > 0 {
            budget -= 1;
            // Move the numbers of some unresolved rectangles within them.
            let mut saved: Vec<(u32, u32, u32)> = Vec::new();
            for &i in &bad {
                if saved.is_empty() || rng.below(2) == 0 {
                    let d = &mut defs[i as usize];
                    saved.push((i, d.nx, d.ny));
                    d.nx = d.x + rng.below(d.w as usize) as u32;
                    d.ny = d.y + rng.below(d.h as usize) as u32;
                }
            }
            let now = unresolved(w, h, &defs);
            if now.len() <= bad.len() {
                stale = if now.len() < bad.len() { 0 } else { stale + 1 };
                bad = now;
            } else {
                stale += 1;
                for (i, nx, ny) in saved {
                    defs[i as usize].nx = nx;
                    defs[i as usize].ny = ny;
                }
            }
        }
        if bad.is_empty() {
            return (defs, true);
        }
        if best.as_ref().is_none_or(|(b, _)| bad.len() < *b) {
            best = Some((bad.len(), defs.clone()));
        }
        defs = divide(w, h, rng);
    }
    (best.map(|b| b.1).unwrap_or(defs), false)
}

/// A rectangle the player has placed.
#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// Keeps the rule, by [`Judge::right`].
    pub right: bool,
}

/// The rule a rectangle has to keep.
pub(super) trait Judge: 'static {
    /// Rectangles against the rule are shown as mistakes, and one being
    /// dragged shows already whether it keeps it.
    const STRICT: bool;

    /// Whether a rectangle with these numbers (`num`, by cell of a board `w`
    /// wide) keeps the rule.
    fn right(&self, num: &[u32], w: usize, s: &Slot) -> bool;

    /// Whether the number `n` may be in this rectangle.
    fn fits(&self, _s: &Slot, _n: u32) -> bool {
        true
    }
}

/// Exactly one number, equal to the area.
struct OneArea {
    /// Prefix sums of how many numbers, and of their values.
    cnt: Vec<u32>,
    sum: Vec<u32>,
}

impl Judge for OneArea {
    const STRICT: bool = false;

    fn right(&self, _: &[u32], w: usize, s: &Slot) -> bool {
        let (x, y, rw, rh) = (s.x as usize, s.y as usize, s.w as usize, s.h as usize);
        rect_sum(&self.cnt, w, x, y, rw, rh) == 1 && rect_sum(&self.sum, w, x, y, rw, rh) as usize == rw * rh
    }
}

fn game(w: usize, h: usize, defs: &[Def]) -> Rects<OneArea> {
    let mut num = vec![0u32; w * h];
    let mut cnt = vec![0u32; (w + 1) * (h + 1)];
    let mut sum = vec![0u32; (w + 1) * (h + 1)];
    for d in defs {
        num[d.ny as usize * w + d.nx as usize] = d.area() as u32;
        cnt[(d.ny as usize + 1) * (w + 1) + d.nx as usize + 1] = 1;
        sum[(d.ny as usize + 1) * (w + 1) + d.nx as usize + 1] = d.area() as u32;
    }
    accumulate(&mut cnt, w, h);
    accumulate(&mut sum, w, h);
    let solution = defs.iter().map(|d| Slot { x: d.x, y: d.y, w: d.w, h: d.h, right: true });
    Rects::new(w, h, num, solution, OneArea { cnt, sum })
}

pub(super) enum Mv {
    /// Remove rectangles by id, then add rectangles under given ids.
    Edit { remove: Vec<u32>, add: Vec<(u32, Slot)> },
    /// Replace the whole set of rectangles.
    All(Vec<Option<Slot>>),
}

struct Drag {
    sx: usize,
    sy: usize,
    ex: usize,
    ey: usize,
}

/// A board to divide into rectangles by dragging, and what is placed on it.
pub(super) struct Rects<J> {
    w: usize,
    h: usize,
    /// The number in each cell, 0 for none.
    num: Vec<u32>,
    judge: J,
    /// Which placed rectangle covers each cell, or NONE.
    owner: Vec<u32>,
    slots: Vec<Option<Slot>>,
    solution: Vec<Option<Slot>>,
    right_cells: usize,
    drag: Option<Drag>,
    cursor: Cursor,
    /// The corner marked with Enter; the cursor is at the opposite one.
    anchor: Option<usize>,
}

impl<J: Judge> Rects<J> {
    /// `num` is the number in each cell, 0 for none; `solution` covers the board.
    pub(super) fn new(w: usize, h: usize, num: Vec<u32>, solution: impl Iterator<Item = Slot>, judge: J) -> Self {
        Rects {
            w,
            h,
            num,
            judge,
            owner: vec![NONE; w * h],
            slots: Vec::new(),
            solution: solution.map(Some).collect(),
            right_cells: 0,
            drag: None,
            cursor: Cursor::new(w, h),
            anchor: None,
        }
    }

    fn is_right(&self, s: &Slot) -> bool {
        self.judge.right(&self.num, self.w, s)
    }

    fn take(&mut self, id: u32) -> Option<Slot> {
        let s = self.slots.get_mut(id as usize)?.take()?;
        for y in s.y..s.y + s.h {
            let row = y as usize * self.w;
            self.owner[row + s.x as usize..row + (s.x + s.w) as usize].fill(NONE);
        }
        if s.right {
            self.right_cells -= (s.w * s.h) as usize;
        }
        Some(s)
    }

    fn put(&mut self, id: u32, mut s: Slot) {
        s.right = self.is_right(&s);
        if self.slots.len() <= id as usize {
            self.slots.resize(id as usize + 1, None);
        }
        for y in s.y..s.y + s.h {
            let row = y as usize * self.w;
            self.owner[row + s.x as usize..row + (s.x + s.w) as usize].fill(id);
        }
        if s.right {
            self.right_cells += (s.w * s.h) as usize;
        }
        self.slots[id as usize] = Some(s);
    }

    /// The move that places the rectangle `(x0..=x1, y0..=y1)`, or None if it is already there.
    fn place(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Option<Mv> {
        let (rw, rh) = (x1 - x0 + 1, y1 - y0 + 1);
        let mut remove: Vec<u32> = Vec::new();
        for y in y0..=y1 {
            for &o in &self.owner[y * self.w + x0..y * self.w + x1 + 1] {
                if o != NONE && remove.last() != Some(&o) {
                    remove.push(o);
                }
            }
        }
        remove.sort_unstable();
        remove.dedup();
        if let [id] = remove[..] {
            let s = self.slots[id as usize].as_ref().unwrap();
            if (s.x as usize, s.y as usize, s.w as usize, s.h as usize) == (x0, y0, rw, rh) {
                return None;
            }
        }
        let slot = Slot { x: x0 as u32, y: y0 as u32, w: rw as u32, h: rh as u32, right: false };
        Some(Mv::Edit { remove, add: vec![(self.slots.len() as u32, slot)] })
    }

    /// What dragging from cell `a` to cell `b` does; on one cell, a click.
    fn rectangle(&self, a: usize, b: usize) -> Option<Mv> {
        if a == b {
            return match self.owner[a] {
                NONE => self.place(a % self.w, a / self.w, a % self.w, a / self.w),
                id => Some(Mv::Edit { remove: vec![id], add: vec![] }),
            };
        }
        let ((ax, ay), (bx, by)) = ((a % self.w, a / self.w), (b % self.w, b / self.w));
        self.place(ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
    }

    /// The right click.
    fn remove(&self, i: usize) -> Act<Mv> {
        match self.owner[i] {
            NONE => Act::None,
            id => Act::Move(Mv::Edit { remove: vec![id], add: vec![] }),
        }
    }

    /// The two corners of the rectangle being made, dragged or marked.
    fn corners(&self) -> Option<[(usize, usize); 2]> {
        let marked = || {
            let (a, b) = (self.anchor?, self.cursor.cell()?);
            Some([(a % self.w, a / self.w), (b % self.w, b / self.w)])
        };
        self.drag.as_ref().map(|d| [(d.sx, d.sy), (d.ex, d.ey)]).or_else(marked)
    }

    fn clamp(&self, x: f32, y: f32) -> (usize, usize) {
        let c = |v: f32, n: usize| if v <= 0.0 { 0 } else { (v as usize).min(n - 1) };
        (c(x, self.w), c(y, self.h))
    }

    fn fill(&self, id: u32, t: &Theme) -> u32 {
        if id == NONE {
            t.cell
        } else if self.slots[id as usize].as_ref().is_some_and(|s| s.right) {
            t.good_bg
        } else if J::STRICT {
            t.err_bg
        } else {
            t.accent_bg
        }
    }

    fn outline(&self, id: u32, t: &Theme) -> u32 {
        match &self.slots[id as usize] {
            Some(s) if s.right => t.good,
            _ if J::STRICT => t.err,
            _ => t.accent,
        }
    }
}

impl<J: Judge> Rules for Rects<J> {
    type Move = Mv;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<Mv> {
        match *input {
            Input::Down { x, y, button } => {
                self.drag = None;
                self.anchor = None;
                let cell = cell_at(x, y, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                let Some(i) = cell else { return Act::None.or_redraw(hidden) };
                match button {
                    Button::Left => {
                        let (cx, cy) = (i % self.w, i / self.w);
                        self.drag = Some(Drag { sx: cx, sy: cy, ex: cx, ey: cy });
                        Act::Redraw
                    }
                    Button::Right => self.remove(i).or_redraw(hidden),
                    _ => Act::None.or_redraw(hidden),
                }
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, Button::Left) => match self.anchor.take() {
                    None => {
                        self.anchor = Some(i);
                        Act::Redraw
                    }
                    Some(a) => self.rectangle(a, i).map_or(Act::Redraw, Act::Move),
                },
                Keyed::Press(i, _) => match self.anchor.take() {
                    Some(_) => Act::Redraw,
                    None => self.remove(i),
                },
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            Input::Drag { x, y, button: Button::Left } => {
                let (cx, cy) = self.clamp(x, y);
                match &mut self.drag {
                    Some(d) if (d.ex, d.ey) != (cx, cy) => {
                        (d.ex, d.ey) = (cx, cy);
                        Act::Redraw
                    }
                    _ => Act::None,
                }
            }
            Input::Up { x, y, button: Button::Left } => {
                let Some(mut d) = self.drag.take() else { return Act::None };
                (d.ex, d.ey) = self.clamp(x, y);
                let mv = self.rectangle(d.sy * self.w + d.sx, d.ey * self.w + d.ex);
                match mv {
                    Some(mv) => Act::Move(mv),
                    None => Act::Redraw,
                }
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &Mv) -> Option<String> {
        let Mv::Edit { remove, add } = mv else { return None };
        let slot = match (add.first(), remove.first()) {
            (Some((_, slot)), _) => slot,
            (None, Some(&id)) => self.slots.get(id as usize)?.as_ref()?,
            (None, None) => return None,
        };
        let gone = if add.is_empty() { " removed" } else { "" };
        Some(format!("{}x{} at r{}c{}{gone}", slot.w, slot.h, u64::from(slot.y) + 1, u64::from(slot.x) + 1))
    }

    fn apply(&mut self, mv: Mv) -> Mv {
        match mv {
            Mv::Edit { remove, add } => {
                let mut restore = Vec::with_capacity(remove.len());
                for id in remove {
                    if let Some(s) = self.take(id) {
                        restore.push((id, s));
                    }
                }
                let mut ids = Vec::with_capacity(add.len());
                for (id, s) in add {
                    self.put(id, s);
                    ids.push(id);
                }
                Mv::Edit { remove: ids, add: restore }
            }
            Mv::All(new) => {
                let old = std::mem::replace(&mut self.slots, new);
                self.owner.fill(NONE);
                self.right_cells = 0;
                for (id, slot) in std::mem::take(&mut self.slots).into_iter().enumerate() {
                    if let Some(s) = slot {
                        self.put(id as u32, s);
                    }
                }
                Mv::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.right_cells == self.w * self.h
    }

    fn solve_move(&self) -> Mv {
        Mv::All(self.solution.clone())
    }

    /// Each rectangle of the solution that is missing, in place of those in
    /// its way. They cover the board, so nothing wrong is left.
    fn solve_steps(&self) -> Option<Vec<Mv>> {
        let mut gone = vec![false; self.slots.len()];
        let mut steps = Vec::new();
        for s in self.solution.iter().flatten() {
            let (x, y, w, h) = (s.x as usize, s.y as usize, s.w as usize, s.h as usize);
            let Some(Mv::Edit { mut remove, add }) = self.place(x, y, x + w - 1, y + h - 1) else { continue };
            remove.retain(|&id| !std::mem::replace(&mut gone[id as usize], true));
            let id = (self.slots.len() + steps.len()) as u32;
            steps.push(Mv::Edit { remove, add: vec![(id, add[0].1)] });
        }
        Some(steps)
    }

    fn status(&self) -> String {
        let size = match self.corners() {
            Some([(ax, ay), (bx, by)]) if J::STRICT => {
                format!("{} wide, {} high. ", ax.abs_diff(bx) + 1, ay.abs_diff(by) + 1)
            }
            _ => String::new(),
        };
        format!("{size}{} of {} cells in finished rectangles.", self.right_cells, self.w * self.h)
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        // Fills: one rectangle per horizontal run of equal colour.
        for y in (y0..y1).step_by(s) {
            let row = &self.owner[y * w..(y + 1) * w];
            let mut x = x0;
            while x < x1 {
                let (id, colour) = (row[x], self.fill(row[x], t));
                let start = x;
                x += s;
                while x < x1 && (row[x] == id || (s > 1 && self.fill(row[x], t) == colour)) {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
            }
        }
        if s > 1 {
            c.frame(t, w, h);
            self.cursor.draw(v, t, c);
            return;
        }
        let preview =
            self.corners().map(|[(ax, ay), (bx, by)]| (ax.min(bx), ay.min(by), ax.max(bx) + 1, ay.max(by) + 1));
        let made = preview.map(|(x0, y0, x1, y1)| {
            let mut s = Slot { x: x0 as u32, y: y0 as u32, w: (x1 - x0) as u32, h: (y1 - y0) as u32, right: false };
            s.right = J::STRICT && self.is_right(&s);
            s
        });
        let (line, back) = if made.is_some_and(|s| s.right) { (t.good, t.good_bg) } else { (t.accent, t.accent_bg) };
        if let Some((px0, py0, px1, py1)) = preview {
            c.rect(px0 as f32, py0 as f32, (px1 - px0) as f32, (py1 - py0) as f32, back);
        }
        c.grid(v, t, w, h, 0, 0);
        if v.scale >= 4.0 {
            let own = |x: usize, y: usize| self.owner[y * w + x];
            // Outlines of placed rectangles, just inside their edges, merged into runs.
            let side = |a: u32, b: u32, c: &mut Canvas, from: f32, to: f32, at: f32, vertical: bool| {
                for (id, off) in [(a, -0.05), (b, 0.05)] {
                    if id != NONE {
                        let p = at + off;
                        let col = self.outline(id, t);
                        if vertical {
                            c.line(p, from, p, to, 0.1, col);
                        } else {
                            c.line(from, p, to, p, 0.1, col);
                        }
                    }
                }
            };
            for y in y0..=y1.min(h) {
                let key = |x: usize| (if y > 0 { own(x, y - 1) } else { NONE }, if y < h { own(x, y) } else { NONE });
                let mut x = x0;
                while x < x1 {
                    let k = key(x);
                    let start = x;
                    x += 1;
                    while x < x1 && key(x) == k {
                        x += 1;
                    }
                    if k.0 != k.1 {
                        side(k.0, k.1, c, start as f32, x as f32, y as f32, false);
                    }
                }
            }
            for x in x0..=x1.min(w) {
                let key = |y: usize| (if x > 0 { own(x - 1, y) } else { NONE }, if x < w { own(x, y) } else { NONE });
                let mut y = y0;
                while y < y1 {
                    let k = key(y);
                    let start = y;
                    y += 1;
                    while y < y1 && key(y) == k {
                        y += 1;
                    }
                    if k.0 != k.1 {
                        side(k.0, k.1, c, start as f32, y as f32, x as f32, true);
                    }
                }
            }
        }
        if v.scale >= 9.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    let n = self.num[y * w + x];
                    if n > 0 {
                        let size = if n >= 100 {
                            0.4
                        } else if n >= 10 {
                            0.5
                        } else {
                            0.6
                        };
                        let under =
                            |s: &Slot| (s.x..s.x + s.w).contains(&(x as u32)) && (s.y..s.y + s.h).contains(&(y as u32));
                        let placed = || self.slots.get(self.owner[y * w + x] as usize)?.as_ref();
                        let on = made.as_ref().filter(|s| under(s)).or_else(placed);
                        let colour = if on.is_none_or(|s| self.judge.fits(s, n)) { t.ink } else { t.err };
                        c.num(x as f32 + 0.5, y as f32 + 0.5, size, colour, n as u64);
                    }
                }
            }
        }
        if let Some((px0, py0, px1, py1)) = preview {
            let (a, b, cx, d) = (px0 as f32 + 0.06, py0 as f32 + 0.06, px1 as f32 - 0.06, py1 as f32 - 0.06);
            for (x1, y1, x2, y2) in [(a, b, cx, b), (cx, b, cx, d), (cx, d, a, d), (a, d, a, b)] {
                c.line(x1, y1, x2, y2, 0.12, line);
            }
        }
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::{generate, key, load};

    fn defs_for(w: usize, h: usize, seed: u64) -> (Vec<Def>, bool) {
        build(w, h, &mut Rng::new(seed))
    }

    /// Number of ways to divide the grid (stops counting at 2), by backtracking
    /// over the first free cell, independent of the generator's solver.
    fn count(w: usize, h: usize, defs: &[Def]) -> usize {
        let mut num = vec![0usize; w * h];
        for d in defs {
            num[d.ny as usize * w + d.nx as usize] = d.area();
        }
        fn go(w: usize, h: usize, num: &[usize], used: &mut Vec<bool>) -> usize {
            let Some(first) = used.iter().position(|u| !u) else { return 1 };
            let (x, y) = (first % w, first / w);
            let mut found = 0;
            for rw in 1..=w - x {
                for rh in 1..=h - y {
                    let mut ok = true;
                    let mut numbers = 0;
                    let mut value = 0;
                    'scan: for yy in y..y + rh {
                        for xx in x..x + rw {
                            if used[yy * w + xx] {
                                ok = false;
                                break 'scan;
                            }
                            if num[yy * w + xx] > 0 {
                                numbers += 1;
                                value = num[yy * w + xx];
                            }
                        }
                    }
                    if !ok || numbers != 1 || value != rw * rh {
                        continue;
                    }
                    for yy in y..y + rh {
                        for xx in x..x + rw {
                            used[yy * w + xx] = true;
                        }
                    }
                    found += go(w, h, num, used);
                    for yy in y..y + rh {
                        for xx in x..x + rw {
                            used[yy * w + xx] = false;
                        }
                    }
                    if found > 1 {
                        return found;
                    }
                }
            }
            found
        }
        go(w, h, &num, &mut vec![false; w * h])
    }

    fn drag(game: &mut dyn Game, x: usize, y: usize, rw: usize, rh: usize) {
        let (ax, ay) = (x as f32 + 0.5, y as f32 + 0.5);
        let (bx, by) = ((x + rw - 1) as f32 + 0.5, (y + rh - 1) as f32 + 0.5);
        game.input(&Input::Down { x: ax, y: ay, button: Button::Left });
        game.input(&Input::Drag { x: bx, y: by, button: Button::Left });
        game.input(&Input::Up { x: bx, y: by, button: Button::Left });
    }

    #[test]
    fn division_is_valid_for_every_size() {
        for (w, h) in [(3, 3), (3, 9), (9, 3), (7, 7), (30, 20), (101, 3)] {
            for seed in 0..5 {
                let (defs, _) = defs_for(w, h, seed);
                let mut seen = vec![false; w * h];
                for d in &defs {
                    assert!(d.area() >= 2, "1x1 rectangle on {w}x{h}");
                    assert!(d.nx >= d.x && d.nx < d.x + d.w && d.ny >= d.y && d.ny < d.y + d.h);
                    for y in d.y..d.y + d.h {
                        for x in d.x..d.x + d.w {
                            assert!(!std::mem::replace(&mut seen[y as usize * w + x as usize], true));
                        }
                    }
                }
                assert!(seen.iter().all(|s| *s));
            }
        }
    }

    #[test]
    fn small_boards_are_unique_by_brute_force() {
        let mut proven = 0;
        let mut total = 0;
        for (w, h) in [(5, 5), (6, 6), (7, 7), (8, 6), (3, 8)] {
            for seed in 0..12 {
                let (defs, unique) = defs_for(w, h, seed);
                total += 1;
                if unique {
                    proven += 1;
                    assert_eq!(count(w, h, &defs), 1, "{w}x{h} seed {seed} claimed unique");
                }
            }
        }
        assert!(proven * 10 >= total * 9, "only {proven} of {total} small boards proven unique");
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("shikaku", "", "keys").unwrap();
        let (w, _, defs) = parse(&desc).unwrap();
        let mut game = load("shikaku", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for d in &defs {
            assert!(!game.solved());
            let corner = |x: u32, y: u32| y as usize * w + x as usize;
            press_at(&mut *game, w, &mut at, corner(d.x + d.w - 1, d.y + d.h - 1), key::ENTER);
            press_at(&mut *game, w, &mut at, corner(d.x, d.y), key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
        // X drops a marked corner before it removes anything.
        press_at(&mut *game, w, &mut at, 0, key::ENTER);
        press_at(&mut *game, w, &mut at, 0, 'x' as u32);
        assert!(game.solved());
        press_at(&mut *game, w, &mut at, 0, 'x' as u32);
        assert!(!game.solved());
    }

    #[test]
    fn dragging_the_solution_wins() {
        let desc = generate("shikaku", "w=10,h=8", "drag").unwrap();
        let (_, _, defs) = parse(&desc).unwrap();
        let mut game = load("shikaku", &desc).unwrap();
        assert!(!game.solved());
        for d in &defs {
            assert!(!game.solved());
            drag(&mut *game, d.x as usize, d.y as usize, d.w as usize, d.h as usize);
        }
        assert!(game.solved());
        assert!(game.status().starts_with("80 of 80"));
        // Right click removes one rectangle; clicking it again in place restores it.
        let d = defs[0];
        game.input(&Input::Down { x: d.x as f32 + 0.5, y: d.y as f32 + 0.5, button: Button::Right });
        assert!(!game.solved());
        assert!(game.undo());
        assert!(game.solved());
        // A plain left click inside a rectangle removes it too.
        game.input(&Input::Down { x: d.x as f32 + 0.5, y: d.y as f32 + 0.5, button: Button::Left });
        game.input(&Input::Up { x: d.x as f32 + 0.5, y: d.y as f32 + 0.5, button: Button::Left });
        assert!(!game.solved());
    }

    #[test]
    fn another_valid_division_wins_and_overlaps_replace() {
        let mut w = Writer::new();
        for v in [4u64, 3, 3, 0, 0, 2, 2, 0, 2, 0, 2, 2, 3, 0, 2, 4, 1, 0] {
            w.var(v);
        }
        let mut game = load("shikaku", &w.0).unwrap();
        drag(&mut *game, 0, 0, 2, 2);
        assert!(game.status().starts_with("4 of 12"));
        drag(&mut *game, 0, 0, 4, 1);
        drag(&mut *game, 0, 1, 4, 1);
        drag(&mut *game, 0, 2, 4, 1);
        assert!(game.solved(), "{}", game.status());
        // Overlapping replaced the first block; undo of the last drag restores the state before it.
        assert!(game.undo());
        assert!(game.status().starts_with("8 of 12"));
    }

    #[test]
    fn wrong_rectangles_do_not_count() {
        let mut w = Writer::new();
        for v in [4u64, 3, 3, 0, 0, 2, 2, 0, 2, 0, 2, 2, 3, 0, 2, 4, 1, 0] {
            w.var(v);
        }
        let mut game = load("shikaku", &w.0).unwrap();
        drag(&mut *game, 0, 0, 4, 2); // holds two numbers
        drag(&mut *game, 1, 0, 1, 2); // holds none
        assert!(game.status().starts_with("0 of 12"));
        assert!(!game.solved());
    }

    #[test]
    fn corrupt_descriptions_are_rejected() {
        // Overlapping rectangles.
        let mut w = Writer::new();
        for v in [3u64, 3, 2, 0, 0, 3, 3, 0, 0, 0, 1, 1, 0] {
            w.var(v);
        }
        assert!(load("shikaku", &w.0).is_err());
    }

    #[test]
    fn large_board_generates_quickly() {
        let (desc, done) = crate::work::counted(|| generate("shikaku", "w=400,h=300", "big").unwrap());
        let (w, h, defs) = parse(&desc).unwrap();
        assert_eq!((w, h), (400, 300));
        assert!(defs.len() > 10_000);
        crate::work::within(done, 2, 400 * 300);
    }

    /// Solve adds `steps` entries, which undone give the state it was pressed
    /// in, and a save made after it comes back as the same game.
    fn solve_takes(play: &mut crate::Play, desc: &[u8], steps: usize) {
        let look = |p: &crate::Play| {
            let mut c = Canvas::default();
            let (w, h) = p.game().size();
            p.game().draw(&View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 32.0 }, &Theme::LIGHT, &mut c);
            (format!("{:?}", c.cmds), p.game().status())
        };
        let before = look(play);
        assert!(!play.game().solved() && play.command(crate::Command::Solve) && play.game().solved());
        let solved = look(play);
        let mut back = crate::Saved::parse(&play.save()).unwrap().resume(desc).unwrap();
        for p in [play, &mut back] {
            assert!(p.game().solved() && look(p) == solved);
            for _ in 0..steps {
                assert!(look(p) != before && p.command(crate::Command::Undo));
            }
            assert!(look(p) == before, "not {steps} steps");
        }
    }

    #[test]
    fn solving_is_a_step_for_each_rectangle_missing() {
        let desc = crate::generate("shikaku", "w=10,h=8", "steps").unwrap();
        let mut play = crate::Play::new("shikaku", "w=10,h=8", "steps", &desc).unwrap();
        let (_, _, defs) = parse(&desc).unwrap();
        let mut drag = |x: usize, y: usize, w: usize, h: usize| {
            let button = Button::Left;
            play.input(&Input::Down { x: x as f32 + 0.5, y: y as f32 + 0.5, button });
            play.input(&Input::Up { x: (x + w) as f32 - 0.5, y: (y + h) as f32 - 0.5, button });
        };
        for d in &defs {
            drag(d.x as usize, d.y as usize, d.w as usize, d.h as usize);
        }
        // Two wrong ones, over a corner of the board each.
        drag(0, 0, 3, 3);
        drag(6, 5, 4, 3);
        let hit = |d: &&Def| (d.x < 3 && d.y < 3) || (d.x + d.w > 6 && d.y + d.h > 5);
        solve_takes(&mut play, &desc, defs.iter().filter(hit).count());
    }
}
