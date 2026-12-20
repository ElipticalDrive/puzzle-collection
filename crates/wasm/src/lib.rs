//! The WebAssembly face of the collection: a plain C ABI over `efpc-core`,
//! with no binding generator and no JavaScript glue to keep in step.
//!
//! One instance holds at most one game. Text and bytes cross the boundary
//! through buffers: the caller allocates with [`efpc_alloc`], and results are
//! left in an output buffer read through [`efpc_out_ptr`] / [`efpc_out_len`].
//! Functions that can fail return 0 on success and 1 on failure, with the
//! error message in the output buffer.
//!
//! The game is held as an `efpc_core::Play`, which keeps a journal of what the
//! player does; [`efpc_save`] gives it as one byte string and [`efpc_resume`]
//! takes it back.
//!
//! The browser runs two instances: one in a worker that only generates, and
//! one on the main thread that only plays; a third draws the icons and is
//! dropped. The crate also builds natively so
//! the same entry points are covered by ordinary tests.

use efpc_core::{
    Button, Canvas, Command, Frame, Game, Input, Look, Mistake, Play, Saved, Theme, TilePainter, Turn, View,
};
use std::sync::Mutex;

struct State {
    play: Option<Play>,
    canvas: Canvas,
    /// Made when a board of tiles is first painted.
    painter: Option<TilePainter>,
    out: Vec<u8>,
    /// How a board that is shown as a solid is turned, the shared colours it is
    /// painted in and the pixels.
    turn: Turn,
    shades: Vec<u32>,
    pixels: Vec<u32>,
    /// What `efpc_solid_place` last answered.
    place: [f32; 2],
    /// What `efpc_extent` last answered.
    extent: [f32; 4],
    /// What `efpc_cursor` last answered.
    cursor: [f32; 4],
    /// What `efpc_mistake` and `efpc_still_mistake` last answered.
    mistake: [f32; 8],
}

// The game is only ever touched under the mutex, by whichever thread holds
// it; in the browser there is a single thread per instance.
struct Shared(Mutex<State>);
unsafe impl Sync for Shared {}

static STATE: Shared = Shared(Mutex::new(State {
    play: None,
    canvas: Canvas { shown: 0.0, plain: false, cmds: Vec::new(), text: Vec::new() },
    painter: None,
    out: Vec::new(),
    turn: Turn { yaw: 0.0, pitch: 0.0 },
    shades: Vec::new(),
    pixels: Vec::new(),
    place: [0.0; 2],
    extent: [0.0; 4],
    cursor: [0.0; 4],
    mistake: [0.0; 8],
}));

impl State {
    fn game(&self) -> Option<&dyn Game> {
        self.play.as_ref().map(Play::game)
    }
}

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// # Safety
/// `ptr`/`len` must describe memory obtained from [`efpc_alloc`] (or be empty).
unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 { &[] } else { unsafe { std::slice::from_raw_parts(ptr, len) } }
}

unsafe fn text<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> {
    std::str::from_utf8(unsafe { bytes(ptr, len) }).map_err(|_| "text is not valid UTF-8".to_string())
}

fn finish(s: &mut State, result: Result<Vec<u8>, String>) -> u32 {
    match result {
        Ok(v) => {
            s.out = v;
            0
        }
        Err(e) => {
            s.out = e.into_bytes();
            1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr` must come from `efpc_alloc(len)` and not be freed twice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_free(ptr: *mut u8, len: usize) {
    drop(unsafe { Vec::from_raw_parts(ptr, 0, len.max(1)) });
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_out_ptr() -> *const u8 {
    state().out.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_out_len() -> usize {
    state().out.len()
}

/// The catalogue of puzzles as JSON, into the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_catalog() {
    state().out = efpc_core::catalog_json().into_bytes();
}

/// Canonical parameter string into the output buffer.
///
/// # Safety
/// The pointer/length pairs must be valid (see [`efpc_alloc`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_normalize(id: *const u8, id_len: usize, params: *const u8, params_len: usize) -> u32 {
    let r = (|| unsafe { efpc_core::normalize(text(id, id_len)?, text(params, params_len)?) })();
    finish(&mut state(), r.map(String::into_bytes))
}

/// The parameters the board `desc` really has, where `params` were asked for,
/// into the output buffer (see `efpc_core::actual`).
///
/// # Safety
/// The pointer/length pairs must be valid (see [`efpc_alloc`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_actual(
    id: *const u8,
    id_len: usize,
    params: *const u8,
    params_len: usize,
    desc: *const u8,
    desc_len: usize,
) -> u32 {
    let r = (|| unsafe { efpc_core::actual(text(id, id_len)?, text(params, params_len)?, bytes(desc, desc_len)) })();
    finish(&mut state(), r.map(String::into_bytes))
}

/// Generate a puzzle description into the output buffer.
///
/// # Safety
/// The pointer/length pairs must be valid (see [`efpc_alloc`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_generate(
    id: *const u8,
    id_len: usize,
    params: *const u8,
    params_len: usize,
    seed: *const u8,
    seed_len: usize,
) -> u32 {
    let r = (|| unsafe { efpc_core::generate(text(id, id_len)?, text(params, params_len)?, text(seed, seed_len)?) })();
    finish(&mut state(), r)
}

fn seat(result: Result<Play, String>) -> u32 {
    let mut s = state();
    let result = result.map(|play| {
        s.play = Some(play);
        Vec::new()
    });
    finish(&mut s, result)
}

/// Load a description as the current game: the one generated from this id,
/// these parameters and this seed, which a save will name.
///
/// # Safety
/// The pointer/length pairs must be valid (see [`efpc_alloc`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_load(
    id: *const u8,
    id_len: usize,
    params: *const u8,
    params_len: usize,
    seed: *const u8,
    seed_len: usize,
    desc: *const u8,
    desc_len: usize,
) -> u32 {
    seat((|| unsafe {
        Play::new(text(id, id_len)?, text(params, params_len)?, text(seed, seed_len)?, bytes(desc, desc_len))
    })())
}

/// Make a puzzle's icon the current game: a tiny board in a telling state. Into
/// the output buffer, the part of it to show (x, y, width and height in world
/// units) and the scale to draw it for, separated by spaces.
///
/// # Safety
/// The pointer/length pair must be valid (see [`efpc_alloc`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_icon(id: *const u8, id_len: usize) -> u32 {
    let icon = unsafe { text(id, id_len) }.and_then(efpc_core::icons::icon);
    let mut s = state();
    let result = icon.map(|(play, [x, y, w, h], scale)| {
        s.play = Some(play);
        format!("{x} {y} {w} {h} {scale}").into_bytes()
    });
    finish(&mut s, result)
}

/// The current game's progress into the output buffer: one self-contained
/// byte string (see `efpc_core::save`), empty if there is no game.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_save() {
    let mut s = state();
    s.out = s.play.as_ref().map_or(Vec::new(), Play::save);
}

/// What a save is of, into the output buffer, as lines: id, parameters as
/// shown, parameters its board was made from (what to generate the description
/// with), 1 if solved else 0, moves applied; the rest is the seed.
///
/// # Safety
/// The pointer/length pair must be valid (see [`efpc_alloc`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_save_info(save: *const u8, save_len: usize) -> u32 {
    let info = Saved::parse(unsafe { bytes(save, save_len) }).map(|s| {
        // The client compares parameters as text, and an older save may lack a newer one.
        let params = efpc_core::normalize(s.id, s.params).unwrap_or_else(|_| s.params.to_string());
        // What differs only in old keys or missing defaults is the same board's.
        let same = efpc_core::find(s.id)
            .and_then(|p| efpc_core::Params::parse(p.params(), s.params).ok())
            .is_some_and(|p| p.encode() == params);
        let made = if same { &params } else { s.params };
        format!("{}\n{}\n{}\n{}\n{}\n{}", s.id, params, made, s.solved as u32, s.moves, s.seed).into_bytes()
    });
    finish(&mut state(), info)
}

/// Make a saved game the current one, as it was left. `desc` is the
/// description of the puzzle [`efpc_save_info`] names. On failure the current
/// game stays.
///
/// # Safety
/// The pointer/length pairs must be valid (see [`efpc_alloc`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_resume(save: *const u8, save_len: usize, desc: *const u8, desc_len: usize) -> u32 {
    seat((|| unsafe { Saved::parse(bytes(save, save_len))?.resume(bytes(desc, desc_len)) })())
}

/// Grows with everything the player does: if it differs, there is something
/// new to save.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_journal_len() -> usize {
    state().play.as_ref().map_or(0, Play::journal_len)
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_width() -> f32 {
    state().game().map_or(0.0, |g| g.size().0)
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_height() -> f32 {
    state().game().map_or(0.0, |g| g.size().1)
}

/// For a game without edges, four floats x0, y0, x1, y1 around all there is
/// to show (valid until the next call of this); null for a board with edges.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_extent() -> *const f32 {
    let mut s = state();
    match s.game().and_then(|g| g.extent()) {
        Some(e) => {
            s.extent = e;
            s.extent.as_ptr()
        }
        None => std::ptr::null(),
    }
}

/// Four floats x0, y0, x1, y1 around what the keyboard cursor is on (valid
/// until the next call of this); null while there is none to follow.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_cursor() -> *const f32 {
    let mut s = state();
    match s.game().and_then(|g| g.cursor_rect()) {
        Some(r) => {
            s.cursor = r;
            s.cursor.as_ptr()
        }
        None => std::ptr::null(),
    }
}

fn told(m: &Mistake) -> [f32; 8] {
    let [x0, y0, x1, y1] = m.rect;
    [1.0, m.window as f32, m.first.0, m.first.1, x0, y0, x1, y1]
}

/// Look for the next mistake the board marks (see `efpc_core::mistakes`),
/// after the one that begins at (`y`, `x`) in `window` (-infinity: from the
/// window's start), in at most `windows` windows. Eight floats, valid until
/// the next call: 1 and what was found (its window, y, x and rectangle), 2
/// and the window to go on from, or 0 at the end of the board.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_mistake(window: u32, y: f32, x: f32, windows: u32) -> *const f32 {
    let mut s = state();
    let look = s.game().map_or(Look::End, |g| g.mistake(window as usize, Some((y, x)), windows as usize));
    s.mistake = match look {
        Look::Found(m) => told(&m),
        Look::GoOn(k) => [2.0, k as f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        Look::End => [0.0; 8],
    };
    s.mistake.as_ptr()
}

/// The mistake `efpc_mistake` found, as it is marked now, in the same form; 0
/// first if it no longer is.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_still_mistake(window: u32, y: f32, x: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> *const f32 {
    let mut s = state();
    let was = Mistake { window: window as usize, first: (y, x), rect: [x0, y0, x1, y1] };
    s.mistake = s.game().and_then(|g| g.still_mistake(&was)).map_or([0.0; 8], |m| told(&m));
    s.mistake.as_ptr()
}

/// Pointer and key input. `kind`: 0 down, 1 drag, 2 up, 3 key (the key code
/// is in `button`). `button`: 0 left, 1 right, 2 middle. Returns 1 if the
/// display changed.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_input(kind: u32, button: u32, x: f32, y: f32) -> u32 {
    let b = match button {
        1 => Button::Right,
        2 => Button::Middle,
        _ => Button::Left,
    };
    let input = match kind {
        0 => Input::Down { x, y, button: b },
        1 => Input::Drag { x, y, button: b },
        2 => Input::Up { x, y, button: b },
        3 => Input::Key(button),
        _ => return 0,
    };
    state().play.as_mut().is_some_and(|p| p.input(&input)) as u32
}

/// The pointer is at (`x`, `y`) with no button held; NaN: it has left the
/// board. Returns 1 if the display changed.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_hover(x: f32, y: f32) -> u32 {
    let at = (!x.is_nan() && !y.is_nan()).then_some((x, y));
    state().play.as_mut().is_some_and(|p| p.hover(at)) as u32
}

/// `cmd`: 0 undo, 1 redo, 2 restart, 3 solve. Returns 1 if anything changed.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_command(cmd: u32) -> u32 {
    let command = match cmd {
        0 => Command::Undo,
        1 => Command::Redo,
        2 => Command::Restart,
        3 => Command::Solve,
        _ => return 0,
    };
    state().play.as_mut().is_some_and(|p| p.command(command)) as u32
}

/// Go to a node of the undo tree. Returns 1 if anything changed.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_go(node: u32) -> u32 {
    state().play.as_mut().is_some_and(|p| p.go_to(node)) as u32
}

/// The undo tree into the output buffer, a row a node from the top down, each
/// four little-endian `u32`: the node, its lane, the lanes passing by on the
/// current path (a bit each) and the flags (see `efpc_core::Row`).
#[unsafe(no_mangle)]
pub extern "C" fn efpc_history() {
    let mut s = state();
    let rows = s.game().map_or(Vec::new(), |g| g.history());
    s.out = rows.iter().flat_map(|r| [r.node, r.lane, r.passing, r.flags]).flat_map(u32::to_le_bytes).collect();
}

/// What a node of the undo tree changed, into the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_node_label(node: u32) {
    let mut s = state();
    s.out = s.game().map_or(String::new(), |g| g.node_label(node)).into_bytes();
}

/// Bit 0: solved. Bit 1: can undo. Bit 2: can redo.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_flags() -> u32 {
    state().game().map_or(0, |g| g.solved() as u32 | (g.can_undo() as u32) << 1 | (g.can_redo() as u32) << 2)
}

/// How long the last change takes to show, in milliseconds; 0 for at once.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_anim_ms() -> u32 {
    state().game().map_or(0, |g| g.anim_ms())
}

/// Counts the moves applied to this game (wrapping), undo and redo included.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_epoch() -> u32 {
    state().game().map_or(0, |g| g.epoch())
}

/// The status line, into the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_status() {
    let mut s = state();
    s.out = s.game().map_or(String::new(), |g| g.status()).into_bytes();
}

/// The toolbar as lines of `colour<TAB>label` (colour as decimal 0xRRGGBB,
/// or -1 for none), into the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_tools() {
    let mut s = state();
    let mut out = String::new();
    if let Some(g) = s.game() {
        for t in g.tools() {
            out.push_str(&format!("{}\t{}\n", t.color.map_or(-1, |c| c as i64), t.label));
        }
    }
    s.out = out.into_bytes();
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_tool() -> u32 {
    state().game().map_or(0, |g| g.tool() as u32)
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_set_tool(tool: u32) {
    if let Some(p) = state().play.as_mut() {
        p.set_tool(tool as usize);
    }
}

/// Whether drawing shows a body's shape (a net and shading) from now on, where
/// a board has one. Of the page, not of the game: it is in no save.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_relief(on: u32) {
    state().canvas.plain = on == 0;
}

/// Whether the current board can be shown as a solid: 0 it is none, 1 yes, 2 no,
/// and the output buffer says why.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid() -> u32 {
    let mut s = state();
    let Some(solid) = s.game().and_then(Game::solid) else { return 0 };
    let Some(reason) = solid.refusal() else { return 1 };
    s.out = reason.into_bytes();
    2
}

/// The board is shown as a solid from now on, or no longer.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid_show(on: u32) {
    if let Some(solid) = state().game().and_then(Game::solid) {
        solid.show(on != 0);
    }
}

/// How the solid is turned from now on, in radians (see `efpc_core::Turn`).
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid_turn(yaw: f32, pitch: f32) {
    state().turn = Turn { yaw, pitch };
}

/// The player's own colour for shared colour `k` ([`efpc_palette`]), for the solid.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid_shade(k: usize, colour: u32) {
    let mut s = state();
    while s.shades.len() <= k.min(efpc_core::draw::COLOURS - 1) {
        let next = s.shades.len();
        s.shades.push(efpc_core::draw::colour(next));
    }
    if let Some(shade) = s.shades.get_mut(k) {
        *shade = colour;
    }
}

/// Paint the solid; arguments and result as for [`efpc_paint_tiles`].
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid_paint(
    x: f64,
    y: f64,
    scale: f64,
    width: usize,
    height: usize,
    dark: u32,
    t: f32,
) -> *const u32 {
    let mut s = state();
    let s = &mut *s;
    let Some(game) = s.play.as_ref().map(Play::game) else { return std::ptr::null() };
    let Some(solid) = game.solid() else { return std::ptr::null() };
    let t = if game.anim_ms() > 0 { t } else { 1.0 };
    let frame = Frame { width, height, scale, x, y };
    solid.paint(&s.turn, &frame, theme(dark), &s.shades, t, &mut s.pixels);
    s.pixels.as_ptr()
}

/// Draw what goes over the solid painted last, a world unit of which is `scale`
/// pixels on the screen; the result is as for [`efpc_draw`].
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid_over(scale: f32, dark: u32) -> usize {
    let mut s = state();
    let s = &mut *s;
    s.canvas.clear();
    if let Some(solid) = s.play.as_ref().and_then(|p| p.game().solid()) {
        solid.draw_over(&s.turn, scale, theme(dark), &mut s.canvas);
    }
    s.canvas.cmds.len()
}

/// Whether the solid is at this point of the screen's plane (in world units).
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid_at(x: f32, y: f32) -> u32 {
    let s = state();
    s.game().and_then(Game::solid).is_some_and(|b| b.hit(&s.turn, x, y, false).is_some()) as u32
}

/// Where a point of the flat board is on the screen's plane: x and y, valid until the next call.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid_place(x: f32, y: f32) -> *const f32 {
    let mut s = state();
    let (x, y) = s.game().and_then(Game::solid).map_or((x, y), |b| b.place(&s.turn, x, y));
    s.place = [x, y];
    s.place.as_ptr()
}

/// As [`efpc_input`], on the solid: a point is one of the screen's plane.
/// `kind` 4: the pointer is there with no button held, as for [`efpc_hover`].
#[unsafe(no_mangle)]
pub extern "C" fn efpc_solid_input(kind: u32, button: u32, x: f32, y: f32) -> u32 {
    let mut s = state();
    let s = &mut *s;
    let Some(play) = s.play.as_mut() else { return 0 };
    let b = match button {
        1 => Button::Right,
        2 => Button::Middle,
        _ => Button::Left,
    };
    let changed = match kind {
        0..=2 => play.solid_pointer(&s.turn, kind, b, x, y),
        3 => play.solid_key(&s.turn, button),
        4 => play.solid_hover(&s.turn, (!x.is_nan() && !y.is_nan()).then_some((x, y))),
        _ => false,
    };
    changed as u32
}

fn theme(dark: u32) -> &'static Theme {
    if dark != 0 { &Theme::DARK } else { &Theme::LIGHT }
}

/// Draw the given world rectangle at `scale` pixels per unit. Returns the
/// number of `f32` values in the command buffer (see `efpc_core::draw` for
/// the format); read it at [`efpc_draw_ptr`], and the text at
/// [`efpc_text_ptr`] / [`efpc_text_len`]. `t` is how far the last move is
/// done: 0 to 1, where 1 is the board at rest (see [`efpc_anim_ms`]). `shown`
/// is the pixels per unit the commands are painted at (0: `scale`; see
/// `Canvas::shown`).
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn efpc_draw(x0: f32, y0: f32, x1: f32, y1: f32, scale: f32, dark: u32, t: f32, shown: f32) -> usize {
    let mut s = state();
    let s = &mut *s;
    s.canvas.clear();
    s.canvas.shown = shown;
    if let Some(p) = s.play.as_mut() {
        p.set_scale(scale);
        let g = p.game();
        let theme = theme(dark);
        let view = View { x0, y0, x1, y1, scale };
        if t < 1.0 {
            g.draw_anim(&view, theme, &mut s.canvas, t);
        } else {
            g.draw(&view, theme, &mut s.canvas);
        }
    }
    s.canvas.cmds.len()
}

/// How many different tiles the current game's board is made of; 0 if it is
/// not one of tiles (see `efpc_core::tiles`).
#[unsafe(no_mangle)]
pub extern "C" fn efpc_tile_count() -> usize {
    state().game().and_then(Game::tiles).map_or(0, |t| t.count())
}

/// Draw one tile into the unit cell; the result is as for [`efpc_draw`].
#[unsafe(no_mangle)]
pub extern "C" fn efpc_draw_tile(tile: usize, dark: u32) -> usize {
    let mut s = state();
    let s = &mut *s;
    s.canvas.clear();
    if let Some(tiles) = s.play.as_ref().and_then(|p| p.game().tiles())
        && tile < tiles.count()
    {
        tiles.draw_tile(tile, theme(dark), &mut s.canvas);
    }
    s.canvas.cmds.len()
}

/// Room for the pictures of all tiles, each `size`×`size` pixels of four
/// bytes (red, green, blue, alpha), one after another. The caller fills it;
/// [`efpc_paint_tiles`] uses them until they are asked for again.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_sprites(size: usize) -> *mut u32 {
    let count = efpc_tile_count();
    state().painter.get_or_insert_default().sprites(count, size).as_mut_ptr()
}

/// Paint the board's tiles on `width`×`height` pixels with the world's (0, 0)
/// at pixel (`x`, `y`), from the sprites given; background all around. With `t`
/// below 1, what the last move moves is left out. Returns the pixels, four bytes
/// each as above, valid until the next call.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_paint_tiles(
    x: f64,
    y: f64,
    scale: f64,
    width: usize,
    height: usize,
    dark: u32,
    t: f32,
) -> *const u32 {
    let mut s = state();
    let s = &mut *s;
    let Some(game) = s.play.as_ref().map(Play::game) else { return std::ptr::null() };
    let Some(tiles) = game.tiles() else { return std::ptr::null() };
    let moving = t < 1.0 && game.anim_ms() > 0;
    let frame = Frame { width, height, scale, x, y };
    s.painter.get_or_insert_default().paint(tiles, moving, theme(dark).bg, &frame).as_ptr()
}

/// Draw what goes over the tiles; arguments and result as for [`efpc_draw`].
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn efpc_draw_over(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    scale: f32,
    dark: u32,
    t: f32,
    shown: f32,
) -> usize {
    let mut s = state();
    let s = &mut *s;
    s.canvas.clear();
    s.canvas.shown = shown;
    if let Some(p) = s.play.as_mut() {
        p.set_scale(scale);
        let game = p.game();
        if let Some(tiles) = game.tiles() {
            let t = if game.anim_ms() > 0 { t.clamp(0.0, 1.0) } else { 1.0 };
            tiles.draw_over(&View { x0, y0, x1, y1, scale }, theme(dark), &mut s.canvas, t);
        }
    }
    s.canvas.cmds.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_draw_ptr() -> *const f32 {
    state().canvas.cmds.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_text_ptr() -> *const u8 {
    state().canvas.text.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_text_len() -> usize {
    state().canvas.text.len()
}

/// Shared colour `k`: see [`efpc_core::draw::colour`].
#[unsafe(no_mangle)]
pub extern "C" fn efpc_palette(k: u32) -> u32 {
    efpc_core::draw::colour(k as usize)
}

/// How many colours [`efpc_palette`] has: the most any puzzle asks for.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_palette_len() -> u32 {
    efpc_core::draw::COLOURS as u32
}

/// How many mixed colours have been made: see [`efpc_core::draw::tint_at`].
#[unsafe(no_mangle)]
pub extern "C" fn efpc_tint_count() -> u32 {
    efpc_core::draw::tint_count() as u32
}

/// Mixed colour `k` (`of` 0) or the shared colour it follows (`of` 1).
#[unsafe(no_mangle)]
pub extern "C" fn efpc_tint(k: u32, of: u32) -> u32 {
    efpc_core::draw::tint_at(k as usize).map_or(0, |(mixed, from)| if of == 0 { mixed } else { from })
}

/// Page background for the theme, so the client and the board agree.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_background(dark: u32) -> u32 {
    theme(dark).bg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn give(s: &[u8]) -> (*const u8, usize) {
        let p = efpc_alloc(s.len());
        unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len()) };
        (p, s.len())
    }

    fn out() -> Vec<u8> {
        unsafe { bytes(efpc_out_ptr(), efpc_out_len()) }.to_vec()
    }

    /// The whole life of a game through the C ABI, as the browser drives it.
    #[test]
    fn a_game_through_the_abi() {
        efpc_catalog();
        assert!(String::from_utf8(out()).unwrap().starts_with("[{\"id\":"));

        let (id, id_len) = give(b"map");
        let (params, params_len) = give(b"w=12,h=9,n=14");
        let (seed, seed_len) = give(b"abi");
        unsafe {
            assert_eq!(efpc_normalize(id, id_len, params, params_len), 0);
            assert_eq!(out(), b"w=12,h=9,n=14,c=4,s=0,surface=flat");
            assert_eq!(efpc_generate(id, id_len, params, params_len, seed, seed_len), 0);
            let desc = out();
            let (d, d_len) = give(&desc);
            assert_eq!(efpc_load(id, id_len, params, params_len, seed, seed_len, d, d_len), 0);
            efpc_free(d as *mut u8, d_len);

            let (bad, bad_len) = give(b"nonsense");
            assert_eq!(efpc_generate(bad, bad_len, params, params_len, seed, seed_len), 1);
            assert_eq!(out(), b"unknown puzzle 'nonsense'");
        }
        assert_eq!((efpc_width(), efpc_height()), (12.0, 9.0));
        assert_eq!(efpc_flags(), 0);
        efpc_tools();
        assert_eq!(String::from_utf8(out()).unwrap().lines().count(), 5);
        efpc_set_tool(2);
        assert_eq!(efpc_tool(), 2);

        let n = efpc_draw(0.0, 0.0, 12.0, 9.0, 40.0, 0, 1.0, 0.0);
        assert!(n > 0);
        let first = unsafe { *efpc_draw_ptr() };
        assert_eq!(first, 1.0, "the first command is a rectangle");

        assert_eq!(efpc_command(3), 1);
        assert_eq!(efpc_flags(), 0b011);
        // One step back of several, then all.
        assert_eq!(efpc_command(0), 1);
        assert_eq!(efpc_flags(), 0b110);
        assert_eq!(efpc_command(2), 1);
        assert_eq!(efpc_flags(), 0b100);
        efpc_status();
        assert!(String::from_utf8(out()).unwrap().contains("regions coloured"));
        assert!(efpc_anim_ms() == 0 && efpc_epoch() > 2);

        // An animated move. (In this test, not its own: there is one game per instance.)
        let (id, id_len) = give(b"sliding");
        unsafe {
            assert_eq!(efpc_generate(id, id_len, params, 0, seed, seed_len), 0);
            let desc = out();
            let (d, d_len) = give(&desc);
            assert_eq!(efpc_load(id, id_len, params, 0, seed, seed_len, d, d_len), 0);
        }
        let draw = |t: f32| {
            let n = efpc_draw(0.0, 0.0, 4.0, 4.0, 40.0, 0, t, 0.0);
            unsafe { std::slice::from_raw_parts(efpc_draw_ptr(), n) }.to_vec()
        };
        let before = draw(1.0);
        assert_eq!((efpc_anim_ms(), efpc_epoch()), (0, 0));
        // One of two opposite arrows always has a tile to slide.
        assert!(efpc_input(3, 1, 0.0, 0.0) == 1 || efpc_input(3, 3, 0.0, 0.0) == 1);
        assert_eq!(efpc_epoch(), 1);
        assert!(efpc_anim_ms() > 0);
        let (half, after) = (draw(0.5), draw(1.0));
        assert!(half != before && half != after && before != after);

        assert_eq!(efpc_tile_count(), 0);

        // A board of tiles.
        let (id, id_len) = give(b"pipes");
        unsafe {
            assert_eq!(efpc_generate(id, id_len, params, 0, seed, seed_len), 0);
            let desc = out();
            let (d, d_len) = give(&desc);
            assert_eq!(efpc_load(id, id_len, params, 0, seed, seed_len, d, d_len), 0);
        }
        let tiles = efpc_tile_count();
        assert!(tiles > 0 && efpc_draw_tile(0, 0) > 0 && efpc_draw_tile(tiles, 0) == 0);
        unsafe { std::slice::from_raw_parts_mut(efpc_sprites(2), tiles * 4) }.fill(0xFF00_00FF);
        let pixels = efpc_paint_tiles(1.0, 1.0, 1.5, 12, 12, 0, 1.0);
        let pixels = unsafe { std::slice::from_raw_parts(pixels, 144) };
        assert_eq!((pixels[0], pixels[12 * 5 + 5]), (0xFFEC_F1F3, 0xFF00_00FF));
        let over = efpc_draw_over(0.0, 0.0, 7.0, 7.0, 40.0, 0, 0.5, 0.0);
        assert!(over > 0);
        efpc_input(0, 0, 0.5, 0.5);
        assert!(
            efpc_draw_over(0.0, 0.0, 7.0, 7.0, 40.0, 0, 0.5, 0.0) > over,
            "the turning piece is drawn over the tiles"
        );
        assert_eq!(efpc_draw_over(0.0, 0.0, 7.0, 7.0, 40.0, 0, 1.0, 0.0), over);

        saved_and_resumed();
        saves_of_capped_parameters();

        let (id, id_len) = give(b"akari");
        assert_eq!(unsafe { efpc_icon(id, id_len) }, 0);
        assert_eq!(out(), b"0.9 1.9 2.2 2.2 48", "akari's icon is a crop of its board");
        assert_eq!(efpc_flags() & 1, 1, "the icon is of a solved game");
    }

    fn info(save: &[u8]) -> (u32, String) {
        let (s, len) = give(save);
        let failed = unsafe { efpc_save_info(s, len) };
        (failed, String::from_utf8(out()).unwrap())
    }

    /// Saves made by the code before caps were shown, from parameters over one:
    /// id, those parameters, the FNV-1a of the board, moves applied, the save.
    fn saves_of_capped_parameters() {
        for line in include_str!("../../core/tests/raw_saves.txt").lines() {
            let [id, params, hash, moves, hex] = line.split('\t').collect::<Vec<_>>()[..] else { panic!("{line}") };
            let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
            let save: Vec<u8> = (0..hex.len()).step_by(2).map(byte).collect();
            let shown = efpc_core::normalize(id, params).unwrap();
            assert_ne!(shown, params);
            let (failed, text) = info(&save);
            assert_eq!(failed, 0);
            let lines: Vec<&str> = text.split('\n').collect();
            assert_eq!(lines, [id, &shown, params, "0", moves, "raw"], "{id}");
            let ((i, i_len), (p, p_len), (s, s_len)) = (give(id.as_bytes()), give(lines[2].as_bytes()), give(b"raw"));
            assert_eq!(unsafe { efpc_generate(i, i_len, p, p_len, s, s_len) }, 0);
            let desc = out();
            let got = desc.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
            assert_eq!(format!("{got:016x}"), hash, "{id}: the board");
            assert_eq!(resume(&save, &desc), 0, "{id}");
            efpc_save();
            assert_eq!(out(), save, "{id}: saved again");
        }
    }

    fn resume(save: &[u8], desc: &[u8]) -> u32 {
        let ((s, s_len), (d, d_len)) = (give(save), give(desc));
        unsafe { efpc_resume(s, s_len, d, d_len) }
    }

    /// What the page can see of the current game.
    fn seen() -> (Vec<u32>, Vec<u8>, u32, u32, u32, Vec<u8>) {
        let n = efpc_draw(0.0, 0.0, efpc_width(), efpc_height(), 40.0, 0, 1.0, 0.0);
        let cmds = unsafe { std::slice::from_raw_parts(efpc_draw_ptr(), n) }.iter().map(|v| v.to_bits()).collect();
        let text = unsafe { bytes(efpc_text_ptr(), efpc_text_len()) }.to_vec();
        efpc_status();
        (cmds, text, efpc_flags(), efpc_tool(), efpc_epoch(), out())
    }

    /// Play, save, forget everything (a new instance), resume; then bad saves.
    fn saved_and_resumed() {
        let (id, id_len) = give(b"map");
        let (params, params_len) = give(b"w=12,h=9,n=14,c=4");
        let (seed, seed_len) = give("a seed\nof two lines".as_bytes());
        let desc = unsafe {
            assert_eq!(efpc_generate(id, id_len, params, params_len, seed, seed_len), 0);
            let desc = out();
            let (d, d_len) = give(&desc);
            assert_eq!(efpc_load(id, id_len, params, params_len, seed, seed_len, d, d_len), 0);
            desc
        };
        assert_eq!(efpc_journal_len(), 0);
        for i in 0..24 {
            efpc_set_tool(i % 4);
            let at = |k: u32| ((k * 5 % 12) as f32 + 0.3, (k * 7 % 9) as f32 + 0.6);
            let ((x, y), (to_x, to_y)) = (at(i), at(i + 1));
            efpc_input(0, 0, x, y);
            efpc_input(1, 0, to_x, to_y);
            efpc_input(2, 0, to_x, to_y);
        }
        assert_eq!(efpc_command(0), 1);
        assert_eq!(efpc_flags(), 0b110);
        let before = seen();
        efpc_save();
        let save = out();
        assert_eq!(
            info(&save),
            (
                0,
                format!(
                    "map\nw=12,h=9,n=14,c=4,s=0,surface=flat\nw=12,h=9,n=14,c=4,s=0,surface=flat\n0\n{}\na seed\nof two lines",
                    before.4
                )
            )
        );

        // A board that is the top of a body, shown as that solid from behind.
        assert_eq!(efpc_solid(), 0, "a flat map is no solid");
        let kind = "w=23,h=15,n=43,c=5,surface=round-holes";
        let body = efpc_core::generate("map", kind, "abi").unwrap();
        state().play = Some(Play::new("map", kind, "abi", &body).unwrap());
        assert_eq!(efpc_solid(), 1);
        efpc_solid_show(1);
        efpc_solid_turn(std::f32::consts::PI, 0.0);
        efpc_solid_shade(0, 0x123456);
        let pixels = |dark| {
            let at = efpc_solid_paint(0.0, 0.0, 10.0, 230, 150, dark, 1.0);
            unsafe { std::slice::from_raw_parts(at, 230 * 150) }.to_vec()
        };
        let (light, dark) = (pixels(0), pixels(1));
        assert!(light != dark && light.iter().all(|p| p >> 24 == 255));
        assert!(efpc_solid_over(10.0, 0) > 0, "no letters");
        assert_eq!((efpc_solid_at(3.0, 3.0), efpc_solid_at(-9.0, 3.0)), (1, 0));
        let place = unsafe { std::slice::from_raw_parts(efpc_solid_place(2.0, 3.0), 2) }.to_vec();
        assert!(place[0] > 15.0 && place[1] < 6.0, "from behind left is right: {place:?}");
        let coloured = (0..23).any(|x| {
            let down = efpc_solid_input(0, 0, x as f32 + 0.5, 3.5);
            down | efpc_solid_input(2, 0, x as f32 + 0.5, 3.5) != 0 && efpc_flags() & 2 != 0
        });
        assert!(coloured && pixels(0) != light, "no click on the underside coloured a region");
        assert_eq!((efpc_solid_input(3, 1, 0.0, 0.0), efpc_solid_input(9, 0, 0.0, 0.0)), (1, 0));
        efpc_solid_show(0);

        *state() = State {
            play: None,
            canvas: Canvas::default(),
            painter: None,
            out: Vec::new(),
            turn: Turn::default(),
            shades: Vec::new(),
            pixels: Vec::new(),
            place: [0.0; 2],
            extent: [0.0; 4],
            cursor: [0.0; 4],
            mistake: [0.0; 8],
        };
        assert_eq!((efpc_flags(), efpc_journal_len()), (0, 0));
        assert_eq!(resume(&save, &desc), 0);
        assert_eq!(seen(), before);
        efpc_save();
        assert_eq!(out(), save, "a resumed game saves as it was saved");
        assert_eq!((efpc_command(2), efpc_flags()), (1, 0b100));
        efpc_history();
        let rows: Vec<u32> = out().chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        assert!(rows.len() > 4 && rows[..4] == [0, 0, 0, 1 | 2 | 8], "{rows:?}");
        efpc_node_label(0);
        assert_eq!(out(), b"Start");
        assert_eq!((efpc_go(rows[4]), efpc_flags() & 2, efpc_go(rows[4]), efpc_go(9999)), (1, 2, 0, 0));
        assert_eq!((efpc_command(2), efpc_flags()), (1, 0b100));
        assert_eq!(resume(&save, &desc), 0);

        // Every bad save is an error, and leaves the game on screen alone.
        for len in 0..save.len() {
            assert_eq!(info(&save[..len]).0, 1, "cut to {len} bytes");
            assert_eq!(resume(&save[..len], &desc), 1, "cut to {len} bytes");
        }
        let mut rng = efpc_core::Rng::new(3);
        for _ in 0..500 {
            let noise: Vec<u8> = (0..rng.below(200)).map(|_| rng.below(256) as u8).collect();
            assert_eq!(resume(&noise, &desc), 1);
            let mut bad = save.clone();
            bad[rng.below(save.len())] ^= 1 << rng.below(8);
            assert_eq!(resume(&bad, &desc), 1);
        }
        let mut other = save.clone();
        other[0] += 1;
        assert!(info(&other).1.contains("another version"));
        // Whole saves, but of another puzzle than the description's.
        unsafe { assert_eq!(efpc_generate(id, id_len, params, params_len, seed, 1), 0) };
        let foreign = out();
        assert_eq!(resume(&save, &foreign), 1);
        assert_eq!(String::from_utf8(out()).unwrap(), "this saved game is of another puzzle");
        assert_eq!(seen(), before);
    }
}
