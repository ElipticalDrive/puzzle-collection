//! Every form the labels of each puzzle's moves take, shared by `label_fit.rs`
//! (each form at the largest numbers fits a row) and `all_puzzles.rs` (random
//! play shows no form that is not listed here).

/// By puzzle, forms apart by " | ", with words to choose from in braces. No
/// side is above 3000, so A, its neighbour B in the row, C in the column and D
/// across have four digits each way. Numbers are the largest the parameters allow.
const FORMS: &str = "
akari: A {lamp,dot,cleared}
aquarium: {fill,drain} to A | drain A | {dry from,unmark} A
arrowpath: A to D | A to B | cut A-{B,D} | 4500000 links cut
battleships: A {ship,water,cleared}
beamsums: A {left,right,up,down,cleared} | A {not,maybe} {left,right,up,down}
binairo: A colour 2 | A cleared
boxpusher: walk to A | {step,push} {left,up,right,down}
bridges: {no bridge,bridge} A-{B,C} | bridge A-{B,C} x4
calcudoku: r30c30 = 30 | r30c30 cleared
codebreaker: hole 20 cleared | hole 20 colour 12 | guess 100
cube: roll to A
dominosa: {remove,domino,cross,uncross} {r200c202,r201c201}-r201c202
fillomino: A = 9000000 | A cleared
fivecells: A-{B,C} {wall,open,cleared}
flood: fill colour 10
futoshiki: r50c50 = 50 | r50c50 cleared
galaxies: {wall,no wall} A-{B,C}
gems: roll {up-left,up,up-right,left,right,down-left,down,down-right}
grouptable: r26c26 = z | r26c26 cleared
hanoi: peg 10 to 10
haunted: A {ghost,vampire,zombie,cleared}
heyawake: A {black,dot,cleared}
hitori: A {black,circled,plain}
kakurasu: A {shaded,marked clear,cleared}
kakuro: A = 9 | A cleared
killer: r64c64 = 64 | r64c64 cleared | r64c64 note 64 | r64c64 notes
knightstour: knight to A | step back
kurodoko: A {black,dot,cleared}
lights: A pressed
lits: A {shaded,dot,cleared}
longestrun: A {purple,yellow,cleared}
magnets: A {+,-,blank,cleared}
map: A colour 64 | A cleared | 4500000 regions {painted,cleared}
masyu: {line,cross,clear} A-{B,C} | 9999999 {lines drawn,crosses,edges cleared}
mines: A {opened,flagged,unflagged} | 9000000 cells opened
mosaic: A {black,white,cleared}
nearestcorner: {line,cross,clear} A-{B,C} | 9999999 {lines drawn,crosses,edges cleared}
nonogram: A {filled,marked empty,cleared}
norinori: A {shaded,dot,cleared}
numberlink: path 2000000: 1 cell | path 999999: 4000000 {cells,erased} | path 2000000 {redrawn,joined}
numberpath: A = 4000000 | A cleared
nurikabe: A {shaded,dot,cleared}
pegs: A jumps {right,left,down,up}
pipes: A turned {right,left}
raydeduction: check: ray {top,bottom,left,right} 1000 | ray {top,bottom,left,right} 1000 {fired,taken back} | marks checked: {right,wrong} | A {ball,locked,cleared}
ripple: A = 9 | A cleared
rowshift: row 2000 {left,right} 1999 | column 2000 {up,down} 1999
samegame: 1000000 from column 1000 | 1000000 from columns 999-1000
shikaku: 2000x2000 at A | 2000x2000 at A removed
sidelengths: 300x300 at A | 300x300 at A removed
skyscrapers: r30c30 = 30 | r30c30 cleared
slants: A {\\,/,cleared}
slidepipes: row 1000 {left,right} 999 | column 1000 {up,down} 999
sliding: 999 tiles {left,right,up,down} | tile 999999 {left,right,up,down}
slidingblocks: A to D | A to B
slither: {line,cross,clear} {above,below,left of,right of} A | 9999999 {lines drawn,crosses,edges cleared}
starbattle: A {star,dot,cleared}
sudoku: r64c64 = 64 | r64c64 cleared | r64c64 note 64
suguru: A = 9 | A cleared
tapa: A {shaded,dot,cleared}
tents: A {tent,grass,cleared}
thermometers: A marks cleared | A empty above 2999 | A filled to 3000
tracks: {track,cross,clear} A-{B,C} | A {has track,no track,cleared} | 9999999 edges changed
tubesort: tube 9999 to 9999
twiddle: A turned {right,left}
untangle: point 200000 {left,right,up,down,up-left,up-right,down-left,down-right}
yajilin: {line,cross,clear} A-{B,C} | A {shaded,dot,cleared} | 9999999 edges changed
";

/// Every puzzle's id with its forms, the braces written out.
pub fn forms() -> Vec<(&'static str, Vec<String>)> {
    FORMS
        .trim()
        .lines()
        .map(|line| {
            let (id, forms) = line.split_once(": ").unwrap();
            (id, forms.split(" | ").flat_map(expand).collect())
        })
        .collect()
}

fn expand(form: &str) -> Vec<String> {
    let Some((before, rest)) = form.split_once('{') else { return vec![form.to_string()] };
    let (words, after) = rest.split_once('}').unwrap();
    words.split(',').flat_map(|word| expand(&format!("{before}{word}{after}"))).collect()
}

/// A label or a listed form with what varies taken out: the moves a stroke
/// adds, every cell, number and letter written in.
pub fn shape(label: &str) -> String {
    // "and 7 more", or "+7" where that was too long.
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let label = match label.strip_suffix(" more").and_then(|l| l.rsplit_once(" and ")) {
        Some((first, _)) => first,
        None => label.rsplit_once(" +").filter(|(_, n)| all_digits(n)).map_or(label, |(first, _)| first),
    };
    let is_cell = |p: &str| {
        matches!(p, "A" | "B" | "C" | "D")
            || p.strip_prefix('r').and_then(|p| p.split_once('c')).is_some_and(|(r, c)| all_digits(r) && all_digits(c))
    };
    let mut previous = "";
    let words: Vec<String> = label
        .split(' ')
        .map(|word| {
            let letter = previous == "=" && word.len() == 1 && word.bytes().all(|b| b.is_ascii_lowercase());
            previous = word;
            if letter {
                return "0".to_string();
            }
            let parts: Vec<&str> = word.split('-').map(|p| if is_cell(p) { "@" } else { p }).collect();
            let mut out = String::new();
            for c in parts.join("-").chars() {
                if !c.is_ascii_digit() {
                    out.push(c);
                } else if !out.ends_with('0') {
                    out.push('0');
                }
            }
            out
        })
        .collect();
    words.join(" ")
}
