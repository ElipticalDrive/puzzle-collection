//! The shape of a game's undo history: a tree of entries, each of which undo
//! takes back as one. The moves themselves are kept by [`crate::Session`],
//! beside the nodes and under the same numbers.
//!
//! The start of the game is the root, and the node the game is at is `head`.
//! The children of a node are in the order they were last left in, the latest
//! first: redo goes to the first. So every node on the way from the root to
//! the head is the first child of its parent.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// The most nodes kept. Above it the oldest leaves off the current path go,
/// down to 7/8 of it. Never change this or [`MOVES`]: a saved game names nodes
/// by number, and is replayed.
pub const NODES: usize = 50_000;
/// The most moves kept in all nodes together, as above: a node of a drag or of
/// a solve can hold very many.
pub const MOVES: usize = 4_000_000;

/// The start of the game.
pub const ROOT: u32 = 0;
/// No node.
pub const NONE: u32 = u32::MAX;

/// The most characters a move's row has in the menu.
pub const LABEL: usize = 32;

/// A move's words and how many moves of its stroke follow it, in at most
/// [`LABEL`] characters. What fits is left as it is. Else, one after another
/// until it does: "and 12 more" becomes "+12"; a count from 10000 on is given
/// in thousands ("+12k") or millions; the second of a pair of cells keeps only
/// the column or row that differs, then goes; "at" goes; the count goes; the
/// end is cut off behind an ellipsis. No other word changes.
pub fn fit(text: &str, more: u64) -> String {
    let fits = |s: &str| s.chars().count() <= LABEL;
    let full = if more == 0 { text.to_string() } else { format!("{text} and {more} more") };
    if fits(&full) {
        return full;
    }
    let tail = if more == 0 { String::new() } else { format!(" +{more}") };
    let brief = match more {
        0..10_000 => tail.clone(),
        10_000..1_000_000 => format!(" +{}k", more / 1000),
        _ => format!(" +{}M", more / 1_000_000),
    };
    let fits_with = |head: &str, count: &str| fits(&format!("{head}{count}"));
    let mut head = text.to_string();
    if !fits_with(&head, &brief)
        && let Some((joint, second, end)) = second_cell(&head)
    {
        let (first_row, first_col) = cell_before(&head[..joint]);
        let (row, col) = cell_before(&head[..end]);
        let part = if row == first_row {
            Some(format!("c{col}"))
        } else if col == first_col {
            Some(format!("r{row}"))
        } else {
            None
        };
        let short = part.map(|p| format!("{}{p}{}", &head[..second], &head[end..]));
        head = match short {
            Some(short) if fits_with(&short, &brief) => short,
            _ => format!("{}{}", &head[..joint], &head[end..]),
        };
    }
    if !fits_with(&head, &brief) {
        head = head.replacen(" at ", " ", 1);
    }
    if fits_with(&head, &tail) {
        head + &tail
    } else if fits_with(&head, &brief) {
        head + &brief
    } else if fits(&head) {
        head
    } else {
        head.chars().take(LABEL - 1 - brief.len()).collect::<String>() + "…" + &brief
    }
}

/// The length of the cell ("r3c14") that `text` starts with.
fn cell_at_start(text: &str) -> Option<usize> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let row = digits(text.strip_prefix('r')?);
    let col = digits(text.get(1 + row..)?.strip_prefix('c')?);
    (row > 0 && col > 0).then_some(2 + row + col)
}

/// Row and column of the cell that `text` ends with.
fn cell_before(text: &str) -> (&str, &str) {
    text.rfind('r').and_then(|r| text[r + 1..].split_once('c')).unwrap_or_default()
}

/// Of the first pair of cells ("r1c1-r1c5", "r1c1 to r2c2"): where the joint
/// begins, where the second cell does and where it ends.
fn second_cell(text: &str) -> Option<(usize, usize, usize)> {
    text.match_indices('r').find_map(|(at, _)| {
        let joint = at + cell_at_start(&text[at..])?;
        let rest = &text[joint..];
        let link = ["-", " to "].into_iter().find(|&link| rest.starts_with(link))?;
        let second = joint + link.len();
        Some((joint, second, second + cell_at_start(&text[second..])?))
    })
}

/// What an entry was.
pub enum Entry {
    Start,
    /// A player's move, with what the puzzle says of it.
    Move(Option<Box<str>>),
    /// Step `.0` of the `.1` a solve took.
    Solve(u32, u32),
}

struct Node {
    entry: Entry,
    parent: u32,
    /// The child last left, and through it the others.
    child: u32,
    /// The siblings left just after this one and just before it.
    later: u32,
    earlier: u32,
    /// Entries from the start to here.
    depth: u32,
    /// Counts up from node to node; numbers are used again, this is not.
    born: u64,
    moves: usize,
    /// Undone together with its parent.
    joined: bool,
}

/// A node as the tree is drawn: one a row, the start at the top, and every
/// node below its parent. The longest way on from a fork stays in its lane;
/// the other branches come before it, each in the next lane to the right. So
/// all lanes left of a node pass by it, and there are never more than log2 of
/// the number of nodes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Row {
    pub node: u32,
    pub lane: u32,
    /// Bit `k`: where lane `k` passes by this row, it is on the current path.
    pub passing: u32,
    /// [`Row::HEAD`] and the others.
    pub flags: u32,
}

impl Row {
    /// The game is here.
    pub const HEAD: u32 = 1;
    /// On the way from the start to here.
    pub const PATH: u32 = 2;
    /// The first of its lane: its parent is in the lane to the left.
    pub const FORKED: u32 = 4;
    /// Something comes after it.
    pub const PARENT: u32 = 8;
}

pub struct Tree {
    /// `None`: a number to be used again.
    nodes: Vec<Option<Node>>,
    free: Vec<u32>,
    head: u32,
    born: u64,
    /// The nodes and moves kept, the most there may be, and where to look next.
    kept: [usize; 2],
    most: [usize; 2],
    look: [usize; 2],
}

impl Default for Tree {
    fn default() -> Self {
        Tree::new(NODES, MOVES)
    }
}

impl Tree {
    pub fn new(nodes: usize, moves: usize) -> Tree {
        let most = [nodes, moves];
        let start = Node {
            entry: Entry::Start,
            parent: NONE,
            child: NONE,
            later: NONE,
            earlier: NONE,
            depth: 0,
            born: 0,
            moves: 0,
            joined: false,
        };
        Tree { nodes: vec![Some(start)], free: Vec::new(), head: ROOT, born: 0, kept: [1, 0], most, look: most }
    }

    fn node(&self, n: u32) -> &Node {
        self.nodes[n as usize].as_ref().expect("a node that is kept")
    }

    fn node_mut(&mut self, n: u32) -> &mut Node {
        self.nodes[n as usize].as_mut().expect("a node that is kept")
    }

    pub fn head(&self) -> u32 {
        self.head
    }

    pub fn has(&self, n: u32) -> bool {
        self.nodes.get(n as usize).is_some_and(Option::is_some)
    }

    /// `NONE` for the start.
    pub fn parent(&self, n: u32) -> u32 {
        self.node(n).parent
    }

    /// Where redo goes from `n`; `NONE` if nothing comes after it.
    pub fn next(&self, n: u32) -> u32 {
        self.node(n).child
    }

    pub fn joined(&self, n: u32) -> bool {
        self.node(n).joined
    }

    /// A new node after the head, which becomes the head. Returns its number:
    /// one used before, or the next.
    pub fn add(&mut self, entry: Entry, joined: bool, moves: usize) -> u32 {
        self.born += 1;
        self.kept[0] += 1;
        self.kept[1] += moves;
        let parent = self.head;
        let node = Node {
            entry,
            parent,
            child: NONE,
            later: NONE,
            earlier: NONE,
            depth: self.node(parent).depth + 1,
            born: self.born,
            moves,
            joined,
        };
        let n = match self.free.pop() {
            Some(n) => {
                self.nodes[n as usize] = Some(node);
                n
            }
            None => {
                self.nodes.push(Some(node));
                self.nodes.len() as u32 - 1
            }
        };
        self.link(n);
        self.head = n;
        n
    }

    /// The head holds one move more.
    pub fn grow(&mut self) {
        self.kept[1] += 1;
        let head = self.head;
        self.node_mut(head).moves += 1;
    }

    /// The game went to the parent of the head.
    pub fn up(&mut self) {
        self.head = self.parent(self.head);
    }

    /// The game went to `n`, a child of the head.
    pub fn down(&mut self, n: u32) {
        debug_assert_eq!(self.parent(n), self.head);
        if self.next(self.head) != n {
            self.unlink(n);
            self.link(n);
        }
        self.head = n;
    }

    /// Make `n` the first child of its parent.
    fn link(&mut self, n: u32) {
        let parent = self.parent(n);
        let first = std::mem::replace(&mut self.node_mut(parent).child, n);
        if first != NONE {
            self.node_mut(first).later = n;
        }
        let node = self.node_mut(n);
        (node.later, node.earlier) = (NONE, first);
    }

    fn unlink(&mut self, n: u32) {
        let &Node { parent, later, earlier, .. } = self.node(n);
        if later == NONE {
            self.node_mut(parent).child = earlier;
        } else {
            self.node_mut(later).earlier = earlier;
        }
        if earlier != NONE {
            self.node_mut(earlier).later = later;
        }
    }

    /// The way from the head to `to`: how many nodes up, then which ones down,
    /// the last first.
    pub fn way(&self, to: u32) -> (usize, Vec<u32>) {
        let (mut a, mut b, mut up, mut down) = (self.head, to, 0, Vec::new());
        while a != b {
            if self.node(a).depth >= self.node(b).depth {
                a = self.parent(a);
                up += 1;
            } else {
                down.push(b);
                b = self.parent(b);
            }
        }
        (up, down)
    }

    /// For every number, whether its node is on the way from the start to the head.
    fn path(&self) -> Vec<bool> {
        let mut on = vec![false; self.nodes.len()];
        let mut n = self.head;
        while n != NONE {
            on[n as usize] = true;
            n = self.parent(n);
        }
        on
    }

    fn over(&self, share: usize) -> bool {
        (0..2).any(|k| self.kept[k] > self.most[k] / 8 * share)
    }

    /// If there is too much, drop the oldest leaves that are not on the current
    /// path, and return their numbers. Looks only once there is an eighth more
    /// than it left the last time, so that its cost is shared by many moves.
    pub fn trim(&mut self) -> Vec<u32> {
        let mut dropped = Vec::new();
        if (0..2).all(|k| self.kept[k] <= self.look[k]) {
            return dropped;
        }
        let path = self.path();
        let leaf = |t: &Tree, n: u32| (t.next(n) == NONE && !path[n as usize]).then(|| Reverse((t.node(n).born, n)));
        let mut leaves: BinaryHeap<_> =
            (0..self.nodes.len() as u32).filter(|&n| self.has(n)).filter_map(|n| leaf(self, n)).collect();
        while self.over(7)
            && let Some(Reverse((_, n))) = leaves.pop()
        {
            let parent = self.parent(n);
            self.unlink(n);
            self.kept[0] -= 1;
            self.kept[1] -= self.node(n).moves;
            self.nodes[n as usize] = None;
            self.free.push(n);
            dropped.push(n);
            leaves.extend(leaf(self, parent));
        }
        // The path alone may be longer than the cap.
        self.look = std::array::from_fn(|k| self.most[k].max(self.kept[k] + self.most[k] / 8));
        dropped
    }

    /// What `n` says in the menu.
    pub fn label(&self, n: u32) -> String {
        let node = self.node(n);
        match &node.entry {
            Entry::Start => "Start".into(),
            Entry::Move(None) => format!("Move {}", node.depth),
            Entry::Move(Some(text)) => fit(text, node.moves.saturating_sub(1) as u64),
            Entry::Solve(_, 1) => "Solve".into(),
            Entry::Solve(step, of) => format!("Solve, {step} of {of}"),
        }
    }

    /// The whole tree, to draw.
    pub fn rows(&self) -> Vec<Row> {
        let path = self.path();
        // Parents before their children.
        let mut order: Vec<u32> = (0..self.nodes.len() as u32).filter(|&n| self.has(n)).collect();
        order.sort_unstable_by_key(|&n| self.node(n).born);
        let mut size = vec![1u32; self.nodes.len()];
        for &n in order[1..].iter().rev() {
            size[self.parent(n) as usize] += size[n as usize];
        }
        let mut rows = Vec::with_capacity(order.len());
        let mut todo = vec![Row { node: ROOT, lane: 0, passing: 0, flags: 0 }];
        let mut children = Vec::new();
        while let Some(mut row) = todo.pop() {
            let mut child = self.next(row.node);
            while child != NONE {
                children.push(child);
                child = self.node(child).earlier;
            }
            let flag = |on: bool, flag: u32| if on { flag } else { 0 };
            row.flags |= flag(row.node == self.head, Row::HEAD)
                | flag(path[row.node as usize], Row::PATH)
                | flag(!children.is_empty(), Row::PARENT);
            rows.push(row);
            // The largest last, the others by age; they are taken from the end.
            let largest = children.iter().copied().max_by_key(|&n| (size[n as usize], self.node(n).born));
            children.sort_unstable_by_key(|&n| (Some(n) != largest, Reverse(self.node(n).born)));
            let mut on_path = 0;
            for n in children.drain(..) {
                if Some(n) == largest {
                    todo.push(Row { node: n, flags: 0, ..row });
                } else {
                    let passing = row.passing | on_path << row.lane;
                    todo.push(Row { node: n, lane: row.lane + 1, passing, flags: Row::FORKED });
                }
                on_path |= path[n as usize] as u32;
            }
        }
        rows
    }
}
