//! Five Cells: divide the grid into regions of exactly `k` cells (five by
//! default). A number in a cell says how many of its four sides are region
//! borders; the outer border counts.
//!
//! Generation:
//! 1. A regular partition: a snake through the rows, cut into runs of `k`.
//! 2. Randomised by chains of transfers: one region gives a border cell to a
//!    neighbour, which passes one of its own cells on, and so on until a cell
//!    comes back into the first region. Every donation is checked to leave
//!    the donor connected (a flood over at most `k + 1` cells); receiving a
//!    cell next to a region always keeps it connected. Several passes over
//!    the grid.
//! 3. All numbers follow from the partition. Up to [`PRUNE_LIMIT`] cells a
//!    solver that uses a player's deductions must finish from the full set
//!    (otherwise the regions around the undecided edges are reshaped and it
//!    tries again), and numbers are then removed in random order while it
//!    still finishes, so the solution is unique. Solver runs are budgeted by
//!    cells ([`REPAIR_WORK`], [`PRUNE_WORK`]). When the reshaping budget runs
//!    out (usual for regions of 3 beyond small boards, always for 2, whose
//!    numbers carry no information) every number is shown.
//!    Above the limit [`KEEP_PERCENT`] of the numbers are shown. Winning is
//!    always by the rules: any valid division that fits the numbers.
//!
//! Edges are indexed per cell: `2i` is the side to the right of cell `i`,
//! `2i + 1` the side below it.

use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};

pub struct FiveCells;

const MAX_SIDE: usize = 2000;
const MAX_K: usize = 20;
/// Up to this many cells the numbers are pruned and the solution proven unique.
const PRUNE_LIMIT: usize = 600;
/// Above [`PRUNE_LIMIT`], the share of numbers shown.
const KEEP_PERCENT: usize = 50;
/// Solver work (cells times runs) for reshaping a partition the numbers do not decide.
const REPAIR_WORK: usize = 40_000;
/// Solver work (cells times runs) for removing numbers.
const PRUNE_WORK: usize = 150_000;
#[cfg(test)]
static REPAIRS_OUT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Transfer chains tried per cell when randomising.
const PASSES: usize = 6;
/// Longest transfer chain.
const CHAIN: usize = 6;
/// No number in this cell.
const NONE: u8 = 0xFF;
/// Edge states.
const UNKNOWN: u8 = 0;
const WALL: u8 = 1;
const OPEN: u8 = 2;
/// Wall line width, also the outer frame's.
const WALL_W: f32 = 0.1;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 5),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 5),
    ParamSpec::int("k", "Region size", 2, MAX_K as i64, 5),
];

impl Puzzle for FiveCells {
    fn id(&self) -> &'static str {
        "fivecells"
    }
    fn name(&self) -> &'static str {
        "Five Cells"
    }
    fn blurb(&self) -> &'static str {
        "Divide the grid into connected regions of five cells each; a number counts the borders around its cell."
    }
    fn help(&self) -> &'static str {
        "Click a line between two cells to draw or erase a border; right-click it to mark it as no border. Dragging \
         along lines repeats the action. Every region must be connected and have exactly k cells (5 unless chosen \
         otherwise), and a number tells how many of its cell's four sides are borders, the outer edge included. \
         The height is rounded up so that the cells divide evenly. Any division that fits the numbers wins. \
         Boards of up to 600 cells with regions of 4 or more cells have exactly one solution, reachable by \
         deduction (nearly always; when the generator cannot prove one, every number is shown). With regions of \
         3 that holds on small boards only, with regions of 2 never. On larger boards half the numbers are \
         shown and there may be several solutions. \
         Keys: the arrows move a frame, Enter draws or erases the border on the right of its cell, X the one \
         below it."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5", "w=5,h=5,k=5"),
            ("8x6, fours", "w=8,h=6,k=4"),
            ("10x8", "w=10,h=8,k=5"),
            ("15x12", "w=15,h=12,k=5"),
            ("30x20", "w=30,h=20,k=5"),
            ("100x70", "w=100,h=70,k=5"),
            ("500x350", "w=500,h=350,k=5"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        let (w, k) = (p.usize("w"), p.usize("k"));
        let mut h = board_h(w, p.usize("h"), k);
        // Past the form's maximum the height is rounded down instead. `generate` still rounds such a
        // height up: saves made from one depend on it.
        if h > MAX_SIDE {
            h = MAX_SIDE;
            while board_h(w, h, k) != h {
                h -= 1;
            }
        }
        p.set("h", h as i64);
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, k) = (p.usize("w"), p.usize("k"));
        let h = board_h(w, p.usize("h"), k);
        let (reg, shown) = build(w, h, k, rng);
        Ok(describe(w, h, k, &reg, &shown))
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

/// The height rounded up so that `w * h` is a multiple of `k` and holds at least two regions.
fn board_h(w: usize, h: usize, k: usize) -> usize {
    let mut h = h;
    while !(w * h).is_multiple_of(k) || w * h < 2 * k {
        h += 1;
    }
    h
}

/// The neighbour of cell `i` in direction `d` (0 right, 1 down, 2 left, 3 up).
fn nb(w: usize, h: usize, i: usize, d: usize) -> Option<usize> {
    let (x, y) = (i % w, i / w);
    match d {
        0 => (x + 1 < w).then(|| i + 1),
        1 => (y + 1 < h).then(|| i + w),
        2 => (x > 0).then(|| i - 1),
        _ => (y > 0).then(|| i - w),
    }
}

/// The edge on side `d` of cell `i`, or `None` on the outer border.
fn side(w: usize, h: usize, i: usize, d: usize) -> Option<usize> {
    let (x, y) = (i % w, i / w);
    match d {
        0 => (x + 1 < w).then(|| 2 * i),
        1 => (y + 1 < h).then(|| 2 * i + 1),
        2 => (x > 0).then(|| 2 * (i - 1)),
        _ => (y > 0).then(|| 2 * (i - w) + 1),
    }
}

/// The two cells of a valid edge.
fn ends(w: usize, e: usize) -> (usize, usize) {
    let a = e / 2;
    (a, if e.is_multiple_of(2) { a + 1 } else { a + w })
}

fn edge_exists(w: usize, h: usize, e: usize) -> bool {
    let a = e / 2;
    if e.is_multiple_of(2) { a % w + 1 < w } else { a / w + 1 < h }
}

fn adjacent(p: u32, q: u32, w: usize) -> bool {
    let d = p.abs_diff(q) as usize;
    d == w || (d == 1 && p as usize / w == q as usize / w)
}

/// Whether `cells` without `skip` hang together.
fn connected_without(cells: &[u32], skip: u32, w: usize) -> bool {
    let mut list = [0u32; MAX_K + 2];
    let mut m = 0;
    for &c in cells {
        if c != skip {
            list[m] = c;
            m += 1;
        }
    }
    if m == 0 {
        return false;
    }
    let mut seen = 1u32;
    let mut stack = [0usize; MAX_K + 2];
    let mut top = 1;
    while top > 0 {
        top -= 1;
        let i = stack[top];
        for j in 0..m {
            if seen >> j & 1 == 0 && adjacent(list[i], list[j], w) {
                seen |= 1 << j;
                stack[top] = j;
                top += 1;
            }
        }
    }
    seen.count_ones() as usize == m
}

/// A partition into regions of `k` cells, with member lists (`k + 1` slots per region).
struct Parts {
    w: usize,
    h: usize,
    k: usize,
    reg: Vec<u32>,
    list: Vec<u32>,
    len: Vec<u8>,
    log: Vec<(u32, u32)>,
}

impl Parts {
    /// The regular start: a snake through the rows, cut into runs of `k`.
    fn snake(w: usize, h: usize, k: usize) -> Parts {
        let n = w * h;
        let mut reg = vec![0u32; n];
        for p in 0..n {
            let y = p / w;
            let x = if y.is_multiple_of(2) { p % w } else { w - 1 - p % w };
            reg[y * w + x] = (p / k) as u32;
        }
        let nreg = n / k;
        let mut parts = Parts { w, h, k, reg, list: vec![0; nreg * (k + 1)], len: vec![0; nreg], log: Vec::new() };
        for c in 0..n {
            let r = parts.reg[c] as usize;
            parts.list[r * (k + 1) + parts.len[r] as usize] = c as u32;
            parts.len[r] += 1;
        }
        parts
    }

    fn of(&self, r: usize) -> &[u32] {
        let s = self.k + 1;
        &self.list[r * s..r * s + self.len[r] as usize]
    }

    fn shift(&mut self, c: usize, to: usize) {
        let s = self.k + 1;
        let from = self.reg[c] as usize;
        let base = from * s;
        let n = self.len[from] as usize;
        let pos = self.list[base..base + n].iter().position(|&x| x as usize == c).expect("cell is a member");
        self.list[base + pos] = self.list[base + n - 1];
        self.len[from] -= 1;
        let n = self.len[to] as usize;
        self.list[to * s + n] = c as u32;
        self.len[to] += 1;
        self.reg[c] = to as u32;
    }

    /// One chain of transfers starting with cell `c` leaving its region. True if it closed.
    fn chain(&mut self, c: usize, rng: &mut Rng) -> bool {
        let (w, h, k) = (self.w, self.h, self.k);
        let a = self.reg[c] as usize;
        let Some(y) = nb(w, h, c, rng.below(4)) else { return false };
        let b = self.reg[y] as usize;
        if b == a || !connected_without(self.of(a), c as u32, w) {
            return false;
        }
        self.log.clear();
        self.shift(c, b);
        self.log.push((c as u32, a as u32));
        let (mut cur, mut inc, mut ok) = (b, c, false);
        for _ in 0..CHAIN {
            let mut moved = false;
            for _ in 0..12 {
                let m = self.of(cur)[rng.below(k + 1)] as usize;
                if m == inc {
                    continue;
                }
                let Some(z) = nb(w, h, m, rng.below(4)) else { continue };
                let r = self.reg[z] as usize;
                if r == cur || !connected_without(self.of(cur), m as u32, w) {
                    continue;
                }
                self.shift(m, r);
                self.log.push((m as u32, cur as u32));
                if r == a {
                    ok = true;
                } else {
                    (cur, inc) = (r, m);
                }
                moved = true;
                break;
            }
            if ok || !moved {
                break;
            }
        }
        if !ok {
            for j in (0..self.log.len()).rev() {
                let (cell, old) = self.log[j];
                self.shift(cell as usize, old as usize);
            }
        }
        ok
    }
}

/// A random partition of the grid into connected regions of `k` cells.
fn partition(w: usize, h: usize, k: usize, rng: &mut Rng) -> Parts {
    let mut parts = Parts::snake(w, h, k);
    let passes = if w * h > PRUNE_LIMIT { PASSES / 2 } else { PASSES };
    for _ in 0..passes * w * h {
        parts.chain(rng.below(w * h), rng);
    }
    parts
}

/// The number of every cell: its sides that are borders.
fn numbers(w: usize, h: usize, reg: &[u32]) -> Vec<u8> {
    (0..w * h).map(|i| (0..4).filter(|&d| nb(w, h, i, d).is_none_or(|j| reg[j] != reg[i])).count() as u8).collect()
}

/// A partition and the numbers shown.
fn build(w: usize, h: usize, k: usize, rng: &mut Rng) -> (Vec<u32>, Vec<bool>) {
    let n = w * h;
    let mut parts = partition(w, h, k, rng);
    if k == 2 {
        // Every domino tiling gives each cell the same number (its sides less one), so the
        // numbers decide nothing: all are shown and any tiling wins.
        return (parts.reg, vec![true; n]);
    }
    if n > PRUNE_LIMIT {
        let shown = (0..n).map(|_| rng.below(100) < KEEP_PERCENT).collect();
        return (parts.reg, shown);
    }
    // Solver runs are budgeted by cells, so mid-sized boards stay fast: repairs until the
    // full set of numbers proves the division, then as many removals as the budget allows.
    let repairs = (REPAIR_WORK / n).clamp(20, 200);
    for _ in 0..repairs {
        let num = numbers(w, h, &parts.reg);
        let stall = match solve(w, h, k, &num) {
            Ok(_) => {
                let mut clue = num.clone();
                let mut order: Vec<u32> = (0..n as u32).collect();
                rng.shuffle(&mut order);
                for &i in order.iter().take(PRUNE_WORK / n) {
                    clue[i as usize] = NONE;
                    if solve(w, h, k, &clue).is_err() {
                        clue[i as usize] = num[i as usize];
                    }
                }
                return (parts.reg, clue.iter().map(|&c| c != NONE).collect());
            }
            Err(stall) => stall,
        };
        // The numbers leave some edges open to doubt: reshape the regions around them.
        let mut doubt: Vec<usize> =
            (0..2 * n).filter(|&e| edge_exists(w, h, e) && stall.get(e) == Some(&UNKNOWN)).collect();
        if doubt.is_empty() {
            doubt.push(2 * rng.below(n));
        }
        rng.shuffle(&mut doubt);
        for &e in doubt.iter().take(doubt.len().div_ceil(2).max(8)) {
            let (a, _) = ends(w, e);
            for _ in 0..20 {
                if parts.chain(a, rng) {
                    break;
                }
            }
        }
    }
    #[cfg(test)]
    REPAIRS_OUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // Not proven (met with small regions on larger boards): every number is shown.
    (parts.reg, vec![true; n])
}

fn find(parent: &mut [u32], mut r: u32) -> u32 {
    while parent[r as usize] != r {
        let up = parent[parent[r as usize] as usize];
        parent[r as usize] = up;
        r = up;
    }
    r
}

/// Local constraints over edge states, with a trail for trial assignments: a
/// number counts its cell's walls, and no wall ends at a vertex inside the grid
/// (a single wall there would part two cells of one region).
struct Local<'a> {
    w: usize,
    h: usize,
    clue: &'a [u8],
    edge: Vec<u8>,
    unknown: usize,
    trail: Vec<u32>,
    queue: Vec<u32>,
    k: usize,
    stamp: Vec<u32>,
    tick: u32,
    stack: Vec<u32>,
    comp: Vec<u32>,
}

impl<'a> Local<'a> {
    fn new(w: usize, h: usize, k: usize, clue: &'a [u8]) -> Self {
        let n = w * h;
        let unknown = (0..2 * n).filter(|&e| edge_exists(w, h, e)).count();
        Local {
            w,
            h,
            clue,
            edge: vec![UNKNOWN; 2 * n],
            unknown,
            trail: Vec::new(),
            queue: Vec::new(),
            k,
            stamp: vec![0; n],
            tick: 0,
            stack: Vec::new(),
            comp: Vec::new(),
        }
    }

    /// Bounded checks around cell `c`: its component (cells joined by open edges)
    /// has at most k cells and no wall inside, and k cells are reachable from it
    /// through edges that are not walls.
    fn near_ok(&mut self, c: usize) -> bool {
        let (w, h, k) = (self.w, self.h, self.k);
        for pass in 0..2 {
            self.tick += 1;
            let t = self.tick;
            self.stamp[c] = t;
            self.comp.clear();
            self.comp.push(c as u32);
            self.stack.clear();
            self.stack.push(c as u32);
            while let Some(i) = self.stack.pop() {
                let i = i as usize;
                for d in 0..4 {
                    let (Some(e), Some(j)) = (side(w, h, i, d), nb(w, h, i, d)) else { continue };
                    let through = if pass == 0 { self.edge[e] == OPEN } else { self.edge[e] != WALL };
                    if through && self.stamp[j] != t {
                        self.stamp[j] = t;
                        self.comp.push(j as u32);
                        if pass == 1 && self.comp.len() >= k {
                            return true;
                        }
                        if pass == 0 && self.comp.len() > k {
                            return false;
                        }
                        self.stack.push(j as u32);
                    }
                }
            }
            if pass == 0 {
                for &i in &self.comp {
                    let i = i as usize;
                    for d in 0..2 {
                        if let (Some(e), Some(j)) = (side(w, h, i, d), nb(w, h, i, d))
                            && self.edge[e] == WALL
                            && self.stamp[j] == t
                        {
                            return false;
                        }
                    }
                }
                if self.comp.len() >= k {
                    // Full: nothing more to reach.
                    return true;
                }
            }
        }
        false
    }

    /// A trial: set `e` to `s`, propagate, check around everything that changed, undo.
    /// True if no contradiction was found.
    fn trial(&mut self, e: usize, s: u8) -> bool {
        let mark = self.trail.len();
        let mut ok = self.assign(e, s) && self.propagate();
        let mut i = mark;
        while ok && i < self.trail.len() {
            let (a, b) = ends(self.w, self.trail[i] as usize);
            ok = self.near_ok(a) && self.near_ok(b);
            i += 1;
        }
        self.undo(mark);
        ok
    }

    /// Set edge `e` to `s`; false if it already holds the other state.
    fn assign(&mut self, e: usize, s: u8) -> bool {
        if self.edge[e] != UNKNOWN {
            return self.edge[e] == s;
        }
        self.edge[e] = s;
        self.unknown -= 1;
        self.trail.push(e as u32);
        let (w, n) = (self.w, self.w * self.h);
        let (a, b) = ends(w, e);
        for c in [a, b] {
            if self.clue[c] != NONE {
                self.queue.push(c as u32);
            }
        }
        let (x, y) = (a % w, a / w);
        let verts = if e.is_multiple_of(2) { [(x + 1, y), (x + 1, y + 1)] } else { [(x, y + 1), (x + 1, y + 1)] };
        for (vx, vy) in verts {
            if vx >= 1 && vx < w && vy >= 1 && vy < self.h {
                self.queue.push((n + vy * w + vx) as u32);
            }
        }
        true
    }

    fn propagate(&mut self) -> bool {
        while let Some(c) = self.queue.pop() {
            if !self.check(c as usize) {
                self.queue.clear();
                return false;
            }
        }
        true
    }

    /// Undo trial assignments back to trail length `mark`.
    fn undo(&mut self, mark: usize) {
        while self.trail.len() > mark {
            let e = self.trail.pop().unwrap() as usize;
            self.edge[e] = UNKNOWN;
            self.unknown += 1;
        }
    }

    /// Examine one constraint (a numbered cell, or `n` + a vertex's lower-right cell).
    fn check(&mut self, c: usize) -> bool {
        let (w, h, n) = (self.w, self.h, self.w * self.h);
        let mut es = [0usize; 4];
        let mut m = 0;
        let mut walls = 0u8;
        if c < n {
            for d in 0..4 {
                match side(w, h, c, d) {
                    Some(e) => {
                        es[m] = e;
                        m += 1;
                    }
                    None => walls += 1,
                }
            }
        } else {
            let (vx, vy) = ((c - n) % w, (c - n) / w);
            let ul = (vy - 1) * w + vx - 1;
            es = [2 * ul, 2 * (ul + w), 2 * ul + 1, 2 * (ul + 1) + 1];
            m = 4;
        }
        let mut unk = 0u8;
        for &e in &es[..m] {
            match self.edge[e] {
                WALL => walls += 1,
                UNKNOWN => unk += 1,
                _ => {}
            }
        }
        if unk == 0 && c >= n {
            return walls != 1;
        }
        let fill = if c < n {
            let t = self.clue[c];
            if walls > t || walls + unk < t {
                return false;
            }
            if walls == t {
                OPEN
            } else if walls + unk == t {
                WALL
            } else {
                return true;
            }
        } else if unk == 1 && walls <= 1 {
            if walls == 1 { WALL } else { OPEN }
        } else {
            return true;
        };
        for &e in &es[..m] {
            if self.edge[e] == UNKNOWN {
                self.assign(e, fill);
            }
        }
        true
    }
}

/// Solve from the numbers (`NONE` for none) with a player's deductions. Returns
/// the edge states when every edge is decided, which proves the division unique.
///
/// Rounds of: number and vertex constraints; components (cells joined by open
/// edges) that are full, too big together, walled apart, or have one way to
/// grow; room to grow; and when all that stalls, trying each undecided edge
/// both ways with the local constraints and keeping the side that survives.
fn solve(w: usize, h: usize, k: usize, clue: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    let n = w * h;
    let mut lc = Local::new(w, h, k, clue);
    for (c, &v) in clue.iter().enumerate() {
        if v != NONE {
            lc.queue.push(c as u32);
        }
    }
    for vy in 1..h {
        for vx in 1..w {
            lc.queue.push((n + vy * w + vx) as u32);
        }
    }
    if !lc.propagate() {
        return Err(Vec::new());
    }
    let mut parent = vec![0u32; n];
    let mut size = vec![0u32; n];
    // Per component root: the single neighbouring root through unknown edges,
    // u32::MAX for none yet, u32::MAX - 1 for several.
    let mut out = vec![0u32; n];
    const MANY: u32 = u32::MAX - 1;
    let k32 = k as u32;
    let mut apart: Vec<u64> = Vec::new();
    // Trial passes: their count, where the last one started on the trail, cells near new decisions.
    let (mut pass, mut checked, mut hot) = (0u32, None, vec![0u32; n]);
    loop {
        if lc.unknown == 0 {
            // A final check: every component is a whole region with no wall inside.
            return if valid(w, h, k, |e| lc.edge[e] == WALL) { Ok(lc.edge) } else { Err(Vec::new()) };
        }
        let before = lc.unknown;
        for (i, p) in parent.iter_mut().enumerate() {
            *p = i as u32;
        }
        for (e, &edge) in lc.edge.iter().enumerate().take(2 * n) {
            if edge == OPEN {
                let (a, b) = ends(w, e);
                let (ra, rb) = (find(&mut parent, a as u32), find(&mut parent, b as u32));
                if ra != rb {
                    parent[ra as usize] = rb;
                }
            }
        }
        size.fill(0);
        out.fill(u32::MAX);
        for i in 0..n {
            let r = find(&mut parent, i as u32);
            size[r as usize] += 1;
            if size[r as usize] > k32 {
                return Err(Vec::new());
            }
        }
        // Components with a wall between them belong to different regions.
        apart.clear();
        for (e, &edge) in lc.edge.iter().enumerate().take(2 * n) {
            if edge == WALL {
                let (a, b) = ends(w, e);
                let (ra, rb) = (find(&mut parent, a as u32), find(&mut parent, b as u32));
                if ra == rb {
                    return Err(Vec::new());
                }
                apart.push(pair(ra, rb));
            }
        }
        apart.sort_unstable();
        apart.dedup();
        // Edges inside a component are open; between two that would be too big or are apart, walls.
        for e in 0..2 * n {
            if lc.edge[e] != UNKNOWN || !edge_exists(w, h, e) {
                continue;
            }
            let (a, b) = ends(w, e);
            let (ra, rb) = (find(&mut parent, a as u32), find(&mut parent, b as u32));
            if ra == rb {
                lc.assign(e, OPEN);
            } else if size[ra as usize] + size[rb as usize] > k32 || apart.binary_search(&pair(ra, rb)).is_ok() {
                lc.assign(e, WALL);
            } else {
                for (x, y) in [(ra, rb), (rb, ra)] {
                    let o = &mut out[x as usize];
                    *o = if *o == u32::MAX || *o == y { y } else { MANY };
                }
            }
        }
        // A component short of k cells must grow; with one neighbour to grow into, it joins it.
        for i in 0..n {
            if parent[i] as usize == i && size[i] < k32 && out[i] == u32::MAX {
                return Err(Vec::new());
            }
        }
        for e in 0..2 * n {
            if lc.edge[e] != UNKNOWN || !edge_exists(w, h, e) {
                continue;
            }
            let (a, b) = ends(w, e);
            let (ra, rb) = (find(&mut parent, a as u32), find(&mut parent, b as u32));
            if (size[ra as usize] < k32 && out[ra as usize] == rb)
                || (size[rb as usize] < k32 && out[rb as usize] == ra)
            {
                lc.assign(e, OPEN);
            }
        }
        if !lc.propagate() {
            return Err(Vec::new());
        }
        if lc.unknown != before {
            continue;
        }
        // Room to grow: a component short of k cells must reach k cells through
        // edges that are not walls; an exit it cannot do without is open.
        let mut area = Area::new(w, h, k32, &mut parent, &size);
        for (x, &sx) in size.iter().enumerate() {
            if area.root[x] as usize != x || sx >= k32 {
                continue;
            }
            if area.reach(x, usize::MAX, &lc.edge, &apart) < k32 {
                return Err(Vec::new());
            }
            for m in area.start[x]..area.start[x + 1] {
                let c = area.list[m as usize] as usize;
                for d in 0..4 {
                    if let (Some(e), Some(j)) = (side(w, h, c, d), nb(w, h, c, d))
                        && lc.edge[e] == UNKNOWN
                        && area.root[j] as usize != x
                        && area.reach(x, e, &lc.edge, &apart) < k32
                    {
                        lc.assign(e, OPEN);
                    }
                }
            }
        }
        if !lc.propagate() {
            return Err(Vec::new());
        }
        if lc.unknown != before {
            continue;
        }
        // Trials: an edge whose one state breaks the local constraints takes the other.
        // After the first pass, only edges within k cells of something decided since
        // the previous pass are tried again.
        pass += 1;
        if let Some(from) = checked {
            let r = k;
            for &entry in lc.trail.iter().skip(from) {
                let a = entry as usize / 2;
                let (ax, ay) = (a % w, a / w);
                for y in ay.saturating_sub(r)..=(ay + r + 1).min(h - 1) {
                    hot[y * w + ax.saturating_sub(r)..=y * w + (ax + r + 1).min(w - 1)].fill(pass);
                }
            }
        }
        let all = checked.is_none();
        checked = Some(lc.trail.len());
        for e in 0..2 * n {
            if lc.edge[e] != UNKNOWN || !edge_exists(w, h, e) || !(all || hot[e / 2] == pass) {
                continue;
            }
            for s in [WALL, OPEN] {
                if !lc.trial(e, s) {
                    if !(lc.assign(e, WALL + OPEN - s) && lc.propagate()) {
                        return Err(Vec::new());
                    }
                    break;
                }
            }
        }
        if lc.unknown == before {
            return Err(lc.edge);
        }
    }
}

fn pair(a: u32, b: u32) -> u64 {
    (a.min(b) as u64) << 32 | a.max(b) as u64
}

/// Components with their member lists, for bounded floods of where a component can grow.
struct Area {
    w: usize,
    h: usize,
    k: u32,
    root: Vec<u32>,
    size: Vec<u32>,
    start: Vec<u32>,
    list: Vec<u32>,
    stamp: Vec<u32>,
    tick: u32,
    queue: Vec<u32>,
}

impl Area {
    fn new(w: usize, h: usize, k: u32, parent: &mut [u32], size: &[u32]) -> Area {
        let n = w * h;
        let root: Vec<u32> = (0..n as u32).map(|i| find(parent, i)).collect();
        let mut start = vec![0u32; n + 1];
        for &r in &root {
            start[r as usize + 1] += 1;
        }
        for i in 0..n {
            start[i + 1] += start[i];
        }
        let mut fill = start.clone();
        let mut list = vec![0u32; n];
        for (i, &r) in root.iter().enumerate() {
            list[fill[r as usize] as usize] = i as u32;
            fill[r as usize] += 1;
        }
        Area { w, h, k, root, size: size.to_vec(), start, list, stamp: vec![0; n], tick: 0, queue: Vec::new() }
    }

    /// Cells component `x` could grow over without crossing `skip`, counted up to k.
    fn reach(&mut self, x: usize, skip: usize, edge: &[u8], apart: &[u64]) -> u32 {
        self.tick += 1;
        let t = self.tick;
        let s = self.size[x];
        self.stamp[x] = t;
        let mut count = s;
        self.queue.clear();
        self.queue.extend_from_slice(&self.list[self.start[x] as usize..self.start[x + 1] as usize]);
        let mut qi = 0;
        while qi < self.queue.len() {
            let c = self.queue[qi] as usize;
            qi += 1;
            for d in 0..4 {
                let (Some(e), Some(j)) = (side(self.w, self.h, c, d), nb(self.w, self.h, c, d)) else { continue };
                if e == skip || edge[e] == WALL {
                    continue;
                }
                let r = self.root[j] as usize;
                if self.stamp[r] == t {
                    continue;
                }
                self.stamp[r] = t;
                if self.size[r] + s > self.k || apart.binary_search(&pair(x as u32, r as u32)).is_ok() {
                    continue;
                }
                count += self.size[r];
                if count >= self.k {
                    return count;
                }
                self.queue.extend_from_slice(&self.list[self.start[r] as usize..self.start[r + 1] as usize]);
            }
        }
        count
    }
}

/// Whether the walls divide the grid into connected regions of `k` cells with no wall inside a region.
fn valid(w: usize, h: usize, k: usize, wall: impl Fn(usize) -> bool) -> bool {
    let n = w * h;
    let mut comp = vec![u32::MAX; n];
    let mut stack = Vec::new();
    for s in 0..n {
        if comp[s] != u32::MAX {
            continue;
        }
        comp[s] = s as u32;
        stack.push(s);
        let mut count = 0;
        while let Some(i) = stack.pop() {
            count += 1;
            for d in 0..4 {
                if let (Some(e), Some(j)) = (side(w, h, i, d), nb(w, h, i, d))
                    && !wall(e)
                    && comp[j] == u32::MAX
                {
                    comp[j] = s as u32;
                    stack.push(j);
                }
            }
        }
        if count != k {
            return false;
        }
    }
    (0..2 * n).all(|e| {
        if !edge_exists(w, h, e) || !wall(e) {
            return true;
        }
        let (a, b) = ends(w, e);
        comp[a] != comp[b]
    })
}

/// Per cell: bit 0 a border to the right, bit 1 below, bit 2 the number is shown.
fn describe(w: usize, h: usize, k: usize, reg: &[u32], shown: &[bool]) -> Vec<u8> {
    let mut out = Writer::new();
    out.var(w as u64);
    out.var(h as u64);
    out.var(k as u64);
    for i in 0..w * h {
        let mut b = (shown[i] as u8) << 2;
        for d in 0..2 {
            if nb(w, h, i, d).is_some_and(|j| reg[j] != reg[i]) {
                b |= 1 << d;
            }
        }
        out.u8(b);
    }
    out.0
}

fn parse(desc: &[u8]) -> Result<FiveGame, String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(2, MAX_SIDE)?;
    let h = r.range(2, MAX_SIDE + MAX_K)?;
    let k = r.range(2, MAX_K)?;
    let n = w * h;
    if !n.is_multiple_of(k) || n < 2 * k {
        return Err(corrupt());
    }
    let bytes = r.take(n)?;
    let mut sol = vec![UNKNOWN; 2 * n];
    for (i, &b) in bytes.iter().enumerate() {
        if b >> 3 != 0 {
            return Err(corrupt());
        }
        for d in 0..2 {
            if b >> d & 1 == 1 {
                if !edge_exists(w, h, 2 * i + d) {
                    return Err(corrupt());
                }
                sol[2 * i + d] = WALL;
            }
        }
    }
    if !valid(w, h, k, |e| sol[e] == WALL) {
        return Err(corrupt());
    }
    let mut clue = vec![NONE; n];
    for (i, &b) in bytes.iter().enumerate() {
        if b & 4 != 0 {
            clue[i] = (0..4).filter(|&d| side(w, h, i, d).is_none_or(|e| sol[e] == WALL)).count() as u8;
        }
    }
    let mut game = FiveGame {
        w,
        h,
        k,
        sol,
        clue,
        edge: vec![UNKNOWN; 2 * n],
        walls: vec![0; n],
        off: 0,
        won: false,
        batch: false,
        cursor: Cursor::new(w, h),
        stroke: NONE,
    };
    game.recount();
    Ok(game)
}

struct FiveGame {
    w: usize,
    h: usize,
    k: usize,
    /// The generator's division as edge states (walls only).
    sol: Vec<u8>,
    /// Shown number per cell, [`NONE`] for none.
    clue: Vec<u8>,
    /// Player's edge states: [`UNKNOWN`], [`WALL`] or [`OPEN`] (a "no wall" mark).
    edge: Vec<u8>,
    /// Borders around each cell, the outer edge included.
    walls: Vec<u8>,
    /// Numbered cells whose border count differs from the number.
    off: usize,
    won: bool,
    /// Several moves are being applied: whether they solve is looked at after the last.
    batch: bool,
    cursor: Cursor,
    /// What the current drag sets edges to, [`NONE`] outside a drag.
    stroke: u8,
}

enum FiveMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl FiveGame {
    fn recount(&mut self) {
        let (w, h) = (self.w, self.h);
        for i in 0..w * h {
            self.walls[i] = (0..4).filter(|&d| side(w, h, i, d).is_none_or(|e| self.edge[e] == WALL)).count() as u8;
        }
        self.off = (0..w * h).filter(|&i| self.clue[i] != NONE && self.clue[i] != self.walls[i]).count();
        self.refresh();
    }

    fn refresh(&mut self) {
        if self.batch {
            return;
        }
        self.won = self.off == 0 && valid(self.w, self.h, self.k, |e| self.edge[e] == WALL);
    }

    fn bump(&mut self, i: usize, up: bool) {
        let c = self.clue[i];
        let was = c != NONE && c != self.walls[i];
        if up {
            self.walls[i] += 1;
        } else {
            self.walls[i] -= 1;
        }
        let is = c != NONE && c != self.walls[i];
        self.off = self.off + is as usize - was as usize;
    }

    /// The inner edge nearest to a point, within about 0.3 of a cell.
    fn edge_at(&self, x: f32, y: f32) -> Option<usize> {
        if !(x >= 0.0 && y >= 0.0 && x < self.w as f32 && y < self.h as f32) {
            return None;
        }
        let (cx, cy) = (x as usize, y as usize);
        let (fx, fy) = (x - cx as f32, y - cy as f32);
        let (dx, dy) = (fx.min(1.0 - fx), fy.min(1.0 - fy));
        if dx.min(dy) > 0.3 {
            return None;
        }
        if dx <= dy {
            let lx = if fx < 0.5 { cx } else { cx + 1 };
            (lx >= 1 && lx < self.w).then(|| 2 * (cy * self.w + lx - 1))
        } else {
            let ly = if fy < 0.5 { cy } else { cy + 1 };
            (ly >= 1 && ly < self.h).then(|| 2 * ((ly - 1) * self.w + cx) + 1)
        }
    }

    /// A press at edge `e`: draw or take back a wall (left) or a "no wall"
    /// mark (right). A drag goes on with the same.
    fn click(&mut self, e: usize, button: Button) -> Act<FiveMove> {
        let s = match button {
            Button::Left => WALL,
            Button::Right => OPEN,
            Button::Middle => return Act::None,
        };
        self.stroke = if self.edge[e] == s { UNKNOWN } else { s };
        Act::Move(FiveMove::Set(e as u32, self.stroke))
    }
}

impl Rules for FiveGame {
    type Move = FiveMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &FiveMove) -> Option<String> {
        let FiveMove::Set(e, s) = *mv else { return None };
        let (a, b) = ends(self.w, e as usize);
        let what = match s {
            WALL => "wall",
            OPEN => "open",
            _ => "cleared",
        };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        Some(format!("{}-{} {what}", at(a), at(b)))
    }

    fn input(&mut self, input: &Input) -> Act<FiveMove> {
        match *input {
            Input::Down { x, y, button } => {
                let hidden = self.cursor.pointer(crate::game::cell_at(x, y, self.w, self.h));
                self.stroke = NONE;
                self.edge_at(x, y).map_or(Act::None, |e| self.click(e, button)).or_redraw(hidden)
            }
            // The pointer acts on edges, so the keys name one: Enter the side
            // right of the cursor's cell, X the side below, both with a wall.
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => {
                    let e = 2 * i + (button == Button::Right) as usize;
                    if !edge_exists(self.w, self.h, e) {
                        return Act::None;
                    }
                    let act = self.click(e, Button::Left);
                    self.stroke = NONE;
                    act
                }
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            Input::Drag { x, y, .. } if self.stroke != NONE => match self.edge_at(x, y) {
                Some(e) if self.edge[e] != self.stroke => Act::Move(FiveMove::Set(e as u32, self.stroke)),
                _ => Act::None,
            },
            Input::Up { .. } => {
                self.stroke = NONE;
                Act::None
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: FiveMove) -> FiveMove {
        match mv {
            FiveMove::Set(e, s) => {
                let ei = e as usize;
                let old = self.edge[ei];
                self.edge[ei] = s;
                if (old == WALL) != (s == WALL) {
                    let (a, b) = ends(self.w, ei);
                    self.bump(a, s == WALL);
                    self.bump(b, s == WALL);
                    self.refresh();
                }
                FiveMove::Set(e, old)
            }
            FiveMove::All(new) => {
                let old = std::mem::replace(&mut self.edge, new);
                self.recount();
                FiveMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.won
    }

    fn solve_move(&self) -> FiveMove {
        FiveMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<FiveMove>> {
        crate::game::cell_steps(
            &self.edge,
            |i, s| crate::game::mark(self.sol[i] == WALL, s, WALL, UNKNOWN),
            |i, v| FiveMove::Set(i as u32, v),
        )
    }

    fn batch(&mut self, on: bool) {
        self.batch = on;
        self.refresh();
    }

    fn status(&self) -> String {
        if self.won {
            "Solved".into()
        } else if self.off > 0 {
            format!("{} number{} off", self.off, if self.off == 1 { "" } else { "s" })
        } else {
            format!("All numbers met; not every region has {} cells yet", self.k)
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        let e = WALL_W / 2.0;
        if s > 1 {
            // One flat sample per stride: darker where the sampled cell has a border right or below.
            let shade = |i: usize| {
                if self.edge[2 * i] == WALL || self.edge[2 * i + 1] == WALL { t.ink_soft } else { t.cell }
            };
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let col = shade(y * w + x);
                    let start = x;
                    x += s;
                    while x < x1 && shade(y * w + x) == col {
                        x += s;
                    }
                    c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, col);
                }
            }
        } else {
            c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
            if v.scale >= 5.0 {
                for x in x0.max(1)..=x1.min(w - 1) {
                    c.line(x as f32, y0 as f32, x as f32, y1 as f32, 0.0, t.grid);
                }
                for y in y0.max(1)..=y1.min(h - 1) {
                    c.line(x0 as f32, y as f32, x1 as f32, y as f32, 0.0, t.grid);
                }
            }
            // Walls below cells, merged into runs.
            for y in y0..y1.min(h - 1) {
                let mut x = x0;
                while x < x1 {
                    if self.edge[2 * (y * w + x) + 1] != WALL {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < x1 && self.edge[2 * (y * w + x) + 1] == WALL {
                        x += 1;
                    }
                    let ly = (y + 1) as f32;
                    c.line(start as f32 - e, ly, x as f32 + e, ly, WALL_W, t.ink);
                }
            }
            // Walls right of cells.
            for x in x0..x1.min(w - 1) {
                let mut y = y0;
                while y < y1 {
                    if self.edge[2 * (y * w + x)] != WALL {
                        y += 1;
                        continue;
                    }
                    let start = y;
                    while y < y1 && self.edge[2 * (y * w + x)] == WALL {
                        y += 1;
                    }
                    let lx = (x + 1) as f32;
                    c.line(lx, start as f32 - e, lx, y as f32 + e, WALL_W, t.ink);
                }
            }
            if v.scale >= 8.0 {
                // "No wall" marks: a small cross on the edge.
                let r = 0.08;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = y * w + x;
                        for d in 0..2 {
                            if self.edge[2 * i + d] == OPEN {
                                let (mx, my) = if d == 0 {
                                    (x as f32 + 1.0, y as f32 + 0.5)
                                } else {
                                    (x as f32 + 0.5, y as f32 + 1.0)
                                };
                                c.line(mx - r, my - r, mx + r, my + r, 0.03, t.accent);
                                c.line(mx - r, my + r, mx + r, my - r, 0.03, t.accent);
                            }
                        }
                    }
                }
            }
            if v.scale >= 9.0 {
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = y * w + x;
                        let n = self.clue[i];
                        if n == NONE {
                            continue;
                        }
                        let col = match self.walls[i].cmp(&n) {
                            std::cmp::Ordering::Equal => t.ink_soft,
                            std::cmp::Ordering::Greater => t.err,
                            std::cmp::Ordering::Less => t.ink,
                        };
                        c.num(x as f32 + 0.5, y as f32 + 0.5, 0.6, col, n as u64);
                    }
                }
            }
        }
        let (fw, fh) = (w as f32, h as f32);
        c.line(-e, 0.0, fw + e, 0.0, WALL_W, t.ink);
        c.line(-e, fh, fw + e, fh, WALL_W, t.ink);
        c.line(0.0, -e, 0.0, fh + e, WALL_W, t.ink);
        c.line(fw, -e, fw, fh + e, WALL_W, t.ink);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;
    use std::collections::HashSet;

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "fivecells",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[
                ("w=5,h=5", 0xb20b5e936637d3d2),
                ("w=4,h=6,k=4", 0x84c215aaf54b0047),
                ("w=3,h=2000", 3898932277758476640),
            ],
            // A text over the cap and what is shown for it.
            &[("w=3,h=3", "w=3,h=5"), ("w=2,h=2,k=8", "w=2,h=8,k=8"), ("w=3,h=2000,k=7", "w=3,h=1995,k=7")],
        );
    }

    fn regions_ok(w: usize, h: usize, k: usize, reg: &[u32]) {
        let mut count = vec![0usize; w * h / k];
        for &r in reg {
            count[r as usize] += 1;
        }
        assert!(count.iter().all(|&c| c == k), "region sizes {count:?}");
        // Connected: the walls between different regions leave exactly n/k components.
        assert!(valid(w, h, k, |e| {
            let (a, b) = ends(w, e);
            reg[a] != reg[b]
        }));
    }

    #[test]
    fn partitions_are_connected_regions_of_k() {
        for (w, h, k) in [(5, 5, 5), (8, 6, 4), (7, 3, 3), (2, 10, 10), (13, 12, 2), (31, 20, 5), (9, 10, 9)] {
            for seed in 0..4 {
                let reg = partition(w, h, k, &mut Rng::new(seed)).reg;
                regions_ok(w, h, k, &reg);
            }
        }
    }

    #[test]
    fn partitions_are_mixed() {
        // Far from the starting strips: many regions are not straight runs.
        let (w, h, k) = (30, 20, 5);
        let reg = partition(w, h, k, &mut Rng::new(3)).reg;
        let mut rows = vec![HashSet::new(); w * h / k];
        for (i, &r) in reg.iter().enumerate() {
            rows[r as usize].insert(i / w);
        }
        let bent = rows.iter().filter(|s| s.len() > 1).count();
        assert!(bent * 2 > rows.len(), "{bent} of {} regions span rows", rows.len());
    }

    /// Count divisions that fit the shown numbers, up to `limit` (boards of at most 64 cells).
    pub(super) fn brute(w: usize, h: usize, k: usize, clue: &[u8], limit: usize) -> usize {
        fn ok_cell(w: usize, h: usize, i: usize, reg: &[u32], clue: &[u8]) -> bool {
            if clue[i] == NONE {
                return true;
            }
            let mut walls = 0;
            for d in 0..4 {
                match nb(w, h, i, d) {
                    None => walls += 1,
                    Some(j) if reg[j] == u32::MAX => return true,
                    Some(j) => walls += (reg[j] != reg[i]) as u8,
                }
            }
            walls == clue[i]
        }
        #[allow(clippy::too_many_arguments)]
        fn rec(w: usize, h: usize, k: usize, clue: &[u8], reg: &mut [u32], next: u32, found: &mut usize, limit: usize) {
            let Some(c) = reg.iter().position(|&r| r == u32::MAX) else {
                *found += 1;
                return;
            };
            let mut seen = HashSet::new();
            let mut stack = vec![1u64 << c];
            seen.insert(1u64 << c);
            let mut sets = Vec::new();
            while let Some(m) = stack.pop() {
                if m.count_ones() as usize == k {
                    sets.push(m);
                    continue;
                }
                for i in 0..w * h {
                    if m >> i & 1 == 0 {
                        continue;
                    }
                    for d in 0..4 {
                        if let Some(j) = nb(w, h, i, d)
                            && reg[j] == u32::MAX
                            && m >> j & 1 == 0
                            && seen.insert(m | 1 << j)
                        {
                            stack.push(m | 1 << j);
                        }
                    }
                }
            }
            for m in sets {
                let cells: Vec<usize> = (0..w * h).filter(|&i| m >> i & 1 == 1).collect();
                for &i in &cells {
                    reg[i] = next;
                }
                let fine = cells.iter().all(|&i| {
                    ok_cell(w, h, i, reg, clue)
                        && (0..4).all(|d| nb(w, h, i, d).is_none_or(|j| ok_cell(w, h, j, reg, clue)))
                });
                if fine {
                    rec(w, h, k, clue, reg, next + 1, found, limit);
                }
                for &i in &cells {
                    reg[i] = u32::MAX;
                }
                if *found >= limit {
                    return;
                }
            }
        }
        let mut reg = vec![u32::MAX; w * h];
        let mut found = 0;
        rec(w, h, k, clue, &mut reg, 0, &mut found, limit);
        found
    }

    #[test]
    fn small_boards_have_one_solution_by_brute_force() {
        for (w, h, k) in [(5, 5, 5), (4, 4, 4), (4, 3, 3), (6, 4, 4), (6, 5, 3), (5, 4, 10)] {
            for seed in 0..4 {
                let (reg, shown) = build(w, h, k, &mut Rng::new(seed * 7 + k as u64));
                regions_ok(w, h, k, &reg);
                let num = numbers(w, h, &reg);
                let clue: Vec<u8> = (0..w * h).map(|i| if shown[i] { num[i] } else { NONE }).collect();
                let edges = solve(w, h, k, &clue).expect("solver finishes");
                for e in (0..2 * w * h).filter(|&e| edge_exists(w, h, e)) {
                    let (a, b) = ends(w, e);
                    assert_eq!(edges[e] == WALL, reg[a] != reg[b], "solver disagrees with the division");
                }
                assert_eq!(brute(w, h, k, &clue, 2), 1, "{w}x{h} k{k} seed {seed}");
            }
        }
    }

    #[test]
    fn numbers_are_pruned() {
        let (w, h, k) = (10, 8, 5);
        let (_, shown) = build(w, h, k, &mut Rng::new(1));
        let given = shown.iter().filter(|&&s| s).count();
        assert!(given < w * h * 3 / 4, "{given} numbers shown");
    }

    fn click(game: &mut dyn Game, x: f32, y: f32, button: Button) {
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn clicking_the_solution_walls_wins() {
        for params in ["w=5,h=5,k=5", "w=8,h=6,k=4", "w=30,h=20,k=5", "w=7,h=7,k=3"] {
            let desc = crate::generate("fivecells", params, "click").unwrap();
            let mut game = crate::load("fivecells", &desc).unwrap();
            let mut r = Reader::new(&desc);
            let (w, h) = (r.var().unwrap() as usize, r.var().unwrap() as usize);
            r.var().unwrap();
            let bytes = r.take(w * h).unwrap().to_vec();
            // A wrong mark and a wrong wall first, then taken back.
            click(&mut *game, 1.0, 0.5, Button::Right);
            click(&mut *game, 1.0, 0.5, Button::Right);
            let mut todo = Vec::new();
            for (i, &b) in bytes.iter().enumerate() {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                if b & 1 != 0 {
                    todo.push((x + 1.0, y + 0.5));
                }
                if b & 2 != 0 {
                    todo.push((x + 0.5, y + 1.0));
                }
            }
            let last = todo.len() - 1;
            for (j, &(x, y)) in todo.iter().enumerate() {
                assert!(!game.solved(), "{params}: solved early");
                click(&mut *game, x, y, Button::Left);
                if j == last {
                    assert!(game.solved(), "{params}: not solved: {}", game.status());
                }
            }
            // An extra wall inside a region breaks it, removing it restores the win.
            let (x, y) = bytes
                .iter()
                .enumerate()
                .find(|&(i, &b)| b & 1 == 0 && i % w + 1 < w)
                .map(|(i, _)| ((i % w) as f32 + 1.0, (i / w) as f32 + 0.5))
                .unwrap();
            click(&mut *game, x, y, Button::Left);
            assert!(!game.solved());
            click(&mut *game, x, y, Button::Left);
            assert!(game.solved());
            assert!(game.undo() && !game.solved());
            assert!(game.redo() && game.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("fivecells", "", "keys").unwrap();
        let mut game = crate::load("fivecells", &desc).unwrap();
        let mut r = Reader::new(&desc);
        let (w, h) = (r.var().unwrap() as usize, r.var().unwrap() as usize);
        r.var().unwrap();
        let bytes = r.take(w * h).unwrap().to_vec();
        assert!(game.input(&Input::Key(key::ENTER)) && !game.can_undo());
        let mut at = 0;
        for (i, &b) in bytes.iter().enumerate() {
            for (bit, code) in [(1, key::ENTER), (2, 'x' as u32)] {
                if b & bit != 0 {
                    assert!(!game.solved());
                    press_at(game.as_mut(), w, &mut at, i, code);
                }
            }
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn drag_draws_a_run_of_walls() {
        let desc = crate::generate("fivecells", "w=10,h=8,k=5", "drag").unwrap();
        let mut game = crate::load("fivecells", &desc).unwrap();
        game.input(&Input::Down { x: 0.5, y: 1.0, button: Button::Left });
        for x in 1..6 {
            game.input(&Input::Drag { x: x as f32 + 0.5, y: 1.02, button: Button::Left });
        }
        game.input(&Input::Up { x: 5.5, y: 1.0, button: Button::Left });
        let mut canvas = Canvas::default();
        game.draw(&View { x0: 0.0, y0: 0.0, x1: 10.0, y1: 8.0, scale: 30.0 }, &Theme::LIGHT, &mut canvas);
        assert!(game.undo() && !game.can_undo(), "one stroke, one undo");
    }

    #[test]
    fn huge_board_generates() {
        let start = std::time::Instant::now();
        let mut rng = Rng::new(9);
        let (w, h, k) = (500, 350, 5);
        let (reg, shown) = build(w, h, k, &mut rng);
        regions_ok(w, h, k, &reg);
        let given = shown.iter().filter(|&&s| s).count();
        assert!(given * 100 >= w * h * (KEEP_PERCENT - 2) && given * 100 <= w * h * (KEEP_PERCENT + 2));
        println!("500x350 in {:.2?}", start.elapsed());
    }
}
