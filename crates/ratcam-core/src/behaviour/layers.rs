//! Procedural layers with timing rules worth testing: gaze and blinks.

use super::{Rng, Tuning};
use crate::perf::blink_shape;
use crate::rig::{Channel, RigParams};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaccadeKind {
    Shift,
    Micro,
}

/// Look-at with saccades. Angles are degrees relative to the lens
/// (yaw, pitch). The eyes jump (saccade) and the head follows more slowly,
/// taking `head_share` of the target; the eye-in-head remainder drives
/// gaze_x/gaze_y.
#[derive(Clone, Debug)]
pub struct GazeLayer {
    pub target: [f32; 2],
    fixation: [f32; 2],
    pub eye: [f32; 2],
    pub head: [f32; 2],
    sacc_from: [f32; 2],
    sacc_to: [f32; 2],
    sacc_t0: f64,
    sacc_dur: f64,
    next_micro_at: f64,
    /// (start time, amplitude deg, kind): every saccade, for tests and editors.
    pub saccades: Vec<(f64, f32, SaccadeKind)>,
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

impl GazeLayer {
    pub fn new(tu: &Tuning, rng: &mut Rng) -> GazeLayer {
        GazeLayer {
            target: [0.0; 2],
            fixation: [0.0; 2],
            eye: [0.0; 2],
            head: [0.0; 2],
            sacc_from: [0.0; 2],
            sacc_to: [0.0; 2],
            sacc_t0: -1.0,
            sacc_dur: 0.0,
            next_micro_at: rng.range(tu.micro_saccade_s) as f64,
            saccades: vec![],
        }
    }

    fn in_saccade(&self, t: f64) -> bool {
        self.sacc_t0 >= 0.0 && t < self.sacc_t0 + self.sacc_dur
    }

    fn start_saccade(&mut self, to: [f32; 2], t: f64, tu: &Tuning, kind: SaccadeKind) {
        let amp = dist(self.eye, to);
        self.sacc_from = self.eye;
        self.sacc_to = to;
        self.sacc_t0 = t;
        // main-sequence-ish: bigger saccades take a little longer
        self.sacc_dur = (tu.saccade_s + 0.002 * amp) as f64;
        self.saccades.push((t, amp, kind));
    }

    /// Set a new gaze target; returns the shift size in degrees.
    pub fn set_target(&mut self, target: [f32; 2], t: f64, tu: &Tuning) -> f32 {
        let shift = dist(self.eye, target);
        self.target = target;
        self.fixation = target;
        if shift > 0.01 {
            self.start_saccade(target, t, tu, SaccadeKind::Shift);
        }
        shift
    }

    pub fn step(&mut self, t: f64, dt: f32, tu: &Tuning, rng: &mut Rng) {
        // micro-saccades while fixating
        if !self.in_saccade(t) && t >= self.next_micro_at {
            let off = [rng.sign() * rng.range([0.3, 1.0]) * tu.micro_saccade_deg, rng.sign() * rng.range([0.2, 0.7]) * tu.micro_saccade_deg];
            self.fixation = [self.target[0] + off[0], self.target[1] + off[1]];
            self.start_saccade(self.fixation, t, tu, SaccadeKind::Micro);
            self.next_micro_at = t + rng.range(tu.micro_saccade_s) as f64;
        } else if self.in_saccade(t) && self.saccades.last().map(|s| s.2) == Some(SaccadeKind::Shift) {
            // a shift resets the micro-saccade clock
            self.next_micro_at = self.next_micro_at.max(self.sacc_t0 + self.sacc_dur + tu.micro_saccade_s[0] as f64);
        }
        // eyes: ballistic smoothstep along the saccade
        if self.sacc_t0 >= 0.0 {
            let x = (((t - self.sacc_t0) / self.sacc_dur).clamp(0.0, 1.0)) as f32;
            let s = x * x * (3.0 - 2.0 * x);
            for i in 0..2 {
                self.eye[i] = self.sacc_from[i] + (self.sacc_to[i] - self.sacc_from[i]) * s;
            }
        }
        // head: first-order follow of its share of the (macro) target
        let k = 1.0 - (-dt / tu.head_tau).exp();
        for i in 0..2 {
            self.head[i] += (tu.head_share * self.target[i] - self.head[i]) * k;
        }
    }

    pub fn apply(&self, r: &mut RigParams, tu: &Tuning) {
        r.add(Channel::HeadYaw, self.head[0]);
        r.add(Channel::HeadPitch, self.head[1]);
        r.add(Channel::GazeX, (self.eye[0] - self.head[0]) / tu.eye_range_deg);
        r.add(Channel::GazeY, (self.eye[1] - self.head[1]) / tu.eye_range_deg);
    }

    /// Is the eye (world gaze) within `deg` of the lens?
    pub fn on_lens(&self, deg: f32) -> bool {
        dist(self.eye, [0.0, 0.0]) < deg
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlinkCause {
    Spontaneous,
    Requested,
}

#[derive(Clone, Debug)]
pub struct BlinkLayer {
    next_at: f64,
    start: f64,
    dur: f64,
    /// (start time, cause) of every blink.
    pub events: Vec<(f64, BlinkCause)>,
}

impl BlinkLayer {
    pub fn new(tu: &Tuning, rng: &mut Rng) -> BlinkLayer {
        BlinkLayer { next_at: rng.range(tu.blink_interval_s) as f64, start: -10.0, dur: tu.blink_duration_s as f64, events: vec![] }
    }

    fn begin(&mut self, t: f64, cause: BlinkCause) {
        self.start = t;
        self.events.push((t, cause));
    }

    /// Ask for a blink now (phrase boundary, big gaze shift). Honoured unless
    /// a blink started within the refractory window.
    pub fn request(&mut self, t: f64, tu: &Tuning) {
        if t - self.start >= tu.blink_refractory_s as f64 {
            self.begin(t, BlinkCause::Requested);
            self.next_at = self.next_at.max(t + tu.blink_interval_s[0] as f64);
        }
    }

    pub fn step(&mut self, t: f64, tu: &Tuning, arousal: f32, rng: &mut Rng) {
        if t >= self.next_at {
            if t - self.start >= tu.blink_refractory_s as f64 {
                self.begin(t, BlinkCause::Spontaneous);
            }
            let k = 1.0 + 0.6 * arousal.max(0.0);
            let gap = (rng.range(tu.blink_interval_s) / k).max(tu.blink_interval_s[0] / k).max(tu.blink_refractory_s * 2.0);
            self.next_at = t + gap as f64;
        }
    }

    pub fn value(&self, t: f64) -> f32 {
        blink_shape((t - self.start) / self.dur) as f32
    }
}
