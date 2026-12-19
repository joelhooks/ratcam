//! ratcam-core: a small avatar "game engine" for a neural-rendered character.
//!
//! Layers, top to bottom:
//! - [`behaviour`]: fixed-step (120 Hz) sim — animation state machine,
//!   valence×arousal emotion blend space, additive procedural layers.
//! - [`rig`]: the named control surface (`RigParams`) every other layer
//!   speaks, and that an editor binds to.
//! - [`kp`]: rig params → implicit keypoints (pose, blendshapes, stitching).
//! - [`backend`]: the `RenderBackend` seam (Apple today, CUDA/remote later).
//! - [`character`], [`perf`]: character packs and scripted performances as data.
//! - [`timing`]: per-stage frame-budget accounting.

pub mod backend;
pub mod behaviour;
pub mod character;
pub mod director;
pub mod kp;
pub mod perf;
pub mod rig;
pub mod timing;

pub use backend::{Frame, RenderBackend};
pub use character::CharacterPack;
pub use perf::Performance;
pub use rig::{Channel, RigParams};
