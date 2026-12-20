//! Gem Collector: a ball slides in one of eight directions until something
//! stops it; collect every gem without touching a mine.
//!
//! Cells: blank, wall (the ball stops before it), stop (the ball stops on
//! it), mine (the ball stops on it and the game is lost until undone), gem
//! (collected by passing over it). The border behaves as a wall; diagonal
//! slides look only at the cell they enter.
//!
//! Generation: random cells, a random stop square as the start, then the
//! graph of resting squares reachable from the start (edges are slides that
//! do not end on a mine). The start's strongly connected component is found
//! by forward and backward reachability; a gem stays only if it lies on a
//! slide between two squares of that component, so every gem can be collected
//! and the ball can always get back. Too few gems re-rolls the board. A route
//! is built greedily (breadth-first search to the nearest slide that passes an
//! uncollected gem); when that would take too long the route is left out.
//! Everything is linear-ish in the number of cells.

use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer, key,
};

pub struct Gems;

const MAX_SIDE: usize = 1000;
/// Total search steps allowed when building the stored route.
const ROUTE_BUDGET: u64 = 400_000_000;
/// The same for a way found when solving: half as much again as 1000x700
/// takes. Saved games replay it, so it never changes.
const SOLVE_BUDGET: u64 = 80_000_000;

const BLANK: u8 = 0;
const WALL: u8 = 1;
const STOP: u8 = 2;
const MINE: u8 = 3;
const GEM: u8 = 4;

/// Directions in the order of the digit keypad: 7 8 9 / 4 6 / 1 2 3.
const DIRS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];
const DIGITS: [u8; 8] = *b"78946123";

static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("w", "Width", 5, MAX_SIDE as i64, 10), ParamSpec::int("h", "Height", 5, MAX_SIDE as i64, 8)];

impl Puzzle for Gems {
    fn id(&self) -> &'static str {
        "gems"
    }
    fn name(&self) -> &'static str {
        "Gem Collector"
    }
    fn blurb(&self) -> &'static str {
        "Slide the ball around the board and collect every gem without hitting a mine."
    }
    fn help(&self) -> &'static str {
        "The ball slides in a straight line (eight directions) until it is stopped before a wall, stops on a ring, \
         or runs onto a mine, which loses until you undo. Gems are collected by passing over them. Click a square \
         to slide towards it, or use the arrow keys and the digits 1-9 as a compass. Every gem can be collected \
         and the ball can always return; any way of collecting them all wins. \
         Solve goes on from where the ball is, always to the nearest gem; its way is not proven shortest."
    }
    fn animated(&self) -> bool {
        true
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("10x8", "w=10,h=8"),
            ("15x12", "w=15,h=12"),
            ("20x16", "w=20,h=16"),
            ("40x30", "w=40,h=30"),
            ("200x150", "w=200,h=150"),
            ("1000x700", "w=1000,h=700"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (w, h) = (p.usize("w"), p.usize("h"));
        let min_gems = (w * h / 100).max(3);
        let tries = if w * h <= 2500 { 5000 } else { 200 };
        for _ in 0..tries {
            if let Some((cells, start, route)) = attempt(w, h, min_gems, rng) {
                let mut out = Writer::new();
                out.var(w as u64);
                out.var(h as u64);
                let mut packed = vec![0u8; cells.len().div_ceil(2)];
                for (i, &c) in cells.iter().enumerate() {
                    packed[i / 2] |= c << (4 * (i % 2));
                }
                out.bytes(&packed);
                out.var(start as u64);
                match route {
                    Some(r) => {
                        out.var(r.len() as u64 + 1);
                        let mut packed = vec![0u8; r.len().div_ceil(2)];
                        for (i, &d) in r.iter().enumerate() {
                            packed[i / 2] |= d << (4 * (i % 2));
                        }
                        out.bytes(&packed);
                    }
                    None => out.var(0),
                }
                return Ok(out.0);
            }
        }
        Err("could not generate a fair board".into())
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (w, h, cells, start, _) = parse(desc)?;
        Ok(Session::boxed(GemsGame::new(w, h, cells, start)))
    }
}

type Parsed = (usize, usize, Vec<u8>, usize, Option<Vec<u8>>);

fn parse(desc: &[u8]) -> Result<Parsed, String> {
    let bad = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let w = r.range(5, MAX_SIDE)?;
    let h = r.range(5, MAX_SIDE)?;
    let n = w * h;
    let packed = r.take(n.div_ceil(2))?;
    let mut cells = Vec::with_capacity(n);
    for i in 0..n {
        let c = (packed[i / 2] >> (4 * (i % 2))) & 15;
        if c > GEM {
            return Err(bad());
        }
        cells.push(c);
    }
    let start = r.range(0, n - 1)?;
    if cells[start] == WALL || cells[start] == MINE {
        return Err(bad());
    }
    let len = r.range(0, 16 * n + 1)?;
    let route = if len == 0 {
        None
    } else {
        let packed = r.take((len - 1).div_ceil(2))?;
        let mut route = Vec::with_capacity(len - 1);
        for i in 0..len - 1 {
            let d = (packed[i / 2] >> (4 * (i % 2))) & 15;
            if d > 7 {
                return Err(bad());
            }
            route.push(d);
        }
        Some(route)
    };
    Ok((w, h, cells, start, route))
}

/// Slide from `pos` in direction `d`, calling `visit` for each cell entered.
/// Returns (end, length, ended on a mine).
fn slide(cells: &[u8], w: usize, h: usize, pos: usize, d: usize, mut visit: impl FnMut(usize)) -> (usize, usize, bool) {
    let (dx, dy) = DIRS[d];
    let (mut x, mut y) = ((pos % w) as i32, (pos / w) as i32);
    let mut len = 0;
    loop {
        let (nx, ny) = (x + dx, y + dy);
        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
            break;
        }
        let q = ny as usize * w + nx as usize;
        let c = cells[q];
        if c == WALL {
            break;
        }
        x = nx;
        y = ny;
        len += 1;
        visit(q);
        if c == MINE {
            return (q, len, true);
        }
        if c == STOP {
            break;
        }
    }
    ((y as usize) * w + x as usize, len, false)
}

/// The resting squares reachable from `start`, and for each whether the ball
/// can get back from there.
fn component(cells: &[u8], w: usize, h: usize, start: usize) -> (Vec<u32>, Vec<bool>) {
    let n = w * h;
    // Forward: the graph of resting squares reachable from the start.
    let mut id = vec![u32::MAX; n];
    let mut nodes: Vec<u32> = vec![start as u32];
    id[start] = 0;
    let mut off: Vec<u32> = vec![0];
    let mut edges: Vec<u32> = Vec::new();
    let mut i = 0;
    while i < nodes.len() {
        for d in 0..8 {
            let (e, len, mine) = slide(cells, w, h, nodes[i] as usize, d, |_| {});
            if len == 0 || mine {
                continue;
            }
            if id[e] == u32::MAX {
                id[e] = nodes.len() as u32;
                nodes.push(e as u32);
            }
            edges.push(id[e]);
        }
        off.push(edges.len() as u32);
        i += 1;
    }
    let m = nodes.len();
    // Backward reachability to the start over the reversed edges.
    let mut roff = vec![0u32; m + 2];
    for &t in &edges {
        roff[t as usize + 2] += 1;
    }
    for k in 0..m {
        roff[k + 2] += roff[k + 1];
    }
    let mut radj = vec![0u32; edges.len()];
    for u in 0..m {
        for &t in &edges[off[u] as usize..off[u + 1] as usize] {
            let slot = &mut roff[t as usize + 1];
            radj[*slot as usize] = u as u32;
            *slot += 1;
        }
    }
    let mut back = vec![false; m];
    back[0] = true;
    let mut stack = vec![0u32];
    while let Some(u) = stack.pop() {
        for &s in &radj[roff[u as usize] as usize..roff[u as usize + 1] as usize] {
            if !back[s as usize] {
                back[s as usize] = true;
                stack.push(s);
            }
        }
    }
    (nodes, back)
}

/// One try at a board: cells, start and (maybe) a route.
fn attempt(w: usize, h: usize, min_gems: usize, rng: &mut Rng) -> Option<(Vec<u8>, usize, Option<Vec<u8>>)> {
    let n = w * h;
    let mut cells: Vec<u8> = (0..n)
        .map(|_| match rng.below(100) {
            0..24 => BLANK,
            24..43 => WALL,
            43..62 => STOP,
            62..81 => MINE,
            _ => GEM,
        })
        .collect();
    let mut start = None;
    for _ in 0..200 {
        let i = rng.below(n);
        if cells[i] == STOP {
            start = Some(i);
            break;
        }
    }
    let start = start?;

    let (nodes, back) = component(&cells, w, h, start);
    let mut inc = vec![false; n];
    for (k, &c) in nodes.iter().enumerate() {
        inc[c as usize] = back[k];
    }
    // Keep the gems lying on a slide between two squares of the component.
    let mut keep = vec![false; n];
    for (k, &c) in nodes.iter().enumerate() {
        if !back[k] {
            continue;
        }
        for d in 0..8 {
            let (e, len, mine) = slide(&cells, w, h, c as usize, d, |_| {});
            if len == 0 || mine || !inc[e] {
                continue;
            }
            slide(&cells, w, h, c as usize, d, |q| keep[q] = true);
        }
    }
    let mut gems = 0;
    for (c, &k) in cells.iter_mut().zip(&keep) {
        if *c == GEM {
            if k {
                gems += 1;
            } else {
                *c = BLANK;
            }
        }
    }
    if gems < min_gems {
        return None;
    }
    let route = build_route(&cells, w, h, start, &inc, gems, ROUTE_BUDGET);
    Some((cells, start, route))
}

/// Greedy route collecting every gem, or `None` if the search takes more than `budget` steps.
fn build_route(
    cells: &[u8],
    w: usize,
    h: usize,
    start: usize,
    inc: &[bool],
    mut left: usize,
    budget: u64,
) -> Option<Vec<u8>> {
    let n = w * h;
    let mut work = cells.to_vec();
    let mut stamp = vec![0u32; n];
    let mut par = vec![0u32; n];
    let mut pdir = vec![0u8; n];
    let mut queue: Vec<u32> = Vec::new();
    let mut route: Vec<u8> = Vec::new();
    let mut cur = start;
    let mut t = 0u32;
    let mut spent = 0u64;
    while left > 0 {
        t += 1;
        queue.clear();
        queue.push(cur as u32);
        stamp[cur] = t;
        let mut head = 0;
        let mut found = None;
        'bfs: while head < queue.len() {
            let u = queue[head] as usize;
            head += 1;
            for d in 0..8 {
                let mut has = false;
                let (e, len, mine) = slide(&work, w, h, u, d, |q| has |= work[q] == GEM);
                spent += 1 + len as u64;
                if len == 0 || mine || !inc[e] {
                    continue;
                }
                if has {
                    found = Some((u, d));
                    break 'bfs;
                }
                if stamp[e] != t {
                    stamp[e] = t;
                    par[e] = u as u32;
                    pdir[e] = d as u8;
                    queue.push(e as u32);
                }
            }
            if spent > budget {
                return None;
            }
        }
        let (u, d) = found?;
        let mark = route.len();
        let mut at = u;
        while at != cur {
            route.push(pdir[at]);
            at = par[at] as usize;
        }
        route[mark..].reverse();
        route.push(d as u8);
        for &step in &route[mark..] {
            let mut picked = Vec::new();
            let (e, _, _) = slide(&work, w, h, cur, step as usize, |q| {
                if work[q] == GEM {
                    picked.push(q);
                }
            });
            for q in picked {
                work[q] = BLANK;
                left -= 1;
            }
            cur = e;
        }
    }
    Some(route)
}

enum Mv {
    Slide(u8),
    /// Put the ball at `pos`, add gems back (`put`) and remove gems (`take`).
    Set {
        pos: u32,
        dead: bool,
        put: Vec<u32>,
        take: Vec<u32>,
        dmoves: i32,
    },
}

/// The last move, for its animation: the ball ran in a straight line from
/// `from` to where it is now.
struct Run {
    from: usize,
    /// Gems the move collected; empty when it was taken back.
    gone: Vec<u32>,
}

struct GemsGame {
    w: usize,
    h: usize,
    cells: Vec<u8>,
    start: usize,
    ball: usize,
    dead: bool,
    left: usize,
    moves: u32,
    run: Option<Run>,
}

impl GemsGame {
    fn new(w: usize, h: usize, cells: Vec<u8>, start: usize) -> Self {
        let left = cells.iter().filter(|&&c| c == GEM).count();
        GemsGame { w, h, cells, start, ball: start, dead: false, left, moves: 0, run: None }
    }

    fn dir_of_click(&self, x: f32, y: f32) -> Option<u8> {
        let (bx, by) = ((self.ball % self.w) as f32 + 0.5, (self.ball / self.w) as f32 + 0.5);
        let (dx, dy) = (x - bx, y - by);
        let (ax, ay) = (dx.abs(), dy.abs());
        if ax.max(ay) < 0.5 {
            return None;
        }
        const T: f32 = 0.4142;
        let sign = |v: f32| if v < 0.0 { -1 } else { 1 };
        let sx = if ay < ax * T {
            sign(dx)
        } else if ax < ay * T {
            0
        } else {
            sign(dx)
        };
        let sy = if ax < ay * T {
            sign(dy)
        } else if ay < ax * T {
            0
        } else {
            sign(dy)
        };
        DIRS.iter().position(|&d| d == (sx, sy)).map(|d| d as u8)
    }

    fn try_slide(&self, d: u8) -> Act<Mv> {
        if self.dead {
            return Act::None;
        }
        let (dx, dy) = DIRS[d as usize];
        let (x, y) = ((self.ball % self.w) as i32 + dx, (self.ball / self.w) as i32 + dy);
        if x < 0
            || y < 0
            || x >= self.w as i32
            || y >= self.h as i32
            || self.cells[y as usize * self.w + x as usize] == WALL
        {
            return Act::None;
        }
        Act::Move(Mv::Slide(d))
    }

    /// Cells between two cells on a straight or diagonal line.
    fn dist(&self, a: usize, b: usize) -> usize {
        (a % self.w).abs_diff(b % self.w).max((a / self.w).abs_diff(b / self.w))
    }

    /// Draws the board, with the last move `t` of the way done if `t` is given.
    fn paint(&self, view: &View, theme: &Theme, canvas: &mut Canvas, t: Option<f32>) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = view.cells(w, h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        canvas.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, theme.cell);
        let centre = |i: usize| ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let (mut bx, mut by) = centre(self.ball);
        // A mine is hit on arrival, not on the way.
        let mut ball_col = if self.dead { theme.err } else { theme.accent };
        if s > 1 {
            let sf = s as f32;
            for y in (y0..y1).step_by(s) {
                for x in (x0..x1).step_by(s) {
                    let col = match self.cells[y * w + x] {
                        WALL => theme.ink,
                        GEM => theme.good,
                        _ => continue,
                    };
                    canvas.rect(x as f32, y as f32, sf.min((w - x) as f32), sf.min((h - y) as f32), col);
                }
            }
            canvas.disc(bx, by, (4.0 / view.scale).max(0.4), ball_col);
            canvas.frame(theme, w, h);
            return;
        }
        // The run in motion, its length and how far along it the ball is.
        let moving = self.run.as_ref().zip(t.filter(|&t| t < 1.0)).map(|(run, t)| {
            let len = self.dist(run.from, self.ball);
            let t = t.max(0.0);
            (run, len, t, t * len as f32)
        });
        // Gems that come back appear once the ball has passed them.
        let hidden = |q: usize| {
            moving.is_some_and(|(run, len, _, at)| {
                let k = self.dist(run.from, q);
                // On the path: the two distances add up and the directions agree.
                let offset = |a: usize, b: usize| {
                    let (ax, ay) = centre(a);
                    let (bx, by) = centre(b);
                    (bx - ax, by - ay)
                };
                let ((px, py), (qx, qy)) = (offset(run.from, self.ball), offset(run.from, q));
                k <= len && k + self.dist(q, self.ball) == len && px * qy == py * qx && k as f32 >= at
            })
        };
        canvas.grid(view, theme, w, h, 0, 0);
        for y in y0..y1 {
            for x in x0..x1 {
                let (fx, fy) = (x as f32, y as f32);
                let (cx, cy) = (fx + 0.5, fy + 0.5);
                match self.cells[y * w + x] {
                    WALL => canvas.rect(fx, fy, 1.0, 1.0, theme.ink),
                    STOP => canvas.ring(cx, cy, 0.3, 0.07, theme.ink_soft),
                    MINE => {
                        canvas.disc(cx, cy, 0.22, theme.err);
                        let (a, b) = (0.36, 0.26);
                        canvas.line(cx - a, cy, cx + a, cy, 0.07, theme.err);
                        canvas.line(cx, cy - a, cx, cy + a, 0.07, theme.err);
                        canvas.line(cx - b, cy - b, cx + b, cy + b, 0.07, theme.err);
                        canvas.line(cx - b, cy + b, cx + b, cy - b, 0.07, theme.err);
                    }
                    GEM if !hidden(y * w + x) => gem(canvas, theme, cx, cy),
                    _ => {}
                }
            }
        }
        if let Some((run, _, t, at)) = moving {
            // Collected gems stay until the ball reaches them.
            for &q in &run.gone {
                let q = q as usize;
                if self.dist(run.from, q) as f32 > at && (x0..x1).contains(&(q % w)) && (y0..y1).contains(&(q / w)) {
                    let (cx, cy) = centre(q);
                    gem(canvas, theme, cx, cy);
                }
            }
            let (ax, ay) = centre(run.from);
            (bx, by) = (ax + (bx - ax) * t, ay + (by - ay) * t);
            ball_col = theme.accent;
        }
        canvas.disc(bx, by, 0.32, ball_col);
        canvas.frame(theme, w, h);
    }
}

fn gem(canvas: &mut Canvas, theme: &Theme, cx: f32, cy: f32) {
    let r = 0.22;
    for (ax, ay, bx, by) in [(0.0, -r, r, 0.0), (r, 0.0, 0.0, r), (0.0, r, -r, 0.0), (-r, 0.0, 0.0, -r)] {
        canvas.line(cx + ax, cy + ay, cx + bx, cy + by, 0.08, theme.good);
    }
    canvas.disc(cx, cy, 0.07, theme.good);
}

impl Rules for GemsGame {
    type Move = Mv;

    /// Its red is for mines and a ball that hit one.
    fn is_mistake(&self, _: [f32; 4]) -> bool {
        false
    }

    fn size(&self) -> (f32, f32) {
        (self.w as f32, self.h as f32)
    }

    fn label(&self, mv: &Mv) -> Option<String> {
        let Mv::Slide(d) = *mv else { return None };
        let way = ["up-left", "up", "up-right", "left", "right", "down-left", "down", "down-right"];
        Some(format!("roll {}", way.get(d as usize)?))
    }

    fn input(&mut self, input: &Input) -> Act<Mv> {
        match *input {
            Input::Down { x, y, button: Button::Left } => match self.dir_of_click(x, y) {
                Some(d) => self.try_slide(d),
                None => Act::None,
            },
            Input::Key(k) => {
                let d = match k {
                    key::LEFT => 3,
                    key::UP => 1,
                    key::RIGHT => 4,
                    key::DOWN => 6,
                    k if k < 128 => match DIGITS.iter().position(|&c| c as u32 == k) {
                        Some(d) => d as u8,
                        None => return Act::None,
                    },
                    _ => return Act::None,
                };
                self.try_slide(d)
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: Mv) -> Mv {
        match mv {
            Mv::Slide(d) => {
                let old = self.ball;
                let mut picked: Vec<u32> = Vec::new();
                let cells = &mut self.cells;
                let mut tmp = Vec::new();
                let (end, _, mine) = slide(cells, self.w, self.h, old, d as usize, |q| tmp.push(q));
                for q in tmp {
                    if cells[q] == GEM {
                        cells[q] = BLANK;
                        picked.push(q as u32);
                    }
                }
                self.left -= picked.len();
                self.ball = end;
                self.dead = mine;
                self.moves += 1;
                self.run = Some(Run { from: old, gone: picked.clone() });
                Mv::Set { pos: old as u32, dead: false, put: picked, take: Vec::new(), dmoves: -1 }
            }
            Mv::Set { pos, dead, put, take, dmoves } => {
                let (old, old_dead) = (self.ball, self.dead);
                for &q in &put {
                    self.cells[q as usize] = GEM;
                }
                for &q in &take {
                    self.cells[q as usize] = BLANK;
                }
                self.left = self.left + put.len() - take.len();
                self.ball = pos as usize;
                self.dead = dead;
                self.moves = (self.moves as i64 + dmoves as i64) as u32;
                // Only a slide taken back or redone counts a move; solving does not.
                self.run = (dmoves != 0).then(|| Run { from: old, gone: take.clone() });
                Mv::Set { pos: old as u32, dead: old_dead, put: take, take: put, dmoves: -dmoves }
            }
        }
    }

    fn solved(&self) -> bool {
        self.left == 0 && !self.dead
    }

    fn solve_move(&self) -> Mv {
        let take = (0..self.cells.len()).filter(|&i| self.cells[i] == GEM).map(|i| i as u32).collect();
        let pos = if self.dead { self.start } else { self.ball };
        Mv::Set { pos: pos as u32, dead: false, put: Vec::new(), take, dmoves: 0 }
    }

    /// Back from a mine to where that slide began, then always to the nearest
    /// gem. A ball that has no way back to the start is put there first.
    fn solve_steps(&self) -> Option<Vec<Mv>> {
        let mut work = self.cells.clone();
        let (mut ball, mut left) = (self.ball, self.left);
        let mut steps = Vec::new();
        let set = |pos: usize, put: Vec<u32>, dmoves: i32| Mv::Set {
            pos: pos as u32,
            dead: false,
            put,
            take: Vec::new(),
            dmoves,
        };
        if self.dead {
            match &self.run {
                Some(run) => {
                    for &q in &run.gone {
                        work[q as usize] = GEM;
                    }
                    (ball, left) = (run.from, left + run.gone.len());
                    steps.push(set(ball, run.gone.clone(), -1));
                }
                None => {
                    ball = self.start;
                    steps.push(set(ball, Vec::new(), 0));
                }
            }
        }
        if left > 0 {
            let mut inc = vec![false; work.len()];
            let (nodes, back) = component(&work, self.w, self.h, self.start);
            for (&c, &b) in nodes.iter().zip(&back) {
                inc[c as usize] = b;
            }
            if !inc[ball] {
                ball = self.start;
                steps.push(set(ball, Vec::new(), 0));
            }
            let route = build_route(&work, self.w, self.h, ball, &inc, left, SOLVE_BUDGET)?;
            steps.extend(route.into_iter().map(Mv::Slide));
        }
        Some(steps)
    }

    fn draw(&self, view: &View, theme: &Theme, canvas: &mut Canvas) {
        self.paint(view, theme, canvas, None);
    }

    fn anim_ms(&self) -> u32 {
        self.run.as_ref().map_or(0, |r| (60 + 20 * self.dist(r.from, self.ball) as u32).min(200))
    }

    fn draw_anim(&self, view: &View, theme: &Theme, canvas: &mut Canvas, t: f32) {
        self.paint(view, theme, canvas, Some(t));
    }

    fn status(&self) -> String {
        if self.dead {
            "Hit a mine: undo.".into()
        } else if self.left == 0 {
            format!("All gems collected in {} moves!", self.moves)
        } else if self.left == 1 {
            format!("1 gem left, {} moves", self.moves)
        } else {
            format!("{} gems left, {} moves", self.left, self.moves)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    fn board(rows: &[&str]) -> GemsGame {
        let h = rows.len();
        let w = rows[0].len();
        let mut cells = Vec::new();
        let mut start = 0;
        for (y, r) in rows.iter().enumerate() {
            for (x, c) in r.bytes().enumerate() {
                cells.push(match c {
                    b'#' => WALL,
                    b'o' => STOP,
                    b'x' => MINE,
                    b'*' => GEM,
                    b'@' => {
                        start = y * w + x;
                        BLANK
                    }
                    _ => BLANK,
                });
            }
        }
        GemsGame::new(w, h, cells, start)
    }

    fn press(g: &mut GemsGame, k: char) -> Option<Mv> {
        match g.input(&Input::Key(k as u32)) {
            Act::Move(m) => Some(g.apply(m)),
            _ => None,
        }
    }

    #[test]
    fn slides_stop_where_they_should() {
        let mut g = board(&["#######", "#@..*.#", "#.....#", "#..o..#", "#######"]);
        // Right: gem on the way, stops before the wall at x=5.
        let inv = press(&mut g, '6').unwrap();
        assert_eq!(g.ball, 7 + 5);
        assert_eq!(g.left, 0);
        assert!(g.solved());
        g.apply(inv);
        assert_eq!((g.ball, g.left, g.moves), (7 + 1, 1, 0));
        // Down-right: (2,2), (3,3) is a stop.
        press(&mut g, '3').unwrap();
        assert_eq!(g.ball, 3 * 7 + 3);
        // Blocked: up-left of the wall corner does nothing.
        let mut g = board(&["#####", "#@..#", "#...#", "#####", "#####"]);
        assert!(press(&mut g, '7').is_none());
        assert!(press(&mut g, '4').is_none());
        // Down stops before the wall.
        press(&mut g, '2').unwrap();
        assert_eq!(g.ball, 2 * 5 + 1);
    }

    #[test]
    fn mine_kills_and_undo_restores() {
        let mut g = board(&["#######", "#@*.x*#", "#.....#", "#######", "#######"]);
        let inv = press(&mut g, '6').unwrap();
        assert!(g.dead && !g.solved());
        assert_eq!(g.status(), "Hit a mine: undo.");
        assert_eq!(g.left, 1);
        assert!(press(&mut g, '4').is_none());
        g.apply(inv);
        assert!(!g.dead);
        assert_eq!((g.ball, g.left, g.moves), (8, 2, 0));
        assert_eq!(g.cells[9], GEM);
    }

    fn walk(id_params: &str, seed: &str) {
        let desc = generate("gems", id_params, seed).unwrap();
        let (w, h, cells, start, route) = parse(&desc).unwrap();
        let route = route.expect("route stored");
        let mut game = load("gems", &desc).unwrap();
        let mut g = GemsGame::new(w, h, cells, start);
        assert!(g.left >= 3);
        for &d in &route {
            let k = DIGITS[d as usize] as u32;
            assert!(game.input(&Input::Key(k)), "route step blocked");
            assert!(!game.status().starts_with("Hit"), "mine on route");
            if let Act::Move(m) = g.input(&Input::Key(k)) {
                g.apply(m);
            }
            assert!(!g.dead);
        }
        assert!(game.solved());
        assert!(g.solved());
    }

    #[test]
    fn stored_route_collects_everything() {
        for seed in ["a", "b", "c", "d", "e"] {
            walk("w=10,h=8", seed);
            walk("w=40,h=30", seed);
        }
        walk("w=5,h=5", "q");
        walk("w=200,h=150", "z");
    }

    #[test]
    fn click_picks_sector() {
        let g = board(&["#######", "#.....#", "#..@..#", "#.....#", "#######"]);
        let (bx, by) = (3.5, 2.5);
        assert_eq!(g.dir_of_click(bx + 2.0, by), Some(4));
        assert_eq!(g.dir_of_click(bx - 2.0, by - 2.0), Some(0));
        assert_eq!(g.dir_of_click(bx + 0.2, by - 2.0), Some(1));
        assert_eq!(g.dir_of_click(bx + 2.0, by + 1.5), Some(7));
        assert_eq!(g.dir_of_click(bx + 0.1, by), None);
    }

    #[test]
    fn moves_are_animated() {
        let view = View { x0: 0.0, y0: 0.0, x1: 7.0, y1: 5.0, scale: 40.0 };
        let shot = |g: &GemsGame, t: Option<f32>| {
            let mut c = Canvas::default();
            match t {
                Some(t) => g.draw_anim(&view, &Theme::LIGHT, &mut c, t),
                None => g.draw(&view, &Theme::LIGHT, &mut c),
            }
            c.cmds
        };
        let mut g = board(&["#######", "#@.*..#", "#.....#", "#.....#", "#######"]);
        assert_eq!(g.anim_ms(), 0);
        let check = |g: &GemsGame| {
            assert_eq!(g.anim_ms(), 140);
            assert_ne!(shot(g, Some(0.5)), shot(g, None));
            assert_eq!(shot(g, Some(1.0)), shot(g, None));
        };
        let inv = press(&mut g, '6').unwrap();
        check(&g);
        let redo = g.apply(inv);
        check(&g);
        g.apply(redo);
        check(&g);
        let solve = g.solve_move();
        let back = g.apply(solve);
        assert_eq!(g.anim_ms(), 0);
        g.apply(back);
        assert_eq!(g.anim_ms(), 0);
    }

    #[test]
    fn largest_preset_generates() {
        let t = std::time::Instant::now();
        let desc = generate("gems", "w=1000,h=700", "big").unwrap();
        let (_, _, _, _, route) = parse(&desc).unwrap();
        eprintln!("1000x700: {:?}, route {:?}", t.elapsed(), route.map(|r| r.len()));
        assert!(load("gems", &desc).is_ok());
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
    fn solving_goes_on_from_the_ball() {
        for seed in 0..20 {
            let seed = seed.to_string();
            let desc = crate::generate("gems", "w=15,h=12", &seed).unwrap();
            let mut play = crate::Play::new("gems", "w=15,h=12", &seed, &desc).unwrap();
            let (w, h, cells, start, _) = parse(&desc).unwrap();
            let mut g = GemsGame::new(w, h, cells, start);
            let mut rng = Rng::new(7);
            for _ in 0..200 {
                let d = rng.below(8);
                let (e, len, _) = slide(&g.cells, w, h, g.ball, d, |_| {});
                // Into a mine only as the last move.
                if len == 0 || (g.cells[e] == MINE && g.moves < 8) {
                    continue;
                }
                assert!(play.input(&Input::Key(DIGITS[d] as u32)));
                g.apply(Mv::Slide(d as u8));
                if g.dead || g.solved() {
                    break;
                }
            }
            if g.solved() {
                continue;
            }
            // The way is slides by the rules, after at most a step back
            // from the mine and one to the start.
            let steps = g.solve_steps().unwrap();
            let count = steps.len();
            let mut placed = 0;
            for mv in steps {
                match mv {
                    Mv::Slide(d) => assert!(matches!(g.try_slide(d), Act::Move(_))),
                    Mv::Set { .. } => placed += 1,
                }
                g.apply(mv);
                assert!(!g.dead);
            }
            assert!(g.solved() && placed <= 2, "seed {seed}");
            solve_takes(&mut play, &desc, count);
        }
    }

    #[test]
    fn solving_steps_back_from_a_mine() {
        // One slide down-right onto the mine; from the start one right wins.
        let mut g = board(&["#######", "#@..*o#", "#.....#", "#..x..#", "#######"]);
        press(&mut g, '3').unwrap();
        assert!(g.dead);
        let steps = g.solve_steps().unwrap();
        assert_eq!(steps.len(), 2);
        for mv in steps {
            g.apply(mv);
        }
        assert!(g.solved() && g.moves == 1);
    }
}
