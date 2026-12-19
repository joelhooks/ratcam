//! The behaviour engine: a fixed-step character sim.
//!
//! ```text
//!  cues (state, affect, speech, phrase, look)
//!        │
//!        ▼
//!  ┌───────────── Sim::step() at 120 Hz ─────────────┐
//!  │ animation state machine  idle/listen/think/talk │  base pose, crossfaded
//!  │ emotion blend space      valence × arousal      │  pose offsets, brux, boggle
//!  │ procedural layers (additive):                   │
//!  │   gaze look-at + saccades  (eyes lead, head follows)
//!  │   blink scheduler          (phrase/gaze-shift aware)
//!  │   breathing, nose twitch, bruxing/boggle, talk jaw
//!  └──────────────────────────────────────────────────┘
//!        │ RigParams (prev, curr)
//!        ▼
//!  render loop at 30–60 fps samples Sim::interpolated(alpha)
//! ```
//!
//! Everything is deterministic for a given seed, so a performance renders the
//! same offline as it does live, and tests can assert timing rules.

mod layers;

pub use layers::{BlinkCause, BlinkLayer, GazeLayer, SaccadeKind};

/// Event views used by tests and editors (timelines of saccades and blinks).
pub mod layers_test_support {
    use super::{SaccadeKind, Sim};
    pub fn micro_saccade_times(s: &Sim) -> Vec<f64> {
        s.gaze.saccades.iter().filter(|x| x.2 == SaccadeKind::Micro).map(|x| x.0).collect()
    }
    pub fn blink_times(s: &Sim) -> Vec<f64> {
        s.blink.events.iter().map(|e| e.0).collect()
    }
}

use crate::character::CharacterPack;
use crate::perf::{Cue, TimedCue};
use crate::rig::{Channel, RigParams};
use serde::{Deserialize, Serialize};

pub const SIM_HZ: f64 = 120.0;
pub const SIM_DT: f64 = 1.0 / SIM_HZ;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Idle,
    Listen,
    Think,
    Talk,
}

impl State {
    pub fn from_name(s: &str) -> Option<State> {
        match s {
            "idle" => Some(State::Idle),
            "listen" => Some(State::Listen),
            "think" => Some(State::Think),
            "talk" => Some(State::Talk),
            _ => None,
        }
    }
}

/// Behaviour tuning, overridable per character pack.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    /// Eye range in degrees that maps to gaze_x/gaze_y = ±1.
    pub eye_range_deg: f32,
    /// Fraction of a gaze target the head takes (eyes do the rest).
    pub head_share: f32,
    /// Head-follow time constant, seconds.
    pub head_tau: f32,
    /// Saccade duration, seconds.
    pub saccade_s: f32,
    /// Micro-saccade interval range while fixating, seconds.
    pub micro_saccade_s: [f32; 2],
    /// Micro-saccade amplitude, degrees.
    pub micro_saccade_deg: f32,
    /// Spontaneous blink interval range, seconds (shortened by arousal).
    pub blink_interval_s: [f32; 2],
    /// Minimum gap between any two blinks, seconds.
    pub blink_refractory_s: f32,
    pub blink_duration_s: f32,
    /// Gaze shifts larger than this (degrees) trigger a blink.
    pub blink_on_shift_deg: f32,
    /// Where "think" looks: (yaw, pitch) degrees; yaw sign is randomised.
    pub think_look_deg: [f32; 2],
    /// Delay before breaking gaze on entering think, seconds.
    pub think_break_s: [f32; 2],
    /// Listen: glance-away interval and duration ranges, seconds.
    pub listen_glance_every_s: [f32; 2],
    pub listen_glance_s: [f32; 2],
    /// State crossfade time constant, seconds.
    pub state_tau: f32,
    /// Affect smoothing time constant, seconds.
    pub affect_tau: f32,
}

impl Default for Tuning {
    fn default() -> Tuning {
        Tuning {
            eye_range_deg: 15.0,
            head_share: 0.7,
            head_tau: 0.16,
            saccade_s: 0.045,
            micro_saccade_s: [0.28, 0.65],
            micro_saccade_deg: 0.8,
            blink_interval_s: [2.2, 5.5],
            blink_refractory_s: 0.6,
            blink_duration_s: 0.16,
            blink_on_shift_deg: 10.0,
            think_look_deg: [16.0, -8.0],
            think_break_s: [0.08, 0.22],
            listen_glance_every_s: [4.0, 7.0],
            listen_glance_s: [0.35, 0.8],
            state_tau: 0.25,
            affect_tau: 0.4,
        }
    }
}

/// Small deterministic RNG (SplitMix64).
#[derive(Clone, Debug)]
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, r: [f32; 2]) -> f32 {
        r[0] + (r[1] - r[0]) * self.unit()
    }
    pub fn sign(&mut self) -> f32 {
        if self.unit() < 0.5 { -1.0 } else { 1.0 }
    }
}

/// Per-state base pose: what the animation state machine crossfades between.
fn state_pose(s: State) -> RigParams {
    let mut p = RigParams::ZERO;
    match s {
        State::Idle => {}
        State::Listen => {
            p.set(Channel::HeadRoll, 3.0); // attentive tilt
            p.set(Channel::Ears, 0.25);
        }
        State::Think => {
            p.set(Channel::HeadRoll, -3.0);
            p.set(Channel::Blink, 0.15);
        }
        State::Talk => {
            p.set(Channel::Ears, 0.1);
        }
    }
    p
}

/// What an editor (or a log) can see of the sim at any tick.
#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub t: f64,
    pub state: State,
    pub valence: f32,
    pub arousal: f32,
    pub emotion_weights: Vec<(String, f32)>,
    pub gaze_target_deg: [f32; 2],
    pub eye_deg: [f32; 2],
    pub head_deg: [f32; 2],
    pub on_lens: bool,
    pub blinking: bool,
    pub speaking: bool,
    pub brux: f32,
    pub rig: RigParams,
}

pub struct Sim {
    pub tuning: Tuning,
    pub t: f64,
    pub state: State,
    state_since: f64,
    rng: Rng,
    pack_emotion: CharacterPack,
    // affect
    affect_target: [f32; 2],
    affect: [f32; 2],
    // animation state machine
    base_pose: RigParams,
    // layers
    pub gaze: GazeLayer,
    pub blink: BlinkLayer,
    speech: Option<(f64, f64, f32)>, // t0, t1, rate
    syllable_seed: u64,
    next_glance_at: f64,
    glance_until: f64,
    think_break_at: f64,
    // output
    prev: RigParams,
    curr: RigParams,
    last_brux: f32,
    last_weights: Vec<(String, f32)>,
    cues: Vec<TimedCue>,
    cue_i: usize,
}

impl Sim {
    pub fn new(pack: &CharacterPack, seed: u64) -> Sim {
        let tuning = pack.behaviour.clone();
        let mut rng = Rng::new(seed);
        let first_glance = rng.range(tuning.listen_glance_every_s) as f64;
        let gaze = GazeLayer::new(&tuning, &mut rng);
        let blink = BlinkLayer::new(&tuning, &mut rng);
        Sim {
            tuning,
            t: 0.0,
            state: State::Idle,
            state_since: 0.0,
            syllable_seed: rng.next_u64(),
            rng,
            pack_emotion: pack.clone(),
            affect_target: [0.0, 0.0],
            affect: [0.0, 0.0],
            base_pose: RigParams::ZERO,
            gaze,
            blink,
            speech: None,
            next_glance_at: first_glance,
            glance_until: -1.0,
            think_break_at: f64::INFINITY,
            prev: RigParams::ZERO,
            curr: RigParams::ZERO,
            last_brux: 0.0,
            last_weights: vec![],
            cues: vec![],
            cue_i: 0,
        }
    }

    /// Queue timed cues (from a performance or a live session).
    pub fn schedule(&mut self, cues: &[TimedCue]) {
        self.cues.extend_from_slice(cues);
        self.cues.sort_by(|a, b| a.t.total_cmp(&b.t));
    }

    /// Apply a cue now.
    pub fn cue(&mut self, c: &Cue) {
        match *c {
            Cue::State(s) => self.set_state(s),
            Cue::Affect { valence, arousal } => self.affect_target = [valence.clamp(-1.0, 1.0), arousal.clamp(-1.0, 1.0)],
            Cue::Speak { until, rate } => {
                self.speech = Some((self.t, until, rate));
                if self.state != State::Talk {
                    self.set_state(State::Talk);
                }
            }
            Cue::Phrase => {
                self.look_lens();
                self.blink.request(self.t, &self.tuning);
            }
            Cue::Look { yaw, pitch } => self.look_at([yaw, pitch]),
            Cue::LookLens => self.look_lens(),
        }
    }

    pub fn set_state(&mut self, s: State) {
        if s == self.state {
            return;
        }
        self.state = s;
        self.state_since = self.t;
        match s {
            State::Think => {
                self.think_break_at = self.t + self.rng.range(self.tuning.think_break_s) as f64;
            }
            State::Talk | State::Listen => {
                self.think_break_at = f64::INFINITY;
                self.glance_until = -1.0;
                self.next_glance_at = self.t + self.rng.range(self.tuning.listen_glance_every_s) as f64;
                self.look_lens();
            }
            State::Idle => self.think_break_at = f64::INFINITY,
        }
    }

    fn look_lens(&mut self) {
        self.look_at([0.0, 0.0]);
    }

    fn look_at(&mut self, target: [f32; 2]) {
        let shift = self.gaze.set_target(target, self.t, &self.tuning);
        if shift > self.tuning.blink_on_shift_deg {
            self.blink.request(self.t, &self.tuning);
        }
    }

    /// Advance exactly one fixed step.
    pub fn step(&mut self) {
        let dt = SIM_DT as f32;
        while self.cue_i < self.cues.len() && self.cues[self.cue_i].t <= self.t + 1e-9 {
            let c = self.cues[self.cue_i].cue.clone();
            self.cue_i += 1;
            self.cue(&c);
        }
        if let Some((_, t1, _)) = self.speech {
            if self.t >= t1 {
                self.speech = None;
                self.cue(&Cue::Phrase);
            }
        }

        // gaze policy per state
        match self.state {
            State::Think => {
                if self.t >= self.think_break_at {
                    self.think_break_at = f64::INFINITY;
                    let [y, p] = self.tuning.think_look_deg;
                    let side = self.rng.sign();
                    self.look_at([y * side, p]);
                }
            }
            State::Listen | State::Idle => {
                if self.glance_until > 0.0 && self.t >= self.glance_until {
                    self.glance_until = -1.0;
                    self.look_lens();
                } else if self.glance_until < 0.0 && self.t >= self.next_glance_at {
                    let dur = self.rng.range(self.tuning.listen_glance_s) as f64;
                    let mut every = self.rng.range(self.tuning.listen_glance_every_s) as f64;
                    if self.state == State::Idle {
                        every *= 0.5;
                    }
                    self.glance_until = self.t + dur;
                    self.next_glance_at = self.glance_until + every;
                    let yaw = self.rng.sign() * self.rng.range([6.0, 14.0]);
                    let pitch = self.rng.range([-6.0, 4.0]);
                    self.look_at([yaw, pitch]);
                }
            }
            State::Talk => {}
        }

        // affect smoothing and emotion blend
        let k = 1.0 - (-dt / self.tuning.affect_tau).exp();
        for i in 0..2 {
            self.affect[i] += (self.affect_target[i] - self.affect[i]) * k;
        }
        let (emo_pose, brux, boggle, weights) = self.pack_emotion.blend_emotion(self.affect[0], self.affect[1]);
        self.last_brux = brux;
        self.last_weights = weights;

        // animation state machine: crossfade base pose
        let ks = 1.0 - (-dt / self.tuning.state_tau).exp();
        self.base_pose = RigParams::lerp(&self.base_pose, &state_pose(self.state), ks);

        // procedural layers
        self.gaze.step(self.t, dt, &self.tuning, &mut self.rng);
        let arousal = self.affect[1];
        self.blink.step(self.t, &self.tuning, arousal, &mut self.rng);

        let t = self.t as f32;
        let mut r = self.base_pose;
        r.add_all(&emo_pose);
        self.gaze.apply(&mut r, &self.tuning);
        r.add(Channel::Blink, self.blink.value(self.t));
        // breathing
        r.add(Channel::HeadPitch, 0.6 * (std::f32::consts::TAU * 0.27 * t).sin());
        // nose twitch, faster with arousal
        let nose_hz = 3.0 + 5.0 * arousal.max(0.0);
        r.add(Channel::Nose, (0.25 + 0.5 * arousal.max(0.0)) * (0.5 - 0.5 * (std::f32::consts::TAU * nose_hz * t).cos()));
        // bruxing and boggling
        if brux > 0.05 {
            r.add(Channel::Jaw, 0.8 * brux * (0.5 - 0.5 * (std::f32::consts::TAU * 8.0 * t).cos()));
        }
        if boggle > 0.05 {
            r.add(Channel::Blink, -0.45 * boggle * (0.5 - 0.5 * (std::f32::consts::TAU * 7.0 * t).cos()));
        }
        // talking jaw
        if let Some((t0, t1, rate)) = self.speech {
            r.add(Channel::Jaw, self.syllable_jaw(self.t - t0, t1 - t0, rate));
            r.add(Channel::HeadYaw, 1.5 * (std::f32::consts::TAU * 0.7 * t).sin());
            r.add(Channel::HeadPitch, 1.0 * (std::f32::consts::TAU * 1.3 * t + 1.0).sin());
        }
        r = r.clamped(&self.pack_emotion.rig.limits);

        self.prev = self.curr;
        self.curr = r;
        self.t += SIM_DT;
    }

    /// Deterministic syllable envelope: per-syllable amplitude from a hash.
    fn syllable_jaw(&self, ts: f64, dur: f64, rate: f32) -> f32 {
        if ts < 0.0 || ts >= dur {
            return 0.0;
        }
        let ph = ts * rate as f64;
        let n = ph.floor() as u64;
        let frac = (ph - ph.floor()) as f32;
        let mut h = Rng::new(self.syllable_seed ^ n.wrapping_mul(0x2545_F491_4F6C_DD1D));
        let amp = 0.35 + 0.9 * h.unit();
        let open = (std::f32::consts::PI * frac).sin().powi(2);
        // fade the very end so the phrase closes the mouth
        let tail = ((dur - ts) / 0.12).min(1.0) as f32;
        amp * open * tail
    }

    /// Advance the sim to time `t` (fixed steps), returning the render-loop
    /// interpolated rig at exactly `t`.
    pub fn advance_to(&mut self, t: f64) -> RigParams {
        while self.t <= t {
            self.step();
        }
        // `curr` was computed at t_c = self.t - dt <= t and `prev` at t_c - dt.
        // Classic fixed-step interpolation: the rendered pose trails the sim by
        // one step (8.3 ms) and blends prev → curr by the leftover fraction.
        let t_curr = self.t - SIM_DT;
        let alpha = ((t - t_curr) / SIM_DT).clamp(0.0, 1.0) as f32;
        RigParams::lerp(&self.prev, &self.curr, alpha)
    }

    pub fn current(&self) -> RigParams {
        self.curr
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            t: self.t,
            state: self.state,
            valence: self.affect[0],
            arousal: self.affect[1],
            emotion_weights: self.last_weights.clone(),
            gaze_target_deg: self.gaze.target,
            eye_deg: self.gaze.eye,
            head_deg: self.gaze.head,
            on_lens: self.gaze.on_lens(2.5),
            blinking: self.blink.value(self.t) > 0.05,
            speaking: self.speech.is_some(),
            brux: self.last_brux,
            rig: self.curr,
        }
    }

    pub fn time_in_state(&self) -> f64 {
        self.t - self.state_since
    }
}
