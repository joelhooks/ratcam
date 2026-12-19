//! Character packs: everything that makes a character, as data.
//!
//! ```text
//! characters/<name>/
//!   character.json     crop, rig controls (keypoint deltas), limits, emotion map, behaviour tuning
//!   reference.png      the art
//!   source_256.png     the network input (built by tools/build_pack.py)
//!   cache/             appearance features + source motion, written on first load (gitignored)
//! ```

use crate::rig::{Channel, RigLimits, RigParams};
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub size: u32,
    #[serde(default)]
    pub note: String,
}

/// One keypoint delta: (keypoint index 0..21, axis 0..3, coefficient per unit of control).
pub type KpDelta = (usize, usize, f64);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RigSpec {
    #[serde(default)]
    pub note: String,
    /// Control name → keypoint deltas. Linear blendshapes on LivePortrait's
    /// implicit-keypoint expression offsets, calibrated per character.
    pub controls: BTreeMap<String, Vec<KpDelta>>,
    pub limits: RigLimits,
    #[serde(default)]
    pub findings: Vec<String>,
}

/// A point in the valence × arousal blend space with the pose it contributes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmotionAnchor {
    pub name: String,
    pub valence: f32,
    pub arousal: f32,
    /// Additive pose offsets by channel name.
    #[serde(default)]
    pub pose: BTreeMap<String, f32>,
    /// Bruxing (tooth-chatter) intensity 0..1; rats brux when content/happy.
    #[serde(default)]
    pub brux: f32,
    /// Eye boggle intensity 0..1 (eyes vibrating in and out, with bruxing).
    #[serde(default)]
    pub boggle: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmotionMap {
    /// RBF width in valence/arousal units.
    #[serde(default = "default_sigma")]
    pub sigma: f32,
    pub anchors: Vec<EmotionAnchor>,
}
fn default_source_image() -> String {
    "source_256.png".into()
}
fn default_sigma() -> f32 {
    0.45
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CharacterPack {
    pub name: String,
    pub reference: String,
    #[serde(default = "default_source_image")]
    pub source_image: String,
    #[serde(default)]
    pub note: String,
    pub crop: Crop,
    pub model: String,
    pub rig: RigSpec,
    pub emotion: EmotionMap,
    #[serde(default)]
    pub behaviour: crate::behaviour::Tuning,
    #[serde(skip)]
    pub dir: PathBuf,
}

impl CharacterPack {
    /// Load from a pack directory or a character.json path.
    pub fn load(path: &Path) -> Result<CharacterPack> {
        let json = if path.is_dir() { path.join("character.json") } else { path.to_path_buf() };
        let text = std::fs::read_to_string(&json).with_context(|| format!("reading {}", json.display()))?;
        let mut p: CharacterPack = serde_json::from_str(&text).with_context(|| format!("parsing {}", json.display()))?;
        p.dir = json.parent().unwrap_or(Path::new(".")).to_path_buf();
        for name in p.rig.controls.keys() {
            Channel::from_name(name).ok_or_else(|| anyhow!("rig control {name} is not a channel"))?;
        }
        Ok(p)
    }

    pub fn source_image_path(&self) -> PathBuf {
        self.dir.join(&self.source_image)
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.dir.join("cache")
    }

    /// Emotion blend: Gaussian-RBF weights over anchors, normalised. Returns
    /// (pose offsets, brux, boggle, per-anchor weights).
    pub fn blend_emotion(&self, valence: f32, arousal: f32) -> (RigParams, f32, f32, Vec<(String, f32)>) {
        let s2 = 2.0 * self.emotion.sigma * self.emotion.sigma;
        let ws: Vec<f32> = self
            .emotion
            .anchors
            .iter()
            .map(|a| {
                let d2 = (a.valence - valence).powi(2) + (a.arousal - arousal).powi(2);
                (-d2 / s2).exp()
            })
            .collect();
        let sum: f32 = ws.iter().sum::<f32>().max(1e-6);
        let mut pose = RigParams::ZERO;
        let (mut brux, mut boggle) = (0.0, 0.0);
        let mut named = vec![];
        for (a, w) in self.emotion.anchors.iter().zip(ws) {
            let w = w / sum;
            for (k, v) in &a.pose {
                if let Some(c) = Channel::from_name(k) {
                    pose.add(c, v * w);
                }
            }
            brux += a.brux * w;
            boggle += a.boggle * w;
            named.push((a.name.clone(), w));
        }
        (pose, brux, boggle, named)
    }
}

/// Minimal PNG → RGB8 loader (the network input is a plain 8-bit PNG).
pub fn load_rgb_png(path: &Path) -> Result<(u32, u32, Vec<u8>)> {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?));
    let mut reader = dec.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| anyhow!("png too large"))?];
    let info = reader.next_frame(&mut buf)?;
    let (w, h) = (info.width, info.height);
    let rgb = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgb, png::BitDepth::Eight) => buf[..(w * h * 3) as usize].to_vec(),
        (png::ColorType::Rgba, png::BitDepth::Eight) => buf[..(w * h * 4) as usize].chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
        other => return Err(anyhow!("unsupported png format {other:?} in {}", path.display())),
    };
    Ok((w, h, rgb))
}

pub fn write_rgb_png(path: &Path, w: u32, h: u32, rgb: &[u8]) -> Result<()> {
    let f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut e = png::Encoder::new(f, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()?.write_image_data(rgb)?;
    Ok(())
}
