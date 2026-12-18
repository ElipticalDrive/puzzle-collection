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
//! could lie either way), and then takes numbers away in batches. Where the
//! solver gets stuck, numbers of the batch are put back. So the board is always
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
/// In how many batches the numbers are taken away.
const BATCHES: usize = 60;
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
        // take some tries, and the smallest may have none that does.
        let mut tries = if diff > EASY { (20_000 / (w * h)).min(400) } else { 0 };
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

/// What a player can conclude, on lists of the rectangles still possible.
struct Solver {
    w: usize,
    rects: Vec<Piece>,
    /// The rectangles over cell `i` are `over[from[i]..from[i + 1]]`.
    from: Vec<u32>,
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
        Solver {
            w,
            from,
            over,
            alive: vec![true; rects.len()],
            placed: vec![false; rects.len()],
            single: (0..w * h).filter(|&i| left[i] == 1).map(|i| i as u32).collect(),
            changed: (0..w * h).map(|i| i as u32).collect(),
            waits: vec![true; w * h],
            supposing: false,
            gone: Vec::new(),
            put: Vec::new(),
            stuck: left.contains(&0),
            left,
            rects,
        }
    }

    fn cells(&self, c: u32) -> impl Iterator<Item = usize> + use<> {
        self.rects[c as usize].cells(self.w)
    }

    fn live(&self, cell: usize) -> impl Iterator<Item = u32> + '_ {
        let all = self.from[cell] as usize..self.from[cell + 1] as usize;
        self.over[all].iter().copied().filter(|&c| self.alive[c as usize])
    }

    fn rule_out(&mut self, c: u32) {
        if !std::mem::replace(&mut self.alive[c as usize], false) {
            return;
        }
        if self.supposing {
            self.gone.push(c);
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
            for k in self.from[i]..self.from[i + 1] {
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

    /// Rule out the rectangles that are in the way of every one left for this cell.
    fn look(&mut self, cell: usize) {
        if !(2..=LOOK).contains(&self.left[cell]) {
            return;
        }
        let here: Vec<u32> = self.live(cell).collect();
        let mut out = Vec::new();
        for i in self.cells(here[0]) {
            for d in self.live(i) {
                tick(1);
                let r = self.rects[d as usize];
                if !here.contains(&d) && here[1..].iter().all(|&c| r.meets(&self.rects[c as usize])) {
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
        }
        wrong
    }

    /// Conclude all that `level` allows.
    fn solve(&mut self, level: i64) {
        loop {
            self.singles(usize::MAX);
            if level == EASY || self.stuck {
                return;
            }
            if let Some(i) = self.changed.pop() {
                self.waits[i as usize] = false;
                self.look(i as usize);
                continue;
            }
            if level < HARD {
                return;
            }
            let mut any = false;
            for c in 0..self.rects.len() {
                if self.alive[c] && !self.placed[c] && self.suppose(c as u32) {
                    any = true;
                    self.singles(usize::MAX);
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

/// Take numbers away as long as the solver still finishes and every piece keeps one.
fn thin(w: usize, h: usize, level: i64, made: &mut Made, rng: &mut Rng) {
    let Made { pieces, num } = made;
    let mut owner = vec![0u32; w * h];
    let mut kept: Vec<u32> = pieces.iter().map(|p| p.cells(w).filter(|&i| num[i] > 0).count() as u32).collect();
    for (k, p) in pieces.iter().enumerate() {
        p.cells(w).for_each(|i| owner[i] = k as u32);
    }
    let mut order: Vec<u32> = (0..(w * h) as u32).collect();
    rng.shuffle(&mut order);
    let size = (w * h).div_ceil(BATCHES);
    for batch in order.chunks(size) {
        let mut out: Vec<(usize, u8)> = Vec::new();
        for &i in batch {
            let i = i as usize;
            if num[i] > 0 && kept[owner[i] as usize] > 1 {
                kept[owner[i] as usize] -= 1;
                out.push((i, std::mem::take(&mut num[i])));
            }
        }
        while !out.is_empty() {
            let open = unsettled(w, h, level, pieces, num);
            if open.is_empty() {
                break;
            }
            // Put back one of each piece it is stuck in, or all if none is there.
            let before = out.len();
            let mut last = u32::MAX;
            out.sort_unstable_by_key(|&(i, _)| owner[i]);
            let mut back = |i: usize, n: u8, any: bool| {
                let k = owner[i];
                let here = any || (k != last && open.binary_search(&k).is_ok());
                if here {
                    last = k;
                    num[i] = n;
                    kept[k as usize] += 1;
                }
                here
            };
            out.retain(|&(i, n)| !back(i, n, false));
            if out.len() == before {
                out.retain(|&(i, n)| !back(i, n, true));
            }
        }
    }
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
        for (side, seed) in [6, 7, 8, 10, 15, 20].into_iter().flat_map(|side| [(side, 0), (side, 1), (side, 2)]) {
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
        for (w, h) in [(4, 4), (5, 5), (7, 7), (10, 10), (15, 15), (30, 30), (100, 100)] {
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
