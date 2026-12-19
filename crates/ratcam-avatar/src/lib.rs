//! ratcam-avatar: the 3D avatar side of the ShitRat engine.
//!
//! * [`rig`]: the TD control set ([`RigParams`]) and the procedural layers (bruxing,
//!   nose twitch, auto blink) that turn controls into a pose.
//! * [`emotion`]: the valence × arousal blend space and expression presets.
//! * [`rat`]: a procedural low-poly rat head built from a pose, plus its attachment sockets.
//! * [`fits`]: the composable wardrobe: items as data (RON), slots, conflicts, outfits.
//! * [`raster`]: a Metal viewport with a CPU fallback that draws a [`mesh::Scene`] into RGBA for the
//!   editor's viewports and headless proofs.

pub mod emotion;
pub mod fits;
pub mod character;
pub mod glb;
pub mod mesh;
pub mod raster;
pub mod rat;
pub mod rig;
pub mod speech;

pub use glam::{Mat4, Quat, Vec3};
pub use rig::RigParams;
