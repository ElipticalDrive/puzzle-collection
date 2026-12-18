//! Slants: draw a diagonal in every cell so that each numbered grid point
//! touches exactly that many diagonals and the diagonals never close a loop.
//!
//! Generation fills the cells in random order with a diagonal that does not
//! close a loop (a union-find over the grid points; of the two diagonals of a
//! cell at least one is always free), then numbers every point. Up to
//! [`EASY_LIMIT`] cells numbers are removed in random order while a solver
//! still finishes the board: a number against its decided and undecided
//! cells, and "this diagonal would close a loop". `hard` (up to
//! [`HARD_LIMIT`] cells) adds a bounded search: try a diagonal, and if
//! propagation reaches a contradiction the other one is forced. The solver
//! only ever makes forced steps, so a finished board is the only solution.
//! Above the limits every number is kept and any valid answer wins.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme,
    View, Writer,
};
use std::cell::Cell;

pub struct Slants;

const MAX_SIDE: usize = 1500;
/// Largest board (in cells) whose numbers are pruned with the easy solver.
const EASY_LIMIT: usize = 1200;
/// Largest board (in cells) whose numbers are pruned with the searching solver.
const HARD_LIMIT: usize = 300;
/// Empty margin around the grid, where the numbers on the border stick out.
const MARGIN: f32 = 0.5;

static DIFF: [&str; 2] = ["easy", "hard"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 8),
    ParamSpec::choice("diff", "Difficulty", &DIFF, 0),
];

impl Puzzle for Slants {
    fn id(&self) -> &'static str {
        "slants"
    }
    fn name(&self) -> &'static str {
        "Slants"
    }
    fn blurb(&self) -> &'static str {
        "Draw a diagonal in every cell so each number touches that many diagonals and no loop closes."
    }
    fn help(&self) -> &'static str {
        "Click a cell to cycle empty, \\, /, empty; right-click cycles the other way. Keys: the arrows move a frame, Enter clicks its cell, X right-clicks it. A number says how many \
         diagonals touch its grid point (grey when met, red when exceeded or out of reach). The diagonals must \
         never form a closed loop. Up to about 1200 cells a board has exactly one solution (300 cells for hard, \
         which needs trial and error); on bigger boards every number is shown and any valid answer wins."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5", "w=5,h=5,diff=easy"),
            ("8x8", "w=8,h=8,diff=easy"),
            ("12x10, hard", "w=12,h=10,diff=hard"),
            ("20x15, hard", "w=20,h=15,diff=hard"),
            ("40x30", "w=40,h=30,diff=easy"),
            ("200x140", "w=200,h=140,diff=easy"),
            ("1500x1000", "w=1500,h=1000,diff=easy"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let (sol, shown) = make(w, h, p.get("diff") == 1, rng);
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.bytes(&pack(sol.iter().map(|&v| v == 2)));
        out.bytes(&pack(shown.iter().copied()));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let w = r.range(2, MAX_SIDE)?;
        let h = r.range(2, MAX_SIDE)?;
        let n = w * h;
        let np = (w + 1) * (h + 1);
        let sol_bits = r.take(n.div_ceil(8))?;
        let shown_bits = r.take(np.div_ceil(8))?;
        let sol: Vec<u8> = (0..n).map(|i| 1 + (sol_bits[i / 8] >> (i % 8) & 1)).collect();
        if has_loop(w, h, &sol) {
            return Err("puzzle description is corrupt".into());
        }
        let want = counts(w, h, &sol);
        let num: Vec<i8> =
            (0..np).map(|i| if shown_bits[i / 8] >> (i % 8) & 1 == 1 { want[i] as i8 } else { -1 }).collect();
        let mut game = SlantsGame {
            w,
            h,
            num,
            sol,
            cell: vec![0; n],
            cnt: vec![0; np],
            und: vec![0; np],
            off: 0,
            empty: n,
            looped: Cell::new(0),
            cursor: Cursor::new(w, h).corner(MARGIN, MARGIN),
        };
        game.recount();
        Ok(Session::boxed(game))
    }
}

fn pack(bits: impl Iterator<Item = bool>) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    for (i, b) in bits.enumerate() {
        if i % 8 == 0 {
            out.push(0);
        }
        if b {
            *out.last_mut().unwrap() |= 1 << (i % 8);
        }
    }
    out
}

/// The grid points at the ends of the diagonal `v` (1 = `\`, 2 = `/`) of cell `c`.
fn ends(w: usize, c: usize, v: u8) -> (usize, usize) {
    let tl = c / w * (w + 1) + c % w;
    let bl = tl + w + 1;
    if v == 1 { (tl, bl + 1) } else { (tl + 1, bl) }
}

/// The cells around grid point (px, py), with the diagonal that touches the point.
fn around(w: usize, h: usize, p: usize) -> ([(usize, u8); 4], usize) {
    let (px, py) = (p % (w + 1), p / (w + 1));
    let mut out = [(0, 0); 4];
    let mut m = 0;
    if px > 0 && py > 0 {
        out[m] = ((py - 1) * w + px - 1, 1);
        m += 1;
    }
    if px < w && py > 0 {
        out[m] = ((py - 1) * w + px, 2);
        m += 1;
    }
    if px > 0 && py < h {
        out[m] = (py * w + px - 1, 2);
        m += 1;
    }
    if px < w && py < h {
        out[m] = (py * w + px, 1);
        m += 1;
    }
    (out, m)
}

fn find(uf: &mut [u32], mut x: u32) -> u32 {
    while uf[x as usize] != x {
        let up = uf[uf[x as usize] as usize];
        uf[x as usize] = up;
        x = up;
    }
    x
}

/// Does the (full or partial) diagonal assignment contain a closed loop?
fn has_loop(w: usize, h: usize, cells: &[u8]) -> bool {
    let mut uf: Vec<u32> = (0..((w + 1) * (h + 1)) as u32).collect();
    for (c, &v) in cells.iter().enumerate() {
        if v != 0 {
            let (a, b) = ends(w, c, v);
            let (ra, rb) = (find(&mut uf, a as u32), find(&mut uf, b as u32));
            if ra == rb {
                return true;
            }
            uf[ra as usize] = rb;
        }
    }
    false
}

/// How many diagonals touch each grid point.
fn counts(w: usize, h: usize, cells: &[u8]) -> Vec<u8> {
    let mut cnt = vec![0u8; (w + 1) * (h + 1)];
    for (c, &v) in cells.iter().enumerate() {
        if v != 0 {
            let (a, b) = ends(w, c, v);
            cnt[a] += 1;
            cnt[b] += 1;
        }
    }
    cnt
}

/// A random loop-free full assignment (1 = `\`, 2 = `/`).
fn fill(w: usize, h: usize, rng: &mut Rng) -> Vec<u8> {
    let mut order: Vec<u32> = (0..(w * h) as u32).collect();
    rng.shuffle(&mut order);
    let mut uf: Vec<u32> = (0..((w + 1) * (h + 1)) as u32).collect();
    let mut cells = vec![0u8; w * h];
    for &c in &order {
        let first = 1 + rng.below(2) as u8;
        for v in [first, 3 - first] {
            let (a, b) = ends(w, c as usize, v);
            let (ra, rb) = (find(&mut uf, a as u32), find(&mut uf, b as u32));
            if ra != rb {
                uf[ra as usize] = rb;
                cells[c as usize] = v;
                break;
            }
        }
        debug_assert!(cells[c as usize] != 0);
    }
    cells
}

/// The solution and which points show their number.
fn make(w: usize, h: usize, hard: bool, rng: &mut Rng) -> (Vec<u8>, Vec<bool>) {
    let sol = fill(w, h, rng);
    let want = counts(w, h, &sol);
    let mut shown = vec![true; want.len()];
    let area = w * h;
    let search = hard && area <= HARD_LIMIT;
    if area <= EASY_LIMIT {
        let mut clue: Vec<i8> = want.iter().map(|&n| n as i8).collect();
        let mut order: Vec<u32> = (0..want.len() as u32).collect();
        rng.shuffle(&mut order);
        for &p in &order {
            let keep = clue[p as usize];
            clue[p as usize] = -1;
            if solves(w, h, &clue, search) {
                shown[p as usize] = false;
            } else {
                clue[p as usize] = keep;
            }
        }
    }
    (sol, shown)
}

fn solves(w: usize, h: usize, clue: &[i8], search: bool) -> bool {
    Solver::new(w, h, clue).run(search) == Some(true)
}

#[derive(Clone)]
struct Solver<'a> {
    w: usize,
    h: usize,
    clue: &'a [i8],
    cell: Vec<u8>,
    uf: Vec<u32>,
    queue: Vec<u32>,
    left: usize,
}

impl<'a> Solver<'a> {
    fn new(w: usize, h: usize, clue: &'a [i8]) -> Self {
        let np = (w + 1) * (h + 1);
        let queue = (0..np as u32).filter(|&p| clue[p as usize] >= 0).collect();
        Solver { w, h, clue, cell: vec![0; w * h], uf: (0..np as u32).collect(), queue, left: w * h }
    }

    /// Decide cell `c`; false on a contradiction (a loop or a different value).
    fn set(&mut self, c: usize, v: u8) -> bool {
        if self.cell[c] != 0 {
            return self.cell[c] == v;
        }
        let (a, b) = ends(self.w, c, v);
        let (ra, rb) = (find(&mut self.uf, a as u32), find(&mut self.uf, b as u32));
        if ra == rb {
            return false;
        }
        self.uf[ra as usize] = rb;
        self.cell[c] = v;
        self.left -= 1;
        let (a2, b2) = ends(self.w, c, 3 - v);
        self.queue.extend([a as u32, b as u32, a2 as u32, b2 as u32]);
        true
    }

    fn check(&mut self, p: usize) -> bool {
        let n = self.clue[p];
        if n < 0 {
            return true;
        }
        let n = n as usize;
        let (adj, m) = around(self.w, self.h, p);
        let (mut t, mut u) = (0, 0);
        for &(c, v) in &adj[..m] {
            match self.cell[c] {
                0 => u += 1,
                x if x == v => t += 1,
                _ => {}
            }
        }
        if t > n || t + u < n {
            return false;
        }
        if u == 0 || (t != n && t + u != n) {
            return true;
        }
        for &(c, v) in &adj[..m] {
            if self.cell[c] == 0 && !self.set(c, if t == n { 3 - v } else { v }) {
                return false;
            }
        }
        true
    }

    fn propagate(&mut self) -> bool {
        loop {
            while let Some(p) = self.queue.pop() {
                if !self.check(p as usize) {
                    return false;
                }
            }
            let mut changed = false;
            for c in 0..self.cell.len() {
                if self.cell[c] != 0 {
                    continue;
                }
                let mut free = [false; 2];
                for v in 1..=2u8 {
                    let (a, b) = ends(self.w, c, v);
                    free[v as usize - 1] = find(&mut self.uf, a as u32) != find(&mut self.uf, b as u32);
                }
                match free {
                    [false, false] => return false,
                    [true, true] => {}
                    [f1, _] => {
                        if !self.set(c, if f1 { 1 } else { 2 }) {
                            return false;
                        }
                        changed = true;
                    }
                }
            }
            if !changed && self.queue.is_empty() {
                return true;
            }
        }
    }

    /// `Some(true)` solved by forced steps, `Some(false)` stuck, `None` contradiction.
    fn run(&mut self, search: bool) -> Option<bool> {
        if !self.propagate() {
            return None;
        }
        loop {
            if self.left == 0 {
                return Some(true);
            }
            if !search {
                return Some(false);
            }
            let mut progress = false;
            for c in 0..self.cell.len() {
                for v in 1..=2u8 {
                    if self.cell[c] != 0 {
                        break;
                    }
                    let mut probe = self.clone();
                    if !(probe.set(c, v) && probe.propagate()) {
                        if !(self.set(c, 3 - v) && self.propagate()) {
                            return None;
                        }
                        progress = true;
                    }
                }
            }
            if !progress {
                return Some(false);
            }
        }
    }
}

struct SlantsGame {
    w: usize,
    h: usize,
    /// Shown number of each grid point, -1 for none.
    num: Vec<i8>,
    sol: Vec<u8>,
    /// 0 empty, 1 `\`, 2 `/`.
    cell: Vec<u8>,
    /// Diagonals touching each point, and empty cells around it.
    cnt: Vec<u8>,
    und: Vec<u8>,
    /// Numbered points whose count is off.
    off: usize,
    empty: usize,
    /// Cached loop check of a full board: 0 unknown, 1 none, 2 loop.
    looped: Cell<u8>,
    cursor: Cursor,
}

enum SlantsMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl SlantsGame {
    fn recount(&mut self) {
        self.cnt = counts(self.w, self.h, &self.cell);
        self.empty = self.cell.iter().filter(|&&v| v == 0).count();
        self.off = 0;
        for p in 0..self.num.len() {
            let (adj, m) = around(self.w, self.h, p);
            self.und[p] = adj[..m].iter().filter(|&&(c, _)| self.cell[c] == 0).count() as u8;
            self.off += self.bad(p) as usize;
        }
        self.looped.set(0);
    }

    fn bad(&self, p: usize) -> bool {
        self.num[p] >= 0 && self.cnt[p] != self.num[p] as u8
    }

    fn click(&self, i: usize, button: Button) -> Act<SlantsMove> {
        let old = self.cell[i];
        let new = match button {
            Button::Left => (old + 1) % 3,
            Button::Right => (old + 2) % 3,
            Button::Middle => return Act::None,
        };
        Act::Move(SlantsMove::Set(i as u32, new))
    }

    fn loop_now(&self) -> bool {
        if self.looped.get() == 0 {
            self.looped.set(1 + has_loop(self.w, self.h, &self.cell) as u8);
        }
        self.looped.get() == 2
    }
}

impl Rules for SlantsGame {
    type Move = SlantsMove;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 2.0 * MARGIN, self.h as f32 + 2.0 * MARGIN)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        self.cursor.rect()
    }

    fn input(&mut self, input: &Input) -> Act<SlantsMove> {
        match *input {
            Input::Down { x, y, button } => {
                let cell = cell_at(x - MARGIN, y - MARGIN, self.w, self.h);
                let hidden = self.cursor.pointer(cell);
                cell.map_or(Act::None, |i| self.click(i, button)).or_redraw(hidden)
            }
            Input::Key(code) => match self.cursor.key(code) {
                Keyed::Press(i, button) => self.click(i, button),
                Keyed::Moved => Act::Redraw,
                Keyed::Nothing => Act::None,
            },
            _ => Act::None,
        }
    }

    fn label(&self, mv: &SlantsMove) -> Option<String> {
        let SlantsMove::Set(i, s) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        let what = match s {
            1 => "\\",
            2 => "/",
            _ => "cleared",
        };
        Some(format!("{} {what}", at(i as usize)))
    }

    fn apply(&mut self, mv: SlantsMove) -> SlantsMove {
        match mv {
            SlantsMove::Set(c, v) => {
                let c = c as usize;
                let old = self.cell[c];
                let (a, b) = ends(self.w, c, 1);
                let (a2, b2) = ends(self.w, c, 2);
                let corners = [a, b, a2, b2];
                let before = corners.map(|p| self.bad(p));
                for (k, p) in corners.into_iter().enumerate() {
                    // Corners 0, 1 are the ends of `\`, 2, 3 of `/`.
                    let diag = 1 + (k / 2) as u8;
                    self.cnt[p] = self.cnt[p] + (v == diag) as u8 - (old == diag) as u8;
                    self.und[p] = self.und[p] + (v == 0) as u8 - (old == 0) as u8;
                }
                for (k, p) in corners.into_iter().enumerate() {
                    self.off = self.off + self.bad(p) as usize - before[k] as usize;
                }
                self.empty = self.empty + (v == 0) as usize - (old == 0) as usize;
                self.cell[c] = v;
                self.looped.set(0);
                SlantsMove::Set(c as u32, old)
            }
            SlantsMove::All(new) => {
                let old = std::mem::replace(&mut self.cell, new);
                self.recount();
                SlantsMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.off == 0 && !self.loop_now()
    }

    fn solve_move(&self) -> SlantsMove {
        SlantsMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<SlantsMove>> {
        crate::game::cell_steps(&self.cell, |i, _| self.sol[i], |i, v| SlantsMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let plural =
            |n: usize, one: &str, many: &str| if n == 1 { format!("{n} {one}") } else { format!("{n} {many}") };
        let mut s = format!(
            "{}, {}",
            plural(self.empty, "cell empty", "cells empty"),
            plural(self.off, "number off", "numbers off")
        );
        if self.empty == 0 && self.off == 0 && self.loop_now() {
            s.push_str(", the diagonals form a loop");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let m = MARGIN;
        let inner = View { x0: v.x0 - m, y0: v.y0 - m, x1: v.x1 - m, y1: v.y1 - m, scale: v.scale };
        let (x0, y0, x1, y1, s) = inner.cells(w, h);
        if x1 > x0 && y1 > y0 {
            c.rect(m + x0 as f32, m + y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        }
        if s > 1 {
            // Zoomed out: decided or not, one rectangle per run of decided cells.
            for y in (y0..y1).step_by(s) {
                let row = &self.cell[y * w..(y + 1) * w];
                let mut x = x0;
                while x < x1 {
                    if row[x] == 0 {
                        x += s;
                        continue;
                    }
                    let start = x;
                    while x < x1 && row[x] != 0 {
                        x += s;
                    }
                    c.rect(m + start as f32, m + y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, t.ink_soft);
                }
            }
        } else {
            if v.scale >= 5.0 {
                for x in x0..=x1 {
                    c.line(m + x as f32, m + y0 as f32, m + x as f32, m + y1 as f32, 0.0, t.grid);
                }
                for y in y0..=y1 {
                    c.line(m + x0 as f32, m + y as f32, m + x1 as f32, m + y as f32, 0.0, t.grid);
                }
            }
            let width = 0.14;
            let round = v.scale >= 6.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let d = self.cell[y * w + x];
                    if d == 0 {
                        continue;
                    }
                    let (fx, fy) = (m + x as f32, m + y as f32);
                    let (ax, ay, bx, by) =
                        if d == 1 { (fx, fy, fx + 1.0, fy + 1.0) } else { (fx + 1.0, fy, fx, fy + 1.0) };
                    c.line(ax, ay, bx, by, width, t.ink);
                    if round {
                        c.disc(ax, ay, width / 2.0, t.ink);
                        c.disc(bx, by, width / 2.0, t.ink);
                    }
                }
            }
            if v.scale >= 9.0 {
                let pw = w + 1;
                for py in y0..=y1 {
                    for px in x0..=x1 {
                        let p = py * pw + px;
                        let n = self.num[p];
                        if n < 0 {
                            continue;
                        }
                        let (cx, cy) = (m + px as f32, m + py as f32);
                        let (cnt, und) = (self.cnt[p] as i8, self.und[p] as i8);
                        let colour = if cnt > n || cnt + und < n {
                            t.err
                        } else if cnt == n {
                            t.ink_soft
                        } else {
                            t.ink
                        };
                        c.disc(cx, cy, 0.3, t.cell);
                        c.ring(cx, cy, 0.3, 0.05, colour);
                        c.num(cx, cy, 0.42, colour, n as u64);
                    }
                }
            }
        }
        let (fw, fh, e) = (w as f32, h as f32, 0.035);
        c.line(m - e, m, m + fw + e, m, 0.07, t.grid_bold);
        c.line(m - e, m + fh, m + fw + e, m + fh, 0.07, t.grid_bold);
        c.line(m, m - e, m, m + fh + e, 0.07, t.grid_bold);
        c.line(m + fw, m - e, m + fw, m + fh + e, 0.07, t.grid_bold);
        self.cursor.draw(v, t, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;
    use crate::key;
    use crate::{Button, Input, generate, load};

    fn clue_of(w: usize, h: usize, sol: &[u8], shown: &[bool]) -> Vec<i8> {
        counts(w, h, sol).iter().zip(shown).map(|(&n, &s)| if s { n as i8 } else { -1 }).collect()
    }

    /// Number of loop-free full assignments matching the shown numbers.
    fn brute(w: usize, h: usize, clue: &[i8]) -> usize {
        let n = w * h;
        let mut found = 0;
        for bits in 0u32..(1 << n) {
            let cells: Vec<u8> = (0..n).map(|i| 1 + (bits >> i & 1) as u8).collect();
            let cnt = counts(w, h, &cells);
            if clue.iter().zip(&cnt).all(|(&c, &k)| c < 0 || c as u8 == k) && !has_loop(w, h, &cells) {
                found += 1;
            }
        }
        found
    }

    #[test]
    fn generated_solutions_are_loop_free_and_numbers_match() {
        for (w, h) in [(3, 3), (5, 5), (8, 8), (12, 10), (30, 20)] {
            for seed in 0..4 {
                for hard in [false, true] {
                    let (sol, shown) = make(w, h, hard, &mut Rng::new(seed));
                    assert!(!has_loop(w, h, &sol));
                    assert!(sol.iter().all(|&v| v == 1 || v == 2));
                    assert!(shown.iter().any(|&s| s) && shown.iter().any(|&s| !s) || w * h > EASY_LIMIT);
                    let clue = clue_of(w, h, &sol, &shown);
                    assert!(solves(w, h, &clue, hard), "{w}x{h} seed {seed} hard={hard} not solvable");
                }
            }
        }
    }

    #[test]
    fn small_boards_have_one_solution() {
        for (w, h) in [(3, 3), (4, 3), (4, 4), (3, 5)] {
            for seed in 0..6 {
                for hard in [false, true] {
                    let (sol, shown) = make(w, h, hard, &mut Rng::new(seed));
                    let clue = clue_of(w, h, &sol, &shown);
                    assert_eq!(brute(w, h, &clue), 1, "{w}x{h} seed {seed} hard={hard}");
                }
            }
        }
    }

    #[test]
    fn hard_removes_at_least_as_many_numbers_on_average() {
        let mut shown = [0usize; 2];
        for seed in 0..6 {
            for (hard, total) in shown.iter_mut().enumerate() {
                *total += make(12, 10, hard == 1, &mut Rng::new(seed)).1.iter().filter(|&&s| s).count();
            }
        }
        println!("shown numbers easy {} hard {}", shown[0], shown[1]);
        assert!(shown[1] <= shown[0] + 6);
    }

    /// The point numbers shown by a description, row by row (-1 none).
    fn world(w: usize, desc: &[u8]) -> Vec<i8> {
        let mut r = Reader::new(desc);
        let (w2, h) = (r.range(3, 1500).unwrap(), r.range(3, 1500).unwrap());
        assert_eq!(w, w2);
        let sol_bits = r.take((w * h).div_ceil(8)).unwrap();
        let sol: Vec<u8> = (0..w * h).map(|i| 1 + (sol_bits[i / 8] >> (i % 8) & 1)).collect();
        let shown_bits = r.take(((w + 1) * (h + 1)).div_ceil(8)).unwrap();
        let shown: Vec<bool> = (0..(w + 1) * (h + 1)).map(|i| shown_bits[i / 8] >> (i % 8) & 1 == 1).collect();
        clue_of(w, h, &sol, &shown)
    }

    fn click(game: &mut dyn Game, x: usize, y: usize, button: Button) {
        let (fx, fy) = (x as f32 + 0.5 + MARGIN, y as f32 + 0.5 + MARGIN);
        game.input(&Input::Down { x: fx, y: fy, button });
        game.input(&Input::Up { x: fx, y: fy, button });
    }

    fn solution_of(w: usize, h: usize, desc: &[u8]) -> Vec<u8> {
        let mut r = Reader::new(desc);
        r.range(3, 1500).unwrap();
        r.range(3, 1500).unwrap();
        let bits = r.take((w * h).div_ceil(8)).unwrap();
        (0..w * h).map(|i| 1 + (bits[i / 8] >> (i % 8) & 1)).collect()
    }

    /// Clicks cell (x, y) until it shows `want`, leftwards or rightwards.
    fn set_by_clicks(game: &mut dyn Game, x: usize, y: usize, want: u8, right: bool) {
        // The cycle left is 0 -> 1 -> 2; right is 0 -> 2 -> 1. Start empty.
        let n = if right { [0, 2, 1][want as usize] } else { want };
        for _ in 0..n {
            click(game, x, y, if right { Button::Right } else { Button::Left });
        }
    }

    #[test]
    fn clicking_the_solution_wins() {
        let (w, h) = (8, 8);
        let desc = generate("slants", "w=8,h=8,diff=easy", "play").unwrap();
        let sol = solution_of(w, h, &desc);
        let mut game = load("slants", &desc).unwrap();
        assert!(!game.solved());
        for y in 0..h {
            for x in 0..w {
                assert!(!game.solved());
                set_by_clicks(&mut *game, x, y, sol[y * w + x], (x + y) % 2 == 0);
            }
        }
        assert!(game.solved(), "{}", game.status());
        assert_eq!(game.status(), "0 cells empty, 0 numbers off");
        click(&mut *game, 3, 3, Button::Left);
        assert!(!game.solved());
        click(&mut *game, 3, 3, Button::Right);
        assert!(game.solved());
        assert!(world(w, &desc).iter().any(|&n| n >= 0));
    }

    #[test]
    fn keys_alone_win() {
        let desc = generate("slants", "", "keys").unwrap();
        let sol = solution_of(8, 8, &desc);
        let mut game = load("slants", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for (i, &d) in sol.iter().enumerate() {
            assert!(!game.solved());
            press_at(&mut *game, 8, &mut at, i, if d == 1 { key::ENTER } else { 'x' as u32 });
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn full_grid_with_right_numbers_but_a_loop_does_not_win() {
        // 3x3, one tiny diamond in the middle-left plus filler, with no number shown at all:
        // every full assignment matches, so only the loop rule can reject it.
        let (w, h) = (3, 3);
        let mut cells = vec![1u8; 9];
        // Cells (0,0)=`/`, (1,0)=`\`, (0,1)=`\`, (1,1)=`/` make a diamond around point (1,1).
        cells[0] = 2;
        cells[1] = 1;
        cells[3] = 1;
        cells[4] = 2;
        assert!(has_loop(w, h, &cells));
        let mut loopy = Writer::new();
        loopy.var(3);
        loopy.var(3);
        loopy.bytes(&pack(cells.iter().map(|&v| v == 2)));
        loopy.bytes(&pack(std::iter::repeat_n(false, 16)));
        // A description holding a loop as its solution is refused.
        assert!(load("slants", &loopy.0).is_err());
        // A loop-free description with no numbers shown: play the loop by hand.
        let mut free = cells.clone();
        free[0] = 1;
        let mut ok = Writer::new();
        ok.var(3);
        ok.var(3);
        ok.bytes(&pack(free.iter().map(|&v| v == 2)));
        ok.bytes(&pack(std::iter::repeat_n(false, 16)));
        let mut game = load("slants", &ok.0).unwrap();
        for y in 0..h {
            for x in 0..w {
                set_by_clicks(&mut *game, x, y, cells[y * w + x], false);
            }
        }
        assert!(!game.solved());
        assert!(game.status().contains("loop"), "{}", game.status());
        click(&mut *game, 0, 0, Button::Left);
        click(&mut *game, 0, 0, Button::Left);
        assert!(game.solved());
    }

    #[test]
    fn corrupt_descriptions_fail() {
        assert!(load("slants", &[]).is_err());
        assert!(load("slants", &[3, 3, 0]).is_err());
    }

    #[test]
    fn largest_board_is_quick_and_valid() {
        let t = std::time::Instant::now();
        let mut rng = Rng::new(5);
        let (sol, shown) = make(1500, 1000, false, &mut rng);
        println!("1500x1000 in {:?}", t.elapsed());
        assert!(shown.iter().all(|&s| s));
        assert!(!has_loop(1500, 1000, &sol));
    }
}
