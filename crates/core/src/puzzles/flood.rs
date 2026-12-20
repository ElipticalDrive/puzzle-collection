//! Flood Fill: take over the whole board by repeatedly recolouring the area
//! you own, within a limit on the number of moves.
//!
//! You own the connected same-coloured area containing the top-left cell.
//! A move picks a colour: the owned area takes it and absorbs every adjacent
//! area of that colour. Everything is kept incrementally, so a move costs the
//! frontier (the cells next to the owned area) plus the cells it absorbs, and
//! never the size of the board:
//!
//! * `flag` marks each cell free, owned, or on the frontier;
//! * `frontier` lists the frontier cells, none of which wears the current colour;
//! * a fill absorbs the frontier cells of the chosen colour and floods on
//!   through free cells of that colour; the cells it met on the way become
//!   frontier. Its inverse lists the absorbed cells so that undo can disown
//!   them and repair the frontier around them.
//!
//! Generation colours the board at random, then plays a greedy solver (always
//! the colour that the most frontier cells wear) and sets the move limit to
//! the length of its game plus the "extra moves" parameter. The description
//! carries the cells and the greedy colour sequence.
//!
//! After a fill the new colour spreads over the old area as a wave from the
//! top-left cell (by distance in cells, x + y); the absorbed cells wear it
//! already. Undoing one fill sweeps the area back to its old colour the same
//! way; Restart and Solve show at once.

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct Flood;

const MAX_SIDE: usize = 2000;
const MAX_SLACK: usize = 1000;
/// How long the new colour takes to spread, whatever the board's size.
const SPREAD_MS: u32 = 200;
/// The mark on the top-left cell; dark in both themes, as it sits on a palette colour.
const MARK: u32 = 0x1B1C1F;

const FREE: u8 = 0;
const FRONTIER: u8 = 1;
const OWNED: u8 = 2;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 12),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 12),
    ParamSpec::int("c", "Colours", 3, 10, 6),
    ParamSpec::int("slack", "Extra moves", 0, MAX_SLACK as i64, 0),
];

impl Puzzle for Flood {
    fn id(&self) -> &'static str {
        "flood"
    }
    fn name(&self) -> &'static str {
        "Flood Fill"
    }
    fn blurb(&self) -> &'static str {
        "Flood the whole board with one colour from the top-left corner, within the move limit."
    }
    fn help(&self) -> &'static str {
        "You own the area of one colour around the top-left cell (marked with a ring). Click any cell, or press a \
         digit key (1-9, 0 for 10), to turn your area into that colour; it also absorbs every neighbouring area of \
         that colour. Own the whole board in no more moves than the limit. Going over the limit is not final: undo \
         or restart. Solve goes on from where you are, a colour to an undo step, if it finds a way within the limit \
         (not proven shortest), and else goes back to the start first."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Small, 4 colours", "w=8,h=8,c=4,slack=0"),
            ("Medium, 6 colours", "w=12,h=12,c=6,slack=0"),
            ("Large, 6 colours", "w=16,h=16,c=6,slack=0"),
            ("Wide, 8 colours", "w=24,h=24,c=8,slack=0"),
            ("Huge, 6 colours", "w=60,h=40,c=6,slack=0"),
            ("Vast, 8 colours", "w=400,h=300,c=8,slack=0"),
            ("Continental, 6 colours", "w=2000,h=1400,c=6,slack=0"),
        ]
    }

    fn animated(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h, c, slack) = (p.usize("w"), p.usize("h"), p.usize("c"), p.usize("slack"));
        let n = w * h;
        let mut grid: Vec<u8> = (0..n).map(|_| rng.below(c) as u8).collect();
        let mut game = Board::new(w, h, c, grid);
        while game.owned == n {
            // The start already owns everything: recolour one cell (a corner
            // cell next to owned ones is then always outside the area).
            grid = game.grid;
            grid[n - 1] = (grid[n - 1] + 1) % c as u8;
            game = Board::new(w, h, c, grid);
        }
        let mut seq: Vec<u8> = Vec::new();
        while game.owned < n {
            let best = game.greedy();
            game.fill(best);
            seq.push(best);
        }
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(c as u64);
        out.var((seq.len() + slack) as u64);
        out.var(seq.len() as u64);
        out.bytes(&game.grid);
        out.bytes(&seq);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

fn parse(desc: &[u8]) -> Result<FloodGame, String> {
    let mut r = Reader::new(desc);
    let w = r.range(2, MAX_SIDE)?;
    let h = r.range(2, MAX_SIDE)?;
    let c = r.range(3, 10)?;
    let limit = r.range(1, w * h + MAX_SLACK)?;
    let len = r.range(1, limit)?;
    if limit - len > MAX_SLACK {
        return Err("puzzle description is corrupt".into());
    }
    let grid = r.take(w * h)?.to_vec();
    let seq = r.take(len)?.to_vec();
    if grid.iter().chain(&seq).any(|&k| k as usize >= c) {
        return Err("puzzle description is corrupt".into());
    }
    Ok(FloodGame::new(Board::new(w, h, c, grid), limit, seq))
}

/// Up to four orthogonal neighbours of cell `i` on a `w`×`h` grid.
fn nbrs(i: usize, w: usize, h: usize) -> ([usize; 4], usize) {
    let (x, y) = (i % w, i / w);
    let mut out = [0usize; 4];
    let mut m = 0;
    if x > 0 {
        out[m] = i - 1;
        m += 1;
    }
    if x + 1 < w {
        out[m] = i + 1;
        m += 1;
    }
    if y > 0 {
        out[m] = i - w;
        m += 1;
    }
    if y + 1 < h {
        out[m] = i + w;
        m += 1;
    }
    (out, m)
}

/// The most positions kept at each move in [`Board::wide_way`], and the most
/// cells they may have together.
const BEAM: usize = 64;
const BEAM_CELLS: usize = 80_000;

/// The mutable position: cells, who owns what, and the frontier.
#[derive(Clone)]
struct Board {
    w: usize,
    h: usize,
    c: usize,
    /// The original colours (0-based); never changed.
    grid: Vec<u8>,
    flag: Vec<u8>,
    frontier: Vec<u32>,
    cur: u8,
    owned: usize,
    moves: usize,
}

impl Board {
    /// The start position: the area around the top-left cell is owned.
    fn new(w: usize, h: usize, c: usize, grid: Vec<u8>) -> Board {
        let mut flag = vec![FREE; w * h];
        flag[0] = FRONTIER;
        let cur = grid[0];
        let mut b = Board { w, h, c, grid, flag, frontier: vec![0], cur, owned: 0, moves: 0 };
        b.fill(cur);
        b.moves = 0;
        b
    }

    /// Own colour `k` too. Returns the cells absorbed, each once.
    fn fill(&mut self, k: u8) -> Vec<u32> {
        let mut absorbed: Vec<u32> = Vec::new();
        let mut keep = 0;
        for j in 0..self.frontier.len() {
            crate::work::tick(1);
            let i = self.frontier[j];
            if self.grid[i as usize] == k {
                self.flag[i as usize] = OWNED;
                absorbed.push(i);
            } else {
                self.frontier[keep] = i;
                keep += 1;
            }
        }
        self.frontier.truncate(keep);
        // The list of absorbed cells doubles as the work queue of the flood.
        let mut head = 0;
        while head < absorbed.len() {
            crate::work::tick(1);
            let (list, m) = nbrs(absorbed[head] as usize, self.w, self.h);
            head += 1;
            for &nb in &list[..m] {
                if self.flag[nb] == FREE {
                    if self.grid[nb] == k {
                        self.flag[nb] = OWNED;
                        absorbed.push(nb as u32);
                    } else {
                        self.flag[nb] = FRONTIER;
                        self.frontier.push(nb as u32);
                    }
                }
            }
        }
        self.owned += absorbed.len();
        self.cur = k;
        self.moves += 1;
        absorbed
    }

    /// The colour that the most frontier cells wear.
    fn greedy(&self) -> u8 {
        let mut count = [0usize; 10];
        for &i in &self.frontier {
            count[self.grid[i as usize] as usize] += 1;
        }
        let mut best = 0;
        for k in 1..self.c {
            if count[k] > count[best] {
                best = k;
            }
        }
        best as u8
    }

    /// The colours that own the board taken greedily, if at most `most`.
    fn greedy_way(&self, most: usize) -> Option<Vec<u8>> {
        let mut b = self.clone();
        let mut way = Vec::new();
        while b.owned < b.grid.len() {
            if way.len() == most {
                return None;
            }
            way.push(b.greedy());
            b.fill(way[way.len() - 1]);
        }
        Some(way)
    }

    /// The same, going on at every move from the few positions that own the
    /// most. For boards that are not too large.
    fn wide_way(&self, most: usize) -> Option<Vec<u8>> {
        let n = self.grid.len();
        let width = (BEAM_CELLS / n).min(BEAM);
        if width < 2 {
            return None;
        }
        let mut beam = vec![(self.clone(), Vec::new())];
        for _ in 0..most {
            let mut next: Vec<(Board, Vec<u8>)> = Vec::new();
            for (b, way) in &beam {
                let mut near = [false; 10];
                b.frontier.iter().for_each(|&i| near[b.grid[i as usize] as usize] = true);
                for k in (0..self.c as u8).filter(|&k| near[k as usize]) {
                    let mut to = b.clone();
                    to.fill(k);
                    let way = [way.as_slice(), &[k]].concat();
                    if to.owned == n {
                        return Some(way);
                    }
                    next.push((to, way));
                }
            }
            // The same colours in another order often come to the same.
            let key = |b: &Board| (n - b.owned, usize::MAX - b.frontier.len(), b.cur);
            next.sort_by_key(|(b, _)| key(b));
            next.dedup_by_key(|(b, _)| key(b));
            next.truncate(width);
            beam = next;
        }
        None
    }

    fn touches_owned(&self, i: usize) -> bool {
        let (list, m) = nbrs(i, self.w, self.h);
        list[..m].iter().any(|&nb| self.flag[nb] == OWNED)
    }

    /// Undo a fill: disown `absorbed`, restore the colour, repair the frontier.
    fn revert(&mut self, prev: u8, absorbed: &[u32]) {
        for &a in absorbed {
            self.flag[a as usize] = FREE;
        }
        self.owned -= absorbed.len();
        for &a in absorbed {
            if self.touches_owned(a as usize) {
                self.flag[a as usize] = FRONTIER;
                self.frontier.push(a);
            }
        }
        for &a in absorbed {
            let (list, m) = nbrs(a as usize, self.w, self.h);
            for &nb in &list[..m] {
                if self.flag[nb] == FRONTIER && !self.touches_owned(nb) {
                    self.flag[nb] = FREE;
                }
            }
        }
        let flag = &self.flag;
        self.frontier.retain(|&i| flag[i as usize] == FRONTIER);
        self.cur = prev;
        self.moves -= 1;
    }
}

struct FloodGame {
    board: Board,
    /// The most moves allowed.
    limit: usize,
    /// The greedy solver's colours; its length is what `limit` is built on.
    seq: Vec<u8>,
    /// The largest x + y among the owned cells.
    far: usize,
    /// The last move's fill or its undoing, for showing it; `None` after Solve.
    spread: Option<Spread>,
    /// One bit a cell, set for those in `spread.fresh`: a frame asks for every
    /// cell in view, which hashing is too slow for.
    fresh: Vec<u64>,
    /// Between moves nobody looks at, which need no `spread`.
    batch: bool,
}

struct Spread {
    /// The colour the area wore before.
    from: u8,
    /// The largest x + y of the area as it was.
    far: usize,
    /// The cells just absorbed: they wore the new colour before the move.
    /// Empty when the move undid a fill.
    fresh: Vec<u32>,
}

/// Everything a move can change, for the bulk move behind "Solve".
struct Snap {
    flag: Vec<u8>,
    frontier: Vec<u32>,
    cur: u8,
    owned: usize,
    moves: usize,
    far: usize,
}

enum FloodMove {
    Fill(u8),
    /// The colour and reach to return to, and the cells to disown.
    Revert(u8, usize, Vec<u32>),
    Restore(Box<Snap>),
}

impl FloodGame {
    fn new(board: Board, limit: usize, seq: Vec<u8>) -> FloodGame {
        let w = board.w;
        // Only here, at loading, is the whole board looked at.
        let far = (0..board.flag.len()).filter(|&i| board.flag[i] == OWNED).map(|i| i % w + i / w).max();
        let fresh = vec![0; board.grid.len().div_ceil(64)];
        FloodGame { far: far.unwrap_or(0), board, limit, seq, spread: None, fresh, batch: false }
    }

    /// Replace the wave to show, keeping the bits of its fresh cells: costs the
    /// cells of the old one and the new one.
    fn set_spread(&mut self, spread: Option<Spread>) {
        for &i in self.spread.iter().flat_map(|s| &s.fresh) {
            self.fresh[i as usize / 64] = 0;
        }
        for &i in spread.iter().flat_map(|s| &s.fresh) {
            self.fresh[i as usize / 64] |= 1 << (i % 64);
        }
        self.spread = spread;
    }

    fn is_fresh(&self, i: usize) -> bool {
        self.fresh[i / 64] & (1 << (i % 64)) != 0
    }

    /// The colour a cell shows right now.
    fn shown(&self, i: usize) -> u8 {
        if self.board.flag[i] == OWNED { self.board.cur } else { self.board.grid[i] }
    }

    fn fill_for(&self, k: u8) -> Act<FloodMove> {
        if k == self.board.cur || k as usize >= self.board.c { Act::None } else { Act::Move(FloodMove::Fill(k)) }
    }
}

impl Rules for FloodGame {
    type Move = FloodMove;

    fn size(&self) -> (f32, f32) {
        (self.board.w as f32, self.board.h as f32)
    }

    fn label(&self, mv: &FloodMove) -> Option<String> {
        let FloodMove::Fill(k) = *mv else { return None };
        Some(format!("fill colour {}", u32::from(k) + 1))
    }

    fn input(&mut self, input: &Input) -> Act<FloodMove> {
        match *input {
            Input::Down { x, y, button: Button::Left } => match cell_at(x, y, self.board.w, self.board.h) {
                Some(i) => self.fill_for(self.shown(i)),
                None => Act::None,
            },
            Input::Key(k) => match char::from_u32(k).and_then(|ch| ch.to_digit(10)) {
                Some(0) => self.fill_for(9),
                Some(d) => self.fill_for(d as u8 - 1),
                None => Act::None,
            },
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: FloodMove) -> FloodMove {
        match mv {
            FloodMove::Fill(k) => {
                let (from, far) = (self.board.cur, self.far);
                let absorbed = self.board.fill(k);
                let w = self.board.w;
                self.far = absorbed.iter().map(|&i| i as usize % w + i as usize / w).fold(far, usize::max);
                self.set_spread((!self.batch).then(|| Spread { from, far, fresh: absorbed.clone() }));
                FloodMove::Revert(from, far, absorbed)
            }
            FloodMove::Revert(prev, far, absorbed) => {
                let was = self.board.cur;
                self.board.revert(prev, &absorbed);
                self.far = far;
                self.set_spread(Some(Spread { from: was, far, fresh: Vec::new() }));
                FloodMove::Fill(was)
            }
            FloodMove::Restore(s) => {
                let b = &mut self.board;
                let old = Snap {
                    flag: std::mem::replace(&mut b.flag, s.flag),
                    frontier: std::mem::replace(&mut b.frontier, s.frontier),
                    cur: b.cur,
                    owned: b.owned,
                    moves: b.moves,
                    far: self.far,
                };
                (b.cur, b.owned, b.moves) = (s.cur, s.owned, s.moves);
                self.far = s.far;
                self.set_spread(None);
                FloodMove::Restore(Box::new(old))
            }
        }
    }

    fn solved(&self) -> bool {
        self.board.owned == self.board.grid.len() && self.board.moves <= self.limit
    }

    fn solve_move(&self) -> FloodMove {
        let n = self.board.grid.len();
        FloodMove::Restore(Box::new(Snap {
            flag: vec![OWNED; n],
            frontier: Vec::new(),
            cur: *self.seq.last().expect("a description has a colour sequence"),
            owned: n,
            moves: self.seq.len(),
            far: self.board.w + self.board.h - 2,
        }))
    }

    /// The shortest way found within the limit, else back to the start and the
    /// stored one from there.
    fn solve_steps(&self) -> Option<Vec<FloodMove>> {
        let b = &self.board;
        // Owning it all too late leaves nothing to go on with.
        let left = if b.owned < b.grid.len() { self.limit.saturating_sub(b.moves) } else { 0 };
        let plain = b.greedy_way(left).filter(|way| !way.is_empty());
        let most = plain.as_ref().map_or(left, |way| way.len() - 1);
        if let Some(way) = b.wide_way(most).or(plain) {
            return Some(way.into_iter().map(FloodMove::Fill).collect());
        }
        let start = FloodGame::new(Board::new(b.w, b.h, b.c, b.grid.clone()), self.limit, Vec::new());
        let FloodGame { board, far, .. } = start;
        let mut end = board.clone();
        self.seq.iter().for_each(|&k| drop(end.fill(k)));
        if end.owned < end.grid.len() {
            return None;
        }
        let Board { flag, frontier, cur, owned, moves, .. } = board;
        let back = FloodMove::Restore(Box::new(Snap { flag, frontier, cur, owned, moves, far }));
        Some([back].into_iter().chain(self.seq.iter().map(|&k| FloodMove::Fill(k))).collect())
    }

    fn batch(&mut self, on: bool) {
        self.batch = on;
    }

    fn status(&self) -> String {
        let mut s = format!("moves {} of {}", self.board.moves, self.limit);
        if self.board.moves > self.limit {
            s.push_str(", over the limit: undo or restart");
        }
        s
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 1.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.spread.is_some() { SPREAD_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, t);
    }
}

impl FloodGame {
    /// The board with the last move's colour `done` (0..=1) of the way across
    /// the area it had; costs what a still draw does.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        // Owned cells at this x + y or beyond still wear the old colour.
        let wave = self.spread.as_ref().filter(|_| done < 1.0).map(|s| (s, (done * (s.far + 1) as f32) as usize));
        let (w, h) = (self.board.w, self.board.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        // One rectangle per horizontal run of equal shown colour.
        for y in (y0..y1).step_by(s) {
            let colour = |x: usize| {
                crate::work::tick(1);
                let i = y * w + x;
                match wave {
                    Some((sp, front)) if x + y >= front && self.board.flag[i] == OWNED && !self.is_fresh(i) => sp.from,
                    _ => self.shown(i),
                }
            };
            let mut x = x0;
            while x < x1 {
                let k = colour(x);
                let start = x;
                x += s;
                while x < x1 && colour(x) == k {
                    x += s;
                }
                c.rect(start as f32, y as f32, (x.min(w) - start) as f32, s.min(h - y) as f32, PALETTE[k as usize]);
            }
        }
        if s == 1 && v.scale >= 8.0 && x0 == 0 && y0 == 0 {
            c.ring(0.5, 0.5, 0.26, 0.08, MARK);
        }
        c.frame(t, w, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn make(params: &str, seed: &str) -> (Vec<u8>, FloodGame) {
        let desc = crate::generate("flood", params, seed).unwrap();
        let game = parse(&desc).unwrap();
        (desc, game)
    }

    /// Whether flags, frontier and counters agree with the colours.
    fn check(b: &Board) {
        let (w, h) = (b.w, b.h);
        let mut owned = 0;
        let mut listed = HashSet::new();
        for &i in &b.frontier {
            assert!(listed.insert(i), "frontier lists {i} twice");
        }
        for i in 0..w * h {
            match b.flag[i] {
                OWNED => {
                    owned += 1;
                }
                FRONTIER => {
                    assert!(listed.contains(&(i as u32)), "frontier cell {i} not listed");
                    assert!(b.touches_owned(i), "frontier cell {i} touches nothing owned");
                    assert_ne!(b.grid[i], b.cur, "frontier cell {i} wears the current colour");
                }
                _ => {
                    assert!(!listed.contains(&(i as u32)));
                    assert!(!b.touches_owned(i), "free cell {i} touches the owned area");
                }
            }
        }
        assert_eq!(owned, b.owned);
        assert_eq!(listed.len(), b.frontier.len());
        assert_eq!(b.flag.iter().filter(|&&f| f == FRONTIER).count(), listed.len());
    }

    fn sorted(b: &Board) -> (Vec<u8>, Vec<u32>, u8, usize, usize) {
        let mut f = b.frontier.clone();
        f.sort_unstable();
        (b.flag.clone(), f, b.cur, b.owned, b.moves)
    }

    #[test]
    fn greedy_sequence_owns_the_board_in_exactly_the_limit() {
        for (params, slack) in
            [("w=8,h=8,c=4", 0), ("w=12,h=12,c=6", 0), ("w=20,h=14,c=10,slack=5", 5), ("w=2,h=2,c=3", 0)]
        {
            for seed in 0..8 {
                let (_, mut g) = make(params, &seed.to_string());
                check(&g.board);
                assert!(!g.solved());
                assert_eq!(g.limit, g.seq.len() + slack);
                let n = g.board.grid.len();
                for (step, &k) in g.seq.clone().iter().enumerate() {
                    assert!(g.board.owned < n, "owned everything after {step} of {} moves", g.seq.len());
                    g.board.fill(k);
                    check(&g.board);
                }
                assert_eq!(g.board.owned, n);
                assert_eq!(g.board.moves, g.seq.len());
                assert!(g.solved());
            }
        }
    }

    #[test]
    fn the_start_never_owns_everything() {
        for seed in 0..60 {
            let (_, g) = make("w=2,h=2,c=3", &seed.to_string());
            assert!(g.board.owned < 4);
        }
    }

    /// Click on a cell that currently shows colour `k` (a free cell of that colour).
    fn click_for(g: &FloodGame, k: u8) -> (f32, f32) {
        let i = (0..g.board.grid.len()).find(|&i| g.board.flag[i] != OWNED && g.board.grid[i] == k).unwrap();
        ((i % g.board.w) as f32 + 0.5, (i / g.board.w) as f32 + 0.5)
    }

    fn play(game: &mut dyn Game, mirror: &mut FloodGame, k: u8, how: usize) {
        if how.is_multiple_of(2) {
            let (x, y) = click_for(mirror, k);
            assert!(game.input(&Input::Down { x, y, button: Button::Left }));
            game.input(&Input::Up { x, y, button: Button::Left });
        } else {
            let key = if k == 9 { b'0' } else { b'1' + k };
            assert!(game.input(&Input::Key(key as u32)));
        }
        mirror.apply(FloodMove::Fill(k));
    }

    #[test]
    fn playing_the_greedy_sequence_through_input_solves() {
        for (params, seed) in [("w=12,h=12,c=6", "a"), ("w=16,h=16,c=10", "b"), ("w=9,h=7,c=3,slack=3", "c")] {
            let (desc, mut mirror) = make(params, seed);
            let mut game = crate::load("flood", &desc).unwrap();
            let seq = mirror.seq.clone();
            for (step, &k) in seq.iter().enumerate() {
                assert!(!game.solved());
                assert!(!game.status().contains("over"), "{}", game.status());
                play(&mut *game, &mut mirror, k, step);
            }
            assert!(game.solved(), "{}", game.status());
            assert_eq!(game.status(), format!("moves {} of {}", seq.len(), mirror.limit));
        }
    }

    #[test]
    fn a_wasted_move_first_ends_unsolved_and_undo_recovers() {
        let mut found = false;
        for seed in 0..40 {
            let (desc, mut mirror) = make("w=16,h=16,c=10", &seed.to_string());
            let b = &mirror.board;
            let wasted = (0..10u8).find(|&k| {
                k != b.cur
                    && !b.frontier.iter().any(|&i| b.grid[i as usize] == k)
                    && (0..b.grid.len()).any(|i| b.flag[i] != OWNED && b.grid[i] == k)
            });
            let Some(wasted) = wasted else { continue };
            found = true;
            let mut game = crate::load("flood", &desc).unwrap();
            play(&mut *game, &mut mirror, wasted, 0);
            let seq = mirror.seq.clone();
            for (step, &k) in seq.iter().enumerate() {
                play(&mut *game, &mut mirror, k, step);
            }
            assert_eq!(mirror.board.owned, mirror.board.grid.len());
            assert!(!game.solved());
            assert!(game.status().contains("over the limit: undo or restart"), "{}", game.status());
            assert!(game.undo());
            assert!(!game.status().contains("over"));
            break;
        }
        assert!(found, "no seed had a colour absent from the frontier");
    }

    #[test]
    fn fill_then_undo_restores_flags_and_frontier() {
        let (_, mut g) = make("w=24,h=24,c=6", "undo");
        let mut rng = Rng::new(7);
        for _ in 0..40 {
            let before = sorted(&g.board);
            let k = (g.board.cur + 1 + rng.below(g.board.c - 1) as u8) % g.board.c as u8;
            let inv = g.apply(FloodMove::Fill(k));
            check(&g.board);
            let FloodMove::Revert(_, _, ref absorbed) = inv else { panic!("a fill's inverse is a revert") };
            let mut first = absorbed.clone();
            first.sort_unstable();
            // Revert and fill again: the same cells are absorbed.
            let again = g.apply(inv);
            check(&g.board);
            assert_eq!(sorted(&g.board), before);
            let FloodMove::Fill(k2) = again else { panic!("a revert's inverse is a fill") };
            assert_eq!(k2, k);
            let FloodMove::Revert(_, _, absorbed) = g.apply(FloodMove::Fill(k2)) else { panic!() };
            let mut second = absorbed;
            second.sort_unstable();
            assert_eq!(first, second);
        }
    }

    #[test]
    fn a_long_game_undone_step_by_step_matches_every_earlier_state() {
        let (_, mut g) = make("w=30,h=20,c=5", "walk");
        let mut states = Vec::new();
        let mut inverses = Vec::new();
        for &k in &g.seq.clone() {
            states.push(sorted(&g.board));
            inverses.push(g.apply(FloodMove::Fill(k)));
        }
        while let Some(inv) = inverses.pop() {
            g.apply(inv);
            check(&g.board);
            assert_eq!(sorted(&g.board), states.pop().unwrap());
        }
    }

    #[test]
    fn a_move_on_the_largest_board_does_not_scan_it() {
        let (w, h, c) = (2000, 1400, 6);
        let mut rng = Rng::new(3);
        let grid: Vec<u8> = (0..w * h).map(|_| rng.below(c) as u8).collect();
        let mut g = Board::new(w, h, c, grid);
        let ones = g.flag.iter().filter(|&&f| f == OWNED).count();
        assert!(ones < 1000);
        for _ in 0..20 {
            let k = (g.cur + 1) % c as u8;
            let border = g.frontier.len();
            let (absorbed, done) = crate::work::counted(|| g.fill(k));
            assert!(absorbed.len() < 10_000);
            // A fill looks at the frontier it had and at the cells it takes,
            // never at the rest of the board.
            crate::work::within(done, 1, border + absorbed.len());
        }
    }

    #[test]
    fn a_frame_of_the_wave_on_the_largest_board_costs_what_is_in_view() {
        let (_, mut g) = make("w=2000,h=1400,c=6", "wave");
        let seq = g.seq.clone();
        g.batch(true);
        seq[..seq.len() - 1].iter().for_each(|&k| drop(g.apply(FloodMove::Fill(k))));
        g.batch(false);
        g.apply(FloodMove::Fill(seq[seq.len() - 1]));
        assert_eq!(g.board.owned, g.board.grid.len());
        let fit = View { x0: 0.0, y0: 0.0, x1: 2000.0, y1: 1400.0, scale: 0.7714 };
        let near = View { x0: 900.0, y0: 600.0, x1: 996.0, y1: 654.0, scale: 20.0 };
        for v in [fit, near] {
            let (x0, y0, x1, y1, s) = v.cells(2000, 1400);
            let samples = (x1 - x0).div_ceil(s) * (y1 - y0).div_ceil(s);
            let mut c = Canvas::default();
            for t in [0.0, 0.5, 0.99] {
                c.clear();
                let ((), done) = crate::work::counted(|| g.paint(&v, &Theme::LIGHT, &mut c, t));
                // Every sampled cell once, and once more where a run ends.
                crate::work::within(done, 1, samples + c.cmds.len() / 6);
            }
        }
    }

    fn picture(g: &dyn Game, t: Option<f32>) -> Vec<f32> {
        let (w, h) = g.size();
        let view = View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 20.0 };
        let mut c = Canvas::default();
        match t {
            Some(t) => g.draw_anim(&view, &Theme::LIGHT, &mut c, t),
            None => g.draw(&view, &Theme::LIGHT, &mut c),
        }
        c.cmds
    }

    #[test]
    fn a_fill_spreads_from_the_picture_before_it_to_the_one_after() {
        assert!(Flood.animated());
        for seed in 0..8 {
            let (desc, g) = make("w=12,h=12,c=6", &seed.to_string());
            let mut game = crate::load("flood", &desc).unwrap();
            assert_eq!(game.anim_ms(), 0);
            for &k in &g.seq {
                let before = picture(&*game, None);
                assert!(game.input(&Input::Key((b'1' + k) as u32)));
                assert_eq!(game.anim_ms(), SPREAD_MS);
                let after = picture(&*game, None);
                assert_eq!(picture(&*game, Some(0.0)), before);
                assert_ne!(picture(&*game, Some(0.0)), picture(&*game, Some(1.0)));
                assert_eq!(picture(&*game, Some(1.0)), after);
            }
            let before = picture(&*game, None);
            assert!(game.undo());
            assert_eq!(game.anim_ms(), SPREAD_MS);
            assert_eq!(picture(&*game, Some(0.0)), before);
            assert_eq!(picture(&*game, Some(1.0)), picture(&*game, None));
            assert!(game.redo());
            assert_eq!(game.anim_ms(), SPREAD_MS);
            assert!(game.restart());
            assert_eq!(game.anim_ms(), 0);
            assert!(game.solve());
            assert_eq!(game.anim_ms(), 0);
        }
    }

    #[test]
    fn corrupt_descriptions_are_refused() {
        let (desc, _) = make("w=8,h=8,c=4", "x");
        assert!(parse(&desc).is_ok());
        assert!(parse(&desc[..desc.len() - 1]).is_err());
        let mut bad = desc.clone();
        *bad.last_mut().unwrap() = 9;
        assert!(parse(&bad).is_err());
        assert!(cell_at(-1.0, 0.0, 8, 8).is_none());
    }

    #[test]
    fn solve_goes_on_within_the_limit_or_from_the_start() {
        use crate::puzzles::rowshift::solve_after;
        let key = |k: u8| Input::Key((b'1' + k) as u32);
        for seed in 0..8 {
            let (desc, g) = make("w=14,h=12,c=6,slack=0", &seed.to_string());
            let (entries, moves) = solve_after("flood", "", &desc, &[]);
            assert!(entries == moves && moves <= g.limit);
            // On the stored way there is at most the rest of it to go.
            let half: Vec<Input> = g.seq[..g.seq.len() / 2].iter().map(|&k| key(k)).collect();
            assert!(solve_after("flood", "", &desc, &half).0 <= g.seq.len() - half.len());
            // Colours wasted until no way is left: back to the start, and the stored way.
            let wasted: Vec<Input> =
                (0..g.limit).map(|i| key([g.board.cur, (g.board.cur + 1) % 6][(i + 1) % 2])).collect();
            assert_eq!(solve_after("flood", "", &desc, &wasted).0, 1 + g.seq.len());
        }
    }

    #[test]
    fn solve_from_a_board_owned_too_late_starts_again() {
        use crate::puzzles::rowshift::solve_after;
        let (desc, g) = make("w=6,h=6,c=3,slack=0", "late");
        let wasted = (0..40).map(|i| Input::Key(b'1' as u32 + i % 3));
        assert_eq!(solve_after("flood", "", &desc, &wasted.collect::<Vec<_>>()).0, 1 + g.seq.len());
    }

    /// `cargo test --release -p efpc-core wave_frame_times -- --ignored --nocapture`
    #[test]
    #[ignore = "a timing, not a check"]
    fn wave_frame_times() {
        let (_, mut g) = make("w=2000,h=1400,c=6", "wave");
        let seq = g.seq.clone();
        println!("{} moves", seq.len());
        let views = [
            ("fit 1920x1080", View { x0: -36.0 - 228.0, y0: 0.0, x1: 2264.0, y1: 1400.0, scale: 0.7714 }),
            ("2 px a cell", View { x0: 500.0, y0: 400.0, x1: 1460.0, y1: 940.0, scale: 2.0 }),
            ("20 px a cell", View { x0: 900.0, y0: 600.0, x1: 996.0, y1: 654.0, scale: 20.0 }),
        ];
        let mut c = Canvas::default();
        let mut time = |g: &FloodGame, what: &str| {
            for (name, v) in &views {
                let mut ms = [0.0; 4];
                for (slot, done) in ms.iter_mut().zip([1.0, 0.05, 0.5, 0.95]) {
                    let start = std::time::Instant::now();
                    for _ in 0..10 {
                        c.clear();
                        g.paint(v, &Theme::LIGHT, &mut c, done);
                    }
                    *slot = start.elapsed().as_secs_f64() * 100.0;
                }
                println!(
                    "{what}, {name}: still {:.2} ms, moving {:.2} {:.2} {:.2} ms, {} commands",
                    ms[0],
                    ms[1],
                    ms[2],
                    ms[3],
                    c.cmds.len() / 6
                );
            }
        };
        for (step, &k) in seq.iter().enumerate() {
            let start = std::time::Instant::now();
            let inverse = g.apply(FloodMove::Fill(k));
            let took = start.elapsed();
            if step + 3 >= seq.len() || step == seq.len() / 2 {
                println!("move {step}: owned {}, applied in {took:.2?}", g.board.owned);
                time(&g, "fill");
                let redo = g.apply(inverse);
                time(&g, "undo");
                g.apply(redo);
            }
        }
    }
}
