//! Side Lengths: divide the board into rectangles, each with at least one
//! number in it, so that every number is the length of a side of its rectangle.
//!
//! The rules are this collection's own. A number says nothing of which side it
//! is or how long the other one is. Two different numbers together fix a
//! rectangle's size, so much of the play is in which numbers belong together,
//! and three different ones never do.
//!
//! The solver keeps the list of rectangles still possible. Easy: a cell that
//! only one of them can cover settles it ([`Solver::singles`]). Normal: also,
//! a rectangle in the way of every one left for some cell is out
//! ([`Solver::look`]). Hard: also, a rectangle is out if placing it and what
//! follows leaves a cell with none ([`Solver::suppose`]).
//!
//! The generator cuts the board up, writes a side length into every cell
//! (fewer into squares), mends the places where even that leaves a choice (two dominoes side by side
//! could lie either way), and then takes numbers away in batches, solving the
//! board once after each. Where the solver gets stuck, numbers are put back
//! ([`thin`]). So the board is always
//! one the solver finishes, which proves the answer unique.
//!
//! The play is Shikaku's ([`Rects`]).

use super::shikaku::{Judge, Rects, Slot};
use crate::work::tick;
use crate::{Game, ParamSpec, Params, Puzzle, Reader, Rng, Session, Writer};

pub struct SideLengths;

const MAX_SIDE: usize = 300;
/// The longest side of a rectangle, so that every number is one digit.
const LONG: usize = 9;
/// The most cells of a rectangle.
const LARGE: usize = 20;
/// The most rectangles over a cell for [`Solver::look`] to compare.
const LOOK: u32 = 6;
/// How many rectangles are placed to see where a supposed one leads.
const FOLLOW: usize = 30;
/// The side of the blocks of cells whose last change is remembered.
const BLOCK: usize = 4;
/// In how many batches the numbers are taken away on the largest board; on a
/// smaller one in more, as there is time for it and it takes more away.
const BATCHES: usize = 60;
/// After how many batches without success everything taken since is put back
/// where the solver is stuck, and after how many at the end everything.
const WAIT: usize = 2;
const LAST: usize = 6;
/// How often a fully numbered board is mended before another is cut.
const MENDS: usize = 300;

const EASY: i64 = 0;
const HARD: i64 = 2;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 7),
    ParamSpec::choice("diff", "Difficulty", &["easy", "normal", "hard"], EASY),
];

impl Puzzle for SideLengths {
    fn id(&self) -> &'static str {
        "sidelengths"
    }
    fn name(&self) -> &'static str {
        "Side Lengths"
    }
    fn blurb(&self) -> &'static str {
        "Divide the board into rectangles, each with at least one number in it, so that every number is the length of \
         a side of its rectangle."
    }
    fn help(&self) -> &'static str {
        "A rectangle may hold several numbers; each of them is its width or its height. Every board has exactly one \
         answer. Easy: look for a cell that only one rectangle can cover. Normal: also see which rectangles would \
         leave a nearby cell without one. Hard: follow what comes of placing a rectangle further. Press on one corner \
         cell and drag to the opposite corner to place a rectangle; it replaces any it overlaps, and the status line \
         says its size. Click inside a rectangle, or right-click it, to remove it. A rectangle is green when it keeps \
         the rule and red when it does not, with the numbers that do not fit it in red. Keys: the arrows move a frame; \
         Enter marks a corner, the arrows stretch the rectangle from it and Enter places it (Enter twice on one cell \
         is a click); X drops the marked corner, or else removes the rectangle under the frame."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5", "w=5,h=5,diff=easy"),
            ("7×7", "w=7,h=7,diff=easy"),
            ("7×7 normal", "w=7,h=7,diff=normal"),
            ("10×10 normal", "w=10,h=10,diff=normal"),
            ("10×10 hard", "w=10,h=10,diff=hard"),
            ("15×15 normal", "w=15,h=15,diff=normal"),
            ("20×20 hard", "w=20,h=20,diff=hard"),
            ("30×30 normal", "w=30,h=30,diff=normal"),
            ("100×100", "w=100,h=100,diff=easy"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, diff) = (p.usize("w"), p.usize("h"), p.get("diff"));
        // A board should need what its level is named for; a small one may
        // take some tries (of 4x4, one in 250 needs the hard level).
        let mut tries = if diff > EASY { 200_000 / (w * h) } else { 0 };
        let made = loop {
            let made = make(w, h, diff, rng);
            if tries == 0 || !unsettled(w, h, diff - 1, &made.pieces, &made.num).is_empty() {
                break made;
            }
            tries -= 1;
        };
        Ok(made.encode(w, h))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, made) = parse(desc)?;
        let num = made.num.iter().map(|&n| n as u32).collect();
        let solution = made.pieces.into_iter().map(|p| Slot { x: p.x, y: p.y, w: p.w, h: p.h, right: true });
        Ok(Session::boxed(Rects::new(w, h, num, solution, Sides)))
    }
}

/// At least one number, and each the width or the height.
struct Sides;

impl Judge for Sides {
    const STRICT: bool = true;

    /// Looks at each cell, as placing a rectangle does too.
    fn right(&self, num: &[u32], w: usize, s: &Slot) -> bool {
        let mut any = false;
        for y in s.y as usize..(s.y + s.h) as usize {
            for &n in num[y * w + s.x as usize..y * w + (s.x + s.w) as usize].iter().filter(|&&n| n > 0) {
                if !self.fits(s, n) {
                    return false;
                }
                any = true;
            }
        }
        any
    }

    fn fits(&self, s: &Slot, n: u32) -> bool {
        n == s.w || n == s.h
    }
}

/// A division of the board and its numbers, 0 for none.
struct Made {
    pieces: Vec<Piece>,
    num: Vec<u8>,
}

impl Made {
    /// The board's size; the sizes of the pieces, each in the first cell still
    /// free, row by row; and by cell 0 for no number, 1 for its piece's width
    /// and 2 for its height, four to a byte.
    fn encode(mut self, w: usize, h: usize) -> Vec<u8> {
        self.pieces.sort_unstable_by_key(|p| (p.y, p.x));
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        let mut kinds = vec![0u8; (w * h).div_ceil(4)];
        for p in &self.pieces {
            out.u8((p.w * 16 + p.h) as u8);
            for i in p.cells(w).filter(|&i| self.num[i] > 0) {
                kinds[i / 4] |= (if self.num[i] as u32 == p.w { 1 } else { 2 }) << (i % 4 * 2);
            }
        }
        out.bytes(&kinds);
        out.0
    }
}

fn parse(desc: &[u8]) -> Result<(usize, usize, Made), String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let (w, h) = (r.range(4, MAX_SIDE)?, r.range(4, MAX_SIDE)?);
    let mut covered = vec![false; w * h];
    let mut pieces = Vec::new();
    for i in 0..w * h {
        if covered[i] {
            continue;
        }
        let size = r.u8()? as usize;
        let (x, y, rw, rh) = (i % w, i / w, size / 16, size % 16);
        if !(1..=LONG.min(w - x)).contains(&rw) || !(1..=LONG.min(h - y)).contains(&rh) {
            return Err(bad());
        }
        let piece = Piece::new(x, y, rw, rh);
        if piece.cells(w).any(|i| std::mem::replace(&mut covered[i], true)) {
            return Err(bad());
        }
        pieces.push(piece);
    }
    let kinds = r.take((w * h).div_ceil(4))?;
    let mut num = vec![0; w * h];
    for p in &pieces {
        let mut any = false;
        for i in p.cells(w) {
            num[i] = match kinds[i / 4] >> (i % 4 * 2) & 3 {
                0 => continue,
                1 => p.w as u8,
                2 => p.h as u8,
                _ => return Err(bad()),
            };
            any = true;
        }
        if !any {
            return Err(bad());
        }
    }
    Ok((w, h, Made { pieces, num }))
}

// ------------------------------------------------------------------ boards

/// A rectangle of the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Piece {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Piece {
    fn new(x: usize, y: usize, w: usize, h: usize) -> Piece {
        Piece { x: x as u32, y: y as u32, w: w as u32, h: h as u32 }
    }

    fn area(&self) -> usize {
        self.w as usize * self.h as usize
    }

    fn cells(&self, w: usize) -> impl Iterator<Item = usize> + use<> {
        let p = *self;
        (p.y..p.y + p.h).flat_map(move |y| (p.x..p.x + p.w).map(move |x| y as usize * w + x as usize))
    }

    fn meets(&self, o: &Piece) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// Cut the board into rectangles of two cells or more, none too large.
fn divide(w: usize, h: usize, rng: &mut Rng) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut stack = vec![(0usize, 0usize, w, h)];
    while let Some((x, y, rw, rh)) = stack.pop() {
        tick(1);
        let area = rw * rh;
        let fits = rw <= LONG && rh <= LONG && area <= LARGE;
        if area <= 3 || (fits && rng.below(LARGE) >= area.saturating_sub(4)) {
            out.push(Piece::new(x, y, rw, rh));
            continue;
        }
        // Four arms around a middle, which no straight cut across makes.
        if rw >= 3 && rh >= 3 && rng.below(100) < 40 {
            let (a, c) = (1 + rng.below(rw - 2), 1 + rng.below(rh - 2));
            let (b, d) = (a + 1 + rng.below(rw - a - 1), c + 1 + rng.below(rh - c - 1));
            let arms = [
                (x, y, b, c),
                (x + b, y, rw - b, d),
                (x + a, y + d, rw - a, rh - d),
                (x, y + c, a, rh - c),
                (x + a, y + c, b - a, d - c),
            ];
            if arms.iter().all(|&(_, _, w, h)| w * h >= 2) {
                stack.extend(arms);
                continue;
            }
        }
        // The nearest a cut may be to an edge for both sides to have two cells.
        let least = |across: usize| 2usize.div_ceil(across);
        let can = [rw >= 2 * least(rh), rh >= 2 * least(rw)];
        let upright = if can[0] && can[1] { rng.below(rw + rh) < rw } else { can[0] };
        if upright {
            let m = least(rh);
            let k = m + rng.below(rw - 2 * m + 1);
            stack.extend([(x, y, k, rh), (x + k, y, rw - k, rh)]);
        } else {
            let m = least(rw);
            let k = m + rng.below(rh - 2 * m + 1);
            stack.extend([(x, y, rw, k), (x, y + k, rw, rh - k)]);
        }
    }
    out
}

// ------------------------------------------------------------------ solver

/// Every rectangle with a number in it whose numbers are all side lengths of it.
fn candidates(w: usize, h: usize, num: &[u8]) -> Vec<Piece> {
    let mut out = Vec::new();
    for i in (0..w * h).filter(|&i| num[i] > 0) {
        as_wide(w, h, num, i, &mut out);
        as_high(w, h, num, i, &mut out);
    }
    out
}

/// Those whose first number, row by row, that is their width is at `i`.
fn as_wide(w: usize, h: usize, num: &[u8], i: usize, out: &mut Vec<Piece>) {
    let (nx, ny, n) = (i % w, i / w, num[i] as usize);
    // The numbers of a row from `x`: whether its width is among them, and the
    // one other number, which has to be the height. `None`: two others.
    let row = |x: usize, y: usize, mut other: usize| {
        tick(1);
        let mut same = false;
        for &m in &num[y * w + x..y * w + x + n] {
            let m = m as usize;
            if m == n {
                same = true;
            } else if m > 0 && m != other {
                if other > 0 {
                    return None;
                }
                other = m;
            }
        }
        Some((same, other))
    };
    if n > w {
        return;
    }
    for x in (nx + 1).saturating_sub(n)..=nx.min(w - n) {
        if num[ny * w + x..ny * w + nx].contains(&num[i]) {
            continue;
        }
        let mut above = 0;
        for top in (0..=ny).rev() {
            match row(x, top, above) {
                Some((same, other)) if top == ny || !same => above = other,
                _ => break,
            }
            let mut other = above;
            for bottom in ny..h {
                if bottom > ny {
                    match row(x, bottom, other) {
                        Some((_, o)) => other = o,
                        None => break,
                    }
                }
                let high = bottom + 1 - top;
                if other > 0 && high > other {
                    break;
                }
                if other == 0 || high == other {
                    out.push(Piece::new(x, top, n, high));
                }
            }
        }
    }
}

/// Those with no number that is their width, and so all of them their height,
/// whose first number, column by column, is at `i`.
fn as_high(w: usize, h: usize, num: &[u8], i: usize, out: &mut Vec<Piece>) {
    let (nx, ny, n) = (i % w, i / w, num[i] as usize);
    let column = |x: usize, y: usize| {
        tick(1);
        let mut same = false;
        for at in y..y + n {
            match num[at * w + x] as usize {
                0 => {}
                m if m == n => same = true,
                _ => return None,
            }
        }
        Some(same)
    };
    if n > h {
        return;
    }
    for y in (ny + 1).saturating_sub(n)..=ny.min(h - n) {
        if column(nx, y).is_none() || (y..ny).any(|at| num[at * w + nx] == num[i]) {
            continue;
        }
        for left in (0..=nx).rev() {
            if left < nx && column(left, y) != Some(false) {
                break;
            }
            for right in nx..w {
                if right > nx && column(right, y).is_none() {
                    break;
                }
                let wide = right + 1 - left;
                if wide != n {
                    out.push(Piece::new(left, y, wide, n));
                }
            }
        }
    }
}

/// What a supposition came to that showed nothing wrong.
#[derive(Clone, Copy, Default)]
struct Tried {
    /// When it was made, 0 for never.
    at: u32,
    /// The blocks it looked at: the first column and row, and the last ones.
    blocks: [u8; 4],
}

/// What a player can conclude, on lists of the rectangles still possible.
struct Solver {
    w: usize,
    rects: Vec<Piece>,
    /// The rectangles over cell `i` are `over[from[i]..to[i]]`.
    from: Vec<u32>,
    to: Vec<u32>,
    over: Vec<u32>,
    alive: Vec<bool>,
    placed: Vec<bool>,
    /// How many live rectangles are over each cell.
    left: Vec<u32>,
    /// Cells that one rectangle is left for, and cells whose rectangles changed.
    single: Vec<u32>,
    changed: Vec<u32>,
    waits: Vec<bool>,
    /// While something is supposed: what was ruled out and placed since.
    supposing: bool,
    gone: Vec<u32>,
    put: Vec<u32>,
    /// The first column and row looked at since, and the last ones.
    seen: [u32; 4],
    /// What came of supposing each rectangle (only at the hard level), how many
    /// rectangles are ruled out for good, and at which count each block changed.
    tried: Vec<Tried>,
    clock: u32,
    blocks: Vec<u32>,
    /// A cell has no rectangle left.
    stuck: bool,
}

impl Solver {
    fn new(w: usize, h: usize, num: &[u8]) -> Solver {
        let rects = candidates(w, h, num);
        let mut from = vec![0u32; w * h + 1];
        let cells = |r: &Piece| r.cells(w);
        for i in rects.iter().flat_map(cells) {
            tick(1);
            from[i + 1] += 1;
        }
        let left = from[1..].to_vec();
        for i in 0..w * h {
            from[i + 1] += from[i];
        }
        let mut next = from.clone();
        let mut over = vec![0; from[w * h] as usize];
        for (c, r) in rects.iter().enumerate() {
            for i in cells(r) {
                over[next[i] as usize] = c as u32;
                next[i] += 1;
            }
        }
        let to = from[1..].to_vec();
        from.pop();
        Solver {
            w,
            from,
            to,
            over,
            alive: vec![true; rects.len()],
            placed: vec![false; rects.len()],
            single: (0..w * h).filter(|&i| left[i] == 1).map(|i| i as u32).collect(),
            changed: (0..w * h).map(|i| i as u32).collect(),
            waits: vec![true; w * h],
            supposing: false,
            gone: Vec::new(),
            put: Vec::new(),
            seen: [0; 4],
            tried: Vec::new(),
            clock: 1,
            blocks: vec![1; w.div_ceil(BLOCK) * h.div_ceil(BLOCK)],
            stuck: left.contains(&0),
            left,
            rects,
        }
    }

    fn cells(&self, c: u32) -> impl Iterator<Item = usize> + use<> {
        self.rects[c as usize].cells(self.w)
    }

    fn live(&self, cell: usize) -> impl Iterator<Item = u32> + '_ {
        let all = self.from[cell] as usize..self.to[cell] as usize;
        self.over[all].iter().copied().filter(|&c| self.alive[c as usize])
    }

    fn rule_out(&mut self, c: u32) {
        if !std::mem::replace(&mut self.alive[c as usize], false) {
            return;
        }
        let r = self.rects[c as usize];
        if self.supposing {
            self.gone.push(c);
            let [x0, y0, x1, y1] = self.seen;
            self.seen = [x0.min(r.x), y0.min(r.y), x1.max(r.x + r.w - 1), y1.max(r.y + r.h - 1)];
        } else {
            self.clock += 1;
            let wide = self.w.div_ceil(BLOCK);
            for y in r.y as usize / BLOCK..=(r.y + r.h - 1) as usize / BLOCK {
                for x in r.x as usize / BLOCK..=(r.x + r.w - 1) as usize / BLOCK {
                    self.blocks[y * wide + x] = self.clock;
                }
            }
        }
        for i in self.cells(c) {
            tick(1);
            self.left[i] -= 1;
            match self.left[i] {
                0 => self.stuck = true,
                1 => self.single.push(i as u32),
                _ => {}
            }
            if !self.supposing && !std::mem::replace(&mut self.waits[i], true) {
                self.changed.push(i as u32);
            }
        }
    }

    fn place(&mut self, c: u32) {
        if std::mem::replace(&mut self.placed[c as usize], true) {
            return;
        }
        if self.supposing {
            self.put.push(c);
        }
        for i in self.cells(c) {
            for k in self.from[i]..self.to[i] {
                // What is supposed is refuted: the rest need not be known.
                if self.supposing && self.stuck {
                    return;
                }
                tick(1);
                let d = self.over[k as usize];
                if d != c {
                    self.rule_out(d);
                }
            }
        }
    }

    /// Place every rectangle that is the only one left for a cell, at most
    /// `most` of them.
    fn singles(&mut self, mut most: usize) {
        while let Some(i) = self.single.pop() {
            if self.stuck || most == 0 {
                return;
            }
            let only = self.live(i as usize).next().unwrap();
            if !self.placed[only as usize] {
                self.place(only);
                most -= 1;
            }
        }
    }

    /// Forget the rectangles ruled out for good over a cell, if they are many.
    fn tidy(&mut self, cell: usize) {
        let (from, to) = (self.from[cell], self.to[cell]);
        if to - from <= 2 * self.left[cell] {
            return;
        }
        let mut end = from;
        for k in from..to {
            let c = self.over[k as usize];
            if self.alive[c as usize] {
                self.over[end as usize] = c;
                end += 1;
            }
        }
        self.to[cell] = end;
    }

    /// Rule out the rectangles that are in the way of every one left for this cell.
    fn look(&mut self, cell: usize) {
        if !(2..=LOOK).contains(&self.left[cell]) {
            return;
        }
        let mut here: Vec<u32> = self.live(cell).collect();
        // Those in the way of all are in the way of the smallest.
        let least = (0..here.len()).min_by_key(|&k| self.rects[here[k] as usize].area()).unwrap();
        here.swap(0, least);
        let first = self.rects[here[0] as usize];
        let mut out = Vec::new();
        for i in first.cells(self.w) {
            self.tidy(i);
            let (x, y) = ((i % self.w) as u32, (i / self.w) as u32);
            for d in self.live(i) {
                tick(1);
                let r = self.rects[d as usize];
                // Each is looked at once, in the first cell it shares.
                let once = r.x.max(first.x) == x && r.y.max(first.y) == y;
                if once && here[1..].iter().all(|&c| r.meets(&self.rects[c as usize])) && !here.contains(&d) {
                    out.push(d);
                }
            }
        }
        for d in out {
            self.rule_out(d);
        }
    }

    /// Suppose a rectangle and place what follows; rule it out if a cell then
    /// has none left.
    fn suppose(&mut self, c: u32) -> bool {
        let r = self.rects[c as usize];
        self.seen = [r.x, r.y, r.x + r.w - 1, r.y + r.h - 1];
        self.supposing = true;
        self.place(c);
        self.singles(FOLLOW);
        let wrong = self.stuck;
        for d in std::mem::take(&mut self.gone) {
            self.alive[d as usize] = true;
            for i in self.cells(d) {
                self.left[i] += 1;
            }
        }
        for d in std::mem::take(&mut self.put) {
            self.placed[d as usize] = false;
        }
        self.single.clear();
        self.stuck = false;
        self.supposing = false;
        if wrong {
            self.rule_out(c);
        } else {
            let blocks = self.seen.map(|at| (at as usize / BLOCK) as u8);
            self.tried[c as usize] = Tried { at: self.clock, blocks };
        }
        wrong
    }

    /// Whether supposing this rectangle again would go as it did: nothing it
    /// looked at has changed.
    fn same(&self, c: u32) -> bool {
        let Tried { at, blocks } = self.tried[c as usize];
        let [x0, y0, x1, y1] = blocks.map(usize::from);
        let wide = self.w.div_ceil(BLOCK);
        at > 0 && (y0..=y1).all(|y| self.blocks[y * wide + x0..=y * wide + x1].iter().all(|&b| b <= at))
    }

    /// Conclude all there is without supposing.
    fn plain(&mut self, level: i64) {
        loop {
            self.singles(usize::MAX);
            if level == EASY || self.stuck {
                return;
            }
            let Some(i) = self.changed.pop() else { return };
            self.waits[i as usize] = false;
            self.look(i as usize);
        }
    }

    /// Conclude all that `level` allows.
    fn solve(&mut self, level: i64) {
        self.plain(level);
        if level < HARD {
            return;
        }
        self.tried = vec![Tried::default(); self.rects.len()];
        loop {
            let mut any = false;
            for c in 0..self.rects.len() as u32 {
                if self.stuck {
                    return;
                }
                let open = self.alive[c as usize] && !self.placed[c as usize];
                if open && !self.same(c) && self.suppose(c) {
                    any = true;
                    self.plain(level);
                }
            }
            if !any {
                return;
            }
        }
    }

    fn open(&self, p: &Piece) -> bool {
        p.cells(self.w).any(|i| self.left[i] != 1)
    }
}

// ---------------------------------------------------------------- generator

/// The pieces the numbers do not settle by what `level` allows.
fn unsettled(w: usize, h: usize, level: i64, pieces: &[Piece], num: &[u8]) -> Vec<u32> {
    let mut s = Solver::new(w, h, num);
    s.solve(level);
    (0..pieces.len() as u32).filter(|&p| s.open(&pieces[p as usize])).collect()
}

fn make(w: usize, h: usize, level: i64, rng: &mut Rng) -> Made {
    loop {
        if let Some(mut made) = full(w, h, level, rng) {
            thin(w, h, level, &mut made, rng);
            return made;
        }
    }
}

/// A division with numbers all over that settle it. `None` if it
/// cannot be mended, which on a small board may be.
fn full(w: usize, h: usize, level: i64, rng: &mut Rng) -> Option<Made> {
    let mut pieces = divide(w, h, rng);
    let mut num = vec![0; w * h];
    let mut open: Vec<u32> = (0..pieces.len() as u32).collect();
    for round in 0..MENDS {
        if round > 1 {
            open = recut(w, h, &mut pieces, &open, rng);
        }
        for p in open.iter().map(|&p| pieces[p as usize]) {
            for i in p.cells(w) {
                num[i] = if rng.below(2) == 0 { p.w } else { p.h } as u8;
            }
            // A square with a number for each of its rows could be strips as well.
            if p.w == p.h && p.w > 1 {
                let mut cells: Vec<usize> = p.cells(w).collect();
                rng.shuffle(&mut cells);
                let keep = 1 + rng.below(p.w as usize - 1);
                cells[keep..].iter().for_each(|&i| num[i] = 0);
            }
        }
        open = unsettled(w, h, level, &pieces, &num);
        if open.is_empty() {
            return Some(Made { pieces, num });
        }
    }
    None
}

/// Make one rectangle of some of the open ones and a neighbour with the same
/// side, cut in two somewhere else if it is too large, or cut one in two where
/// it is. Returns the pieces to
/// number again.
fn recut(w: usize, h: usize, pieces: &mut Vec<Piece>, open: &[u32], rng: &mut Rng) -> Vec<u32> {
    let mut corner = vec![u32::MAX; w * h];
    for (k, p) in pieces.iter().enumerate() {
        corner[p.y as usize * w + p.x as usize] = k as u32;
    }
    let mut dead = vec![false; pieces.len()];
    let mut fresh = vec![false; pieces.len()];
    for &k in open {
        fresh[k as usize] = true;
    }
    for &k in open {
        let p = pieces[k as usize];
        if dead[k as usize] || rng.below(3) == 0 {
            continue;
        }
        // Thin arms around a middle can turn the other way and share no whole
        // side: one of them in two parts cannot.
        if p.area() >= 3 && rng.below(6) == 0 {
            let part = if p.w >= p.h {
                let at = 1 + rng.below(p.w as usize - 1) as u32;
                pieces[k as usize].w = at;
                Piece { x: p.x + at, w: p.w - at, ..p }
            } else {
                let at = 1 + rng.below(p.h as usize - 1) as u32;
                pieces[k as usize].h = at;
                Piece { y: p.y + at, h: p.h - at, ..p }
            };
            corner[part.y as usize * w + part.x as usize] = pieces.len() as u32;
            pieces.push(part);
            dead.push(false);
            fresh.push(true);
            continue;
        }
        let beside = rng.below(2) == 0;
        let (x, y) = if beside { (p.x + p.w, p.y) } else { (p.x, p.y + p.h) };
        if x as usize >= w || y as usize >= h {
            continue;
        }
        let other = corner[y as usize * w + x as usize] as usize;
        let Some(&q) = pieces.get(other).filter(|_| !dead[other]) else { continue };
        if (q.x, q.y) != (x, y) || (if beside { q.h != p.h } else { q.w != p.w }) {
            continue;
        }
        let both = if beside { Piece { w: p.w + q.w, ..p } } else { Piece { h: p.h + q.h, ..p } };
        fresh[other] = true;
        if both.w.max(both.h) as usize <= LONG && both.area() <= LARGE {
            pieces[k as usize] = both;
            dead[other] = true;
            continue;
        }
        // The cut across the long way, leaving two cells at least on both sides.
        let (long, across) = if beside { (both.w, both.h) } else { (both.h, both.w) };
        let least = 2u32.div_ceil(across);
        let at = least + rng.below((long - 2 * least + 1) as usize) as u32;
        if at.max(long - at) as usize > LONG || at.max(long - at) * across > LARGE as u32 {
            continue;
        }
        (pieces[k as usize], pieces[other]) = if beside {
            (Piece { w: at, ..both }, Piece { x: both.x + at, w: long - at, ..both })
        } else {
            (Piece { h: at, ..both }, Piece { y: both.y + at, h: long - at, ..both })
        };
        corner[y as usize * w + x as usize] = u32::MAX;
        corner[pieces[other].y as usize * w + pieces[other].x as usize] = other as u32;
    }
    let mut again = Vec::new();
    let mut kept = 0;
    for k in 0..pieces.len() {
        if !dead[k] {
            pieces[kept] = pieces[k];
            if fresh[k] {
                again.push(kept as u32);
            }
            kept += 1;
        }
    }
    pieces.truncate(kept);
    again
}

/// Take numbers away as long as the solver still finishes and every piece keeps
/// one.
///
/// The whole board is solved once a batch, and each part of it goes at its own
/// pace: where the solver got stuck, numbers are put back, and none is taken
/// until it is through there again.
fn thin(w: usize, h: usize, level: i64, made: &mut Made, rng: &mut Rng) {
    let Made { pieces, num } = made;
    let mut owner = vec![0u32; w * h];
    let mut kept: Vec<u32> = pieces.iter().map(|p| p.cells(w).filter(|&i| num[i] > 0).count() as u32).collect();
    for (k, p) in pieces.iter().enumerate() {
        p.cells(w).for_each(|i| owner[i] = k as u32);
    }
    // The numbers taken from each piece, in order, with the batch.
    let mut taken: Vec<Vec<(usize, u32, u8)>> = vec![Vec::new(); pieces.len()];
    let mut order: Vec<u32> = (0..(w * h) as u32).filter(|&i| num[i as usize] > 0).collect();
    rng.shuffle(&mut order);
    let scale = (MAX_SIDE as f32 / ((w * h) as f32).sqrt()).max(1.0);
    let size = order.len().div_ceil((BATCHES as f32 * scale) as usize);
    // The batch since which the solver is stuck in a piece.
    let mut since = vec![usize::MAX; pieces.len()];
    // The batches since the last whole one.
    let mut rest = 0;
    for batch in 0.. {
        let mut tried = 0;
        let mut later = Vec::new();
        while tried < size {
            let Some(i) = order.pop() else { break };
            let k = owner[i as usize] as usize;
            if since[k] < batch {
                later.push(i);
            } else if kept[k] > 1 {
                kept[k] -= 1;
                taken[k].push((batch, i, std::mem::take(&mut num[i as usize])));
                tried += 1;
            }
        }
        rest = if tried < size { rest + 1 } else { 0 };
        // They wait for their turn after the others.
        order.splice(0..0, later);
        let open = unsettled(w, h, level, pieces, num);
        if open.is_empty() && order.is_empty() {
            return;
        }
        let before = std::mem::replace(&mut since, vec![usize::MAX; pieces.len()]);
        open.iter().for_each(|&k| since[k as usize] = before[k as usize].min(batch));
        let mut lost = false;
        // Put back the last number of a piece if it was taken in `from` or later.
        let mut back = |k: u32, from: usize| {
            let last = taken[k as usize].pop_if(|t| t.0 >= from);
            if let Some((_, i, n)) = last {
                num[i as usize] = n;
                kept[k as usize] += 1;
            }
            last.is_some()
        };
        // The fault is in what was taken since the solver was last through
        // here: from the pieces themselves that lie together, or else from one
        // beside them, or else it was taken before.
        for group in groups(w, h, pieces, &owner, &since) {
            let beside = |k: u32| {
                let p = pieces[k as usize];
                let xs = p.x.saturating_sub(1)..(p.x + p.w + 1).min(w as u32);
                let ys = p.y.saturating_sub(1)..(p.y + p.h + 1).min(h as u32);
                ys.flat_map(move |y| xs.clone().map(move |x| y as usize * w + x as usize))
            };
            let from = |k: u32| since[k as usize];
            let mut any = false;
            for &k in &group {
                any |= back(k, from(k));
                // Where that was not enough, all that was taken here and around
                // since it was settled, and at last what was taken before.
                let waited = batch - since[k as usize];
                if waited >= WAIT {
                    let from = if waited >= LAST && rest >= LAST { 0 } else { from(k) };
                    while back(k, from) {
                        any = true;
                    }
                    beside(k).for_each(|i| any |= back(owner[i], from));
                }
            }
            any = any || group.iter().any(|&k| beside(k).any(|i| back(owner[i], from(k))));
            any = any || group.iter().any(|&k| beside(k).any(|i| back(owner[i], 0)));
            lost |= !any;
        }
        if lost {
            (0..pieces.len() as u32).for_each(|k| while back(k, 0) {});
        }
    }
}

/// The pieces the solver is stuck in, those that touch together.
fn groups(w: usize, h: usize, pieces: &[Piece], owner: &[u32], since: &[usize]) -> Vec<Vec<u32>> {
    let mut seen: Vec<bool> = since.iter().map(|&s| s == usize::MAX).collect();
    let mut out = Vec::new();
    for k in 0..pieces.len() {
        if std::mem::replace(&mut seen[k], true) {
            continue;
        }
        let mut group = vec![k as u32];
        let mut at = 0;
        while let Some(&k) = group.get(at) {
            at += 1;
            for i in pieces[k as usize].cells(w) {
                tick(1);
                let (x, y) = (i % w, i / w);
                let near =
                    [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)];
                for (_, j) in near.into_iter().filter(|n| n.0) {
                    if !std::mem::replace(&mut seen[owner[j] as usize], true) {
                        group.push(owner[j]);
                    }
                }
            }
        }
        out.push(group);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::cursor::press_at;
    use crate::work::{counted, within};
    use crate::{Button, Input, generate, key, load};

    const LEVELS: [&str; 3] = ["easy", "normal", "hard"];

    fn parsed(params: &str, seed: &str) -> (usize, usize, Made) {
        parse(&generate("sidelengths", params, seed).unwrap()).unwrap()
    }

    /// The rule, by looking at every cell.
    fn keeps(w: usize, num: &[u8], p: &Piece) -> bool {
        let inside: Vec<u32> = p.cells(w).map(|i| num[i] as u32).filter(|&n| n > 0).collect();
        !inside.is_empty() && inside.iter().all(|&n| n == p.w || n == p.h)
    }

    /// Ways to divide the board, up to two, by trying every rectangle on the
    /// first free cell; nothing of the solver is used.
    fn count(w: usize, h: usize, num: &[u8], used: &mut [bool]) -> usize {
        let Some(first) = used.iter().position(|u| !u) else { return 1 };
        let (x, y) = (first % w, first / w);
        let mut found = 0;
        for rw in 1..=w - x {
            for rh in 1..=h - y {
                let p = Piece::new(x, y, rw, rh);
                if p.cells(w).any(|i| used[i]) || !keeps(w, num, &p) {
                    continue;
                }
                p.cells(w).for_each(|i| used[i] = true);
                found += count(w, h, num, used);
                p.cells(w).for_each(|i| used[i] = false);
                if found > 1 {
                    return found;
                }
            }
        }
        found
    }

    #[test]
    fn small_boards_have_exactly_one_answer() {
        for (w, h, seeds) in [(4, 4, 15), (5, 5, 15), (7, 4, 8), (4, 8, 8), (6, 6, 8), (7, 7, 3)] {
            for diff in LEVELS {
                for seed in 0..seeds {
                    let (_, _, made) = parsed(&format!("w={w},h={h},diff={diff}"), &format!("s{seed}"));
                    let ways = count(w, h, &made.num, &mut vec![false; w * h]);
                    assert_eq!(ways, 1, "{w}x{h} {diff} seed {seed}");
                }
            }
        }
    }

    /// The list the solver starts from is every rectangle that keeps the rule, once.
    #[test]
    fn every_possible_rectangle_is_listed_once() {
        let mut rng = Rng::new(8);
        for round in 0..300 {
            let (w, h) = (1 + rng.below(8), 1 + rng.below(8));
            let num: Vec<u8> =
                (0..w * h).map(|_| if rng.below(5) < 1 + round % 4 { 1 + rng.below(4) as u8 } else { 0 }).collect();
            let place = |p: &Piece| (p.x, p.y, p.w, p.h);
            let mut listed: Vec<_> = candidates(w, h, &num).iter().map(place).collect();
            listed.sort_unstable();
            let mut all = Vec::new();
            for (x, y) in (0..w).flat_map(|x| (0..h).map(move |y| (x, y))) {
                for (rw, rh) in (1..=w - x).flat_map(|rw| (1..=h - y).map(move |rh| (rw, rh))) {
                    let p = Piece::new(x, y, rw, rh);
                    if keeps(w, &num, &p) {
                        all.push(place(&p));
                    }
                }
            }
            all.sort_unstable();
            assert_eq!(listed, all, "{w}x{h} {num:?}");
        }
    }

    #[test]
    fn boards_keep_the_rules() {
        for (params, seed) in [("w=9,h=7", "a"), ("w=40,h=25,diff=normal", "b"), ("w=4,h=60", "c"), ("w=99,h=80", "d")]
        {
            let (w, h, made) = parsed(params, seed);
            assert!(made.pieces.iter().all(|p| keeps(w, &made.num, p)), "{params}");
            assert_eq!(made.pieces.iter().map(Piece::area).sum::<usize>(), w * h);
            let numbers = made.num.iter().filter(|&&n| n > 0).count();
            assert!(numbers * 100 > 10 * w * h && numbers * 100 < 45 * w * h, "{params}: {numbers} numbers");
        }
    }

    #[test]
    fn levels_need_what_they_say() {
        let sides = [(4, 12), (5, 8), (6, 8), (7, 3), (8, 3), (10, 3), (15, 3), (20, 3)];
        for (side, seed) in sides.into_iter().flat_map(|(side, seeds)| (0..seeds).map(move |seed| (side, seed))) {
            for (level, diff) in LEVELS.into_iter().enumerate() {
                let (w, h, made) = parsed(&format!("w={side},h={side},diff={diff}"), &format!("level{seed}"));
                let solved = |level: usize| unsettled(w, h, level as i64, &made.pieces, &made.num).is_empty();
                assert!(solved(level), "{side} {diff} {seed}");
                assert!(level == 0 || !solved(level - 1), "{side} {diff} {seed}");
            }
        }
    }

    #[test]
    fn generating_grows_with_the_board() {
        let (_, work) = counted(|| generate("sidelengths", "w=100,h=100,diff=easy", "work").unwrap());
        within(work, 9000, 100 * 100);
        let (_, work) = counted(|| generate("sidelengths", "w=60,h=60,diff=hard", "work").unwrap());
        within(work, 100_000, 60 * 60);
    }

    fn drag(game: &mut dyn Game, p: &Piece, button: Button) {
        let (ax, ay) = (p.x as f32 + 0.5, p.y as f32 + 0.5);
        let (bx, by) = ((p.x + p.w) as f32 - 0.5, (p.y + p.h) as f32 - 0.5);
        game.input(&Input::Down { x: ax, y: ay, button });
        game.input(&Input::Drag { x: bx, y: by, button });
        game.input(&Input::Up { x: bx, y: by, button });
    }

    #[test]
    fn dragging_the_answer_wins() {
        let desc = generate("sidelengths", "w=10,h=8,diff=normal", "drag").unwrap();
        let (_, _, made) = parse(&desc).unwrap();
        let mut game = load("sidelengths", &desc).unwrap();
        for p in &made.pieces {
            assert!(!game.solved());
            drag(&mut *game, p, Button::Left);
        }
        assert!(game.solved() && game.status().starts_with("80 of 80"), "{}", game.status());
        drag(&mut *game, &Piece { w: 1, h: 1, ..made.pieces[0] }, Button::Right);
        assert!(!game.solved());
        assert!(game.undo() && game.solved());
    }

    /// Two numbers, 3 and 2, in a 3x2 block beside a 1x2 strip with a 2, above
    /// two strips of four.
    fn small() -> Vec<u8> {
        let mut out = Writer::new();
        for v in [4, 4, 0x32, 0x12, 0x41, 0x41] {
            out.u8(v);
        }
        out.bytes(&[0b10_00_00_01, 0b00_10_00_00, 1, 2]);
        out.0
    }

    #[test]
    fn rectangles_are_judged() {
        let (w, _, made) = parse(&small()).unwrap();
        assert_eq!(made.num, [3, 0, 0, 2, 0, 0, 2, 0, 4, 0, 0, 0, 1, 0, 0, 0]);
        let num: Vec<u32> = made.num.iter().map(|&n| n as u32).collect();
        let right = |x, y, rw, rh| Sides.right(&num, w, &Slot { x, y, w: rw, h: rh, right: false });
        assert!(right(0, 0, 3, 2) && right(3, 0, 1, 2) && right(0, 2, 4, 1) && right(0, 3, 4, 1));
        assert!(!right(1, 0, 2, 1), "no number");
        assert!(!right(0, 0, 4, 2), "a 3 in a 4x2");
        assert!(!right(0, 0, 1, 1), "a 3 alone");
        assert!(!right(0, 0, 3, 3), "a 2 and a 4 in a 3x3");
    }

    #[test]
    fn a_mistake_is_red_and_the_size_is_told() {
        use crate::{Canvas, Theme, View};
        let mut game = load("sidelengths", &small()).unwrap();
        let shows = |game: &dyn Game, colour: u32| {
            let mut c = Canvas::default();
            game.draw(&View { x0: 0.0, y0: 0.0, x1: 4.0, y1: 4.0, scale: 40.0 }, &Theme::LIGHT, &mut c);
            c.cmds.contains(&(colour as f32))
        };
        assert!(!shows(&*game, Theme::LIGHT.err) && !shows(&*game, Theme::LIGHT.good));
        drag(&mut *game, &Piece::new(0, 0, 4, 2), Button::Left);
        assert!(shows(&*game, Theme::LIGHT.err) && game.status().starts_with("0 of 16"));
        // Green before it is let go, and in place of the wrong one after.
        game.input(&Input::Down { x: 0.5, y: 0.5, button: Button::Left });
        game.input(&Input::Drag { x: 2.5, y: 1.5, button: Button::Left });
        assert!(game.status().starts_with("3 wide, 2 high."), "{}", game.status());
        assert!(shows(&*game, Theme::LIGHT.good));
        game.input(&Input::Up { x: 2.5, y: 1.5, button: Button::Left });
        assert!(!shows(&*game, Theme::LIGHT.err) && game.status().starts_with("6 of 16"));
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("sidelengths", "", "keys").unwrap();
        let (w, _, made) = parse(&desc).unwrap();
        let mut game = load("sidelengths", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for p in &made.pieces {
            assert!(!game.solved());
            press_at(&mut *game, w, &mut at, p.cells(w).last().unwrap(), key::ENTER);
            press_at(&mut *game, w, &mut at, p.cells(w).next().unwrap(), key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
        press_at(&mut *game, w, &mut at, 0, 'x' as u32);
        assert!(!game.solved());
    }

    #[test]
    fn a_board_against_the_rules_is_an_error() {
        let good = small();
        assert!(load("sidelengths", &good).is_ok());
        for (at, byte) in [(2, 0x52), (2, 0x02), (3, 0x13), (4, 0x43), (8, 0), (6, 0b11)] {
            let mut bad = good.clone();
            bad[at] = byte;
            assert!(load("sidelengths", &bad).is_err(), "byte {at} as {byte:#x}");
        }
        assert!(load("sidelengths", &good[..good.len() - 1]).is_err());
    }

    /// What boards are like: `cargo test --release ... what_boards -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn what_boards_are_like() {
        for (w, h) in [(4, 4), (5, 5), (6, 6), (7, 7), (10, 10), (15, 15), (30, 30), (100, 100)] {
            for (level, name) in LEVELS.into_iter().enumerate() {
                let n = (4_000 / (w * h)).clamp(1, 20);
                let (mut pieces, mut clues, mut rects, mut easier) = (0, 0, 0, 0);
                let start = std::time::Instant::now();
                let boards: Vec<_> = (0..n)
                    .map(|seed| generate("sidelengths", &format!("w={w},h={h},diff={name}"), &seed.to_string()))
                    .collect();
                let took = start.elapsed() / n as u32;
                for desc in boards {
                    let (_, _, made) = parse(&desc.unwrap()).unwrap();
                    pieces += made.pieces.len();
                    clues += made.num.iter().filter(|&&n| n > 0).count();
                    rects += candidates(w, h, &made.num).len();
                    let below = level as i64 - 1;
                    easier += (level > 0 && unsettled(w, h, below, &made.pieces, &made.num).is_empty()) as usize;
                }
                let per = |a: usize, b: usize| a as f32 / b as f32;
                println!(
                    "{w}x{h} {name}: {n} boards, {:.1} cells and {:.2} numbers a piece, {:.0}% numbers, {:.1} rectangles possible a piece, {easier} easier than named, {took:.1?} each",
                    per(w * h * n, pieces),
                    per(clues, pieces),
                    100.0 * per(clues, w * h * n),
                    per(rects, pieces)
                );
            }
        }
    }
}
