//! SpriteWaffle generation stages in Rust. So far: the plain anchor (text to image) and plain facings. Everything
//! else stays with the Python worker until it is ported and checked against it.

pub mod anchor;
pub mod camera;
pub mod facings;
pub mod measure;
pub mod profile;
pub mod prompt;
pub mod still;
