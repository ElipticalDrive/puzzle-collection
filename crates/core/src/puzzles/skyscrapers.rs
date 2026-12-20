//! Skyscrapers: fill an n×n grid with heights 1 to n, each once per row and
//! column. A number outside the grid says how many buildings are seen from
//! there along that line; a building hides every lower one behind it.
//!
//! Generation: a random Latin square gives all 4n edge clues. Clues (and any
//! given digits that had to be added where the solver stalled) are then
//! removed in random order while the solver still finishes, so the solution
//! is always proven unique.
//!
//! The solver has two levels, both built from deductions a player can make:
//! * easy: "only one height fits here" / "only one cell can hold this height"
//!   in every row and column, plus the clue rules (clue 1: the tallest comes
//!   first; clue k: the building at distance d is at most n-k+1+d tall);
//! * hard: additionally tries every arrangement of a line against its clues
//!   (bounded) and keeps only the heights that occur in some arrangement,
//!   and finally a bounded search that counts solutions.
//!
//! Hard is used up to [`HARD_LIMIT`]; above it every puzzle is made with the
//! easy solver only (still proven unique, just with more clues or digits).

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View,
    Writer, key,
};

pub struct Skyscrapers;

const MIN_N: usize = 3;
const MAX_N: usize = 30;
/// Largest board on which "hard" enumerates lines and searches.
const HARD_LIMIT: usize = 8;
/// Arrangements one line enumeration may visit before it is skipped.
const ENUM_BUDGET: usize = 20000;
/// Search nodes one uniqueness check may spend.
const SEARCH_BUDGET: usize = 400;
/// Smallest scale (pixels per cell) at which digits are drawn.
const TEXT_SCALE: f32 = 10.0;

static DIFF: [&str; 2] = ["easy", "hard"];
static SPEC: [ParamSpec; 2] =
    [ParamSpec::int("n", "Size", MIN_N as i64, MAX_N as i64, 5), ParamSpec::choice("diff", "Difficulty", &DIFF, 0)];

/// Whether a board asked for as hard is made so.
fn made_hard(n: usize, diff: i64) -> bool {
    diff == 1 && n <= HARD_LIMIT
}

impl Puzzle for Skyscrapers {
    fn id(&self) -> &'static str {
        "skyscrapers"
    }
    fn name(&self) -> &'static str {
        "Skyscrapers"
    }
    fn blurb(&self) -> &'static str {
        "Place buildings of height 1 to n once in every row and column so that each number outside the grid counts the buildings seen from there."
    }
    fn help(&self) -> &'static str {
        "Pick a height from the toolbar (or press 1-9, letters a-u for 10-30, 0 for the eraser), then click or drag to \
         write it into cells; right-click clears. A tall building hides all lower ones behind it, and a clue says how \
         many buildings can be seen from its side: 1 means the tallest stands first, n means they ascend. Clues turn \
         green when their full line agrees and red when it does not; repeated heights are red. Every puzzle has \
         exactly one solution."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4x4, easy", "n=4,diff=easy"),
            ("4x4, hard", "n=4,diff=hard"),
            ("5x5, easy", "n=5,diff=easy"),
            ("5x5, hard", "n=5,diff=hard"),
            ("6x6, easy", "n=6,diff=easy"),
            ("6x6, hard", "n=6,diff=hard"),
            ("7x7", "n=7,diff=easy"),
            ("9x9", "n=9,diff=easy"),
            ("12x12", "n=12,diff=easy"),
            ("20x20", "n=20,diff=easy"),
            ("30x30", "n=30,diff=easy"),
        ]
    }

    fn adjust(&self, p: &mut Params) {
        p.set("diff", made_hard(p.usize("n"), p.get("diff")) as i64);
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let n = p.usize("n");
        let hard = made_hard(n, p.get("diff"));
        let (sol, shown, given) = make(n, hard, rng);
        let mut out = Writer::new();
        out.var(n as u64);
        out.bytes(&sol);
        out.bytes(&bits(&shown));
        out.bytes(&bits(&given));
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(SkGame::from_desc(desc)?))
    }
}

fn bits(v: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; v.len().div_ceil(8)];
    for (i, &b) in v.iter().enumerate() {
        if b {
            out[i / 8] |= 1 << (i % 8);
        }
    }
    out
}

fn bit_at(b: &[u8], i: usize) -> bool {
    b[i / 8] >> (i % 8) & 1 != 0
}

/// The cells of clue `k` (0..4n): top, bottom, left, right. Returns the first
/// cell and the step towards the far end.
fn clue_line(n: usize, k: usize) -> (isize, isize) {
    let (side, i) = (k / n, k % n);
    let (n, i) = (n as isize, i as isize);
    match side {
        0 => (i, n),
        1 => ((n - 1) * n + i, -n),
        2 => (i * n, 1),
        _ => (i * n + n - 1, -1),
    }
}

/// Buildings seen along a line, given the heights in order.
fn visible(heights: impl Iterator<Item = u8>) -> u8 {
    let (mut max, mut seen) = (0, 0);
    for h in heights {
        if h > max {
            max = h;
            seen += 1;
        }
    }
    seen
}

/// Every clue value of a full grid.
fn all_clues(n: usize, sol: &[u8]) -> Vec<u8> {
    (0..4 * n)
        .map(|k| {
            let (s, st) = clue_line(n, k);
            visible((0..n as isize).map(|d| sol[(s + d * st) as usize]))
        })
        .collect()
}

/// A random Latin square (rows built one at a time as random perfect
/// matchings; a Latin rectangle always extends).
fn latin(n: usize, rng: &mut Rng) -> Vec<u8> {
    fn augment(c: usize, used: &[u32], order: &[usize], owner: &mut [usize], seen: &mut u32) -> bool {
        for &s in order {
            crate::work::tick(1);
            if used[c] >> s & 1 == 0 && *seen >> s & 1 == 0 {
                *seen |= 1 << s;
                if owner[s] == usize::MAX || augment(owner[s], used, order, owner, seen) {
                    owner[s] = c;
                    return true;
                }
            }
        }
        false
    }
    let mut sq = vec![0u8; n * n];
    let mut used = vec![0u32; n];
    for r in 0..n {
        let mut symbols: Vec<usize> = (0..n).collect();
        let mut columns: Vec<usize> = (0..n).collect();
        rng.shuffle(&mut symbols);
        rng.shuffle(&mut columns);
        let mut owner = vec![usize::MAX; n];
        for &c in &columns {
            let mut seen = 0;
            let ok = augment(c, &used, &symbols, &mut owner, &mut seen);
            debug_assert!(ok);
        }
        for (s, &c) in owner.iter().enumerate() {
            sq[r * n + c] = s as u8 + 1;
            used[c] |= 1 << s;
        }
    }
    sq
}

/// The solver: candidate heights per cell as bitmasks (bit h-1 for height h).
struct Solver<'a> {
    n: usize,
    /// Shown clue values by clue index, 0 for hidden.
    clue: &'a [u8],
}

struct Enumerator {
    n: usize,
    mask: [u32; MAX_N],
    cur: [u8; MAX_N],
    allowed: [u32; MAX_N],
    a: u8,
    b: u8,
    nodes: usize,
    found: bool,
}

impl Enumerator {
    /// Visit every arrangement of the line; false when the budget ran out.
    fn run(&mut self, d: usize, used: u32, max: u8, seen: u8) -> bool {
        self.nodes += 1;
        crate::work::tick(1);
        if self.nodes > ENUM_BUDGET {
            return false;
        }
        let n = self.n;
        if d == n {
            if self.a > 0 && seen != self.a {
                return true;
            }
            if self.b > 0 && visible(self.cur[..n].iter().rev().copied()) != self.b {
                return true;
            }
            self.found = true;
            for i in 0..n {
                self.allowed[i] |= 1 << (self.cur[i] - 1);
            }
            return true;
        }
        let mut m = self.mask[d] & !used;
        while m != 0 {
            let h = m.trailing_zeros() as u8 + 1;
            m &= m - 1;
            let nmax = max.max(h);
            let nseen = seen + (h > max) as u8;
            if self.a > 0 {
                // The tallest building is still to come unless it is placed.
                let need = nseen + (nmax < n as u8) as u8;
                if need > self.a || nseen as usize + (n - d - 1) < self.a as usize {
                    continue;
                }
            }
            self.cur[d] = h;
            if !self.run(d + 1, used | 1 << (h - 1), nmax, nseen) {
                return false;
            }
        }
        true
    }
}

impl Solver<'_> {
    /// Candidates from the given digits and the clue bounds.
    fn start(&self, given: impl Fn(usize) -> u8) -> Vec<u32> {
        let n = self.n;
        crate::work::tick(n * n);
        let mut cand: Vec<u32> =
            (0..n * n).map(|i| if given(i) != 0 { 1 << (given(i) - 1) } else { (1 << n) - 1 }).collect();
        for (k, &clue) in self.clue.iter().enumerate().take(4 * n) {
            let v = clue as usize;
            if v == 0 {
                continue;
            }
            let (s, st) = clue_line(n, k);
            for d in 0..n {
                let limit = n - v + 1 + d;
                if limit < n {
                    cand[(s + d as isize * st) as usize] &= (1 << limit) - 1;
                }
            }
            if v == 1 {
                cand[s as usize] &= 1 << (n - 1);
            }
        }
        cand
    }

    /// Row j (j < n) or column j - n, with the clues at its two ends.
    fn line(&self, j: usize) -> (isize, isize, u8, u8) {
        let n = self.n;
        crate::work::tick(n);
        if j < n {
            ((j * n) as isize, 1, self.clue[2 * n + j], self.clue[3 * n + j])
        } else {
            let x = j - n;
            (x as isize, n as isize, self.clue[x], self.clue[n + x])
        }
    }

    /// Singles in one line. Returns false on a contradiction.
    fn singles(&self, cand: &mut [u32], s: isize, st: isize, changed: &mut bool) -> bool {
        let n = self.n;
        crate::work::tick(n);
        let (mut seen, mut once, mut twice) = (0u32, 0u32, 0u32);
        for d in 0..n {
            let c = cand[(s + d as isize * st) as usize];
            if c == 0 {
                return false;
            }
            if c & (c - 1) == 0 {
                if seen & c != 0 {
                    return false;
                }
                seen |= c;
            }
            twice |= once & c;
            once |= c;
        }
        if once != (1 << n) - 1 {
            return false;
        }
        let uniq = once & !twice;
        for d in 0..n {
            let i = (s + d as isize * st) as usize;
            let c = cand[i];
            let mut nc = c;
            if c & (c - 1) != 0 {
                nc &= !seen;
                let u = nc & uniq;
                if u.count_ones() > 1 {
                    return false;
                }
                if u != 0 {
                    nc = u;
                }
            }
            if nc != c {
                if nc == 0 {
                    return false;
                }
                cand[i] = nc;
                *changed = true;
            }
        }
        true
    }

    /// Keep the heights that occur in some arrangement of the line that fits
    /// its clues. Skipped (true) when the line has no clue or is too costly.
    fn enumerate(&self, cand: &mut [u32], s: isize, st: isize, a: u8, b: u8, changed: &mut bool) -> bool {
        if a == 0 && b == 0 {
            return true;
        }
        let n = self.n;
        let mut e =
            Enumerator { n, mask: [0; MAX_N], cur: [0; MAX_N], allowed: [0; MAX_N], a, b, nodes: 0, found: false };
        for d in 0..n {
            e.mask[d] = cand[(s + d as isize * st) as usize];
        }
        if !e.run(0, 0, 0, 0) {
            return true;
        }
        if !e.found {
            return false;
        }
        for (d, &allowed) in e.allowed.iter().enumerate().take(n) {
            let i = (s + d as isize * st) as usize;
            let nc = cand[i] & allowed;
            if nc != cand[i] {
                cand[i] = nc;
                *changed = true;
            }
        }
        true
    }

    /// Deduce to a fixed point. False on a contradiction.
    fn propagate(&self, cand: &mut [u32], hard: bool) -> bool {
        let n = self.n;
        loop {
            let mut changed = false;
            for j in 0..2 * n {
                let (s, st, a, b) = self.line(j);
                if !self.singles(cand, s, st, &mut changed) {
                    return false;
                }
                if hard && !self.enumerate(cand, s, st, a, b, &mut changed) {
                    return false;
                }
            }
            if !changed {
                break;
            }
        }
        if cand.iter().all(|c| c & (c - 1) == 0) {
            // A full grid: check the shown clues.
            for (k, &clue) in self.clue.iter().enumerate().take(4 * n) {
                if clue != 0 {
                    let (s, st) = clue_line(n, k);
                    let v = visible((0..n as isize).map(|d| cand[(s + d * st) as usize].trailing_zeros() as u8 + 1));
                    if v != clue {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn complete(cand: &[u32]) -> bool {
        cand.iter().all(|c| c & (c - 1) == 0)
    }

    /// Whether the puzzle is proven to have exactly one solution.
    fn proves_unique(&self, given: impl Fn(usize) -> u8, hard: bool) -> bool {
        let mut cand = self.start(given);
        if !self.propagate(&mut cand, hard) {
            return false;
        }
        if Self::complete(&cand) {
            return true;
        }
        if !hard {
            return false;
        }
        let (mut solutions, mut nodes) = (0, 0);
        let mut stack = vec![cand];
        while let Some(state) = stack.pop() {
            nodes += 1;
            if nodes > SEARCH_BUDGET {
                return false;
            }
            let i =
                (0..state.len()).filter(|&i| state[i].count_ones() > 1).min_by_key(|&i| state[i].count_ones()).unwrap();
            let mut m = state[i];
            while m != 0 {
                let bit = m & m.wrapping_neg();
                m &= m - 1;
                let mut child = state.clone();
                child[i] = bit;
                if self.propagate(&mut child, true) {
                    if Self::complete(&child) {
                        solutions += 1;
                        if solutions > 1 {
                            return false;
                        }
                    } else {
                        stack.push(child);
                    }
                }
            }
        }
        solutions == 1
    }
}

/// Make a puzzle: the solution, the shown clues (4n) and the given digits.
fn make(n: usize, hard: bool, rng: &mut Rng) -> (Vec<u8>, Vec<bool>, Vec<bool>) {
    let mut sol = latin(n, rng);
    let mut clue = all_clues(n, &sol);
    if hard {
        // Prefer a square whose full clue set already forces it.
        for _ in 0..20 {
            let s = Solver { n, clue: &clue };
            if s.proves_unique(|_| 0, true) {
                break;
            }
            sol = latin(n, rng);
            clue = all_clues(n, &sol);
        }
    }
    let mut given = vec![false; n * n];
    let digit = |given: &[bool], sol: &[u8]| {
        let (g, s) = (given.to_vec(), sol.to_vec());
        move |i: usize| if g[i] { s[i] } else { 0 }
    };
    // Add digits where the solver stalls until it finishes.
    loop {
        let solver = Solver { n, clue: &clue };
        if solver.proves_unique(digit(&given, &sol), hard) {
            break;
        }
        let mut cand = solver.start(digit(&given, &sol));
        solver.propagate(&mut cand, hard);
        let least = cand.iter().map(|c| c.count_ones()).filter(|&k| k > 1).min().unwrap_or(2);
        let spots: Vec<usize> = (0..n * n).filter(|&i| cand[i].count_ones() == least && !given[i]).collect();
        let spots = if spots.is_empty() { (0..n * n).filter(|&i| !given[i]).collect() } else { spots };
        given[spots[rng.below(spots.len())]] = true;
    }
    // Remove what is not needed, in random order.
    let mut order: Vec<usize> = (0..4 * n + n * n).collect();
    rng.shuffle(&mut order);
    order.sort_by_key(|&i| i < 4 * n);
    for &item in &order {
        if item < 4 * n {
            let v = clue[item];
            clue[item] = 0;
            if !(Solver { n, clue: &clue }).proves_unique(digit(&given, &sol), hard) {
                clue[item] = v;
            }
        } else if given[item - 4 * n] {
            given[item - 4 * n] = false;
            if !(Solver { n, clue: &clue }).proves_unique(digit(&given, &sol), hard) {
                given[item - 4 * n] = true;
            }
        }
    }
    let shown = clue.iter().map(|&v| v != 0).collect();
    (sol, shown, given)
}

struct SkGame {
    n: usize,
    sol: Vec<u8>,
    given: Vec<bool>,
    shown: Vec<bool>,
    /// The value of every clue (hidden ones too).
    cv: Vec<u8>,
    val: Vec<u8>,
    /// Per row / column: how many cells hold each height.
    rc: Vec<u8>,
    cc: Vec<u8>,
    /// Per clue: 0 not judged, 1 line full and agrees, 2 line full and wrong.
    cstat: Vec<u8>,
    empty: usize,
    dups: usize,
    bad: usize,
    tool: usize,
}

enum SkMove {
    Set(u32, u8),
    All(Vec<u8>),
}

impl SkGame {
    fn from_desc(desc: &[u8]) -> Result<SkGame, String> {
        let mut r = Reader::new(desc);
        let n = r.range(MIN_N, MAX_N)?;
        let sol = r.take(n * n)?.to_vec();
        let shown_bits = r.take((4 * n).div_ceil(8))?;
        let given_bits = r.take((n * n).div_ceil(8))?;
        let bad_desc = || "puzzle description is corrupt".to_string();
        let mut rows = vec![0u32; n];
        let mut cols = vec![0u32; n];
        for (i, &h) in sol.iter().enumerate() {
            if h == 0 || h as usize > n {
                return Err(bad_desc());
            }
            let bit = 1u32 << (h - 1);
            if rows[i / n] & bit != 0 || cols[i % n] & bit != 0 {
                return Err(bad_desc());
            }
            rows[i / n] |= bit;
            cols[i % n] |= bit;
        }
        let shown: Vec<bool> = (0..4 * n).map(|k| bit_at(shown_bits, k)).collect();
        let given: Vec<bool> = (0..n * n).map(|i| bit_at(given_bits, i)).collect();
        let cv = all_clues(n, &sol);
        let val = sol.iter().zip(&given).map(|(&s, &g)| if g { s } else { 0 }).collect();
        let mut game = SkGame {
            n,
            sol,
            given,
            shown,
            cv,
            val,
            rc: vec![0; n * n],
            cc: vec![0; n * n],
            cstat: vec![0; 4 * n],
            empty: 0,
            dups: 0,
            bad: 0,
            tool: 0,
        };
        game.recount();
        Ok(game)
    }

    fn recount(&mut self) {
        let n = self.n;
        self.rc.fill(0);
        self.cc.fill(0);
        self.empty = 0;
        self.dups = 0;
        for i in 0..n * n {
            let h = self.val[i];
            if h == 0 {
                self.empty += 1;
                continue;
            }
            let (r, c) = (i / n * n + h as usize - 1, i % n * n + h as usize - 1);
            self.dups += (self.rc[r] > 0) as usize + (self.cc[c] > 0) as usize;
            self.rc[r] += 1;
            self.cc[c] += 1;
        }
        self.bad = 0;
        for k in 0..4 * n {
            self.cstat[k] = self.judge(k);
            self.bad += (self.cstat[k] == 2) as usize;
        }
    }

    /// One line scan: how clue `k` stands.
    fn judge(&self, k: usize) -> u8 {
        if !self.shown[k] {
            return 0;
        }
        let (s, st) = clue_line(self.n, k);
        let line = (0..self.n as isize).map(|d| self.val[(s + d * st) as usize]);
        if line.clone().any(|h| h == 0) {
            return 0;
        }
        if visible(line) == self.cv[k] { 1 } else { 2 }
    }

    fn clashes(&self, i: usize) -> bool {
        let h = self.val[i];
        let n = self.n;
        h != 0 && (self.rc[i / n * n + h as usize - 1] > 1 || self.cc[i % n * n + h as usize - 1] > 1)
    }

    fn act(&self, x: f32, y: f32, button: Button) -> Act<SkMove> {
        let Some(i) = cell_at(x - 1.0, y - 1.0, self.n, self.n) else { return Act::None };
        if self.given[i] {
            return Act::None;
        }
        let want = match button {
            Button::Left if self.tool < self.n => self.tool as u8 + 1,
            Button::Left | Button::Right => 0,
            Button::Middle => return Act::None,
        };
        if self.val[i] == want { Act::None } else { Act::Move(SkMove::Set(i as u32, want)) }
    }

    fn set_tool_checked(&mut self, tool: usize) -> Act<SkMove> {
        if tool == self.tool {
            return Act::None;
        }
        self.tool = tool;
        Act::Redraw
    }
}

impl Rules for SkGame {
    type Move = SkMove;

    /// The equal heights it clashes with.
    fn wrong_with(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        if x < 1 || y < 1 {
            return Vec::new();
        }
        let (x, y) = (x - 1, y - 1);
        let (w, h) = (self.n, self.n);
        let i = y * w + x;
        if x >= w || y >= h || !self.clashes(i) {
            return Vec::new();
        }
        let cells = (0..w).map(|k| y * w + k).chain((0..h).map(|k| k * w + x)).filter(|&j| self.val[j] == self.val[i]);
        cells.map(|j| (j % w + 1, j / w + 1)).collect()
    }

    fn size(&self) -> (f32, f32) {
        ((self.n + 2) as f32, (self.n + 2) as f32)
    }

    fn input(&mut self, input: &Input) -> Act<SkMove> {
        match *input {
            Input::Down { x, y, button } | Input::Drag { x, y, button } => self.act(x, y, button),
            Input::Key(k) => {
                if k == key::BACKSPACE {
                    return self.set_tool_checked(self.n);
                }
                let tool = match char::from_u32(k) {
                    Some('0') => self.n,
                    Some(ch @ '1'..='9') => ch as usize - '1' as usize,
                    Some(ch @ 'a'..='u') => 9 + ch as usize - 'a' as usize,
                    _ => return Act::None,
                };
                if tool > self.n {
                    return Act::None;
                }
                self.set_tool_checked(tool)
            }
            _ => Act::None,
        }
    }

    fn label(&self, mv: &SkMove) -> Option<String> {
        let SkMove::Set(i, v) = *mv else { return None };
        let at = |i: usize| format!("r{}c{}", i / self.n + 1, i % self.n + 1);
        Some(match v {
            0 => format!("{} cleared", at(i as usize)),
            _ => format!("{} = {v}", at(i as usize)),
        })
    }

    fn apply(&mut self, mv: SkMove) -> SkMove {
        match mv {
            SkMove::Set(i, h) => {
                let i = i as usize;
                let (n, old) = (self.n, self.val[i]);
                let (x, y) = (i % n, i / n);
                if old != 0 {
                    let (r, c) = (y * n + old as usize - 1, x * n + old as usize - 1);
                    self.dups -= (self.rc[r] > 1) as usize + (self.cc[c] > 1) as usize;
                    self.rc[r] -= 1;
                    self.cc[c] -= 1;
                }
                if h != 0 {
                    let (r, c) = (y * n + h as usize - 1, x * n + h as usize - 1);
                    self.dups += (self.rc[r] > 0) as usize + (self.cc[c] > 0) as usize;
                    self.rc[r] += 1;
                    self.cc[c] += 1;
                }
                self.empty = self.empty + (h == 0) as usize - (old == 0) as usize;
                self.val[i] = h;
                for k in [x, n + x, 2 * n + y, 3 * n + y] {
                    let st = self.judge(k);
                    self.bad = self.bad + (st == 2) as usize - (self.cstat[k] == 2) as usize;
                    self.cstat[k] = st;
                }
                SkMove::Set(i as u32, old)
            }
            SkMove::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.recount();
                SkMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.empty == 0 && self.dups == 0 && self.bad == 0
    }

    fn solve_move(&self) -> SkMove {
        SkMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<SkMove>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], |i, v| SkMove::Set(i as u32, v))
    }

    fn status(&self) -> String {
        let mut parts = Vec::new();
        if self.empty > 0 {
            parts.push(format!("{} cell{} empty", self.empty, if self.empty == 1 { "" } else { "s" }));
        }
        if self.dups > 0 {
            parts.push(format!("{} repeated height{}", self.dups, if self.dups == 1 { "" } else { "s" }));
        }
        if self.bad > 0 {
            parts.push(format!("{} wrong clue{}", self.bad, if self.bad == 1 { "" } else { "s" }));
        }
        if parts.is_empty() { "Solved.".into() } else { format!("{}.", parts.join(", ")) }
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> = (1..=self.n).map(|h| Tool { label: h.to_string(), color: None }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(self.n);
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let n = self.n;
        // Work in grid coordinates; the clue margin shifts everything by one.
        let g = View { x0: v.x0 - 1.0, y0: v.y0 - 1.0, x1: v.x1 - 1.0, y1: v.y1 - 1.0, scale: v.scale };
        let (x0, y0, x1, y1, s) = g.cells(n, n);
        c.rect(1.0, 1.0, n as f32, n as f32, t.cell);
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                let i = y * n + x;
                let colour = if self.clashes(i) {
                    t.err_bg
                } else if self.given[i] {
                    t.given
                } else if s > 1 && self.val[i] != 0 {
                    t.accent_bg
                } else {
                    t.cell
                };
                if colour != t.cell {
                    c.rect(x as f32 + 1.0, y as f32 + 1.0, s.min(n - x) as f32, s.min(n - y) as f32, colour);
                }
            }
        }
        let (fx0, fy0, fx1, fy1) = (x0 as f32 + 1.0, y0 as f32 + 1.0, x1 as f32 + 1.0, y1 as f32 + 1.0);
        if s == 1 && v.scale >= 5.0 {
            for x in x0..=x1 {
                c.line(x as f32 + 1.0, fy0, x as f32 + 1.0, fy1, 0.0, t.grid);
            }
            for y in y0..=y1 {
                c.line(fx0, y as f32 + 1.0, fx1, y as f32 + 1.0, 0.0, t.grid);
            }
        }
        let (e, f, end) = (0.035, 0.07, n as f32 + 1.0);
        c.line(1.0 - e, 1.0, end + e, 1.0, f, t.grid_bold);
        c.line(1.0 - e, end, end + e, end, f, t.grid_bold);
        c.line(1.0, 1.0 - e, 1.0, end + e, f, t.grid_bold);
        c.line(end, 1.0 - e, end, end + e, f, t.grid_bold);
        if s > 1 || v.scale < TEXT_SCALE {
            return;
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * n + x;
                let h = self.val[i];
                if h != 0 {
                    let colour = if self.clashes(i) {
                        t.err
                    } else if self.given[i] {
                        t.ink
                    } else {
                        t.accent
                    };
                    c.num(x as f32 + 1.5, y as f32 + 1.5, if h >= 10 { 0.5 } else { 0.6 }, colour, h as u64);
                }
            }
        }
        let colour = |k: usize| match self.cstat[k] {
            1 => t.good,
            2 => t.err,
            _ => t.ink,
        };
        for x in x0..x1 {
            for (k, py) in [(x, 0.5), (n + x, end + 0.5)] {
                if self.shown[k] {
                    c.num(x as f32 + 1.5, py, 0.5, colour(k), self.cv[k] as u64);
                }
            }
        }
        for y in y0..y1 {
            for (k, px) in [(2 * n + y, 0.5), (3 * n + y, end + 0.5)] {
                if self.shown[k] {
                    c.num(px, y as f32 + 1.5, 0.5, colour(k), self.cv[k] as u64);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "skyscrapers",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("n=5,diff=hard", 0x6c4f6765f4fbd230), ("n=9,diff=easy", 0x646972f67004bff5)],
            // A text over the cap and what is shown for it.
            &[("n=9,diff=hard", "n=9,diff=easy")],
        );
    }

    fn game(n: usize, diff: &str, seed: &str) -> (Vec<u8>, SkGame) {
        let desc = crate::generate("skyscrapers", &format!("n={n},diff={diff}"), seed).unwrap();
        let g = SkGame::from_desc(&desc).unwrap();
        (desc, g)
    }

    /// Count grids matching the digits and shown clues, stopping at 2.
    fn count(g: &SkGame) -> usize {
        fn rec(g: &SkGame, i: usize, grid: &mut Vec<u8>, found: &mut usize) {
            let n = g.n;
            if *found > 1 {
                return;
            }
            if i == n * n {
                for k in 0..4 * n {
                    if g.shown[k] {
                        let (s, st) = clue_line(n, k);
                        if visible((0..n as isize).map(|d| grid[(s + d * st) as usize])) != g.cv[k] {
                            return;
                        }
                    }
                }
                *found += 1;
                return;
            }
            let (x, y) = (i % n, i / n);
            for h in 1..=n as u8 {
                if g.given[i] && g.sol[i] != h {
                    continue;
                }
                if (0..x).any(|xx| grid[y * n + xx] == h) || (0..y).any(|yy| grid[yy * n + x] == h) {
                    continue;
                }
                grid[i] = h;
                rec(g, i + 1, grid, found);
            }
            grid[i] = 0;
        }
        let mut found = 0;
        rec(g, 0, &mut vec![0; g.n * g.n], &mut found);
        found
    }

    #[test]
    fn clues_match_the_solution_and_the_grid_is_latin() {
        for (n, diff) in [(3, "easy"), (4, "hard"), (6, "easy"), (7, "hard"), (9, "hard"), (12, "easy"), (20, "easy")] {
            for seed in ["a", "b", "c"] {
                let (_, g) = game(n, diff, seed);
                assert_eq!(g.cv, all_clues(n, &g.sol));
                for y in 0..n {
                    let mut m = 0u32;
                    for x in 0..n {
                        m |= 1 << (g.sol[y * n + x] - 1);
                    }
                    assert_eq!(m, (1 << n) - 1);
                }
                assert!(g.shown.iter().any(|&s| s));
            }
        }
    }

    #[test]
    fn small_puzzles_have_exactly_one_solution() {
        for n in 3..=5 {
            for diff in ["easy", "hard"] {
                for seed in ["a", "b", "c", "d", "e", "f"] {
                    let (_, g) = game(n, diff, seed);
                    assert_eq!(count(&g), 1, "n={n} {diff} {seed}");
                }
            }
        }
    }

    #[test]
    fn typing_the_solution_wins() {
        for n in [4usize, 5, 9] {
            let (desc, g) = game(n, "easy", "play");
            let mut game = crate::load("skyscrapers", &desc).unwrap();
            assert!(!game.solved());
            let cells: Vec<usize> = (0..n * n).filter(|&i| !g.given[i]).collect();
            for (m, &i) in cells.iter().enumerate() {
                assert!(!game.solved());
                game.input(&Input::Key(b'0' as u32 + g.sol[i] as u32));
                let (x, y) = ((i % n) as f32 + 1.5, (i / n) as f32 + 1.5);
                game.input(&Input::Down { x, y, button: Button::Left });
                game.input(&Input::Up { x, y, button: Button::Left });
                assert_eq!(game.solved(), m + 1 == cells.len(), "n={n} after {m}");
            }
            assert!(game.solved());
            assert_eq!(game.status(), "Solved.");
            // A right click clears one entry again.
            let i = cells[0];
            let (x, y) = ((i % n) as f32 + 1.5, (i / n) as f32 + 1.5);
            game.input(&Input::Down { x, y, button: Button::Right });
            assert!(!game.solved());
            assert_eq!(game.status(), "1 cell empty.");
        }
    }

    #[test]
    fn wrong_entries_are_flagged_and_do_not_win() {
        let n = 5;
        let (_, mut g) = game(n, "easy", "wrong");
        let i = (0..n * n).find(|&i| !g.given[i]).unwrap();
        g.apply(SkMove::All(g.sol.clone()));
        assert!(g.solved());
        // Swap two heights in a row: duplicates in the columns appear.
        let (a, b) = (g.val[0], g.val[1]);
        g.apply(SkMove::Set(0, b));
        g.apply(SkMove::Set(1, a));
        assert!(!g.solved());
        assert!(g.dups > 0 || g.bad > 0);
        let _ = i;
    }

    #[test]
    fn thirty_by_thirty_is_quick() {
        let ((_, g), done) = crate::work::counted(|| game(30, "easy", "big"));
        let given = g.given.iter().filter(|&&x| x).count();
        let shown = g.shown.iter().filter(|&&x| x).count();
        println!("30x30: {shown} clues, {given} digits");
        // One proof of uniqueness for each clue and digit tried away, each a
        // bounded number of passes over the board.
        crate::work::within(done, 250, (4 * 30 + 30 * 30) * 30 * 30);
    }
}
