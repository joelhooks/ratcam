//! Scripted performances: a tiny line-based file format that renders offline
//! or drives a live session. Explicit mode evaluates keyframes, chatters and
//! blink pulses directly; behaviour mode feeds `cue` lines to the sim and adds
//! any explicit tracks on top.
//!
//! The explicit evaluator mirrors `tools/perf.py` exactly (same smoothstep,
//! blink shape and chatter), so the Python rat test and the Rust CLI produce
//! the same rig values for the same file.

use crate::rig::{Channel, RigParams};
use anyhow::{Context, Result, anyhow, bail};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Interp {
    Smooth,
    Linear,
    Step,
}

#[derive(Clone, Debug)]
pub struct Key {
    pub t: f64,
    pub v: f64,
    pub interp: Interp,
}

#[derive(Clone, Debug)]
pub struct Chatter {
    pub t0: f64,
    pub t1: f64,
    pub channel: Channel,
    pub hz: f64,
    pub amp: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cue {
    State(crate::behaviour::State),
    Affect { valence: f32, arousal: f32 },
    /// Speech from `t` to `until` at `rate` syllables per second.
    Speak { until: f64, rate: f32 },
    /// Phrase boundary: return gaze to the lens, blink.
    Phrase,
    /// Look at a target in degrees relative to the lens (yaw, pitch).
    Look { yaw: f32, pitch: f32 },
    LookLens,
}

#[derive(Clone, Debug)]
pub struct TimedCue {
    pub t: f64,
    pub cue: Cue,
}

#[derive(Clone, Debug)]
pub struct Performance {
    pub fps: f64,
    pub duration: f64,
    pub seed: u64,
    pub keys: Vec<Vec<Key>>, // indexed by Channel
    pub chatters: Vec<Chatter>,
    pub blinks: Vec<(f64, f64)>,
    pub cues: Vec<TimedCue>,
}

pub fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// 0 → 1 → 0 over p in [0, 1): fast close (40%), slower open (60%).
pub fn blink_shape(p: f64) -> f64 {
    if !(0.0..1.0).contains(&p) {
        return 0.0;
    }
    if p < 0.4 { smoothstep(p / 0.4) } else { 1.0 - smoothstep((p - 0.4) / 0.6) }
}

impl Performance {
    pub fn load(path: &Path) -> Result<Performance> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Performance::parse(&text).with_context(|| format!("parsing {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Performance> {
        let mut p = Performance {
            fps: 30.0,
            duration: 10.0,
            seed: 1,
            keys: vec![Vec::new(); Channel::COUNT],
            chatters: vec![],
            blinks: vec![],
            cues: vec![],
        };
        for (ln, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let w: Vec<&str> = line.split_whitespace().collect();
            let f = |i: usize| -> Result<f64> {
                w.get(i).ok_or_else(|| anyhow!("line {}: missing field {i}", ln + 1))?.parse::<f64>().map_err(|e| anyhow!("line {}: {e}", ln + 1))
            };
            let ch = |i: usize| -> Result<Channel> {
                let s = w.get(i).ok_or_else(|| anyhow!("line {}: missing channel", ln + 1))?;
                Channel::from_name(s).ok_or_else(|| anyhow!("line {}: unknown channel {s}", ln + 1))
            };
            match w[0] {
                "fps" => p.fps = f(1)?,
                "duration" => p.duration = f(1)?,
                "seed" => p.seed = f(1)? as u64,
                "key" => {
                    let interp = match w.get(4).copied().unwrap_or("smooth") {
                        "smooth" => Interp::Smooth,
                        "linear" => Interp::Linear,
                        "step" => Interp::Step,
                        o => bail!("line {}: unknown interp {o}", ln + 1),
                    };
                    p.keys[ch(2)?.index()].push(Key { t: f(1)?, v: f(3)?, interp });
                }
                "chatter" => p.chatters.push(Chatter { t0: f(1)?, t1: f(2)?, channel: ch(3)?, hz: f(4)?, amp: f(5)? }),
                "blink" => p.blinks.push((f(1)?, if w.len() > 2 { f(2)? } else { 0.16 })),
                "cue" => {
                    let t = f(1)?;
                    let verb = *w.get(2).ok_or_else(|| anyhow!("line {}: cue needs a verb", ln + 1))?;
                    let cue = match verb {
                        "state" => Cue::State(
                            crate::behaviour::State::from_name(w.get(3).copied().unwrap_or(""))
                                .ok_or_else(|| anyhow!("line {}: unknown state", ln + 1))?,
                        ),
                        "affect" => Cue::Affect { valence: f(3)? as f32, arousal: f(4)? as f32 },
                        "speak" => Cue::Speak { until: f(3)?, rate: f(4)? as f32 },
                        "phrase" => Cue::Phrase,
                        "look" if w.get(3) == Some(&"lens") => Cue::LookLens,
                        "look" => Cue::Look { yaw: f(3)? as f32, pitch: f(4)? as f32 },
                        o => bail!("line {}: unknown cue {o}", ln + 1),
                    };
                    p.cues.push(TimedCue { t, cue });
                }
                o => bail!("line {}: unknown directive {o}", ln + 1),
            }
        }
        for ks in p.keys.iter_mut() {
            ks.sort_by(|a, b| a.t.total_cmp(&b.t)); // stable: equal times keep file order
        }
        p.cues.sort_by(|a, b| a.t.total_cmp(&b.t));
        Ok(p)
    }

    pub fn frame_count(&self) -> usize {
        (self.duration * self.fps).round() as usize
    }

    pub fn has_cues(&self) -> bool {
        !self.cues.is_empty()
    }

    /// Explicit tracks at time t (keys + chatters + blink pulses), unclamped.
    pub fn eval_explicit(&self, t: f64) -> RigParams {
        let mut out = [0.0f64; Channel::COUNT];
        for (ci, ks) in self.keys.iter().enumerate() {
            if ks.is_empty() {
                continue;
            }
            let v = if t <= ks[0].t {
                ks[0].v
            } else if t >= ks[ks.len() - 1].t {
                ks[ks.len() - 1].v
            } else {
                let i = ks.iter().rposition(|k| k.t <= t).unwrap();
                let (a, b) = (&ks[i], &ks[i + 1]);
                let x = if b.t <= a.t { 0.0 } else { (t - a.t) / (b.t - a.t) };
                let x = match b.interp {
                    Interp::Step => 0.0,
                    Interp::Linear => x,
                    Interp::Smooth => smoothstep(x),
                };
                a.v + (b.v - a.v) * x
            };
            out[ci] = v;
        }
        for c in &self.chatters {
            if c.t0 <= t && t < c.t1 {
                out[c.channel.index()] += c.amp * (0.5 - 0.5 * (std::f64::consts::TAU * c.hz * (t - c.t0)).cos());
            }
        }
        for &(tb, dur) in &self.blinks {
            out[Channel::Blink.index()] += blink_shape((t - tb) / dur);
        }
        let mut r = RigParams::ZERO;
        for i in 0..Channel::COUNT {
            r.0[i] = out[i] as f32;
        }
        r
    }
}
