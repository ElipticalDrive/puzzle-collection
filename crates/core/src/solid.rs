//! Boards that are the top of a body, shown as that body in perspective.
//!
//! The client asks a game for its [`Solid`] and gives a [`Turn`]; the body is
//! painted pixel by pixel, as boards of tiles are ([`crate::tiles`]), and the
//! letters over it come as ordinary drawing commands. None of it is part of
//! the game: a press on the body becomes the press on the flat board that does
//! the same ([`crate::Play::solid_pointer`]), so saves hold nothing new.
//!
//! The board's plane is the screen's: while the body is upright its outline is
//! where the flat board's is, at the same scale, and turning keeps its middle.
//! World units on the screen are those of the flat board.

use crate::{Button, Canvas, Frame, Theme};

/// How the body is turned, in radians: first about the board's upright middle
/// line (`yaw`; its near side goes to the right), then about the screen's
/// level one (`pitch`; its near side goes down).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Turn {
    pub yaw: f32,
    pub pitch: f32,
}

impl Turn {
    /// The rows of the matrix from the body (right, down, towards the viewer) to the screen.
    pub fn rows(&self) -> [[f32; 3]; 3] {
        let ((sy, cy), (sp, cp)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        [[cy, 0.0, sy], [-sy * sp, cp, cy * sp], [-sy * cp, -sp, cy * cp]]
    }

    /// Whether the board is seen from behind.
    pub fn behind(&self) -> bool {
        self.rows()[2][2] < 0.0
    }
}

/// What a point of the screen meets.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    /// A point of the flat board where a press does what one here is to do.
    pub x: f32,
    pub y: f32,
    /// Points of one part do all the same.
    pub part: u32,
}

/// What a key is on the body as it is turned.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Typed {
    /// This key on the flat board.
    Key(u32),
    /// A click at this point of the flat board.
    Click(f32, f32, Button),
    /// Nothing of the game's; whether the picture changed.
    Seen(bool),
}

pub trait Solid {
    /// Why this board is not shown so, if it is not.
    fn refusal(&self) -> Option<String>;
    /// It is shown from now on, or no longer: the body may be forgotten.
    fn show(&self, on: bool);
    /// Paint the body and the background round it, as [`Frame`] says; `t` is
    /// how far the last move is done. `shades` are the shared colours
    /// ([`crate::draw::colour`]) as the player has them.
    fn paint(&self, turn: &Turn, frame: &Frame, theme: &Theme, shades: &[u32], t: f32, pixels: &mut Vec<u32>);
    /// What goes over the picture [`Solid::paint`] made last, of which a world
    /// unit is `scale` pixels on the screen.
    fn draw_over(&self, turn: &Turn, scale: f32, theme: &Theme, canvas: &mut Canvas);
    /// What is seen at a point of the screen's plane; `None` beside the body.
    /// `press`: the pointer is pressed there, so a keyboard cursor on the body hides.
    fn hit(&self, turn: &Turn, x: f32, y: f32, press: bool) -> Option<Spot>;
    /// Where a point of the flat board is on the screen's plane.
    fn place(&self, turn: &Turn, x: f32, y: f32) -> (f32, f32);
    fn typed(&self, turn: &Turn, code: u32) -> Typed;
}
