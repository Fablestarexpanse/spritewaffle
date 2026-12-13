//! SpriteWaffle generation stages in Rust. So far: the plain anchor (text to image), plain facings, and the clip
//! stage `select` (picking frames). Everything
//! else stays with the Python worker until it is ported and checked against it.

pub mod action;
pub mod anchor;
pub mod clip;
pub mod export;
pub mod camera;
pub mod facings;
pub mod flow;
pub mod frame_repair;
pub mod manifest;
pub mod measure;
pub mod mirror;
pub mod motion;
pub mod mesh3d;
pub mod ortho;
pub mod pixel;
pub mod profile;
pub mod qa;
pub mod receipt;
pub mod sheet;
pub mod sheet_import;
pub mod prompt;
mod pyunicode;
pub mod stack;
pub mod still;
pub mod sway;
pub mod timeline;
pub mod timeline_edit;
pub mod transfer;
pub mod video;
