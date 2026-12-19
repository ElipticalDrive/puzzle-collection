//! Knight's Tour: move a chess knight so that it visits every square of the
//! board exactly once.
//!
//! Generation makes one tour, which "Solve" plays back. Any other tour that
//! obeys the shown numbers wins too, so nothing has to be proven unique.
//!
//! * Boards up to [`WHOLE_LIMIT`] squares: Warnsdorff's rule (go where there
//!   are fewest ways onward), and when the knight gets stuck the path is
//!   rotated (reverse its tail at a square next to the end) until it can go
//!   on, and for closed tours until the two ends meet.
//! * Larger boards, where Warnsdorff's rule fails more and more often: the
//!   board is cut into blocks of about 10×10, each gets a closed tour of its
//!   own, and neighbouring loops are spliced by exchanging one move of each.
//!   This is linear in the size of the board. A block with an odd number of
//!   squares gets an open path, hooked onto the big loop at the end.
//!
//! Holes are removed before the tour is searched for; their number is lowered
//! where no tour is found.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer, key,
};

pub struct KnightsTour;

const MIN_SIDE: usize = 3;
const MAX_SIDE: usize = 1000;
/// Boards 3 or 4 squares wide are at most this long: their tours cannot be
/// pieced together from blocks, and searching longer ones gets unreliable.
const NARROW_LIMIT: usize = 50;
/// Up to this many squares the tour is searched for on the whole board.
const WHOLE_LIMIT: usize = 1600;
/// With numbers given, every square with a multiple of this move number shows it.
const WAY_STEP: usize = 8;
const NONE: u32 = u32::MAX;
/// How long the knight takes to jump or to step back.
const HOP_MS: u32 = 150;

const JUMPS: [(isize, isize); 8] = [(1, -2), (2, -1), (2, 1), (1, 2), (-1, 2), (-2, 1), (-2, -1), (-1, -2)];

static SPEC: [ParamSpec; 5] = [
    ParamSpec::int("w", "Width", MIN_SIDE as i64, MAX_SIDE as i64, 6),
    ParamSpec::int("h", "Height", MIN_SIDE as i64, MAX_SIDE as i64, 6),
    ParamSpec::choice("closed", "Closed tour", &["off", "on"], 0),
    ParamSpec::int("holes", "Holes (%)", 0, 20, 0),
    ParamSpec::choice("given", "Given", &["start", "numbers"], 0),
];

impl Puzzle for KnightsTour {
    fn id(&self) -> &'static str {
        "knightstour"
    }
    fn name(&self) -> &'static str {
        "Knight's Tour"
    }
    fn blurb(&self) -> &'static str {
        "Move a chess knight so that it visits every square of the board exactly once."
    }
    fn help(&self) -> &'static str {
        "Click a square a knight's move away to jump there; click the knight, right-click or press Backspace to \
         step back. Dots mark where it can go next (zoomed in, with the number of ways onward from there). Ringed \
         numbers must be visited at exactly that move. In a closed tour the last square must be a knight's move \
         from the first. Any tour that obeys these rules wins, at every size. Sizes without a tour are enlarged, \
         boards 3 or 4 wide are at most 50 long, and there may be fewer holes than asked for. \
         Solve steps back to where your path leaves the tour it knows, and goes on along that one."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5×5", "w=5,h=5,closed=off,holes=0,given=start"),
            ("6×6", "w=6,h=6,closed=off,holes=0,given=start"),
            ("8×8", "w=8,h=8,closed=off,holes=0,given=start"),
            ("8×8 closed", "w=8,h=8,closed=on,holes=0,given=start"),
            ("8×8 with numbers", "w=8,h=8,closed=off,holes=0,given=numbers"),
            ("10×10 with holes", "w=10,h=10,closed=off,holes=10,given=start"),
            ("30×20", "w=30,h=20,closed=off,holes=0,given=numbers"),
            ("200×150", "w=200,h=150,closed=off,holes=0,given=numbers"),
            ("1000×700", "w=1000,h=700,closed=off,holes=0,given=numbers"),
        ]
    }

    fn animated(&self) -> bool {
        true
    }

    fn adjust(&self, p: &mut Params) {
        let (w, h) = fit(p.usize("w"), p.usize("h"), p.get("closed") == 1);
        p.set("w", w as i64);
        p.set("h", h as i64);
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let closed = p.get("closed") == 1;
        let (w, h) = fit(p.usize("w"), p.usize("h"), closed);
        let pct = p.usize("holes");
        let order = if w * h > WHOLE_LIMIT && w.min(h) >= 5 {
            pieced(w, h, closed, pct, rng)
        } else {
            holed(w, h, closed, pct, rng)
        }
        .ok_or("no tour found for these settings; try another seed")?;
        Ok(describe(w, h, closed, &order, p.get("given") == 1))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

/// The nearest size, not smaller where possible, on which a tour exists.
fn fit(w: usize, h: usize, closed: bool) -> (usize, usize) {
    let (mut m, mut n) = (w.min(h), w.max(h));
    loop {
        let before = (m, n);
        if closed {
            if m == 4 {
                m = 5;
            } else if m == 3 && n < 10 {
                n = 10;
            } else if m * n % 2 == 1 {
                n = if n < MAX_SIDE { n + 1 } else { n - 1 };
            }
        } else if m == 3 && n == 3 {
            n = 4;
        } else if m == 3 && (n == 5 || n == 6) {
            n = 7;
        } else if m == 4 && n == 4 {
            n = 5;
        }
        if m <= 4 {
            n = n.min(NARROW_LIMIT);
        }
        (m, n) = (m.min(n), m.max(n));
        if (m, n) == before {
            break;
        }
    }
    if w <= h { (m, n) } else { (n, m) }
}

/// The square one knight's jump `d` away from `i`, if it is on the board.
fn jump(i: usize, d: usize, w: usize, h: usize) -> Option<usize> {
    let (dx, dy) = JUMPS[d];
    let x = (i % w).checked_add_signed(dx)?;
    let y = (i / w).checked_add_signed(dy)?;
    (x < w && y < h).then(|| y * w + x)
}

fn knight(a: usize, b: usize, w: usize) -> bool {
    let (dx, dy) = ((a % w).abs_diff(b % w), (a / w).abs_diff(b / w));
    dx + dy == 3 && dx != 0 && dy != 0
}

fn colour(i: usize, w: usize) -> usize {
    (i % w + i / w) & 1
}

/// Remove `count` squares, taking the two chequer colours in turn (the colour
/// with more squares first), leaving every square at least two neighbours and
/// the board connected. `None` if this attempt did not manage that.
fn punch(w: usize, h: usize, count: usize, rng: &mut Rng) -> Option<Vec<bool>> {
    let n = w * h;
    let mut hole = vec![false; n];
    if count == 0 {
        return Some(hole);
    }
    let neighbours = |i: usize, hole: &[bool]| (0..8).filter_map(|d| jump(i, d, w, h)).filter(|&j| !hole[j]).count();
    let (mut done, mut tries) = (0, 0);
    while done < count {
        tries += 1;
        if tries > 20 * count + 100 {
            return None;
        }
        let i = rng.below(n);
        if hole[i] || colour(i, w) != done % 2 {
            continue;
        }
        hole[i] = true;
        if (0..8).filter_map(|d| jump(i, d, w, h)).any(|j| !hole[j] && neighbours(j, &hole) < 2) {
            hole[i] = false;
            continue;
        }
        done += 1;
    }
    let first = hole.iter().position(|&x| !x)?;
    let mut seen = hole.clone();
    seen[first] = true;
    let mut stack = vec![first];
    let mut reached = 1;
    while let Some(i) = stack.pop() {
        for j in (0..8).filter_map(|d| jump(i, d, w, h)) {
            if !seen[j] {
                seen[j] = true;
                reached += 1;
                stack.push(j);
            }
        }
    }
    (reached == n - count).then_some(hole)
}

/// One attempt at a tour of the squares that are not holes.
fn search(w: usize, h: usize, hole: &[bool], closed: bool, rng: &mut Rng) -> Option<Vec<u32>> {
    let n = w * h;
    let mut nb = vec![[NONE; 8]; n];
    let mut deg = vec![0u8; n];
    let mut free = [Vec::new(), Vec::new()];
    for i in (0..n).filter(|&i| !hole[i]) {
        free[colour(i, w)].push(i);
        for j in (0..8).filter_map(|d| jump(i, d, w, h)).filter(|&j| !hole[j]) {
            nb[i][deg[i] as usize] = j as u32;
            deg[i] += 1;
        }
    }
    let (a, b) = (free[0].len(), free[1].len());
    let total = a + b;
    if a.abs_diff(b) > 1 || (closed && a != b) {
        return None;
    }
    // With one colour in the majority the tour must start on it.
    let start = match a.cmp(&b) {
        std::cmp::Ordering::Greater => free[0][rng.below(a)],
        std::cmp::Ordering::Less => free[1][rng.below(b)],
        std::cmp::Ordering::Equal => {
            let k = rng.below(total);
            if k < a { free[0][k] } else { free[1][k - a] }
        }
    };

    let mut path: Vec<u32> = Vec::with_capacity(total);
    let mut pos = vec![NONE; n];
    // `deg` counts the neighbours not yet on the path.
    let push = |s: usize, path: &mut Vec<u32>, pos: &mut [u32], deg: &mut [u8]| {
        pos[s] = path.len() as u32;
        path.push(s as u32);
        for &j in nb[s].iter().take_while(|&&j| j != NONE) {
            deg[j as usize] -= 1;
        }
    };
    push(start, &mut path, &mut pos, &mut deg);
    let centre = |s: usize| (2 * (s % w)).abs_diff(w - 1).pow(2) + (2 * (s / w)).abs_diff(h - 1).pow(2);
    let mut rotations = 40 * total + 200;
    loop {
        let end = path[path.len() - 1] as usize;
        if path.len() == total && (!closed || knight(end, path[0] as usize, w)) {
            return Some(path);
        }
        let mut best: Option<(u8, usize, u64, usize)> = None;
        for &j in nb[end].iter().take_while(|&&j| j != NONE) {
            let j = j as usize;
            if pos[j] == NONE {
                // Fewest ways onward, then farthest from the centre, then chance.
                let k = (deg[j], usize::MAX - centre(j), rng.next_u64(), j);
                best = Some(best.map_or(k, |old| old.min(k)));
            }
        }
        if let Some((_, _, _, j)) = best {
            push(j, &mut path, &mut pos, &mut deg);
            continue;
        }
        rotations -= 1;
        if rotations == 0 {
            return None;
        }
        let m = nb[end].iter().take_while(|&&j| j != NONE).count();
        let pivot = if m == 0 { NONE } else { pos[nb[end][rng.below(m)] as usize] };
        let pivot = pivot as usize;
        let from = if pivot + 2 < path.len() {
            pivot + 1
        } else if !closed && a == b && rng.below(8) == 0 {
            // Go on from the other end instead.
            0
        } else {
            continue;
        };
        path[from..].reverse();
        for (k, &s) in path.iter().enumerate().skip(from) {
            pos[s as usize] = k as u32;
        }
    }
}

/// Holes and a tour on one board (or block), with fewer holes each time
/// several attempts in a row fail.
fn holed_tour(w: usize, h: usize, closed: bool, mut count: usize, rng: &mut Rng) -> Option<Vec<u32>> {
    loop {
        for _ in 0..if count == 0 { 200 } else { 8 } {
            if let Some(hole) = punch(w, h, count, rng)
                && let Some(path) = search(w, h, &hole, closed, rng)
            {
                return Some(path);
            }
        }
        if count == 0 {
            return None;
        }
        count -= if closed && count >= 2 { 2 } else { 1 };
    }
}

/// A tour of the whole board, searched for in one piece.
fn holed(w: usize, h: usize, closed: bool, pct: usize, rng: &mut Rng) -> Option<Vec<u32>> {
    let mut count = (w * h * pct + 50) / 100;
    if closed {
        count &= !1;
    }
    let mut path = holed_tour(w, h, closed, count, rng)?;
    if closed {
        let k = rng.below(path.len());
        path.rotate_left(k);
    }
    if rng.below(2) == 1 {
        path.reverse();
    }
    Some(path)
}

/// Cut a side of at least 5 into even lengths of about 10; an odd side gives
/// its spare square to the last piece.
fn cut(n: usize) -> Vec<usize> {
    let count = (n / 10).max(1);
    let half = n / 2;
    let mut out: Vec<usize> = (0..count).map(|k| 2 * ((k + 1) * half / count - k * half / count)).collect();
    out[count - 1] += n % 2;
    out
}

/// Replace `old` by `new` among the two tour neighbours of a square.
fn relink(link: &mut [[u32; 2]], at: usize, old: u32, new: u32) {
    let slot = if link[at][0] == old { 0 } else { 1 };
    link[at][slot] = new;
}

/// A block of the board: left, top, width, height.
#[derive(Clone, Copy)]
struct Block {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Block {
    fn holds(&self, s: usize, w: usize) -> bool {
        (s % w).wrapping_sub(self.x) < self.w && (s / w).wrapping_sub(self.y) < self.h
    }

    /// The board square of the block's own square `s`.
    fn at(&self, s: usize, w: usize) -> usize {
        (self.y + s / self.w) * w + self.x + s % self.w
    }
}

/// Join the loop through block `b` to the loop through its neighbour, of which
/// `strip` is the part within a jump of `b`: moves u-v there and x-y in `b`
/// become u-x and v-y.
fn splice(link: &mut [[u32; 2]], w: usize, h: usize, strip: Block, b: Block, rng: &mut Rng) -> bool {
    let size = strip.w * strip.h;
    let offset = rng.below(size);
    for k in 0..size {
        let u = strip.at((k + offset) % size, w);
        for x in (0..8).filter_map(|d| jump(u, d, w, h)).filter(|&x| b.holds(x, w)) {
            for v in link[u] {
                for y in link[x] {
                    if v == NONE || y == NONE || !knight(v as usize, y as usize, w) {
                        continue;
                    }
                    relink(link, u, v, x as u32);
                    relink(link, v as usize, u as u32, y);
                    relink(link, x, y, u as u32);
                    relink(link, y as usize, x as u32, v);
                    return true;
                }
            }
        }
    }
    false
}

/// Open one move of the big loop and hook the path `first..last` of block `b`
/// onto it. Returns where the resulting path starts.
fn hook(link: &mut [[u32; 2]], w: usize, h: usize, b: Block, ends: [usize; 2], rng: &mut Rng) -> Option<usize> {
    let [first, last] = ends;
    let (end, other, c) = [(first, last), (last, first)].into_iter().find_map(|(end, other)| {
        let c = (0..8).filter_map(|d| jump(end, d, w, h)).find(|&c| !b.holds(c, w) && link[c][0] != NONE)?;
        Some((end, other, c))
    })?;
    let c2 = link[c][rng.below(2)];
    relink(link, end, NONE, c as u32);
    relink(link, c, c2, end as u32);
    relink(link, c2 as usize, c as u32, NONE);
    Some(if rng.below(2) == 1 { other } else { c2 as usize })
}

/// A tour of a large board made of the tours of its blocks.
fn pieced(w: usize, h: usize, closed: bool, pct: usize, rng: &mut Rng) -> Option<Vec<u32>> {
    let n = w * h;
    let (cols, rows) = (cut(w), cut(h));
    // The two tour neighbours of every square; holes have none.
    let mut link = vec![[NONE; 2]; n];
    // Where the path starts, if an odd block has been hooked on.
    let mut open_start = None;
    let (mut area, mut removed, mut total) = (0, 0, 0);
    let mut y = 0;
    for (by, &bh) in rows.iter().enumerate() {
        let mut x = 0;
        for (bx, &bw) in cols.iter().enumerate() {
            let b = Block { x, y, w: bw, h: bh };
            x += bw;
            let cyclic = (bw * bh).is_multiple_of(2);
            area += bw * bh;
            let mut wanted = (area * pct / 100).saturating_sub(removed).min(bw * bh / 4);
            if cyclic {
                wanted &= !1;
            }
            let mut tries = 0;
            loop {
                // A block that cannot be joined is made again, in the end
                // with fewer holes.
                let count = wanted.saturating_sub(tries / 10 * 2);
                tries += 1;
                if tries > 40 + 10 * wanted {
                    return None;
                }
                let path = holed_tour(bw, bh, cyclic, count, rng)?;
                for k in 0..path.len() {
                    if k == 0 && !cyclic {
                        continue;
                    }
                    let prev = path[(k + path.len() - 1) % path.len()];
                    let (p, q) = (b.at(prev as usize, w), b.at(path[k] as usize, w));
                    relink(&mut link, p, NONE, q as u32);
                    relink(&mut link, q, NONE, p as u32);
                }
                let joined = if cyclic {
                    (bx == 0 && by == 0)
                        || (bx > 0 && splice(&mut link, w, h, Block { x: b.x - 2, w: 2, ..b }, b, rng))
                        || (by > 0 && splice(&mut link, w, h, Block { y: b.y - 2, h: 2, ..b }, b, rng))
                } else {
                    let ends = [path[0], path[path.len() - 1]].map(|s| b.at(s as usize, w));
                    open_start = hook(&mut link, w, h, b, ends, rng);
                    open_start.is_some()
                };
                if joined {
                    removed += bw * bh - path.len();
                    total += path.len();
                    break;
                }
                for s in 0..bw * bh {
                    link[b.at(s, w)] = [NONE; 2];
                }
            }
        }
        y += bh;
    }

    let start = match open_start {
        Some(s) => s,
        None => {
            let mut s = rng.below(n);
            while link[s][0] == NONE {
                s = rng.below(n);
            }
            if !closed {
                let t = link[s][rng.below(2)];
                relink(&mut link, s, t, NONE);
                relink(&mut link, t as usize, s as u32, NONE);
            }
            s
        }
    };
    let mut path = Vec::with_capacity(total);
    let (mut prev, mut at) = (NONE, start as u32);
    while path.len() < total && at != NONE {
        path.push(at);
        let [p, q] = link[at as usize];
        let next = if p == NONE || p == prev { q } else { p };
        (prev, at) = (at, next);
    }
    (path.len() == total).then_some(path)
}

/// `w h closed`, the hole bitmap, the start, one jump direction per further
/// move, and the bitmap of numbered squares.
fn describe(w: usize, h: usize, closed: bool, order: &[u32], numbers: bool) -> Vec<u8> {
    let mut holes = vec![0xFFu8; (w * h).div_ceil(8)];
    let mut ways = vec![0u8; (w * h).div_ceil(8)];
    for (k, &s) in order.iter().enumerate() {
        let s = s as usize;
        holes[s / 8] &= !(1 << (s % 8));
        if numbers && (k + 1) % WAY_STEP == 0 {
            ways[s / 8] |= 1 << (s % 8);
        }
    }
    // Bits past the last square are not squares.
    if !(w * h).is_multiple_of(8) {
        *holes.last_mut().expect("not empty") &= (1 << (w * h % 8)) - 1;
    }
    let mut out = Writer::new();
    out.var(w as u64);
    out.var(h as u64);
    out.u8(closed as u8);
    out.bytes(&holes);
    out.var(order[0] as u64);
    for pair in order.windows(2) {
        let d = (0..8).find(|&d| jump(pair[0] as usize, d, w, h) == Some(pair[1] as usize));
        out.u8(d.expect("a tour moves like a knight") as u8);
    }
    out.bytes(&ways);
    out.0
}

fn parse(desc: &[u8]) -> Result<KnightGame, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(MIN_SIDE, MAX_SIDE)?;
    let h = r.range(MIN_SIDE, MAX_SIDE)?;
    let closed = match r.u8()? {
        0 => false,
        1 => true,
        _ => return Err(corrupt()),
    };
    let n = w * h;
    let bits = r.take(n.div_ceil(8))?;
    let hole: Vec<bool> = (0..n).map(|i| bits[i / 8] >> (i % 8) & 1 == 1).collect();
    let total = hole.iter().filter(|&&x| !x).count();
    if total < 2 {
        return Err(corrupt());
    }
    let start = r.range(0, n - 1)?;
    if hole[start] {
        return Err(corrupt());
    }
    let mut sol = Vec::with_capacity(total);
    let mut seen = hole.clone();
    seen[start] = true;
    sol.push(start as u32);
    let mut at = start;
    for &d in r.take(total - 1)? {
        at = (d < 8).then(|| jump(at, d as usize, w, h)).flatten().filter(|&s| !seen[s]).ok_or_else(corrupt)?;
        seen[at] = true;
        sol.push(at as u32);
    }
    if closed && !knight(at, start, w) {
        return Err(corrupt());
    }
    let bits = r.take(n.div_ceil(8))?;
    let mut given = vec![false; n];
    let mut way_at = vec![NONE; total];
    for (k, &s) in sol.iter().enumerate() {
        let s = s as usize;
        if k == 0 || bits[s / 8] >> (s % 8) & 1 == 1 {
            given[s] = true;
            way_at[k] = s as u32;
        }
    }
    // The number a given square must be entered at.
    let mut way = vec![0u32; n];
    for (k, &s) in way_at.iter().enumerate() {
        if s != NONE {
            way[s as usize] = k as u32 + 1;
        }
    }
    debug_assert!(given.iter().zip(&way).all(|(&g, &k)| g == (k != 0)));
    let mut num = vec![0u32; n];
    num[start] = 1;
    Ok(KnightGame { w, h, closed, hole, way, way_at, num, path: vec![start as u32], sol, hop: None })
}

enum Move {
    Advance(u32),
    Retract,
    /// Replace the whole path.
    All(Vec<u32>),
}

struct KnightGame {
    w: usize,
    h: usize,
    closed: bool,
    hole: Vec<bool>,
    /// Per square: the move number it must be visited at, or 0.
    way: Vec<u32>,
    /// Per move (from 0): the square that must be visited then, or `NONE`.
    way_at: Vec<u32>,
    /// Per square: the move number it was visited at, or 0.
    num: Vec<u32>,
    path: Vec<u32>,
    sol: Vec<u32>,
    /// The squares the knight left and reached in the last move.
    hop: Option<(u32, u32)>,
}

impl KnightGame {
    fn current(&self) -> usize {
        self.path[self.path.len() - 1] as usize
    }

    /// May the knight go to `s` now?
    fn legal(&self, s: usize) -> bool {
        let k = self.path.len();
        k < self.way_at.len()
            && !self.hole[s]
            && self.num[s] == 0
            && knight(self.current(), s, self.w)
            && (self.way_at[k] == NONE || self.way_at[k] as usize == s)
            && (self.way[s] == 0 || self.way[s] as usize == k + 1)
    }

    fn full(&self) -> bool {
        self.path.len() == self.way_at.len()
    }

    fn stuck(&self) -> bool {
        !self.solved() && !(0..8).filter_map(|d| jump(self.current(), d, self.w, self.h)).any(|s| self.legal(s))
    }

    fn draw_far(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (x0, y0, x1, y1, s) = v.cells(self.w, self.h);
        let colour = |i: usize| {
            if self.hole[i] {
                t.grid
            } else if self.num[i] != 0 {
                t.accent
            } else {
                t.cell
            }
        };
        for y in (y0..y1).step_by(s) {
            let mut x = x0;
            while x < x1 {
                let col = colour(y * self.w + x);
                let mut end = x + s;
                while end < x1 && colour(y * self.w + end) == col {
                    end += s;
                }
                let height = s.min(self.h - y) as f32;
                c.rect(x as f32, y as f32, (end.min(self.w) - x) as f32, height, col);
                x = end;
            }
        }
        let now = self.current();
        let r = 4.0 / v.scale.max(1e-6);
        c.disc((now % self.w) as f32 + 0.5, (now / self.w) as f32 + 0.5, r, t.ink);
        c.frame(t, self.w, self.h);
    }
}

/// A text size for a number of this many digits that fits a disc in a cell.
fn number_size(n: u32) -> f32 {
    let digits = n.checked_ilog10().unwrap_or(0) + 1;
    (1.0 / digits as f32).clamp(0.16, 0.38)
}

impl Rules for KnightGame {
    type Move = Move;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn label(&self, mv: &Move) -> Option<String> {
        match *mv {
            Move::Advance(s) => Some(format!("knight to r{}c{}", s as usize / self.w + 1, s as usize % self.w + 1)),
            Move::Retract => Some("step back".into()),
            Move::All(_) => None,
        }
    }

    fn input(&mut self, input: &Input) -> Act<Move> {
        let back = || if self.path.len() > 1 { Act::Move(Move::Retract) } else { Act::None };
        match *input {
            Input::Down { x, y, button } => match (button, cell_at(x, y, self.w, self.h)) {
                (Button::Right, Some(_)) => back(),
                (Button::Left, Some(s)) if s == self.current() => back(),
                (Button::Left, Some(s)) if self.legal(s) => Act::Move(Move::Advance(s as u32)),
                _ => Act::None,
            },
            Input::Key(key::BACKSPACE) => back(),
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: Move) -> Move {
        match mv {
            Move::Advance(s) => {
                self.hop = Some((self.current() as u32, s));
                self.path.push(s);
                self.num[s as usize] = self.path.len() as u32;
                Move::Retract
            }
            Move::Retract => {
                let s = self.path.pop().expect("the start is never retracted");
                self.num[s as usize] = 0;
                self.hop = Some((s, self.current() as u32));
                Move::Advance(s)
            }
            Move::All(path) => {
                self.hop = None;
                for &s in &self.path {
                    self.num[s as usize] = 0;
                }
                for (k, &s) in path.iter().enumerate() {
                    self.num[s as usize] = k as u32 + 1;
                }
                Move::All(std::mem::replace(&mut self.path, path))
            }
        }
    }

    fn solved(&self) -> bool {
        self.full() && (!self.closed || knight(self.current(), self.path[0] as usize, self.w))
    }

    fn solve_move(&self) -> Move {
        Move::All(self.sol.clone())
    }

    /// Back to where the path leaves the known tour, and on along that.
    fn solve_steps(&self) -> Option<Vec<Move>> {
        let same = self.path.iter().zip(&self.sol).take_while(|(a, b)| a == b).count();
        let back = (same..self.path.len()).map(|_| Move::Retract);
        Some(back.chain(self.sol[same..].iter().map(|&s| Move::Advance(s))).collect())
    }

    fn status(&self) -> String {
        let count = format!("{} of {} squares", self.path.len(), self.way_at.len());
        if self.solved() {
            count
        } else if self.full() {
            format!("{count}; the end is not a knight's move from the start: step back")
        } else if self.stuck() {
            format!("{count}; stuck: step back")
        } else {
            count
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 1.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.hop.is_some() { HOP_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, t);
    }
}

impl KnightGame {
    fn knight_at(&self, v: &View, t: &Theme, c: &mut Canvas, x: f32, y: f32) {
        let ring = if self.full() && !self.solved() { t.err } else { t.accent };
        c.disc(x, y, 0.38, t.cell);
        c.ring(x, y, 0.38, 0.09, ring);
        if v.scale >= 9.0 {
            c.text(x, y, 0.48, t.ink, "N");
        }
    }

    /// The board with the last move `done` of the way (1: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        let (x0, y0, x1, y1, s) = v.cells(self.w, self.h);
        if s > 1 {
            self.draw_far(v, t, c);
            return;
        }
        let w = self.w;
        let mid = |i: usize| ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let col = if self.hole[i] {
                    t.bg
                } else if self.num[i] != 0 {
                    t.accent_bg
                } else if (x + y) % 2 == 1 {
                    t.given
                } else {
                    t.cell
                };
                c.rect(x as f32, y as f32, 1.0, 1.0, col);
                if self.hole[i] {
                    let (cx, cy) = mid(i);
                    c.line(cx - 0.2, cy - 0.2, cx + 0.2, cy + 0.2, 0.06, t.ink_soft);
                    c.line(cx - 0.2, cy + 0.2, cx + 0.2, cy - 0.2, 0.06, t.ink_soft);
                }
            }
        }
        c.grid(v, t, w, self.h, 0, 0);
        // The knight on its way: the squares it left and goes to, where it is
        // now, and whether it steps forward (the square left stays visited).
        let moving = self.hop.filter(|_| done < 1.0).map(|(from, to)| {
            let (from, to) = (from as usize, to as usize);
            let ((ax, ay), (bx, by)) = (mid(from), mid(to));
            (from, to, (ax + (bx - ax) * done, ay + (by - ay) * done), self.num[from] != 0)
        });
        // Path lines, including those that start or end just out of view.
        for y in y0.saturating_sub(2)..(y1 + 2).min(self.h) {
            for x in x0.saturating_sub(2)..(x1 + 2).min(w) {
                let k = self.num[y * w + x] as usize;
                if k > 1 {
                    let (ax, ay) = mid(self.path[k - 2] as usize);
                    let (bx, by) = match moving {
                        // The new line grows behind the knight.
                        Some((_, to, at, true)) if to == y * w + x => at,
                        _ => mid(y * w + x),
                    };
                    c.line(ax, ay, bx, by, 0.04, t.accent);
                }
            }
        }
        // The line taken back is drawn in as the knight returns along it.
        if let Some((_, to, (kx, ky), false)) = moving {
            let (bx, by) = mid(to);
            c.line(bx, by, kx, ky, 0.04, t.accent);
        }
        let now = self.current();
        let text = v.scale >= 14.0;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = mid(i);
                if i == now && moving.is_none() {
                    self.knight_at(v, t, c, cx, cy);
                    continue;
                }
                let way = self.way[i];
                // A square the knight has yet to reach has no number of its own.
                let coming = matches!(moving, Some((_, to, _, true)) if to == i);
                let shown = if way != 0 || coming { way } else { self.num[i] };
                if shown != 0 && text {
                    let under = if self.num[i] != 0 { t.accent_bg } else { t.cell };
                    c.disc(cx, cy, 0.3, under);
                    c.num(cx, cy, number_size(shown), t.ink, shown as u64);
                }
                if way != 0 {
                    c.ring(cx, cy, 0.34, 0.06, t.ink);
                }
            }
        }
        for s in (0..8).filter_map(|d| jump(now, d, w, self.h)).filter(|&s| self.legal(s)) {
            let (cx, cy) = mid(s);
            if self.way[s] != 0 {
                c.ring(cx, cy, 0.42, 0.06, t.accent);
                continue;
            }
            c.disc(cx, cy, 0.12, t.accent);
            if v.scale >= 36.0 {
                let onward =
                    (0..8).filter_map(|d| jump(s, d, w, self.h)).filter(|&j| !self.hole[j] && self.num[j] == 0).count();
                c.num(cx + 0.28, cy + 0.28, 0.24, t.ink_soft, onward as u64);
            }
        }
        if let Some((_, _, (x, y), _)) = moving {
            self.knight_at(v, t, c, x, y);
        }
        c.frame(t, w, self.h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "knightstour",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=6,h=6", 0x99c9d22a7d13471b), ("w=6,h=6,closed=on", 0x9540cf9e323b2901)],
            // A text over the cap and what is shown for it.
            &[("w=5,h=5,closed=on", "w=5,h=6,closed=on"), ("w=4,h=4", "w=4,h=5")],
        );
    }

    /// Check a generated description by the rules, independently of the
    /// generator, and return the game.
    fn check(params: &str, seed: &str) -> KnightGame {
        let desc = generate("knightstour", params, seed).unwrap_or_else(|e| panic!("{params} {seed}: {e}"));
        let g = parse(&desc).unwrap();
        let mut seen = vec![false; g.w * g.h];
        for pair in g.sol.windows(2) {
            assert!(knight(pair[0] as usize, pair[1] as usize, g.w), "{params}");
        }
        for &s in &g.sol {
            assert!(!seen[s as usize] && !g.hole[s as usize], "{params}");
            seen[s as usize] = true;
        }
        assert!((0..g.w * g.h).all(|i| seen[i] != g.hole[i]), "{params}: squares missed");
        if g.closed {
            assert!(knight(g.sol[0] as usize, g.sol[g.sol.len() - 1] as usize, g.w), "{params}");
        }
        g
    }

    #[test]
    fn tours_are_valid() {
        for params in [
            "w=5,h=5",
            "w=8,h=8,closed=on",
            "w=10,h=10,holes=10",
            "w=12,h=12,closed=on,holes=20",
            "w=7,h=9,holes=20,given=numbers",
            "w=41,h=41,closed=off",
            "w=45,h=47,holes=10",
            "w=60,h=50,closed=on,holes=5",
            "w=5,h=401",
            "w=333,h=6,closed=on,holes=20",
            "w=101,h=99,holes=20",
        ] {
            for seed in ["a", "b", "c"] {
                check(params, seed);
            }
        }
    }

    #[test]
    fn every_small_and_narrow_size_has_a_tour() {
        for m in 3..=9 {
            for n in m..=12 {
                for closed in ["off", "on"] {
                    check(&format!("w={m},h={n},closed={closed}"), "s");
                }
            }
        }
        for m in [3, 4] {
            for n in (13..=NARROW_LIMIT).step_by(1) {
                check(&format!("w={n},h={m}"), "n");
                check(&format!("w={m},h={n},closed=on"), "n");
            }
        }
    }

    #[test]
    fn sizes_without_a_tour_are_enlarged() {
        assert_eq!(fit(3, 3, false), (3, 4));
        assert_eq!(fit(5, 3, false), (7, 3));
        assert_eq!(fit(3, 6, false), (3, 7));
        assert_eq!(fit(4, 4, false), (4, 5));
        assert_eq!(fit(5, 5, true), (5, 6));
        assert_eq!(fit(3, 8, true), (3, 10));
        assert_eq!(fit(4, 9, true), (5, 10));
        assert_eq!(fit(1000, 3, false), (50, 3));
    }

    fn click(game: &mut dyn Game, w: usize, s: u32, button: Button) -> bool {
        let (x, y) = ((s as usize % w) as f32 + 0.5, (s as usize / w) as f32 + 0.5);
        let changed = game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
        changed
    }

    #[test]
    fn playing_the_tour_wins() {
        for params in ["w=6,h=6", "w=8,h=8,closed=on,given=numbers", "w=10,h=10,holes=10"] {
            let g = check(params, "play");
            let desc = generate("knightstour", params, "play").unwrap();
            let mut game = load("knightstour", &desc).unwrap();
            let status = game.status();
            // Not a knight's move: the neighbouring square.
            let next = g.sol[0] as usize;
            let beside = if next.is_multiple_of(g.w) { next + 1 } else { next - 1 };
            assert!(!click(&mut *game, g.w, beside as u32, Button::Left));
            // There and back, by clicking the knight and by right click.
            for button in [Button::Left, Button::Right] {
                assert!(click(&mut *game, g.w, g.sol[1], Button::Left));
                assert!(click(&mut *game, g.w, g.sol[1], button));
                assert_eq!(game.status(), status);
            }
            for &s in &g.sol[1..] {
                assert!(!game.solved());
                assert!(click(&mut *game, g.w, s, Button::Left), "{params}");
            }
            assert!(game.solved(), "{params}");
        }
    }

    #[test]
    fn numbered_squares_fix_their_move() {
        let mut g = check("w=8,h=8,given=numbers", "w");
        for k in 1..WAY_STEP - 1 {
            let s = g.sol[k];
            assert!(g.legal(s as usize));
            g.apply(Move::Advance(s));
        }
        let due = g.sol[WAY_STEP - 1] as usize;
        assert_eq!(g.way[due] as usize, WAY_STEP);
        assert!((0..64).all(|s| g.legal(s) == (s == due)));
    }

    #[test]
    fn a_move_and_its_undo_are_animated() {
        let mut g = check("w=6,h=6", "anim");
        let view = View { x0: 0.0, y0: 0.0, x1: 6.0, y1: 6.0, scale: 48.0 };
        let shots = |g: &KnightGame| {
            let [mut rest, mut half, mut end] = [(); 3].map(|_| Canvas::default());
            g.draw(&view, &Theme::LIGHT, &mut rest);
            g.draw_anim(&view, &Theme::LIGHT, &mut half, 0.5);
            g.draw_anim(&view, &Theme::LIGHT, &mut end, 1.0);
            (rest.cmds, half.cmds, end.cmds)
        };
        assert_eq!(g.anim_ms(), 0);
        let next = g.sol[1];
        let undo = g.apply(Move::Advance(next));
        for back in [None, Some(undo)] {
            if let Some(mv) = back {
                g.apply(mv);
            }
            assert_eq!(g.anim_ms(), HOP_MS);
            let (rest, half, end) = shots(&g);
            assert!(rest != half);
            assert!(rest == end);
        }
        g.apply(g.solve_move());
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn far_view_is_bounded() {
        let desc = generate("knightstour", "w=200,h=150", "far").unwrap();
        let mut game = load("knightstour", &desc).unwrap();
        game.solve();
        let mut c = Canvas::default();
        game.draw(&View { x0: 0.0, y0: 0.0, x1: 200.0, y1: 150.0, scale: 0.5 }, &Theme::LIGHT, &mut c);
        assert!(c.cmds.len() < 6 * 200);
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
    fn solving_steps_back_to_the_known_tour() {
        let desc = crate::generate("knightstour", "w=8,h=8", "steps").unwrap();
        let mut play = crate::Play::new("knightstour", "w=8,h=8", "steps", &desc).unwrap();
        let mut g = parse(&desc).unwrap();
        let go = |play: &mut crate::Play, g: &mut KnightGame, s: usize| {
            let (x, y) = ((s % 8) as f32 + 0.5, (s / 8) as f32 + 0.5);
            assert!(play.input(&Input::Down { x, y, button: Button::Left }));
            play.input(&Input::Up { x, y, button: Button::Left });
            g.apply(Move::Advance(s as u32));
        };
        let mut same = 1;
        let mut wrong = 0;
        while wrong < 3 {
            let next = (0..8).filter_map(|d| jump(g.current(), d, 8, 8)).filter(|&s| g.legal(s));
            let off = next.into_iter().find(|&s| s != g.sol[g.path.len()] as usize);
            match off {
                Some(s) if same >= 20 => {
                    go(&mut play, &mut g, s);
                    wrong += 1;
                }
                _ => {
                    assert!(wrong == 0, "a dead end");
                    let s = g.sol[same] as usize;
                    go(&mut play, &mut g, s);
                    same += 1;
                }
            }
        }
        solve_takes(&mut play, &desc, wrong + 64 - same);
    }
}
