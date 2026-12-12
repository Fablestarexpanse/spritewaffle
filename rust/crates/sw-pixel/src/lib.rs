//! SpriteWaffle pixel core. Each module is a port of the Python module of the same name in
//! `spritewaffle/pixel`, checked against it with golden files (see `rust/parity`).

pub mod chroma;
pub mod cleanup;
pub mod color;
pub mod grid;
pub mod np;
pub mod nprand;
pub mod palette;
pub mod pipeline;
pub mod quantize;

/// A picture as RGBA bytes, `w` x `h`, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Rgba {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}
