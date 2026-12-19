//! Rig parameters: the small, named control surface between the behaviour
//! engine (or a performance file, or an editor) and a neural renderer.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Every channel the rig exposes. Head channels are degrees relative to the
/// character's reference pose (which looks down the lens). The rest are
/// unitless; the character pack maps them to keypoint deltas and limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    HeadPitch,
    HeadYaw,
    HeadRoll,
    GazeX,
    GazeY,
    Blink,
    Jaw,
    Ears,
    Smile,
    Nose,
}

impl Channel {
    pub const ALL: [Channel; 10] = [
        Channel::HeadPitch,
        Channel::HeadYaw,
        Channel::HeadRoll,
        Channel::GazeX,
        Channel::GazeY,
        Channel::Blink,
        Channel::Jaw,
        Channel::Ears,
        Channel::Smile,
        Channel::Nose,
    ];
    pub const COUNT: usize = 10;

    pub fn name(self) -> &'static str {
        match self {
            Channel::HeadPitch => "head_pitch",
            Channel::HeadYaw => "head_yaw",
            Channel::HeadRoll => "head_roll",
            Channel::GazeX => "gaze_x",
            Channel::GazeY => "gaze_y",
            Channel::Blink => "blink",
            Channel::Jaw => "jaw",
            Channel::Ears => "ears",
            Channel::Smile => "smile",
            Channel::Nose => "nose",
        }
    }

    pub fn from_name(s: &str) -> Option<Channel> {
        Channel::ALL.into_iter().find(|c| c.name() == s)
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn is_head(self) -> bool {
        matches!(self, Channel::HeadPitch | Channel::HeadYaw | Channel::HeadRoll)
    }
}

/// One rig pose. Plain data so it can be interpolated, serialised, sent to a
/// remote render node, or bound to editor sliders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RigParams(pub [f32; Channel::COUNT]);

impl RigParams {
    pub const ZERO: RigParams = RigParams([0.0; Channel::COUNT]);

    pub fn get(&self, c: Channel) -> f32 {
        self.0[c.index()]
    }
    pub fn set(&mut self, c: Channel, v: f32) {
        self.0[c.index()] = v;
    }
    pub fn add(&mut self, c: Channel, v: f32) {
        self.0[c.index()] += v;
    }
    pub fn add_all(&mut self, other: &RigParams) {
        for i in 0..Channel::COUNT {
            self.0[i] += other.0[i];
        }
    }
    pub fn scaled(&self, k: f32) -> RigParams {
        let mut o = *self;
        o.0.iter_mut().for_each(|v| *v *= k);
        o
    }
    pub fn lerp(a: &RigParams, b: &RigParams, t: f32) -> RigParams {
        let mut o = RigParams::ZERO;
        for i in 0..Channel::COUNT {
            o.0[i] = a.0[i] + (b.0[i] - a.0[i]) * t;
        }
        o
    }
    pub fn clamped(&self, limits: &RigLimits) -> RigParams {
        let mut o = *self;
        for c in Channel::ALL {
            if let Some([lo, hi]) = limits.0.get(c.name()) {
                o.set(c, o.get(c).clamp(*lo, *hi));
            }
        }
        o
    }
    /// Named view, for editors and logs.
    pub fn to_map(&self) -> BTreeMap<&'static str, f32> {
        Channel::ALL.into_iter().map(|c| (c.name(), self.get(c))).collect()
    }
}

/// Per-channel [min, max], keyed by channel name (from the character pack).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RigLimits(pub BTreeMap<String, [f32; 2]>);
