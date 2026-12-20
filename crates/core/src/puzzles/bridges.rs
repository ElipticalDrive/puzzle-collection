//! Hashiwokakero: join numbered islands with bridges.
//!
//! Islands sit on a grid. Two islands that see each other along a row or a
//! column with no island between them form a *link*; a link carries 0 to
//! `max` bridges. A bridge never crosses another and every island ends up
//! with exactly as many bridge ends as its number, all in one network. Any
//! network that obeys the rules wins. With the setting `unique` on, the
//! generator's network is the only one (`Prover`); with it off, boards up to
//! `UNIQUE_LIMIT` islands are tuned towards that, without a promise.
//!
//! The links are derived from the island cells when a game loads, together
//! with two lookups from a cell to the horizontal and the vertical link
//! that runs under it, so that crossings are found in time proportional to
//! the length of the link being changed. The game input refuses a bridge
//! that would cross, so crossings never exist and need no counter. The
//! number of islands whose count is off is kept up to date by every move;
//! only when it is zero is a flood fill needed to test connectivity.
//!
//! Generation grows the network from one island, so all numbers come from a
//! real solution. No two islands are ever side neighbours, so every link has
//! at least one cell under it.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer, key,
};

pub struct Bridges;

const MAX_SIDE: usize = 2000;
const NONE: u32 = u32::MAX;
/// Up to this many islands, with unique off, the generator looks for a
/// network with one solution.
const UNIQUE_LIMIT: usize = 250;
/// Networks drawn while looking for a provably unique one.
const TRIES: usize = 40;
/// Growths of a small board of which the one with most islands is used.
const DRAWS: usize = 8;
/// The solver is asked for a proof once deduction leaves this few links open.
const SEARCH_OPEN: usize = 8;
/// Search nodes the solver may spend on one network.
const NODE_BUDGET: i32 = 3000;
/// Below this many pixels per cell the board is drawn as flat samples.
const DETAIL_SCALE: f32 = 5.0;
/// Longest bridge the generator grows in one step.
const MAX_STEP: usize = 10;

/// Largest group of joined islands the `Prover` looks around.
const GROUP: usize = 32;
/// Passes over the stuck links before a `Prover` gives a network up.
const PASSES: usize = 200;
/// Networks grown for a board with one solution before giving up.
const UNIQUE_TRIES: usize = 400;

static OFF_ON: [&str; 2] = ["off", "on"];

static SPEC: [ParamSpec; 5] = [
    ParamSpec::int("w", "Width", 4, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 4, MAX_SIDE as i64, 7),
    ParamSpec::int("max", "Bridges per link", 1, 4, 2),
    ParamSpec::int("islands", "Islands (% of cells, up to)", 10, 40, 25),
    ParamSpec::choice("unique", "Unique solution", &OFF_ON, 0).added(),
];

impl Puzzle for Bridges {
    fn id(&self) -> &'static str {
        "bridges"
    }
    fn name(&self) -> &'static str {
        "Hashiwokakero"
    }
    fn blurb(&self) -> &'static str {
        "Connect the numbered islands with bridges so every island has its number of bridges and all are joined."
    }
    fn help(&self) -> &'static str {
        "Left-click between two islands that face each other (or drag from one to the other) to add a bridge; \
         after the most allowed it wraps to none. Right-click removes one. Bridges may not cross, so a click \
         that would cross does nothing. \
         Keys: the arrows move a frame; on an island W, A, S, D do a left click on the bridge going up, left, \
         down or right, Enter does as D and X as S. Each island needs exactly its number of bridges and all islands must \
         form one network. Any such network wins. With unique solution on, the board is proved to have exactly \
         one solution, at every size. With it off, small boards usually have one, but that is not promised. \
         The islands \
         setting is an upper limit: boards reach about 31% of the cells at most, small ones sometimes a little \
         less. Islands turn \
         green when their number is met and red when it is exceeded."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("7x7", "w=7,h=7,max=2,islands=25,unique=on"),
            ("10x10", "w=10,h=10,max=2,islands=25,unique=on"),
            ("15x15", "w=15,h=15,max=2,islands=25,unique=on"),
            ("25x25", "w=25,h=25,max=2,islands=25,unique=on"),
            ("50x40", "w=50,h=40,max=2,islands=25,unique=on"),
            ("300x200", "w=300,h=200,max=2,islands=25,unique=on"),
            ("1500x1000", "w=1500,h=1000,max=2,islands=25,unique=on"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, max) = (p.usize("w"), p.usize("h"), p.usize("max"));
        let target = (w * h * p.usize("islands") / 100).max(2);
        let unique = p.get("unique") == 1;
        let proving = !unique && target <= UNIQUE_LIMIT;
        let tries = match () {
            _ if unique => UNIQUE_TRIES,
            _ if proving => TRIES,
            _ => 1,
        };
        // A small board saturates at varying numbers of islands: take the
        // fullest of a few.
        let draws = if target <= UNIQUE_LIMIT { DRAWS } else { 1 };
        let mut best: Option<(Layout, Vec<u8>)> = None;
        for _ in 0..tries {
            let (mut cells, mut edges) = spread(w, h, max, target, rng);
            for _ in 1..draws {
                if cells.len() >= target {
                    break;
                }
                let next = spread(w, h, max, target, rng);
                if next.0.len() > cells.len() {
                    (cells, edges) = next;
                }
            }
            if cells.len() < 2 {
                continue;
            }
            let (lay, mut sol) = Layout::with_solution(w, h, max, cells, &edges);
            let found = match () {
                _ if unique => Prover::new(&lay, &mut sol).mend(rng),
                _ => !proving || tune(&lay, &mut sol, rng),
            };
            if found {
                best = Some((lay, sol));
                break;
            }
            if !unique && best.is_none() {
                best = Some((lay, sol));
            }
        }
        let (lay, sol) = best.ok_or("could not grow a network")?;
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(max as u64);
        out.var(lay.cells.len() as u64);
        let mut prev = 0u32;
        for (k, &c) in lay.cells.iter().enumerate() {
            out.var(if k == 0 { c as u64 } else { (c - prev) as u64 });
            prev = c;
        }
        out.bytes(&sol);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(4, MAX_SIDE)?;
        let h = r.range(4, MAX_SIDE)?;
        let max = r.range(1, 4)?;
        let n = r.range(2, w * h)?;
        let mut cells = Vec::with_capacity(n);
        let mut prev = 0usize;
        for k in 0..n {
            let c = if k == 0 { r.range(0, w * h - 1)? } else { prev + r.range(1, w * h)? };
            if c >= w * h {
                return Err("puzzle description is corrupt".into());
            }
            cells.push(c as u32);
            prev = c;
        }
        let lay = Layout::build(w, h, max, cells);
        let sol = r.take(lay.links.len())?.to_vec();
        if sol.iter().any(|&k| k as usize > max) {
            return Err("puzzle description is corrupt".into());
        }
        Ok(Session::boxed(BridgesGame::new(lay, sol)))
    }
}

/// The islands, the links between them and the cell lookups.
struct Layout {
    w: usize,
    h: usize,
    max: usize,
    /// Island cells, increasing.
    cells: Vec<u32>,
    island_at: Vec<u32>,
    links: Vec<Link>,
    /// Per island the link in each direction (0 right, 1 down, 2 left, 3 up).
    nb: Vec<[u32; 4]>,
    /// Per cell the horizontal / vertical link running under it.
    hl: Vec<u32>,
    vl: Vec<u32>,
}

struct Link {
    a: u32,
    b: u32,
    horiz: bool,
}

impl Layout {
    fn build(w: usize, h: usize, max: usize, cells: Vec<u32>) -> Layout {
        let n = w * h;
        let mut island_at = vec![NONE; n];
        for (i, &c) in cells.iter().enumerate() {
            island_at[c as usize] = i as u32;
        }
        let mut lay = Layout {
            w,
            h,
            max,
            nb: vec![[NONE; 4]; cells.len()],
            cells,
            island_at,
            links: Vec::new(),
            hl: vec![NONE; n],
            vl: vec![NONE; n],
        };
        for i in 0..lay.cells.len() {
            let c = lay.cells[i] as usize;
            let (x, y) = (c % w, c / w);
            // Right, then down: the first island met.
            let mut k = c + 1;
            while k < c - x + w && lay.island_at[k] == NONE {
                k += 1;
            }
            if k < c - x + w {
                lay.add_link(i, lay.island_at[k] as usize, true, c + 1, k, 1);
            }
            let mut k = c + w;
            while k < n && lay.island_at[k] == NONE {
                k += w;
            }
            if k < n {
                lay.add_link(i, lay.island_at[k] as usize, false, c + w, k, w);
            }
            let _ = y;
        }
        lay
    }

    fn add_link(&mut self, a: usize, b: usize, horiz: bool, from: usize, to: usize, step: usize) {
        let id = self.links.len() as u32;
        self.links.push(Link { a: a as u32, b: b as u32, horiz });
        let (da, db) = if horiz { (0, 2) } else { (1, 3) };
        self.nb[a][da] = id;
        self.nb[b][db] = id;
        let mut k = from;
        while k < to {
            if horiz {
                self.hl[k] = id;
            } else {
                self.vl[k] = id;
            }
            k += step;
        }
    }

    /// Cells strictly between the ends of a link, as (first, step, count).
    fn between(&self, l: usize) -> (usize, usize, usize) {
        let lk = &self.links[l];
        let (a, b) = (self.cells[lk.a as usize] as usize, self.cells[lk.b as usize] as usize);
        if lk.horiz { (a + 1, 1, b - a - 1) } else { (a + self.w, self.w, (b - a) / self.w - 1) }
    }

    /// Builds the layout of grown islands, and the per-link bridge counts
    /// from the edges (cell, cell, count) the generator made.
    fn with_solution(
        w: usize,
        h: usize,
        max: usize,
        mut cells: Vec<u32>,
        edges: &[(u32, u32, u8)],
    ) -> (Layout, Vec<u8>) {
        cells.sort_unstable();
        let lay = Layout::build(w, h, max, cells);
        let mut sol = vec![0u8; lay.links.len()];
        for &(a, b, k) in edges {
            let (a, b) = (a.min(b), a.max(b));
            let dir = if a as usize / w == b as usize / w { 0 } else { 1 };
            let l = lay.nb[lay.island_at[a as usize] as usize][dir];
            sol[l as usize] = k;
        }
        (lay, sol)
    }
}

fn neighbour(w: usize, h: usize, i: usize, d: usize) -> Option<usize> {
    let (x, y) = (i % w, i / w);
    match d {
        0 => (x + 1 < w).then(|| i + 1),
        1 => (y + 1 < h).then(|| i + w),
        2 => (x > 0).then(|| i - 1),
        _ => (y > 0).then(|| i - w),
    }
}

/// Grows a network, filling the whole board: islands
/// sprout from islands that still have room until none has, and then ends of
/// branches and straight-through islands are taken away again, all over the
/// board, down to `target`. Stopping the growth at the target would leave the
/// parts not yet reached empty. Short bridges pack tighter, so dense boards
/// get shorter ones; about 31% of the cells is as dense as this gets.
/// Returns the island cells and the bridges.
fn spread(w: usize, h: usize, max: usize, target: usize, rng: &mut Rng) -> (Vec<u32>, Vec<(u32, u32, u8)>) {
    let step = match target * 100 / (w * h) {
        0..=21 => MAX_STEP,
        22..=25 => 5,
        26..=27 => 4,
        _ => 3,
    };
    // 0 free, 1 island, 2 horizontal bridge, 3 vertical bridge.
    let mut occ = vec![0u8; w * h];
    let mut cells = vec![rng.below(w * h) as u32];
    occ[cells[0] as usize] = 1;
    // Per island and direction: the island its bridge leads to, and how many.
    let mut nb = vec![[NONE; 4]];
    let mut cnt = vec![[0u8; 4]];
    let mut open = vec![0u32];
    while !open.is_empty() {
        let at = rng.below(open.len());
        let i = open[at] as usize;
        let c = cells[i] as usize;
        // The directions with room, each with the lengths that fit as bits.
        let mut room = [(0usize, 0u32); 4];
        let mut n = 0;
        for d in 0..4 {
            let (mut cur, mut fit) = (c, 0u32);
            for dist in 1..=step {
                let Some(nx) = neighbour(w, h, cur, d).filter(|&q| occ[q] == 0) else { break };
                cur = nx;
                let back = (d + 2) % 4;
                let touches = (0..4).any(|e| e != back && neighbour(w, h, cur, e).is_some_and(|q| occ[q] == 1));
                if dist >= 2 && !touches {
                    fit |= 1 << dist;
                }
            }
            if fit != 0 {
                room[n] = (d, fit);
                n += 1;
            }
        }
        if n == 0 {
            open.swap_remove(at);
            continue;
        }
        let (d, mut fit) = room[rng.below(n)];
        for _ in 0..rng.below(fit.count_ones() as usize) {
            fit &= fit - 1;
        }
        let mut p = c;
        for _ in 1..fit.trailing_zeros() {
            p = neighbour(w, h, p, d).unwrap();
            occ[p] = 2 + (d % 2) as u8;
        }
        p = neighbour(w, h, p, d).unwrap();
        occ[p] = 1;
        let (j, back, k) = (cells.len(), (d + 2) % 4, (rng.below(max) + 1) as u8);
        cells.push(p as u32);
        nb.push([NONE; 4]);
        cnt.push([0; 4]);
        (nb[i][d], cnt[i][d]) = (j as u32, k);
        (nb[j][back], cnt[j][back]) = (i as u32, k);
        open.push(j as u32);
    }

    // Thin out. The network is a tree here, so there is always a branch end.
    let mut left: Vec<u32> = (0..cells.len() as u32).collect();
    while left.len() > target {
        let at = rng.below(left.len());
        let i = left[at] as usize;
        let c = cells[i] as usize;
        let mut dirs = (0..4).filter(|&d| nb[i][d] != NONE);
        let (Some(d), e) = (dirs.next(), dirs.next()) else { continue };
        if dirs.next().is_some() || e.is_some_and(|e| e != (d + 2) % 4) {
            continue;
        }
        let a = nb[i][d] as usize;
        if let Some(e) = e {
            // Straight through: the two bridges become one.
            let b = nb[i][e] as usize;
            let k = cnt[i][d].min(cnt[i][e]);
            (nb[a][e], cnt[a][e]) = (b as u32, k);
            (nb[b][d], cnt[b][d]) = (a as u32, k);
            occ[c] = 2 + (d % 2) as u8;
        } else {
            nb[a][(d + 2) % 4] = NONE;
            let mut p = c;
            while p != cells[a] as usize {
                occ[p] = 0;
                p = neighbour(w, h, p, d).unwrap();
            }
        }
        left.swap_remove(at);
    }

    // Close some loops between islands that face each other.
    left.sort_unstable();
    let mut edges = Vec::new();
    for &i in &left {
        let i = i as usize;
        for (d, &to) in nb[i].iter().enumerate().take(2) {
            if to != NONE || rng.below(4) != 0 {
                continue;
            }
            let (mut cur, mut free) = (cells[i] as usize, 0);
            while let Some(nx) = neighbour(w, h, cur, d).filter(|&q| occ[q] == 0 && free < 12) {
                cur = nx;
                free += 1;
            }
            let Some(other) = neighbour(w, h, cur, d).filter(|&q| occ[q] == 1 && free >= 1) else { continue };
            let mut p = cells[i] as usize;
            for _ in 0..free {
                p = neighbour(w, h, p, d).unwrap();
                occ[p] = 2 + d as u8;
            }
            edges.push((cells[i], other as u32, (rng.below(max) + 1) as u8));
        }
    }
    for &i in &left {
        let i = i as usize;
        for (&to, &k) in nb[i].iter().zip(&cnt[i]).take(2) {
            if to != NONE {
                edges.push((cells[i], cells[to as usize], k));
            }
        }
    }
    (left.iter().map(|&i| cells[i as usize]).collect(), edges)
}

/// Changes bridge counts of a network, islands staying where they are, until
/// its numbers are proved to have one solution. A change picks a link that
/// deduction cannot settle, gives it another count and is kept when no more
/// links are left open than before. False when that leads nowhere.
fn tune(lay: &Layout, sol: &mut [u8], rng: &mut Rng) -> bool {
    let mut solver = Solver::new(lay, sol);
    let mut open = solver.open_links();
    if open.len() <= SEARCH_OPEN && solver.proves_unique() {
        return true;
    }
    for _ in 0..40 + lay.cells.len() * 2 {
        if open.is_empty() {
            return false;
        }
        let l = open[rng.below(open.len())];
        let old = sol[l];
        let new = (old as usize + 1 + rng.below(lay.max)) % (lay.max + 1);
        let new = new as u8;
        if old == 0 && solver.cross[l].iter().any(|&c| sol[c as usize] > 0) {
            continue;
        }
        sol[l] = new;
        if new == 0 && !joined(lay, sol) {
            sol[l] = old;
            continue;
        }
        solver.add(l, new as i32 - old as i32);
        let next = solver.open_links();
        if next.len() > open.len() {
            sol[l] = old;
            solver.add(l, old as i32 - new as i32);
            continue;
        }
        open = next;
        if open.len() <= SEARCH_OPEN && solver.proves_unique() {
            return true;
        }
    }
    false
}

/// Whether the bridges join all islands.
fn joined(lay: &Layout, cnt: &[u8]) -> bool {
    let mut seen = vec![false; lay.cells.len()];
    let mut stack = vec![0usize];
    seen[0] = true;
    let mut met = 1;
    while let Some(i) = stack.pop() {
        for &l in &lay.nb[i] {
            if l == NONE || cnt[l as usize] == 0 {
                continue;
            }
            let lk = &lay.links[l as usize];
            let j = if lk.a as usize == i { lk.b } else { lk.a } as usize;
            if !seen[j] {
                seen[j] = true;
                met += 1;
                stack.push(j);
            }
        }
    }
    met == seen.len()
}

// ---------------------------------------------------------------- solver

/// Deduces bridge counts per link from ranges, like a player would, with a
/// bounded search on top.
struct Solver<'a> {
    lay: &'a Layout,
    num: Vec<i32>,
    cross: Vec<Vec<u32>>,
}

impl<'a> Solver<'a> {
    fn new(lay: &'a Layout, sol: &[u8]) -> Self {
        let mut num = vec![0i32; lay.cells.len()];
        for (l, lk) in lay.links.iter().enumerate() {
            num[lk.a as usize] += sol[l] as i32;
            num[lk.b as usize] += sol[l] as i32;
        }
        let mut cross = vec![Vec::new(); lay.links.len()];
        for (l, lk) in lay.links.iter().enumerate() {
            if !lk.horiz {
                continue;
            }
            let (first, step, count) = lay.between(l);
            for k in 0..count {
                let v = lay.vl[first + k * step];
                if v != NONE {
                    cross[l].push(v);
                    cross[v as usize].push(l as u32);
                }
            }
        }
        Solver { lay, num, cross }
    }

    /// Changes the bridge count of a link in the numbers.
    fn add(&mut self, l: usize, by: i32) {
        let lk = &self.lay.links[l];
        self.num[lk.a as usize] += by;
        self.num[lk.b as usize] += by;
    }

    /// The links whose count deduction alone does not settle.
    fn open_links(&self) -> Vec<usize> {
        let m = self.lay.links.len();
        let mut lo = vec![0u8; m];
        let mut hi = vec![self.lay.max as u8; m];
        self.propagate(&mut lo, &mut hi);
        (0..m).filter(|&l| hi[l] > lo[l]).collect()
    }

    /// True when exactly one network satisfies the numbers, and the solver
    /// found that out within its budget.
    fn proves_unique(&self) -> bool {
        let m = self.lay.links.len();
        let lo = vec![0u8; m];
        let hi = vec![self.lay.max as u8; m];
        let (mut budget, mut found) = (NODE_BUDGET, 0);
        let complete = self.search(lo, hi, &mut budget, &mut found, 0);
        complete && found == 1
    }

    /// Counts solutions (up to two). False when the budget ran out.
    fn search(&self, mut lo: Vec<u8>, mut hi: Vec<u8>, budget: &mut i32, found: &mut u32, depth: usize) -> bool {
        *budget -= 1;
        if *budget < 0 || depth > 60 {
            return false;
        }
        if !self.propagate(&mut lo, &mut hi) {
            return true;
        }
        let Some(l) = (0..lo.len()).filter(|&l| hi[l] > lo[l]).min_by_key(|&l| hi[l] - lo[l]) else {
            *found += 1;
            return true;
        };
        for v in lo[l]..=hi[l] {
            let (mut lo2, mut hi2) = (lo.clone(), hi.clone());
            lo2[l] = v;
            hi2[l] = v;
            if !self.search(lo2, hi2, budget, found, depth + 1) {
                return false;
            }
            if *found >= 2 {
                return true;
            }
        }
        true
    }

    /// Tightens the ranges to a fixed point. False on a contradiction.
    fn propagate(&self, lo: &mut [u8], hi: &mut [u8]) -> bool {
        let lay = self.lay;
        let n = lay.cells.len();
        loop {
            let mut changed = false;
            // An island's number against what its links can still give.
            for i in 0..n {
                let (mut slo, mut shi) = (0i32, 0i32);
                for &l in &lay.nb[i] {
                    if l != NONE {
                        slo += lo[l as usize] as i32;
                        shi += hi[l as usize] as i32;
                    }
                }
                let num = self.num[i];
                if slo > num || shi < num {
                    return false;
                }
                for &l in &lay.nb[i] {
                    if l == NONE {
                        continue;
                    }
                    let l = l as usize;
                    let nlo = (num - (shi - hi[l] as i32)).max(lo[l] as i32);
                    let nhi = (num - (slo - lo[l] as i32)).min(hi[l] as i32);
                    if nlo > nhi {
                        return false;
                    }
                    if nlo != lo[l] as i32 || nhi != hi[l] as i32 {
                        lo[l] = nlo as u8;
                        hi[l] = nhi as u8;
                        changed = true;
                        let _ = (slo, shi);
                        break;
                    }
                }
            }
            // A bridge excludes everything that would cross it.
            for l in 0..lo.len() {
                if lo[l] > 0 {
                    for &c in &self.cross[l] {
                        let c = c as usize;
                        if lo[c] > 0 {
                            return false;
                        }
                        if hi[c] > 0 {
                            hi[c] = 0;
                            changed = true;
                        }
                    }
                }
            }
            // Never close off a group that is not everything.
            let mut parent: Vec<u32> = (0..n as u32).collect();
            fn find(p: &mut [u32], mut x: u32) -> u32 {
                while p[x as usize] != x {
                    p[x as usize] = p[p[x as usize] as usize];
                    x = p[x as usize];
                }
                x
            }
            for (l, lk) in lay.links.iter().enumerate() {
                if lo[l] > 0 {
                    let (ra, rb) = (find(&mut parent, lk.a), find(&mut parent, lk.b));
                    if ra != rb {
                        parent[ra as usize] = rb;
                    }
                }
            }
            let mut need = vec![0i32; n];
            let mut size = vec![0usize; n];
            for (i, &num) in self.num.iter().enumerate().take(n) {
                let r = find(&mut parent, i as u32) as usize;
                size[r] += 1;
                need[r] += num;
            }
            for (l, lk) in lay.links.iter().enumerate() {
                if lo[l] > 0 {
                    let r = find(&mut parent, lk.a) as usize;
                    need[r] -= 2 * lo[l] as i32;
                }
            }
            for r in 0..n {
                if size[r] > 0 && size[r] < n && parent[r] as usize == r && need[r] == 0 {
                    return false;
                }
            }
            for (l, lk) in lay.links.iter().enumerate() {
                if hi[l] > lo[l] {
                    let (ra, rb) = (find(&mut parent, lk.a) as usize, find(&mut parent, lk.b) as usize);
                    let (rest, merged) = if ra == rb {
                        (need[ra] - 2, size[ra])
                    } else {
                        (need[ra] + need[rb] - 2, size[ra] + size[rb])
                    };
                    if rest == 0 && merged < n {
                        hi[l] = lo[l];
                        changed = true;
                    }
                }
            }
            if !changed {
                return true;
            }
        }
    }
}

// ---------------------------------------------------------------- prover

/// Settles bridge counts by the rules a player uses, one place at a time, and
/// changes the network where that gets stuck until nothing is left open. It
/// never guesses, so a network it settles from nothing has no other solution.
/// The range of every link always holds the network's own count.
struct Prover<'a> {
    s: Solver<'a>,
    sol: &'a mut [u8],
    lo: Vec<u8>,
    hi: Vec<u8>,
    /// Links whose range is more than one count.
    open: usize,
    /// Islands to look at again.
    queue: Vec<u32>,
    queued: Vec<bool>,
    /// Ranges as they were, while a change is on trial.
    journal: Vec<(u32, u8, u8)>,
    /// Per island the last group walk that met it.
    seen: Vec<u64>,
    walk: u64,
}

impl<'a> Prover<'a> {
    fn new(lay: &'a Layout, sol: &'a mut [u8]) -> Self {
        let (n, m) = (lay.cells.len(), lay.links.len());
        Prover {
            s: Solver::new(lay, sol),
            sol,
            lo: vec![0; m],
            hi: vec![lay.max as u8; m],
            open: m,
            queue: Vec::new(),
            queued: vec![false; n],
            journal: Vec::new(),
            seen: vec![0; n],
            walk: 0,
        }
    }

    /// The island at the other end of a link.
    fn across(&self, l: usize, i: usize) -> usize {
        let lk = &self.s.lay.links[l];
        if lk.a as usize == i { lk.b as usize } else { lk.a as usize }
    }

    fn push(&mut self, i: usize) {
        if !self.queued[i] {
            self.queued[i] = true;
            self.queue.push(i as u32);
        }
    }

    fn push_ends(&mut self, l: usize) {
        let lk = &self.s.lay.links[l];
        let (a, b) = (lk.a as usize, lk.b as usize);
        self.push(a);
        self.push(b);
    }

    fn put(&mut self, l: usize, lo: u8, hi: u8) {
        self.open = self.open + usize::from(hi > lo) - usize::from(self.hi[l] > self.lo[l]);
        (self.lo[l], self.hi[l]) = (lo, hi);
    }

    /// Narrows the range of a link to what lies within `lo..=hi`.
    fn narrow(&mut self, l: usize, lo: i32, hi: i32) {
        let lo = lo.max(self.lo[l] as i32) as u8;
        let hi = hi.min(self.hi[l] as i32) as u8;
        if lo == self.lo[l] && hi == self.hi[l] {
            return;
        }
        debug_assert!(lo <= self.sol[l] && self.sol[l] <= hi);
        self.journal.push((l as u32, self.lo[l], self.hi[l]));
        let first = self.lo[l] == 0 && lo > 0;
        self.put(l, lo, hi);
        self.push_ends(l);
        if first {
            for k in 0..self.s.cross[l].len() {
                self.narrow(self.s.cross[l][k] as usize, 0, 0);
            }
        }
    }

    /// The islands joined to `i` by settled bridges and the ends they still
    /// lack; `None` for more than `GROUP` islands.
    fn group(&mut self, i: usize) -> Option<([u32; GROUP], usize, i32)> {
        let lay = self.s.lay;
        self.walk += 1;
        let mut members = [0u32; GROUP];
        members[0] = i as u32;
        self.seen[i] = self.walk;
        let (mut len, mut at, mut need) = (1, 0, 0);
        while at < len {
            let j = members[at] as usize;
            at += 1;
            need += self.s.num[j];
            for &l in &lay.nb[j] {
                if l == NONE || self.lo[l as usize] == 0 {
                    continue;
                }
                need -= self.lo[l as usize] as i32;
                let k = self.across(l as usize, j);
                if self.seen[k] != self.walk {
                    if len == GROUP {
                        return None;
                    }
                    self.seen[k] = self.walk;
                    members[len] = k as u32;
                    len += 1;
                }
            }
        }
        Some((members, len, need))
    }

    fn look(&mut self, i: usize) {
        let lay = self.s.lay;
        // An island's number against what its links can still give.
        let (mut slo, mut shi) = (0i32, 0i32);
        for &l in lay.nb[i].iter().filter(|&&l| l != NONE) {
            slo += self.lo[l as usize] as i32;
            shi += self.hi[l as usize] as i32;
        }
        let num = self.s.num[i];
        for &l in lay.nb[i].iter().filter(|&&l| l != NONE) {
            let l = l as usize;
            if self.hi[l] > self.lo[l] && self.s.cross[l].iter().any(|&c| self.lo[c as usize] > 0) {
                self.narrow(l, 0, 0);
            }
            self.narrow(l, num - (shi - self.hi[l] as i32), num - (slo - self.lo[l] as i32));
        }
        // A group of islands must not be closed off from the rest.
        let n = lay.cells.len();
        let Some((members, len, need)) = self.group(i) else { return };
        if len == n {
            return;
        }
        let (mut exits, mut exit) = (0, 0);
        for &j in &members[..len] {
            let j = j as usize;
            for &l in lay.nb[j].iter().filter(|&&l| l != NONE) {
                let l = l as usize;
                if self.hi[l] == 0 {
                    continue;
                }
                let k = self.across(l, j);
                let inside = members[..len].contains(&(k as u32));
                if !inside {
                    exits += 1;
                    exit = l;
                }
                // Bridges the group may still take on this link.
                let free = (self.hi[l] - self.lo[l]) as i32;
                let lo = self.lo[l] as i32;
                if inside {
                    if free > 0 && free > (need - 1) / 2 {
                        self.narrow(l, 0, lo + (need - 1) / 2);
                    }
                } else if free >= need
                    && free > 0
                    && let Some((_, len2, need2)) = self.group(k)
                    && need2 == need
                    && len + len2 < n
                {
                    self.narrow(l, 0, lo + need - 1);
                }
            }
        }
        if exits == 1 {
            self.narrow(exit, 1, lay.max as i32);
        }
    }

    fn settle(&mut self) {
        while let Some(i) = self.queue.pop() {
            self.queued[i as usize] = false;
            self.look(i as usize);
            crate::work::tick(1);
        }
    }

    fn settle_all(&mut self) {
        let max = self.s.lay.max as u8;
        for l in 0..self.lo.len() {
            self.put(l, 0, max);
        }
        for i in (0..self.s.lay.cells.len()).rev() {
            self.push(i);
        }
        self.settle();
        self.journal.clear();
    }

    /// Whether the islands of link `l` stay joined without it. The walk is
    /// bounded: a way round that is very long counts as none.
    fn way_round(&mut self, l: usize) -> bool {
        let lay = self.s.lay;
        let lk = &lay.links[l];
        let to = lk.b as usize;
        self.walk += 1;
        self.seen[lk.a as usize] = self.walk;
        let mut found = vec![lk.a];
        let mut at = 0;
        while at < found.len() && found.len() < 2000 {
            let j = found[at] as usize;
            at += 1;
            for &m in lay.nb[j].iter().filter(|&&m| m != NONE && m as usize != l) {
                if self.sol[m as usize] == 0 {
                    continue;
                }
                let k = self.across(m as usize, j);
                if k == to {
                    return true;
                }
                if self.seen[k] != self.walk {
                    self.seen[k] = self.walk;
                    found.push(k as u32);
                }
            }
        }
        false
    }

    fn set_count(&mut self, l: usize, v: u8) {
        self.s.add(l, v as i32 - self.sol[l] as i32);
        self.sol[l] = v;
    }

    /// Changes one count near the stuck link `l` and keeps the change if no
    /// more than `slack` further links are open afterwards.
    fn change(&mut self, l: usize, slack: usize, rng: &mut Rng) {
        let lay = self.s.lay;
        let lk = &lay.links[l];
        let mut m = l;
        if rng.below(2) == 0 {
            let near = lay.nb[if rng.below(2) == 0 { lk.a } else { lk.b } as usize];
            let pick = near[rng.below(4)];
            if pick != NONE {
                m = pick as usize;
            }
        }
        let old = self.sol[m];
        let v = ((old as usize + 1 + rng.below(lay.max)) % (lay.max + 1)) as u8;
        if old == 0 && self.s.cross[m].iter().any(|&c| self.sol[c as usize] > 0) {
            return;
        }
        if v == 0 && !self.way_round(m) {
            return;
        }
        let before = self.open;
        self.journal.clear();
        self.set_count(m, v);
        // Forget what was settled around the two islands.
        for end in [lay.links[m].a, lay.links[m].b] {
            for &k in lay.nb[end as usize].iter().filter(|&&k| k != NONE) {
                let k = k as usize;
                if self.lo[k] != 0 || self.hi[k] as usize != lay.max {
                    self.journal.push((k as u32, self.lo[k], self.hi[k]));
                    self.put(k, 0, lay.max as u8);
                }
                self.push_ends(k);
            }
        }
        self.settle();
        if self.open > before + slack {
            while let Some((k, lo, hi)) = self.journal.pop() {
                self.put(k as usize, lo, hi);
            }
            self.set_count(m, old);
        }
    }

    /// Changes the network until it is settled from nothing. False when that
    /// leads nowhere.
    fn mend(mut self, rng: &mut Rng) -> bool {
        self.settle_all();
        let (mut best, mut since) = (usize::MAX, 0);
        let mut stuck = Vec::new();
        for _ in 0..PASSES {
            if self.open == 0 {
                self.settle_all();
                if self.open == 0 {
                    return true;
                }
                best = usize::MAX;
            }
            if self.open < best {
                (best, since) = (self.open, 0);
            } else {
                since += 1;
                if since > 40 {
                    return false;
                }
            }
            // Nothing gets better: let some things get worse now and then.
            let slack = if since % 4 == 3 { 2 } else { 0 };
            stuck.clear();
            stuck.extend((0..self.lo.len()).filter(|&l| self.hi[l] > self.lo[l]).map(|l| l as u32));
            for k in (1..stuck.len()).rev() {
                stuck.swap(k, rng.below(k + 1));
            }
            for &l in &stuck {
                let l = l as usize;
                for _ in 0..4 {
                    if self.hi[l] > self.lo[l] {
                        self.change(l, slack, rng);
                    }
                }
            }
        }
        false
    }
}

// ------------------------------------------------------------------ game

enum BMove {
    Set(u32, u8),
    All(Vec<u8>),
}

struct BridgesGame {
    lay: Layout,
    sol: Vec<u8>,
    cnt: Vec<u8>,
    num: Vec<u16>,
    have: Vec<u16>,
    /// Islands whose bridge count differs from their number.
    bad: usize,
    won: bool,
    from: Option<u32>,
    cursor: Cursor,
}

impl BridgesGame {
    fn new(lay: Layout, sol: Vec<u8>) -> Self {
        let n = lay.cells.len();
        let mut num = vec![0u16; n];
        for (l, lk) in lay.links.iter().enumerate() {
            num[lk.a as usize] += sol[l] as u16;
            num[lk.b as usize] += sol[l] as u16;
        }
        let bad = num.iter().filter(|&&v| v != 0).count();
        let cursor = Cursor::new(lay.w, lay.h);
        BridgesGame { cnt: vec![0; sol.len()], have: vec![0; n], lay, sol, num, bad, won: false, from: None, cursor }
    }

    fn set(&mut self, l: usize, v: u8) {
        let old = self.cnt[l];
        if old == v {
            return;
        }
        self.cnt[l] = v;
        let (a, b) = (self.lay.links[l].a as usize, self.lay.links[l].b as usize);
        for i in [a, b] {
            let before = self.have[i] != self.num[i];
            self.have[i] = self.have[i] + v as u16 - old as u16;
            self.bad = self.bad + (self.have[i] != self.num[i]) as usize - before as usize;
        }
    }

    fn refresh(&mut self) {
        self.won = self.bad == 0 && self.connected();
    }

    fn connected(&self) -> bool {
        let n = self.lay.cells.len();
        let mut seen = vec![false; n];
        let mut stack = vec![0usize];
        seen[0] = true;
        let mut count = 1;
        while let Some(i) = stack.pop() {
            for &l in &self.lay.nb[i] {
                if l == NONE || self.cnt[l as usize] == 0 {
                    continue;
                }
                let lk = &self.lay.links[l as usize];
                let j = if lk.a as usize == i { lk.b } else { lk.a } as usize;
                if !seen[j] {
                    seen[j] = true;
                    count += 1;
                    stack.push(j);
                }
            }
        }
        count == n
    }

    fn crosses(&self, l: usize) -> bool {
        let (first, step, count) = self.lay.between(l);
        let other = if self.lay.links[l].horiz { &self.lay.vl } else { &self.lay.hl };
        (0..count).any(|k| {
            let o = other[first + k * step];
            o != NONE && self.cnt[o as usize] > 0
        })
    }

    /// The link under a point of a non-island cell.
    fn link_under(&self, cell: usize, fx: f32, fy: f32) -> Option<usize> {
        let (h, v) = (self.lay.hl[cell], self.lay.vl[cell]);
        let pick = match (h != NONE, v != NONE) {
            (false, false) => return None,
            (true, false) => h,
            (false, true) => v,
            (true, true) => {
                if self.cnt[h as usize] > 0 {
                    h
                } else if self.cnt[v as usize] > 0 {
                    v
                } else if (fy - 0.5).abs() <= (fx - 0.5).abs() {
                    h
                } else {
                    v
                }
            }
        };
        Some(pick as usize)
    }

    fn click(&self, l: usize, button: Button) -> Act<BMove> {
        let old = self.cnt[l];
        let new = match button {
            Button::Left if old as usize >= self.lay.max => 0,
            Button::Left if self.crosses(l) => return Act::None,
            Button::Left => old + 1,
            Button::Right if old > 0 => old - 1,
            _ => return Act::None,
        };
        Act::Move(BMove::Set(l as u32, new))
    }

    /// A pointer went down on `cell`: note an island for a drag, or click the
    /// link under the point.
    fn press(&mut self, cell: Option<usize>, x: f32, y: f32, button: Button) -> Act<BMove> {
        if button == Button::Middle {
            return Act::None;
        }
        let Some(cell) = cell else { return Act::None };
        let isl = self.lay.island_at[cell];
        if isl != NONE {
            self.from = Some(isl);
            return Act::None;
        }
        match self.link_under(cell, x.fract(), y.fract()) {
            Some(l) => self.click(l, button),
            None => Act::None,
        }
    }

    /// A key's left click on the bridge from the island on `cell` towards side
    /// `d` (0 right, 1 down, 2 left, 3 up).
    fn click_side(&self, cell: usize, d: usize) -> Act<BMove> {
        let isl = self.lay.island_at[cell];
        if isl == NONE {
            return Act::None;
        }
        match self.lay.nb[isl as usize][d] {
            NONE => Act::None,
            l => self.click(l as usize, Button::Left),
        }
    }

    /// W, A, S, D: the bridge on that side of the cursor's island.
    fn side_key(&mut self, code: u32) -> Act<BMove> {
        // In the order of `nb`: right, down, left, up.
        let Some(d) = char::from_u32(code).and_then(|c| "dsaw".find(c.to_ascii_lowercase())) else {
            return Act::None;
        };
        let Some(i) = self.cursor.cell() else {
            self.cursor.key(key::ENTER);
            return Act::Redraw;
        };
        self.click_side(i, d)
    }

    fn island_colours(&self, i: usize, t: &Theme) -> (u32, u32) {
        use std::cmp::Ordering::*;
        match self.have[i].cmp(&self.num[i]) {
            Equal => (t.good, t.good_bg),
            Greater => (t.err, t.err_bg),
            Less => (t.ink, t.cell),
        }
    }

    /// The board without the cursor.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let lay = &self.lay;
        let (w, h) = (lay.w, lay.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        if s > 1 || v.scale < DETAIL_SCALE {
            let q = s.div_ceil(4).max(1);
            for y in (y0..y1).step_by(s) {
                for x in (x0..x1).step_by(s) {
                    let (mut island, mut bridge) = (NONE, None);
                    for yy in (0..s).step_by(q) {
                        for xx in (0..s).step_by(q) {
                            let (cx, cy) = (x + xx, y + yy);
                            if cx >= w || cy >= h {
                                continue;
                            }
                            let cell = cy * w + cx;
                            if lay.island_at[cell] != NONE {
                                island = lay.island_at[cell];
                            } else if bridge.is_none() {
                                let (hl, vl) = (lay.hl[cell], lay.vl[cell]);
                                if hl != NONE && self.cnt[hl as usize] > 0 {
                                    bridge = Some(true);
                                } else if vl != NONE && self.cnt[vl as usize] > 0 {
                                    bridge = Some(false);
                                }
                            }
                        }
                    }
                    let (fx, fy, size) = (x as f32, y as f32, s as f32);
                    if island != NONE {
                        c.rect(
                            fx,
                            fy,
                            size.min((w - x) as f32),
                            size.min((h - y) as f32),
                            self.island_colours(island as usize, t).0,
                        );
                    } else if let Some(horiz) = bridge {
                        if s > 1 {
                            c.rect(fx, fy, size.min((w - x) as f32), size.min((h - y) as f32), t.ink_soft);
                        } else if horiz {
                            c.rect(fx, fy + 0.3, 1.0, 0.4, t.ink_soft);
                        } else {
                            c.rect(fx + 0.3, fy, 0.4, 1.0, t.ink_soft);
                        }
                    }
                }
            }
            return;
        }
        let lines = |c: &mut Canvas, horiz: bool, from: f32, to: f32, mid: f32, k: u8| {
            for i in 0..k {
                let off = (i as f32 - (k as f32 - 1.0) / 2.0) * 0.15;
                if horiz {
                    c.line(from, mid + off, to, mid + off, 0.07, t.ink);
                } else {
                    c.line(mid + off, from, mid + off, to, 0.07, t.ink);
                }
            }
        };
        for y in y0..y1 {
            for x in x0..x1 {
                let cell = y * w + x;
                let (fx, fy) = (x as f32, y as f32);
                let isl = lay.island_at[cell];
                if isl == NONE {
                    let (hl, vl) = (lay.hl[cell], lay.vl[cell]);
                    if hl != NONE && self.cnt[hl as usize] > 0 {
                        lines(c, true, fx, fx + 1.0, fy + 0.5, self.cnt[hl as usize]);
                    }
                    if vl != NONE && self.cnt[vl as usize] > 0 {
                        lines(c, false, fy, fy + 1.0, fx + 0.5, self.cnt[vl as usize]);
                    }
                } else {
                    // Half bridges from the centre to the cell's edge.
                    for (d, &l) in lay.nb[isl as usize].iter().enumerate() {
                        if l == NONE || self.cnt[l as usize] == 0 {
                            continue;
                        }
                        let k = self.cnt[l as usize];
                        match d {
                            0 => lines(c, true, fx + 0.5, fx + 1.0, fy + 0.5, k),
                            2 => lines(c, true, fx, fx + 0.5, fy + 0.5, k),
                            1 => lines(c, false, fy + 0.5, fy + 1.0, fx + 0.5, k),
                            _ => lines(c, false, fy, fy + 0.5, fx + 0.5, k),
                        }
                    }
                }
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let isl = lay.island_at[y * w + x];
                if isl == NONE {
                    continue;
                }
                let (ring, fill) = self.island_colours(isl as usize, t);
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                c.disc(cx, cy, 0.4, fill);
                c.ring(cx, cy, 0.37, 0.07, ring);
                if v.scale >= 9.0 {
                    let n = self.num[isl as usize];
                    c.num(cx, cy, if n >= 10 { 0.45 } else { 0.58 }, ring, n as u64);
                }
            }
        }
    }
}

impl Rules for BridgesGame {
    type Move = BMove;

    fn size(&self) -> (f32, f32) {
        (self.lay.w as f32, self.lay.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn label(&self, mv: &BMove) -> Option<String> {
        let BMove::Set(l, v) = *mv else { return None };
        let link = self.lay.links.get(l as usize)?;
        let at = |island: u32| {
            let i = self.lay.cells[island as usize] as usize;
            format!("r{}c{}", i / self.lay.w + 1, i % self.lay.w + 1)
        };
        let (a, b) = (at(link.a), at(link.b));
        Some(match v {
            0 => format!("no bridge {a}-{b}"),
            1 => format!("bridge {a}-{b}"),
            _ => format!("bridge {a}-{b} x{v}"),
        })
    }

    fn input(&mut self, input: &Input) -> Act<BMove> {
        let (w, h) = (self.lay.w, self.lay.h);
        match *input {
            Input::Down { x, y, button } => {
                self.from = None;
                let cell = cell_at(x, y, w, h);
                let hidden = self.cursor.pointer(cell);
                self.press(cell, x, y, button).or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click_side(i, (button == Button::Right) as usize),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => self.side_key(code),
            },
            Input::Up { x, y, button } => {
                let Some(from) = self.from.take() else { return Act::None };
                let Some(cell) = cell_at(x, y, w, h) else { return Act::None };
                let isl = self.lay.island_at[cell];
                let ends_here = |l: u32| {
                    l != NONE && (self.lay.links[l as usize].a == from || self.lay.links[l as usize].b == from)
                };
                let link = if isl != NONE {
                    self.lay.nb[from as usize].iter().copied().find(|&l| {
                        l != NONE && (self.lay.links[l as usize].a == isl || self.lay.links[l as usize].b == isl)
                    })
                } else if ends_here(self.lay.hl[cell]) {
                    Some(self.lay.hl[cell])
                } else if ends_here(self.lay.vl[cell]) {
                    Some(self.lay.vl[cell])
                } else {
                    None
                };
                match link {
                    Some(l) if isl != from => self.click(l as usize, button),
                    _ => Act::None,
                }
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: BMove) -> BMove {
        let inverse = match mv {
            BMove::Set(l, v) => {
                let old = self.cnt[l as usize];
                self.set(l as usize, v);
                BMove::Set(l, old)
            }
            BMove::All(new) => {
                let old = std::mem::take(&mut self.cnt);
                self.cnt = vec![0; old.len()];
                self.have.fill(0);
                self.bad = self.num.iter().filter(|&&v| v != 0).count();
                for (l, &v) in new.iter().enumerate() {
                    self.set(l, v);
                }
                BMove::All(old)
            }
        };
        self.refresh();
        inverse
    }

    fn solved(&self) -> bool {
        self.won
    }

    fn solve_move(&self) -> BMove {
        BMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<BMove>> {
        // Taken away before any is added: bridges never cross on the way.
        let of = |more: bool| {
            (0..self.sol.len()).filter(move |&l| self.sol[l] != self.cnt[l] && (self.sol[l] > self.cnt[l]) == more)
        };
        Some(of(false).chain(of(true)).map(|l| BMove::Set(l as u32, self.sol[l])).collect())
    }

    fn status(&self) -> String {
        let n = self.lay.cells.len();
        if self.bad == 0 && !self.won {
            format!("{} of {} islands complete, but not all joined.", n, n)
        } else {
            format!("{} of {} islands complete.", n - self.bad, n)
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;
    use crate::{generate, load};

    fn make(params: &str, seed: &str) -> (Layout, Vec<u8>) {
        let d = generate("bridges", params, seed).unwrap();
        let g = parse_for_test(&d);
        (g.lay, g.sol)
    }

    pub(super) fn parse_for_test(d: &[u8]) -> BridgesGame {
        let mut r = Reader::new(d);
        let (w, h, max, n) = (
            r.var().unwrap() as usize,
            r.var().unwrap() as usize,
            r.var().unwrap() as usize,
            r.var().unwrap() as usize,
        );
        let mut cells = Vec::new();
        let mut prev = 0;
        for k in 0..n {
            let v = r.var().unwrap() as u32;
            prev = if k == 0 { v } else { prev + v };
            cells.push(prev);
        }
        let lay = Layout::build(w, h, max, cells);
        let sol = r.take(lay.links.len()).unwrap().to_vec();
        BridgesGame::new(lay, sol)
    }

    /// Do these counts obey the rules (numbers, crossings, connectivity)?
    fn valid(lay: &Layout, num: &[u16], cnt: &[u8]) -> bool {
        let mut have = vec![0u16; num.len()];
        for (l, lk) in lay.links.iter().enumerate() {
            have[lk.a as usize] += cnt[l] as u16;
            have[lk.b as usize] += cnt[l] as u16;
        }
        if have != num {
            return false;
        }
        for (l, lk) in lay.links.iter().enumerate() {
            if cnt[l] == 0 || !lk.horiz {
                continue;
            }
            let (first, step, count) = lay.between(l);
            for k in 0..count {
                let v = lay.vl[first + k * step];
                if v != NONE && cnt[v as usize] > 0 {
                    return false;
                }
            }
        }
        let n = num.len();
        let mut seen = vec![false; n];
        let mut stack = vec![0usize];
        seen[0] = true;
        while let Some(i) = stack.pop() {
            for (l, lk) in lay.links.iter().enumerate() {
                if cnt[l] > 0 && (lk.a as usize == i || lk.b as usize == i) {
                    let j = if lk.a as usize == i { lk.b } else { lk.a } as usize;
                    if !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        seen.iter().all(|&s| s)
    }

    fn brute_count(lay: &Layout, num: &[u16]) -> usize {
        let m = lay.links.len();
        let mut cnt = vec![0u8; m];
        let mut total = 0;
        loop {
            if valid(lay, num, &cnt) {
                total += 1;
            }
            let mut k = 0;
            while k < m {
                if cnt[k] as usize == lay.max {
                    cnt[k] = 0;
                    k += 1;
                } else {
                    cnt[k] += 1;
                    break;
                }
            }
            if k == m {
                return total;
            }
        }
    }

    #[test]
    fn solution_obeys_the_rules() {
        for params in
            ["w=7,h=7", "w=10,h=10,max=3", "w=15,h=9,max=1,islands=40", "w=25,h=25", "w=60,h=50,max=4,islands=10"]
        {
            for seed in 0..5 {
                let g = parse_for_test(&generate("bridges", params, &format!("s{seed}")).unwrap());
                assert!(valid(&g.lay, &g.num, &g.sol), "{params} {seed}");
                assert!(g.sol.iter().all(|&k| k as usize <= g.lay.max));
                // No two islands are side neighbours.
                for &c in &g.lay.cells {
                    let c = c as usize;
                    assert!(c % g.lay.w + 1 == g.lay.w || g.lay.island_at[c + 1] == NONE);
                    assert!(c + g.lay.w >= g.lay.w * g.lay.h || g.lay.island_at[c + g.lay.w] == NONE);
                }
            }
        }
    }

    #[test]
    fn small_boards_are_unique_by_brute_force() {
        let mut checked = 0;
        for params in ["w=5,h=5,max=2", "w=6,h=6,max=2", "w=7,h=5,max=3", "w=6,h=7,max=2,islands=30", "w=7,h=7"] {
            for seed in 0..25 {
                let (lay, sol) = make(params, &format!("u{seed}"));
                if lay.links.len() > 13 {
                    continue;
                }
                let g = BridgesGame::new(Layout::build(lay.w, lay.h, lay.max, lay.cells.clone()), sol);
                assert_eq!(brute_count(&g.lay, &g.num), 1, "{params} u{seed}");
                checked += 1;
            }
        }
        assert!(checked >= 20, "only {checked} small boards checked");
    }

    #[test]
    fn solver_agrees_with_brute_force_on_random_networks() {
        // Networks that are not necessarily unique: the solver's verdict must match the count.
        let mut rng = Rng::new(7);
        let (mut uniq, mut multi) = (0, 0);
        for _ in 0..300 {
            let (cells, edges) = spread(6, 6, 2, 7, &mut rng);
            if cells.len() < 2 {
                continue;
            }
            let (lay, sol) = Layout::with_solution(6, 6, 2, cells, &edges);
            if lay.links.len() > 12 {
                continue;
            }
            let solver = Solver::new(&lay, &sol);
            let num: Vec<u16> = solver.num.iter().map(|&v| v as u16).collect();
            let count = brute_count(&lay, &num);
            assert!(count >= 1);
            assert_eq!(solver.proves_unique(), count == 1);
            if count == 1 { uniq += 1 } else { multi += 1 }
        }
        assert!(uniq > 5 && multi > 5, "{uniq} {multi}");
    }

    fn click_link(game: &mut dyn Game, lay: &Layout, l: usize, button: Button) {
        let (first, step, count) = lay.between(l);
        let cell = first + (count / 2) * step;
        let (x, y) = ((cell % lay.w) as f32 + 0.5, (cell / lay.w) as f32 + 0.5);
        // Near the line of the link, so a cell shared with a crossing link is read right.
        let (x, y) = if lay.links[l].horiz { (x - 0.4, y) } else { (x, y - 0.4) };
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn clicking_the_solution_wins_and_two_groups_do_not() {
        for seed in 0..10 {
            let d = generate("bridges", "w=10,h=10", &format!("c{seed}")).unwrap();
            let g = parse_for_test(&d);
            let mut game = load("bridges", &d).unwrap();
            assert!(!game.solved());
            for (l, &k) in g.sol.iter().enumerate() {
                for _ in 0..k {
                    click_link(&mut *game, &g.lay, l, Button::Left);
                }
            }
            assert!(game.solved(), "seed {seed}");
            assert!(game.status().starts_with(&format!("{n} of {n}", n = g.lay.cells.len())));
            // One bridge more or less breaks it; a right click takes it back.
            let l = g.sol.iter().position(|&k| k > 0).unwrap();
            click_link(&mut *game, &g.lay, l, Button::Right);
            assert!(!game.solved());
            click_link(&mut *game, &g.lay, l, Button::Left);
            assert!(game.solved());
        }
    }

    #[test]
    fn all_met_but_two_groups_is_not_a_win() {
        // Islands at the corners of a rectangle; links 0: top, 1: left, 2: right, 3: bottom.
        let cells = vec![0, 3, 21, 24];
        let mut two = BridgesGame::new(Layout::build(7, 4, 2, cells.clone()), vec![1, 0, 0, 1]);
        for l in [0, 3] {
            two.apply(BMove::Set(l, 1));
        }
        assert_eq!(two.bad, 0);
        assert!(!two.solved(), "two separate pairs");
        let mut ring = BridgesGame::new(Layout::build(7, 4, 2, cells), vec![1; 4]);
        for l in 0..4 {
            assert!(!ring.solved());
            ring.apply(BMove::Set(l, 1));
        }
        assert!(ring.solved());
    }

    #[test]
    fn crossing_clicks_do_nothing() {
        let lay = Layout::build(5, 5, 2, vec![2, 10, 14, 22]);
        // Horizontal 10-14 crosses vertical 2-22 at cell 12.
        let mut g = BridgesGame::new(lay, vec![0; 2]);
        let h = g.lay.nb[1][0] as usize;
        let v = g.lay.nb[0][1] as usize;
        assert!(g.lay.links[h].horiz && !g.lay.links[v].horiz);
        g.apply(BMove::Set(v as u32, 1));
        assert!(matches!(g.click(h, Button::Left), Act::None));
        g.apply(BMove::Set(v as u32, 0));
        assert!(matches!(g.click(h, Button::Left), Act::Move(_)));
    }

    #[test]
    fn largest_preset_generates_and_loads() {
        let t = std::time::Instant::now();
        let d = generate("bridges", "w=1500,h=1000,max=2,islands=25", "big").unwrap();
        let mut game = load("bridges", &d).unwrap();
        assert!(game.solve() && game.solved());
        eprintln!("1500x1000 took {:?}", t.elapsed());
    }

    #[test]
    fn islands_setting_is_an_upper_limit() {
        for (w, h) in [(7, 7), (15, 15), (25, 25), (50, 40), (200, 100)] {
            for percent in [25, 30, 40] {
                let (lay, _) = make(&format!("w={w},h={h},islands={percent}"), "limit");
                let (got, asked) = (lay.cells.len(), w * h * percent / 100);
                assert!(got <= asked, "{w}x{h} {percent}%: {got} islands");
                // Boards too large to prove give what is asked, as far as it goes.
                if asked > UNIQUE_LIMIT {
                    assert!(got * 100 >= (w * h * percent.min(30)), "{w}x{h} {percent}%: {got} islands");
                    assert!(got * 100 <= w * h * 34, "{w}x{h} {percent}%: {got} islands");
                }
            }
        }
    }

    #[test]
    fn small_boards_reach_the_islands_asked_for() {
        for side in [7, 10, 15, 25] {
            for percent in [10, 25, 40] {
                for seed in 0..12 {
                    let params = format!("w={side},h={side},islands={percent}");
                    let (lay, _) = make(&params, &format!("m{seed}"));
                    // Two thirds of what was asked, or of what large boards reach.
                    let floor = side * side * percent.min(31) * 2 / 300;
                    assert!(lay.cells.len() >= floor, "{params} m{seed}: {} islands", lay.cells.len());
                }
            }
        }
    }

    #[test]
    fn boards_over_the_limit_are_unchanged() {
        // Length and FNV-1a of the descriptions for seed "gold".
        for (params, len, hash) in [
            ("w=50,h=40", 1415, 0xca12dc464888f8c7u64),
            ("w=30,h=30,islands=40", 776, 0xfc6c02af8aa34ed9),
            ("w=40,h=40,max=1,islands=16", 693, 0xe5f25e4c9dbffff3),
            ("w=300,h=200", 44507, 0xd3dce82d3264279c),
            ("w=64,h=40,max=4,islands=10", 672, 0xf992dd17ed7e376a),
        ] {
            let d = generate("bridges", params, "gold").unwrap();
            let got = d.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
            assert_eq!((d.len(), got), (len, hash), "{params}");
        }
    }

    fn hash(d: &[u8]) -> u64 {
        d.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3))
    }

    #[test]
    fn unique_off_gives_the_boards_of_before() {
        // Taken before the setting existed.
        for (params, hashes) in [
            ("w=4,h=4", [0xc3f3d102805e4d9au64, 0xc3f3d102805e4d9a, 0xf972deee41538032]),
            ("w=7,h=7", [0x4409787a2f21f8c6, 0xadd0d76c841144b8, 0x7ffa7231b45b9f8a]),
            ("w=10,h=10,max=3", [0x6cb08d58077a64d8, 0x63ebe924e8c4828f, 0xebc84bb78a88d38d]),
            ("w=25,h=25", [0x35f779ccd5b4d9d1, 0xd60b1160c17c1d7b, 0x7bdfb29d296fd02e]),
            ("w=31,h=32", [0xba92beb8626c258e, 0xbb86df25b6bcc8bb, 0xa87b68af2e9969fd]),
            ("w=32,h=32", [0x85ea6c10fd96e499, 0x2b4c923231f96952, 0x40a8d28161d18eb3]),
            ("w=9,h=9,max=1,islands=40", [0x1a970a1852f7d413, 0x6c1b73134dd507c2, 0x2ea7432f56e60f8f]),
            ("w=50,h=40,max=4,islands=40", [0x27c0d9b8b6763b69, 0x88c3c1a5c8768905, 0x664f3181d1492f54]),
        ] {
            for (seed, want) in ["a", "b", "c"].into_iter().zip(hashes) {
                for params in [params.to_string(), format!("{params},unique=off")] {
                    let d = generate("bridges", &params, seed).unwrap();
                    assert_eq!(hash(&d), want, "{params} {seed}");
                }
            }
        }
    }

    #[test]
    fn a_unique_board_has_one_solution_by_brute_force() {
        let mut checked = 0;
        for params in [
            "w=4,h=4",
            "w=5,h=5",
            "w=6,h=5,islands=40",
            "w=5,h=6,max=3,islands=40",
            "w=7,h=4,max=4,islands=40",
            "w=5,h=5,max=1,islands=40",
        ] {
            for seed in 0..40 {
                let (lay, sol) = make(&format!("{params},unique=on"), &format!("b{seed}"));
                // The count is out of reach above this.
                if (lay.max + 1).pow(lay.links.len() as u32) > 1 << 22 {
                    continue;
                }
                let g = BridgesGame::new(Layout::build(lay.w, lay.h, lay.max, lay.cells.clone()), sol);
                assert_eq!(brute_count(&g.lay, &g.num), 1, "{params} b{seed}");
                checked += 1;
            }
        }
        assert!(checked >= 150, "only {checked} boards checked");
    }

    #[test]
    fn large_unique_boards_are_proved() {
        for params in [
            "w=50,h=40",
            "w=60,h=60,max=1,islands=40",
            "w=60,h=60,max=4,islands=40",
            "w=300,h=200",
            "w=80,h=80,max=3,islands=10",
        ] {
            let (lay, mut sol) = make(&format!("{params},unique=on"), "large");
            assert!(lay.cells.len() > UNIQUE_LIMIT && valid_fast(&lay, &sol), "{params}");
            let n = lay.cells.len();
            let mut prover = Prover::new(&lay, &mut sol);
            let (_, work) = crate::work::counted(|| prover.settle_all());
            assert_eq!(prover.open, 0, "{params}");
            assert!(work <= 20 * n as u64, "{params}: {work} looks for {n} islands");
        }
    }

    #[test]
    fn large_boards_fill_evenly() {
        // 31% of the cells is as dense as the growth gets, whatever is asked.
        for percent in [10, 25, 30, 40] {
            let (lay, sol) = make(&format!("w=300,h=300,islands={percent}"), "fill");
            let want = 900 * percent.min(31);
            assert!(lay.cells.len() * 10 >= want * 9, "{percent}%: {} islands", lay.cells.len());
            assert!(valid_fast(&lay, &sol), "{percent}%");
            for y in 0..=250 {
                for x in 0..=250 {
                    let empty = (y..y + 50).all(|y| lay.island_at[y * 300 + x..][..50].iter().all(|&i| i == NONE));
                    assert!(!empty, "{percent}%: no island in the window at {x},{y}");
                }
            }
        }
    }

    /// No two bridges cross and all islands are joined; the numbers are
    /// taken from the bridges, so they need no check.
    fn valid_fast(lay: &Layout, cnt: &[u8]) -> bool {
        let used = |l: u32| l != NONE && cnt[l as usize] > 0;
        if (0..lay.w * lay.h).any(|c| used(lay.hl[c]) && used(lay.vl[c])) {
            return false;
        }
        let mut seen = vec![false; lay.cells.len()];
        let mut stack = vec![0usize];
        seen[0] = true;
        while let Some(i) = stack.pop() {
            for &l in lay.nb[i].iter().filter(|&&l| used(l)) {
                let lk = &lay.links[l as usize];
                let j = if lk.a as usize == i { lk.b } else { lk.a } as usize;
                if !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        seen.iter().all(|&s| s)
    }

    #[test]
    fn keys_alone_win() {
        let d = generate("bridges", "", "keys").unwrap();
        let g = parse_for_test(&d);
        let mut game = load("bridges", &d).unwrap();
        let w = g.lay.w;
        // The first key only shows the cursor.
        assert!(game.input(&Input::Key('d' as u32)) && !game.can_undo());
        let mut at = 0;
        for (l, &k) in g.sol.iter().enumerate() {
            let lk = &g.lay.links[l];
            let (a, b) = (g.lay.cells[lk.a as usize] as usize, g.lay.cells[lk.b as usize] as usize);
            for n in 0..k {
                assert!(!game.solved());
                // By turns from both of the bridge's islands, with all six keys.
                let (i, code) = match (lk.horiz, (l + n as usize) % 3) {
                    (true, 0) => (a, 'd' as u32),
                    (true, 1) => (a, key::ENTER),
                    (true, _) => (b, 'A' as u32),
                    (false, 0) => (a, 's' as u32),
                    (false, 1) => (a, 'x' as u32),
                    (false, _) => (b, 'w' as u32),
                };
                press_at(game.as_mut(), w, &mut at, i, code);
            }
        }
        assert!(game.solved(), "{}", game.status());
    }
}

#[cfg(test)]
mod proof_tests {
    use super::*;
    use crate::generate;

    #[test]
    fn generated_boards_up_to_the_limit_are_proved_unique() {
        for params in ["w=7,h=7", "w=10,h=10", "w=15,h=15", "w=25,h=25", "w=12,h=12,max=3,islands=30", "w=9,h=9,max=1"]
        {
            for seed in 0..6 {
                let d = generate("bridges", params, &format!("p{seed}")).unwrap();
                let g = tests::parse_for_test(&d);
                let solver = Solver::new(&g.lay, &g.sol);
                assert!(solver.proves_unique(), "{params} p{seed}: {} islands", g.lay.cells.len());
            }
        }
    }
}
