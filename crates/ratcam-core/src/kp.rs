//! Implicit-keypoint math for LivePortrait-class rigs (pure Rust, no GPU).
//!
//! The renderer only needs two 21×3 keypoint sets per frame: the source
//! keypoints (fixed per character) and the driving keypoints. Turning rig
//! params into driving keypoints is a few hundred flops: pose rotation,
//! expression blendshapes and the stitching MLP.

use crate::character::CharacterPack;
use crate::rig::{Channel, RigParams};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const NUM_KP: usize = 21;
pub type Kp = [[f64; 3]; NUM_KP];

/// Raw motion-extractor outputs, as a backend returns them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MotionRaw {
    pub kp: Vec<f32>,    // 63
    pub exp: Vec<f32>,   // 63
    pub pitch: Vec<f32>, // 66 bins
    pub yaw: Vec<f32>,   // 66 bins
    pub roll: Vec<f32>,  // 66 bins
    pub t: Vec<f32>,     // 3
    pub scale: f32,
}

/// Decoded source motion: canonical keypoints, expression, pose, scale, shift.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceInfo {
    pub pitch: f64,
    pub yaw: f64,
    pub roll: f64,
    pub t: [f64; 3],
    pub exp: Kp,
    pub scale: f64,
    pub kp: Kp,
}

fn headpose_to_degree(bins: &[f32]) -> f64 {
    let m = bins.iter().cloned().fold(f32::MIN, f32::max) as f64;
    let e: Vec<f64> = bins.iter().map(|&v| (v as f64 - m).exp()).collect();
    let s: f64 = e.iter().sum();
    e.iter().enumerate().map(|(i, v)| v / s * i as f64).sum::<f64>() * 3.0 - 97.5
}

fn to_kp(v: &[f32]) -> Kp {
    let mut k = [[0.0; 3]; NUM_KP];
    for i in 0..NUM_KP {
        for a in 0..3 {
            k[i][a] = v[i * 3 + a] as f64;
        }
    }
    k
}

impl SourceInfo {
    pub fn from_raw(r: &MotionRaw) -> Result<SourceInfo> {
        if r.kp.len() != 63 || r.exp.len() != 63 || r.pitch.len() != 66 || r.t.len() < 3 {
            bail!("motion output has unexpected shapes");
        }
        Ok(SourceInfo {
            pitch: headpose_to_degree(&r.pitch),
            yaw: headpose_to_degree(&r.yaw),
            roll: headpose_to_degree(&r.roll),
            t: [r.t[0] as f64, r.t[1] as f64, r.t[2] as f64],
            exp: to_kp(&r.exp),
            scale: r.scale as f64,
            kp: to_kp(&r.kp),
        })
    }
}

/// Same convention as LivePortrait's get_rotation_matrix (returns Rᵀ).
pub fn rotation_matrix(pitch_deg: f64, yaw_deg: f64, roll_deg: f64) -> [[f64; 3]; 3] {
    let (x, y, z) = (pitch_deg.to_radians(), yaw_deg.to_radians(), roll_deg.to_radians());
    let rx = [[1.0, 0.0, 0.0], [0.0, x.cos(), -x.sin()], [0.0, x.sin(), x.cos()]];
    let ry = [[y.cos(), 0.0, y.sin()], [0.0, 1.0, 0.0], [-y.sin(), 0.0, y.cos()]];
    let rz = [[z.cos(), -z.sin(), 0.0], [z.sin(), z.cos(), 0.0], [0.0, 0.0, 1.0]];
    let mul = |a: [[f64; 3]; 3], b: [[f64; 3]; 3]| {
        let mut o = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                o[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
            }
        }
        o
    };
    let r = mul(mul(rz, ry), rx);
    let mut t = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            t[i][j] = r[j][i];
        }
    }
    t
}

/// Eqn. 2 of the paper: s · (x_c R + exp) + t, with tz dropped.
pub fn transform_kp(src: &SourceInfo, pitch: f64, yaw: f64, roll: f64, exp: &Kp) -> Kp {
    let r = rotation_matrix(pitch, yaw, roll);
    let mut o = [[0.0; 3]; NUM_KP];
    for i in 0..NUM_KP {
        for j in 0..3 {
            let v: f64 = (0..3).map(|k| src.kp[i][k] * r[k][j]).sum::<f64>() + exp[i][j];
            o[i][j] = v * src.scale;
        }
        o[i][0] += src.t[0];
        o[i][1] += src.t[1];
    }
    o
}

/// The stitching MLP (126 → 65), loaded from stitching.bin written by
/// tools/convert_coreml.py.
#[derive(Clone, Debug)]
pub struct Mlp {
    layers: Vec<(usize, usize, Vec<f64>, Vec<f64>)>, // rows, cols, W (row-major), b
}

impl Mlp {
    pub fn load(path: &Path) -> Result<Mlp> {
        let b = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        if b.len() < 12 || &b[..8] != b"RCMLP1\0\0" {
            bail!("{} is not a ratcam MLP file", path.display());
        }
        let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
        let f32s = |o: usize, n: usize| (0..n).map(|i| f32::from_le_bytes(b[o + 4 * i..o + 4 * i + 4].try_into().unwrap()) as f64).collect::<Vec<_>>();
        let n = u32_at(8);
        let mut o = 12;
        let mut layers = vec![];
        for _ in 0..n {
            let (r, c) = (u32_at(o), u32_at(o + 4));
            o += 8;
            let w = f32s(o, r * c);
            o += 4 * r * c;
            let bb = f32s(o, r);
            o += 4 * r;
            layers.push((r, c, w, bb));
        }
        Ok(Mlp { layers })
    }

    pub fn run(&self, x: &[f64]) -> Vec<f64> {
        let mut x = x.to_vec();
        let n = self.layers.len();
        for (li, (r, c, w, b)) in self.layers.iter().enumerate() {
            let mut y = b.clone();
            for i in 0..*r {
                let row = &w[i * c..(i + 1) * c];
                y[i] += row.iter().zip(&x).map(|(a, b)| a * b).sum::<f64>();
                if li + 1 < n {
                    y[i] = y[i].max(0.0);
                }
            }
            x = y;
        }
        x
    }
}

pub fn stitch(mlp: &Mlp, kp_s: &Kp, kp_d: &Kp) -> Kp {
    let mut feat = Vec::with_capacity(126);
    kp_s.iter().chain(kp_d.iter()).for_each(|p| feat.extend_from_slice(p));
    let d = mlp.run(&feat);
    let mut out = *kp_d;
    for i in 0..NUM_KP {
        for a in 0..3 {
            out[i][a] += d[i * 3 + a];
        }
        out[i][0] += d[63];
        out[i][1] += d[64];
    }
    out
}

/// Character + source motion + stitching: everything needed to turn rig
/// params into driving keypoints.
pub struct RigSolver {
    pub source: SourceInfo,
    pub kp_source: Kp,
    controls: Vec<(Channel, Vec<crate::character::KpDelta>)>,
    mlp: Mlp,
}

impl RigSolver {
    pub fn new(pack: &CharacterPack, source: SourceInfo, mlp: Mlp) -> RigSolver {
        let kp_source = transform_kp(&source, source.pitch, source.yaw, source.roll, &source.exp);
        let controls = pack
            .rig
            .controls
            .iter()
            .filter_map(|(k, v)| Channel::from_name(k).map(|c| (c, v.clone())))
            .collect();
        RigSolver { source, kp_source, controls, mlp }
    }

    pub fn driving(&self, r: &RigParams) -> Kp {
        let mut e = self.source.exp;
        for (c, deltas) in &self.controls {
            let v = r.get(*c) as f64;
            if v != 0.0 {
                for &(k, ax, coef) in deltas {
                    e[k][ax] += v * coef;
                }
            }
        }
        let s = &self.source;
        let kd = transform_kp(
            s,
            s.pitch + r.get(Channel::HeadPitch) as f64,
            s.yaw + r.get(Channel::HeadYaw) as f64,
            s.roll + r.get(Channel::HeadRoll) as f64,
            &e,
        );
        stitch(&self.mlp, &self.kp_source, &kd)
    }
}

pub fn flatten_f32(k: &Kp) -> [f32; 63] {
    let mut o = [0.0f32; 63];
    for i in 0..NUM_KP {
        for a in 0..3 {
            o[i * 3 + a] = k[i][a] as f32;
        }
    }
    o
}
