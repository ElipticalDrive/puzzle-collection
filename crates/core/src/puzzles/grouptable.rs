//! Group Table: complete the multiplication table of a finite group.
//!
//! Generation:
//! 1. Pick a group of order n from a built-in family (cyclic groups and their
//!    products, dihedral, dicyclic, A4, S4, semidirect products) and rename its
//!    elements at random, keeping the identity as `a` when it is shown.
//! 2. Remove entries in random order while the rest still determines the
//!    table: Latin singles, the identity's row and column once it is known, and
//!    associativity. Because deduction only ever grows with more entries, an
//!    entry may go exactly when the others still lead back to it.
//! 3. The hard level makes a second pass over what is left, removing an entry
//!    when a bounded search finds no table with another value there.
//!
//! Every removal keeps the table unique, so the answer is unique at all sizes.

use std::cell::Cell;

use crate::game::cell_at;
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool, View,
    Writer, key,
};

pub struct GroupTable;

const MIN_N: usize = 3;
const MAX_N: usize = 26;
/// Search nodes spent on proving one removal at the hard level.
const NODE_BUDGET: usize = 200;
/// An empty cell, or "not placed yet" in a position table.
const NONE: u8 = u8::MAX;

static SPEC: [ParamSpec; 3] = [
    ParamSpec::int("n", "Elements", MIN_N as i64, MAX_N as i64, 6),
    ParamSpec::choice("identity", "Identity", &["shown", "hidden"], 0),
    ParamSpec::choice("diff", "Difficulty", &["easy", "hard"], 0),
];

impl Puzzle for GroupTable {
    fn id(&self) -> &'static str {
        "grouptable"
    }
    fn name(&self) -> &'static str {
        "Group Table"
    }
    fn blurb(&self) -> &'static str {
        "Complete the multiplication table of a group: each letter once per row and column, and (xy)z = x(yz)."
    }
    fn help(&self) -> &'static str {
        "The cell in row x and column y holds the product xy. Every row and column holds each element once, \
         the operation is associative, and one element is the identity (a, when shown). Click a cell to write \
         the chosen letter, or press its key to write in the selected cell (arrows move the selection). \
         Right-click or Backspace clears. Clicking a given or a header letter chooses that letter. \
         Every puzzle, at every size, has exactly one solution."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("4 elements", "n=4,identity=shown,diff=easy"),
            ("5 elements", "n=5,identity=shown,diff=easy"),
            ("6 elements", "n=6,identity=shown,diff=easy"),
            ("6 elements, identity hidden", "n=6,identity=hidden,diff=easy"),
            ("8 elements", "n=8,identity=shown,diff=easy"),
            ("8 elements, identity hidden, hard", "n=8,identity=hidden,diff=hard"),
            ("12 elements", "n=12,identity=shown,diff=easy"),
            ("16 elements", "n=16,identity=shown,diff=easy"),
            ("26 elements", "n=26,identity=shown,diff=easy"),
        ]
    }

    fn right_drags(&self) -> bool {
        true
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let n = p.usize("n");
        let (hidden, hard) = (p.get("identity") == 1, p.get("diff") == 1);
        let family = groups(n);
        let base = family[rng.below(family.len())].table();
        // Element i of the group (0 is the identity) gets the name `name[i]`.
        let mut name: Vec<u8> = (0..n as u8).collect();
        rng.shuffle(&mut name[if hidden { 0 } else { 1 }..]);
        let mut sol = vec![0u8; n * n];
        for x in 0..n {
            for y in 0..n {
                sol[name[x] as usize * n + name[y] as usize] = name[base[x * n + y] as usize];
            }
        }
        let given = dig(n, &sol, hidden, hard, rng);

        let mut out = Writer::new();
        out.u8(n as u8);
        out.u8(hidden as u8 | (hard as u8) << 1);
        for &v in &sol {
            out.u8(v);
        }
        for chunk in given.chunks(8) {
            out.u8(chunk.iter().enumerate().fold(0, |b, (i, &g)| b | (g as u8) << i));
        }
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let corrupt = || "puzzle description is corrupt".to_string();
        let mut r = Reader::new(desc);
        let n = r.range(MIN_N, MAX_N)?;
        r.range(0, 3)?; // identity and difficulty flags
        let sol = r.take(n * n)?.to_vec();
        if sol.iter().any(|&v| v as usize >= n) || !is_latin(n, &sol) || !is_associative(n, &sol) {
            return Err(corrupt());
        }
        let bits = r.take((n * n).div_ceil(8))?;
        let given: Vec<bool> = (0..n * n).map(|i| bits[i / 8] >> (i % 8) & 1 != 0).collect();
        Ok(Session::boxed(GroupGame::new(n, sol, given)))
    }
}

/// A group given by how its elements multiply; element 0 is the identity.
#[derive(Debug)]
enum Group {
    /// Direct product of cyclic groups of these orders.
    Product(Vec<usize>),
    /// Symmetries of a regular m-gon, order 2m.
    Dihedral(usize),
    /// Dicyclic group of order 4m (the quaternion group for m = 2).
    Dicyclic(usize),
    /// Even permutations of four things.
    Alternating4,
    /// All permutations of four things.
    Symmetric4,
    /// Z_p ⋊ Z_q, the generator of Z_q multiplying Z_p by `r`.
    Semidirect { p: usize, q: usize, r: usize },
}

impl Group {
    fn table(&self) -> Vec<u8> {
        match *self {
            Group::Product(ref orders) => {
                let n = orders.iter().product();
                tabulate(n, |mut x, mut y| {
                    let (mut z, mut place) = (0, 1);
                    for &m in orders {
                        z += (x % m + y % m) % m * place;
                        (x, y, place) = (x / m, y / m, place * m);
                    }
                    z
                })
            }
            // Elements are a^k s^j, numbered k + m j.
            Group::Dihedral(m) => tabulate(2 * m, |x, y| {
                let (k, j, l, i) = (x % m, x / m, y % m, y / m);
                let turn = if j == 0 { k + l } else { k + m - l };
                turn % m + m * (j ^ i)
            }),
            // Elements are a^k x^j with a^2m = 1, x^2 = a^m, numbered k + 2m j.
            Group::Dicyclic(m) => tabulate(4 * m, |x, y| {
                let c = 2 * m;
                let (k, j, l, i) = (x % c, x / c, y % c, y / c);
                let mut turn = if j == 0 { k + l } else { k + c - l };
                if j & i == 1 {
                    turn += m;
                }
                turn % c + c * (j ^ i)
            }),
            Group::Alternating4 => permutations(true),
            Group::Symmetric4 => permutations(false),
            // Elements are (a, b), numbered a + p b.
            Group::Semidirect { p, q, r } => tabulate(p * q, |x, y| {
                let (a, b, c, d) = (x % p, x / p, y % p, y / p);
                let twist = (0..b).fold(1, |t, _| t * r % p);
                (a + twist * c) % p + p * ((b + d) % q)
            }),
        }
    }
}

fn tabulate(n: usize, mul: impl Fn(usize, usize) -> usize) -> Vec<u8> {
    (0..n * n).map(|i| mul(i / n, i % n) as u8).collect()
}

/// The table of S4, or of A4, with the permutations in lexicographic order.
fn permutations(even_only: bool) -> Vec<u8> {
    let mut elems: Vec<[u8; 4]> = Vec::new();
    for code in 0..256u16 {
        let p = [6, 4, 2, 0].map(|s| (code >> s & 3) as u8);
        if (0..4).any(|v| !p.contains(&v)) {
            continue;
        }
        let inversions = (0..4).flat_map(|i| (i + 1..4).map(move |j| (i, j))).filter(|&(i, j)| p[i] > p[j]).count();
        if !even_only || inversions % 2 == 0 {
            elems.push(p);
        }
    }
    tabulate(elems.len(), |x, y| {
        let product = elems[y].map(|v| elems[x][v as usize]);
        elems.iter().position(|&e| e == product).expect("closed under composition")
    })
}

/// Every way to write `n` as a product of factors of at least `min`, smallest first.
fn factorisations(n: usize, min: usize) -> Vec<Vec<usize>> {
    let mut out = vec![vec![n]];
    for d in min..=n {
        if d * d > n {
            break;
        }
        if n.is_multiple_of(d) {
            for mut rest in factorisations(n / d, d) {
                rest.insert(0, d);
                out.push(rest);
            }
        }
    }
    out
}

/// The built-in groups of order `n`.
fn groups(n: usize) -> Vec<Group> {
    let mut out: Vec<Group> = factorisations(n, 2).into_iter().map(Group::Product).collect();
    if n.is_multiple_of(2) && n >= 6 {
        out.push(Group::Dihedral(n / 2));
    }
    if n.is_multiple_of(4) && n >= 8 {
        out.push(Group::Dicyclic(n / 4));
    }
    if n == 12 {
        out.push(Group::Alternating4);
    }
    if n == 24 {
        out.push(Group::Symmetric4);
    }
    // q = 2 gives the dihedral groups again.
    for q in 3..n {
        let p = n / q;
        if !n.is_multiple_of(q) || p < 3 || (2..p).any(|d| p.is_multiple_of(d)) || !(p - 1).is_multiple_of(q) {
            continue;
        }
        // An element of multiplicative order exactly q.
        let order = |r: usize| {
            let (mut t, mut k) = (r, 1);
            while t != 1 {
                (t, k) = (t * r % p, k + 1);
            }
            k
        };
        let r = (2..p).find(|&r| order(r) == q);
        if let Some(r) = r {
            out.push(Group::Semidirect { p, q, r });
        }
    }
    out
}

fn is_latin(n: usize, t: &[u8]) -> bool {
    (0..n).all(|i| {
        let row = (0..n).fold(0u32, |m, j| m | 1 << t[i * n + j]);
        let col = (0..n).fold(0u32, |m, j| m | 1 << t[j * n + i]);
        row.count_ones() as usize == n && col.count_ones() as usize == n
    })
}

/// Whether a full table satisfies (ab)c = a(bc) for all a, b, c.
fn is_associative(n: usize, t: &[u8]) -> bool {
    (0..n).all(|a| {
        (0..n).all(|b| {
            let ab = t[a * n + b] as usize;
            (0..n).all(|c| t[ab * n + c] == t[a * n + t[b * n + c] as usize])
        })
    })
}

/// A partly known table and what follows from it.
#[derive(Clone)]
struct State {
    n: usize,
    val: Vec<u8>,
    /// Values still possible in each cell.
    dom: Vec<u32>,
    /// `rpos[row * n + v]` is the column holding v, `cpos[col * n + v]` the row.
    rpos: Vec<u8>,
    cpos: Vec<u8>,
    /// Elements that may still be the identity.
    ident: u32,
    ident_used: bool,
    left: usize,
    /// Cells placed whose consequences are still to be drawn.
    queue: Vec<u16>,
}

impl State {
    fn new(n: usize) -> State {
        let full = (1u32 << n) - 1;
        State {
            n,
            val: vec![NONE; n * n],
            dom: vec![full; n * n],
            rpos: vec![NONE; n * n],
            cpos: vec![NONE; n * n],
            ident: full,
            ident_used: false,
            left: n * n,
            queue: Vec::new(),
        }
    }

    /// Remove values from a cell; places it when one is left. False on contradiction.
    fn restrict(&mut self, i: usize, keep: u32) -> bool {
        if self.val[i] != NONE {
            return keep >> self.val[i] & 1 != 0;
        }
        let d = self.dom[i] & keep;
        if d == self.dom[i] {
            return true;
        }
        self.dom[i] = d;
        match d.count_ones() {
            0 => false,
            1 => self.place(i, d.trailing_zeros() as u8),
            _ => true,
        }
    }

    /// Record a value and clear it from the row and column. False on contradiction.
    fn place(&mut self, i: usize, v: u8) -> bool {
        if self.val[i] != NONE {
            return self.val[i] == v;
        }
        if self.dom[i] >> v & 1 == 0 {
            return false;
        }
        let n = self.n;
        let (x, y) = (i / n, i % n);
        self.val[i] = v;
        self.dom[i] = 1 << v;
        self.rpos[x * n + v as usize] = y as u8;
        self.cpos[y * n + v as usize] = x as u8;
        self.left -= 1;
        self.queue.push(i as u16);
        // xy = v with v != y rules out x as identity, and v != x rules out y.
        if v as usize != y {
            self.ident &= !(1 << x);
        } else {
            self.ident &= 1 << x;
        }
        if v as usize != x {
            self.ident &= !(1 << y);
        } else {
            self.ident &= 1 << y;
        }
        let others = !(1u32 << v);
        (0..n).all(|k| (k == y || self.restrict(x * n + k, others)) && (k == x || self.restrict(k * n + y, others)))
    }

    /// Apply (ab)c = a(bc) when three of the four products are known.
    fn assoc(&mut self, a: usize, b: usize, c: usize) -> bool {
        let n = self.n;
        let (p, q) = (self.val[a * n + b] as usize, self.val[b * n + c] as usize);
        let none = NONE as usize;
        if p != none && q != none {
            let (l, r) = (self.val[p * n + c], self.val[a * n + q]);
            match (l != NONE, r != NONE) {
                (true, true) => l == r,
                (true, false) => self.place(a * n + q, l),
                (false, true) => self.place(p * n + c, r),
                (false, false) => true,
            }
        } else if p != none {
            // a(bc) = (ab)c, so bc is where row a holds it.
            let l = self.val[p * n + c] as usize;
            if l == none || self.rpos[a * n + l] == NONE {
                return true;
            }
            let col = self.rpos[a * n + l];
            self.place(b * n + c, col)
        } else if q != none {
            // (ab)c = a(bc), so ab is where column c holds it.
            let r = self.val[a * n + q] as usize;
            if r == none || self.cpos[c * n + r] == NONE {
                return true;
            }
            let row = self.cpos[c * n + r];
            self.place(a * n + b, row)
        } else {
            true
        }
    }

    /// Check every triple in which the cell just placed takes part.
    fn consequences(&mut self, i: usize) -> bool {
        let n = self.n;
        let (x, y) = (i / n, i % n);
        for k in 0..n {
            // As ab and as bc.
            if !self.assoc(x, y, k) || !self.assoc(k, x, y) {
                return false;
            }
            // As (ab)c: ab = x, c = y, with k as a.
            let b = self.rpos[k * n + x];
            if b != NONE && !self.assoc(k, b as usize, y) {
                return false;
            }
            // As a(bc): a = x, bc = y, with k as b.
            let c = self.rpos[k * n + y];
            if c != NONE && !self.assoc(x, k, c as usize) {
                return false;
            }
        }
        true
    }

    fn use_identity(&mut self) -> bool {
        self.ident_used = true;
        let (n, e) = (self.n, self.ident.trailing_zeros() as usize);
        (0..n).all(|k| self.place(e * n + k, k as u8) && self.place(k * n + e, k as u8))
    }

    /// Place every value that fits only one cell of a row or a column.
    fn hidden_singles(&mut self) -> bool {
        let n = self.n;
        let full = (1u32 << n) - 1;
        for unit in 0..2 * n {
            let cell = |k: usize| if unit < n { unit * n + k } else { k * n + unit - n };
            let (mut once, mut twice, mut placed) = (0u32, 0u32, 0u32);
            for k in 0..n {
                let i = cell(k);
                if self.val[i] != NONE {
                    placed |= 1 << self.val[i];
                } else {
                    twice |= once & self.dom[i];
                    once |= self.dom[i];
                }
            }
            if once | placed != full {
                return false;
            }
            let mut single = once & !twice & !placed;
            while single != 0 {
                let v = single.trailing_zeros() as u8;
                single &= single - 1;
                let Some(i) = (0..n).map(cell).find(|&i| self.dom[i] >> v & 1 != 0) else { return false };
                if !self.place(i, v) {
                    return false;
                }
            }
        }
        true
    }

    /// Deduce until nothing more follows, or until cell `goal` is known.
    /// False on contradiction.
    fn propagate(&mut self, goal: Option<usize>) -> bool {
        loop {
            if goal.is_some_and(|g| self.val[g] != NONE) {
                return true;
            }
            if let Some(i) = self.queue.pop() {
                if !self.consequences(i as usize) {
                    return false;
                }
            } else if self.ident == 0 {
                return false;
            } else if !self.ident_used && self.ident.is_power_of_two() {
                if !self.use_identity() {
                    return false;
                }
            } else {
                let left = self.left;
                if !self.hidden_singles() {
                    return false;
                }
                if self.left == left {
                    return true;
                }
            }
        }
    }

    /// Search for a full table from here. `Some(false)` when there is none,
    /// `None` when the node budget runs out first.
    fn search(self, budget: usize) -> Option<bool> {
        let mut stack = vec![self];
        let mut nodes = 0;
        while let Some(mut s) = stack.pop() {
            nodes += 1;
            if nodes > budget {
                return None;
            }
            if !s.propagate(None) {
                continue;
            }
            let Some(i) = (0..s.n * s.n).filter(|&i| s.val[i] == NONE).min_by_key(|&i| s.dom[i].count_ones()) else {
                return Some(true);
            };
            let mut d = s.dom[i];
            while d != 0 {
                let v = d.trailing_zeros() as u8;
                d &= d - 1;
                let mut next = s.clone();
                if next.place(i, v) {
                    stack.push(next);
                }
            }
        }
        Some(false)
    }
}

/// Whether the entries in `given` (which exclude cell `i`) still force cell `i`.
fn forced(n: usize, sol: &[u8], given: &[bool], i: usize, hard: bool) -> bool {
    let mut s = State::new(n);
    for (j, &g) in given.iter().enumerate() {
        if g && !s.place(j, sol[j]) {
            return false;
        }
    }
    if !hard {
        return s.propagate(Some(i)) && s.val[i] != NONE;
    }
    // No table may have another value here.
    !s.restrict(i, !(1 << sol[i])) || s.search(NODE_BUDGET) == Some(false)
}

/// Which entries to show. The starting set is the whole table, and each
/// removal keeps it determined.
fn dig(n: usize, sol: &[u8], hidden: bool, hard: bool, rng: &mut Rng) -> Vec<bool> {
    let mut given = vec![true; n * n];
    // A shown identity (element a) keeps its row and column.
    let mut order: Vec<usize> = (0..n * n).filter(|&i| hidden || (i >= n && !i.is_multiple_of(n))).collect();
    rng.shuffle(&mut order);
    for pass in 0..=hard as usize {
        for &i in &order {
            if given[i] {
                given[i] = false;
                given[i] = !forced(n, sol, &given, i, pass == 1);
            }
        }
    }
    given
}

struct GroupGame {
    n: usize,
    sol: Vec<u8>,
    given: Vec<bool>,
    /// Each cell's element, or `NONE`. Givens hold theirs.
    val: Vec<u8>,
    /// How often each element occurs in each row, then in each column.
    count: Vec<u8>,
    empty: usize,
    /// Surplus copies of an element within a row or column.
    repeats: usize,
    /// Associativity of the current full Latin square, once asked for.
    assoc: Cell<Option<bool>>,
    /// Element i is tool i; tool `n` erases.
    tool: usize,
    sel: Option<usize>,
}

enum GroupMove {
    Set(usize, u8),
    All(Vec<u8>),
}

impl GroupGame {
    fn new(n: usize, sol: Vec<u8>, given: Vec<bool>) -> GroupGame {
        let val = sol.iter().zip(&given).map(|(&v, &g)| if g { v } else { NONE }).collect();
        let mut game = GroupGame {
            n,
            sol,
            given,
            val,
            count: vec![0; 2 * n * n],
            empty: 0,
            repeats: 0,
            assoc: Cell::new(None),
            tool: 0,
            sel: None,
        };
        game.recount();
        game
    }

    fn units(&self, i: usize) -> [usize; 2] {
        [i / self.n, self.n + i % self.n]
    }

    /// Add or remove one value from the counters of cell `i`.
    fn tally(&mut self, i: usize, v: u8, add: bool) {
        if v == NONE {
            self.empty = if add { self.empty + 1 } else { self.empty - 1 };
            return;
        }
        for u in self.units(i) {
            let c = &mut self.count[u * self.n + v as usize];
            if add {
                self.repeats += (*c > 0) as usize;
                *c += 1;
            } else {
                *c -= 1;
                self.repeats -= (*c > 0) as usize;
            }
        }
    }

    fn recount(&mut self) {
        self.count.fill(0);
        (self.empty, self.repeats) = (0, 0);
        for i in 0..self.val.len() {
            self.tally(i, self.val[i], true);
        }
        self.assoc.set(None);
    }

    fn clashes(&self, i: usize) -> bool {
        let v = self.val[i];
        v != NONE && self.units(i).iter().any(|&u| self.count[u * self.n + v as usize] > 1)
    }

    fn latin(&self) -> bool {
        self.empty == 0 && self.repeats == 0
    }

    fn associative(&self) -> bool {
        let known = self.assoc.get().unwrap_or_else(|| is_associative(self.n, &self.val));
        self.assoc.set(Some(known));
        known
    }

    fn write(&self, i: usize, v: u8) -> Option<GroupMove> {
        (!self.given[i] && self.val[i] != v).then_some(GroupMove::Set(i, v))
    }

    fn tool_value(&self) -> u8 {
        if self.tool < self.n { self.tool as u8 } else { NONE }
    }

    /// The table cell under a point; the headers are one unit wide and high.
    fn cell(&self, x: f32, y: f32) -> Option<usize> {
        cell_at(x - 1.0, y - 1.0, self.n, self.n)
    }

    fn step(&mut self, dx: isize, dy: isize) -> Act<GroupMove> {
        let n = self.n as isize;
        let next = match self.sel {
            None => Some(0),
            Some(s) => {
                let (x, y) = (s as isize % n + dx, s as isize / n + dy);
                (x >= 0 && y >= 0 && x < n && y < n).then_some((y * n + x) as usize)
            }
        };
        match next {
            Some(i) => {
                self.sel = Some(i);
                Act::Redraw
            }
            None => Act::None,
        }
    }

    fn choose(&mut self, tool: usize) -> bool {
        std::mem::replace(&mut self.tool, tool) != tool
    }

    fn click(&mut self, x: f32, y: f32, button: Button) -> Act<GroupMove> {
        let n = self.n;
        let Some(i) = self.cell(x, y) else {
            // A header letter chooses that letter.
            let header = if x >= 1.0 && (0.0..1.0).contains(&y) {
                Some(x as usize - 1)
            } else if y >= 1.0 && (0.0..1.0).contains(&x) {
                Some(y as usize - 1)
            } else {
                None
            };
            return match header {
                Some(v) if v < n && self.choose(v) => Act::Redraw,
                _ => Act::None,
            };
        };
        let moved = self.sel.replace(i) != Some(i);
        if button == Button::Left && self.given[i] {
            let changed = self.choose(self.val[i] as usize);
            return if changed || moved { Act::Redraw } else { Act::None };
        }
        let v = if button == Button::Left { self.tool_value() } else { NONE };
        match self.write(i, v) {
            Some(mv) => Act::Move(mv),
            None if moved => Act::Redraw,
            None => Act::None,
        }
    }
}

fn letter(v: usize) -> &'static str {
    &"abcdefghijklmnopqrstuvwxyz"[v..v + 1]
}

impl Rules for GroupGame {
    type Move = GroupMove;

    /// The equal elements it clashes with.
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
        (self.n as f32 + 1.0, self.n as f32 + 1.0)
    }

    fn cursor_rect(&self) -> Option<[f32; 4]> {
        let i = self.sel?;
        let (x, y) = ((i % self.n) as f32 + 1.0, (i / self.n) as f32 + 1.0);
        Some([x, y, x + 1.0, y + 1.0])
    }

    fn label(&self, mv: &GroupMove) -> Option<String> {
        let GroupMove::Set(i, v) = *mv else { return None };
        let (r, c) = (i / self.n + 1, i % self.n + 1);
        Some(if v == NONE {
            format!("r{r}c{c} cleared")
        } else {
            format!("r{r}c{c} = {}", "abcdefghijklmnopqrstuvwxyz".get(v as usize..=v as usize)?)
        })
    }

    fn input(&mut self, input: &Input) -> Act<GroupMove> {
        match *input {
            Input::Down { x, y, button } if button != Button::Middle => self.click(x, y, button),
            // Dragging with the right button clears a swathe.
            Input::Drag { x, y, button: Button::Right } => match self.cell(x, y).and_then(|i| self.write(i, NONE)) {
                Some(mv) => Act::Move(mv),
                None => Act::None,
            },
            Input::Key(k) => {
                let v = match k {
                    key::LEFT => return self.step(-1, 0),
                    key::RIGHT => return self.step(1, 0),
                    key::UP => return self.step(0, -1),
                    key::DOWN => return self.step(0, 1),
                    key::BACKSPACE => NONE,
                    _ => match char::from_u32(k).map(|c| c.to_ascii_lowercase()) {
                        Some(c @ 'a'..='z') if (c as usize - 'a' as usize) < self.n => c as u8 - b'a',
                        _ => return Act::None,
                    },
                };
                let changed = self.choose(if v == NONE { self.n } else { v as usize });
                match self.sel.and_then(|i| self.write(i, v)) {
                    Some(mv) => Act::Move(mv),
                    None if changed => Act::Redraw,
                    None => Act::None,
                }
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: GroupMove) -> GroupMove {
        match mv {
            GroupMove::Set(i, v) => {
                let old = self.val[i];
                self.tally(i, old, false);
                self.val[i] = v;
                self.tally(i, v, true);
                self.assoc.set(None);
                GroupMove::Set(i, old)
            }
            GroupMove::All(new) => {
                let old = std::mem::replace(&mut self.val, new);
                self.recount();
                GroupMove::All(old)
            }
        }
    }

    fn solved(&self) -> bool {
        self.latin() && self.associative()
    }

    fn solve_move(&self) -> GroupMove {
        GroupMove::All(self.sol.clone())
    }

    fn solve_steps(&self) -> Option<Vec<GroupMove>> {
        crate::game::cell_steps(&self.val, |i, _| self.sol[i], GroupMove::Set)
    }

    fn status(&self) -> String {
        if self.latin() {
            return if self.associative() { "Solved" } else { "Latin, but not associative" }.into();
        }
        let mut s = format!("{} cell{} empty", self.empty, if self.empty == 1 { "" } else { "s" });
        if self.repeats > 0 {
            s.push_str(", letters repeated");
        }
        s
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> = (0..self.n).map(|v| Tool { label: letter(v).into(), color: None }).collect();
        tools.push(Tool { label: "Erase".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(self.n);
        self.sel = None;
    }

    fn draw(&self, view: &View, t: &Theme, c: &mut Canvas) {
        let n = self.n;
        let side = n + 1;
        let (x0, y0, x1, y1, s) = view.cells(side, side);
        let text = s == 1 && view.scale >= 9.0;
        for y in (y0..y1).step_by(s) {
            for x in (x0..x1).step_by(s) {
                let (fx, fy, fs) = (x as f32, y as f32, s as f32);
                if x == 0 || y == 0 {
                    c.rect(fx, fy, fs, fs, t.given);
                    if text && x + y > 0 {
                        c.text(fx + 0.5, fy + 0.5, 0.6, t.ink, letter(x + y - 1));
                    } else if text {
                        c.disc(0.5, 0.5, 0.09, t.ink_soft);
                    }
                    continue;
                }
                let i = (y - 1) * n + x - 1;
                let v = self.val[i];
                let bad = self.clashes(i);
                let fill = if bad {
                    t.err_bg
                } else if self.given[i] {
                    t.given
                } else if s > 1 && v != NONE {
                    t.accent_bg
                } else {
                    t.cell
                };
                c.rect(fx, fy, fs, fs, fill);
                if text && self.sel == Some(i) {
                    c.rect(fx + 0.06, fy + 0.06, 0.88, 0.88, t.accent_bg);
                }
                if text && v != NONE {
                    let ink = if bad {
                        t.err
                    } else if self.given[i] {
                        t.ink
                    } else {
                        t.accent
                    };
                    c.text(fx + 0.5, fy + 0.5, 0.65, ink, letter(v as usize));
                }
            }
        }
        c.grid(view, t, side, side, 0, 0);
        // The lines that part the headers from the table.
        let end = side as f32;
        c.line(1.0, 0.0, 1.0, end, 0.07, t.grid_bold);
        c.line(0.0, 1.0, end, 1.0, 0.07, t.grid_bold);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{generate, load};

    /// Solution, givens and size of a generated description.
    fn parse(desc: &[u8]) -> (usize, Vec<u8>, Vec<bool>) {
        let n = desc[0] as usize;
        let sol = desc[2..2 + n * n].to_vec();
        let given = (0..n * n).map(|i| desc[2 + n * n + i / 8] >> (i % 8) & 1 != 0).collect();
        (n, sol, given)
    }

    #[test]
    fn built_in_groups_are_groups() {
        for n in MIN_N..=MAX_N {
            for g in groups(n) {
                let t = g.table();
                assert_eq!(t.len(), n * n, "{g:?}");
                assert!(is_latin(n, &t) && is_associative(n, &t), "{g:?}");
                for x in 0..n {
                    assert!(t[x] as usize == x && t[x * n] as usize == x, "{g:?}: identity");
                    assert!((0..n).any(|y| t[x * n + y] == 0 && t[y * n + x] == 0), "{g:?}: inverse");
                }
            }
        }
        let abelian = |g: &Group, n: usize| {
            let t = g.table();
            (0..n * n).all(|i| t[i] == t[i % n * n + i / n])
        };
        for n in [6, 8, 12, 21, 24] {
            assert!(groups(n).iter().any(|g| !abelian(g, n)), "no non-abelian group of order {n}");
        }
        assert!(groups(21).iter().any(|g| matches!(g, Group::Semidirect { p: 7, q: 3, .. })));
    }

    /// Latin squares that agree with `t` and are groups, by plain backtracking.
    fn brute(n: usize, t: &mut [u8], i: usize) -> usize {
        if i == n * n {
            return is_associative(n, t) as usize;
        }
        if t[i] != NONE {
            return brute(n, t, i + 1);
        }
        let mut found = 0;
        for v in 0..n as u8 {
            if (0..n).all(|k| t[i / n * n + k] != v && t[k * n + i % n] != v) {
                t[i] = v;
                found += brute(n, t, i + 1);
                t[i] = NONE;
            }
        }
        found
    }

    #[test]
    fn small_puzzles_are_unique() {
        for n in 3..=5 {
            for identity in ["shown", "hidden"] {
                for diff in ["easy", "hard"] {
                    for seed in ["1", "2", "3"] {
                        let params = format!("n={n},identity={identity},diff={diff}");
                        let (n, sol, given) = parse(&generate("grouptable", &params, seed).unwrap());
                        assert!(given.contains(&false));
                        let mut t: Vec<u8> = (0..n * n).map(|i| if given[i] { sol[i] } else { NONE }).collect();
                        assert_eq!(brute(n, &mut t, 0), 1, "{params} seed {seed}");
                        if identity == "shown" {
                            assert!((0..n).all(|k| given[k] && given[k * n] && sol[k] as usize == k));
                        }
                    }
                }
            }
        }
    }

    fn click(game: &mut dyn Game, x: usize, y: usize) {
        let (x, y) = (x as f32 + 1.5, y as f32 + 1.5);
        game.input(&Input::Down { x, y, button: Button::Left });
        game.input(&Input::Up { x, y, button: Button::Left });
    }

    #[test]
    fn typing_the_solution_wins() {
        for params in ["n=6,identity=hidden,diff=easy", "n=8,identity=shown,diff=hard", "n=26"] {
            let desc = generate("grouptable", params, "play").unwrap();
            let (n, sol, given) = parse(&desc);
            let mut game = load("grouptable", &desc).unwrap();
            for i in (0..n * n).filter(|&i| !given[i]) {
                assert!(!game.solved());
                // Select with the eraser, then type the letter.
                game.set_tool(n);
                click(&mut *game, i % n, i / n);
                game.input(&Input::Key('a' as u32 + sol[i] as u32));
            }
            assert!(game.solved(), "{params}");
            assert_eq!(game.status(), "Solved");
        }
    }

    #[test]
    fn a_latin_square_that_is_no_group_does_not_win() {
        // Latin with a as identity, but (bb)c differs from b(bc).
        let loop5 = [0, 1, 2, 3, 4, 1, 0, 3, 4, 2, 2, 4, 0, 1, 3, 3, 2, 4, 0, 1, 4, 3, 1, 2, 0];
        assert!(is_latin(5, &loop5) && !is_associative(5, &loop5));
        let z5 = tabulate(5, |x, y| (x + y) % 5);
        let given: Vec<bool> = (0..25).map(|i| i < 5 || i % 5 == 0).collect();
        let mut game = Session::new(GroupGame::new(5, z5, given));
        for i in (0..25).filter(|&i| i >= 5 && i % 5 != 0) {
            game.set_tool(loop5[i] as usize);
            click(&mut game, i % 5, i / 5);
        }
        assert!(!game.solved());
        assert_eq!(game.status(), "Latin, but not associative");
        let before = game.epoch();
        game.solve();
        assert!(game.solved());
        for _ in before..game.epoch() {
            game.undo();
        }
        assert_eq!(game.status(), "Latin, but not associative");
    }

    #[test]
    fn largest_size_is_proven() {
        for params in ["n=26,identity=hidden,diff=easy", "n=24,identity=shown,diff=hard"] {
            let (n, sol, given) = parse(&generate("grouptable", params, "big").unwrap());
            let mut s = State::new(n);
            assert!((0..n * n).all(|i| !given[i] || s.place(i, sol[i])));
            assert!(s.propagate(None));
            if params.ends_with("easy") {
                assert_eq!(s.val, sol, "{params}");
            } else {
                assert!((0..n * n).all(|i| s.val[i] == NONE || s.val[i] == sol[i]), "{params}");
            }
        }
    }
}
