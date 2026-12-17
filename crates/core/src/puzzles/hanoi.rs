//! Tower of Hanoi: move all discs to the last peg, one top disc at a time,
//! never putting a larger disc on a smaller one.
//!
//! A position is the peg of every disc; every position is reachable from
//! every other, so generation is trivial: a tower on the first peg, or each
//! disc on a random peg.
//!
//! The least number of moves from the start is known for a tower (2^n − 1 on
//! three pegs, the Frame-Stewart number on more, the best known there) and,
//! on three pegs, from any position.

use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View,
    Writer,
};

pub struct Hanoi;

const MAX_DISCS: usize = 64;
const MIN_PEGS: usize = 3;
const MAX_PEGS: usize = 8;
/// World width given to each peg.
const SLOT: f32 = 4.0;
/// Height above the pegs, where a lifted disc hangs.
const LIFT: f32 = 1.5;
/// Height below the base line, for the peg numbers.
const FOOT: f32 = 1.0;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("discs", "Discs", 1, MAX_DISCS as i64, 5),
    ParamSpec::int("pegs", "Pegs", MIN_PEGS as i64, MAX_PEGS as i64, 3),
    ParamSpec::choice("start", "Start", &["tower", "random"], 0),
];

impl Puzzle for Hanoi {
    fn id(&self) -> &'static str {
        "hanoi"
    }
    fn name(&self) -> &'static str {
        "Tower of Hanoi"
    }
    fn blurb(&self) -> &'static str {
        "Move all the discs to the last peg without ever putting a larger disc on a smaller one."
    }
    fn help(&self) -> &'static str {
        "Click a peg to lift its top disc, then click another peg to drop it, or drag from peg to peg. \
         Clicking the same peg (or right-clicking) puts the disc back. Keys 1-8 act as clicks on the pegs. \
         The goal is the last peg, with the green base. The status compares your moves with the least \
         needed: exact on three pegs, the best known number for a tower on more pegs."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("3 discs", "discs=3,pegs=3,start=tower"),
            ("4 discs", "discs=4,pegs=3,start=tower"),
            ("5 discs", "discs=5,pegs=3,start=tower"),
            ("7 discs", "discs=7,pegs=3,start=tower"),
            ("8 discs, 4 pegs", "discs=8,pegs=4,start=tower"),
            ("10 discs, 4 pegs, random", "discs=10,pegs=4,start=random"),
            ("12 discs, 5 pegs", "discs=12,pegs=5,start=tower"),
            ("64 discs", "discs=64,pegs=3,start=tower"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (n, pegs) = (p.usize("discs"), p.usize("pegs"));
        // Peg of every disc, largest first.
        let mut at = vec![0u8; n];
        if p.get("start") == 1 {
            loop {
                at.iter_mut().for_each(|a| *a = rng.below(pegs) as u8);
                if at.iter().any(|&a| a as usize != pegs - 1) {
                    break;
                }
            }
        }
        let mut out = Writer::new();
        out.var(n as u64);
        out.var(pegs as u64);
        out.bytes(&at);
        // A tower start is fixed by the parameters; the tag keeps seeds apart.
        out.var(rng.next_u64());
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let n = r.range(1, MAX_DISCS)?;
        let pegs = r.range(MIN_PEGS, MAX_PEGS)?;
        let at = r.take(n)?;
        r.var()?;
        if at.iter().any(|&a| a as usize >= pegs) || at.iter().all(|&a| a as usize == pegs - 1) {
            return Err("puzzle description is corrupt".into());
        }
        Ok(Session::boxed(HanoiGame::new(pegs, at)))
    }
}

/// Least moves known for a tower of `n` discs on `pegs` pegs (Frame-Stewart).
fn frame_stewart(n: usize, pegs: usize) -> u128 {
    let mut row: Vec<u128> = (0..=n).map(|m| (1u128 << m) - 1).collect();
    for _ in MIN_PEGS..pegs {
        let mut next = vec![0u128; n + 1];
        for m in 1..=n {
            // Park the t smallest using every peg, move the rest without theirs.
            next[m] = if m == 1 { 1 } else { (1..m).map(|t| 2 * next[t] + row[m - t]).min().unwrap_or(1) };
        }
        row = next;
    }
    row[n]
}

/// Exact least moves on three pegs to gather everything on the last peg.
/// `at` is the peg of every disc, largest first.
fn three_peg_least(at: &[u8]) -> u128 {
    let mut target = 2u8;
    let mut cost = 0u128;
    for (i, &a) in at.iter().enumerate() {
        if a != target {
            // Gather the smaller ones on the spare peg, move this disc, bring them back.
            cost += 1u128 << (at.len() - 1 - i);
            target = 3 - a - target;
        }
    }
    cost
}

/// The "least ..." part of the status, fixed by the starting position.
fn least_text(pegs: usize, at: &[u8]) -> Option<String> {
    let n = at.len();
    let tower = at.iter().all(|&a| a == at[0]);
    if pegs == 3 {
        let least = three_peg_least(at);
        return Some(if least == u64::MAX as u128 { "least 2^64 \u{2212} 1".into() } else { format!("least {least}") });
    }
    tower.then(|| format!("best known {}", frame_stewart(n, pegs)))
}

enum HanoiMove {
    /// One disc from peg to peg; `back` when it takes a move back.
    Step { from: u8, to: u8, back: bool },
    /// Replace the whole position.
    All(Vec<Vec<u8>>),
}

struct HanoiGame {
    discs: usize,
    /// Disc sizes (1 is the smallest) on each peg, bottom first.
    pegs: Vec<Vec<u8>>,
    least: Option<String>,
    moves: u64,
    /// The peg whose top disc is lifted.
    held: Option<usize>,
    /// The peg where the current press lifted a disc, for dragging.
    press: Option<usize>,
}

impl HanoiGame {
    fn new(count: usize, at: &[u8]) -> Self {
        let n = at.len();
        let mut pegs = vec![Vec::new(); count];
        for (i, &a) in at.iter().enumerate() {
            pegs[a as usize].push((n - i) as u8);
        }
        HanoiGame { discs: n, pegs, least: least_text(count, at), moves: 0, held: None, press: None }
    }

    fn height(&self) -> f32 {
        (self.pegs.len() as f32 * SLOT * 0.45).max(7.0)
    }

    fn peg_at(&self, x: f32, y: f32) -> Option<usize> {
        let inside = x >= 0.0 && y >= 0.0 && y < self.height();
        let p = (x / SLOT) as usize;
        (inside && p < self.pegs.len()).then_some(p)
    }

    fn legal(&self, from: usize, to: usize) -> bool {
        match (self.pegs[from].last(), self.pegs[to].last()) {
            (Some(d), Some(under)) => from != to && d < under,
            (Some(_), None) => from != to,
            _ => false,
        }
    }

    /// Drop the lifted disc from `from` onto `to`, if the rules allow it.
    fn step(&self, from: usize, to: usize) -> Act<HanoiMove> {
        if self.legal(from, to) {
            Act::Move(HanoiMove::Step { from: from as u8, to: to as u8, back: false })
        } else {
            Act::None
        }
    }

    /// A click (or key) on peg `p`: lift, put back or drop.
    fn choose(&mut self, p: usize) -> Act<HanoiMove> {
        match self.held {
            None if self.pegs[p].is_empty() => Act::None,
            None => {
                self.held = Some(p);
                Act::Redraw
            }
            Some(h) if h == p => {
                self.held = None;
                Act::Redraw
            }
            Some(h) => self.step(h, p),
        }
    }
}

impl Rules for HanoiGame {
    type Move = HanoiMove;

    fn size(&self) -> (f32, f32) {
        (self.pegs.len() as f32 * SLOT, self.height())
    }

    fn input(&mut self, input: &Input) -> Act<HanoiMove> {
        match *input {
            Input::Down { x, y, button: Button::Left } => {
                self.press = None;
                let Some(p) = self.peg_at(x, y) else { return Act::None };
                let lifting = self.held.is_none();
                let act = self.choose(p);
                if lifting && self.held == Some(p) {
                    self.press = Some(p);
                }
                act
            }
            Input::Down { button: Button::Right, .. } => {
                self.press = None;
                if self.held.take().is_some() { Act::Redraw } else { Act::None }
            }
            Input::Up { x, y, button: Button::Left } => match (self.press.take(), self.peg_at(x, y)) {
                (Some(from), Some(to)) if self.held == Some(from) && from != to => self.step(from, to),
                _ => Act::None,
            },
            Input::Key(k) => match char::from_u32(k).and_then(|c| c.to_digit(10)) {
                Some(d) if d >= 1 && d as usize <= self.pegs.len() => self.choose(d as usize - 1),
                _ => Act::None,
            },
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: HanoiMove) -> HanoiMove {
        self.held = None;
        self.press = None;
        match mv {
            HanoiMove::Step { from, to, back } => {
                if let Some(d) = self.pegs[from as usize].pop() {
                    self.pegs[to as usize].push(d);
                }
                self.moves = if back { self.moves.saturating_sub(1) } else { self.moves + 1 };
                HanoiMove::Step { from: to, to: from, back: !back }
            }
            HanoiMove::All(new) => HanoiMove::All(std::mem::replace(&mut self.pegs, new)),
        }
    }

    fn solved(&self) -> bool {
        self.pegs.last().is_some_and(|p| p.len() == self.discs)
    }

    fn solve_move(&self) -> HanoiMove {
        let mut all = vec![Vec::new(); self.pegs.len()];
        all[self.pegs.len() - 1] = (1..=self.discs as u8).rev().collect();
        HanoiMove::All(all)
    }

    fn status(&self) -> String {
        let plural = if self.moves == 1 { "" } else { "s" };
        match &self.least {
            Some(least) => format!("{} move{plural}, {least}.", self.moves),
            None => format!("{} move{plural}.", self.moves),
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = self.size();
        let base = h - FOOT;
        let dh = ((base - LIFT - 0.3) / self.discs as f32).min(0.9);
        // A gap between discs, when there are pixels to show one.
        let gap = if dh * v.scale >= 5.0 { dh * 0.1 } else { 0.0 };
        let disc = |c: &mut Canvas, peg: usize, top: f32, height: f32, size: u8| {
            let width = SLOT * (0.22 + 0.7 * size as f32 / self.discs as f32);
            let x = (peg as f32 + 0.5) * SLOT - width / 2.0;
            c.rect(x, top, width, height, PALETTE[(size as usize - 1) % PALETTE.len()]);
            (x, width)
        };
        c.rect(0.0, 0.0, w, h, t.cell);
        c.line(0.1, base + 0.08, w - 0.1, base + 0.08, 0.16, t.grid_bold);
        let goal = (self.pegs.len() - 1) as f32 * SLOT;
        c.rect(goal + 0.1, base, SLOT - 0.2, 0.3, t.good);
        for (p, stack) in self.pegs.iter().enumerate() {
            let cx = (p as f32 + 0.5) * SLOT;
            c.line(cx, LIFT, cx, base, 0.16, t.ink_soft);
            if v.scale >= 9.0 {
                c.num(cx, base + 0.65, 0.5, t.ink_soft, p as u64 + 1);
            }
            let shown = stack.len() - (self.held == Some(p)) as usize;
            for (i, &size) in stack[..shown].iter().enumerate() {
                disc(c, p, base - (i + 1) as f32 * dh + gap, dh - gap, size);
            }
            if let Some(&size) = stack.get(shown) {
                let height = dh.max(0.35);
                let top = (LIFT - height) / 2.0;
                let (x, width) = disc(c, p, top, height, size);
                let (x1, y1) = (x + width, top + height);
                for (ax, ay, bx, by) in [(x, top, x1, top), (x, y1, x1, y1), (x, top, x, y1), (x1, top, x1, y1)] {
                    c.line(ax, ay, bx, by, 0.08, t.ink);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(discs: usize, pegs: usize, start: &str) -> Box<dyn Game> {
        let params = format!("discs={discs},pegs={pegs},start={start}");
        crate::load("hanoi", &crate::generate("hanoi", &params, "t").unwrap()).unwrap()
    }

    fn click(g: &mut dyn Game, peg: usize) -> bool {
        let (x, y) = ((peg as f32 + 0.5) * SLOT, 3.0);
        let a = g.input(&Input::Down { x, y, button: Button::Left });
        let b = g.input(&Input::Up { x, y, button: Button::Left });
        a || b
    }

    fn play(g: &mut dyn Game, n: usize, from: usize, to: usize, via: usize, count: &mut u64) {
        if n == 0 {
            return;
        }
        play(g, n - 1, from, via, to, count);
        assert!(!g.solved());
        assert!(click(g, from) && click(g, to));
        *count += 1;
        play(g, n - 1, via, to, from, count);
    }

    #[test]
    fn recursive_solution_wins() {
        for n in 1..=10 {
            let mut g = game(n, 3, "tower");
            let mut count = 0;
            play(&mut *g, n, 0, 2, 1, &mut count);
            assert!(g.solved());
            assert_eq!(count, (1 << n) - 1);
            let s = if count == 1 { "" } else { "s" };
            assert_eq!(g.status(), format!("{count} move{s}, least {count}."));
            assert!(g.undo());
            assert!(g.status().starts_with(&format!("{} move", count - 1)));
        }
    }

    #[test]
    fn larger_disc_stays_off_smaller() {
        let mut g = game(3, 3, "tower");
        assert!(click(&mut *g, 0) && click(&mut *g, 1));
        assert!(click(&mut *g, 0));
        assert!(!click(&mut *g, 1), "illegal drop keeps the disc lifted");
        assert!(g.status().starts_with("1 move,"));
        // Still lifted: dropping on the empty peg works.
        assert!(click(&mut *g, 2));
        assert!(g.status().starts_with("2 moves,"));
    }

    #[test]
    fn dragging_and_keys_move() {
        let mut g = game(3, 3, "tower");
        let button = Button::Left;
        g.input(&Input::Down { x: 2.0, y: 3.0, button });
        g.input(&Input::Drag { x: 6.0, y: 3.0, button });
        g.input(&Input::Up { x: 10.0, y: 3.0, button });
        assert!(g.status().starts_with("1 move,"));
        g.input(&Input::Key('1' as u32));
        g.input(&Input::Key('2' as u32));
        assert!(g.status().starts_with("2 moves,"));
    }

    #[test]
    fn three_peg_optimum_matches_search() {
        for n in 1..=6u32 {
            // A position is a base-3 number, the digit of weight 3^i being the peg of disc i (0 smallest).
            let total = 3usize.pow(n);
            let digit = |s: usize, i: u32| s / 3usize.pow(i) % 3;
            let mut dist = vec![usize::MAX; total];
            dist[total - 1] = 0;
            let mut queue = std::collections::VecDeque::from([total - 1]);
            while let Some(s) = queue.pop_front() {
                for from in 0..3 {
                    let Some(i) = (0..n).find(|&i| digit(s, i) == from) else { continue };
                    for to in 0..3 {
                        if to == from || (0..i).any(|j| digit(s, j) == to) {
                            continue;
                        }
                        let next = s + to * 3usize.pow(i) - from * 3usize.pow(i);
                        if dist[next] == usize::MAX {
                            dist[next] = dist[s] + 1;
                            queue.push_back(next);
                        }
                    }
                }
            }
            for (s, &d) in dist.iter().enumerate() {
                let at: Vec<u8> = (0..n).rev().map(|i| digit(s, i) as u8).collect();
                assert_eq!(three_peg_least(&at), d as u128);
            }
        }
    }

    #[test]
    fn known_numbers() {
        let four: Vec<u128> = (1..=8).map(|n| frame_stewart(n, 4)).collect();
        assert_eq!(four, [1, 3, 5, 9, 13, 17, 25, 33]);
        assert_eq!(game(64, 3, "tower").status(), "0 moves, least 2^64 \u{2212} 1.");
        assert_eq!(game(8, 4, "tower").status(), "0 moves, best known 33.");
        assert_eq!(game(10, 4, "random").status(), "0 moves.");
    }
}
