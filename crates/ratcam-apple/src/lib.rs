//! Apple `RenderBackend`: the LivePortrait-class rig converted to Core ML
//! (tools/convert_coreml.py), run on the GPU through objc2.
//!
//! Per character, `prepare` runs the appearance extractor F and the motion
//! extractor M once and keeps F's 32×16×64×64 feature volume resident as an
//! `MLMultiArray`, reused for every frame. Per frame, `render` runs the warp
//! W and decoder G, either fused (one Core ML call) or split (two calls, so
//! each stage can be timed).
//!
//! The Neural Engine is not used by default: on the M5 Max it compiled the
//! warp poorly or not at all (CPU fallback, >1 s) and was 2.3× slower than the
//! GPU on the decoder. `ComputeUnits` stays a runtime option for re-testing.

#[cfg(target_vendor = "apple")]
mod coreml;
#[cfg(target_vendor = "apple")]
pub use coreml::{AppleBackend, AppleOptions, ComputeUnits};

/// On non-Apple hosts the crate builds empty so the workspace still compiles.
#[cfg(not(target_vendor = "apple"))]
pub fn unavailable() -> &'static str {
    "ratcam-apple needs macOS"
}
