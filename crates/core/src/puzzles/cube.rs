//! Rolling Cube: roll a solid over a grid, picking up and dropping paint,
//! until every face of the solid is painted.
//!
//! The solid is a cube on a square grid, or a tetrahedron, octahedron or
//! icosahedron on a grid of triangles. Its orientation is a permutation
//! "slot to face": a slot is a face position relative to the ground. The
//! roll tables (which slot goes where for each rolling direction) are
//! derived from the solid's coordinates at load time: the solid is turned
//! about the edge it rolls over until the neighbouring face lies flat.
//!
//! On the triangular grid the bottom face is alternately an upward and a
//! downward triangle, so there are two sets of slots (configurations), and
//! a roll goes from one to the other.
//!
//! Generation scatters as many painted squares as the solid has faces and
//! a clean start square. Small boards (up to [`SEARCH_AREA`] squares) are
//! proved solvable by a best-first search and re-rolled otherwise; larger
//! ones are solvable in practice. No solution is stored: "Solve" paints all
//! faces and cleans the grid where the solid stands.

use crate::game::{cell_at, key};
use crate::{
    Act, Button, Canvas, Game, Input, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, View, Writer,
};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub struct Cube;

const MAX_SIDE: usize = 2000;
/// Most faces of any solid (the icosahedron).
const MAXF: usize = 20;
/// Boards of at most this many squares are proved solvable by search.
const SEARCH_AREA: usize = 36;
/// States the search may visit before a layout is re-rolled.
const SEARCH_CAP: usize = 200_000;
/// States searched to solve from where the player is: first for a short way,
/// then for any.
const PLAY_CAPS: [(u32, usize); 2] = [(3, 60_000), (1 << 16, 150_000)];
/// The sides of the part of a larger board that the paint is carried to.
const YARD: usize = 8;
/// States looked at for one trip there.
const TRIP_CAP: usize = 100_000;
/// Layouts tried on a small board before its narrower side is widened.
const TRIES: usize = 10;
/// Height of a row of triangles (their sides are 1).
const RH: f32 = 0.866_025_4;
/// Smallest scale (pixels per unit) at which the face count is written;
/// below it the solid is ringed so it can be found.
const TEXT_SCALE: f32 = 14.0;
/// Horizontal strips used to fill a triangle (the canvas has only rects).
const STRIPS: usize = 16;
/// How long the solid takes to tip onto the next cell.
const ROLL_MS: u32 = 140;
/// Gap between the solid and the edges of its square.
const INSET: f32 = 0.12;
/// Size of the solid on a triangle, as a share of the triangle.
const TRI_SIZE: f32 = 0.8;

static SOLIDS: [&str; 4] = ["cube", "tetrahedron", "octahedron", "icosahedron"];
static SPEC: [ParamSpec; 3] = [
    ParamSpec::choice("solid", "Solid", &SOLIDS, 0),
    ParamSpec::int("w", "Width", 2, MAX_SIDE as i64, 4),
    ParamSpec::int("h", "Height", 2, MAX_SIDE as i64, 4),
];

/// Widen the narrower side (a row of triangles is half as wide as it has cells).
fn grow(s: &Solid, w: &mut usize, h: &mut usize) {
    let wide = if s.tri { *w as f32 / 2.0 } else { *w as f32 };
    let high = if s.tri { *h as f32 * RH } else { *h as f32 };
    if (wide <= high && *w < MAX_SIDE) || *h == MAX_SIDE { *w += 1 } else { *h += 1 }
}

impl Puzzle for Cube {
    fn id(&self) -> &'static str {
        "cube"
    }
    fn name(&self) -> &'static str {
        "Rolling Cube"
    }
    fn blurb(&self) -> &'static str {
        "Roll the solid over the painted squares until every one of its faces is painted."
    }
    fn help(&self) -> &'static str {
        "Click a square next to the solid, or use the arrow keys, to roll it there (on triangles, left and right \
         roll sideways, up or down over the flat edge). A clean face landing on a painted square picks up the \
         paint; a painted face landing on a clean square leaves it there. The solid shows its count of painted \
         faces, with a filled disc when the face it stands on is painted. Boards of up to 36 squares are \
         checked solvable by a search; on larger ones every face can reach a painted square of its own, which \
         makes them solvable in practice. \
         Solve goes on from where you are, a roll to an undo step (or several on larger boards); on boards of more \
         than 64 squares it first carries the paint together. The way is not proven shortest, and if none is found \
         all faces are painted in one step."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Cube 4x4", "solid=cube,w=4,h=4"),
            ("Cube 5x5", "solid=cube,w=5,h=5"),
            ("Tetrahedron 4x4", "solid=tetrahedron,w=4,h=4"),
            ("Octahedron 4x4", "solid=octahedron,w=4,h=4"),
            ("Icosahedron 5x5", "solid=icosahedron,w=5,h=5"),
            ("Cube 20x15", "solid=cube,w=20,h=15"),
            ("Cube 200x150", "solid=cube,w=200,h=150"),
        ]
    }

    fn animated(&self) -> bool {
        true
    }

    fn adjust(&self, p: &mut Params) {
        // A board needs a cell for every face and one to start on.
        let s = Solid::build(p.usize("solid"));
        let (mut w, mut h) = (p.usize("w"), p.usize("h"));
        while w * h < s.nf + 1 {
            grow(&s, &mut w, &mut h);
        }
        p.set("w", w as i64);
        p.set("h", h as i64);
    }

    fn actual(&self, desc: &[u8], p: &Params) -> Params {
        let mut p = p.clone();
        if let Ok(game) = parse(desc) {
            p.set("w", game.w as i64);
            p.set("h", game.h as i64);
        }
        p
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let kind = p.usize("solid");
        let s = Solid::build(kind);
        let (mut w, mut h) = (p.usize("w"), p.usize("h"));
        while w * h < s.nf + 1 {
            grow(&s, &mut w, &mut h);
        }
        loop {
            for _ in 0..TRIES {
                let n = w * h;
                let start = rng.below(n);
                // The faces that can ever stand on each cell.
                let sets = bottom_sets(&s, s.config(w, start));
                let fixed = if kind == 1 { fixed_faces(&s, w, h, start) } else { None };
                let allowed = |c: usize| match &fixed {
                    Some(f) => 1u32 << f[c],
                    None => sets[s.config(w, c)],
                };
                // Painted cells, each taken only if the faces can still be
                // matched one to one with painted cells they can stand on.
                let mut grid = vec![false; n];
                let mut painted = Vec::with_capacity(s.nf);
                let mut masks = Vec::with_capacity(s.nf);
                let mut budget = 64 * n;
                while painted.len() < s.nf && budget > 0 {
                    budget -= 1;
                    let i = rng.below(n);
                    if i == start || grid[i] {
                        continue;
                    }
                    masks.push(allowed(i));
                    if matchable(&masks) {
                        grid[i] = true;
                        painted.push(i as u32);
                    } else {
                        masks.pop();
                    }
                }
                if painted.len() < s.nf {
                    continue;
                }
                if n > SEARCH_AREA || search(&s, w, h, start, &grid, SEARCH_CAP).is_some() {
                    painted.sort_unstable();
                    let mut out = Writer::new();
                    out.u8(kind as u8);
                    out.var(w as u64);
                    out.var(h as u64);
                    out.var(start as u64);
                    for c in painted {
                        out.var(c as u64);
                    }
                    return Ok(out.0);
                }
            }
            grow(&s, &mut w, &mut h);
        }
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        Ok(Session::boxed(parse(desc)?))
    }
}

fn parse(desc: &[u8]) -> Result<CubeGame, String> {
    const CORRUPT: &str = "puzzle description is corrupt";
    let mut r = Reader::new(desc);
    let kind = r.u8()? as usize;
    if kind >= SOLIDS.len() {
        return Err(CORRUPT.into());
    }
    let s = Solid::build(kind);
    let w = r.range(2, MAX_SIDE)?;
    let h = r.range(2, MAX_SIDE)?;
    let n = w * h;
    if n < s.nf + 1 {
        return Err(CORRUPT.into());
    }
    let start = r.range(0, n - 1)?;
    let mut grid = vec![false; n];
    let mut painted = Vec::with_capacity(s.nf);
    for _ in 0..s.nf {
        let c = r.range(0, n - 1)?;
        if c == start || grid[c] {
            return Err(CORRUPT.into());
        }
        grid[c] = true;
        painted.push(c as u32);
    }
    painted.sort_unstable();
    let mut ori = [0u8; MAXF];
    for (i, o) in ori.iter_mut().enumerate() {
        *o = i as u8;
    }
    Ok(CubeGame { s, w, h, pos: start as u32, ori, faces: 0, grid, painted, moves: 0, rolled: None })
}

// ---------------------------------------------------------------------------
// Geometry: roll tables derived from coordinates.

type V = [f64; 3];

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn unit(a: V) -> V {
    let l = dot(a, a).sqrt();
    [a[0] / l, a[1] / l, a[2] / l]
}
fn close(a: V, b: V) -> bool {
    let d = sub(a, b);
    dot(d, d) < 1e-9
}
/// Rotate `v` by `th` about the unit axis `k` (Rodrigues).
fn rotate(v: V, k: V, th: f64) -> V {
    let (c, s) = (th.cos(), th.sin());
    let kv = cross(k, v);
    let kd = dot(k, v) * (1.0 - c);
    [v[0] * c + kv[0] * s + k[0] * kd, v[1] * c + kv[1] * s + k[1] * kd, v[2] * c + kv[2] * s + k[2] * kd]
}
/// The rotation about axis `k` (perpendicular to both) taking unit `a` to unit `b`.
fn turn_to(vs: &mut [V], k: V, a: V, b: V) {
    let th = dot(a, b).clamp(-1.0, 1.0).acos();
    let th = if close(rotate(a, k, th), b) { th } else { -th };
    for v in vs.iter_mut() {
        *v = rotate(*v, k, th);
    }
}

const DOWN: V = [0.0, 0.0, -1.0];

/// Vertices (centred on the origin) and faces (vertex index lists) of a solid.
fn shape(kind: usize) -> (Vec<V>, Vec<Vec<usize>>) {
    let phi = (1.0 + 5f64.sqrt()) / 2.0;
    let vs: Vec<V> = match kind {
        0 => (0..8)
            .map(|i| [(i & 1) as f64 * 2.0 - 1.0, (i >> 1 & 1) as f64 * 2.0 - 1.0, (i >> 2) as f64 * 2.0 - 1.0])
            .collect(),
        1 => vec![[1.0, 1.0, 1.0], [1.0, -1.0, -1.0], [-1.0, 1.0, -1.0], [-1.0, -1.0, 1.0]],
        2 => vec![
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ],
        _ => {
            let mut v = Vec::new();
            for a in [-1.0, 1.0] {
                for b in [-phi, phi] {
                    v.push([0.0, a, b]);
                    v.push([a, b, 0.0]);
                    v.push([b, 0.0, a]);
                }
            }
            v
        }
    };
    let faces = if kind == 0 {
        (0..6).map(|f| (0..8).filter(|&i| vs[i][f / 2] == if f % 2 == 0 { -1.0 } else { 1.0 }).collect()).collect()
    } else {
        let edge = edge_len2(&vs);
        let adj = |i: usize, j: usize| (dot(sub(vs[i], vs[j]), sub(vs[i], vs[j])) - edge).abs() < 1e-6;
        let n = vs.len();
        let mut faces = Vec::new();
        for i in 0..n {
            for j in i + 1..n {
                for k in j + 1..n {
                    if adj(i, j) && adj(j, k) && adj(i, k) {
                        faces.push(vec![i, j, k]);
                    }
                }
            }
        }
        faces
    };
    (vs, faces)
}

fn edge_len2(vs: &[V]) -> f64 {
    let mut m = f64::MAX;
    for i in 0..vs.len() {
        for j in i + 1..vs.len() {
            m = m.min(dot(sub(vs[i], vs[j]), sub(vs[i], vs[j])));
        }
    }
    m
}

fn normal(vs: &[V], face: &[usize]) -> V {
    let mut c = [0.0; 3];
    for &i in face {
        for a in 0..3 {
            c[a] += vs[i][a];
        }
    }
    unit(c)
}

/// The edges of `face` as vertex pairs (sides, not diagonals).
fn face_edges(vs: &[V], face: &[usize]) -> Vec<(usize, usize)> {
    let edge = edge_len2(vs);
    let mut out = Vec::new();
    for (x, &a) in face.iter().enumerate() {
        for &b in &face[x + 1..] {
            if (dot(sub(vs[a], vs[b]), sub(vs[a], vs[b])) - edge).abs() < 1e-6 {
                out.push((a, b));
            }
        }
    }
    out
}

/// A solid's roll tables.
#[derive(Clone)]
struct Solid {
    /// Rolls on the triangular grid (two configurations), not the square one.
    tri: bool,
    nf: usize,
    /// Rolling directions: 4 on squares (left, right, up, down), 3 on
    /// triangles (left, right, over the horizontal edge).
    dirs: usize,
    /// `perm[p][d][slot]`: where a slot of configuration `p` goes when rolled in direction `d`.
    perm: [[[u8; MAXF]; 4]; 2],
    /// The slot touching the ground in each configuration.
    bottom: [u8; 2],
}

impl Solid {
    fn build(kind: usize) -> Solid {
        let (mut vs, faces) = shape(kind);
        let tri = kind != 0;
        let nf = faces.len();
        // Face 0 down, then one of its edges facing +y (towards the bottom of the screen).
        let n0 = normal(&vs, &faces[0]);
        let axis = if close(n0, DOWN) || close(n0, [0.0, 0.0, 1.0]) { [1.0, 0.0, 0.0] } else { unit(cross(n0, DOWN)) };
        turn_to(&mut vs, axis, n0, DOWN);
        let outward = |vs: &[V], bottom: usize, (a, b): (usize, usize)| {
            let mut fc = [0.0; 3];
            for &i in &faces[bottom] {
                for x in 0..3 {
                    fc[x] += vs[i][x] / faces[bottom].len() as f64;
                }
            }
            let m = [(vs[a][0] + vs[b][0]) / 2.0, (vs[a][1] + vs[b][1]) / 2.0, 0.0];
            unit([m[0] - fc[0], m[1] - fc[1], 0.0])
        };
        let e0 = face_edges(&vs, &faces[0])[0];
        let u = outward(&vs, 0, e0);
        turn_to(&mut vs, [0.0, 0.0, 1.0], u, [0.0, 1.0, 0.0]);

        let bottom_of = |vs: &[V]| (0..nf).find(|&f| close(normal(vs, &faces[f]), DOWN)).expect("a face is down");
        let dir_of = |u: V| {
            if tri {
                if u[0] < -0.3 {
                    0
                } else if u[0] > 0.3 {
                    1
                } else {
                    2
                }
            } else if u[0].abs() > u[1].abs() {
                if u[0] < 0.0 { 0 } else { 1 }
            } else if u[1] < 0.0 {
                2
            } else {
                3
            }
        };
        // The solid rolled over one edge of its bottom face, with that edge's direction.
        let rolls = |vs: &[V]| -> Vec<(usize, Vec<V>)> {
            let b = bottom_of(vs);
            face_edges(vs, &faces[b])
                .into_iter()
                .map(|(x, y)| {
                    let d = dir_of(outward(vs, b, (x, y)));
                    let other = (0..nf).find(|&f| f != b && faces[f].contains(&x) && faces[f].contains(&y)).unwrap();
                    let mut r = vs.to_vec();
                    let nm = normal(vs, &faces[other]);
                    turn_to(&mut r, unit(sub(vs[y], vs[x])), nm, DOWN);
                    (d, r)
                })
                .collect()
        };
        let mut configs = vec![vs.clone()];
        if tri {
            let b = rolls(&vs).into_iter().find(|(d, _)| *d == 2).unwrap().1;
            configs.push(b);
        }
        let normals: Vec<Vec<V>> = configs.iter().map(|c| faces.iter().map(|f| normal(c, f)).collect()).collect();
        let mut perm = [[[0u8; MAXF]; 4]; 2];
        let mut bottom = [0u8; 2];
        for (p, c) in configs.iter().enumerate() {
            bottom[p] = bottom_of(c) as u8;
            let q = if tri { 1 - p } else { p };
            for (d, r) in rolls(c) {
                for (slot, f) in faces.iter().enumerate() {
                    let n = normal(&r, f);
                    perm[p][d][slot] =
                        normals[q].iter().position(|&m| close(m, n)).expect("roll lands on a slot") as u8;
                }
            }
        }
        if !tri {
            bottom[1] = bottom[0];
            perm[1] = perm[0];
        }
        Solid { tri, nf, dirs: if tri { 3 } else { 4 }, perm, bottom }
    }

    /// Configuration of the solid standing on cell `pos`.
    fn config(&self, w: usize, pos: usize) -> usize {
        if self.tri { (pos % w + pos / w) & 1 } else { 0 }
    }

    /// Roll an orientation from configuration `p` in direction `d`.
    fn roll(&self, p: usize, ori: &[u8; MAXF], d: usize) -> [u8; MAXF] {
        let mut out = *ori;
        for i in 0..self.nf {
            out[self.perm[p][d][i] as usize] = ori[i];
        }
        out
    }

    /// The cell next to `pos` in direction `d`, if it is on the board.
    fn step(&self, w: usize, h: usize, pos: usize, d: usize) -> Option<usize> {
        let (x, y) = (pos % w, pos / w);
        let down = if self.tri { (x + y).is_multiple_of(2) } else { d == 3 };
        match d {
            0 => (x > 0).then(|| pos - 1),
            1 => (x + 1 < w).then(|| pos + 1),
            _ if down => (y + 1 < h).then(|| pos + w),
            _ => (y > 0).then(|| pos - w),
        }
    }
}

/// A configuration and an orientation in it.
type Orient = (usize, [u8; MAXF]);

/// Every orientation reachable from the identity in configuration `p0`, as
/// (configuration, orientation), with the index reached by each roll.
fn orientations(s: &Solid, p0: usize) -> (Vec<Orient>, Vec<[u8; 4]>) {
    let mut id = [0u8; MAXF];
    for (i, o) in id.iter_mut().enumerate() {
        *o = i as u8;
    }
    let mut list = vec![(p0, id)];
    let mut next = Vec::new();
    let mut head = 0;
    while head < list.len() {
        let (p, ori) = list[head];
        let q = if s.tri { 1 - p } else { p };
        let mut row = [0u8; 4];
        for (d, r) in row.iter_mut().enumerate().take(s.dirs) {
            let o = s.roll(p, &ori, d);
            *r = match list.iter().position(|&(pp, oo)| pp == q && oo == o) {
                Some(k) => k as u8,
                None => {
                    list.push((q, o));
                    (list.len() - 1) as u8
                }
            };
        }
        next.push(row);
        head += 1;
    }
    (list, next)
}

/// For each configuration, the faces that can be at the bottom in it.
fn bottom_sets(s: &Solid, p0: usize) -> [u32; 2] {
    let mut sets = [0u32; 2];
    for (p, ori) in orientations(s, p0).0 {
        sets[p] |= 1 << ori[s.bottom[p] as usize];
    }
    if !s.tri {
        sets[1] = sets[0];
    }
    sets
}

/// The face down on each cell, for a solid whose orientation is fixed by
/// its position (the tetrahedron on triangles); `None` if it is not.
fn fixed_faces(s: &Solid, w: usize, h: usize, start: usize) -> Option<Vec<u8>> {
    let n = w * h;
    let mut ori: Vec<Option<[u8; MAXF]>> = vec![None; n];
    let mut id = [0u8; MAXF];
    for (i, o) in id.iter_mut().enumerate() {
        *o = i as u8;
    }
    ori[start] = Some(id);
    let mut stack = vec![start];
    while let Some(c) = stack.pop() {
        let here = ori[c].unwrap();
        for d in 0..s.dirs {
            let Some(nb) = s.step(w, h, c, d) else { continue };
            let o = s.roll(s.config(w, c), &here, d);
            match ori[nb] {
                Some(old) if old != o => return None,
                Some(_) => {}
                None => {
                    ori[nb] = Some(o);
                    stack.push(nb);
                }
            }
        }
    }
    Some((0..n).map(|c| ori[c].unwrap()[s.bottom[s.config(w, c)] as usize]).collect())
}

/// Whether every cell (given by the mask of faces that can stand on it) can
/// get a face of its own.
fn matchable(masks: &[u32]) -> bool {
    fn augment(i: usize, masks: &[u32], owner: &mut [usize; MAXF], seen: &mut u32) -> bool {
        for f in 0..MAXF {
            if masks[i] >> f & 1 != 0 && *seen >> f & 1 == 0 {
                *seen |= 1 << f;
                if owner[f] == usize::MAX || augment(owner[f], masks, owner, seen) {
                    owner[f] = i;
                    return true;
                }
            }
        }
        false
    }
    let mut owner = [usize::MAX; MAXF];
    (0..masks.len()).all(|i| augment(i, masks, &mut owner, &mut 0))
}

/// Best-first search for a rolling sequence that paints every face, on a
/// board of at most 64 cells. Returns the directions, or `None` if the
/// layout is unsolvable or the search visits more than `cap` states.
fn search(s: &Solid, w: usize, h: usize, start: usize, grid: &[bool], cap: usize) -> Option<Vec<u8>> {
    search_from(s, (w, h), (start, 0), grid, true, 1 << 16, cap)
}

/// The same from any state: `painted` has the bits of the painted faces, by
/// the slots they are in. With `fill` off the way is one that leaves all paint
/// on the board. A missing face counts as `weight` rolls.
fn search_from(
    s: &Solid,
    (w, h): (usize, usize),
    (start, painted): (usize, u32),
    grid: &[bool],
    fill: bool,
    weight: u32,
    cap: usize,
) -> Option<Vec<u8>> {
    let n = w * h;
    assert!(n <= 64);
    let missing = |faces: u32| if fill { s.nf as u32 - faces.count_ones() } else { faces.count_ones() };
    let (list, next) = orientations(s, s.config(w, start));
    let full = (1u32 << s.nf) - 1;
    let pack = |pos: usize, k: usize, faces: u32, g: u64| {
        pos as u128 | (k as u128) << 8 | (faces as u128) << 16 | (g as u128) << 40
    };
    let unpack =
        |st: u128| ((st & 0xFF) as usize, (st >> 8 & 0xFF) as usize, (st >> 16) as u32 & full, (st >> 40) as u64);
    let g0 = grid.iter().enumerate().filter(|(_, b)| **b).fold(0u64, |m, (i, _)| m | 1 << i);
    let root = pack(start, 0, painted, g0);
    let mut seen: HashMap<u128, (u128, u8)> = HashMap::new();
    seen.insert(root, (root, u8::MAX));
    let mut heap = BinaryHeap::new();
    heap.push(Reverse((missing(painted) * weight, 0u32, root)));
    while let Some(Reverse((_, depth, st))) = heap.pop() {
        let (pos, k, faces, g) = unpack(st);
        if missing(faces) == 0 {
            let mut path = Vec::new();
            let mut cur = st;
            while cur != root {
                let (prev, d) = seen[&cur];
                path.push(d);
                cur = prev;
            }
            path.reverse();
            return Some(path);
        }
        for (d, &k2) in next[k].iter().enumerate().take(s.dirs) {
            let Some(nb) = s.step(w, h, pos, d) else { continue };
            let k2 = k2 as usize;
            let (p2, ori) = list[k2];
            let f = ori[s.bottom[p2] as usize];
            let (mut faces2, mut g2) = (faces, g);
            let fp = faces >> f & 1 != 0;
            let cp = g >> nb & 1 != 0;
            if fp != cp {
                faces2 ^= 1 << f;
                g2 ^= 1 << nb;
            }
            let st2 = pack(nb, k2, faces2, g2);
            if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(st2) {
                e.insert((st, d as u8));
                heap.push(Reverse((missing(faces2) * weight + depth + 1, depth + 1, st2)));
                if seen.len() > cap {
                    return None;
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// The game.

#[derive(Clone)]
struct CubeGame {
    s: Solid,
    w: usize,
    h: usize,
    pos: u32,
    /// Slot to face id, in the configuration of the cell at `pos`.
    ori: [u8; MAXF],
    /// Paint bit per face id.
    faces: u32,
    grid: Vec<bool>,
    /// The painted cells, sorted.
    painted: Vec<u32>,
    moves: u32,
    /// The last roll, for its animation.
    rolled: Option<Rolled>,
}

/// What a roll moved, and what was shown before it.
#[derive(Clone, Copy)]
struct Rolled {
    from: u32,
    to: u32,
    /// The cell whose paint was set, and its paint before.
    cell: u32,
    cell_was: bool,
    /// Painted faces before, and whether the face on the ground was one.
    count: u32,
    down: bool,
}

enum CubeMove {
    /// Set the solid's state and one cell's paint.
    Roll { pos: u32, ori: [u8; MAXF], faces: u32, cell: u32, paint: bool, moves: u32 },
    /// Replace the face paint and the list of painted cells.
    All { faces: u32, painted: Vec<u32> },
}

impl CubeGame {
    fn full(&self) -> u32 {
        (1u32 << self.s.nf) - 1
    }

    fn roll(&self, d: usize) -> Act<CubeMove> {
        let Some(nb) = self.s.step(self.w, self.h, self.pos as usize, d) else { return Act::None };
        let p = self.s.config(self.w, self.pos as usize);
        let ori = self.s.roll(p, &self.ori, d);
        let q = self.s.config(self.w, nb);
        let f = ori[self.s.bottom[q] as usize];
        let mut faces = self.faces;
        let fp = faces >> f & 1 != 0;
        let mut paint = self.grid[nb];
        if fp != paint {
            faces ^= 1 << f;
            paint = fp;
        }
        Act::Move(CubeMove::Roll { pos: nb as u32, ori, faces, cell: nb as u32, paint, moves: self.moves + 1 })
    }

    /// Roll that way, and add the move to `way`.
    fn go(&mut self, d: u8, way: &mut Vec<CubeMove>) {
        for add in [true, false] {
            let Act::Move(mv) = self.roll(d as usize) else { return };
            if add {
                way.push(mv);
            } else {
                self.apply(mv);
            }
        }
    }

    /// Roll within `yard` (left, top, width, height; at most 64 cells, all
    /// the paint of the board that matters in it) until every face is painted,
    /// or with `fill` off none.
    fn finish(&mut self, yard: [usize; 4], fill: bool, way: &mut Vec<CubeMove>) -> Option<()> {
        let [x0, y0, w, h] = yard;
        let pos = self.pos as usize;
        let start = (pos / self.w - y0) * w + pos % self.w - x0;
        let slots = (0..self.s.nf).filter(|&i| self.faces >> self.ori[i] & 1 != 0).fold(0, |m, i| m | 1 << i);
        let grid: Vec<bool> = (0..w * h).map(|i| self.grid[(y0 + i / w) * self.w + x0 + i % w]).collect();
        let found = PLAY_CAPS
            .iter()
            .find_map(|&(weight, cap)| search_from(&self.s, (w, h), (start, slots), &grid, fill, weight, cap))?;
        found.into_iter().for_each(|d| self.go(d, way));
        Some(())
    }

    /// Roll to a cell of `to` (left, top, width, height) with no change of
    /// paint before: to a painted cell there with `pick`, else to a clean one,
    /// with the painted face down if there is one.
    fn trip(&mut self, to: [usize; 4], pick: bool, way: &mut Vec<CubeMove>) -> Option<()> {
        let (w, h, s) = (self.w, self.h, &self.s);
        let off = |v: usize, from: usize, len: usize| from.saturating_sub(v) + v.saturating_sub(from + len - 1);
        // Counted double, so that the search keeps going ahead.
        let far = |c: usize| 2 * (off(c % w, to[0], to[2]) + off(c / w, to[1], to[3])) as u32;
        let (list, next) = orientations(s, s.config(w, self.pos as usize));
        // With no paint on the solid its orientation is all the same.
        let same = self.faces == 0;
        let start = (self.pos, 0u8);
        let mut seen: HashMap<(u32, u8), ((u32, u8), u8)> = HashMap::from([(start, (start, 0))]);
        // Of states that promise as much, the one nearer the end goes first.
        let mut heap = BinaryHeap::from([Reverse((far(start.0 as usize), Reverse(0u32), start))]);
        while let Some(Reverse((_, Reverse(depth), (pos, k)))) = heap.pop() {
            let rolls = if same { [0; 4] } else { next[k as usize] };
            for d in 0..s.dirs {
                let Some(nb) = s.step(w, h, pos as usize, d) else { continue };
                let (p, ori) = &list[rolls[d] as usize];
                let carried = !same && self.faces >> self.ori[ori[s.bottom[*p] as usize] as usize] & 1 != 0;
                let there = far(nb) == 0;
                let done = there && if pick { self.grid[nb] } else { !self.grid[nb] && (same || carried) };
                if !done && (self.grid[nb] || carried) {
                    continue;
                }
                let state = (nb as u32, rolls[d]);
                if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(state) {
                    e.insert(((pos, k), d as u8));
                    if done {
                        let mut dirs = Vec::new();
                        let mut at = state;
                        while at != start {
                            let (before, d) = seen[&at];
                            dirs.push(d);
                            at = before;
                        }
                        dirs.into_iter().rev().for_each(|d| self.go(d, way));
                        return Some(());
                    }
                    if seen.len() > TRIP_CAP {
                        return None;
                    }
                    heap.push(Reverse((far(nb) + depth + 1, Reverse(depth + 1), state)));
                }
            }
        }
        None
    }

    /// A part of the board of at most 64 cells, with the given cell about its middle.
    fn yard(&self, cell: usize) -> [usize; 4] {
        let side = |a: usize, b: usize| if b < YARD { (YARD * YARD / b).min(a) } else { a.min(YARD) };
        let (yw, yh) = (side(self.w, self.h), side(self.h, self.w));
        let from = |v: usize, len: usize, all: usize| v.saturating_sub(len / 2).min(all - len);
        let (x, y) = (from(cell % self.w, yw, self.w), from(cell / self.w, yh, self.h));
        // Which way a triangle points has to stay.
        if !self.s.tri || (x + y).is_multiple_of(2) {
            [x, y, yw, yh]
        } else if x > 0 {
            [x - 1, y, yw, yh]
        } else if y > 0 {
            [x, y - 1, yw, yh]
        } else {
            [x, y, yw, yh]
        }
    }

    fn set_cell(&mut self, cell: u32, paint: bool) {
        if self.grid[cell as usize] == paint {
            return;
        }
        self.grid[cell as usize] = paint;
        match self.painted.binary_search(&cell) {
            Ok(i) if !paint => {
                self.painted.remove(i);
            }
            Err(i) if paint => self.painted.insert(i, cell),
            _ => {}
        }
    }

    /// The cell under a world point.
    fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.s.tri {
            return cell_at(x, y, self.w, self.h);
        }
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let row = (y / RH) as usize;
        if row >= self.h {
            return None;
        }
        let fy = y / RH - row as f32;
        let u = x * 2.0;
        let base = u as i64;
        for cx in [base, base - 1] {
            if cx < 0 || cx >= self.w as i64 {
                continue;
            }
            let up = (cx as usize + row).is_multiple_of(2);
            let half = if up { fy } else { 1.0 - fy };
            if (u - (cx as f32 + 1.0)).abs() <= half {
                return Some(row * self.w + cx as usize);
            }
        }
        None
    }

    /// Top-left of a triangle's bounding box, and whether it points up.
    fn tri_box(&self, i: usize) -> (f32, f32, bool) {
        let (x, y) = (i % self.w, i / self.w);
        (x as f32 / 2.0, y as f32 * RH, (x + y).is_multiple_of(2))
    }

    /// Fill a triangle shrunk by `f` about its centroid, with horizontal strips.
    fn fill_tri(&self, c: &mut Canvas, i: usize, f: f32, colour: u32) {
        let (x, y, up) = self.tri_box(i);
        let cy = y + if up { 2.0 } else { 1.0 } * RH / 3.0;
        let top = cy - f * if up { 2.0 } else { 1.0 } * RH / 3.0;
        let (hh, cx) = (f * RH, x + 0.5);
        for k in 0..STRIPS {
            let t = (k as f32 + 0.5) / STRIPS as f32;
            let wd = f * if up { t } else { 1.0 - t };
            c.rect(cx - wd / 2.0, top + k as f32 * hh / STRIPS as f32, wd, hh / STRIPS as f32 + 0.002, colour);
        }
    }

    /// Corners of a triangle shrunk by `f` about its centroid, and the centroid.
    fn tri_corners(&self, i: usize, f: f32) -> ([(f32, f32); 3], (f32, f32)) {
        let (x, y, up) = self.tri_box(i);
        let (yt, yb) = (y, y + RH);
        let pts = if up { [(x, yb), (x + 1.0, yb), (x + 0.5, yt)] } else { [(x, yt), (x + 1.0, yt), (x + 0.5, yb)] };
        let cen = (x + 0.5, y + if up { 2.0 } else { 1.0 } * RH / 3.0);
        (pts.map(|(px, py)| (cen.0 + (px - cen.0) * f, cen.1 + (py - cen.1) * f)), cen)
    }

    /// Whether the face on the ground is painted.
    fn down_painted(&self) -> bool {
        let f = self.ori[self.s.bottom[self.s.config(self.w, self.pos as usize)] as usize];
        self.faces >> f & 1 != 0
    }

    /// The disc or ring on the solid, with its count of painted faces.
    fn draw_marker(&self, v: &View, t: &Theme, c: &mut Canvas, cen: (f32, f32), r: f32, rolled: Option<Rolled>) {
        let (down_painted, count) = match rolled {
            Some(m) => (m.down, m.count),
            None => (self.down_painted(), self.faces.count_ones()),
        };
        if down_painted {
            c.disc(cen.0, cen.1, r, t.accent);
        } else {
            c.ring(cen.0, cen.1, r * 0.92, r * 0.16, t.ink_soft);
        }
        if v.scale >= TEXT_SCALE {
            let ink = if down_painted { t.cell } else { t.ink };
            c.num(cen.0, cen.1, r * 1.15, ink, count as u64);
        }
    }

    /// The solid's square part of the way from one cell to the next: it
    /// tips over the edge between them, lying across both on the way.
    fn roll_square(&self, v: &View, t: &Theme, c: &mut Canvas, m: Rolled, done: f32) {
        let (w, from, to) = (self.w, m.from as usize, m.to as usize);
        let (fx, fy, tx, ty) = ((from % w) as f32, (from / w) as f32, (to % w) as f32, (to / w) as f32);
        let flat = fy == ty;
        // Along the roll: the edge tipped over, and the way from it.
        let (a, b) = if flat { (fx, tx) } else { (fy, ty) };
        let (pivot, way) = (a.max(b), b - a);
        let across = if flat { fy } else { fx };
        let (sin, cos) = (done * std::f32::consts::FRAC_PI_2).sin_cos();
        let back = pivot + way * (INSET * sin - (1.0 - INSET) * cos);
        let front = pivot + way * ((1.0 - INSET) * sin - INSET * cos);
        let (lo, hi) = (back.min(front), back.max(front));
        let (c0, c1) = (across + INSET, across + 1.0 - INSET);
        let at = |along: f32, across: f32| if flat { (along, across) } else { (across, along) };
        let ((x0, y0), (x1, y1)) = (at(lo, c0), at(hi, c1));
        c.rect(x0, y0, x1 - x0, y1 - y0, t.given);
        let lw = 0.09;
        let e = lw / 2.0;
        c.line(x0 - e, y0, x1 + e, y0, lw, t.grid_bold);
        c.line(x0 - e, y1, x1 + e, y1, lw, t.grid_bold);
        c.line(x0, y0, x0, y1, lw, t.grid_bold);
        c.line(x1, y0, x1, y1, lw, t.grid_bold);
        // The edge between the two faces seen on the way.
        if lo + lw < pivot && pivot + lw < hi {
            let ((ax, ay), (bx, by)) = (at(pivot, c0), at(pivot, c1));
            c.line(ax, ay, bx, by, lw / 2.0, t.grid_bold);
        }
        let cen = at((lo + hi) / 2.0, across + 0.5);
        c.disc(cen.0, cen.1, 0.24, t.given);
        self.draw_marker(v, t, c, cen, 0.24, Some(m));
        if v.scale < TEXT_SCALE {
            c.ring(cen.0, cen.1, 7.0 / v.scale, 2.0 / v.scale, t.ink);
        }
    }

    /// Fill a convex polygon with horizontal strips.
    fn fill_convex(c: &mut Canvas, pts: &[(f32, f32)], colour: u32) {
        let top = pts.iter().fold(f32::MAX, |m, p| m.min(p.1));
        let step = (pts.iter().fold(f32::MIN, |m, p| m.max(p.1)) - top) / STRIPS as f32;
        for k in 0..STRIPS {
            let y = top + (k as f32 + 0.5) * step;
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for (i, &a) in pts.iter().enumerate() {
                let b = pts[(i + 1) % pts.len()];
                if (a.1 <= y) != (b.1 <= y) {
                    let x = a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1);
                    (lo, hi) = (lo.min(x), hi.max(x));
                }
            }
            if lo < hi {
                c.rect(lo, top + k as f32 * step, hi - lo, step + 0.002, colour);
            }
        }
    }

    /// The solid's triangle part of the way over the edge to the next one:
    /// the face it leaves shortens as the face it lands on grows.
    fn roll_tri(&self, v: &View, t: &Theme, c: &mut Canvas, m: Rolled, done: f32) {
        let (full_a, _) = self.tri_corners(m.from as usize, 1.0);
        let (full_b, _) = self.tri_corners(m.to as usize, 1.0);
        let (a, _) = self.tri_corners(m.from as usize, TRI_SIZE);
        let (b, _) = self.tri_corners(m.to as usize, TRI_SIZE);
        let same = |p: (f32, f32), q: (f32, f32)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3;
        let mix = |p: (f32, f32), q: (f32, f32), s: f32| (p.0 + (q.0 - p.0) * s, p.1 + (q.1 - p.1) * s);
        // The corner of each triangle away from the shared edge.
        let apex =
            |x: &[(f32, f32); 3], y: &[(f32, f32); 3]| (0..3).find(|&i| !y.iter().any(|&q| same(x[i], q))).unwrap_or(0);
        let (ia, ib) = (apex(&full_a, &full_b), apex(&full_b, &full_a));
        let edge = [(ia + 1) % 3, (ia + 2) % 3];
        let mid = mix(full_a[edge[0]], full_a[edge[1]], 0.5);
        let ridge = edge.map(|i| {
            let j = (0..3).find(|&j| same(full_a[i], full_b[j])).unwrap_or(0);
            mix(a[i], b[j], done)
        });
        let (sin, cos) = (done * std::f32::consts::FRAC_PI_2).sin_cos();
        let pts = [mix(mid, a[ia], cos), ridge[0], mix(mid, b[ib], sin), ridge[1]];
        Self::fill_convex(c, &pts, t.given);
        for k in 0..4 {
            let (p, q) = (pts[k], pts[(k + 1) % 4]);
            c.line(p.0, p.1, q.0, q.1, 0.07, t.grid_bold);
            c.disc(p.0, p.1, 0.035, t.grid_bold);
        }
        c.line(ridge[0].0, ridge[0].1, ridge[1].0, ridge[1].1, 0.035, t.grid_bold);
        let (_, from) = self.tri_corners(m.from as usize, 1.0);
        let (_, to) = self.tri_corners(m.to as usize, 1.0);
        let cen = mix(from, to, done);
        c.disc(cen.0, cen.1, 0.14, t.given);
        self.draw_marker(v, t, c, cen, 0.14, Some(m));
        if v.scale < TEXT_SCALE {
            c.ring(cen.0, cen.1, 7.0 / v.scale, 2.0 / v.scale, t.ink);
        }
    }

    /// The board with the last roll `done` of the way (1: at rest).
    fn paint(&self, v: &View, t: &Theme, c: &mut Canvas, done: f32) {
        // Zoomed out there is no motion.
        let m = self.rolled.filter(|_| done < 1.0 && v.stride() == 1);
        if self.s.tri { self.draw_tri(v, t, c, m, done) } else { self.draw_square(v, t, c, m, done) }
    }

    /// The painted cells to show: during a roll the cell it repaints keeps
    /// its old paint until the solid has landed.
    fn shown_paint(&self, m: Option<Rolled>) -> impl Iterator<Item = usize> + '_ {
        let changed = m.filter(|m| m.cell_was != self.grid[m.cell as usize]);
        let kept = self.painted.iter().copied().filter(move |&i| changed.is_none_or(|m| i != m.cell));
        kept.chain(changed.filter(|m| m.cell_was).map(|m| m.cell)).map(|i| i as usize)
    }

    fn draw_square(&self, v: &View, t: &Theme, c: &mut Canvas, m: Option<Rolled>, done: f32) {
        let (w, h) = (self.w, self.h);
        let (x0, y0, x1, y1, s) = v.cells(w, h);
        c.rect(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32, t.cell);
        let shown = |x: usize, y: usize| x + s > x0 && x < x1 && y + s > y0 && y < y1;
        for i in self.shown_paint(m) {
            let (x, y) = (i % w, i / w);
            if shown(x, y) {
                c.rect(x as f32, y as f32, s.min(w - x) as f32, s.min(h - y) as f32, t.accent);
            }
        }
        c.grid(v, t, w, h, 0, 0);
        if let Some(m) = m {
            let (from, to) = (m.from as usize, m.to as usize);
            if shown(from % w, from / w) || shown(to % w, to / w) {
                self.roll_square(v, t, c, m, done);
            }
            return;
        }
        let (x, y) = (self.pos as usize % w, self.pos as usize / w);
        if !shown(x, y) {
            return;
        }
        let (fx, fy) = (x as f32, y as f32);
        if s > 1 {
            c.rect(fx, fy, s.min(w - x) as f32, s.min(h - y) as f32, t.grid_bold);
            c.ring(fx + 0.5, fy + 0.5, 7.0 / v.scale, 2.0 / v.scale, t.ink);
            return;
        }
        let m = INSET;
        c.rect(fx + m, fy + m, 1.0 - 2.0 * m, 1.0 - 2.0 * m, t.given);
        let (a, b, lw) = (m, 1.0 - m, 0.09);
        let e = lw / 2.0;
        c.line(fx + a - e, fy + a, fx + b + e, fy + a, lw, t.grid_bold);
        c.line(fx + a - e, fy + b, fx + b + e, fy + b, lw, t.grid_bold);
        c.line(fx + a, fy + a, fx + a, fy + b, lw, t.grid_bold);
        c.line(fx + b, fy + a, fx + b, fy + b, lw, t.grid_bold);
        self.draw_marker(v, t, c, (fx + 0.5, fy + 0.5), 0.24, None);
        if v.scale < TEXT_SCALE {
            c.ring(fx + 0.5, fy + 0.5, 7.0 / v.scale, 2.0 / v.scale, t.ink);
        }
    }

    fn draw_tri(&self, v: &View, t: &Theme, c: &mut Canvas, m: Option<Rolled>, done: f32) {
        let (w, h) = (self.w, self.h);
        let (bw, bh) = ((w + 1) as f32 / 2.0, h as f32 * RH);
        let s = v.stride();
        let ry0 = ((v.y0 / RH).floor().max(0.0) as usize).min(h);
        let ry1 = ((v.y1 / RH).ceil().max(0.0) as usize).min(h);
        let cx0 = (((v.x0 * 2.0).floor() - 2.0).max(0.0) as usize).min(w);
        let cx1 = (((v.x1 * 2.0).ceil() + 1.0).max(0.0) as usize).min(w);
        let shown = |i: usize| {
            let (x, y) = (i % w, i / w);
            x + 1 >= cx0 && x <= cx1 && y + 1 >= ry0 && y <= ry1
        };
        if s > 1 {
            c.rect(0.0, 0.0, bw, bh, t.cell);
            let sz = (s as f32 / 2.0).max(1.0);
            for &i in &self.painted {
                let (x, y, _) = self.tri_box(i as usize);
                if shown(i as usize) {
                    c.rect(x, y, sz, sz, t.accent);
                }
            }
            if shown(self.pos as usize) {
                let (x, y, _) = self.tri_box(self.pos as usize);
                c.rect(x, y, sz, sz, t.grid_bold);
                c.ring(x + 0.5, y + 0.5, 7.0 / v.scale, 2.0 / v.scale, t.ink);
            }
            return;
        }
        // Cells: a rectangle under the inner part of the rows, strips for the end triangles.
        if ry0 < ry1 {
            c.rect(0.5, ry0 as f32 * RH, (w as f32 / 2.0 - 0.5).max(0.0), (ry1 - ry0) as f32 * RH, t.cell);
            for y in ry0..ry1 {
                if cx0 == 0 {
                    self.fill_tri(c, y * w, 1.0, t.cell);
                }
                if cx1 + 1 >= w {
                    self.fill_tri(c, y * w + w - 1, 1.0, t.cell);
                }
            }
        }
        for i in self.shown_paint(m) {
            if shown(i) {
                self.fill_tri(c, i, 1.0, t.accent);
            }
        }
        if v.scale >= 5.0 {
            let lw = 0.025;
            // Horizontal edges: under the triangles of row y with (x + y) odd.
            for y in ry0..=ry1 {
                let first = (cx0..cx1).find(|x| (x + y) % 2 == 1);
                let last = (cx0..cx1).rev().find(|x| (x + y) % 2 == 1);
                if let (Some(a), Some(b)) = (first, last) {
                    let yy = y as f32 * RH;
                    c.line(a as f32 / 2.0, yy, b as f32 / 2.0 + 1.0, yy, lw, t.grid_bold);
                }
            }
            for y in ry0..ry1 {
                let (yt, yb) = (y as f32 * RH, (y + 1) as f32 * RH);
                for x in cx0..=cx1.min(w) {
                    // The left edge of triangle x (or the right edge of the last one).
                    let up = (x + y).is_multiple_of(2);
                    let fx = x as f32 / 2.0;
                    if up {
                        c.line(fx, yb, fx + 0.5, yt, lw, t.grid_bold);
                    } else {
                        c.line(fx, yt, fx + 0.5, yb, lw, t.grid_bold);
                    }
                }
            }
        }
        if let Some(m) = m {
            if shown(m.from as usize) || shown(m.to as usize) {
                self.roll_tri(v, t, c, m, done);
            }
            return;
        }
        let i = self.pos as usize;
        if !shown(i) {
            return;
        }
        let f = TRI_SIZE;
        self.fill_tri(c, i, f, t.given);
        let (pts, cen) = self.tri_corners(i, f);
        for k in 0..3 {
            let (a, b) = (pts[k], pts[(k + 1) % 3]);
            c.line(a.0, a.1, b.0, b.1, 0.07, t.grid_bold);
        }
        for p in pts {
            c.disc(p.0, p.1, 0.035, t.grid_bold);
        }
        self.draw_marker(v, t, c, cen, 0.14, None);
        if v.scale < TEXT_SCALE {
            c.ring(cen.0, cen.1, 7.0 / v.scale, 2.0 / v.scale, t.ink);
        }
    }
}

impl Rules for CubeGame {
    type Move = CubeMove;

    fn size(&self) -> (f32, f32) {
        if self.s.tri { ((self.w + 1) as f32 / 2.0, self.h as f32 * RH) } else { (self.w as f32, self.h as f32) }
    }

    fn label(&self, mv: &CubeMove) -> Option<String> {
        let CubeMove::Roll { cell, .. } = *mv else { return None };
        Some(format!("roll to r{}c{}", cell as usize / self.w + 1, cell as usize % self.w + 1))
    }

    fn input(&mut self, input: &Input) -> Act<CubeMove> {
        match *input {
            Input::Down { x, y, button: Button::Left } => {
                let Some(i) = self.cell_at(x, y) else { return Act::None };
                match (0..self.s.dirs).find(|&d| self.s.step(self.w, self.h, self.pos as usize, d) == Some(i)) {
                    Some(d) => self.roll(d),
                    None => Act::None,
                }
            }
            Input::Key(k) => {
                let pos = self.pos as usize;
                let up_tri = self.s.config(self.w, pos) == 0;
                let d = match k {
                    key::LEFT => 0,
                    key::RIGHT => 1,
                    key::UP if !self.s.tri => 2,
                    key::DOWN if !self.s.tri => 3,
                    key::UP if !up_tri => 2,
                    key::DOWN if up_tri => 2,
                    _ => return Act::None,
                };
                self.roll(d)
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: CubeMove) -> CubeMove {
        match mv {
            CubeMove::Roll { pos, ori, faces, cell, paint, moves } => {
                let old = CubeMove::Roll {
                    pos: self.pos,
                    ori: self.ori,
                    faces: self.faces,
                    cell,
                    paint: self.grid[cell as usize],
                    moves: self.moves,
                };
                self.rolled = Some(Rolled {
                    from: self.pos,
                    to: pos,
                    cell,
                    cell_was: self.grid[cell as usize],
                    count: self.faces.count_ones(),
                    down: self.down_painted(),
                });
                self.pos = pos;
                self.ori = ori;
                self.faces = faces;
                self.moves = moves;
                self.set_cell(cell, paint);
                old
            }
            CubeMove::All { faces, painted } => {
                self.rolled = None;
                for &i in &self.painted {
                    self.grid[i as usize] = false;
                }
                for &i in &painted {
                    self.grid[i as usize] = true;
                }
                let old = CubeMove::All { faces: self.faces, painted: std::mem::replace(&mut self.painted, painted) };
                self.faces = faces;
                old
            }
        }
    }

    fn solved(&self) -> bool {
        self.faces == self.full()
    }

    fn solve_move(&self) -> CubeMove {
        CubeMove::All { faces: self.full(), painted: Vec::new() }
    }

    /// Within 64 cells a search; on a larger board all paint is first put down
    /// in one part of it, carried there a face at a time.
    fn solve_steps(&self) -> Option<Vec<CubeMove>> {
        let mut g = self.clone();
        let mut way = Vec::new();
        let (w, pos) = (self.w, self.pos as usize);
        let holds = |yard: [usize; 4], c: usize| {
            (yard[0]..yard[0] + yard[2]).contains(&(c % w)) && (yard[1]..yard[1] + yard[3]).contains(&(c / w))
        };
        let outside = |g: &CubeGame, yard| g.painted.iter().filter(|&&c| !holds(yard, c as usize)).count();
        let here = [pos].into_iter();
        // What paint the solid has goes down where it is.
        let middles: Vec<usize> =
            if g.faces != 0 { here.collect() } else { here.chain(g.painted.iter().map(|&c| c as usize)).collect() };
        let yard = middles.into_iter().map(|c| self.yard(c)).min_by_key(|&yard| outside(&g, yard))?;
        if g.faces != 0 && outside(&g, yard) > 0 {
            g.finish(yard, false, &mut way)?;
        }
        while outside(&g, yard) > 0 {
            let at = g.pos as usize;
            let far = |c: usize| (c % w).abs_diff(at % w) + (c / w).abs_diff(at / w);
            let next = g.painted.iter().map(|&c| c as usize).filter(|&c| !holds(yard, c)).min_by_key(|&c| far(c))?;
            g.trip([next % w, next / w, 1, 1], true, &mut way)?;
            g.trip(yard, false, &mut way)?;
        }
        if !holds(yard, g.pos as usize) {
            g.trip(yard, false, &mut way)?;
        }
        g.finish(yard, true, &mut way)?;
        Some(way)
    }

    fn status(&self) -> String {
        format!(
            "{} of {} faces painted, {} move{}.",
            self.faces.count_ones(),
            self.s.nf,
            self.moves,
            if self.moves == 1 { "" } else { "s" }
        )
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        self.paint(v, t, c, 1.0);
    }

    fn anim_ms(&self) -> u32 {
        if self.rolled.is_some() { ROLL_MS } else { 0 }
    }

    fn draw_anim(&self, v: &View, th: &Theme, c: &mut Canvas, t: f32) {
        self.paint(v, th, c, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capped_value_is_shown_and_boards_within_the_cap_are_unchanged() {
        crate::capped::check(
            "cube",
            // FNV-1a of boards made before the cap was part of normalizing.
            &[("w=4,h=4", 0xc63aa3e2d827fb88), ("w=5,h=3", 0x271eb773656c8f45)],
            // A text over the cap and what is shown for it.
            &[("w=2,h=2", "w=3,h=3")],
        );
    }

    fn identity() -> [u8; MAXF] {
        let mut id = [0u8; MAXF];
        for (i, o) in id.iter_mut().enumerate() {
            *o = i as u8;
        }
        id
    }

    /// Roll an orientation along a list of directions, starting in configuration `p`.
    fn walk(s: &Solid, mut p: usize, dirs: &[usize]) -> (usize, [u8; MAXF]) {
        let mut ori = identity();
        for &d in dirs {
            ori = s.roll(p, &ori, d);
            if s.tri {
                p ^= 1;
            }
        }
        (p, ori)
    }

    #[test]
    fn roll_tables() {
        for kind in 0..4 {
            let s = Solid::build(kind);
            assert_eq!(s.nf, [6, 4, 8, 20][kind]);
            for p in 0..if s.tri { 2 } else { 1 } {
                let back = if s.tri { [1, 0, 2, 0] } else { [1, 0, 3, 2] };
                for (d, &b) in back.iter().enumerate().take(s.dirs) {
                    assert_eq!(walk(&s, p, &[d, b]), (p, identity()), "solid {kind} config {p} dir {d}");
                }
            }
            let (list, _) = orientations(&s, 0);
            // Cube and icosahedron: every rotation (per configuration). The
            // octahedron keeps half its faces on upward triangles (12 of 24
            // rotations per configuration); the tetrahedron's orientation is
            // fixed by where it stands (4 per configuration).
            assert_eq!(list.len(), [24, 8, 24, 120][kind], "solid {kind}");
        }
        let cube = Solid::build(0);
        for d in 0..4 {
            assert_eq!(walk(&cube, 0, &[d; 4]), (0, identity()));
            assert_ne!(walk(&cube, 0, &[d]).1, identity());
            assert_ne!(walk(&cube, 0, &[d; 2]).1, identity());
        }
        // Around a square's corner: right, down, left, up turns the cube.
        assert_ne!(walk(&cube, 0, &[1, 3, 0, 2]).1, identity());
        // Rolling round a grid vertex of the triangle grid (six triangles)
        // turns the solid about one of its vertices, where `n` faces meet;
        // `n` circuits bring it back.
        for (kind, n) in [(1, 3), (2, 4), (3, 5)] {
            let s = Solid::build(kind);
            let circuit = [0, 0, 2, 1, 1, 2];
            let all: Vec<usize> = circuit.iter().cycle().take(6 * n).copied().collect();
            assert_eq!(walk(&s, 0, &all), (0, identity()), "solid {kind}");
            if n != 3 {
                assert_ne!(walk(&s, 0, &circuit).1, identity(), "solid {kind}");
            }
        }
    }

    fn generated(params: &str, seed: &str) -> (Vec<u8>, CubeGame) {
        let desc = crate::generate("cube", params, seed).unwrap();
        let g = parse(&desc).unwrap();
        (desc, g)
    }

    #[test]
    fn search_solution_plays_through_input() {
        for params in
            ["solid=cube,w=4,h=4", "solid=tetrahedron,w=4,h=4", "solid=octahedron,w=4,h=4", "solid=icosahedron,w=5,h=5"]
        {
            for seed in ["1", "2", "3"] {
                let (desc, g) = generated(params, seed);
                let path = search(&g.s, g.w, g.h, g.pos as usize, &g.grid, SEARCH_CAP).expect("solvable");
                let mut game = crate::load("cube", &desc).unwrap();
                let mut pos = g.pos as usize;
                for &d in &path {
                    let d = d as usize;
                    let k = match d {
                        0 => key::LEFT,
                        1 => key::RIGHT,
                        2 if !g.s.tri => key::UP,
                        3 => key::DOWN,
                        _ if g.s.config(g.w, pos) == 0 => key::DOWN,
                        _ => key::UP,
                    };
                    assert!(!game.solved());
                    assert!(game.input(&Input::Key(k)), "{params} {seed}");
                    pos = g.s.step(g.w, g.h, pos, d).unwrap();
                }
                assert!(game.solved(), "{params} {seed}: {}", game.status());
            }
        }
    }

    #[test]
    fn clicks_roll_onto_neighbours() {
        for params in ["solid=cube,w=6,h=6", "solid=octahedron,w=8,h=6"] {
            let (_, mut g) = generated(params, "c");
            for _ in 0..40 {
                let pos = g.pos as usize;
                let d = (0..g.s.dirs).find(|&d| g.s.step(g.w, g.h, pos, d).is_some()).unwrap();
                let nb = g.s.step(g.w, g.h, pos, d).unwrap();
                let (x, y) = if g.s.tri {
                    let (_, cen) = g.tri_corners(nb, 1.0);
                    cen
                } else {
                    ((nb % g.w) as f32 + 0.5, (nb / g.w) as f32 + 0.5)
                };
                assert_eq!(g.cell_at(x, y), Some(nb));
                let Act::Move(mv) = g.input(&Input::Down { x, y, button: Button::Left }) else { panic!("no roll") };
                g.apply(mv);
                assert_eq!(g.pos as usize, nb);
            }
        }
    }

    #[test]
    fn paint_is_conserved() {
        for params in ["solid=cube,w=5,h=5", "solid=icosahedron,w=6,h=6", "solid=tetrahedron,w=4,h=3"] {
            let (_, mut g) = generated(params, "p");
            let mut rng = Rng::new(3);
            let keys = [key::LEFT, key::RIGHT, key::UP, key::DOWN];
            let mut undo = Vec::new();
            for _ in 0..2000 {
                if let Act::Move(mv) = g.input(&Input::Key(keys[rng.below(4)])) {
                    undo.push(g.apply(mv));
                }
                let cells = g.grid.iter().filter(|b| **b).count();
                assert_eq!(cells, g.painted.len());
                assert_eq!(g.faces.count_ones() as usize + cells, g.s.nf, "{params}");
            }
            while let Some(mv) = undo.pop() {
                g.apply(mv);
            }
            assert_eq!((g.faces, g.moves, g.painted.len()), (0, 0, g.s.nf));
        }
    }

    #[test]
    fn faces_that_can_stand_on_cells() {
        // The octahedron's faces alternate like a chessboard: four of them only
        // ever stand on upward triangles. The others reach every face anywhere.
        for (kind, counts) in [(0, [6, 6]), (2, [4, 4]), (3, [20, 20])] {
            let s = Solid::build(kind);
            assert_eq!(bottom_sets(&s, 0).map(u32::count_ones), counts, "solid {kind}");
        }
        let s = Solid::build(1);
        let f = fixed_faces(&s, 9, 7, 30).expect("a tetrahedron's face is fixed by its cell");
        assert!((0..4).all(|k| f.contains(&k)));
        assert!(fixed_faces(&Solid::build(2), 9, 7, 30).is_none());
        // Large boards are not searched: their layouts still let every face
        // reach a painted cell of its own.
        for params in ["solid=tetrahedron,w=40,h=30", "solid=octahedron,w=40,h=30"] {
            for seed in ["a", "b", "c", "d"] {
                let (_, g) = generated(params, seed);
                let masks: Vec<u32> = g
                    .painted
                    .iter()
                    .map(|&c| match fixed_faces(&g.s, g.w, g.h, g.pos as usize) {
                        Some(f) => 1 << f[c as usize],
                        None => bottom_sets(&g.s, g.s.config(g.w, g.pos as usize))[g.s.config(g.w, c as usize)],
                    })
                    .collect();
                assert!(matchable(&masks), "{params} {seed}");
            }
        }
        assert!(!matchable(&[1, 1]));
        assert!(matchable(&[3, 1]));
    }

    #[test]
    fn layouts_are_valid() {
        for params in ["solid=cube,w=2,h=2", "solid=icosahedron,w=2,h=2", "solid=cube,w=20,h=15"] {
            for seed in ["a", "b"] {
                let (_, g) = generated(params, seed);
                assert!(g.w * g.h > g.s.nf);
                assert_eq!(g.painted.len(), g.s.nf);
                assert!(!g.grid[g.pos as usize]);
                if g.w * g.h <= SEARCH_AREA {
                    assert!(search(&g.s, g.w, g.h, g.pos as usize, &g.grid, SEARCH_CAP).is_some());
                }
            }
        }
    }

    #[test]
    fn rolls_are_animated() {
        let shot = |g: &dyn Game, t: Option<f32>, scale: f32| {
            let (w, h) = g.size();
            let (v, mut c) = (View { x0: 0.0, y0: 0.0, x1: w, y1: h, scale }, Canvas::default());
            match t {
                Some(t) => g.draw_anim(&v, &Theme::LIGHT, &mut c, t),
                None => g.draw(&v, &Theme::LIGHT, &mut c),
            }
            c.cmds
        };
        for params in ["solid=cube,w=4,h=4", "solid=octahedron,w=4,h=4"] {
            let mut game = crate::load("cube", &crate::generate("cube", params, "a").unwrap()).unwrap();
            assert_eq!(game.anim_ms(), 0);
            assert!(
                [key::LEFT, key::RIGHT, key::UP, key::DOWN].into_iter().any(|k| game.input(&Input::Key(k))),
                "{params}"
            );
            for undone in [false, true] {
                if undone {
                    assert!(game.undo());
                }
                assert_eq!(game.anim_ms(), ROLL_MS, "{params}");
                let rest = shot(&*game, None, 40.0);
                assert_ne!(shot(&*game, Some(0.5), 40.0), rest, "{params}");
                assert_eq!(shot(&*game, Some(1.0), 40.0), rest, "{params}");
                // Zoomed out there is no motion.
                assert_eq!(shot(&*game, Some(0.5), 1.0), shot(&*game, None, 1.0), "{params}");
            }
            assert!(game.solve());
            assert_eq!(game.anim_ms(), 0, "{params}");
        }
    }

    #[test]
    fn solve_rolls_on_from_here() {
        use crate::puzzles::rowshift::solve_after;
        let keys: Vec<Input> = [key::LEFT, key::UP, key::RIGHT, key::DOWN, key::RIGHT, key::RIGHT, key::DOWN]
            .iter()
            .cycle()
            .take(40)
            .map(|&k| Input::Key(k))
            .collect();
        for (params, most) in [
            ("solid=cube,w=4,h=4", 60),
            ("solid=tetrahedron,w=4,h=4", 40),
            ("solid=octahedron,w=4,h=4", 80),
            ("solid=icosahedron,w=5,h=5", 600),
            ("solid=cube,w=20,h=15", 400),
            ("solid=octahedron,w=30,h=20", 800),
            ("solid=cube,w=3,h=70", 700),
        ] {
            for seed in 0..10 {
                let desc = crate::generate("cube", params, &seed.to_string()).unwrap();
                for n in [0, 7, 40] {
                    let (entries, moves) = solve_after("cube", params, &desc, &keys[..n]);
                    assert!(entries == moves && (2..most).contains(&moves), "{params} {seed} {n}: {moves}");
                }
            }
        }
    }
}
