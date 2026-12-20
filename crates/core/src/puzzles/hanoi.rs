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

const MAX_DISCS: usize = 100;
const MIN_PEGS: usize = 3;
const MAX_PEGS: usize = 10;
/// World width given to each peg.
const SLOT: f32 = 4.0;
/// Height above the pegs, where a lifted disc hangs.
const LIFT: f32 = 1.5;
/// Height below the base line, for the peg numbers.
const FOOT: f32 = 1.0;
/// How long a disc takes from peg to peg.
const MOVE_MS: u32 = 180;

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
    fn animated(&self) -> bool {
        true
    }
    fn blurb(&self) -> &'static str {
        "Move all the discs to the last peg without ever putting a larger disc on a smaller one."
    }
    fn help(&self) -> &'static str {
        "Click a peg to lift its top disc, then click another peg to drop it, or drag from peg to peg. \
         Clicking the same peg (or right-clicking) puts the disc back. Keys 1-9 and 0 (the tenth) act as clicks on the pegs. \
         The goal is the last peg, with the green base. The status compares your moves with the least \
         needed: exact on three pegs, the best known number for a tower on more pegs. \
         Solve moves one disc at a time from where you are, unless that takes over a million moves; \
         the way is good but not proven shortest."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4 discs", "discs=4,pegs=3,start=tower"),
            ("3 discs", "discs=3,pegs=3,start=tower"),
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

/// The longest way that is shown step by step.
const MAX_WAY: usize = 1 << 20;

/// `[p][n]`: how many of the smallest of n discs to park when a tower moves
/// with p pegs to use, for the fewest moves known (Frame-Stewart).
fn splits(discs: usize, pegs: usize) -> Vec<Vec<usize>> {
    let mut cost: Vec<u128> = (0..=discs).map(|n| (1u128 << n) - 1).collect();
    let mut table = vec![Vec::new(); MIN_PEGS];
    table.push((0..=discs).map(|n| n.saturating_sub(1)).collect());
    for _ in MIN_PEGS..pegs {
        let mut next = vec![0u128, 1];
        let mut row = vec![0, 0];
        for n in 2..=discs {
            let (least, t) = (1..n).map(|t| (2 * next[t] + cost[n - t], t)).min().unwrap_or((1, 0));
            next.push(least);
            row.push(t);
        }
        cost = next;
        table.push(row);
    }
    table
}

/// Finds a way to the last peg from any position. Pegs holding only larger
/// discs are as good as empty.
struct Way {
    pegs: usize,
    split: Vec<Vec<usize>>,
    /// The peg of every disc, smallest first.
    at: Vec<usize>,
    steps: Vec<HanoiMove>,
}

impl Way {
    /// Like all here: false if the way gets longer than [`MAX_WAY`].
    fn step(&mut self, disc: usize, to: usize) -> bool {
        let from = std::mem::replace(&mut self.at[disc], to);
        self.steps.push(HanoiMove::Step { from: from as u8, to: to as u8, back: false });
        self.steps.len() <= MAX_WAY
    }

    fn others(&self, a: usize, b: usize) -> Vec<usize> {
        (0..self.pegs).filter(|&p| p != a && p != b).collect()
    }

    /// Move the discs `lo..hi`, a tower on `from`, to `to` by way of `spare`.
    fn tower(&mut self, lo: usize, hi: usize, from: usize, to: usize, spare: &[usize]) -> bool {
        if hi - lo <= 1 {
            return hi == lo || self.step(lo, to);
        }
        let mid = lo + self.split[spare.len() + 2][hi - lo];
        let (park, rest) = (spare[0], &spare[1..]);
        self.tower(lo, mid, from, park, &[rest, &[to]].concat())
            && self.tower(mid, hi, from, to, rest)
            && self.tower(lo, mid, park, to, &[rest, &[from]].concat())
    }

    /// Bring the `n` smallest discs, wherever they are, together on `to`.
    fn gather(&mut self, mut n: usize, to: usize) -> bool {
        while n > 0 && self.at[n - 1] == to {
            n -= 1;
        }
        if n == 0 {
            return true;
        }
        let from = self.at[n - 1];
        if self.at[..n].iter().all(|&p| p == from) {
            return self.tower(0, n, from, to, &self.others(from, to));
        }
        // Park the smaller ones where the largest of them is, if it is out of the way.
        let spare = self.others(from, to);
        let park = if spare.contains(&self.at[n - 2]) { self.at[n - 2] } else { spare[0] };
        self.gather(n - 1, park) && self.step(n - 1, to) && self.tower(0, n - 1, park, to, &self.others(park, to))
    }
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
    /// The last move, for its animation.
    last: Option<Moved>,
}

/// The top disc of `to` came from `from`, `lifted` if it already hung there.
#[derive(Clone, Copy)]
struct Moved {
    from: u8,
    to: u8,
    lifted: bool,
}

impl HanoiGame {
    fn new(count: usize, at: &[u8]) -> Self {
        let n = at.len();
        let mut pegs = vec![Vec::new(); count];
        for (i, &a) in at.iter().enumerate() {
            pegs[a as usize].push((n - i) as u8);
        }
        HanoiGame { discs: n, pegs, least: least_text(count, at), moves: 0, held: None, press: None, last: None }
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
                // Lifting the disc that is still in motion ends the motion.
                self.last = self.last.filter(|m| m.to as usize != p);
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

    /// The board with the disc of the last move `t` of its way done, or at rest.
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, motion: Option<f32>) {
        let (w, h) = self.size();
        let base = h - FOOT;
        let dh = ((base - LIFT - 0.3) / self.discs as f32).min(0.9);
        // A gap between discs, when there are pixels to show one.
        let gap = if dh * v.scale >= 5.0 { dh * 0.1 } else { 0.0 };
        // Height of a disc off the pegs, thick enough to be seen.
        let hung = dh.max(0.35);
        let centre = |peg: usize| (peg as f32 + 0.5) * SLOT;
        let disc = |c: &mut Canvas, cx: f32, top: f32, height: f32, size: u8| {
            let width = SLOT * (0.22 + 0.7 * size as f32 / self.discs as f32);
            let x = cx - width / 2.0;
            c.rect(x, top, width, height, PALETTE[(size as usize - 1) % PALETTE.len()]);
            (x, width)
        };
        c.rect(0.0, 0.0, w, h, t.cell);
        c.line(0.1, base + 0.08, w - 0.1, base + 0.08, 0.16, t.grid_bold);
        let goal = (self.pegs.len() - 1) as f32 * SLOT;
        c.rect(goal + 0.1, base, SLOT - 0.2, 0.3, t.good);
        let motion = motion.filter(|_| v.stride() == 1).zip(self.last);
        let mut moving = None;
        for (p, stack) in self.pegs.iter().enumerate() {
            let cx = centre(p);
            c.line(cx, LIFT, cx, base, 0.16, t.ink_soft);
            if v.scale >= 9.0 {
                c.num(cx, base + 0.65, 0.5, t.ink_soft, p as u64 + 1);
            }
            let mut shown = stack.len() - (self.held == Some(p)) as usize;
            if let Some((part, m)) = motion
                && m.to as usize == p
                && shown > 0
            {
                shown -= 1;
                moving = Some((part, m, shown));
            }
            for (i, &size) in stack[..shown].iter().enumerate() {
                disc(c, cx, base - (i + 1) as f32 * dh + gap, dh - gap, size);
            }
            if let Some(&size) = stack.get(shown).filter(|_| self.held == Some(p)) {
                let top = (LIFT - hung) / 2.0;
                let (x, width) = disc(c, cx, top, hung, size);
                let (x1, y1) = (x + width, top + hung);
                for (ax, ay, bx, by) in [(x, top, x1, top), (x, y1, x1, y1), (x, top, x, y1), (x1, top, x1, y1)] {
                    c.line(ax, ay, bx, by, 0.08, t.ink);
                }
            }
        }
        // The disc in motion goes over everything: up, across and down.
        let Some((part, m, under)) = moving else { return };
        let (from, to) = (m.from as usize, m.to as usize);
        let up = LIFT / 2.0;
        // Where it was: hanging, or on top of the stack it left.
        let start = if m.lifted { up } else { base - (self.pegs[from].len() as f32 + 0.5) * dh + gap / 2.0 };
        let end = base - (under as f32 + 0.5) * dh + gap / 2.0;
        let (rise, across, fall) = (start - up, (centre(to) - centre(from)).abs(), end - up);
        let gone = part * (rise + across + fall);
        let (cx, cy, height) = if gone < rise {
            (centre(from), start - gone, dh - gap + (hung - dh + gap) * gone / rise)
        } else if gone < rise + across {
            (centre(from) + (centre(to) - centre(from)) * (gone - rise) / across, up, hung)
        } else {
            let down = (gone - rise - across) / fall;
            (centre(to), up + (end - up) * down, hung + (dh - gap - hung) * down)
        };
        if let Some(&size) = self.pegs[to].get(under) {
            disc(c, cx, cy - height / 2.0, height, size);
        }
    }
}

impl Rules for HanoiGame {
    type Move = HanoiMove;

    fn size(&self) -> (f32, f32) {
        (self.pegs.len() as f32 * SLOT, self.height())
    }

    fn label(&self, mv: &HanoiMove) -> Option<String> {
        let HanoiMove::Step { from, to, .. } = *mv else { return None };
        Some(format!("peg {} to {}", u32::from(from) + 1, u32::from(to) + 1))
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
                Some(d) if (d as usize + 9) % 10 < self.pegs.len() => self.choose((d as usize + 9) % 10),
                _ => Act::None,
            },
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: HanoiMove) -> HanoiMove {
        let held = self.held.take();
        self.press = None;
        match mv {
            HanoiMove::Step { from, to, back } => {
                self.last = Some(Moved { from, to, lifted: held == Some(from as usize) });
                if let Some(d) = self.pegs[from as usize].pop() {
                    self.pegs[to as usize].push(d);
                }
                self.moves = if back { self.moves.saturating_sub(1) } else { self.moves + 1 };
                HanoiMove::Step { from: to, to: from, back: !back }
            }
            HanoiMove::All(new) => {
                self.last = None;
                HanoiMove::All(std::mem::replace(&mut self.pegs, new))
            }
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

    fn solve_steps(&self) -> Option<Vec<HanoiMove>> {
        // The peg of every disc, smallest first.
        let mut at = vec![0; self.discs];
        for (p, stack) in self.pegs.iter().enumerate() {
            for &d in stack {
                at[d as usize - 1] = p;
            }
        }
        let pegs = self.pegs.len();
        let mut way = Way { pegs, split: splits(self.discs, pegs), at, steps: Vec::new() };
        way.gather(self.discs, pegs - 1).then_some(way.steps)
    }

    fn status(&self) -> String {
        let plural = if self.moves == 1 { "" } else { "s" };
        match &self.least {
            Some(least) => format!("{} move{plural}, {least}.", self.moves),
            None => format!("{} move{plural}.", self.moves),
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, None);
    }

    fn anim_ms(&self) -> u32 {
        if self.last.is_some() { MOVE_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, (t < 1.0).then_some(t));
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

    fn frame(g: &dyn Game, t: Option<f32>) -> Vec<u32> {
        let (w, h) = g.size();
        let v = View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 40.0 };
        let mut c = Canvas::default();
        match t {
            Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
            None => g.draw(&v, &Theme::LIGHT, &mut c),
        }
        c.cmds.iter().map(|x| x.to_bits()).collect()
    }

    fn assert_moving(g: &dyn Game) {
        assert_eq!(g.anim_ms(), MOVE_MS);
        assert_ne!(frame(g, Some(0.5)), frame(g, None));
        assert_eq!(frame(g, Some(1.0)), frame(g, None));
    }

    #[test]
    fn moves_are_animated() {
        let mut g = game(3, 3, "tower");
        assert_eq!(g.anim_ms(), 0);
        assert!(click(&mut *g, 0) && click(&mut *g, 2));
        assert_moving(&*g);
        assert!(g.undo());
        assert_moving(&*g);
        assert!(g.redo());
        assert_moving(&*g);
        // Lifting the disc that moved ends its motion.
        assert!(click(&mut *g, 2));
        assert_eq!(g.anim_ms(), 0);
        assert!(g.solve());
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn solve_finds_the_way_disc_by_disc() {
        let count = |g: &mut dyn Game| {
            let mut n = 0;
            while g.undo() {
                n += 1;
            }
            n
        };
        for (discs, pegs) in [(1, 3), (5, 3), (8, 4), (9, 5), (12, 10)] {
            let mut g = game(discs, pegs, "tower");
            assert!(g.solve() && g.solved());
            assert_eq!(count(&mut *g) as u128, frame_stewart(discs, pegs), "{discs} on {pegs}");
        }
        for (discs, pegs) in [(6, 3), (9, 3), (9, 4), (10, 6)] {
            for seed in 0..20 {
                let params = format!("discs={discs},pegs={pegs},start=random");
                let d = crate::generate("hanoi", &params, &seed.to_string()).unwrap();
                let mut g = crate::load("hanoi", &d).unwrap();
                assert!(g.solve() && g.solved());
                assert!(count(&mut *g) < 1 << discs);
            }
        }
        // Far too long a way: one move, as ever.
        let mut g = game(64, 3, "tower");
        assert!(g.solve() && g.solved() && g.undo() && !g.can_undo());
    }

    #[test]
    fn the_way_keeps_the_rules() {
        for seed in 0..40 {
            let mut rng = Rng::new(seed);
            let at: Vec<u8> = (0..9).map(|_| rng.below(4) as u8).collect();
            let mut g = HanoiGame::new(4, &at);
            for mv in g.solve_steps().unwrap() {
                let HanoiMove::Step { from, to, .. } = mv else { panic!() };
                assert!(g.legal(from as usize, to as usize), "seed {seed}");
                g.apply(mv);
            }
            assert!(g.solved());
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
