//! The TD rig control set.
//!
//! TODO(unify): `ratcam-core::rig::RigParams` is the 10-channel surface the 2D neural
//! renderer uses (head pitch/yaw/roll, gaze x/y, blink, jaw, ears, smile, nose). This struct
//! is the richer 3D control set. [`RigParams::to_core_channels`] maps it onto the core
//! channel names so a performance file or the behaviour sim can drive both renderers. When
//! the td-editor branch merges, replace the string map with `ratcam_core::rig::RigParams`.

use serde::{Deserialize, Serialize};

/// One set of rig controls. Angles are degrees; everything else is unitless.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct RigParams {
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub head_roll: f32,
    /// Eye aim, degrees, relative to each eye's rest direction.
    pub gaze_yaw: f32,
    pub gaze_pitch: f32,
    /// How much the head turns with the gaze, 0..1.
    pub head_follow: f32,
    /// Eyelid closure 0 (open) .. 1 (shut). Blinks add on top.
    pub lids: f32,
    /// Ear rotate -1 (swung back/out) .. 1 (cupped forward).
    pub ear_rotate: f32,
    /// Ear flatten 0..1 (pinned back against the skull).
    pub ear_flatten: f32,
    /// Whisker sweep -1 (back) .. 1 (forward).
    pub whisker_sweep: f32,
    /// Whisker fan 0 (bunched) .. 1 (spread).
    pub whisker_fan: f32,
    /// Whisking: a fast sweep oscillation, 0..1 amplitude.
    pub whisking: f32,
    /// Nose twitch amplitude 0..1.
    pub nose_twitch: f32,
    /// Jaw open 0..1.
    pub jaw_open: f32,
    /// Bruxing (tooth grinding, happy rat) amplitude 0..1.
    pub bruxing: f32,
    /// Eye boggle (globe pushes out), 0..1.
    pub eye_boggle: f32,
    /// Cheek puff 0..1.
    pub cheek_puff: f32,
    pub arm_l_raise: f32,
    pub arm_l_out: f32,
    pub arm_l_turn: f32,
    pub paw_l_bend: f32,
    pub paw_l_curl: f32,
    pub arm_r_raise: f32,
    pub arm_r_out: f32,
    pub arm_r_turn: f32,
    pub paw_r_bend: f32,
    pub paw_r_curl: f32,
    pub show_arms: bool,
    /// Auto blink on/off.
    pub auto_blink: bool,
}

impl Default for RigParams {
    fn default() -> Self {
        RigParams {
            head_yaw: 0.0,
            head_pitch: 0.0,
            head_roll: 0.0,
            gaze_yaw: 0.0,
            gaze_pitch: 0.0,
            head_follow: 0.3,
            lids: 0.12,
            ear_rotate: 0.2,
            ear_flatten: 0.0,
            whisker_sweep: 0.0,
            whisker_fan: 0.5,
            whisking: 0.0,
            nose_twitch: 0.25,
            jaw_open: 0.0,
            bruxing: 0.0,
            eye_boggle: 0.0,
            cheek_puff: 0.0,
            arm_l_raise: 0.0,
            arm_l_out: 0.0,
            arm_l_turn: 0.0,
            paw_l_bend: 0.0,
            paw_l_curl: 0.0,
            arm_r_raise: 0.0,
            arm_r_out: 0.0,
            arm_r_turn: 0.0,
            paw_r_bend: 0.0,
            paw_r_curl: 0.0,
            show_arms: true,
            auto_blink: true,
        }
    }
}

/// A named slider channel, so the editor can build its board from data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctl {
    Lids,
    EarRotate,
    EarFlatten,
    WhiskerSweep,
    WhiskerFan,
    Whisking,
    NoseTwitch,
    JawOpen,
    Bruxing,
    EyeBoggle,
    CheekPuff,
    HeadRoll,
    HeadFollow,
}

impl Ctl {
    pub const BOARD: [Ctl; 13] = [
        Ctl::Lids,
        Ctl::EarRotate,
        Ctl::EarFlatten,
        Ctl::WhiskerSweep,
        Ctl::WhiskerFan,
        Ctl::Whisking,
        Ctl::NoseTwitch,
        Ctl::JawOpen,
        Ctl::Bruxing,
        Ctl::EyeBoggle,
        Ctl::CheekPuff,
        Ctl::HeadRoll,
        Ctl::HeadFollow,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Ctl::Lids => "EYELIDS",
            Ctl::EarRotate => "EAR ROTATE",
            Ctl::EarFlatten => "EAR FLATTEN",
            Ctl::WhiskerSweep => "WHISKER SWEEP",
            Ctl::WhiskerFan => "WHISKER FAN",
            Ctl::Whisking => "WHISKING",
            Ctl::NoseTwitch => "NOSE TWITCH",
            Ctl::JawOpen => "JAW OPEN",
            Ctl::Bruxing => "BRUXING",
            Ctl::EyeBoggle => "EYE BOGGLE",
            Ctl::CheekPuff => "CHEEK PUFF",
            Ctl::HeadRoll => "HEAD ROLL",
            Ctl::HeadFollow => "HEAD FOLLOW",
        }
    }
    /// The `RigParams` field (and `rig.set` param) this control drives.
    pub fn field(self) -> &'static str {
        match self {
            Ctl::Lids => "lids",
            Ctl::EarRotate => "ear_rotate",
            Ctl::EarFlatten => "ear_flatten",
            Ctl::WhiskerSweep => "whisker_sweep",
            Ctl::WhiskerFan => "whisker_fan",
            Ctl::Whisking => "whisking",
            Ctl::NoseTwitch => "nose_twitch",
            Ctl::JawOpen => "jaw_open",
            Ctl::Bruxing => "bruxing",
            Ctl::EyeBoggle => "eye_boggle",
            Ctl::CheekPuff => "cheek_puff",
            Ctl::HeadRoll => "head_roll",
            Ctl::HeadFollow => "head_follow",
        }
    }
    pub fn range(self) -> (f32, f32) {
        match self {
            Ctl::EarRotate | Ctl::WhiskerSweep => (-1.0, 1.0),
            Ctl::HeadRoll => (-30.0, 30.0),
            _ => (0.0, 1.0),
        }
    }
    pub fn get(self, r: &RigParams) -> f32 {
        match self {
            Ctl::Lids => r.lids,
            Ctl::EarRotate => r.ear_rotate,
            Ctl::EarFlatten => r.ear_flatten,
            Ctl::WhiskerSweep => r.whisker_sweep,
            Ctl::WhiskerFan => r.whisker_fan,
            Ctl::Whisking => r.whisking,
            Ctl::NoseTwitch => r.nose_twitch,
            Ctl::JawOpen => r.jaw_open,
            Ctl::Bruxing => r.bruxing,
            Ctl::EyeBoggle => r.eye_boggle,
            Ctl::CheekPuff => r.cheek_puff,
            Ctl::HeadRoll => r.head_roll,
            Ctl::HeadFollow => r.head_follow,
        }
    }
    pub fn set(self, r: &mut RigParams, v: f32) {
        let (lo, hi) = self.range();
        let v = v.clamp(lo, hi);
        match self {
            Ctl::Lids => r.lids = v,
            Ctl::EarRotate => r.ear_rotate = v,
            Ctl::EarFlatten => r.ear_flatten = v,
            Ctl::WhiskerSweep => r.whisker_sweep = v,
            Ctl::WhiskerFan => r.whisker_fan = v,
            Ctl::Whisking => r.whisking = v,
            Ctl::NoseTwitch => r.nose_twitch = v,
            Ctl::JawOpen => r.jaw_open = v,
            Ctl::Bruxing => r.bruxing = v,
            Ctl::EyeBoggle => r.eye_boggle = v,
            Ctl::CheekPuff => r.cheek_puff = v,
            Ctl::HeadRoll => r.head_roll = v,
            Ctl::HeadFollow => r.head_follow = v,
        }
    }
}

/// One built-in forearm and paw, in the rat's own left/right frame.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Arm {
    pub raise: f32,
    pub out: f32,
    pub turn: f32,
    pub bend: f32,
    pub curl: f32,
}

/// The evaluated pose: controls plus procedural layers at time `t`.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Pose {
    #[serde(default)]
    pub arms: Option<[Arm; 2]>,
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub head_roll: f32,
    pub gaze_yaw: f32,
    pub gaze_pitch: f32,
    pub lid_close: f32,
    pub ear_rotate: f32,
    pub ear_flatten: f32,
    pub whisker_sweep: f32,
    pub whisker_fan: f32,
    pub nose_offset: f32,
    pub jaw_deg: f32,
    pub jaw_slide: f32,
    pub boggle: f32,
    pub cheek_puff: f32,
}

impl RigParams {
    /// Evaluate the procedural layers at time `t` seconds.
    pub fn pose(&self, t: f64) -> Pose {
        use std::f64::consts::TAU;
        let tf = t;
        // Bruxing: ~9 Hz grind with a slower chatter envelope; boggle rides along.
        let env = 0.65 + 0.35 * (tf * TAU * 0.7).sin().abs();
        let grind = (tf * TAU * 9.0).sin() as f32 * self.bruxing * env as f32;
        // Nose twitch: ~6 Hz with irregularity.
        let twitch = ((tf * TAU * 6.0).sin() * 0.7 + (tf * TAU * 9.7).sin() * 0.3) as f32 * self.nose_twitch;
        // Whisking: ~8 Hz sweep.
        let whisk = (tf * TAU * 8.0).sin() as f32 * self.whisking;
        // Auto blink: a 140 ms blink every ~3.7 s, plus a double blink sometimes.
        let mut blink = 0.0f32;
        if self.auto_blink {
            let period = 3.7;
            let ph = tf.rem_euclid(period);
            let one = |p: f64| -> f32 {
                if (0.0..0.14).contains(&p) { (1.0 - ((p / 0.07) - 1.0).abs()) as f32 } else { 0.0 }
            };
            blink = one(ph).max(if (tf / period).floor() as i64 % 3 == 2 { one(ph - 0.25) } else { 0.0 });
        }
        let follow = self.head_follow.clamp(0.0, 1.0);
        Pose {
            arms: self.show_arms.then_some([
                Arm { raise: self.arm_l_raise, out: self.arm_l_out, turn: self.arm_l_turn, bend: self.paw_l_bend, curl: self.paw_l_curl },
                Arm { raise: self.arm_r_raise, out: self.arm_r_out, turn: self.arm_r_turn, bend: self.paw_r_bend, curl: self.paw_r_curl },
            ]),
            head_yaw: self.head_yaw + self.gaze_yaw * follow,
            head_pitch: self.head_pitch + self.gaze_pitch * follow,
            head_roll: self.head_roll,
            gaze_yaw: self.gaze_yaw * (1.0 - follow * 0.8),
            gaze_pitch: self.gaze_pitch * (1.0 - follow * 0.8),
            lid_close: self.lids.max(blink).clamp(0.0, 1.0),
            ear_rotate: self.ear_rotate,
            ear_flatten: self.ear_flatten,
            whisker_sweep: (self.whisker_sweep + whisk * 0.6).clamp(-1.6, 1.6),
            whisker_fan: self.whisker_fan,
            nose_offset: twitch,
            jaw_deg: self.jaw_open * 26.0 + self.bruxing * 2.5 + grind * 2.0,
            jaw_slide: grind * 0.012,
            boggle: (self.eye_boggle + self.bruxing * 0.35 * (0.5 + 0.5 * (tf * TAU * 1.3).sin()) as f32).clamp(0.0, 1.0),
            cheek_puff: self.cheek_puff,
        }
    }

    /// Map onto `ratcam-core`'s channel names (see the module TODO).
    pub fn to_core_channels(&self) -> Vec<(&'static str, f32)> {
        vec![
            ("head_pitch", self.head_pitch),
            ("head_yaw", self.head_yaw),
            ("head_roll", self.head_roll),
            ("gaze_x", self.gaze_yaw / 35.0),
            ("gaze_y", self.gaze_pitch / 35.0),
            ("blink", self.lids),
            ("jaw", self.jaw_open),
            ("ears", self.ear_rotate - self.ear_flatten),
            ("smile", self.bruxing.max(self.cheek_puff * 0.5)),
            ("nose", self.nose_twitch),
        ]
    }
}
