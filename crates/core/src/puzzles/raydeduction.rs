//! Ray Deduction: find the balls hidden in a box by firing rays at it.
//!
//! A ray enters from an edge position and travels straight. Looking at the
//! three cells ahead of it: a ball straight ahead absorbs it (a hit, "H");
//! balls on both forward diagonals, or any ball on a diagonal while it is
//! still at the entry position, send it back out where it came in (a
//! reflection, "R"); a ball on one forward diagonal turns it a quarter turn
//! away from that ball. Rays that leave elsewhere give both ends the same
//! number.
//!
//! The description holds the balls. "Check" compares how the marked balls
//! and the hidden balls behave under all 2(w+h) rays: equal behaviour wins
//! (an equivalent arrangement counts), otherwise one disagreeing ray is fired
//! as a penalty and its entry shown in the error colour.
//!
//! Every ray is traced with a loop of at most 4*w*h steps, and a trace costs
//! time proportional to its path, so moves stay cheap on boxes up to 1000x1000.

use std::collections::BTreeSet;

use crate::game::{cell_steps, mark};
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool,
    View, Writer, key,
};

pub struct RayDeduction;

const MAX_SIDE: usize = 1000;
const MAX_RANGE: usize = 100;
const NONE: u32 = u32::MAX;
/// Text on a palette colour; dark in both themes.
const ON_PALETTE: u32 = 0x1B1C1F;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("w", "Width", 3, MAX_SIDE as i64, 8),
    ParamSpec::int("h", "Height", 3, MAX_SIDE as i64, 8),
    ParamSpec::int("balls", "Balls", 1, (MAX_SIDE * MAX_SIDE / 4) as i64, 5),
    ParamSpec::int("range", "Extra balls (up to)", 0, MAX_RANGE as i64, 0),
];

/// The most balls, and the most extra ones, in a box of this size: a quarter of it.
fn most_balls(w: usize, h: usize) -> usize {
    (w * h / 4).max(1)
}

impl Puzzle for RayDeduction {
    fn id(&self) -> &'static str {
        "raydeduction"
    }
    fn name(&self) -> &'static str {
        "Ray Deduction"
    }
    fn blurb(&self) -> &'static str {
        "Fire rays into a box and deduce where the hidden balls are from how the rays come out."
    }
    fn help(&self) -> &'static str {
        "Click a position in the margin to fire a ray from there (click again to take it back). H: the ray hit a \
         ball; R: it came back out where it went in; equal numbers: the two ends of one path. A ray is turned \
         away from a ball it would pass diagonally; two such balls, or one beside its entry, reflect it. Click a \
         cell inside to mark a ball, right-click it (or use the Lock tool) to lock it as a note. When the number \
         of marks is allowed (shown in the status line), press Enter or use the Check tool: if every ray behaves \
         the same for your marks as for the hidden balls you win, otherwise one disagreeing ray is fired for you \
         and its entry shown in red."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("5x5, 3 balls", "w=5,h=5,balls=3,range=0"),
            ("8x8, 5 balls", "w=8,h=8,balls=5,range=0"),
            ("10x10, 4 to 6 balls", "w=10,h=10,balls=4,range=2"),
            ("12x12, 8 balls", "w=12,h=12,balls=8,range=0"),
            ("20x20, 20 balls", "w=20,h=20,balls=20,range=0"),
            ("60x40, 120 balls", "w=60,h=40,balls=120,range=0"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        let most = most_balls(p.usize("w"), p.usize("h")) as i64;
        p.set("balls", p.get("balls").min(most));
        p.set("range", p.get("range").min(most));
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let base = p.usize("balls").clamp(1, most_balls(w, h));
        // Never more extra balls than the usual most, a quarter of the box.
        let range = p.usize("range").min(most_balls(w, h));
        let count = base + rng.below(range + 1);
        let mut cells: Vec<u32> = (0..(w * h) as u32).collect();
        // Partial shuffle: the first `count` entries are the balls.
        for i in 0..count {
            let j = i + rng.below(w * h - i);
            cells.swap(i, j);
        }
        let mut balls = cells[..count].to_vec();
        balls.sort_unstable();
        let mut out = Writer::new();
        out.var(w as u64);
        out.var(h as u64);
        out.var(base as u64);
        out.var(range as u64);
        out.var(count as u64);
        let mut last = 0;
        for b in balls {
            out.var((b - last) as u64);
            last = b;
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, base, range, balls) = parse(desc)?;
        let n = 2 * (w + h);
        let mut hidden = vec![false; w * h];
        for &b in &balls {
            hidden[b] = true;
        }
        Ok(Session::boxed(RayGame {
            w,
            h,
            base,
            range,
            hidden,
            balls,
            mark: vec![0; w * h],
            marked: BTreeSet::new(),
            labelled: BTreeSet::new(),
            nmarks: 0,
            fired: vec![false; n],
            label: vec![0; n],
            nfired: 0,
            next: 0,
            err: NONE,
            won: false,
            tool: 0,
        }))
    }
}

/// Dimensions, base ball count, extra range and the ball cells.
fn parse(desc: &[u8]) -> Result<(usize, usize, usize, usize, Vec<usize>), String> {
    let mut r = Reader::new(desc);
    let w = r.range(3, MAX_SIDE)?;
    let h = r.range(3, MAX_SIDE)?;
    let base = r.range(1, (w * h / 4).max(1))?;
    let range = r.range(0, MAX_RANGE)?;
    let count = r.range(base, base + range)?;
    let mut balls = Vec::with_capacity(count);
    let mut at = 0usize;
    for i in 0..count {
        let d = r.range(if i == 0 { 0 } else { 1 }, w * h)?;
        at += d;
        if at >= w * h {
            return Err("puzzle description is corrupt".into());
        }
        balls.push(at);
    }
    Ok((w, h, base, range, balls))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ray {
    Hit,
    Reflect,
    Exit(usize),
}

/// Start of the ray at edge position `p`: the margin cell outside the box
/// and the direction of travel. Positions run along the top, the bottom, the
/// left side and the right side.
fn start(w: usize, h: usize, p: usize) -> (i32, i32, i32, i32) {
    let (wi, hi) = (w as i32, h as i32);
    let q = p as i32;
    if p < w {
        (q, -1, 0, 1)
    } else if p < 2 * w {
        (q - wi, hi, 0, -1)
    } else if p < 2 * w + h {
        (-1, q - 2 * wi, 1, 0)
    } else {
        (wi, q - 2 * wi - hi, -1, 0)
    }
}

/// The edge position of a margin cell outside the box.
fn margin_index(w: usize, h: usize, x: i32, y: i32) -> usize {
    let (wi, hi) = (w as i32, h as i32);
    (if y < 0 {
        x
    } else if y >= hi {
        wi + x
    } else if x < 0 {
        2 * wi + y
    } else {
        2 * wi + hi + y
    }) as usize
}

/// Follow the ray fired at edge position `p` through the balls in `grid`.
fn trace(grid: &[bool], w: usize, h: usize, p: usize) -> Ray {
    let (mut x, mut y, mut dx, mut dy) = start(w, h, p);
    let inside = |x: i32, y: i32| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h;
    let ball = |x: i32, y: i32| inside(x, y) && grid[y as usize * w + x as usize];
    for _ in 0..4 * w * h + 8 {
        let (fx, fy) = (x + dx, y + dy);
        if ball(fx, fy) {
            return Ray::Hit;
        }
        // The two cells diagonally ahead: one to each side.
        let a = ball(fx + dy, fy - dx);
        let b = ball(fx - dy, fy + dx);
        if !inside(x, y) && (a || b) {
            return Ray::Reflect;
        }
        match (a, b) {
            (true, true) => {
                dx = -dx;
                dy = -dy;
            }
            (true, false) => (dx, dy) = (-dy, dx),
            (false, true) => (dx, dy) = (dy, -dx),
            (false, false) => {
                x = fx;
                y = fy;
                if !inside(x, y) {
                    let e = margin_index(w, h, x, y);
                    return if e == p { Ray::Reflect } else { Ray::Exit(e) };
                }
            }
        }
    }
    Ray::Hit
}

/// The state change of one move plus what it does to the check state.
struct Mv {
    kind: Kind,
    err: u32,
    won: bool,
}

enum Kind {
    None,
    /// Set the fired flag and labels of position `p` and its partner `e`.
    Fire {
        p: usize,
        e: u32,
        fired: bool,
        lp: u32,
        le: u32,
        next: u32,
    },
    Mark(usize, u8),
    Marks(Vec<u8>),
}

struct RayGame {
    w: usize,
    h: usize,
    base: usize,
    range: usize,
    hidden: Vec<bool>,
    balls: Vec<usize>,
    /// 0 empty, 1 ball mark, 2 locked.
    mark: Vec<u8>,
    /// The cells with a mark or lock, and the positions with a label.
    marked: BTreeSet<usize>,
    labelled: BTreeSet<usize>,
    nmarks: usize,
    fired: Vec<bool>,
    /// 0 blank, 1 H, 2 R, n+2 pair number n.
    label: Vec<u32>,
    nfired: usize,
    /// Highest pair number handed out.
    next: u32,
    /// The entry of the ray a failed check fired, or NONE.
    err: u32,
    won: bool,
    tool: usize,
}

impl RayGame {
    fn edges(&self) -> usize {
        2 * (self.w + self.h)
    }

    /// The move that fires (or takes back) the ray at `p`.
    fn fire_move(&self, p: usize, err: u32) -> Mv {
        let res = trace(&self.hidden, self.w, self.h, p);
        let fired = !self.fired[p];
        let e = if let Ray::Exit(e) = res { e as u32 } else { NONE };
        let (mut lp, mut le, mut next) = (self.label[p], if e == NONE { 0 } else { self.label[e as usize] }, self.next);
        if fired {
            if lp == 0 {
                lp = match res {
                    Ray::Hit => 1,
                    Ray::Reflect => 2,
                    Ray::Exit(_) if le != 0 => le,
                    Ray::Exit(_) => {
                        next += 1;
                        next + 2
                    }
                };
            }
            le = lp;
        } else if e == NONE || !self.fired[e as usize] {
            // Nothing else shows this path any more: take its number back.
            if lp > 2 && lp - 2 == self.next {
                next -= 1;
            }
            lp = 0;
            le = 0;
        }
        Mv { kind: Kind::Fire { p, e, fired, lp, le, next }, err, won: self.won }
    }

    fn marks_grid(&self) -> Vec<bool> {
        self.mark.iter().map(|&m| m == 1).collect()
    }

    fn can_check(&self) -> bool {
        !self.won && self.nmarks >= self.base && self.nmarks <= self.base + self.range
    }

    fn check(&self) -> Act<Mv> {
        if !self.can_check() {
            return Act::None;
        }
        let marks = self.marks_grid();
        let (w, h) = (self.w, self.h);
        let bad: Vec<usize> =
            (0..self.edges()).filter(|&p| trace(&self.hidden, w, h, p) != trace(&marks, w, h, p)).collect();
        if bad.is_empty() {
            return Act::Move(Mv { kind: Kind::None, err: NONE, won: true });
        }
        let pick = bad
            .iter()
            .copied()
            .find(|&p| !self.fired[p] && self.label[p] == 0)
            .or_else(|| bad.iter().copied().find(|&p| !self.fired[p]));
        match pick {
            Some(p) => Act::Move(self.fire_move(p, p as u32)),
            None => Act::Move(Mv { kind: Kind::None, err: bad[0] as u32, won: false }),
        }
    }

    fn mark_move(&self, i: usize, to: u8) -> Act<Mv> {
        Act::Move(Mv { kind: Kind::Mark(i, to), err: NONE, won: false }).and_if(self.mark[i] != to)
    }

    fn label_colour(&self, p: usize, t: &Theme) -> (u32, u32) {
        match self.label[p] {
            0 => (t.cell, t.ink),
            1 | 2 => (t.given, t.ink),
            k => (PALETTE[(k as usize - 3) % PALETTE.len()], ON_PALETTE),
        }
    }
}

trait AndIf {
    fn and_if(self, c: bool) -> Self;
}
impl<M> AndIf for Act<M> {
    fn and_if(self, c: bool) -> Self {
        if c { self } else { Act::None }
    }
}

impl Rules for RayGame {
    type Move = Mv;

    fn size(&self) -> (f32, f32) {
        (self.w as f32 + 2.0, self.h as f32 + 2.0)
    }

    fn input(&mut self, input: &Input) -> Act<Mv> {
        let (w, h) = (self.w, self.h);
        match *input {
            Input::Key(k) if k == key::ENTER => self.check(),
            Input::Down { x, y, button } if button != Button::Middle => {
                if self.won || x < 0.0 || y < 0.0 {
                    return Act::None;
                }
                let (cx, cy) = (x as usize, y as usize);
                if cx >= w + 2 || cy >= h + 2 {
                    return Act::None;
                }
                if self.tool == 2 && button == Button::Left {
                    self.tool = 0;
                    return self.check();
                }
                let (ix, iy) = (cx >= 1 && cx <= w, cy >= 1 && cy <= h);
                if ix && iy {
                    let i = (cy - 1) * w + cx - 1;
                    let lock = button == Button::Right || self.tool == 1;
                    let to = if lock {
                        if self.mark[i] == 2 { 0 } else { 2 }
                    } else {
                        match self.mark[i] {
                            0 => 1,
                            1 => 0,
                            _ => return Act::None,
                        }
                    };
                    self.mark_move(i, to)
                } else if ix || iy {
                    if button != Button::Left {
                        return Act::None;
                    }
                    let p = if cy == 0 {
                        cx - 1
                    } else if cy == h + 1 {
                        w + cx - 1
                    } else if cx == 0 {
                        2 * w + cy - 1
                    } else {
                        2 * w + h + cy - 1
                    };
                    Act::Move(self.fire_move(p, NONE))
                } else {
                    Act::None
                }
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &Mv) -> Option<String> {
        let ray = |p: usize| {
            let (w, h) = (self.w, self.h);
            match p {
                _ if p < w => format!("top {}", p + 1),
                _ if p < 2 * w => format!("bottom {}", p - w + 1),
                _ if p < 2 * w + h => format!("left {}", p - 2 * w + 1),
                _ => format!("right {}", p.saturating_sub(2 * w + h) + 1),
            }
        };
        let cell = |i: usize| format!("r{}c{}", i / self.w + 1, i % self.w + 1);
        match mv.kind {
            Kind::None if mv.won => Some("marks checked: right".into()),
            Kind::None => Some("marks checked: wrong".into()),
            Kind::Fire { p, .. } if mv.err != NONE => Some(format!("check: ray {}", ray(p))),
            Kind::Fire { p, fired: true, .. } => Some(format!("ray {} fired", ray(p))),
            Kind::Fire { p, .. } => Some(format!("ray {} taken back", ray(p))),
            Kind::Mark(i, 0) => Some(format!("{} cleared", cell(i))),
            Kind::Mark(i, 1) => Some(format!("{} ball", cell(i))),
            Kind::Mark(i, _) => Some(format!("{} locked", cell(i))),
            Kind::Marks(_) => None,
        }
    }

    fn apply(&mut self, mv: Mv) -> Mv {
        let (old_err, old_won) = (self.err, self.won);
        let kind = match mv.kind {
            Kind::None => Kind::None,
            Kind::Fire { p, e, fired, lp, le, next } => {
                let inv = Kind::Fire {
                    p,
                    e,
                    fired: self.fired[p],
                    lp: self.label[p],
                    le: if e == NONE { 0 } else { self.label[e as usize] },
                    next: self.next,
                };
                self.nfired = self.nfired + fired as usize - self.fired[p] as usize;
                self.fired[p] = fired;
                self.label[p] = lp;
                if e != NONE {
                    self.label[e as usize] = le;
                }
                for q in [p, e as usize] {
                    if q < self.label.len() && self.label[q] != 0 {
                        self.labelled.insert(q);
                    } else {
                        self.labelled.remove(&q);
                    }
                }
                self.next = next;
                inv
            }
            Kind::Mark(i, to) => {
                let old = self.mark[i];
                self.nmarks = self.nmarks + (to == 1) as usize - (old == 1) as usize;
                self.mark[i] = to;
                if to == 0 {
                    self.marked.remove(&i);
                } else {
                    self.marked.insert(i);
                }
                Kind::Mark(i, old)
            }
            Kind::Marks(new) => {
                let old = std::mem::replace(&mut self.mark, new);
                self.nmarks = self.mark.iter().filter(|&&m| m == 1).count();
                self.marked = (0..self.mark.len()).filter(|&i| self.mark[i] != 0).collect();
                Kind::Marks(old)
            }
        };
        self.err = mv.err;
        self.won = mv.won;
        Mv { kind, err: old_err, won: old_won }
    }

    fn solved(&self) -> bool {
        self.won
    }

    fn solve_move(&self) -> Mv {
        let mut marks = vec![0u8; self.w * self.h];
        for &b in &self.balls {
            marks[b] = 1;
        }
        Mv { kind: Kind::Marks(marks), err: NONE, won: true }
    }

    /// Each mark that is missing or misplaced, then the check. Locks are
    /// notes: they stay, except on a ball.
    fn solve_steps(&self) -> Option<Vec<Mv>> {
        let set = |i, to| Mv { kind: Kind::Mark(i, to), err: NONE, won: false };
        let mut steps = cell_steps(&self.mark, |i, now| mark(self.hidden[i], now, 1, 0), set)?;
        steps.push(Mv { kind: Kind::None, err: NONE, won: true });
        Some(steps)
    }

    fn status(&self) -> String {
        let n = self.balls.len();
        let hidden = if self.range == 0 || self.won {
            format!("{n}")
        } else {
            format!("{} to {}", self.base, self.base + self.range)
        };
        let mut s = format!(
            "{hidden} balls hidden, {} marked, {} ray{} fired.",
            self.nmarks,
            self.nfired,
            if self.nfired == 1 { "" } else { "s" }
        );
        if self.won {
            s.push_str(" Solved.");
        } else if self.err != NONE {
            s.push_str(" Wrong: a ray was fired for you.");
        }
        s
    }

    fn tools(&self) -> Vec<Tool> {
        ["Fire / ball", "Lock", "Check"].iter().map(|l| Tool { label: l.to_string(), color: None }).collect()
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(2);
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (ww, hh) = (w + 2, h + 2);
        let (x0, y0, x1, y1, s) = v.cells(ww, hh);
        if s != 1 {
            return self.draw_far(v, t, c);
        }
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                let (ix, iy) = (x >= 1 && x <= w, y >= 1 && y <= h);
                if ix && iy {
                    c.rect(x as f32, y as f32, 1.0, 1.0, t.given);
                } else if ix || iy {
                    let p = self.edge_at(x, y);
                    let (fill, _) = self.label_colour(p, t);
                    let fill = if self.err == p as u32 { t.err_bg } else { fill };
                    c.rect(x as f32 + 0.06, y as f32 + 0.06, 0.88, 0.88, fill);
                }
            }
        }
        if v.scale >= 5.0 {
            for x in x0.max(1)..x1.min(w + 1) {
                c.line(x as f32, 1.0, x as f32, h as f32 + 1.0, 0.0, t.grid);
            }
            for y in y0.max(1)..y1.min(h + 1) {
                c.line(1.0, y as f32, w as f32 + 1.0, y as f32, 0.0, t.grid);
            }
        }
        let (fw, fh, e) = (w as f32 + 1.0, h as f32 + 1.0, 0.035);
        c.line(1.0 - e, 1.0, fw + e, 1.0, 0.07, t.grid_bold);
        c.line(1.0 - e, fh, fw + e, fh, 0.07, t.grid_bold);
        c.line(1.0, 1.0 - e, 1.0, fh + e, 0.07, t.grid_bold);
        c.line(fw, 1.0 - e, fw, fh + e, 0.07, t.grid_bold);
        for y in y0..y1 {
            for x in x0..x1 {
                let (ix, iy) = (x >= 1 && x <= w, y >= 1 && y <= h);
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                if ix && iy {
                    let i = (y - 1) * w + x - 1;
                    let ball = self.won && self.hidden[i];
                    if ball {
                        c.disc(cx, cy, 0.34, t.good);
                    }
                    match self.mark[i] {
                        1 if ball => {}
                        1 if self.won => c.ring(cx, cy, 0.3, 0.08, t.accent),
                        1 => c.disc(cx, cy, 0.32, t.accent),
                        2 => {
                            c.line(cx - 0.2, cy - 0.2, cx + 0.2, cy + 0.2, 0.07, t.ink_soft);
                            c.line(cx - 0.2, cy + 0.2, cx + 0.2, cy - 0.2, 0.07, t.ink_soft);
                        }
                        _ => {}
                    }
                } else if (ix || iy) && v.scale >= 9.0 {
                    let p = self.edge_at(x, y);
                    let (_, ink) = self.label_colour(p, t);
                    match self.label[p] {
                        0 => {}
                        1 => c.text(cx, cy, 0.55, ink, "H"),
                        2 => c.text(cx, cy, 0.55, ink, "R"),
                        k => {
                            let size = match k - 2 {
                                0..=9 => 0.55,
                                10..=99 => 0.45,
                                100..=999 => 0.36,
                                _ => 0.28,
                            };
                            c.num(cx, cy, size, ink, u64::from(k - 2))
                        }
                    }
                    if self.err == p as u32 {
                        c.ring(cx, cy, 0.42, 0.08, t.err);
                    }
                }
            }
        }
    }
}

impl RayGame {
    /// The picture at a stride: the box, the margin, and the marks, balls and
    /// fired positions as blocks big enough to see. Few of them are drawn one
    /// by one, so none is lost between samples; more than there are samples in
    /// view are sampled instead.
    fn draw_far(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = (self.w, self.h);
        let (ww, hh) = ((w + 2) as f32, (h + 2) as f32);
        let inner = View { x0: v.x0 - 1.0, y0: v.y0 - 1.0, x1: v.x1 - 1.0, y1: v.y1 - 1.0, scale: v.scale };
        let (x0, y0, x1, y1, s) = inner.cells(w, h);
        c.rect(x0 as f32 + 1.0, y0 as f32 + 1.0, (x1 - x0) as f32, (y1 - y0) as f32, t.given);
        // How thick the margin and how large a mark is drawn, in cells.
        let big = (s as f32).max(4.0 / v.scale.max(1e-6)).min(w.min(h) as f32);
        for (x, y, rw, rh) in
            [(0.0, 0.0, ww, big), (0.0, hh - big, ww, big), (0.0, 0.0, big, hh), (ww - big, 0.0, big, hh)]
        {
            c.rect(x, y, rw, rh, t.cell);
        }
        let colour = |i: usize| match self.mark[i] {
            _ if self.won && self.hidden[i] => Some(t.good),
            1 => Some(t.accent),
            2 => Some(t.ink_soft),
            _ => None,
        };
        let revealed: &[usize] = if self.won { &self.balls } else { &[] };
        let samples = (x1 - x0).div_ceil(s) * (y1 - y0).div_ceil(s);
        if self.marked.len() + revealed.len() <= samples {
            for &i in self.marked.iter().chain(revealed) {
                let (x, y) = (i % w, i / w);
                if let Some(col) = colour(i)
                    && (x0..x1).contains(&x)
                    && (y0..y1).contains(&y)
                {
                    let at = |a: usize, n: usize| ((a / s * s) as f32).min(n as f32 - big) + 1.0;
                    c.rect(at(x, w), at(y, h), big, big, col);
                }
            }
        } else {
            for y in (y0..y1).step_by(s) {
                let mut x = x0;
                while x < x1 {
                    let col = colour(y * w + x);
                    let start = x;
                    x += s;
                    while x < x1 && colour(y * w + x) == col {
                        x += s;
                    }
                    if let Some(col) = col {
                        let (rw, rh) = ((x.min(w) - start) as f32, s.min(h - y) as f32);
                        c.rect(start as f32 + 1.0, y as f32 + 1.0, rw, rh, col);
                    }
                }
            }
        }
        // The fired positions; there are at most as many as the margin is long.
        for &p in &self.labelled {
            let (x, y) = self.edge_cell(p);
            if x as f32 + 1.0 < v.x0 || x as f32 > v.x1 || y as f32 + 1.0 < v.y0 || y as f32 > v.y1 {
                continue;
            }
            let fill = match self.label[p] {
                _ if self.err == p as u32 => t.err,
                1 | 2 => t.ink_soft,
                _ => self.label_colour(p, t).0,
            };
            let (cw, ch) = (ww - big, hh - big);
            let (x, y) = ((x as f32).min(cw), (y as f32).min(ch));
            c.rect(x, y, big, big, fill);
        }
        let (fw, fh) = (w as f32 + 1.0, h as f32 + 1.0);
        for (ax, ay, bx, by) in [(1.0, 1.0, fw, 1.0), (1.0, fh, fw, fh), (1.0, 1.0, 1.0, fh), (fw, 1.0, fw, fh)] {
            c.line(ax, ay, bx, by, 0.0, t.grid_bold);
        }
    }

    /// The margin cell of an edge position, in drawing coordinates.
    fn edge_cell(&self, p: usize) -> (usize, usize) {
        let (w, h) = (self.w, self.h);
        if p < w {
            (p + 1, 0)
        } else if p < 2 * w {
            (p - w + 1, h + 1)
        } else if p < 2 * w + h {
            (0, p - 2 * w + 1)
        } else {
            (w + 1, p - 2 * w - h + 1)
        }
    }

    /// The edge position of a margin cell given in drawing coordinates.
    fn edge_at(&self, x: usize, y: usize) -> usize {
        let (w, h) = (self.w, self.h);
        if y == 0 {
            x - 1
        } else if y == h + 1 {
            w + x - 1
        } else if x == 0 {
            2 * w + y - 1
        } else {
            2 * w + h + y - 1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "raydeduction",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=5,h=5,balls=6,range=6", 0x15212a594197cef7), ("w=8,h=8,balls=5,range=2", 0x85ec6d03a78c6b30)],
            // A text over the cap and what is shown for it.
            &[
                ("w=5,h=5,balls=3,range=50", "w=5,h=5,balls=3,range=6"),
                ("w=4,h=4,balls=9,range=9", "w=4,h=4,balls=4,range=4"),
            ],
        );
    }

    fn grid(w: usize, h: usize, balls: &[(usize, usize)]) -> Vec<bool> {
        let mut g = vec![false; w * h];
        for &(x, y) in balls {
            g[y * w + x] = true;
        }
        g
    }

    fn left(w: usize, y: usize) -> usize {
        2 * w + y
    }
    fn right(w: usize, h: usize, y: usize) -> usize {
        2 * w + h + y
    }

    #[test]
    fn hand_worked_rays() {
        let (w, h) = (5, 5);
        // A clear row passes straight through.
        let g = grid(w, h, &[]);
        assert_eq!(trace(&g, w, h, left(w, 2)), Ray::Exit(right(w, h, 2)));
        assert_eq!(trace(&g, w, h, 3), Ray::Exit(w + 3));
        // Head-on hit.
        let g = grid(w, h, &[(2, 2)]);
        assert_eq!(trace(&g, w, h, left(w, 2)), Ray::Hit);
        // A single deflection: ball at (2,1) turns a ray along row 2 down at column 1.
        let g = grid(w, h, &[(2, 1)]);
        assert_eq!(trace(&g, w, h, left(w, 2)), Ray::Exit(w + 1));
        // Two balls reflect it.
        let g = grid(w, h, &[(2, 1), (2, 3)]);
        assert_eq!(trace(&g, w, h, left(w, 2)), Ray::Reflect);
        // A ball beside the entry point reflects at the edge.
        let g = grid(w, h, &[(0, 1)]);
        assert_eq!(trace(&g, w, h, left(w, 2)), Ray::Reflect);
        // A ball right at the entry hits.
        let g = grid(w, h, &[(0, 2)]);
        assert_eq!(trace(&g, w, h, left(w, 2)), Ray::Hit);
    }

    #[test]
    fn paths_are_reversible() {
        let mut rng = Rng::new(4);
        for &(w, h, n) in &[(5usize, 5usize, 3usize), (8, 6, 7), (12, 12, 20)] {
            for _ in 0..30 {
                let mut g = vec![false; w * h];
                let mut placed = 0;
                while placed < n {
                    let i = rng.below(w * h);
                    if !g[i] {
                        g[i] = true;
                        placed += 1;
                    }
                }
                for p in 0..2 * (w + h) {
                    if let Ray::Exit(e) = trace(&g, w, h, p) {
                        assert_eq!(trace(&g, w, h, e), Ray::Exit(p), "{w}x{h} from {p}");
                    }
                }
            }
        }
    }

    fn click(game: &mut dyn Game, x: f32, y: f32, button: Button) {
        game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button });
    }

    #[test]
    fn marking_the_balls_wins_and_a_wrong_guess_costs_a_ray() {
        for seed in ["a", "b", "c", "d"] {
            let desc = generate("raydeduction", "w=8,h=8,balls=5,range=0", seed).unwrap();
            let (w, h, _, _, balls) = parse(&desc).unwrap();
            let hidden = grid(w, h, &balls.iter().map(|&b| (b % w, b / w)).collect::<Vec<_>>());
            // A wrong guess: move one ball to a cell that changes some ray.
            let mut wrong = None;
            'search: for &b in &balls {
                for i in 0..w * h {
                    if hidden[i] {
                        continue;
                    }
                    let mut g = hidden.clone();
                    g[b] = false;
                    g[i] = true;
                    if (0..2 * (w + h)).any(|p| trace(&g, w, h, p) != trace(&hidden, w, h, p)) {
                        wrong = Some((b, i));
                        break 'search;
                    }
                }
            }
            let (from, to) = wrong.unwrap();
            let mut game = load("raydeduction", &desc).unwrap();
            assert!(game.status().contains("0 marked, 0 rays"));
            for &b in &balls {
                let b = if b == from { to } else { b };
                click(&mut *game, (b % w) as f32 + 1.5, (b / w) as f32 + 1.5, Button::Left);
            }
            assert!(game.input(&Input::Key(key::ENTER)));
            assert!(!game.solved());
            assert!(game.status().contains("5 marked, 1 ray fired"), "{}", game.status());
            // Fix the guess and check again.
            click(&mut *game, (to % w) as f32 + 1.5, (to / w) as f32 + 1.5, Button::Left);
            // Too few marks: the check does nothing.
            assert!(!game.input(&Input::Key(key::ENTER)));
            click(&mut *game, (from % w) as f32 + 1.5, (from / w) as f32 + 1.5, Button::Left);
            assert!(game.input(&Input::Key(key::ENTER)));
            assert!(game.solved());
            // Undo the win and the check.
            assert!(game.undo() && !game.solved());
        }
    }

    #[test]
    fn firing_pairs_numbers_and_unfiring_takes_them_back() {
        let desc = generate("raydeduction", "w=5,h=5,balls=2,range=0", "pairs").unwrap();
        let mut game = load("raydeduction", &desc).unwrap();
        // Top edge, x = 0 and x = 1, then both unfired again.
        click(&mut *game, 1.5, 0.5, Button::Left);
        click(&mut *game, 2.5, 0.5, Button::Left);
        assert!(game.status().contains("2 rays"));
        click(&mut *game, 1.5, 0.5, Button::Left);
        click(&mut *game, 2.5, 0.5, Button::Left);
        assert!(game.status().contains("0 rays"));
        // Clicking the corner or far outside does nothing.
        assert!(!game.input(&Input::Down { x: 0.5, y: 0.5, button: Button::Left }));
        assert!(!game.input(&Input::Down { x: 9.5, y: 3.5, button: Button::Left }));
    }

    #[test]
    fn generated_boxes_have_the_asked_number_of_balls() {
        for (w, h, n, r) in [(5, 5, 3, 0), (10, 10, 4, 2), (60, 40, 120, 0), (3, 3, 400, 5)] {
            let desc = generate("raydeduction", &format!("w={w},h={h},balls={n},range={r}"), "x").unwrap();
            let (pw, ph, base, range, balls) = parse(&desc).unwrap();
            assert_eq!((pw, ph), (w, h));
            assert!(base <= n.max(1) && balls.len() >= base && balls.len() <= base + range);
        }
    }

    /// Draws the whole board far out and returns the rectangles' colours; all
    /// of them and every line must lie on the board, and there must be no more
    /// than one command per sample and a few.
    fn far(g: &dyn Fn(&View, &mut Canvas), (w, h): (f32, f32)) -> Vec<u32> {
        let view = View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 0.7 };
        let mut c = Canvas::default();
        g(&view, &mut c);
        let samples = (w / view.stride() as f32 + 1.0) * (h / view.stride() as f32 + 1.0);
        let (mut at, mut n, mut colours) = (0, 0, Vec::new());
        while at < c.cmds.len() {
            let a = &c.cmds[at..];
            match a[0] as u32 {
                1 => {
                    assert!(a[1] >= 0.0 && a[2] >= 0.0 && a[1] + a[3] <= w && a[2] + a[4] <= h, "{:?}", &a[1..5]);
                    colours.push(a[5] as u32);
                    at += 6;
                }
                2 => {
                    assert!(a[1].min(a[2]) >= -0.1 && a[3] <= w + 0.1 && a[4] <= h + 0.1, "{:?}", &a[1..5]);
                    at += 7;
                }
                op => panic!("op {op} far out"),
            }
            n += 1;
        }
        assert!((n as f32) <= samples + 16.0, "{n} commands for {samples} samples");
        colours
    }

    #[test]
    fn a_far_view_shows_every_mark_and_fired_position() {
        let desc = generate("raydeduction", "w=1000,h=1000,balls=20000,range=0", "far").unwrap();
        let mut game = load("raydeduction", &desc).unwrap();
        let t = Theme::LIGHT;
        let draw = |game: &dyn Game| far(&|v, c| game.draw(v, &t, c), game.size());
        assert!(!draw(&*game).contains(&t.accent));
        // A mark and a lock between the samples, and a fired position.
        click(&mut *game, 2.5, 2.5, Button::Left);
        click(&mut *game, 500.5, 900.5, Button::Right);
        click(&mut *game, 1001.5, 501.5, Button::Left);
        let seen = draw(&*game);
        assert!([t.accent, t.ink_soft].iter().all(|col| seen.contains(col)), "{seen:?}");
        let before = seen.len();
        assert!(game.undo());
        assert!(draw(&*game).len() < before);
        // Solved: more balls than some views have samples.
        assert!(game.solve());
        assert!(draw(&*game).contains(&t.good));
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
        // A save made before there were steps: the solve in it is one move.
        assert!(back.command(crate::Command::SolveAtOnce) && back.game().solved());
        let mut old = crate::Saved::parse(&back.save()).unwrap().resume(desc).unwrap();
        assert!(look(&old) == look(&back) && old.game().epoch() == back.game().epoch());
        assert!(old.command(crate::Command::Undo) && look(&old) == before);
    }

    #[test]
    fn solving_is_a_step_for_each_wrong_mark_and_the_check() {
        let params = "w=8,h=8,balls=5,range=0";
        let desc = generate("raydeduction", params, "steps").unwrap();
        let mut play = crate::Play::new("raydeduction", params, "steps", &desc).unwrap();
        let (w, _, _, _, balls) = parse(&desc).unwrap();
        let empty: Vec<usize> = (0..w * w).filter(|i| !balls.contains(i)).collect();
        let mut click = |x: usize, y: usize, button| {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            assert!(play.input(&Input::Down { x, y, button }));
            play.input(&Input::Up { x, y, button });
        };
        click(0, 3, Button::Left);
        let mut on = |i: usize, button| click(i % w + 1, i / w + 1, button);
        // Two right, a ball locked, three misplaced, a lock that is right.
        on(balls[0], Button::Left);
        on(balls[1], Button::Left);
        on(balls[2], Button::Right);
        for &i in &empty[..3] {
            on(i, Button::Left);
        }
        on(empty[3], Button::Right);
        // A check that fails, so that its ray is shown in red.
        play.input(&Input::Key(key::ENTER));
        assert!(play.game().status().contains("Wrong"), "{}", play.game().status());
        solve_takes(&mut play, &desc, 3 + 3 + 1);
    }
}
