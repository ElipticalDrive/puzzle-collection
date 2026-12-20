//! Code Breaker: find a hidden row of coloured pegs from the answers to guesses.
//!
//! The description holds the code. Each guess is answered with the number of
//! pegs of the right colour in the right place and the number of further pegs
//! of a right colour in a wrong place (counted with multiplicity, so repeated
//! colours are matched one for one). The game is solved when a submitted row
//! equals the code; running out of guesses shows the code and leaves the game
//! unsolved (undo or restart to try again). Nothing here depends on the size
//! of a board, which is at most 12 pegs by 50 rows.

use crate::game::key;
use crate::{
    Act, Button, Canvas, Game, Input, PALETTE, ParamSpec, Params, Puzzle, Reader, Rng, Rules, Session, Theme, Tool,
    View, Writer,
};

pub struct CodeBreaker;

/// Dark ink for the digit on a palette disc; it sits on a colour in both themes.
const ON_COLOUR: u32 = 0x1B1C1F;

static SPEC: [ParamSpec; 5] = [
    ParamSpec::int("colours", "Colours", 2, 12, 6),
    ParamSpec::int("pegs", "Pegs", 2, 20, 4),
    ParamSpec::int("guesses", "Guesses", 4, 100, 10),
    ParamSpec::choice("dup", "Repeated colours", &["on", "off"], 0),
    ParamSpec::choice("blank", "Empty holes in a guess", &["off", "on"], 0),
];

impl Puzzle for CodeBreaker {
    fn id(&self) -> &'static str {
        "codebreaker"
    }
    fn name(&self) -> &'static str {
        "Code Breaker"
    }
    fn blurb(&self) -> &'static str {
        "Find the hidden row of coloured pegs from the answers to your guesses."
    }
    fn help(&self) -> &'static str {
        "Pick a colour in the toolbar (or press 1-9, 0, a, b, which also fills the next empty hole) and click holes \
         of the highlighted row; right-click or Backspace clears. Click a peg of an earlier row to copy it. \
         Fill the row and press Enter, or click Guess (the tool, or the box beside the row). Each answer shows a \
         filled dot per peg of the right colour in the right place and a ring per further right colour in the \
         wrong place. Without repeated colours the code has distinct colours (unless there are more pegs than \
         colours). The code is random: finding it within the guesses is not guaranteed."
    }
    fn params(&self) -> &'static [ParamSpec] {
        &SPEC
    }
    fn marks_mistakes(&self) -> bool {
        false
    }

    fn presets(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Classic, 6 colours", "colours=6,pegs=4,guesses=10,dup=on,blank=off"),
            ("Tiny, 4 colours", "colours=4,pegs=3,guesses=8,dup=on,blank=off"),
            ("Classic, no repeats", "colours=6,pegs=4,guesses=10,dup=off,blank=off"),
            ("Five pegs, 8 colours", "colours=8,pegs=5,guesses=12,dup=on,blank=off"),
            ("Hard, 10 colours", "colours=10,pegs=6,guesses=14,dup=on,blank=off"),
            ("Huge, 12 pegs", "colours=12,pegs=12,guesses=50,dup=on,blank=off"),
        ]
    }

    fn generate(&self, p: &Params, rng: &mut Rng) -> Result<Vec<u8>, String> {
        let (c, n, g) = (p.usize("colours"), p.usize("pegs"), p.usize("guesses"));
        let (dup, blank) = (p.get("dup") == 0, p.get("blank") == 1);
        let code = make_code(c, n, dup, rng);
        let mut out = Writer::new();
        out.var(c as u64);
        out.var(n as u64);
        out.var(g as u64);
        out.var(blank as u64);
        // A game number, so that small codespaces still tell seeds apart.
        out.var(rng.below(1 << 16) as u64);
        out.bytes(&code);
        Ok(out.0)
    }

    fn load(&self, desc: &[u8]) -> Result<Box<dyn Game>, String> {
        let mut r = Reader::new(desc);
        let c = r.range(2, 12)?;
        let n = r.range(2, 20)?;
        let g = r.range(4, 100)?;
        let blank = r.range(0, 1)? == 1;
        r.range(0, 1 << 16)?;
        let code = r.take(n)?.to_vec();
        if code.iter().any(|&k| k == 0 || k as usize > c) {
            return Err("puzzle description is corrupt".into());
        }
        let game =
            Breaker { c, n, g, blank, code, rows: Vec::new(), cur: vec![0; n], empties: n, wins: 0, tool: 0, last: 0 };
        Ok(Session::boxed(game))
    }
}

/// A random code of `n` colours (1..=c); distinct ones when `dup` is off and
/// there are enough colours for that.
fn make_code(c: usize, n: usize, dup: bool, rng: &mut Rng) -> Vec<u8> {
    if dup || n > c {
        (0..n).map(|_| rng.below(c) as u8 + 1).collect()
    } else {
        let mut pool: Vec<u8> = (1..=c as u8).collect();
        rng.shuffle(&mut pool);
        pool.truncate(n);
        pool
    }
}

/// The answer to `guess` against `code`: pegs right in colour and place, and
/// further pegs with a right colour in a wrong place. Zeros (empty holes) in
/// the guess count for nothing.
fn answer(code: &[u8], guess: &[u8]) -> (u8, u8) {
    let mut exact = 0u8;
    let (mut in_code, mut in_guess) = ([0u8; 13], [0u8; 13]);
    for (&a, &b) in code.iter().zip(guess) {
        if a == b {
            exact += 1;
        } else {
            in_code[a as usize] += 1;
            if b != 0 {
                in_guess[b as usize] += 1;
            }
        }
    }
    let colour = (1..13).map(|k| in_code[k].min(in_guess[k])).sum();
    (exact, colour)
}

#[derive(Clone)]
struct Row {
    guess: Vec<u8>,
    exact: u8,
    colour: u8,
}

struct Breaker {
    c: usize,
    n: usize,
    g: usize,
    blank: bool,
    code: Vec<u8>,
    rows: Vec<Row>,
    /// The row being composed, 0 for an empty hole.
    cur: Vec<u8>,
    empties: usize,
    /// Submitted rows equal to the code.
    wins: usize,
    /// Selected colour, or `c` for the Guess tool.
    tool: usize,
    /// The last colour selected, to return to after a guess.
    last: usize,
}

enum Move {
    Set(u8, u8),
    Submit,
    Unsubmit,
    Solve,
    Unsolve { cur: Vec<u8>, popped: Option<Row> },
}

enum Hit {
    Peg(usize, usize),
    Answer(usize),
}

impl Breaker {
    fn over(&self) -> bool {
        self.wins > 0 || self.rows.len() >= self.g
    }

    fn can_submit(&self) -> bool {
        !self.over() && if self.blank { self.empties < self.n } else { self.empties == 0 }
    }

    fn row(&self, guess: Vec<u8>) -> Row {
        let (exact, colour) = answer(&self.code, &guess);
        Row { guess, exact, colour }
    }

    fn push_row(&mut self, row: Row) {
        self.wins += (row.exact as usize == self.n) as usize;
        self.rows.push(row);
    }

    fn pop_row(&mut self) -> Option<Row> {
        let row = self.rows.pop()?;
        self.wins -= (row.exact as usize == self.n) as usize;
        Some(row)
    }

    fn set_cur(&mut self, cur: Vec<u8>) {
        self.empties = cur.iter().filter(|&&k| k == 0).count();
        self.cur = cur;
    }

    fn ax0(&self) -> f32 {
        self.n as f32 + 0.1
    }

    fn aw(&self) -> f32 {
        (self.n.div_ceil(2) as f32 * 0.5).max(1.6)
    }

    fn code_y(&self) -> f32 {
        self.g as f32 + 0.2
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let r = y as usize;
        if r >= self.g {
            return None;
        }
        if x < self.n as f32 {
            Some(Hit::Peg(r, x as usize))
        } else if x >= self.ax0() && x < self.ax0() + self.aw() {
            Some(Hit::Answer(r))
        } else {
            None
        }
    }

    /// Set a hole of the current row to the colour of the selected tool.
    fn set_hole(&self, i: usize, colour: u8) -> Act<Move> {
        if self.cur[i] == colour { Act::None } else { Act::Move(Move::Set(i as u8, colour)) }
    }

    fn submit(&mut self) -> Act<Move> {
        if !self.can_submit() {
            return Act::None;
        }
        self.tool = self.last;
        Act::Move(Move::Submit)
    }

    /// The tool for a typed character, as a colour index.
    fn key_colour(&self, k: u32) -> Option<usize> {
        let ch = char::from_u32(k)?.to_ascii_lowercase();
        let i = match ch {
            '1'..='9' => ch as usize - '1' as usize,
            '0' => 9,
            'a' => 10,
            'b' => 11,
            _ => return None,
        };
        (i < self.c).then_some(i)
    }
}

fn label(k: usize) -> &'static str {
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "a", "b"][k]
}

impl Rules for Breaker {
    type Move = Move;

    /// Its red says that the game is lost.
    fn is_mistake(&self, _: [f32; 4]) -> bool {
        false
    }

    fn size(&self) -> (f32, f32) {
        (self.ax0() + self.aw() + 0.1, self.code_y() + 1.1)
    }

    fn label(&self, mv: &Move) -> Option<String> {
        match *mv {
            Move::Set(i, 0) => Some(format!("hole {} cleared", i as usize + 1)),
            Move::Set(i, colour) => Some(format!("hole {} colour {colour}", i as usize + 1)),
            Move::Submit => Some(format!("guess {}", self.rows.len() + 1)),
            Move::Unsubmit | Move::Solve | Move::Unsolve { .. } => None,
        }
    }

    fn input(&mut self, input: &Input) -> Act<Move> {
        match *input {
            Input::Down { x, y, button } => {
                if self.over() || button == Button::Middle {
                    if let (false, Button::Left, Some(Hit::Peg(r, i))) = (self.over(), button, self.hit(x, y)) {
                        return self.copy_peg(r, i);
                    }
                    return Act::None;
                }
                let cur_row = self.rows.len();
                match (self.hit(x, y), button) {
                    (Some(Hit::Peg(r, i)), Button::Left) if r == cur_row => {
                        if self.tool >= self.c {
                            self.submit()
                        } else {
                            let colour = self.tool as u8 + 1;
                            self.set_hole(i, if self.cur[i] == colour { 0 } else { colour })
                        }
                    }
                    (Some(Hit::Peg(r, i)), Button::Right) if r == cur_row => self.set_hole(i, 0),
                    (Some(Hit::Peg(r, i)), Button::Left) => self.copy_peg(r, i),
                    (Some(Hit::Answer(r)), Button::Left) if r == cur_row => self.submit(),
                    _ => Act::None,
                }
            }
            Input::Key(k) if self.over() => {
                let _ = k;
                Act::None
            }
            Input::Key(k) => {
                if k == key::ENTER {
                    return self.submit();
                }
                if k == key::BACKSPACE {
                    return match self.cur.iter().rposition(|&v| v != 0) {
                        Some(i) => Act::Move(Move::Set(i as u8, 0)),
                        None => Act::None,
                    };
                }
                let Some(t) = self.key_colour(k) else { return Act::None };
                self.tool = t;
                self.last = t;
                match self.cur.iter().position(|&v| v == 0) {
                    Some(i) => Act::Move(Move::Set(i as u8, t as u8 + 1)),
                    None => Act::Redraw,
                }
            }
            _ => Act::None,
        }
    }

    fn apply(&mut self, mv: Move) -> Move {
        match mv {
            Move::Set(i, colour) => {
                let i = i as usize;
                let old = std::mem::replace(&mut self.cur[i], colour);
                self.empties = self.empties + (colour == 0) as usize - (old == 0) as usize;
                Move::Set(i as u8, old)
            }
            Move::Submit => {
                let cur = std::mem::replace(&mut self.cur, vec![0; self.n]);
                self.empties = self.n;
                let row = self.row(cur);
                self.push_row(row);
                Move::Unsubmit
            }
            Move::Unsubmit => {
                if let Some(row) = self.pop_row() {
                    self.set_cur(row.guess);
                }
                Move::Submit
            }
            Move::Solve => {
                let popped = if self.rows.len() >= self.g { self.pop_row() } else { None };
                let cur = std::mem::replace(&mut self.cur, vec![0; self.n]);
                self.empties = self.n;
                let row = self.row(self.code.clone());
                self.push_row(row);
                Move::Unsolve { cur, popped }
            }
            Move::Unsolve { cur, popped } => {
                self.pop_row();
                if let Some(row) = popped {
                    self.push_row(row);
                }
                self.set_cur(cur);
                Move::Solve
            }
        }
    }

    fn solved(&self) -> bool {
        self.wins > 0
    }

    fn solve_move(&self) -> Move {
        Move::Solve
    }

    /// Each hole that differs from the code, then the guess. With no guess
    /// left the last one is first taken back, to be put right.
    fn solve_steps(&self) -> Option<Vec<Move>> {
        let last = if self.over() { self.rows.last() } else { None };
        let row = last.map_or(&self.cur, |r| &r.guess);
        let wrong = self.code.iter().zip(row).enumerate().filter(|(_, (code, peg))| code != peg);
        let holes = wrong.map(|(i, (&code, _))| Move::Set(i as u8, code));
        Some(last.map(|_| Move::Unsubmit).into_iter().chain(holes).chain([Move::Submit]).collect())
    }

    fn status(&self) -> String {
        if self.wins > 0 {
            let n = self.rows.len();
            format!("Code cracked in {n} guess{}.", if n == 1 { "" } else { "es" })
        } else if self.over() {
            format!("Out of guesses ({}): the code is shown. Undo to try again.", self.g)
        } else {
            format!("Guess {} of {}.", self.rows.len() + 1, self.g)
        }
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools: Vec<Tool> =
            (0..self.c).map(|k| Tool { label: label(k).to_string(), color: Some(PALETTE[k]) }).collect();
        tools.push(Tool { label: "Guess".into(), color: None });
        tools
    }

    fn tool(&self) -> usize {
        self.tool
    }

    fn set_tool(&mut self, tool: usize) {
        self.tool = tool.min(self.c);
        if self.tool < self.c {
            self.last = self.tool;
        }
    }

    fn draw(&self, v: &View, t: &Theme, c: &mut Canvas) {
        let (w, h) = self.size();
        let text = v.scale >= 9.0;
        let over = self.over();
        let r0 = v.y0.floor().max(0.0) as usize;
        let r1 = (v.y1.ceil().max(0.0) as usize).min(self.g);
        let cur_row = self.rows.len();
        let peg = |c: &mut Canvas, x: f32, y: f32, k: u8, ring: u32| {
            if k == 0 {
                c.ring(x, y, 0.3, 0.05, ring);
            } else {
                c.disc(x, y, 0.36, PALETTE[k as usize - 1]);
                if text {
                    c.text(x, y, 0.4, ON_COLOUR, label(k as usize - 1));
                }
            }
        };
        for r in r0..r1 {
            let y = r as f32;
            let is_cur = r == cur_row && !over;
            c.rect(0.0, y, w, 1.0, if is_cur { t.accent_bg } else { t.cell });
            c.line(0.0, y + 1.0, w, y + 1.0, 0.0, t.grid);
            let (guess, ring) = match self.rows.get(r) {
                Some(row) => (&row.guess, t.ink_soft),
                None if is_cur => (&self.cur, t.accent),
                None => (&self.cur, t.grid),
            };
            for (i, &g) in guess.iter().enumerate() {
                let k = if r < cur_row || is_cur { g } else { 0 };
                peg(c, i as f32 + 0.5, y + 0.5, k, ring);
            }
            if let Some(row) = self.rows.get(r) {
                for m in 0..(row.exact + row.colour) as usize {
                    let (cx, cy) = (self.ax0() + 0.25 + (m / 2) as f32 * 0.5, y + 0.25 + (m % 2) as f32 * 0.5);
                    if m < row.exact as usize {
                        c.disc(cx, cy, 0.17, t.ink);
                    } else {
                        c.ring(cx, cy, 0.14, 0.06, t.ink);
                    }
                }
            } else if is_cur && self.can_submit() && text {
                c.text(self.ax0() + self.aw() / 2.0, y + 0.5, 0.4, t.accent, "Guess");
            }
        }
        let cy = self.code_y();
        if cy + 1.0 >= v.y0 && cy <= v.y1 {
            let bg = if self.wins > 0 {
                t.good_bg
            } else if over {
                t.err_bg
            } else {
                t.given
            };
            c.rect(0.0, cy, w, 1.0, bg);
            for (i, &code) in self.code.iter().enumerate().take(self.n) {
                let (x, y) = (i as f32 + 0.5, cy + 0.5);
                if over {
                    peg(c, x, y, code, t.ink_soft);
                } else {
                    c.ring(x, y, 0.3, 0.05, t.ink_soft);
                    if text {
                        c.text(x, y, 0.5, t.ink_soft, "?");
                    }
                }
            }
        }
        c.line(0.0, 0.0, w, 0.0, 0.07, t.grid_bold);
        c.line(0.0, self.g as f32, w, self.g as f32, 0.07, t.grid_bold);
        c.line(0.0, h, w, h, 0.07, t.grid_bold);
        c.line(0.0, 0.0, 0.0, h, 0.07, t.grid_bold);
        c.line(w, 0.0, w, h, 0.07, t.grid_bold);
    }
}

impl Breaker {
    /// Copy a peg of a submitted row to the same hole of the current row.
    fn copy_peg(&self, r: usize, i: usize) -> Act<Move> {
        match self.rows.get(r) {
            Some(row) => self.set_hole(i, row.guess[i]),
            None => Act::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Params;

    fn game(params: &str, seed: &str) -> (Box<dyn Game>, Vec<u8>, usize) {
        let p = Params::parse(&SPEC, params).unwrap();
        let desc = CodeBreaker.generate(&p, &mut Rng::from_text(seed)).unwrap();
        let n = p.usize("pegs");
        let code = desc[desc.len() - n..].to_vec();
        (crate::load("codebreaker", &desc).unwrap(), code, n)
    }

    fn key_of(k: u8) -> u32 {
        label(k as usize - 1).chars().next().unwrap() as u32
    }

    fn type_row(g: &mut Box<dyn Game>, row: &[u8]) {
        for &k in row {
            assert!(g.input(&Input::Key(key_of(k))));
        }
        assert!(g.input(&Input::Key(key::ENTER)));
    }

    #[test]
    fn answers_with_repeated_colours() {
        assert_eq!(answer(&[1, 1, 2, 2], &[1, 2, 1, 2]), (2, 2));
        assert_eq!(answer(&[1, 1, 2, 2], &[1, 1, 1, 1]), (2, 0));
        assert_eq!(answer(&[1, 1, 2, 2], &[2, 2, 1, 1]), (0, 4));
        assert_eq!(answer(&[1, 2, 3, 4], &[4, 3, 2, 1]), (0, 4));
        assert_eq!(answer(&[1, 2, 3, 3], &[3, 3, 3, 1]), (1, 2));
        assert_eq!(answer(&[1, 1, 2, 3], &[0, 1, 0, 1]), (1, 1));
    }

    #[test]
    fn typing_the_code_wins() {
        let (mut g, code, _) = game("colours=6,pegs=4,guesses=10,dup=on,blank=off", "w");
        assert!(!g.solved());
        type_row(&mut g, &code);
        assert!(g.solved());
        assert!(g.status().contains("cracked"));
        assert!(g.undo());
        assert!(!g.solved());
    }

    #[test]
    fn running_out_of_guesses_does_not_win() {
        let (mut g, code, _) = game("colours=6,pegs=4,guesses=5,dup=on,blank=off", "lose");
        let mut wrong = code.clone();
        wrong[0] = wrong[0] % 6 + 1;
        for i in 0..5 {
            assert_eq!(g.status(), format!("Guess {} of 5.", i + 1));
            type_row(&mut g, &wrong);
        }
        assert!(!g.solved());
        assert!(g.status().contains("Out of guesses"));
        assert!(!g.input(&Input::Key(key::ENTER)));
        assert!(g.solve() && g.solved());
        // The last guess was taken back, its wrong hole filled, and made again.
        for _ in 0..3 {
            assert!(g.undo() && !g.solved());
        }
        assert!(g.status().contains("Out of guesses"));
    }

    #[test]
    fn clicks_place_clear_and_copy() {
        let (mut g, _code, _) = game("colours=6,pegs=4,guesses=10,dup=on,blank=off", "clicks");
        let click = |g: &mut Box<dyn Game>, x: f32, y: f32, b: Button| {
            let changed = g.input(&Input::Down { x, y, button: b });
            g.input(&Input::Up { x, y, button: b });
            changed
        };
        g.set_tool(2);
        assert!(click(&mut g, 1.5, 0.5, Button::Left));
        assert!(click(&mut g, 1.5, 0.5, Button::Left), "same colour again clears");
        assert!(click(&mut g, 1.5, 0.5, Button::Left));
        assert!(click(&mut g, 1.5, 0.5, Button::Right));
        assert!(!click(&mut g, 1.5, 0.5, Button::Right));
        assert!(!click(&mut g, 1.5, 3.5, Button::Left), "future row");
        // Complete a row with keys, then copy its first peg into the next row.
        type_row(&mut g, &[3, 1, 1, 2]);
        assert!(click(&mut g, 0.5, 0.5, Button::Left));
        g.set_tool(6); // the Guess tool: submits once the row is complete
        assert!(!click(&mut g, 0.5, 1.5, Button::Left));
        g.set_tool(0);
        for i in 1..4 {
            assert!(click(&mut g, i as f32 + 0.5, 1.5, Button::Left));
        }
        assert!(g.input(&Input::Key(key::BACKSPACE)));
        assert!(!g.input(&Input::Key(key::ENTER)));
        assert!(g.undo());
        assert!(click(&mut g, 4.5, 1.5, Button::Left), "answer box submits a full row");
        assert_eq!(g.status(), "Guess 3 of 10.");
    }

    #[test]
    fn codes_without_repeats_are_distinct() {
        for seed in 0..60 {
            let (_, code, n) = game("colours=6,pegs=4,guesses=10,dup=off,blank=off", &seed.to_string());
            let mut s = code.clone();
            s.sort();
            s.dedup();
            assert_eq!(s.len(), n, "{code:?}");
        }
        let (_, code, _) = game("colours=12,pegs=12,guesses=50,dup=off,blank=off", "all");
        let mut s = code.clone();
        s.sort();
        s.dedup();
        assert_eq!(s.len(), 12);
    }

    #[test]
    fn blank_guesses_need_a_peg_and_score_only_pegs() {
        let (mut g, code, _) = game("colours=6,pegs=4,guesses=10,dup=on,blank=on", "blank");
        assert!(!g.input(&Input::Key(key::ENTER)));
        assert!(g.input(&Input::Key(key_of(code[0]))));
        assert!(g.input(&Input::Key(key::ENTER)));
        assert!(!g.solved());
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
    fn solving_is_a_step_for_each_wrong_hole_and_the_guess() {
        let params = "colours=6,pegs=4,guesses=5,dup=on,blank=off";
        let desc = crate::generate("codebreaker", params, "steps").unwrap();
        let code = &desc[desc.len() - 4..];
        let mut play = crate::Play::new("codebreaker", params, "steps", &desc).unwrap();
        let off = |k: u8| k % 6 + 1;
        let wrong = [code[0], off(code[1]), code[2], off(code[3])];
        let mut guess = |row: &[u8], enter: bool| {
            for &k in row {
                assert!(play.input(&Input::Key(key_of(k))));
            }
            assert!(!enter || play.input(&Input::Key(key::ENTER)));
        };
        // A guess made, then one hole right, one wrong and two empty.
        guess(&wrong, true);
        guess(&wrong[..2], false);
        solve_takes(&mut play, &desc, 3 + 1);
        // Out of guesses: the last one is taken back first.
        for _ in 0..2 {
            assert!(play.input(&Input::Key(key::BACKSPACE)));
        }
        for _ in 0..4 {
            for k in wrong {
                assert!(play.input(&Input::Key(key_of(k))));
            }
            assert!(play.input(&Input::Key(key::ENTER)));
        }
        assert!(play.game().status().starts_with("Out of guesses"));
        solve_takes(&mut play, &desc, 1 + 2 + 1);
    }
}
