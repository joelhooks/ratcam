//! The renderer seam. A `RenderBackend` is a swappable neural renderer:
//! Apple (Core ML on the GPU) today, CUDA/TensorRT later, or a remote render
//! node that receives `RenderRequest`s over the network and returns
//! timestamped frames. The engine never knows which one it is talking to.

use crate::kp::{Kp, MotionRaw};
use crate::rig::RigParams;
use crate::timing::FrameBudget;
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// An RGB8 frame.
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    /// Presentation time in seconds on the performance clock.
    pub pts: f64,
}

impl Frame {
    pub fn new(width: u32, height: u32) -> Frame {
        Frame { width, height, rgb: vec![0; (width * height * 3) as usize], pts: 0.0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackendInfo {
    pub name: String,
    /// e.g. "Core ML / GPU", "TensorRT / RTX PRO 6000", "remote:render-node-1".
    pub device: String,
    pub output_size: u32,
}

pub trait RenderBackend {
    fn info(&self) -> BackendInfo;

    /// Run once per character: compute and cache the appearance features of
    /// the 256×256 source image, and return its raw motion (keypoints, pose).
    fn prepare(&mut self, source_rgb_256: &[u8], budget: &mut FrameBudget) -> Result<MotionRaw>;

    /// Render one frame from source and driving keypoints.
    fn render(&mut self, kp_source: &Kp, kp_driving: &Kp, out: &mut Frame, budget: &mut FrameBudget) -> Result<()>;
}

/// What a remote render node receives per frame (placement seam; the wire
/// transport is not built in this phase). Rig params travel instead of
/// keypoints so a node can re-solve with its own character pack copy.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RenderRequest {
    pub seq: u64,
    pub pts: f64,
    pub character: String,
    pub rig: RigParams,
}

/// Where rendering happens. Chosen at runtime, not at build time.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Placement {
    Local { backend: String },
    Remote { node: String, backend: String },
}

/// A CPU stand-in renderer: draws the driving keypoints over a grey frame.
/// Used by tests and on machines without a neural backend.
pub struct NullBackend {
    pub size: u32,
}

impl RenderBackend for NullBackend {
    fn info(&self) -> BackendInfo {
        BackendInfo { name: "null".into(), device: "cpu".into(), output_size: self.size }
    }

    fn prepare(&mut self, _source: &[u8], _budget: &mut FrameBudget) -> Result<MotionRaw> {
        // A neutral, frontal face: canonical keypoints on a ring, no expression.
        let mut kp = vec![0.0f32; 63];
        for i in 0..21 {
            let a = i as f32 / 21.0 * std::f32::consts::TAU;
            kp[i * 3] = 0.4 * a.cos();
            kp[i * 3 + 1] = 0.4 * a.sin();
        }
        let mut bins = vec![-10.0f32; 66];
        bins[32] = 10.0;
        bins[33] = 10.0; // ≈ 0°
        Ok(MotionRaw { kp, exp: vec![0.0; 63], pitch: bins.clone(), yaw: bins.clone(), roll: bins, t: vec![0.0; 3], scale: 1.0 })
    }

    fn render(&mut self, _kp_s: &Kp, kp_d: &Kp, out: &mut Frame, budget: &mut FrameBudget) -> Result<()> {
        let t = budget.start();
        let s = self.size;
        if out.width != s || out.height != s {
            *out = Frame::new(s, s);
        }
        out.rgb.iter_mut().for_each(|p| *p = 48);
        for p in kp_d {
            let x = ((p[0] * 0.5 + 0.5) * s as f64) as i64;
            let y = ((p[1] * 0.5 + 0.5) * s as f64) as i64;
            for dy in -3..=3 {
                for dx in -3..=3 {
                    let (xx, yy) = (x + dx, y + dy);
                    if xx >= 0 && yy >= 0 && xx < s as i64 && yy < s as i64 {
                        let o = ((yy as u32 * s + xx as u32) * 3) as usize;
                        out.rgb[o..o + 3].copy_from_slice(&[255, 200, 64]);
                    }
                }
            }
        }
        budget.stop("null_render", t);
        Ok(())
    }
}
