//! SpriteWaffle frames: what the clip stages need to read a clip's frames and pick from them
//! (port of `spritewaffle/frames`). The OpenCV calls are written out in `cv` so the numbers are OpenCV's.

pub mod analysis;
pub mod contact;
pub mod cv;
pub mod dis;
pub mod flowtransfer;
pub mod layout;
pub mod picker;
pub mod smooth;
