//! Peg Solitaire: jump pegs over their neighbours, removing them, until one is left.
//!
//! Generation runs the game backwards from a single peg: a *reverse jump* takes
//! a peg at C with two empty cells B, A in a line beyond it and turns it into
//! pegs at A and B and an empty C. A list of candidate reverse jumps is kept
//! and repaired locally after each one (stale entries are dropped when drawn),
//! so the whole process is linear in the number of cells. The jumps, played in
//! the opposite order, are a stored solution.
//!
//! On `cross` and `octagon` the holes are the classic shapes scaled to the
//! grid and the pegs are whatever the process leaves. On `random` the board is
//! the set of cells the process touched.

use std::collections::HashSet;

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    Tool, View, Writer, key,
};

pub struct Pegs;

const MAX_SIDE: usize = 1000;
/// How long a jump takes on screen.
const HOP_MS: u32 = 160;
/// How high the jumping peg rises at the middle of its hop, in cells.
const HOP: f32 = 0.45;
const PEG_R: f32 = 0.38;
static BOARDS: [&str; 3] = ["cross", "octagon", "random"];

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 7),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 7),
    ParamSpec::choice("board", "Board", &BOARDS, 0),
];

const NONE: u8 = 0;
const HOLE: u8 = 1;
const PEG: u8 = 2;

const DX: [isize; 4] = [1, -1, 0, 0];
const DY: [isize; 4] = [0, 0, 1, -1];

/// The cell `k` steps from `i` in direction `d`, if it is on the grid.
fn step(w: usize, h: usize, i: usize, d: usize, k: isize) -> Option<usize> {
    let x = (i % w) as isize + DX[d] * k;
    let y = (i / w) as isize + DY[d] * k;
    (x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h).then(|| y as usize * w + x as usize)
}

impl Puzzle for Pegs {
    fn id(&self) -> &'static str {
        "pegs"
    }
    fn name(&self) -> &'static str {
        "Peg Solitaire"
    }
    fn blurb(&self) -> &'static str {
        "Jump pegs over their neighbours into empty holes, removing the jumped pegs, until one peg is left."
    }
    fn help(&self) -> &'static str {
        "Drag a peg over a neighbouring peg into the empty hole beyond it, or click a peg and then the hole. \
         The jumped peg is removed; finish with a single peg. If no jump is left and several pegs stand, \
         undo. Every position is generated backwards from one peg, so it can always be solved; on the cross \
         and octagon boards it is a solvable position on the classic board, not the classic start. \
         Any way of ending with one peg wins. \
         Keys: the arrows move a frame, Enter picks up the peg in it or puts it down; with a peg picked up, an arrow \
         jumps it that way and it stays picked up for the next jump; an arrow with no jump puts it down and moves on. \
         Solve goes on from where you are, a jump to an undo step (or several on larger boards), if it finds a way \
         to one peg from there, and else goes back to the start first."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Cross 7x7", "w=7,h=7,board=cross"),
            ("Octagon 7x7", "w=7,h=7,board=octagon"),
            ("Random 5x5", "w=5,h=5,board=random"),
            ("Random 7x7", "w=7,h=7,board=random"),
            ("Random 9x9", "w=9,h=9,board=random"),
            ("Random 15x15", "w=15,h=15,board=random"),
            ("Random 60x40", "w=60,h=40,board=random"),
            ("Random 1000x700", "w=1000,h=700,board=random"),
        ]
    }

    fn animated(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, kind) = (p.usize("w"), p.usize("h"), p.usize("board"));
        let (st, sol) = backwards(w, h, kind, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        let mut i = 0;
        while i < st.len() {
            let mut j = i + 1;
            while j < st.len() && st[j] == st[i] {
                j += 1;
            }
            out.u8(st[i]);
            out.var((j - i) as u64);
            i = j;
        }
        out.var(sol.len() as u64);
        for &(from, dir) in &sol {
            out.var(from as u64);
            out.u8(dir);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let d = parse(desc)?;
        Ok(Session::boxed(PegGame { sol: d.sol, ..PegGame::new(d.w, d.h, d.st, d.last) }))
    }
}

fn in_shape(kind: usize, w: usize, h: usize, x: usize, y: usize) -> bool {
    let m = w.min(h);
    if kind == 0 {
        let aw = m.div_ceil(3);
        let (lx, ly) = ((w - aw) / 2, (h - aw) / 2);
        (x >= lx && x < lx + aw) || (y >= ly && y < ly + aw)
    } else {
        let k = m.div_ceil(3) - 1;
        x.min(w - 1 - x) + y.min(h - 1 - y) >= k
    }
}

/// Play backwards from one peg. Returns the final cells and the forward
/// solution as (from cell, direction) jumps.
fn backwards(w: usize, h: usize, kind: usize, rng: &mut Rng) -> (Vec<u8>, Vec<(u32, u8)>) {
    let n = w * h;
    let random = kind == 2;
    let mut st = vec![if random { NONE } else { HOLE }; n];
    if !random {
        for (i, s) in st.iter_mut().enumerate() {
            if !in_shape(kind, w, h, i % w, i / w) {
                *s = NONE;
            }
        }
    }
    // A reverse jump at C in direction d needs B = C+d and A = C+2d empty.
    let free = |s: u8| s == HOLE || (random && s == NONE);
    let valid = |st: &[u8], c: usize, d: usize| -> bool {
        st[c] == PEG
            && step(w, h, c, d, 1).is_some_and(|b| free(st[b]))
            && step(w, h, c, d, 2).is_some_and(|a| free(st[a]))
    };
    // Start on a cell that can move at once.
    let mut start = None;
    for _ in 0..200 {
        let c = rng.below(n);
        if st[c] == HOLE || random {
            st[c] = PEG;
            if (0..4).any(|d| valid(&st, c, d)) {
                start = Some(c);
                break;
            }
            st[c] = if random { NONE } else { HOLE };
        }
    }
    let start = start.unwrap_or_else(|| {
        let c = (0..n)
            .find(|&c| {
                let ok = random || st[c] == HOLE;
                if !ok {
                    return false;
                }
                let old = st[c];
                st[c] = PEG;
                let v = (0..4).any(|d| valid(&st, c, d));
                st[c] = old;
                v
            })
            .expect("a board always has a first jump");
        st[c] = PEG;
        c
    });
    let cap = if random { (n * 3 / 10).max(3) } else { usize::MAX };
    let mut cands: Vec<u32> = Vec::new();
    for d in 0..4 {
        if valid(&st, start, d) {
            cands.push((start * 4 + d) as u32);
        }
    }
    let mut pegs = 1;
    let mut rev: Vec<(u32, u8)> = Vec::new();
    while pegs < cap && !cands.is_empty() {
        crate::work::tick(1);
        let k = rng.below(cands.len());
        let v = cands.swap_remove(k) as usize;
        let (c, d) = (v / 4, v % 4);
        if !valid(&st, c, d) {
            continue;
        }
        let b = step(w, h, c, d, 1).unwrap();
        let a = step(w, h, c, d, 2).unwrap();
        st[a] = PEG;
        st[b] = PEG;
        st[c] = HOLE;
        pegs += 1;
        rev.push((a as u32, (d ^ 1) as u8));
        for cell in [a, b] {
            for e in 0..4 {
                if valid(&st, cell, e) {
                    cands.push((cell * 4 + e) as u32);
                }
            }
        }
        // C is empty now: pegs next to it may jump away from it.
        for e in 0..4 {
            for k in 1..=2 {
                if let Some(x) = step(w, h, c, e, k) {
                    // x jumps towards C, i.e. in the opposite direction.
                    if valid(&st, x, e ^ 1) {
                        cands.push((x * 4 + (e ^ 1)) as u32);
                    }
                }
            }
        }
    }
    rev.reverse();
    // Untouched cells of a random board are not part of it; empty holes are.
    (st, rev)
}

struct Desc {
    w: usize,
    h: usize,
    st: Vec<u8>,
    /// The stored solution, as (from cell, direction) jumps.
    sol: Vec<(u32, u8)>,
    /// Where the last peg lands when the stored solution is played.
    last: usize,
}

/// Read and check a description, replaying its solution.
fn parse(desc: &[u8]) -> Result<Desc, String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let mut st = Vec::with_capacity(w * h);
    while st.len() < w * h {
        let s = r.u8()?;
        if s > PEG {
            return Err(bad());
        }
        let run = r.range(1, w * h - st.len())?;
        st.resize(st.len() + run, s);
    }
    let n = r.range(1, w * h)?;
    let mut sol = Vec::with_capacity(n);
    let mut play = st.clone();
    let mut last = 0;
    for _ in 0..n {
        let from = r.range(0, w * h - 1)?;
        let dir = r.u8()? as usize;
        if dir > 3 {
            return Err(bad());
        }
        let (Some(mid), Some(to)) = (step(w, h, from, dir, 1), step(w, h, from, dir, 2)) else {
            return Err(bad());
        };
        if play[from] != PEG || play[mid] != PEG || play[to] != HOLE {
            return Err(bad());
        }
        play[from] = HOLE;
        play[mid] = HOLE;
        play[to] = PEG;
        last = to;
        sol.push((from as u32, dir as u8));
    }
    if play.iter().filter(|&&s| s == PEG).count() != 1 {
        return Err(bad());
    }
    Ok(Desc { w, h, st, sol, last })
}

enum PegMove {
    Jump {
        from: usize,
        dir: usize,
    },
    Unjump {
        from: usize,
        dir: usize,
    },
    /// Replace every cell (Solve, and its inverse).
    Set(Vec<u8>),
}

/// Boards of at most this many cells are searched for a way from anywhere.
const SEARCH_CELLS: usize = 128;
/// The most positions that search visits.
const SEARCH_CAP: usize = 100_000;

/// A position that jumps are tried on.
struct Trial<'a> {
    g: &'a PegGame,
    st: Vec<u8>,
    pegs: usize,
}

impl Trial<'_> {
    /// The three cells of a jump.
    fn cells(&self, from: usize, dir: usize) -> Option<[usize; 3]> {
        let (w, h) = (self.g.w, self.g.h);
        Some([from, step(w, h, from, dir, 1)?, step(w, h, from, dir, 2)?])
    }

    /// Make the jump if it is legal.
    fn jump(&mut self, from: usize, dir: usize) -> bool {
        let Some([a, b, c]) = self.cells(from, dir) else { return false };
        let legal = self.st[a] == PEG && self.st[b] == PEG && self.st[c] == HOLE;
        if legal {
            (self.st[a], self.st[b], self.st[c]) = (HOLE, HOLE, PEG);
            self.pegs -= 1;
        }
        legal
    }

    fn unjump(&mut self, from: usize, dir: usize) {
        let [a, b, c] = self.cells(from, dir).expect("a jump made");
        (self.st[a], self.st[b], self.st[c]) = (PEG, PEG, HOLE);
        self.pegs += 1;
    }

    /// Search depth first for a way to one peg, never from a position twice.
    fn search(&mut self) -> Option<Vec<(u32, u8)>> {
        let cells: Vec<usize> = (0..self.st.len()).filter(|&i| self.st[i] != NONE).collect();
        let bit = |i: usize| 1u128 << i;
        let mut now = cells.iter().filter(|&&i| self.st[i] == PEG).fold(0, |s, &i| s | bit(i));
        // Every jump of the board, with the cells it changes.
        let jumps: Vec<(u32, u8, u128)> = cells
            .iter()
            .flat_map(|&i| (0..4).map(move |d| (i, d)))
            .filter_map(|(i, d)| {
                let at = self.cells(i, d)?;
                at.iter()
                    .all(|&c| self.st[c] != NONE)
                    .then(|| (i as u32, d as u8, at.iter().fold(0, |s, &c| s | bit(c))))
            })
            .collect();
        let mut seen = HashSet::from([now]);
        // The jumps made, and for each position the next to try.
        let mut way: Vec<usize> = Vec::new();
        let mut next = vec![0];
        while self.pegs > 1 {
            let k = next.last_mut()?;
            let Some(&(from, dir, cells)) = jumps.get(*k) else {
                next.pop();
                let (from, dir, cells) = jumps[way.pop()?];
                self.unjump(from as usize, dir as usize);
                now ^= cells;
                continue;
            };
            *k += 1;
            let tried = *k - 1;
            // A jump turns over all three of its cells.
            if !seen.contains(&(now ^ cells)) && self.jump(from as usize, dir as usize) {
                now ^= cells;
                seen.insert(now);
                way.push(tried);
                next.push(0);
                if seen.len() > SEARCH_CAP {
                    return None;
                }
            }
        }
        Some(way.into_iter().map(|k| (jumps[k].0, jumps[k].1)).collect())
    }
}

struct PegGame {
    w: usize,
    h: usize,
    st: Vec<u8>,
    last: usize,
    /// The start, and the stored solution from there.
    start: Vec<u8>,
    sol: Vec<(u32, u8)>,
    pegs: usize,
    /// Number of jumps available now.
    legal: usize,
    sel: Option<usize>,
    press: Option<usize>,
    toggle: bool,
    /// The jump last applied, for its motion: from cell, direction, and
    /// whether it was made (true) or taken back.
    hop: Option<(usize, usize, bool)>,
    cursor: Cursor,
    /// Where a peg jumped by keys lands, so that it stays picked up.
    carry: Option<usize>,
}

impl PegGame {
    fn new(w: usize, h: usize, st: Vec<u8>, last: usize) -> PegGame {
        let mut g = PegGame {
            w,
            h,
            start: st.clone(),
            sol: Vec::new(),
            st,
            last,
            pegs: 0,
            legal: 0,
            sel: None,
            press: None,
            toggle: false,
            hop: None,
            cursor: Cursor::new(w, h),
            carry: None,
        };
        g.recount();
        g
    }

    fn recount(&mut self) {
        self.pegs = self.st.iter().filter(|&&s| s == PEG).count();
        self.legal = (0..self.st.len()).map(|i| (0..4).filter(|&d| self.can_jump(i, d)).count()).sum();
    }

    fn can_jump(&self, from: usize, d: usize) -> bool {
        if self.st[from] != PEG {
            return false;
        }
        match (step(self.w, self.h, from, d, 1), step(self.w, self.h, from, d, 2)) {
            (Some(m), Some(t)) => self.st[m] == PEG && self.st[t] == HOLE,
            _ => false,
        }
    }

    /// The jump from cell `from` to cell `to`, if it is legal.
    fn jump_between(&self, from: usize, to: usize) -> Option<PegMove> {
        let (fx, fy) = ((from % self.w) as isize, (from / self.w) as isize);
        let (tx, ty) = ((to % self.w) as isize, (to / self.w) as isize);
        let dir = match (tx - fx, ty - fy) {
            (2, 0) => 0,
            (-2, 0) => 1,
            (0, 2) => 2,
            (0, -2) => 3,
            _ => return None,
        };
        self.can_jump(from, dir).then_some(PegMove::Jump { from, dir })
    }

    /// Number of legal jumps among all jumps whose three cells include one of `cells`.
    fn legal_near(&self, cells: [usize; 3]) -> (Vec<u32>, usize) {
        let mut list: Vec<u32> = Vec::with_capacity(36);
        for &p in &cells {
            for d in 0..4 {
                for k in 0..3 {
                    if let Some(x) = step(self.w, self.h, p, d ^ 1, k) {
                        list.push((x * 4 + d) as u32);
                    }
                }
            }
        }
        list.sort_unstable();
        list.dedup();
        let count = list.iter().filter(|&&v| self.can_jump(v as usize / 4, v as usize % 4)).count();
        (list, count)
    }

    fn count_of(&self, list: &[u32]) -> usize {
        list.iter().filter(|&&v| self.can_jump(v as usize / 4, v as usize % 4)).count()
    }

    fn cell_of(&self, x: f32, y: f32) -> Option<usize> {
        cell_at(x, y, self.w, self.h).filter(|&i| self.st[i] != NONE)
    }

    /// What a left press does on cell `c` of the board.
    fn press_cell(&mut self, c: usize) -> Act<PegMove> {
        if let Some(s) = self.sel
            && self.st[c] == HOLE
        {
            return match self.jump_between(s, c) {
                Some(mv) => Act::Move(mv),
                None => {
                    self.sel = None;
                    Act::Redraw
                }
            };
        }
        if self.st[c] == PEG {
            self.toggle = self.sel == Some(c);
            self.press = Some(c);
            if self.sel == Some(c) {
                return Act::None;
            }
            self.sel = Some(c);
            return Act::Redraw;
        }
        if self.sel.take().is_some() { Act::Redraw } else { Act::None }
    }

    /// A key. While the peg in the cursor's frame is picked up, the arrows
    /// jump it.
    fn key(&mut self, code: u32) -> Act<PegMove> {
        let dir = match code {
            key::RIGHT => Some(0),
            key::LEFT => Some(1),
            key::DOWN => Some(2),
            key::UP => Some(3),
            _ => None,
        };
        let held = self.sel.filter(|&s| self.cursor.cell() == Some(s));
        if let (Some(from), Some(dir)) = (held, dir) {
            if !self.can_jump(from, dir) {
                self.sel = None;
                self.cursor.key(code);
                return Act::Redraw;
            }
            // The frame follows the peg, two cells on.
            self.cursor.key(code);
            self.cursor.key(code);
            self.carry = step(self.w, self.h, from, dir, 2);
            return Act::Move(PegMove::Jump { from, dir });
        }
        match self.cursor.key(code) {
            // Enter: pick up or put down. X has nothing of its own to do.
            Keyed::Press(i, Button::Left) if self.sel == Some(i) => {
                self.sel = None;
                Act::Redraw
            }
            Keyed::Press(i, Button::Left) if self.st[i] == PEG => {
                self.sel = Some(i);
                Act::Redraw
            }
            Keyed::Moved => Act::Redraw,
            _ => Act::None,
        }
    }

    /// The board with the last jump `done` of the way shown (1: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        if s > 1 {
            // Zoomed out: one flat square per sample: peg / hole / none.
            for y in (y0..y1).step_by(s) {
                for x in (x0..x1).step_by(s) {
                    let colour = match self.st[y * w + x] {
                        PEG => t.accent,
                        HOLE => t.grid,
                        _ => continue,
                    };
                    c.rect(x as f32, y as f32, s.min(w - x) as f32, s.min(h - y) as f32, colour);
                }
            }
            self.cursor.draw(v, t, c);
            return;
        }
        // The board: one rectangle per horizontal run of cells.
        for y in y0..y1 {
            let row = &self.st[y * w..(y + 1) * w];
            let mut x = x0;
            while x < x1 {
                if row[x] == NONE {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < x1 && row[x] != NONE {
                    x += 1;
                }
                c.rect(start as f32, y as f32, (x - start) as f32, 1.0, t.given);
            }
        }
        // In motion, the jump's three cells are drawn as holes and its two
        // pegs on top of them.
        let moving = self.hop.filter(|_| done < 1.0).map(|(from, dir, forward)| {
            let mid = step(w, h, from, dir, 1).expect("jump on the board");
            let to = step(w, h, from, dir, 2).expect("jump on the board");
            // How far along the jump is; taking it back runs it backwards.
            ([from, mid, to], if forward { done } else { 1.0 - done }, forward)
        });
        let peg_colour = |i: usize| if self.sel == Some(i) { t.good } else { t.accent };
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * w + x;
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                let held = moving.is_some_and(|(cells, ..)| cells.contains(&i));
                match if held { HOLE } else { self.st[i] } {
                    HOLE => {
                        if v.scale >= 6.0 {
                            c.ring(cx, cy, 0.3, 0.07, t.ink_soft);
                        } else {
                            c.disc(cx, cy, 0.25, t.grid);
                        }
                    }
                    PEG => c.disc(cx, cy, PEG_R, peg_colour(i)),
                    _ => {}
                }
            }
        }
        if let Some(([from, mid, to], along, forward)) = moving {
            let at = |i: usize| ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            // The jumped peg shrinks away.
            let (mx, my) = at(mid);
            if along < 1.0 {
                c.disc(mx, my, PEG_R * (1.0 - along), peg_colour(mid));
            }
            // The jumping peg, a little higher and larger halfway.
            let ((fx, fy), (tx, ty)) = (at(from), at(to));
            let rise = (std::f32::consts::PI * along).sin();
            let (px, py) = (fx + (tx - fx) * along, fy + (ty - fy) * along - HOP * rise);
            c.disc(px, py, PEG_R * (1.0 + 0.15 * rise), peg_colour(if forward { to } else { from }));
        }
        self.cursor.draw(v, t, c);
    }
}

impl Rules for PegGame {
    type Move = PegMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<PegMove> {
        match *input {
            Input::Down { x, y, button } => {
                let hidden = self.cursor.pointer(cell_at(x, y, self.w, self.h));
                let act = match button {
                    Button::Left => {
                        self.toggle = false;
                        self.press = None;
                        match self.cell_of(x, y) {
                            Some(c) => self.press_cell(c),
                            None if self.sel.take().is_some() => Act::Redraw,
                            None => Act::None,
                        }
                    }
                    Button::Right if self.sel.take().is_some() => Act::Redraw,
                    _ => Act::None,
                };
                act.or_redraw(hidden)
            }
            Input::Key(code) => self.key(code),
            Input::Up { x, y, button: Button::Left } => {
                let (press, toggle) = (self.press.take(), std::mem::take(&mut self.toggle));
                let Some(p) = press else { return Act::None };
                match self.cell_of(x, y) {
                    Some(c) if c == p => {
                        if toggle {
                            self.sel = None;
                            return Act::Redraw;
                        }
                        Act::None
                    }
                    Some(c) => match self.jump_between(p, c) {
                        Some(mv) => Act::Move(mv),
                        None => Act::None,
                    },
                    None => Act::None,
                }
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &PegMove) -> Option<String> {
        let PegMove::Jump { from, dir } = *mv else { return None };
        self.st.get(from)?;
        let way = ["right", "left", "down", "up"].get(dir)?;
        Some(format!("r{}c{} jumps {way}", from / self.w + 1, from % self.w + 1))
    }

    fn apply(&mut self, mv: PegMove) -> PegMove {
        self.sel = self.carry.take();
        match mv {
            PegMove::Jump { from, dir } | PegMove::Unjump { from, dir } => {
                let forward = matches!(mv, PegMove::Jump { .. });
                let mid = step(self.w, self.h, from, dir, 1).expect("jump on the board");
                let to = step(self.w, self.h, from, dir, 2).expect("jump on the board");
                let (before_list, before) = self.legal_near([from, mid, to]);
                if forward {
                    (self.st[from], self.st[mid], self.st[to]) = (HOLE, HOLE, PEG);
                    self.pegs -= 1;
                } else {
                    (self.st[from], self.st[mid], self.st[to]) = (PEG, PEG, HOLE);
                    self.pegs += 1;
                }
                let after = self.count_of(&before_list);
                self.legal = self.legal + after - before;
                self.hop = Some((from, dir, forward));
                if forward { PegMove::Unjump { from, dir } } else { PegMove::Jump { from, dir } }
            }
            PegMove::Set(mut st) => {
                std::mem::swap(&mut self.st, &mut st);
                self.recount();
                self.hop = None;
                PegMove::Set(st)
            }
        }
    }

    fn solved(&self) -> bool {
        self.pegs == 1
    }

    fn solve_move(&self) -> PegMove {
        let mut st: Vec<u8> = self.st.iter().map(|&s| if s == PEG { HOLE } else { s }).collect();
        st[self.last] = PEG;
        PegMove::Set(st)
    }

    /// What is left of the stored solution if the player is on it, or has only
    /// made its jumps in another order; on a small board any way found; else
    /// back to the start.
    fn solve_steps(&self) -> Option<Vec<PegMove>> {
        let jumps = |way: &[(u32, u8)]| -> Vec<PegMove> {
            way.iter().map(|&(from, dir)| PegMove::Jump { from: from as usize, dir: dir as usize }).collect()
        };
        let count = |st: &[u8]| st.iter().filter(|&&s| s == PEG).count();
        let all = count(&self.start);
        if let Some(done) = all.checked_sub(self.pegs).filter(|&d| d < self.sol.len()) {
            let mut t = Trial { g: self, st: self.start.clone(), pegs: all };
            self.sol[..done].iter().for_each(|&(from, dir)| _ = t.jump(from as usize, dir as usize));
            if t.st == self.st {
                return Some(jumps(&self.sol[done..]));
            }
            let mut t = Trial { g: self, st: self.st.clone(), pegs: self.pegs };
            let way: Vec<(u32, u8)> =
                self.sol.iter().copied().filter(|&(from, dir)| t.jump(from as usize, dir as usize)).collect();
            if t.pegs == 1 {
                return Some(jumps(&way));
            }
        }
        if self.st.len() <= SEARCH_CELLS
            && let Some(way) = (Trial { g: self, st: self.st.clone(), pegs: self.pegs }).search()
        {
            return Some(jumps(&way));
        }
        let back = [PegMove::Set(self.start.clone())];
        (!self.sol.is_empty()).then(|| back.into_iter().chain(jumps(&self.sol)).collect())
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

    /// A single tool, so that choosing it (the harness and the client do on a
    /// restart) drops a pending selection, which is not part of any move.
    fn tools(&self) -> Vec<Tool> {
        vec![Tool { label: "Jump".into(), color: None }]
    }

    fn set_tool(&mut self, _tool: usize) {
        self.sel = None;
    }

    fn status(&self) -> String {
        if self.pegs == 1 {
            "Solved: one peg left.".into()
        } else if self.legal == 0 {
            format!("{} pegs left. Stuck: undo.", self.pegs)
        } else {
            format!("{} pegs left.", self.pegs)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;

    fn centre(w: usize, i: usize) -> (f32, f32) {
        ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5)
    }

    fn drag(g: &mut dyn Game, w: usize, from: usize, to: usize) {
        let (x, y) = centre(w, from);
        g.input(&Input::Down { x, y, button: Button::Left });
        let (x, y) = centre(w, to);
        g.input(&Input::Drag { x, y, button: Button::Left });
        g.input(&Input::Up { x, y, button: Button::Left });
    }

    fn target(w: usize, h: usize, from: usize, dir: usize) -> usize {
        step(w, h, from, dir, 2).unwrap()
    }

    #[test]
    fn stored_solution_played_by_drags_wins() {
        for (params, seed) in [
            ("w=7,h=7,board=cross", "a"),
            ("w=7,h=7,board=octagon", "b"),
            ("w=4,h=4,board=cross", "c"),
            ("w=4,h=4,board=octagon", "d"),
            ("w=5,h=9,board=random", "e"),
            ("w=30,h=20,board=random", "f"),
            ("w=20,h=30,board=octagon", "g"),
        ] {
            let desc = crate::generate("pegs", params, seed).unwrap();
            let d = parse(&desc).unwrap();
            let mut g = crate::load("pegs", &desc).unwrap();
            assert!(!g.solved(), "{params}");
            for (k, &(from, dir)) in d.sol.iter().enumerate() {
                assert!(!g.solved() || k == d.sol.len(), "{params}: solved early");
                drag(&mut *g, d.w, from as usize, target(d.w, d.h, from as usize, dir as usize));
            }
            assert!(g.solved(), "{params}: {}", g.status());
            assert_eq!(g.status(), "Solved: one peg left.");
            while g.undo() {}
            assert!(!g.solved());
        }
    }

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("pegs", "", "keys").unwrap();
        let d = parse(&desc).unwrap();
        let mut g = crate::load("pegs", &desc).unwrap();
        g.input(&Input::Key(key::RIGHT));
        let (mut at, mut held) = (0, false);
        for &(from, dir) in &d.sol {
            let (from, dir) = (from as usize, dir as usize);
            if !held || at != from {
                if held {
                    let here = at;
                    press_at(g.as_mut(), d.w, &mut at, here, key::ENTER);
                }
                press_at(g.as_mut(), d.w, &mut at, from, key::ENTER);
            }
            assert!(g.input(&Input::Key([key::RIGHT, key::LEFT, key::DOWN, key::UP][dir])));
            (at, held) = (target(d.w, d.h, from, dir), true);
        }
        assert!(g.solved(), "{}", g.status());
    }

    #[test]
    fn a_picked_up_peg_is_jumped_in_a_chain_and_put_down() {
        let mut st = vec![HOLE; 25];
        (st[0], st[1], st[3]) = (PEG, PEG, PEG);
        let mut g = PegGame::new(5, 5, st, 4);
        let press = |g: &mut PegGame, code| match Rules::input(g, &Input::Key(code)) {
            Act::Move(mv) => {
                g.apply(mv);
            }
            Act::None | Act::Redraw => {}
        };
        press(&mut g, key::ENTER);
        press(&mut g, key::ENTER);
        assert_eq!(g.sel, Some(0));
        press(&mut g, key::RIGHT);
        assert_eq!((g.sel, g.cursor.cell()), (Some(2), Some(2)));
        press(&mut g, key::RIGHT);
        assert_eq!((g.sel, g.cursor.cell(), g.pegs), (Some(4), Some(4), 1));
        // No jump that way: it is put down, and the frame moves on.
        press(&mut g, key::LEFT);
        assert_eq!((g.sel, g.cursor.cell()), (None, Some(3)));
    }

    #[test]
    fn a_jump_and_its_undo_are_seen_in_motion() {
        let desc = crate::generate("pegs", "w=7,h=7,board=cross", "m").unwrap();
        let d = parse(&desc).unwrap();
        let mut g = crate::load("pegs", &desc).unwrap();
        let shot = |g: &dyn Game, t: Option<f32>| {
            let view = View { x0: 0.0, y0: 0.0, x1: 7.0, y1: 7.0, scale: 40.0 };
            let mut c = Canvas::default();
            match t {
                Some(t) => g.draw_anim(&view, &Theme::LIGHT, &mut c, t),
                None => g.draw(&view, &Theme::LIGHT, &mut c),
            }
            (c.cmds, c.text)
        };
        let (from, dir) = d.sol[0];
        drag(&mut *g, d.w, from as usize, target(d.w, d.h, from as usize, dir as usize));
        for undone in [false, true] {
            if undone {
                assert!(g.undo());
            }
            assert_eq!(g.anim_ms(), HOP_MS);
            assert_ne!(shot(&*g, Some(0.5)), shot(&*g, None));
            assert_eq!(shot(&*g, Some(1.0)), shot(&*g, None));
        }
        assert!(g.solve());
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn click_select_then_click_destination() {
        let desc = crate::generate("pegs", "w=7,h=7,board=cross", "k").unwrap();
        let d = parse(&desc).unwrap();
        let mut g = crate::load("pegs", &desc).unwrap();
        let (from, dir) = d.sol[0];
        let to = target(d.w, d.h, from as usize, dir as usize);
        let before = g.status();
        for c in [from as usize, to] {
            let (x, y) = centre(d.w, c);
            g.input(&Input::Down { x, y, button: Button::Left });
            g.input(&Input::Up { x, y, button: Button::Left });
        }
        assert!(g.can_undo());
        assert_ne!(g.status(), before);
        assert!(g.undo());
        assert_eq!(g.status(), before);
    }

    #[test]
    fn illegal_jumps_do_nothing() {
        let desc = crate::generate("pegs", "w=9,h=9,board=random", "x").unwrap();
        let d = parse(&desc).unwrap();
        let mut g = crate::load("pegs", &desc).unwrap();
        let before = g.status();
        for from in 0..d.w * d.h {
            if d.st[from] != PEG {
                continue;
            }
            for to in 0..d.w * d.h {
                let legal =
                    d.sol.iter().any(|&(f, dir)| f as usize == from && target(d.w, d.h, from, dir as usize) == to);
                let (fx, fy) = ((from % d.w) as isize, (from / d.w) as isize);
                let (tx, ty) = ((to % d.w) as isize, (to / d.w) as isize);
                let near = (fx - tx).abs() + (fy - ty).abs() <= 2;
                if !legal && near && from != to {
                    drag(&mut *g, d.w, from, to);
                    if g.can_undo() {
                        // A genuinely legal jump from the start position: undo and carry on.
                        assert!(g.undo());
                    }
                }
            }
        }
        assert_eq!(g.status(), before);
        // Jumping onto an occupied cell or over an empty one is refused.
        let mut st = vec![HOLE; 16];
        st[0] = PEG;
        st[1] = PEG;
        st[2] = PEG;
        let game = PegGame::new(4, 4, st, 2);
        assert!(game.jump_between(0, 2).is_none());
        assert!(game.jump_between(0, 1).is_none());
        assert!(game.jump_between(0, 8).is_none());
    }

    #[test]
    fn stuck_is_reported_and_counters_follow_moves() {
        let mut st = vec![HOLE; 16];
        st[0] = PEG;
        st[3] = PEG;
        st[12] = PEG;
        let mut g = PegGame::new(4, 4, st, 0);
        assert_eq!(g.status(), "3 pegs left. Stuck: undo.");
        let mut st = vec![HOLE; 16];
        st[0] = PEG;
        st[1] = PEG;
        let mut g2 = PegGame::new(4, 4, st, 2);
        assert_eq!(g2.legal, 1);
        let inv = g2.apply(PegMove::Jump { from: 0, dir: 0 });
        assert!(g2.solved() && g2.legal == 0);
        g2.apply(inv);
        assert_eq!((g2.pegs, g2.legal), (2, 1));
        let _ = g.apply(PegMove::Set(vec![HOLE; 16]));
    }

    #[test]
    fn counters_match_a_scan_after_random_play() {
        let desc = crate::generate("pegs", "w=12,h=12,board=random", "p").unwrap();
        let d = parse(&desc).unwrap();
        let mut game = PegGame::new(d.w, d.h, d.st.clone(), d.last);
        let mut rng = Rng::new(3);
        let mut stack = Vec::new();
        for _ in 0..2000 {
            if rng.below(3) == 0 {
                if let Some(inv) = stack.pop() {
                    game.apply(inv);
                }
            } else {
                let from = rng.below(d.w * d.h);
                let dir = rng.below(4);
                if game.can_jump(from, dir) {
                    stack.push(game.apply(PegMove::Jump { from, dir }));
                }
            }
            let (pegs, legal) = (game.pegs, game.legal);
            game.recount();
            assert_eq!((pegs, legal), (game.pegs, game.legal));
        }
    }

    #[test]
    fn classic_shapes_have_their_hole_counts() {
        let count = |params| {
            let desc = crate::generate("pegs", params, "s").unwrap();
            parse(&desc).unwrap().st.iter().filter(|&&s| s != NONE).count()
        };
        assert_eq!(count("w=7,h=7,board=cross"), 33);
        assert_eq!(count("w=7,h=7,board=octagon"), 37);
    }

    #[test]
    fn largest_board_generates_fast() {
        let (desc, done) =
            crate::work::counted(|| crate::generate("pegs", "w=1000,h=700,board=random", "big").unwrap());
        crate::work::within(done, 3, 1000 * 700);
        let d = parse(&desc).unwrap();
        assert!(d.sol.len() > 1000);
    }

    #[test]
    fn solve_goes_on_from_here_or_from_the_start() {
        use crate::puzzles::rowshift::solve_after;
        let strokes = |w: usize, h: usize, way: &[(u32, u8)]| -> Vec<Input> {
            let each = |&(from, dir): &(u32, u8)| {
                let (x, y) = centre(w, from as usize);
                let (tx, ty) = centre(w, target(w, h, from as usize, dir as usize));
                let button = Button::Left;
                [Input::Down { x, y, button }, Input::Up { x: tx, y: ty, button }]
            };
            way.iter().flat_map(each).collect()
        };
        for params in ["w=7,h=7,board=cross", "w=9,h=9,board=random", "w=60,h=40,board=random"] {
            let desc = crate::generate("pegs", params, "s").unwrap();
            let d = parse(&desc).unwrap();
            let half = d.sol.len() / 2;
            let made = strokes(d.w, d.h, &d.sol[..half]);
            assert_eq!(solve_after("pegs", params, &desc, &made).0, d.sol.len() - half, "{params}");
            // Wrong jumps until none is left: back to the start first.
            let mut g = PegGame::new(d.w, d.h, d.st.clone(), d.last);
            let mut way = Vec::new();
            while let Some((from, dir)) =
                (0..g.st.len()).flat_map(|i| (0..4).map(move |k| (i, k))).find(|&(i, k)| g.can_jump(i, k))
            {
                g.apply(PegMove::Jump { from, dir });
                way.push((from as u32, dir as u8));
            }
            assert!(g.pegs > 1);
            let made = strokes(d.w, d.h, &way);
            assert_eq!(solve_after("pegs", params, &desc, &made).0, 1 + d.sol.len(), "{params}");
        }
    }
}
