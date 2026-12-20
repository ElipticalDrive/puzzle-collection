//! Tube Sort: coloured balls are stacked in tubes; move one ball at a time
//! until every tube is empty or full of one colour.
//!
//! Generation (rule `match`, a ball only goes onto its own colour or into an
//! empty tube): a random deal is not always solvable, so a solution is found
//! and stored.
//! 1. Deal the balls into `colours` tubes at random and search depth first
//!    (explicit stack, positions remembered regardless of tube order, at most
//!    [`NODE_CAP`] positions per deal).
//! 2. Where that keeps failing, the colours are split into small groups, each
//!    dealt into its own tubes and solved with the empty tubes. Solving a group
//!    leaves as many tubes empty as before, so the group solutions play one
//!    after another. The tubes are then shuffled.
//! 3. If even two colours cannot be dealt solvably (one empty tube, deep
//!    tubes), balls are moved backwards from the sorted position by moves that
//!    are legal forwards. Such a start may have partly filled tubes.
//!
//! With rule `any` (a ball goes onto any ball) one empty tube is enough to
//! reach every order, so any deal is solvable and no solution is stored.

use std::collections::HashSet;

use crate::{
    Act, Button, Canvas, Cursor, Game, Input, Keyed, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session,
    Theme, View, Writer, key,
};

pub struct TubeSort;

const MAX_COLOURS: usize = 60;
const MAX_CAP: usize = 12;
const MAX_SPARE: usize = 6;
/// Most positions one search visits.
const NODE_CAP: usize = 300_000;
/// Positions spent on whole-board deals before splitting into groups.
const DIRECT_BUDGET: usize = 1_200_000;
/// Positions one group's search may visit, and all group searches together.
const BLOCK_CAP: usize = 20_000;
const BLOCK_BUDGET: usize = 1_500_000;
/// Positions visited to solve from where the player is.
const PLAY_CAP: usize = 50_000;
/// Colours per group to start with.
const BLOCK: usize = 8;
const MAX_SOLUTION: usize = 1 << 20;
/// The number on a ball; dark in both themes, as it sits on a palette colour.
const BALL_INK: u32 = 0x1B1C1F;
/// How long a ball takes to lift out, travel and drop in.
const MOVE_MS: u32 = 160;

static SPEC: [ParamSpec; 4] = [
    ParamSpec::int("colours", "Colours", 2, MAX_COLOURS as i64, 6),
    ParamSpec::int("cap", "Balls per tube", 2, MAX_CAP as i64, 4),
    ParamSpec::int("spare", "Empty tubes", 1, MAX_SPARE as i64, 2),
    ParamSpec::choice("rule", "Drop onto", &["match", "any"], 0),
];

impl Puzzle for TubeSort {
    fn id(&self) -> &'static str {
        "tubesort"
    }
    fn name(&self) -> &'static str {
        "Tube Sort"
    }
    fn blurb(&self) -> &'static str {
        "Sort the balls until every tube is empty or full of one colour."
    }
    fn animated(&self) -> bool {
        true
    }
    fn help(&self) -> &'static str {
        "Click a tube to lift its top ball, then click another tube to drop it, or drag from tube to tube. \
         Click the same tube or right-click to put it back; \
         a drag let go where the ball cannot go puts it back too. A ball goes into a tube with room that is empty \
         or has the same colour on top (with the rule \"any\", into any tube with room). Every start can be \
         sorted at every size, and any sorted arrangement wins. With many colours the start is built from \
         groups of colours that can each be sorted alone; with one empty tube and deep tubes some tubes may \
         start partly filled. Keys: the arrows move a frame from tube to tube, Enter clicks its tube (lift, \
         then drop; Enter on the same tube puts the ball back), X on another tube puts it back too. \
         Solve goes on from where you are, a ball to an undo step (or several with many balls), if it finds a way \
         from there (not proven shortest), and else goes back to the start first."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4 colours", "colours=4,cap=4,spare=2,rule=match"),
            ("6 colours", "colours=6,cap=4,spare=2,rule=match"),
            ("8 colours", "colours=8,cap=4,spare=2,rule=match"),
            ("10 colours, 5 deep", "colours=10,cap=5,spare=2,rule=match"),
            ("12 colours", "colours=12,cap=4,spare=2,rule=match"),
            ("20 colours", "colours=20,cap=4,spare=2,rule=match"),
            ("60 colours, 8 deep", "colours=60,cap=8,spare=2,rule=match"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (colours, cap, spare) = (p.usize("colours"), p.usize("cap"), p.usize("spare"));
        let any = p.get("rule") == 1;
        let (tubes, solution) =
            if any { (deal(colours, cap, spare, rng), Vec::new()) } else { generate_match(colours, cap, spare, rng) };
        let mut out = Writer::new();
        out.var(colours as u64);
        out.var(cap as u64);
        out.var(spare as u64);
        out.u8(any as u8);
        for i in 0..tubes.len() {
            out.var(tubes.len_of(i) as u64);
            out.bytes(tubes.tube(i));
        }
        out.var(solution.len() as u64);
        for (from, to) in solution {
            out.u8(from);
            out.u8(to);
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let (mut game, solution) = parse(desc)?;
        game.solution = solution;
        Ok(Session::boxed(game))
    }
}

/// A position: tube `i` holds `len[i]` balls from the bottom, colours `1..`.
#[derive(Clone)]
struct Tubes {
    cap: usize,
    balls: Vec<u8>,
    len: Vec<u8>,
}

impl Tubes {
    fn empty(n: usize, cap: usize) -> Tubes {
        Tubes { cap, balls: vec![0; n * cap], len: vec![0; n] }
    }

    /// Tube `i` full of colour `i + 1` for `i < colours`, then `spare` empty.
    fn sorted(colours: usize, cap: usize, spare: usize) -> Tubes {
        let mut t = Tubes::empty(colours + spare, cap);
        for i in 0..colours {
            for _ in 0..cap {
                t.push(i, i as u8 + 1);
            }
        }
        t
    }

    fn len(&self) -> usize {
        self.len.len()
    }

    fn len_of(&self, i: usize) -> usize {
        self.len[i] as usize
    }

    fn tube(&self, i: usize) -> &[u8] {
        &self.balls[i * self.cap..i * self.cap + self.len_of(i)]
    }

    fn top(&self, i: usize) -> Option<u8> {
        self.tube(i).last().copied()
    }

    fn push(&mut self, i: usize, c: u8) {
        let at = i * self.cap + self.len_of(i);
        self.balls[at] = c;
        self.len[i] += 1;
    }

    fn pop(&mut self, i: usize) -> u8 {
        self.len[i] -= 1;
        let at = i * self.cap + self.len_of(i);
        std::mem::take(&mut self.balls[at])
    }

    fn shift(&mut self, from: usize, to: usize) {
        let c = self.pop(from);
        self.push(to, c);
    }

    /// Length of the run of equal colours on top.
    fn run(&self, i: usize) -> usize {
        let t = self.tube(i);
        t.iter().rev().take_while(|&&c| Some(&c) == t.last()).count()
    }

    /// Full of one colour.
    fn full(&self, i: usize) -> bool {
        self.len_of(i) == self.cap && self.run(i) == self.cap
    }

    fn is_sorted(&self) -> bool {
        (0..self.len()).all(|i| self.len[i] == 0 || self.full(i))
    }

    fn legal(&self, from: usize, to: usize, any: bool) -> bool {
        from != to
            && self.len[from] > 0
            && self.len_of(to) < self.cap
            && (any || self.len[to] == 0 || self.top(from) == self.top(to))
    }

    /// An order-independent share of the position hash.
    fn code(&self, i: usize) -> u64 {
        let mut x =
            self.tube(i).iter().fold(0x9E37_79B9_7F4A_7C15u64, |h, &c| (h ^ c as u64).wrapping_mul(0x0100_0000_01B3));
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }
}

/// `count` balls from `from` to `to`, one after another.
#[derive(Clone, Copy)]
struct Pour {
    from: u8,
    to: u8,
    count: u8,
    score: i16,
}

/// Every useful pour of a top run, the most promising last.
fn pours(t: &Tubes, targets: &mut [Vec<u8>], out: &mut Vec<Pour>) {
    let start = out.len();
    targets.iter_mut().for_each(Vec::clear);
    let mut empty = None;
    for i in 0..t.len() {
        match t.top(i) {
            None => empty = empty.or(Some(i)),
            Some(c) if t.len_of(i) < t.cap => targets[c as usize].push(i as u8),
            Some(_) => {}
        }
    }
    for from in 0..t.len() {
        let Some(c) = t.top(from) else { continue };
        let (len, run) = (t.len_of(from), t.run(from));
        if run == t.cap {
            continue;
        }
        let uniform = run == len;
        for &to in &targets[c as usize] {
            let to = to as usize;
            if to == from {
                continue;
            }
            let count = run.min(t.cap - t.len_of(to));
            let to_uniform = t.run(to) == t.len_of(to);
            // Pouring the larger of two one-colour tubes onto the smaller is wasted.
            if uniform && to_uniform && len > t.len_of(to) {
                continue;
            }
            let score = if count < run {
                10
            } else if to_uniform && t.len_of(to) + count == t.cap {
                100
            } else if uniform {
                90
            } else {
                70
            };
            out.push(Pour { from: from as u8, to: to as u8, count: count as u8, score: score + run as i16 });
        }
        if let Some(to) = empty
            && !uniform
        {
            let under = t.tube(from)[len - run - 1] as usize;
            let score = if targets[under].iter().any(|&x| x as usize != from) { 50 } else { 30 };
            out.push(Pour { from: from as u8, to: to as u8, count: run as u8, score: score + run as i16 });
        }
    }
    out[start..].sort_by_key(|p| p.score);
}

/// Depth-first search for a solution under rule `match`, visiting at most
/// `cap` positions. Returns the moves (if found) and the positions visited.
fn search(start: &Tubes, cap: usize) -> (Option<Vec<(u8, u8)>>, usize) {
    let mut t = start.clone();
    let mut targets = vec![Vec::new(); MAX_COLOURS + 1];
    let mut key = (0..t.len()).fold(0u64, |k, i| k.wrapping_add(t.code(i)));
    let mut seen = HashSet::new();
    seen.insert(key);
    // Untried pours of all open positions, and where each position's begin.
    let mut open: Vec<Pour> = Vec::new();
    let mut frames = vec![0usize];
    let mut path: Vec<Pour> = Vec::new();
    let mut nodes = 1;
    pours(&t, &mut targets, &mut open);

    let apply = |t: &mut Tubes, key: &mut u64, from: u8, to: u8, count: u8| {
        let (a, b) = (from as usize, to as usize);
        *key = key.wrapping_sub(t.code(a)).wrapping_sub(t.code(b));
        for _ in 0..count {
            t.shift(a, b);
        }
        *key = key.wrapping_add(t.code(a)).wrapping_add(t.code(b));
    };

    while let Some(&base) = frames.last() {
        if t.is_sorted() {
            let moves = path.iter().flat_map(|p| std::iter::repeat_n((p.from, p.to), p.count as usize)).collect();
            return (Some(moves), nodes);
        }
        if open.len() == base {
            frames.pop();
            if let Some(p) = path.pop() {
                apply(&mut t, &mut key, p.to, p.from, p.count);
            }
            continue;
        }
        let p = open.pop().expect("a pour above the frame");
        apply(&mut t, &mut key, p.from, p.to, p.count);
        if !seen.insert(key) {
            apply(&mut t, &mut key, p.to, p.from, p.count);
            continue;
        }
        nodes += 1;
        if nodes > cap {
            break;
        }
        path.push(p);
        frames.push(open.len());
        pours(&t, &mut targets, &mut open);
    }
    (None, nodes)
}

/// A way to sort any position under rule `any`, colour by colour.
fn any_way(start: &Tubes, colours: usize) -> Vec<(u8, u8)> {
    let mut t = start.clone();
    let mut way = Vec::new();
    let mut go = |t: &mut Tubes, from: usize, to: usize, count: usize| {
        for _ in 0..count {
            t.shift(from, to);
            way.push((from as u8, to as u8));
        }
    };
    let cap = t.cap;
    loop {
        // Fill tubes from each other until none is partly filled: the room
        // left is always that of some whole tubes.
        loop {
            let partly = |&i: &usize| t.len[i] > 0 && t.len_of(i) < cap;
            let Some(from) = (0..t.len()).filter(partly).min_by_key(|&i| t.len[i]) else { break };
            let Some(to) = (0..t.len()).filter(partly).filter(|&i| i != from).max_by_key(|&i| t.len[i]) else { break };
            go(&mut t, from, to, 1);
        }
        let open: Vec<usize> = (0..t.len()).filter(|&i| t.len[i] > 0 && !t.full(i)).collect();
        let Some(empty) = (0..t.len()).find(|&i| t.len[i] == 0).filter(|_| open.len() > 1) else { return way };
        let count = |t: &Tubes, i: usize, c: u8| t.tube(i).iter().filter(|&&b| b == c).count();
        let on_top = |t: &Tubes, i: usize, c: u8| if t.top(i) == Some(c) { t.run(i) } else { 0 };
        let buried = |t: &Tubes, i: usize, c: u8| count(t, i, c) > on_top(t, i, c);
        // The colour with the fewest tubes to dig in.
        let c = (1..=colours as u8)
            .filter(|&c| open.iter().any(|&i| count(&t, i, c) > 0))
            .min_by_key(|&c| open.iter().filter(|&&i| buried(&t, i, c)).count())
            .expect("an open tube holds balls");
        for &i in &open {
            if !buried(&t, i, c) {
                continue;
            }
            // Bring its balls of colour c on top, by way of the empty tube and
            // another that lends the room its top balls take.
            let k = count(&t, i, c);
            let by = *open.iter().find(|&&j| j != i).expect("two open tubes");
            go(&mut t, by, empty, k);
            while let Some(ball) = t.top(i) {
                go(&mut t, i, if ball == c { by } else { empty }, 1);
            }
            go(&mut t, empty, i, cap - k);
            go(&mut t, by, i, k);
            go(&mut t, empty, by, k);
        }
        for &i in &open {
            let k = on_top(&t, i, c);
            go(&mut t, i, empty, k);
        }
    }
}

/// The balls of `colours` colours shuffled into as many full tubes, plus
/// `spare` empty ones; never already sorted.
fn deal(colours: usize, cap: usize, spare: usize, rng: &mut Rng) -> Tubes {
    let mut balls: Vec<u8> = (0..colours * cap).map(|i| (i / cap) as u8 + 1).collect();
    loop {
        rng.shuffle(&mut balls);
        let mut t = Tubes::empty(colours + spare, cap);
        for (i, &c) in balls.iter().enumerate() {
            t.push(i / cap, c);
        }
        if !t.is_sorted() {
            return t;
        }
    }
}

fn generate_match(colours: usize, cap: usize, spare: usize, rng: &mut Rng) -> (Tubes, Vec<(u8, u8)>) {
    let mut spent = 0;
    for _ in 0..40 {
        let t = deal(colours, cap, spare, rng);
        let (solution, nodes) = search(&t, NODE_CAP);
        if let Some(s) = solution {
            return (t, s);
        }
        spent += nodes;
        if spent >= DIRECT_BUDGET {
            break;
        }
    }
    in_groups(colours, cap, spare, rng).unwrap_or_else(|| backwards(colours, cap, spare, rng))
}

/// Deal the colours in small groups, each solvable with the empty tubes.
fn in_groups(colours: usize, cap: usize, spare: usize, rng: &mut Rng) -> Option<(Tubes, Vec<(u8, u8)>)> {
    let n = colours + spare;
    let mut t = Tubes::empty(n, cap);
    let mut solution = Vec::new();
    // Which tubes are empty when the next group's turn to be solved comes.
    let mut free: Vec<usize> = (colours..n).collect();
    let (mut first, mut size, mut failures, mut spent) = (0, BLOCK, 0, 0);
    while first < colours {
        let left = colours - first;
        // Never leave a single colour over: alone it would be sorted already.
        let k = if left <= size + 1 { left } else { size };
        let group = deal(k, cap, spare, rng);
        let (found, nodes) = search(&group, BLOCK_CAP);
        spent += nodes;
        let Some(moves) = found else {
            failures += 1;
            if spent >= BLOCK_BUDGET || (size == 2 && failures >= 200) {
                return None;
            }
            if failures >= 6 && size > 2 {
                (size, failures) = (size - 1, 0);
            }
            continue;
        };
        // The group's tube numbers on the whole board.
        let map: Vec<usize> = (first..first + k).chain(free.iter().copied()).collect();
        for i in 0..k {
            for &c in group.tube(i) {
                t.push(first + i, c + first as u8);
            }
        }
        solution.extend(moves.iter().map(|&(a, b)| (map[a as usize], map[b as usize])));
        let mut end = group;
        for (a, b) in moves {
            end.shift(a as usize, b as usize);
        }
        free = (0..end.len()).filter(|&i| end.len_of(i) == 0).map(|i| map[i]).collect();
        first += k;
        failures = 0;
    }
    // Shuffle the tubes and the colour names so the groups do not show.
    let mut place: Vec<usize> = (0..n).collect();
    rng.shuffle(&mut place);
    let mut name: Vec<u8> = (1..=colours as u8).collect();
    rng.shuffle(&mut name);
    let mut out = Tubes::empty(n, cap);
    for (i, &to) in place.iter().enumerate() {
        for &c in t.tube(i) {
            out.push(to, name[c as usize - 1]);
        }
    }
    Some((out, solution.into_iter().map(|(a, b)| (place[a] as u8, place[b] as u8)).collect()))
}

/// Play backwards from the sorted position: a ball may be taken back from a
/// tube whose top two match, or which holds only it, and put anywhere else.
fn backwards(colours: usize, cap: usize, spare: usize, rng: &mut Rng) -> (Tubes, Vec<(u8, u8)>) {
    loop {
        let mut t = Tubes::sorted(colours, cap, spare);
        let mut undo: Vec<(u8, u8)> = Vec::new();
        let mut options = Vec::new();
        for _ in 0..4 * colours * cap {
            options.clear();
            let last = undo.last().map(|&(a, b)| (a as usize, b as usize));
            for from in 0..t.len() {
                if t.len_of(from) == 1 || t.run(from) >= 2 {
                    for to in 0..t.len() {
                        if to != from && t.len_of(to) < cap && last != Some((from, to)) {
                            options.push((from, to));
                        }
                    }
                }
            }
            if options.is_empty() {
                break;
            }
            let (from, to) = options[rng.below(options.len())];
            t.shift(from, to);
            // The forward move takes it back from `to` to `from`.
            undo.push((to as u8, from as u8));
        }
        if !t.is_sorted() {
            undo.reverse();
            return (t, undo);
        }
    }
}

/// Where the tubes stand: `cols` to a row, the last row centred.
struct Layout {
    n: usize,
    cap: usize,
    cols: usize,
    rows: usize,
}

const PITCH: f32 = 1.5;
const MARGIN: f32 = 0.25;
const RADIUS: f32 = 0.45;

impl Layout {
    fn new(n: usize, cap: usize) -> Layout {
        // The shape closest to 3:2.
        let off = |cols: usize| {
            let ratio = (cols as f32 * PITCH) / (n.div_ceil(cols) as f32 * (cap as f32 + 1.6));
            (ratio / 1.5).ln().abs()
        };
        let cols = (1..=n).min_by(|&a, &b| off(a).total_cmp(&off(b))).unwrap_or(1);
        Layout { n, cap, cols, rows: n.div_ceil(cols) }
    }

    fn row_height(&self) -> f32 {
        self.cap as f32 + 1.6
    }

    fn size(&self) -> (f32, f32) {
        (self.cols as f32 * PITCH + 2.0 * MARGIN, self.rows as f32 * self.row_height() + 2.0 * MARGIN)
    }

    /// Left edge of a row.
    fn left(&self, row: usize) -> f32 {
        let count = (self.n - row * self.cols).min(self.cols);
        MARGIN + (self.cols - count) as f32 * PITCH / 2.0
    }

    /// Centre line of tube `i`, and the top of its strip (where a lifted ball hangs).
    fn origin(&self, i: usize) -> (f32, f32) {
        let (row, col) = (i / self.cols, i % self.cols);
        (self.left(row) + (col as f32 + 0.5) * PITCH, MARGIN + row as f32 * self.row_height())
    }

    fn at(&self, x: f32, y: f32) -> Option<usize> {
        if y < MARGIN {
            return None;
        }
        let row = ((y - MARGIN) / self.row_height()) as usize;
        if row >= self.rows || x < self.left(row) {
            return None;
        }
        let col = ((x - self.left(row)) / PITCH) as usize;
        let i = row * self.cols + col;
        (col < self.cols && i < self.n).then_some(i)
    }
}

struct TubeGame {
    colours: usize,
    any: bool,
    tubes: Tubes,
    /// The start, and the stored solution from there.
    start: Tubes,
    solution: Solution,
    layout: Layout,
    /// Tubes full of one colour.
    done: usize,
    moves: usize,
    /// The tube whose top ball is lifted.
    lifted: Option<usize>,
    /// The tube lifted by the press now held, for dragging.
    drag: Option<usize>,
    /// The ball of the last move, for its motion.
    moved: Option<Moved>,
    /// Its cells are the tubes' places; those past the last tube are not used.
    cursor: Cursor,
}

/// One ball carried from tube `from` to tube `to`.
#[derive(Clone, Copy)]
struct Moved {
    from: u8,
    to: u8,
    /// It already hung above `from`, lifted, when it was moved.
    hung: bool,
}

enum TubeMove {
    One { from: u8, to: u8, back: bool },
    All(Tubes, usize),
}

/// The stored solution, as `(from, to)` moves.
type Solution = Vec<(u8, u8)>;

fn parse(desc: &[u8]) -> Result<(TubeGame, Solution), String> {
    let corrupt = || "puzzle description is corrupt".to_string();
    let mut r = Reader::new(desc);
    let colours = r.range(2, MAX_COLOURS)?;
    let cap = r.range(2, MAX_CAP)?;
    let spare = r.range(1, MAX_SPARE)?;
    let any = match r.u8()? {
        0 => false,
        1 => true,
        _ => return Err(corrupt()),
    };
    let n = colours + spare;
    let mut tubes = Tubes::empty(n, cap);
    let mut count = [0usize; MAX_COLOURS + 1];
    for i in 0..n {
        let len = r.range(0, cap)?;
        for &c in r.take(len)? {
            if c == 0 || c as usize > colours {
                return Err(corrupt());
            }
            count[c as usize] += 1;
            tubes.push(i, c);
        }
    }
    if count[1..=colours].iter().any(|&k| k != cap) {
        return Err(corrupt());
    }
    let moves = r.range(0, MAX_SOLUTION)?;
    let mut solution = Vec::new();
    for _ in 0..moves {
        let (from, to) = (r.u8()?, r.u8()?);
        if from as usize >= n || to as usize >= n || from == to {
            return Err(corrupt());
        }
        solution.push((from, to));
    }
    let done = (0..n).filter(|&i| tubes.full(i)).count();
    let layout = Layout::new(n, cap);
    let cursor = Cursor::new(layout.cols, layout.rows);
    let game = TubeGame {
        colours,
        any,
        start: tubes.clone(),
        solution: Vec::new(),
        tubes,
        layout,
        done,
        moves: 0,
        lifted: None,
        drag: None,
        moved: None,
        cursor,
    };
    Ok((game, solution))
}

impl TubeGame {
    fn drop_on(&self, from: usize, to: usize) -> Act<TubeMove> {
        if self.tubes.legal(from, to, self.any) {
            Act::Move(TubeMove::One { from: from as u8, to: to as u8, back: false })
        } else {
            Act::None
        }
    }

    fn put_back(&mut self) -> Act<TubeMove> {
        if self.lifted.take().is_some() { Act::Redraw } else { Act::None }
    }

    /// What a press on tube `i` does.
    fn click(&mut self, i: usize, button: Button) -> Act<TubeMove> {
        if button != Button::Left {
            return self.put_back();
        }
        match self.lifted {
            Some(from) if from == i => self.put_back(),
            Some(from) => self.drop_on(from, i),
            None if self.tubes.len[i] > 0 => {
                self.lifted = Some(i);
                Act::Redraw
            }
            None => Act::None,
        }
    }

    /// An arrow, Enter or X.
    fn key(&mut self, code: u32) -> Act<TubeMove> {
        let before = self.cursor.cell();
        match self.cursor.key(code) {
            // On the lifted tube itself Enter puts the ball back, and X does nothing.
            Keyed::Press(i, Button::Right) if self.lifted == Some(i) => Act::None,
            Keyed::Press(i, button) => {
                self.drag = None;
                self.click(i, button)
            }
            Keyed::Moved => {
                let last = self.tubes.len() - 1;
                if self.cursor.cell().is_some_and(|i| i > last) {
                    // The last row is short: stop on its last tube.
                    self.cursor.pointer(Some(last));
                    self.cursor.key(key::ENTER);
                }
                if self.cursor.cell() == before { Act::None } else { Act::Redraw }
            }
            Keyed::Nothing => Act::None,
        }
    }

    /// The keyboard cursor: a frame around a whole tube, in two colours like
    /// [`Cursor::draw`].
    fn frame(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let Some(i) = self.cursor.cell() else { return };
        let (x, y) = self.layout.origin(i);
        let width = (2.5 / c.tiny(v).unwrap_or(v.scale)).max(0.08);
        for (inset, width, colour) in [(0.0, width, t.accent), (0.75 * width, width / 2.0, t.cell)] {
            let (l, r) = (x - 0.69 + inset, x + 0.69 - inset);
            let (a, b) = (y - 0.05 + inset, y + self.tubes.cap as f32 + 1.4 - inset);
            c.line(l - width / 2.0, a, r + width / 2.0, a, width, colour);
            c.line(l - width / 2.0, b, r + width / 2.0, b, width, colour);
            c.line(l, a, l, b, width, colour);
            c.line(r, a, r, b, width, colour);
        }
    }

    /// Height of a ball lifted out of tube `i`.
    fn hang(&self, i: usize) -> f32 {
        self.layout.origin(i).1 + 0.5
    }

    /// Height of the ball `k` from the bottom of tube `i`.
    fn slot(&self, i: usize, k: usize) -> f32 {
        self.layout.origin(i).1 + 1.05 + self.tubes.cap as f32 + 0.15 - 0.55 - k as f32
    }

    /// Where the moved ball is, `t` of the way up out of one tube, across to
    /// the other and down into it, at an even speed along that path.
    fn travel(&self, m: Moved, t: f32) -> (f32, f32) {
        let (from, to) = (m.from as usize, m.to as usize);
        let (ax, bx) = (self.layout.origin(from).0, self.layout.origin(to).0);
        let (above_a, above_b) = (self.hang(from), self.hang(to));
        // The source has already lost the ball: it sat on the ones left.
        let start = if m.hung { above_a } else { self.slot(from, self.tubes.len_of(from)) };
        let end = if self.lifted == Some(to) { above_b } else { self.slot(to, self.tubes.len_of(to) - 1) };
        let path = [(ax, start), (ax, above_a), (bx, above_b), (bx, end)];
        let length = |w: &[(f32, f32)]| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        let mut left = t * path.windows(2).map(length).sum::<f32>();
        for w in path.windows(2) {
            let d = length(w);
            if left < d {
                let f = left / d;
                return (w[0].0 + (w[1].0 - w[0].0) * f, w[0].1 + (w[1].1 - w[0].1) * f);
            }
            left -= d;
        }
        (bx, end)
    }

    fn ball(&self, v: &View, c: &mut Canvas, x: f32, y: f32, ball: u8) {
        let n = ball as usize - 1;
        c.disc(x, y, RADIUS, PALETTE[n % PALETTE.len()]);
        if self.colours > PALETTE.len() && v.scale >= 14.0 {
            c.num(x, y, 0.5, BALL_INK, ball as u64);
        }
    }

    /// The board with the last move `done` of the way done (1: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        let cap = self.tubes.cap;
        let moving = self.moved.filter(|_| done < 1.0 && v.stride() == 1);
        for i in 0..self.tubes.len() {
            let (x, y) = self.layout.origin(i);
            if x + PITCH < v.x0 || x - PITCH > v.x1 || y > v.y1 || y + self.layout.row_height() < v.y0 {
                continue;
            }
            let full = self.tubes.full(i);
            let lip = y + 1.05;
            let bottom = lip + cap as f32 + 0.15;
            let (l, r) = (x - 0.56, x + 0.56);
            c.rect(l, lip, r - l, bottom - lip, if full { t.good_bg } else { t.cell });
            let (width, colour) = if full {
                (0.14, t.good)
            } else if self.lifted == Some(i) {
                (0.12, t.accent)
            } else {
                (0.08, t.grid_bold)
            };
            let e = width / 2.0;
            c.line(l, lip, l, bottom + e, width, colour);
            c.line(r, lip, r, bottom + e, width, colour);
            c.line(l - e, bottom, r + e, bottom, width, colour);
            let mut balls = self.tubes.tube(i);
            // The ball on its way is drawn after all tubes, over them.
            if moving.is_some_and(|m| m.to as usize == i) {
                balls = &balls[..balls.len() - 1];
            }
            for (k, &ball) in balls.iter().enumerate() {
                let raised = self.lifted == Some(i) && k + 1 == self.tubes.len_of(i);
                self.ball(v, c, x, if raised { self.hang(i) } else { self.slot(i, k) }, ball);
            }
        }
        if let Some(m) = moving
            && let Some(ball) = self.tubes.top(m.to as usize)
        {
            let (x, y) = self.travel(m, done);
            self.ball(v, c, x, y, ball);
        }
        self.frame(v, t, c);
    }
}

impl Rules for TubeGame {
    type Move = TubeMove;

    fn size(&self) -> (f32, f32) {
        self.layout.size()
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        let (x, y) = self.layout.origin(self.cursor.cell()?);
        Some([x - 0.69, y - 0.05, x + 0.69, y + self.tubes.cap as f32 + 1.4])
    }

    fn input(&mut self, input: &Input) -> Act<TubeMove> {
        match *input {
            Input::Down { x, y, button } => {
                self.drag = None;
                let at = self.layout.at(x, y);
                let hidden = self.cursor.pointer(at);
                let Some(i) = at else { return self.put_back().or_redraw(hidden) };
                let empty_handed = self.lifted.is_none();
                let act = self.click(i, button);
                if empty_handed && self.lifted == Some(i) {
                    self.drag = Some(i);
                }
                act.or_redraw(hidden)
            }
            // The end of a drag: onto another tube it moves the ball, anywhere else it goes back.
            Input::Up { x, y, button: Button::Left } => {
                let Some(from) = self.drag.take() else { return Act::None };
                match self.layout.at(x, y) {
                    Some(to) if to == from => Act::None,
                    Some(to) if self.tubes.legal(from, to, self.any) => self.drop_on(from, to),
                    _ => self.put_back(),
                }
            }
            Input::Key(code) => self.key(code),
            _ => Act::None,
        }
    }

    fn label(&self, mv: &TubeMove) -> Option<String> {
        let TubeMove::One { from, to, .. } = *mv else { return None };
        Some(format!("tube {} to {}", u32::from(from) + 1, u32::from(to) + 1))
    }

    fn apply(&mut self, mv: TubeMove) -> TubeMove {
        let lifted = self.lifted.take();
        self.drag = None;
        self.moved = None;
        match mv {
            TubeMove::One { from, to, back } => {
                let (a, b) = (from as usize, to as usize);
                self.done -= self.tubes.full(a) as usize + self.tubes.full(b) as usize;
                self.tubes.shift(a, b);
                self.moved = Some(Moved { from, to, hung: lifted == Some(a) });
                self.done += self.tubes.full(a) as usize + self.tubes.full(b) as usize;
                self.moves = if back { self.moves - 1 } else { self.moves + 1 };
                TubeMove::One { from: to, to: from, back: !back }
            }
            TubeMove::All(tubes, moves) => {
                let old = std::mem::replace(&mut self.tubes, tubes);
                self.done = (0..self.tubes.len()).filter(|&i| self.tubes.full(i)).count();
                TubeMove::All(old, std::mem::replace(&mut self.moves, moves))
            }
        }
    }

    fn solved(&self) -> bool {
        // Every ball is then in a full tube of its colour.
        self.done == self.colours
    }

    fn solve_move(&self) -> TubeMove {
        let spare = self.tubes.len() - self.colours;
        TubeMove::All(Tubes::sorted(self.colours, self.tubes.cap, spare), self.moves)
    }

    /// What is left of the stored solution if the player is on it, else any way
    /// found from here, else back to the start.
    fn solve_steps(&self) -> Option<Vec<TubeMove>> {
        let steps = |way: &[(u8, u8)]| -> Vec<TubeMove> {
            way.iter().map(|&(from, to)| TubeMove::One { from, to, back: false }).collect()
        };
        let mut t = self.start.clone();
        let mut on_it = None;
        for (k, &(from, to)) in self.solution.iter().enumerate() {
            if t.len == self.tubes.len && t.balls == self.tubes.balls {
                on_it = Some(k);
            }
            if !t.legal(from as usize, to as usize, self.any) {
                return None;
            }
            t.shift(from as usize, to as usize);
        }
        if let Some(k) = on_it.filter(|_| t.is_sorted()) {
            return Some(steps(&self.solution[k..]));
        }
        if let Some(way) = search(&self.tubes, PLAY_CAP).0 {
            return Some(steps(&way));
        }
        if self.any {
            return Some(steps(&any_way(&self.tubes, self.colours)));
        }
        let back = [TubeMove::All(self.start.clone(), 0)];
        (t.is_sorted() && !self.solution.is_empty()).then(|| back.into_iter().chain(steps(&self.solution)).collect())
    }

    fn status(&self) -> String {
        format!(
            "{} of {} tubes sorted, {} move{}.",
            self.done,
            self.colours,
            self.moves,
            if self.moves == 1 { "" } else { "s" }
        )
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 1.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.moved.is_some() { MOVE_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cursor::press_at;

    #[test]
    fn keys_alone_win() {
        let desc = crate::generate("tubesort", "", "keys").unwrap();
        let (model, solution) = parse(&desc).unwrap();
        let mut game = crate::load("tubesort", &desc).unwrap();
        game.input(&Input::Key(key::RIGHT));
        let mut at = 0;
        for (from, to) in solution {
            assert!(!game.solved());
            press_at(&mut *game, model.layout.cols, &mut at, from as usize, key::ENTER);
            press_at(&mut *game, model.layout.cols, &mut at, to as usize, key::ENTER);
        }
        assert!(game.solved(), "{}", game.status());
    }

    #[test]
    fn the_cursor_stays_on_tubes_and_x_puts_back() {
        let desc = crate::generate("tubesort", "colours=6", "d").unwrap();
        let (mut game, _) = parse(&desc).unwrap();
        let (n, cols) = (game.tubes.len(), game.layout.cols);
        for _ in 0..3 * n {
            game.input(&Input::Key(key::RIGHT));
            game.input(&Input::Key(key::DOWN));
        }
        assert_eq!(game.cursor.cell(), Some(n - 1), "{n} tubes, {cols} to a row");
        assert!(matches!(game.input(&Input::Key(key::RIGHT)), Act::None));
        for _ in 0..n {
            game.input(&Input::Key(key::LEFT));
            game.input(&Input::Key(key::UP));
        }
        game.input(&Input::Key(key::ENTER));
        assert_eq!(game.lifted, Some(0));
        assert!(matches!(game.input(&Input::Key('x' as u32)), Act::None));
        game.input(&Input::Key(key::RIGHT));
        assert!(matches!(game.input(&Input::Key('x' as u32)), Act::Redraw));
        assert_eq!(game.lifted, None);
    }

    fn params(text: &str) -> String {
        format!("colours={},rule=match", text.replace('/', ",cap=").replace('+', ",spare="))
    }

    fn click(game: &mut dyn Game, layout: &Layout, i: usize) -> bool {
        let (x, y) = layout.origin(i);
        let (y, button) = (y + 1.5, Button::Left);
        let down = game.input(&Input::Down { x, y, button });
        game.input(&Input::Up { x, y, button }) || down
    }

    /// Play the stored solution by clicking; checks that every move is legal.
    fn play(text: &str, seed: &str) {
        let desc = crate::generate("tubesort", text, seed).unwrap();
        let (mut model, solution) = parse(&desc).unwrap();
        let mut game = crate::load("tubesort", &desc).unwrap();
        assert!(!game.solved(), "{text} {seed}: starts solved");
        for &(from, to) in &solution {
            let (a, b) = (from as usize, to as usize);
            assert!(model.tubes.legal(a, b, false), "{text} {seed}: illegal stored move");
            model.apply(TubeMove::One { from, to, back: false });
            assert!(click(&mut *game, &model.layout, a));
            assert!(click(&mut *game, &model.layout, b));
        }
        assert!(game.solved(), "{text} {seed}: {}", game.status());
        assert!(model.solved() && model.tubes.is_sorted());
        let want = format!("{} moves.", solution.len());
        assert!(solution.len() == 1 || game.status().ends_with(&want), "{}", game.status());
    }

    #[test]
    fn stored_solutions_win_by_clicking() {
        for text in ["2/2+1", "4/4+2", "6/4+2", "10/5+2", "7/3+1", "3/12+6"] {
            for seed in 0..12 {
                play(&params(text), &seed.to_string());
            }
        }
    }

    #[test]
    fn hard_sizes_are_still_solvable() {
        for text in ["2/12+1", "30/6+1", "20/8+2", "40/10+3"] {
            play(&params(text), "x");
        }
    }

    #[test]
    fn largest_preset() {
        let start = std::time::Instant::now();
        play(&params("60/8+2"), "example");
        println!("60 colours, 8 deep: {:?}", start.elapsed());
    }

    #[test]
    fn every_construction_is_solvable() {
        let mut rng = Rng::new(3);
        let groups = in_groups(30, 4, 2, &mut rng).expect("groups of four-deep tubes");
        let back = backwards(5, 6, 1, &mut rng);
        for (mut t, solution) in [groups, back] {
            assert!(!t.is_sorted());
            for (a, b) in solution {
                assert!(t.legal(a as usize, b as usize, false));
                t.shift(a as usize, b as usize);
            }
            assert!(t.is_sorted());
        }
    }

    #[test]
    fn illegal_moves_do_nothing_and_dragging_moves() {
        let desc = crate::generate("tubesort", &params("4/4+2"), "d").unwrap();
        let mut game = crate::load("tubesort", &desc).unwrap();
        let l = Layout::new(6, 4);
        let status = game.status();
        // Lift from a full tube and try another full tube: it stays lifted, nothing moves.
        assert!(click(&mut *game, &l, 0));
        assert!(!click(&mut *game, &l, 1));
        assert!(!game.can_undo() && game.status() == status);
        // The same tube puts it back; an empty tube gives nothing to lift.
        assert!(click(&mut *game, &l, 0));
        assert!(!click(&mut *game, &l, 5));
        let button = Button::Left;
        let ((ax, ay), (bx, by)) = (l.origin(0), l.origin(5));
        game.input(&Input::Down { x: ax, y: ay + 1.5, button });
        game.input(&Input::Drag { x: bx, y: by + 1.5, button });
        game.input(&Input::Up { x: bx, y: by + 1.5, button });
        assert_eq!(game.status(), "0 of 4 tubes sorted, 1 move.");
        assert!(game.undo());
        assert_eq!(game.status(), status);
    }

    #[test]
    fn a_move_is_shown_and_solve_is_not() {
        let desc = crate::generate("tubesort", &params("4/4+2"), "d").unwrap();
        let mut game = crate::load("tubesort", &desc).unwrap();
        let l = Layout::new(6, 4);
        let shot = |g: &dyn Game, t: Option<f32>| {
            let (w, h) = l.size();
            let (v, mut c) = (View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale: 40.0 }, Canvas::default());
            match t {
                Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
                None => g.draw(&v, &Theme::LIGHT, &mut c),
            }
            (c.cmds, c.text)
        };
        let shown = |g: &dyn Game| {
            assert_eq!(g.anim_ms(), MOVE_MS);
            assert_ne!(shot(g, Some(0.5)), shot(g, None));
            assert_eq!(shot(g, Some(1.0)), shot(g, None));
        };
        assert_eq!(game.anim_ms(), 0);
        click(&mut *game, &l, 0);
        click(&mut *game, &l, 5);
        shown(&*game);
        // The ball may be lifted again while it is still on its way.
        click(&mut *game, &l, 5);
        shown(&*game);
        click(&mut *game, &l, 5);
        assert!(game.undo());
        shown(&*game);
        game.solve();
        assert_eq!(game.anim_ms(), 0);
    }

    #[test]
    fn rule_any_drops_onto_any_colour() {
        let desc = crate::generate("tubesort", "colours=4,rule=any", "a").unwrap();
        let (game, solution) = parse(&desc).unwrap();
        assert!(solution.is_empty() && !game.tubes.is_sorted());
        let mut t = game.tubes.clone();
        t.shift(0, 4);
        assert!((1..4).all(|i| !t.legal(i, 0, false) || t.top(i) == t.top(0)));
        assert!((1..4).all(|i| t.legal(i, 0, true)));
    }

    #[test]
    fn solve_goes_on_from_here_or_from_the_start() {
        use crate::puzzles::rowshift::solve_after;
        for (text, seed) in [("colours=6,cap=4", "a"), ("colours=10,cap=5", "b"), ("colours=60,cap=8", "c")] {
            let desc = crate::generate("tubesort", text, seed).unwrap();
            let (model, solution) = parse(&desc).unwrap();
            let press = |i: u8| {
                let (x, y) = model.layout.origin(i as usize);
                Input::Down { x, y: y + 2.0, button: Button::Left }
            };
            let half = solution.len() / 2;
            let made: Vec<Input> = solution[..half].iter().flat_map(|&(a, b)| [press(a), press(b)]).collect();
            let left = solution.len() - half;
            let (entries, moves) = solve_after("tubesort", text, &desc, &made);
            assert_eq!((entries, moves), (left.div_ceil(left.div_ceil(crate::SOLVE_ENTRIES)), left));
        }
        // Played into a dead end: from the start again.
        let mut ends = 0;
        for seed in 0..60 {
            let desc = crate::generate("tubesort", "colours=5,cap=5,spare=1", &seed.to_string()).unwrap();
            let (mut g, solution) = parse(&desc).unwrap();
            g.solution = solution;
            let mut rng = Rng::new(seed);
            for _ in 0..200 {
                let (from, to) = (rng.below(6), rng.below(6));
                if g.tubes.legal(from, to, false) {
                    g.apply(TubeMove::One { from: from as u8, to: to as u8, back: false });
                }
            }
            if g.solved() || search(&g.tubes, PLAY_CAP).0.is_some() {
                continue;
            }
            ends += 1;
            let steps = g.solve_steps().unwrap();
            assert!(steps.len() == 1 + g.solution.len() && matches!(steps[0], TubeMove::All(..)));
            steps.into_iter().for_each(|mv| _ = g.apply(mv));
            assert!(g.solved());
        }
        assert!(ends > 5, "{ends} dead ends");
    }

    #[test]
    fn any_position_is_sorted_under_rule_any() {
        for (colours, cap, spare) in [(2, 2, 1), (3, 4, 1), (6, 4, 2), (9, 12, 1), (20, 5, 3)] {
            for seed in 0..20 {
                let mut rng = Rng::new(seed);
                let mut t = deal(colours, cap, spare, &mut rng);
                for _ in 0..50 {
                    let (a, b) = (rng.below(t.len()), rng.below(t.len()));
                    if t.legal(a, b, true) {
                        t.shift(a, b);
                    }
                }
                for (a, b) in any_way(&t, colours) {
                    assert!(t.legal(a as usize, b as usize, true));
                    t.shift(a as usize, b as usize);
                }
                assert!(t.is_sorted(), "{colours} {cap} {spare} {seed}");
            }
        }
    }
}
