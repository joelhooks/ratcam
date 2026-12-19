//! Emotion blend space (valence × arousal → rig controls) and expression presets.

use crate::rig::RigParams;

/// The emotional part of the rig: everything except gaze and head yaw/pitch.
#[derive(Clone, Copy, Debug)]
pub struct Affect {
    pub lids: f32,
    pub ear_rotate: f32,
    pub ear_flatten: f32,
    pub whisker_sweep: f32,
    pub whisker_fan: f32,
    pub whisking: f32,
    pub nose_twitch: f32,
    pub jaw_open: f32,
    pub bruxing: f32,
    pub eye_boggle: f32,
    pub cheek_puff: f32,
    pub head_pitch: f32,
}

impl Affect {
    const fn new(lids: f32, ear_rotate: f32, ear_flatten: f32, whisker_sweep: f32, whisker_fan: f32, whisking: f32, nose_twitch: f32, jaw_open: f32, bruxing: f32, eye_boggle: f32, cheek_puff: f32, head_pitch: f32) -> Affect {
        Affect { lids, ear_rotate, ear_flatten, whisker_sweep, whisker_fan, whisking, nose_twitch, jaw_open, bruxing, eye_boggle, cheek_puff, head_pitch }
    }
    fn arr(&self) -> [f32; 12] {
        [self.lids, self.ear_rotate, self.ear_flatten, self.whisker_sweep, self.whisker_fan, self.whisking, self.nose_twitch, self.jaw_open, self.bruxing, self.eye_boggle, self.cheek_puff, self.head_pitch]
    }
    fn from_arr(a: [f32; 12]) -> Affect {
        Affect::new(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11])
    }
    pub fn apply(&self, r: &mut RigParams) {
        r.lids = self.lids;
        r.ear_rotate = self.ear_rotate;
        r.ear_flatten = self.ear_flatten;
        r.whisker_sweep = self.whisker_sweep;
        r.whisker_fan = self.whisker_fan;
        r.whisking = self.whisking;
        r.nose_twitch = self.nose_twitch;
        r.jaw_open = self.jaw_open;
        r.bruxing = self.bruxing;
        r.eye_boggle = self.eye_boggle;
        r.cheek_puff = self.cheek_puff;
        r.head_pitch = self.head_pitch;
    }
}

/// Anchors in (valence, arousal), each in -1..1.
pub const ANCHORS: [(&str, f32, f32, Affect); 7] = [
    ("neutral", 0.0, 0.0, Affect::new(0.12, 0.2, 0.0, 0.0, 0.5, 0.0, 0.25, 0.0, 0.0, 0.0, 0.0, 0.0)),
    ("happy", 0.9, 0.6, Affect::new(0.32, 0.35, 0.0, 0.1, 0.6, 0.0, 0.2, 0.04, 0.9, 0.6, 0.25, 4.0)),
    ("content", 0.9, -0.6, Affect::new(0.5, 0.1, 0.1, -0.1, 0.4, 0.0, 0.1, 0.0, 0.35, 0.1, 0.15, -2.0)),
    ("annoyed", -0.9, 0.7, Affect::new(0.42, -1.0, 0.95, -0.6, 0.25, 0.0, 0.5, 0.08, 0.0, 0.0, 0.0, -6.0)),
    ("sad", -0.9, -0.6, Affect::new(0.45, -0.4, 0.45, -0.3, 0.2, 0.0, 0.05, 0.0, 0.0, 0.0, 0.0, -12.0)),
    ("alert", 0.0, 1.0, Affect::new(0.0, 1.0, 0.0, 0.5, 0.95, 0.6, 0.95, 0.0, 0.0, 0.3, 0.0, 6.0)),
    ("sleepy", 0.0, -1.0, Affect::new(0.78, -0.1, 0.25, -0.2, 0.15, 0.0, 0.05, 0.0, 0.0, 0.0, 0.0, -9.0)),
];

/// Shepard (inverse-distance) blend of the anchors at (valence, arousal).
pub fn blend(valence: f32, arousal: f32) -> Affect {
    let mut acc = [0.0f32; 12];
    let mut wsum = 0.0;
    for (_, v, a, aff) in ANCHORS.iter() {
        let d2 = (v - valence).powi(2) + (a - arousal).powi(2);
        let w = 1.0 / (d2 * d2 + 1e-4);
        wsum += w;
        for (o, x) in acc.iter_mut().zip(aff.arr()) {
            *o += w * x;
        }
    }
    acc.iter_mut().for_each(|x| *x /= wsum);
    Affect::from_arr(acc)
}

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    /// Where it sits in the blend space (so selecting it moves the puck).
    pub va: (f32, f32),
    pub make: fn() -> RigParams,
}

pub const PRESETS: [Preset; 7] = [
    Preset { id: "neutral", label: "NEUTRAL", va: (0.0, 0.0), make: || RigParams::default() },
    Preset {
        id: "eye-contact",
        label: "EYE CONTACT",
        va: (0.2, 0.2),
        make: || RigParams { lids: 0.05, ear_rotate: 0.5, whisker_fan: 0.6, nose_twitch: 0.3, eye_boggle: 0.1, ..Default::default() },
    },
    Preset {
        id: "thinking",
        label: "THINKING LOOK-AWAY",
        va: (0.0, -0.3),
        make: || RigParams { gaze_yaw: 28.0, gaze_pitch: 18.0, head_roll: 6.0, lids: 0.32, ear_rotate: 0.0, whisker_sweep: -0.2, whisker_fan: 0.3, nose_twitch: 0.1, ..Default::default() },
    },
    Preset {
        id: "happy-bruxing",
        label: "HAPPY BRUXING",
        va: (0.9, 0.6),
        make: || RigParams { lids: 0.35, ear_rotate: 0.35, bruxing: 1.0, eye_boggle: 0.75, cheek_puff: 0.3, whisker_fan: 0.6, head_pitch: 4.0, ..Default::default() },
    },
    Preset {
        id: "curious-whisking",
        label: "CURIOUS WHISKING",
        va: (0.3, 0.9),
        make: || RigParams { head_roll: 14.0, head_pitch: 6.0, gaze_yaw: -10.0, lids: 0.0, ear_rotate: 1.0, whisker_sweep: 0.5, whisker_fan: 1.0, whisking: 0.8, nose_twitch: 1.0, eye_boggle: 0.25, ..Default::default() },
    },
    Preset {
        id: "ears-back-annoyed",
        label: "EARS-BACK ANNOYED",
        va: (-0.9, 0.7),
        make: || RigParams { lids: 0.45, ear_rotate: -1.0, ear_flatten: 1.0, whisker_sweep: -0.7, whisker_fan: 0.2, nose_twitch: 0.55, head_pitch: -6.0, jaw_open: 0.08, ..Default::default() },
    },
    Preset {
        id: "smug-crown-adjust",
        label: "SMUG CROWN ADJUST",
        va: (0.7, -0.2),
        make: || RigParams { head_roll: -11.0, head_pitch: 9.0, gaze_yaw: -16.0, gaze_pitch: 6.0, head_follow: 0.15, lids: 0.48, ear_rotate: 0.3, whisker_sweep: 0.25, whisker_fan: 0.7, cheek_puff: 0.35, bruxing: 0.2, ..Default::default() },
    },
];
