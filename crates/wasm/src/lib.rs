//! The WebAssembly face of the collection: a plain C ABI over `efpc-core`,
//! with no binding generator and no JavaScript glue to keep in step.
//!
//! One instance holds at most one game. Text and bytes cross the boundary
//! through buffers: the caller allocates with [`efpc_alloc`], and results are
//! left in an output buffer read through [`efpc_out_ptr`] / [`efpc_out_len`].
//! Functions that can fail return 0 on success and 1 on failure, with the
//! error message in the output buffer.
//!
//! The browser runs two instances: one in a worker that only generates, and
//! one on the main thread that only plays. The crate also builds natively so
//! the same entry points are covered by ordinary tests.

use efpc_core::{Button, Canvas, Game, Input, Theme, View};
use std::sync::Mutex;

struct State {
    game: Option<Box<dyn Game>>,
    canvas: Canvas,
    out: Vec<u8>,
}

// The game is only ever touched under the mutex, by whichever thread holds
// it; in the browser there is a single thread per instance.
struct Shared(Mutex<State>);
unsafe impl Sync for Shared {}

static STATE: Shared =
    Shared(Mutex::new(State { game: None, canvas: Canvas { cmds: Vec::new(), text: Vec::new() }, out: Vec::new() }));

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

/// Load a description as the current game.
///
/// # Safety
/// The pointer/length pairs must be valid (see [`efpc_alloc`]).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn efpc_load(id: *const u8, id_len: usize, desc: *const u8, desc_len: usize) -> u32 {
    let r = (|| unsafe { efpc_core::load(text(id, id_len)?, bytes(desc, desc_len)) })();
    let mut s = state();
    match r {
        Ok(game) => {
            s.game = Some(game);
            finish(&mut s, Ok(Vec::new()))
        }
        Err(e) => finish(&mut s, Err(e)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_width() -> f32 {
    state().game.as_ref().map_or(0.0, |g| g.size().0)
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_height() -> f32 {
    state().game.as_ref().map_or(0.0, |g| g.size().1)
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
    state().game.as_mut().is_some_and(|g| g.input(&input)) as u32
}

/// `cmd`: 0 undo, 1 redo, 2 restart, 3 solve. Returns 1 if anything changed.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_command(cmd: u32) -> u32 {
    let mut s = state();
    let Some(g) = s.game.as_mut() else { return 0 };
    (match cmd {
        0 => g.undo(),
        1 => g.redo(),
        2 => g.restart(),
        3 => g.solve(),
        _ => false,
    }) as u32
}

/// Bit 0: solved. Bit 1: can undo. Bit 2: can redo.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_flags() -> u32 {
    state().game.as_ref().map_or(0, |g| g.solved() as u32 | (g.can_undo() as u32) << 1 | (g.can_redo() as u32) << 2)
}

/// How long the last change takes to show, in milliseconds; 0 for at once.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_anim_ms() -> u32 {
    state().game.as_ref().map_or(0, |g| g.anim_ms())
}

/// Counts the moves applied to this game (wrapping), undo and redo included.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_epoch() -> u32 {
    state().game.as_ref().map_or(0, |g| g.epoch())
}

/// The status line, into the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_status() {
    let mut s = state();
    s.out = s.game.as_ref().map_or(String::new(), |g| g.status()).into_bytes();
}

/// The toolbar as lines of `colour<TAB>label` (colour as decimal 0xRRGGBB,
/// or -1 for none), into the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_tools() {
    let mut s = state();
    let mut out = String::new();
    if let Some(g) = s.game.as_ref() {
        for t in g.tools() {
            out.push_str(&format!("{}\t{}\n", t.color.map_or(-1, |c| c as i64), t.label));
        }
    }
    s.out = out.into_bytes();
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_tool() -> u32 {
    state().game.as_ref().map_or(0, |g| g.tool() as u32)
}

#[unsafe(no_mangle)]
pub extern "C" fn efpc_set_tool(tool: u32) {
    if let Some(g) = state().game.as_mut() {
        g.set_tool(tool as usize);
    }
}

/// Draw the given world rectangle at `scale` pixels per unit. Returns the
/// number of `f32` values in the command buffer (see `efpc_core::draw` for
/// the format); read it at [`efpc_draw_ptr`], and the text at
/// [`efpc_text_ptr`] / [`efpc_text_len`]. `t` is how far the last move is
/// done: 0 to 1, where 1 is the board at rest (see [`efpc_anim_ms`]).
#[unsafe(no_mangle)]
pub extern "C" fn efpc_draw(x0: f32, y0: f32, x1: f32, y1: f32, scale: f32, dark: u32, t: f32) -> usize {
    let mut s = state();
    let s = &mut *s;
    s.canvas.clear();
    if let Some(g) = s.game.as_ref() {
        let theme = if dark != 0 { &Theme::DARK } else { &Theme::LIGHT };
        let view = View { x0, y0, x1, y1, scale };
        if t < 1.0 {
            g.draw_anim(&view, theme, &mut s.canvas, t);
        } else {
            g.draw(&view, theme, &mut s.canvas);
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

/// Page background for the theme, so the client and the board agree.
#[unsafe(no_mangle)]
pub extern "C" fn efpc_background(dark: u32) -> u32 {
    if dark != 0 { Theme::DARK.bg } else { Theme::LIGHT.bg }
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
            assert_eq!(out(), b"w=12,h=9,n=14,c=4");
            assert_eq!(efpc_generate(id, id_len, params, params_len, seed, seed_len), 0);
            let desc = out();
            let (d, d_len) = give(&desc);
            assert_eq!(efpc_load(id, id_len, d, d_len), 0);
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

        let n = efpc_draw(0.0, 0.0, 12.0, 9.0, 40.0, 0, 1.0);
        assert!(n > 0);
        let first = unsafe { *efpc_draw_ptr() };
        assert_eq!(first, 1.0, "the first command is a rectangle");

        assert_eq!(efpc_command(3), 1);
        assert_eq!(efpc_flags(), 0b011);
        assert_eq!(efpc_command(0), 1);
        assert_eq!(efpc_flags(), 0b100);
        efpc_status();
        assert!(String::from_utf8(out()).unwrap().contains("regions coloured"));
        assert_eq!((efpc_anim_ms(), efpc_epoch()), (0, 2));

        // An animated move. (In this test, not its own: there is one game per instance.)
        let (id, id_len) = give(b"sliding");
        unsafe {
            assert_eq!(efpc_generate(id, id_len, params, 0, seed, seed_len), 0);
            let desc = out();
            let (d, d_len) = give(&desc);
            assert_eq!(efpc_load(id, id_len, d, d_len), 0);
        }
        let draw = |t: f32| {
            let n = efpc_draw(0.0, 0.0, 4.0, 4.0, 40.0, 0, t);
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
    }
}
