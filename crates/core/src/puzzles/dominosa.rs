//! Dominosa: a full set of dominoes with numbers 0 to n has been laid in an
//! (n+2)×(n+1) rectangle and the outlines removed; find where each one lies.
//!
//! Generation: a random domino tiling (a regular one shuffled by turning
//! 2×2 blocks of parallel dominoes), then a random deal of the set onto it.
//! Up to [`EASY_LIMIT`] (easy) or [`HARD_LIMIT`] (hard) a solver proves the
//! deal has one solution; if it does not, two dominoes that the solver could
//! not place get their numbers swapped, and so on, a bounded number of times.
//! The easy solver only uses deductions: a pair of numbers that fits in one
//! place only is placed; a place whose pair is already placed elsewhere is
//! ruled out; a cell with one possible partner is paired. The hard one adds a
//! bounded search. Above the limits any valid pairing wins.
//!
//! With `unique` on, [`make_unique`] proves every size: the same tiling and
//! deal, and where the solver is stuck, numbers exchanged between dominoes it
//! has not placed until it can go on. Hard adds ruling out a place that leads
//! to a contradiction within a few dominoes.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer, key,
};

pub struct Dominosa;

const MAX_N: usize = 200;
/// Largest n whose deals are proven unique by deduction alone (easy).
const EASY_LIMIT: usize = 80;
/// Largest n whose deals are proven unique with a bounded search (hard).
const HARD_LIMIT: usize = 30;
/// Nodes the search of the hard solver may visit.
const SEARCH_BUDGET: usize = 4000;
/// Fresh tilings tried, and swap steps per tiling, before giving up on uniqueness.
const ATTEMPTS: usize = 20;
const TRIALS: usize = 600;
const NONE: u32 = u32::MAX;

static DIFF: [&str; 2] = ["easy", "hard"];
static UNIQUE: [&str; 2] = ["off", "on"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("n", "Largest number", 1, MAX_N as i64, 6),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
    ParamSpec::choice("unique", "Unique solution", &UNIQUE, 0).added(),
];

impl Puzzle for Dominosa {
    fn id(&self) -> &'static str {
        "dominosa"
    }
    fn name(&self) -> &'static str {
        "Dominosa"
    }
    fn blurb(&self) -> &'static str {
        "Find where each domino of a full set lies: pair up neighbouring cells so every pair of numbers is used once."
    }
    fn help(&self) -> &'static str {
        "Click near the border between two cells to place a domino there (or to remove it); it replaces any domino \
         it overlaps. Right-click a border to mark it as \"not a domino\". A domino shows red when its pair of \
         numbers is placed twice. Any pairing that uses every pair once wins. With unique solution on there is exactly \
         one, at any size: on easy it follows from pairs with one place left and cells with one partner left, and \
         hard may also need places ruled out by trying them. With it off, there is usually only one up to 80 (easy) or \
         30 (hard), and often many above that. Keys: the arrows move a frame; W, A, S and D place or remove the \
         domino joining its cell to the one above, left, below or right; Enter does as D and X as S."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Tiny, 0-3", "n=3,diff=easy,unique=on"),
            ("Small, 0-4", "n=4,diff=easy,unique=on"),
            ("Standard, 0-6", "n=6,diff=easy,unique=on"),
            ("Standard hard, 0-6", "n=6,diff=hard,unique=on"),
            ("Medium, 0-9", "n=9,diff=easy,unique=on"),
            ("Medium hard, 0-9", "n=9,diff=hard,unique=on"),
            ("Large, 0-12", "n=12,diff=easy,unique=on"),
            ("Big, 0-20", "n=20,diff=easy,unique=on"),
            ("Huge, 0-50", "n=50,diff=easy,unique=on"),
            ("Giant, 0-200", "n=200,diff=easy,unique=on"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let n = p.usize("n");
        let hard = p.get("diff") == 1;
        let (num, mate) = if p.get("unique") == 1 {
            make_unique(n, hard, rng)?
        } else {
            let (num, mate, _) = make(n, hard, rng);
            (num, mate)
        };
        Ok(describe(n, &num, &mate))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let l = parse(desc)?;
        let nn = l.num.len();
        let np = (l.n + 1) * (l.n + 1);
        let mut g = DomGame {
            n: l.n,
            w: l.w,
            h: l.h,
            num: l.num,
            sol: l.mate,
            mate: vec![NONE; nn],
            mark: vec![false; 2 * nn],
            used: vec![0; np],
            dup: 0,
            uncovered: nn,
            placed: 0,
            cursor: Cursor::new(l.w, l.h),
        };
        g.recount();
        Ok(Session::boxed(g))
    }
}

// ---------------------------------------------------------------- layout

struct Layout {
    n: usize,
    w: usize,
    h: usize,
    num: Vec<u16>,
    /// The partner of each cell in the solution.
    mate: Vec<u32>,
}

/// The description: n, a byte per cell (its number), then two bits per cell
/// (direction of its partner: right, left, down, up).
fn describe(n: usize, num: &[u16], mate: &[u32]) -> Vec<u8> {
    let w = n + 2;
    let mut out = Writer::new();
    out.var(n as u64);
    for &v in num {
        out.u8(v as u8);
    }
    let mut packed = vec![0u8; num.len().div_ceil(4)];
    for (i, &m) in mate.iter().enumerate() {
        let m = m as usize;
        let d = if m == i + 1 {
            0
        } else if m + 1 == i {
            1
        } else if m == i + w {
            2
        } else {
            3
        };
        packed[i / 4] |= d << (2 * (i % 4));
    }
    out.bytes(&packed);
    out.0
}

fn parse(desc: &[u8]) -> Result<Layout, String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let n = r.range(1, MAX_N)?;
    let (w, h) = (n + 2, n + 1);
    let nn = w * h;
    let num: Vec<u16> = r.take(nn)?.iter().map(|&b| b as u16).collect();
    if num.iter().any(|&v| v as usize > n) {
        return Err(bad());
    }
    let dirs = r.take(nn.div_ceil(4))?;
    let mut mate = vec![0u32; nn];
    for i in 0..nn {
        let (x, y) = (i % w, i / w);
        let m = match (dirs[i / 4] >> (2 * (i % 4))) & 3 {
            0 if x + 1 < w => i + 1,
            1 if x > 0 => i - 1,
            2 if y + 1 < h => i + w,
            3 if y > 0 => i - w,
            _ => return Err(bad()),
        };
        mate[i] = m as u32;
    }
    let mut seen = vec![false; (n + 1) * (n + 1)];
    for i in 0..nn {
        let m = mate[i] as usize;
        if mate[m] as usize != i {
            return Err(bad());
        }
        if m > i {
            let p = pair_id(n, num[i], num[m]);
            if std::mem::replace(&mut seen[p], true) {
                return Err(bad());
            }
        }
    }
    Ok(Layout { n, w, h, num, mate })
}

fn pair_id(n: usize, a: u16, b: u16) -> usize {
    let (lo, hi) = (a.min(b) as usize, a.max(b) as usize);
    lo * (n + 1) + hi
}

// ---------------------------------------------------------------- generation

/// A random domino tiling of a `w`×`h` grid (one side even), as partners.
fn tiling(w: usize, h: usize, rng: &mut Rng) -> Vec<u32> {
    let nn = w * h;
    let mut mate = vec![0u32; nn];
    if w.is_multiple_of(2) {
        for i in (0..nn).step_by(2) {
            mate[i] = i as u32 + 1;
            mate[i + 1] = i as u32;
        }
    } else {
        for y in (0..h).step_by(2) {
            for x in 0..w {
                let i = y * w + x;
                mate[i] = (i + w) as u32;
                mate[i + w] = i as u32;
            }
        }
    }
    for _ in 0..(nn * 30).max(3000) {
        crate::work::tick(1);
        let (x, y) = (rng.below(w - 1), rng.below(h - 1));
        let (a, b, c, d) = (y * w + x, y * w + x + 1, (y + 1) * w + x, (y + 1) * w + x + 1);
        if mate[a] as usize == b && mate[c] as usize == d {
            (mate[a], mate[c], mate[b], mate[d]) = (c as u32, a as u32, d as u32, b as u32);
        } else if mate[a] as usize == c && mate[b] as usize == d {
            (mate[a], mate[b], mate[c], mate[d]) = (b as u32, a as u32, d as u32, c as u32);
        }
    }
    mate
}

/// Deal the shuffled set onto the dominoes of `mate`; returns the numbers.
fn deal(n: usize, mate: &[u32], rng: &mut Rng) -> Vec<u16> {
    let mut pairs: Vec<(u16, u16)> = Vec::new();
    for a in 0..=n as u16 {
        for b in a..=n as u16 {
            pairs.push((a, b));
        }
    }
    rng.shuffle(&mut pairs);
    let mut num = vec![0u16; mate.len()];
    let mut k = 0;
    for i in 0..mate.len() {
        crate::work::tick(1);
        let m = mate[i] as usize;
        if m > i {
            let (a, b) = pairs[k];
            k += 1;
            if rng.below(2) == 0 {
                (num[i], num[m]) = (a, b);
            } else {
                (num[i], num[m]) = (b, a);
            }
        }
    }
    num
}

/// Numbers and solution for size `n`; the flag tells whether uniqueness was proven.
fn make(n: usize, hard: bool, rng: &mut Rng) -> (Vec<u16>, Vec<u32>, bool) {
    let (w, h) = (n + 2, n + 1);
    let limit = if hard { HARD_LIMIT } else { EASY_LIMIT };
    let mut mate = tiling(w, h, rng);
    let mut num = deal(n, &mate, rng);
    if n > limit {
        return (num, mate, false);
    }
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            mate = tiling(w, h, rng);
            num = deal(n, &mate, rng);
        }
        let doms: Vec<(usize, usize)> =
            (0..mate.len()).filter(|&i| mate[i] as usize > i).map(|i| (i, mate[i] as usize)).collect();
        let mut best = judge(&Board::new(n, &num), hard);
        for _ in 0..TRIALS {
            if best.verdict == Verdict::Unique {
                return (num, mate, true);
            }
            let open: Vec<usize> = (0..doms.len()).filter(|&k| best.mate[doms[k].0] == NONE).collect();
            if open.len() < 2 {
                break;
            }
            let i = open[rng.below(open.len())];
            let j = open[rng.below(open.len())];
            if i == j {
                continue;
            }
            let ((a1, b1), (a2, b2)) = (doms[i], doms[j]);
            let saved = (num[a1], num[b1], num[a2], num[b2]);
            let flip = rng.below(2) == 0;
            (num[a1], num[b1]) = if flip { (saved.3, saved.2) } else { (saved.2, saved.3) };
            (num[a2], num[b2]) = if rng.below(2) == 0 { (saved.0, saved.1) } else { (saved.1, saved.0) };
            let next = judge(&Board::new(n, &num), hard);
            if next.verdict == Verdict::Unique || next.placed >= best.placed {
                best = next;
            } else {
                (num[a1], num[b1], num[a2], num[b2]) = saved;
            }
        }
        if best.verdict == Verdict::Unique {
            return (num, mate, true);
        }
    }
    (num, mate, false)
}

// ---------------------------------------------------------------- solver

/// The places a domino may lie, with the pair of numbers each would show.
/// Edge `e < nn` joins cell `e` and `e + 1`; edge `nn + c` joins `c` and `c + w`.
struct Board {
    w: usize,
    nn: usize,
    epair: Vec<u32>,
    pstart: Vec<u32>,
    plist: Vec<u32>,
    cedges: Vec<[u32; 4]>,
}

impl Board {
    #[allow(clippy::needless_range_loop)]
    fn new(n: usize, num: &[u16]) -> Board {
        let (w, h) = (n + 2, n + 1);
        let nn = w * h;
        let np = (n + 1) * (n + 1);
        let mut epair = vec![NONE; 2 * nn];
        let mut cedges = vec![[NONE; 4]; nn];
        let mut pstart = vec![0u32; np + 1];
        for c in 0..nn {
            let (x, y) = (c % w, c / w);
            if x + 1 < w {
                epair[c] = pair_id(n, num[c], num[c + 1]) as u32;
            }
            if y + 1 < h {
                epair[nn + c] = pair_id(n, num[c], num[c + w]) as u32;
            }
        }
        for e in 0..2 * nn {
            if epair[e] != NONE {
                pstart[epair[e] as usize + 1] += 1;
                let (a, b) = ends(w, nn, e);
                for c in [a, b] {
                    let slot = cedges[c].iter().position(|&f| f == NONE).unwrap();
                    cedges[c][slot] = e as u32;
                }
            }
        }
        for p in 0..np {
            pstart[p + 1] += pstart[p];
        }
        let mut next = pstart.clone();
        let mut plist = vec![0u32; pstart[np] as usize];
        for e in 0..2 * nn {
            if epair[e] != NONE {
                let p = epair[e] as usize;
                plist[next[p] as usize] = e as u32;
                next[p] += 1;
            }
        }
        Board { w, nn, epair, pstart, plist, cedges }
    }

    fn ends(&self, e: usize) -> (usize, usize) {
        ends(self.w, self.nn, e)
    }
}

fn ends(w: usize, nn: usize, e: usize) -> (usize, usize) {
    if e < nn { (e, e + 1) } else { (e - nn, e - nn + w) }
}

#[derive(Clone)]
struct St {
    alive: Vec<bool>,
    pa: Vec<u16>,
    pdone: Vec<bool>,
    ca: Vec<u8>,
    mate: Vec<u32>,
    placed: usize,
    /// Work to do: `cell << 1` (one partner left?) or `pair << 1 | 1` (one place left?).
    queue: Vec<u32>,
    bad: bool,
}

impl St {
    fn new(b: &Board) -> St {
        let np = b.pstart.len() - 1;
        let mut s = St {
            alive: b.epair.iter().map(|&p| p != NONE).collect(),
            pa: (0..np).map(|p| (b.pstart[p + 1] - b.pstart[p]) as u16).collect(),
            pdone: vec![false; np],
            ca: b.cedges.iter().map(|es| es.iter().filter(|&&e| e != NONE).count() as u8).collect(),
            mate: vec![NONE; b.nn],
            placed: 0,
            queue: Vec::new(),
            bad: false,
        };
        for p in 0..np {
            if s.pa[p] == 1 {
                s.queue.push((p as u32) << 1 | 1);
            }
        }
        for c in 0..b.nn {
            if s.ca[c] == 1 {
                s.queue.push((c as u32) << 1);
            }
        }
        s
    }

    fn exclude(&mut self, b: &Board, f: usize) {
        if !self.alive[f] {
            return;
        }
        self.alive[f] = false;
        let p = b.epair[f] as usize;
        self.pa[p] -= 1;
        if !self.pdone[p] {
            match self.pa[p] {
                0 => self.bad = true,
                1 => self.queue.push((p as u32) << 1 | 1),
                _ => {}
            }
        }
        let (x, y) = b.ends(f);
        for c in [x, y] {
            self.ca[c] -= 1;
            if self.mate[c] == NONE {
                match self.ca[c] {
                    0 => self.bad = true,
                    1 => self.queue.push((c as u32) << 1),
                    _ => {}
                }
            }
        }
    }

    fn place(&mut self, b: &Board, e: usize) {
        let (x, y) = b.ends(e);
        let p = b.epair[e] as usize;
        self.mate[x] = y as u32;
        self.mate[y] = x as u32;
        self.pdone[p] = true;
        self.placed += 1;
        for c in [x, y] {
            for k in 0..4 {
                let f = b.cedges[c][k];
                if f != NONE && f as usize != e {
                    self.exclude(b, f as usize);
                }
            }
        }
        for k in b.pstart[p]..b.pstart[p + 1] {
            let f = b.plist[k as usize] as usize;
            if f != e {
                self.exclude(b, f);
            }
        }
    }

    fn propagate(&mut self, b: &Board) {
        while let Some(item) = self.queue.pop() {
            crate::work::tick(1);
            if self.bad {
                break;
            }
            let idx = (item >> 1) as usize;
            let (mut count, mut only) = (0, 0);
            if item & 1 == 1 {
                if self.pdone[idx] {
                    continue;
                }
                for k in b.pstart[idx]..b.pstart[idx + 1] {
                    let f = b.plist[k as usize] as usize;
                    if self.alive[f] {
                        count += 1;
                        only = f;
                    }
                }
            } else {
                if self.mate[idx] != NONE {
                    continue;
                }
                for &f in &b.cedges[idx] {
                    if f != NONE && self.alive[f as usize] {
                        count += 1;
                        only = f as usize;
                    }
                }
            }
            match count {
                0 => self.bad = true,
                1 => self.place(b, only),
                _ => {}
            }
        }
        if self.bad {
            self.queue.clear();
        }
    }

    /// The alive places around the most constrained open cell.
    fn branches(&self, b: &Board) -> Vec<u32> {
        let c = (0..b.nn).filter(|&c| self.mate[c] == NONE).min_by_key(|&c| self.ca[c]).unwrap();
        b.cedges[c].iter().copied().filter(|&f| f != NONE && self.alive[f as usize]).collect()
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Verdict {
    Unique,
    Multiple,
    /// The search budget ran out.
    Unknown,
}

struct Judged {
    verdict: Verdict,
    /// Dominoes placed by deduction alone.
    placed: usize,
    /// Partners found by deduction alone.
    mate: Vec<u32>,
}

/// Solve by deduction, and in `hard` mode by a bounded search after that.
fn judge(b: &Board, hard: bool) -> Judged {
    let total = b.nn / 2;
    let mut st = St::new(b);
    st.propagate(b);
    let done = |verdict| Judged { verdict, placed: st.placed, mate: st.mate.clone() };
    if st.bad {
        return done(Verdict::Multiple);
    }
    if st.placed == total {
        return done(Verdict::Unique);
    }
    if !hard {
        return done(Verdict::Multiple);
    }
    let (mut found, mut nodes) = (0, 0);
    let first = st.branches(b);
    let mut stack = vec![(st.clone(), first)];
    while let Some(top) = stack.last_mut() {
        let Some(e) = top.1.pop() else {
            stack.pop();
            continue;
        };
        nodes += 1;
        if nodes > SEARCH_BUDGET {
            return done(Verdict::Unknown);
        }
        let mut s = top.0.clone();
        s.place(b, e as usize);
        s.propagate(b);
        if s.bad {
            continue;
        }
        if s.placed == total {
            found += 1;
            if found > 1 {
                return done(Verdict::Multiple);
            }
            continue;
        }
        let br = s.branches(b);
        stack.push((s, br));
    }
    done(if found == 1 { Verdict::Unique } else { Verdict::Multiple })
}

// ---------------------------------------------------------------- unique boards

/// Fresh tilings tried by [`make_unique`], and runs from nothing per tiling.
const FRESH: usize = 1000;
const ROUNDS: usize = 200;
/// Open dominoes looked at to aim a mend, and swaps looked at for it.
const AIMS: usize = 8;
const CANDIDATES: usize = 24;
/// Dominoes a trial may place before it gives up.
const TRIAL_DEPTH: usize = 80;

/// A deal on a random tiling with exactly one solution: solve it, and where
/// the solver is stuck, exchange the numbers of dominoes it has not placed yet
/// and go on from there. A board is taken only when a run from nothing
/// finishes it without a change, which proves it.
fn make_unique(n: usize, hard: bool, rng: &mut Rng) -> Result<(Vec<u16>, Vec<u32>), String> {
    let (w, h) = (n + 2, n + 1);
    for _ in 0..FRESH {
        let mate = tiling(w, h, rng);
        let num = deal(n, &mate, rng);
        let mut s = Mender::new(n, num, &mate, hard);
        for _ in 0..ROUNDS {
            match s.run(Some(rng)) {
                Some(0) => return Ok((s.num, mate)),
                Some(_) => s.restart(),
                None => break,
            }
        }
    }
    Err("no board with one solution was found; try another seed".to_string())
}

/// New numbers for the cells of two dominoes.
type Change = [(usize, u16); 4];
/// How much a change undoes, the places it leaves the aimed pair, and all places.
type Score = (u32, u32, usize);

/// A solver whose numbers can change under it. An edge is alive while both its
/// cells are open, its pair is not placed and no trial has ruled it out. A pair
/// or a cell with one alive edge gives a domino.
struct Mender<'a> {
    w: usize,
    nn: usize,
    n: usize,
    hard: bool,
    num: Vec<u16>,
    sol: &'a [u32],
    /// The pair each edge shows, and the edges showing each pair.
    epair: Vec<u32>,
    plist: Vec<Vec<u32>>,
    alive: Vec<bool>,
    ruled: Vec<bool>,
    /// Alive edges per pair and per cell; `px` is the xor of a pair's.
    pa: Vec<u32>,
    px: Vec<u32>,
    ca: Vec<u8>,
    /// When each cell and pair was placed, as an index into `trail`.
    at: Vec<u32>,
    pt: Vec<u32>,
    /// Whether a pair was placed for having one place, and whether a cell was
    /// the one that had one partner.
    by_pair: Vec<bool>,
    lone: Vec<bool>,
    trail: Vec<u32>,
    /// Edges ruled out, with the length of `trail` then.
    outs: Vec<(u32, u32)>,
    total_alive: usize,
    /// As in [`St`]: `cell << 1` or `pair << 1 | 1`.
    queue: Vec<u32>,
    /// Cells whose places are worth a trial.
    tries: Vec<u32>,
    listed: Vec<bool>,
    trying: bool,
    bad: bool,
    /// The solution dominoes (by their first cell) not placed, and where each
    /// is in that list.
    open: Vec<u32>,
    slot: Vec<u32>,
}

impl<'a> Mender<'a> {
    fn new(n: usize, num: Vec<u16>, sol: &'a [u32], hard: bool) -> Mender<'a> {
        let (w, nn, np) = (n + 2, sol.len(), (n + 1) * (n + 1));
        let mut s = Mender {
            w,
            nn,
            n,
            hard,
            num,
            sol,
            epair: vec![NONE; 2 * nn],
            plist: vec![Vec::new(); np],
            alive: vec![false; 2 * nn],
            ruled: vec![false; 2 * nn],
            pa: vec![0; np],
            px: vec![0; np],
            ca: vec![0; nn],
            at: vec![NONE; nn],
            pt: vec![NONE; np],
            by_pair: vec![false; np],
            lone: vec![false; nn],
            trail: Vec::new(),
            outs: Vec::new(),
            total_alive: 0,
            queue: Vec::new(),
            tries: Vec::new(),
            listed: vec![false; nn],
            trying: false,
            bad: false,
            open: Vec::new(),
            slot: vec![NONE; nn],
        };
        s.restart();
        s
    }

    /// Forget everything found, keeping the numbers.
    fn restart(&mut self) {
        crate::work::tick(self.nn);
        self.epair.fill(NONE);
        self.plist.iter_mut().for_each(Vec::clear);
        self.alive.fill(false);
        self.ruled.fill(false);
        self.pa.fill(0);
        self.px.fill(0);
        self.ca.fill(0);
        self.at.fill(NONE);
        self.pt.fill(NONE);
        self.trail.clear();
        self.outs.clear();
        self.total_alive = 0;
        self.queue.clear();
        self.tries.clear();
        self.listed.fill(false);
        self.open.clear();
        for c in 0..self.nn {
            if self.sol[c] as usize > c {
                self.slot[c] = self.open.len() as u32;
                self.open.push(c as u32);
            }
        }
        for e in 0..2 * self.nn {
            if self.exists(e) {
                self.enter(e);
            }
        }
        for p in 0..self.pa.len() {
            if self.pa[p] == 1 {
                self.queue.push((p as u32) << 1 | 1);
            }
        }
    }

    fn exists(&self, e: usize) -> bool {
        if e < self.nn { e % self.w + 1 < self.w } else { e < 2 * self.nn - self.w }
    }

    /// The edges around cell `c`; [`NONE`] where the board ends.
    fn around(&self, c: usize) -> [u32; 4] {
        let (w, nn) = (self.w, self.nn);
        [
            if c % w + 1 < w { c as u32 } else { NONE },
            if !c.is_multiple_of(w) { c as u32 - 1 } else { NONE },
            if c + w < nn { (nn + c) as u32 } else { NONE },
            if c >= w { (nn + c - w) as u32 } else { NONE },
        ]
    }

    /// Give an edge the pair its cells show now.
    fn enter(&mut self, e: usize) {
        let (a, b) = ends(self.w, self.nn, e);
        let p = pair_id(self.n, self.num[a], self.num[b]);
        self.epair[e] = p as u32;
        self.plist[p].push(e as u32);
        self.refresh(e);
    }

    fn leave(&mut self, e: usize) {
        self.set(e, false);
        let list = &mut self.plist[self.epair[e] as usize];
        let i = list.iter().position(|&f| f == e as u32).unwrap();
        list.swap_remove(i);
    }

    fn refresh(&mut self, e: usize) {
        let (a, b) = ends(self.w, self.nn, e);
        let live =
            !self.ruled[e] && self.at[a] == NONE && self.at[b] == NONE && self.pt[self.epair[e] as usize] == NONE;
        self.set(e, live);
    }

    fn set(&mut self, e: usize, live: bool) {
        if self.alive[e] == live {
            return;
        }
        self.alive[e] = live;
        let p = self.epair[e] as usize;
        let (a, b) = ends(self.w, self.nn, e);
        self.px[p] ^= e as u32;
        if live {
            self.total_alive += 1;
            self.pa[p] += 1;
            self.ca[a] += 1;
            self.ca[b] += 1;
        } else {
            self.total_alive -= 1;
            self.pa[p] -= 1;
            self.ca[a] -= 1;
            self.ca[b] -= 1;
        }
        if self.pt[p] == NONE {
            match self.pa[p] {
                0 => self.bad = true,
                1 => self.queue.push((p as u32) << 1 | 1),
                _ => {}
            }
        }
        for c in [a, b] {
            if self.at[c] == NONE {
                match self.ca[c] {
                    0 => self.bad = true,
                    1 => self.queue.push((c as u32) << 1),
                    _ => {}
                }
            }
        }
        if self.hard && !self.trying {
            for c in [a, b] {
                if !std::mem::replace(&mut self.listed[c], true) {
                    self.tries.push(c as u32);
                }
            }
        }
    }

    fn place(&mut self, e: usize, by_pair: bool, lone: Option<usize>) {
        let (a, b) = ends(self.w, self.nn, e);
        let p = self.epair[e] as usize;
        let t = self.trail.len() as u32;
        (self.at[a], self.at[b], self.pt[p]) = (t, t, t);
        self.by_pair[p] = by_pair;
        (self.lone[a], self.lone[b]) = (lone == Some(a), lone == Some(b));
        self.trail.push(e as u32);
        for c in [a, b] {
            for f in self.around(c) {
                if f != NONE {
                    self.set(f as usize, false);
                }
            }
        }
        for k in 0..self.plist[p].len() {
            self.set(self.plist[p][k] as usize, false);
        }
        // A trial may place a domino that is not one of the solution's.
        if !self.trying && self.sol[a] as usize == b {
            let i = self.slot[a] as usize;
            self.open.swap_remove(i);
            if let Some(&moved) = self.open.get(i) {
                self.slot[moved as usize] = i as u32;
            }
        }
    }

    /// Take back the dominoes and rulings after the first `len` dominoes.
    fn rewind(&mut self, len: usize) {
        while self.trail.len() > len {
            let e = self.trail.pop().unwrap() as usize;
            let (a, b) = ends(self.w, self.nn, e);
            let p = self.epair[e] as usize;
            (self.at[a], self.at[b], self.pt[p]) = (NONE, NONE, NONE);
            for c in [a, b] {
                for f in self.around(c) {
                    if f != NONE {
                        self.refresh(f as usize);
                    }
                }
            }
            for k in 0..self.plist[p].len() {
                self.refresh(self.plist[p][k] as usize);
            }
            if !self.trying && self.sol[a] as usize == b {
                self.slot[a] = self.open.len() as u32;
                self.open.push(a as u32);
            }
        }
        while let Some(&(t, e)) = self.outs.last() {
            if t as usize <= len {
                break;
            }
            self.outs.pop();
            self.ruled[e as usize] = false;
            self.refresh(e as usize);
        }
    }

    /// Place what follows by itself, at most `limit` dominoes.
    fn propagate(&mut self, limit: usize) {
        let mut placed = 0;
        while !self.bad && placed < limit {
            let Some(item) = self.queue.pop() else { break };
            crate::work::tick(1);
            let i = (item >> 1) as usize;
            if item & 1 == 1 {
                if self.pt[i] == NONE && self.pa[i] == 1 {
                    self.place(self.px[i] as usize, true, None);
                    placed += 1;
                }
            } else if self.at[i] == NONE && self.ca[i] == 1 {
                let e = self.around(i).into_iter().find(|&f| f != NONE && self.alive[f as usize]).unwrap();
                self.place(e as usize, false, Some(i));
                placed += 1;
            }
        }
    }

    /// Rule out one place that leads to a contradiction, if a listed cell has one.
    fn trial(&mut self) -> bool {
        while let Some(c) = self.tries.pop() {
            let c = c as usize;
            self.listed[c] = false;
            if self.at[c] != NONE {
                continue;
            }
            for e in self.around(c) {
                if e == NONE || !self.alive[e as usize] {
                    continue;
                }
                let len = self.trail.len();
                self.trying = true;
                self.place(e as usize, false, None);
                self.propagate(TRIAL_DEPTH);
                let wrong = self.bad;
                self.rewind(len);
                self.queue.clear();
                (self.bad, self.trying) = (false, false);
                if wrong {
                    self.ruled[e as usize] = true;
                    self.outs.push((len as u32, e));
                    self.set(e as usize, false);
                    return true;
                }
            }
        }
        false
    }

    /// Solve, mending where stuck if `rng` is given. The number of mends if it
    /// finished, `None` if it could not.
    fn run(&mut self, mut rng: Option<&mut Rng>) -> Option<usize> {
        let total = self.nn / 2;
        let (mut mends, mut stuck, mut best, mut back, mut record) = (0, 0, 0, 4, 0);
        loop {
            self.propagate(usize::MAX);
            if self.bad {
                // A ruling no longer holds: start again from nothing.
                return Some(mends + 1);
            }
            if self.trail.len() == total {
                return Some(mends);
            }
            if self.hard && self.trial() {
                continue;
            }
            let rng = rng.as_deref_mut()?;
            if self.trail.len() > best {
                (best, stuck) = (self.trail.len(), 0);
            }
            if self.trail.len() > record {
                (record, back) = (self.trail.len(), 4);
            }
            stuck += 1;
            if stuck > 40 {
                // Free more dominoes to exchange with.
                if back > 4 * total {
                    return None;
                }
                self.rewind(self.trail.len().saturating_sub(back));
                (stuck, best, back) = (0, self.trail.len(), 2 * back);
                // Change something before the same deductions come again.
                mends += usize::from(self.mend(rng));
                continue;
            }
            mends += usize::from(self.mend(rng));
        }
    }

    /// The first deduction already made that a change of these edges would
    /// undo, as an index into `trail`, or [`NONE`]: `old` holds the pair each
    /// showed before.
    fn undone(&self, old: &[(u32, u32)]) -> u32 {
        let mut first = NONE;
        for &(e, before) in old {
            let r = self.epair[e as usize];
            if r == before {
                continue;
            }
            let r = r as usize;
            let (a, b) = ends(self.w, self.nn, e as usize);
            let single = self.pt[r] != NONE && self.by_pair[r];
            let c = if self.at[a] != NONE { a } else { b };
            // A pair's only place gets a second one, or a cell's only
            // partner gets a rival.
            if single && (self.at[c] == NONE || self.pt[r] <= self.at[c]) {
                first = first.min(self.pt[r]);
            }
            if self.at[c] != NONE && self.lone[c] && self.pt[r] >= self.at[c] {
                first = first.min(self.at[c]);
            }
        }
        first
    }

    /// Set the numbers of some cells; returns the changed edges' former pairs.
    fn renumber(&mut self, cells: &[(usize, u16)]) -> Vec<(u32, u32)> {
        let mut old: Vec<(u32, u32)> = Vec::with_capacity(16);
        for &(c, v) in cells {
            if self.num[c] != v {
                for e in self.around(c) {
                    if e != NONE && old.iter().all(|&(f, _)| f != e) {
                        old.push((e, self.epair[e as usize]));
                    }
                }
            }
        }
        for &(e, _) in &old {
            self.leave(e as usize);
            self.ruled[e as usize] = false;
        }
        for &(c, v) in cells {
            self.num[c] = v;
        }
        for &(e, _) in &old {
            self.enter(e as usize);
        }
        // Counts pass through nothing on the way; the solution keeps a place
        // for every pair and cell.
        self.bad = false;
        old
    }

    /// Aim at the open pair with the fewest places among a few: exchange the
    /// numbers of a domino not placed at one of its other places with those of
    /// another, choosing the change that undoes least, then leaves that pair
    /// fewest places.
    fn mend(&mut self, rng: &mut Rng) -> bool {
        let mut aim = (u32::MAX, 0);
        for _ in 0..AIMS {
            let a = self.open[rng.below(self.open.len())] as usize;
            let p = self.epair[self.edge(a)] as usize;
            if self.pa[p] < aim.0 {
                aim = (self.pa[p], a);
            }
        }
        let a = aim.1;
        let own = self.edge(a);
        let p = self.epair[own] as usize;
        let others: Vec<usize> =
            self.plist[p].iter().map(|&e| e as usize).filter(|&e| e != own && self.alive[e]).collect();
        if others.is_empty() || self.open.len() < 2 {
            return false;
        }
        // An end of another place that is not on the aimed domino.
        let (x, y) = ends(self.w, self.nn, others[rng.below(others.len())]);
        let b = self.sol[a] as usize;
        let at = if x == a || x == b || (y != a && y != b && rng.below(2) == 0) { y } else { x };
        let c = at.min(self.sol[at] as usize);
        let d = self.sol[c] as usize;
        let mut chosen: Option<(Score, Change)> = None;
        for _ in 0..CANDIDATES {
            crate::work::tick(1);
            let g = self.open[rng.below(self.open.len())] as usize;
            if g == a || g == c {
                continue;
            }
            let k = self.sol[g] as usize;
            let (mut u, mut v) = ((self.num[g], self.num[k]), (self.num[c], self.num[d]));
            if rng.below(2) == 0 {
                u = (u.1, u.0);
            }
            if rng.below(2) == 0 {
                v = (v.1, v.0);
            }
            let cells = [(c, u.0), (d, u.1), (g, v.0), (k, v.1)];
            let back = cells.map(|(i, _)| (i, self.num[i]));
            let old = self.renumber(&cells);
            let score = (NONE - self.undone(&old), self.pa[p], self.total_alive);
            self.renumber(&back);
            if chosen.is_none_or(|(s, _)| score < s) {
                chosen = Some((score, cells));
                if score.0 == 0 && score.1 < aim.0 {
                    break;
                }
            }
        }
        match chosen {
            Some((_, cells)) => {
                let old = self.renumber(&cells);
                let first = self.undone(&old);
                if first != NONE {
                    self.rewind(first as usize);
                }
                true
            }
            None => false,
        }
    }

    /// The solution's edge at cell `a`, the first cell of its domino.
    fn edge(&self, a: usize) -> usize {
        if self.sol[a] as usize == a + 1 { a } else { self.nn + a }
    }
}

// ---------------------------------------------------------------- play

struct DomGame {
    n: usize,
    w: usize,
    h: usize,
    num: Vec<u16>,
    sol: Vec<u32>,
    mate: Vec<u32>,
    /// Edges marked "not a domino".
    mark: Vec<bool>,
    /// How many placed dominoes show each pair.
    used: Vec<u16>,
    /// Pairs shown by more than one placed domino.
    dup: usize,
    uncovered: usize,
    placed: usize,
    cursor: Cursor,
}

enum Mv {
    /// Delete the dominoes on the `del` edges, then add those on `add`.
    Edit {
        add: [u32; 3],
        del: [u32; 3],
    },
    Mark(u32),
    All(Vec<u32>),
}

impl DomGame {
    fn nn(&self) -> usize {
        self.w * self.h
    }

    fn pair(&self, a: usize, b: usize) -> usize {
        pair_id(self.n, self.num[a], self.num[b])
    }

    fn recount(&mut self) {
        self.used.fill(0);
        self.uncovered = 0;
        self.placed = 0;
        for i in 0..self.nn() {
            let m = self.mate[i];
            if m == NONE {
                self.uncovered += 1;
            } else if m as usize > i {
                let p = self.pair(i, m as usize);
                self.used[p] += 1;
                self.placed += 1;
            }
        }
        self.dup = self.used.iter().filter(|&&u| u > 1).count();
    }

    fn edge_of(&self, a: usize, b: usize) -> u32 {
        let (lo, hi) = (a.min(b), a.max(b));
        if hi == lo + 1 { lo as u32 } else { (self.nn() + lo) as u32 }
    }

    /// The edge of the domino covering cell `c`, or NONE.
    fn dom_at(&self, c: usize) -> u32 {
        if self.mate[c] == NONE { NONE } else { self.edge_of(c, self.mate[c] as usize) }
    }

    fn add_dom(&mut self, e: usize) {
        let (a, b) = ends(self.w, self.nn(), e);
        self.mate[a] = b as u32;
        self.mate[b] = a as u32;
        self.uncovered -= 2;
        self.placed += 1;
        let p = self.pair(a, b);
        self.used[p] += 1;
        if self.used[p] == 2 {
            self.dup += 1;
        }
    }

    fn del_dom(&mut self, e: usize) {
        let (a, b) = ends(self.w, self.nn(), e);
        self.mate[a] = NONE;
        self.mate[b] = NONE;
        self.uncovered += 2;
        self.placed -= 1;
        let p = self.pair(a, b);
        self.used[p] -= 1;
        if self.used[p] == 1 {
            self.dup -= 1;
        }
    }

    /// The border near a point, if the point is close enough to one.
    fn hit(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let i = cell_at(x, y, self.w, self.h)?;
        let (fx, fy) = (x - (i % self.w) as f32, y - (i / self.w) as f32);
        let mut best: Option<(f32, usize)> = None;
        let mut consider = |d: f32, other: Option<usize>| {
            if let Some(o) = other.filter(|_| d < 0.4 && best.is_none_or(|(bd, _)| d < bd)) {
                best = Some((d, o));
            }
        };
        consider(fx, (i % self.w > 0).then(|| i - 1));
        consider(1.0 - fx, (i % self.w + 1 < self.w).then(|| i + 1));
        consider(fy, (i >= self.w).then(|| i - self.w));
        consider(1.0 - fy, (i / self.w + 1 < self.h).then(|| i + self.w));
        best.map(|(_, o)| (i, o))
    }

    /// A click on the border between the neighbouring cells `a` and `b`:
    /// place or remove a domino (left), or mark it as none (right).
    fn click(&mut self, a: usize, b: usize, button: Button) -> Act<Mv> {
        let e = self.edge_of(a, b);
        match button {
            Button::Left => {
                if self.mate[a] as usize == b {
                    return Act::Move(Mv::Edit { add: [NONE; 3], del: [e, NONE, NONE] });
                }
                Act::Move(Mv::Edit { add: [e, NONE, NONE], del: [self.dom_at(a), self.dom_at(b), NONE] })
            }
            Button::Right => Act::Move(Mv::Mark(e)),
            Button::Middle => Act::None,
        }
    }

    /// The left click between cell `i` and its neighbour on side `d` (right,
    /// down, left, up), if it has one there.
    fn click_side(&mut self, i: usize, d: usize) -> Act<Mv> {
        let (w, h) = (self.w, self.h);
        let j = match d {
            0 => (i % w + 1 < w).then(|| i + 1),
            1 => (i / w + 1 < h).then(|| i + w),
            2 => (!i.is_multiple_of(w)).then(|| i - 1),
            _ => (i >= w).then(|| i - w),
        };
        j.map_or(Act::None, |j| self.click(i.min(j), i.max(j), Button::Left))
    }

    /// W, A, S, D: the side of the cursor's cell. While the cursor is hidden
    /// they only show it, as its own keys do.
    fn side_key(&mut self, code: u32) -> Act<Mv> {
        // In the order of `click_side`.
        let Some(d) = char::from_u32(code).and_then(|c| "dsaw".find(c.to_ascii_lowercase())) else {
            return Act::None;
        };
        let Some(i) = self.cursor.cell() else {
            self.cursor.key(key::ENTER);
            return Act::Redraw;
        };
        self.click_side(i, d)
    }

    fn cell_fill(&self, i: usize, t: &Theme) -> u32 {
        let m = self.mate[i];
        if m == NONE {
            t.cell
        } else if self.used[self.pair(i, m as usize)] > 1 {
            t.err_bg
        } else {
            t.accent_bg
        }
    }
}

impl Rules for DomGame {
    type Move = Mv;

    /// The other dominoes with its two numbers.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        let (w, h) = (self.w, self.h);
        let i = y * w + x;
        if x >= w || y >= h || !(self.mate[i] != NONE && self.used[self.pair(i, self.mate[i] as usize)] > 1) {
            return Vec::new();
        }
        let pair = self.pair(i, self.mate[i] as usize);
        let cells = (0..w * h).filter(|&j| self.mate[j] != NONE && self.pair(j, self.mate[j] as usize) == pair);
        cells.map(|j| (j % w, j / w)).collect()
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &Mv) -> Option<String> {
        let pair = |e: u32| {
            let (a, b) = ends(self.w, self.nn(), e as usize);
            let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
            format!("{}-{}", at(a), at(b))
        };
        match *mv {
            Mv::Edit { add, del } => match (add[0], del[0]) {
                (NONE, NONE) => None,
                (NONE, e) => Some(format!("remove {}", pair(e))),
                (e, _) => Some(format!("domino {}", pair(e))),
            },
            Mv::Mark(e) => {
                let what = if *self.mark.get(e as usize)? { "uncross" } else { "cross" };
                Some(format!("{what} {}", pair(e)))
            }
            Mv::All(_) => None,
        }
    }

    fn input(&mut self, input: &Input) -> Act<Mv> {
        match *input {
            Input::Down { x, y, button } => {
                let hidden = self.cursor.pointer(cell_at(x, y, self.w, self.h));
                self.hit(x, y).map_or(Act::None, |(a, b)| self.click(a, b, button)).or_redraw(hidden)
            }
            // The pointer acts on borders, so the keys name a side of the
            // cursor's cell: Enter the right one, X the one below.
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click_side(i, (button == Button::Right) as usize),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => self.side_key(code),
            },
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: Mv) -> Mv {
        match mv {
            Mv::Edit { add, del } => {
                for &e in del.iter().filter(|&&e| e != NONE) {
                    self.del_dom(e as usize);
                }
                for &e in add.iter().filter(|&&e| e != NONE) {
                    self.add_dom(e as usize);
                }
                Mv::Edit { add: del, del: add }
            }
            Mv::Mark(e) => {
                self.mark[e as usize] = !self.mark[e as usize];
                Mv::Mark(e)
            }
            Mv::All(new) => {
                let old = std::mem::replace(&mut self.mate, new);
                self.recount();
                Mv::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.uncovered == 0 && self.dup == 0
    }

    fn solve_move(&self) -> Mv {
        Mv::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<Mv>> {
        let mut mate = self.mate.clone();
        let mut steps = Vec::new();
        for (a, &b) in self.sol.iter().enumerate() {
            if (b as usize) < a || mate[a] == b {
                continue;
            }
            // The dominoes in the way go with the step that needs their cells.
            let mut del = [NONE; 3];
            for (k, x) in [a, b as usize].into_iter().enumerate() {
                let y = mate[x];
                if y != NONE {
                    del[k] = self.edge_of(x, y as usize);
                    (mate[x], mate[y as usize]) = (NONE, NONE);
                }
            }
            steps.push(Mv::Edit { add: [self.edge_of(a, b as usize), NONE, NONE], del });
        }
        Some(steps)
    }

    fn status(&self) -> String {
        let mut s = format!("{} of {} dominoes placed.", self.placed, self.nn() / 2);
        if self.dup > 0 {
            s.push_str(&format!(" {} pair{} used twice.", self.dup, if self.dup == 1 { "" } else { "s" }));
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c);
        self.cursor.draw(v, t, c);
    }
}

impl DomGame {
    /// The board without the cursor.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        if s > 1 || v.scale < 6.0 {
            // Covered or not, one rectangle per run of equal colour.
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let colour = self.cell_fill(y * w + x, t);
                    let start = x;
                    x += s;
                    while x < x1 && self.cell_fill(y * w + x, t) == colour {
                        x += s;
                    }
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, colour);
                }
            }
            c.frame(t, w, h);
            return;
        }
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        c.grid(v, t, w, h, 0, 0);
        let (lx, ly) = (x0.saturating_sub(1), y0.saturating_sub(1));
        for y in ly..y1 {
            for x in lx..x1 {
                let i = y * w + x;
                let m = self.mate[i];
                if m != NONE && m as usize > i {
                    let m = m as usize;
                    let dup = self.used[self.pair(i, m)] > 1;
                    let (fill, line) = if dup { (t.err_bg, t.err) } else { (t.accent_bg, t.accent) };
                    let (bx, by) = ((m % w) as f32, (m / w) as f32);
                    let (ax, ay) = (x as f32, y as f32);
                    let (l, tp, r, b) = (ax + 0.07, ay + 0.07, bx + 0.93, by + 0.93);
                    c.rect(l, tp, r - l, b - tp, fill);
                    let wd = 0.06;
                    let e = wd / 2.0;
                    c.line(l - e, tp, r + e, tp, wd, line);
                    c.line(l - e, b, r + e, b, wd, line);
                    c.line(l, tp, l, b, wd, line);
                    c.line(r, tp, r, b, wd, line);
                }
            }
        }
        // Marks: a short line across the border between two cells.
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                if x + 1 < w && self.mark[i] && self.mate[i] != i as u32 + 1 {
                    c.line(x as f32 + 1.0, y as f32 + 0.2, x as f32 + 1.0, y as f32 + 0.8, 0.06, t.ink_soft);
                }
                if y + 1 < h && self.mark[self.nn() + i] && self.mate[i] != (i + w) as u32 {
                    c.line(x as f32 + 0.2, y as f32 + 1.0, x as f32 + 0.8, y as f32 + 1.0, 0.06, t.ink_soft);
                }
            }
        }
        if v.scale >= 9.0 {
            for y in y0..y1 {
                for x in x0..x1 {
                    let k = self.num[y * w + x];
                    let colour = if self.n <= 11 { PALETTE[k as usize] } else { t.ink };
                    let size = if k >= 100 { 0.4 } else { 0.6 };
                    c.num(x as f32 + 0.5, y as f32 + 0.5, size, colour, k as u64);
                }
            }
        }
        c.frame(t, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use std::time::Instant;

    fn generate_desc(n: usize, hard: bool, seed: u64) -> (Vec<u16>, Vec<u32>, bool) {
        make(n, hard, &mut Rng::new(seed))
    }

    /// Every way to pair up the cells so each pair of numbers is used once.
    fn all_solutions(n: usize, num: &[u16], cap: usize) -> Vec<Vec<u32>> {
        #[allow(clippy::too_many_arguments)]
        fn rec(
            n: usize,
            w: usize,
            h: usize,
            num: &[u16],
            mate: &mut Vec<u32>,
            used: &mut Vec<bool>,
            pos: usize,
            cap: usize,
            out: &mut Vec<Vec<u32>>,
        ) {
            if out.len() >= cap {
                return;
            }
            let Some(i) = (pos..mate.len()).find(|&i| mate[i] == NONE) else {
                out.push(mate.clone());
                return;
            };
            let (x, y) = (i % w, i / w);
            let mut tries = Vec::new();
            if x + 1 < w && mate[i + 1] == NONE {
                tries.push(i + 1);
            }
            if y + 1 < h {
                tries.push(i + w);
            }
            for j in tries {
                let p = pair_id(n, num[i], num[j]);
                if used[p] {
                    continue;
                }
                used[p] = true;
                (mate[i], mate[j]) = (j as u32, i as u32);
                rec(n, w, h, num, mate, used, i + 1, cap, out);
                (mate[i], mate[j]) = (NONE, NONE);
                used[p] = false;
            }
        }
        let mut out = Vec::new();
        let mut mate = vec![NONE; num.len()];
        rec(n, n + 2, n + 1, num, &mut mate, &mut vec![false; (n + 1) * (n + 1)], 0, cap, &mut out);
        out
    }

    fn click_solution(game: &mut dyn Game, w: usize, mate: &[u32]) {
        for (i, &m) in mate.iter().enumerate() {
            let m = m as usize;
            if m > i {
                let (x, y) = (i % w, i / w);
                let (px, py) =
                    if m == i + 1 { (x as f32 + 0.9, y as f32 + 0.5) } else { (x as f32 + 0.5, y as f32 + 0.9) };
                for input in [
                    Input::Down { x: px, y: py, button: Button::Left },
                    Input::Up { x: px, y: py, button: Button::Left },
                ] {
                    game.input(&input);
                }
            }
        }
    }

    #[test]
    fn the_deal_uses_every_pair_once() {
        for n in [1, 2, 3, 5, 8, 12, 20, 31] {
            for hard in [false, true] {
                for seed in 0..3 {
                    let (num, mate, _) = generate_desc(n, hard, seed);
                    let l = parse(&describe(n, &num, &mate)).expect("loads");
                    let mut count = vec![0; (n + 1) * (n + 1)];
                    for i in 0..l.num.len() {
                        let m = l.mate[i] as usize;
                        assert_eq!(l.mate[m] as usize, i);
                        assert!(m + 1 == i || i + 1 == m || m + l.w == i || i + l.w == m);
                        if m > i {
                            count[pair_id(n, l.num[i], l.num[m])] += 1;
                        }
                    }
                    assert!(count.iter().enumerate().all(|(p, &k)| k == 1 || (p % (n + 1) < p / (n + 1)) && k == 0));
                }
            }
        }
    }

    #[test]
    fn brute_force_agrees_with_uniqueness() {
        let (mut proven, mut total) = (0, 0);
        for n in 1..=4 {
            for hard in [false, true] {
                for seed in 0..12 {
                    let (num, mate, ok) = generate_desc(n, hard, seed * 7 + n as u64);
                    let sols = all_solutions(n, &num, 3);
                    assert!(sols.contains(&mate), "the dealt solution is a solution");
                    total += 1;
                    if ok {
                        proven += 1;
                        assert_eq!(sols.len(), 1, "n={n} hard={hard} seed={seed}");
                    }
                }
            }
        }
        println!("{proven} of {total} small deals proven unique");
        assert!(proven * 2 > total);
    }

    #[test]
    fn the_solver_is_sound_on_random_deals() {
        // A deal the solver calls unique has exactly one solution; one it
        // calls multiple may still be unique only when it is the weaker easy mode.
        for n in 2..=4 {
            for seed in 0..30u64 {
                let mut rng = Rng::new(seed);
                let mate = tiling(n + 2, n + 1, &mut rng);
                let num = deal(n, &mate, &mut rng);
                let count = all_solutions(n, &num, 3).len();
                assert!(count >= 1);
                let hard = judge(&Board::new(n, &num), true);
                assert_eq!(hard.verdict == Verdict::Unique, count == 1, "n={n} seed={seed}");
                if judge(&Board::new(n, &num), false).verdict == Verdict::Unique {
                    assert_eq!(count, 1);
                }
            }
        }
    }

    #[test]
    fn clicking_the_solution_wins() {
        for (n, hard) in [(3, false), (6, false), (6, true), (9, false)] {
            let (num, mate, _) = generate_desc(n, hard, 5);
            let desc = describe(n, &num, &mate);
            let mut game = crate::load("dominosa", &desc).unwrap();
            assert!(!game.solved());
            click_solution(game.as_mut(), n + 2, &mate);
            assert!(game.solved(), "n={n}");
            assert!(game.status().starts_with(&format!(
                "{} of {} dominoes placed.",
                (n + 1) * (n + 2) / 2,
                (n + 1) * (n + 2) / 2
            )));
            // Placing a domino over two others replaces both, and undo restores them.
            game.undo();
            assert!(!game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("dominosa", "", "keys").unwrap();
        let l = parse(&desc).unwrap();
        let mut game = crate::load("dominosa", &desc).unwrap();
        assert!(game.input(&Input::Key('d' as u32)) && !game.can_undo());
        let mut at = 0;
        let pairs = l.mate.iter().enumerate().map(|(i, &m)| (i, m as usize)).filter(|&(i, m)| m > i);
        for (k, (i, m)) in pairs.enumerate() {
            assert!(!game.solved());
            // From either end of the domino, and by Enter and X.
            let (cell, code) = match (m == i + 1, k % 3) {
                (true, 0) => (i, 'd' as u32),
                (true, 1) => (m, 'a' as u32),
                (true, _) => (i, key::ENTER),
                (false, 0) => (i, 's' as u32),
                (false, 1) => (m, 'W' as u32),
                (false, _) => (i, 'x' as u32),
            };
            press_at(game.as_mut(), l.w, &mut at, cell, code);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn another_valid_pairing_wins() {
        for seed in 0..60u64 {
            let mut rng = Rng::new(seed);
            let n = 3;
            let mate = tiling(n + 2, n + 1, &mut rng);
            let num = deal(n, &mate, &mut rng);
            let sols = all_solutions(n, &num, 5);
            if sols.len() < 2 {
                continue;
            }
            let other = sols.iter().find(|s| **s != mate).unwrap();
            let mut game = crate::load("dominosa", &describe(n, &num, &mate)).unwrap();
            click_solution(game.as_mut(), n + 2, other);
            assert!(game.solved(), "a different valid pairing must win");
            return;
        }
        panic!("no ambiguous deal found");
    }

    #[test]
    fn marks_and_errors_are_counted() {
        let (num, mate, _) = generate_desc(3, false, 1);
        let mut game = crate::load("dominosa", &describe(3, &num, &mate)).unwrap();
        // A mark does not change the board, and undoes.
        assert!(game.input(&Input::Down { x: 0.95, y: 0.5, button: Button::Right }));
        assert!(!game.solved());
        assert!(game.undo());
        // Two dominoes with the same pair show a warning.
        let l = parse(&describe(3, &num, &mate)).unwrap();
        let mut seen = std::collections::HashMap::new();
        for (a, &x) in l.num.iter().enumerate() {
            for b in [a + 1, a + l.w] {
                if b < l.num.len() && (b == a + l.w || a % l.w + 1 < l.w) {
                    let p = pair_id(3, x, l.num[b]);
                    if let Some(&(pa, pb)) =
                        seen.get(&p).filter(|&&(pa, pb): &&(usize, usize)| pa != a && pb != a && pa != b && pb != b)
                    {
                        for (u, v) in [(pa, pb), (a, b)] {
                            let (px, py) = (u % l.w, u / l.w);
                            let (cx, cy) = if v == u + 1 {
                                (px as f32 + 0.9, py as f32 + 0.5)
                            } else {
                                (px as f32 + 0.5, py as f32 + 0.9)
                            };
                            game.input(&Input::Down { x: cx, y: cy, button: Button::Left });
                        }
                        assert!(game.status().contains("used twice"));
                        return;
                    }
                    seen.insert(p, (a, b));
                }
            }
        }
    }

    #[test]
    fn big_boards_generate_fast_and_load() {
        let ((num, mate, ok), done) = crate::work::counted(|| generate_desc(200, false, 1));
        assert!(!ok);
        crate::work::within(done, 40, 202 * 201);
        let mut game = crate::load("dominosa", &describe(200, &num, &mate)).unwrap();
        click_solution(game.as_mut(), 202, &mate);
        assert!(game.solved());
    }

    #[test]
    fn large_proven_sizes_are_quick() {
        for (n, hard) in [(30, true), (80, false)] {
            let start = Instant::now();
            let (_, _, ok) = generate_desc(n, hard, 2);
            println!("n={n} hard={hard}: proven={ok} in {:?}", start.elapsed());
        }
    }

    /// Boards made before there was the choice, by a hash of their descriptions.
    #[test]
    fn a_board_without_the_choice_is_what_it_was() {
        for (n, diff, before) in [
            (1, "easy", [0x8479_DA19, 0xF8D0_D2A0, 0xF8D0_D2A0]),
            (1, "hard", [0x584B_DE3F, 0x8479_DA19, 0xC236_510A]),
            (3, "easy", [0xC91B_695A, 0x8FB5_9446, 0x11BD_9F78]),
            (3, "hard", [0xBE77_DC34, 0xB4AF_2D2E, 0xBECB_7698]),
            (6, "easy", [0xE51B_6A14, 0x1F34_BCE2, 0xCA13_5F0A]),
            (6, "hard", [0x10D2_60B0, 0x7182_0C52, 0x0B10_3DAC]),
            (12, "easy", [0x6096_C9B1, 0x735D_3ABF, 0x73AE_160F]),
            (12, "hard", [0xB6C8_AA5A, 0x6291_5E4F, 0x856F_5210]),
            (30, "easy", [0x760E_2D19, 0xCC55_2857, 0x799A_1FB1]),
            (30, "hard", [0xB4BB_0A98, 0x4B94_CBFE, 0x334C_D834]),
            (31, "easy", [0x5D3E_F5A6, 0xA591_D6D4, 0xC806_0D34]),
            (31, "hard", [0x5B21_B958, 0xD770_8112, 0xFD55_26DC]),
            (80, "easy", [0xA8EA_F0E2, 0x7D4B_61A2, 0xF113_A119]),
            (80, "hard", [0xF4D2_AE6B, 0x3F75_E25E, 0xA7C9_BC3C]),
            (81, "easy", [0x5EA5_3A98, 0x50A9_4603, 0x2F20_A4D6]),
            (81, "hard", [0xF972_E46F, 0x25F7_F7DE, 0x630A_B7CB]),
            (200, "easy", [0xB165_61B0, 0x3D05_C535, 0x6921_BF03]),
            (200, "hard", [0x32ED_1B4D, 0xA568_8893, 0xEAAF_23AA]),
        ] {
            for (seed, before) in ["a", "b", "c"].into_iter().zip(before) {
                for params in [format!("n={n},diff={diff}"), format!("n={n},diff={diff},unique=off")] {
                    let d = crate::generate("dominosa", &params, seed).unwrap();
                    let h = d.iter().fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
                    assert_eq!(h, before, "{params} {seed}");
                }
            }
        }
    }

    fn unique(n: usize, hard: bool, seed: u64) -> (Vec<u16>, Vec<u32>) {
        make_unique(n, hard, &mut Rng::new(seed)).unwrap()
    }

    /// Whether the solver, changing nothing, finishes the board.
    fn proved(n: usize, num: &[u16], mate: &[u32], hard: bool) -> bool {
        Mender::new(n, num.to_vec(), mate, hard).run(None) == Some(0)
    }

    #[test]
    fn a_unique_board_has_one_solution() {
        for n in 1..=4 {
            for hard in [false, true] {
                for seed in 0..40 {
                    let (num, mate) = unique(n, hard, seed);
                    assert_eq!(all_solutions(n, &num, 2), vec![mate], "n={n} hard={hard} seed={seed}");
                }
            }
        }
    }

    #[test]
    fn large_unique_boards_are_proved() {
        for (n, hard) in [(31, true), (81, false), (100, true)] {
            let ((num, mate), done) = crate::work::counted(|| unique(n, hard, 5));
            crate::work::within(done, 3000, (n + 2) * (n + 1));
            assert!(proved(n, &num, &mate, hard), "n={n} hard={hard}");
            parse(&describe(n, &num, &mate)).unwrap();
            if !hard {
                assert!(judge(&Board::new(n, &num), false).verdict == Verdict::Unique, "n={n}");
            } else {
                assert!(!proved(n, &num, &mate, false), "hard is no harder than easy at n={n}");
            }
        }
    }

    /// Run with `--release -- --ignored --nocapture unique_times`.
    #[test]
    #[ignore = "a measurement"]
    fn unique_times() {
        for n in [6, 12, 50, 200] {
            for hard in [false, true] {
                let start = Instant::now();
                let ((num, mate), done) = crate::work::counted(|| unique(n, hard, 1));
                let flat = (0..mate.len()).filter(|&i| mate[i] as usize == i + 1).count();
                let same = (0..num.len()).filter(|&i| i % (n + 2) < n + 1 && num[i] == num[i + 1]).count();
                println!(
                    "n={n} hard={hard}: {:?}, work {done}, horizontal {:.3}, equal neighbours {same}, singles {}",
                    start.elapsed(),
                    flat as f64 * 2.0 / mate.len() as f64,
                    proved(n, &num, &mate, false),
                );
            }
        }
    }
}
