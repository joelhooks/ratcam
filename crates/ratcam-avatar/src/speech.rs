//! A seekable speech layer. Estimate mouth shapes from a recorded mono take;
//! these are acoustic proxies, not a transcript or a phoneme recognizer.
use anyhow::{Result, ensure};
use std::{f32::consts::TAU, path::Path};

pub const SHAPES: [&str; 6] = [
    "viseme_aa",
    "viseme_ee",
    "viseme_oh",
    "viseme_m",
    "viseme_th",
    "viseme_b",
];

#[derive(Debug, Default, Clone, Copy)]
pub struct Mouth {
    pub jaw: f32,
    pub weights: [f32; 6],
}

impl Mouth {
    /// The complete sculpts already contain a gape. Share a unit budget
    /// between them and the independent jaw instead of opening twice.
    pub(crate) fn articulated(self, rig_jaw: f32) -> Self {
        let weights = self.weights.map(|w| w.clamp(0., 1.));
        let energy = weights.iter().sum::<f32>().min(1.);
        let jaw = rig_jaw.max(self.jaw * (1. - 0.80 * energy)).clamp(0., 1.);
        // Suppress cross-talk between rounded and spread shapes while
        // retaining the acoustic envelope (in particular quiet closures).
        let sharp = weights.map(|w| w * w);
        // Leave room for rounding when summing all seven f32 channels.
        let remaining = (1. - jaw - 8. * f32::EPSILON).max(0.);
        let scale = energy.min(remaining) / sharp.iter().sum::<f32>().max(1e-6);
        Self {
            jaw,
            weights: sharp.map(|w| w * scale),
        }
    }

    fn mix(self, b: Self, t: f32) -> Self {
        Self {
            jaw: self.jaw + t * (b.jaw - self.jaw),
            weights: std::array::from_fn(|i| {
                self.weights[i] + t * (b.weights[i] - self.weights[i])
            }),
        }
    }
}

pub struct Track(Vec<Mouth>);

impl Track {
    pub fn load(path: &Path) -> Result<Self> {
        let mut wav = hound::WavReader::open(path)?;
        let spec = wav.spec();
        ensure!(
            spec.channels == 1
                && spec.bits_per_sample == 16
                && spec.sample_format == hound::SampleFormat::Int
                && (16_000..=96_000).contains(&spec.sample_rate),
            "expected 16-bit mono PCM WAV, 16–96 kHz"
        );
        let rate = spec.sample_rate as usize;
        ensure!(
            wav.len() as usize <= rate * 600,
            "expected a take of at most ten minutes"
        );
        let pcm = wav.samples::<i16>().collect::<Result<Vec<_>, _>>()?;
        Ok(Self::analyse(&pcm, rate))
    }

    fn analyse(pcm: &[i16], rate: usize) -> Self {
        // Center a 30 ms analysis window every 10 ms. Offline lookahead lets
        // us coarticulate into closures without delaying speech on playback.
        let radius = rate * 15 / 1000;
        let taper: Vec<_> = (0..2 * radius)
            .map(|i| 0.5 - 0.5 * (TAU * i as f32 / (2 * radius) as f32).cos())
            .collect();
        let mut window = vec![0.; taper.len()];
        let mut cues = Vec::new();
        for i in 0..(pcm.len() * 100).div_ceil(rate) {
            let center = i * rate / 100;
            for (k, v) in window.iter_mut().enumerate() {
                let x = (center + k)
                    .checked_sub(radius)
                    .and_then(|j| pcm.get(j))
                    .copied()
                    .unwrap_or(0);
                *v = x as f32 / 32768. * taper[k];
            }
            cues.push(features(&window, rate as f32));
        }
        let mut levels: Vec<_> = cues.iter().map(|x| x.0).collect();
        levels.sort_by(f32::total_cmp);
        let loud = levels
            .get(levels.len() * 95 / 100)
            .copied()
            .unwrap_or(0.)
            .max(0.015);
        let raw: Vec<_> = cues
            .iter()
            .enumerate()
            .map(|(i, &(rms, mut weights))| {
                let level = ((rms / loud - 0.04) / 0.94).clamp(0., 1.);
                let closure = cues.get(i + 3).is_some_and(|c| c.0 > loud * 0.48) && level < 0.09;
                if closure {
                    weights = [0., 0., 0., 0., 0., 0.85];
                } else {
                    for w in &mut weights {
                        *w *= (level * 2.7).min(1.);
                    }
                }
                let jaw = level.powf(0.85) * (1. - 0.85 * weights[3] - 0.55 * weights[4]);
                Mouth { jaw, weights }
            })
            .collect();
        // Symmetric triangular smoothing; retain short stops and avoid a
        // different trajectory when the operator scrubs backwards.
        Self(
            (0..raw.len())
                .map(|i| {
                    let mut m = raw[i];
                    for j in 1..=3 {
                        let a = raw[i.saturating_sub(j)];
                        let b = raw.get(i + j).copied().unwrap_or_default();
                        m = m.mix(a.mix(b, 0.5), [0., 0.60, 4. / 14., 2. / 16.][j]);
                    }
                    m
                })
                .collect(),
        )
    }

    pub fn at(&self, time: f64) -> Mouth {
        if !time.is_finite() || time < 0. {
            return Mouth::default();
        }
        let tick = time * 100.;
        let i = tick as usize;
        let Some(&a) = self.0.get(i) else {
            return Mouth::default();
        };
        a.mix(
            self.0.get(i + 1).copied().unwrap_or_default(),
            tick.fract() as f32,
        )
    }
}

// Goertzel probes of low voicing, open vowel, front vowel and frication
// bands. Keep jaw energy separate from lip spread and rounding.
fn features(window: &[f32], rate: f32) -> (f32, [f32; 6]) {
    let power = window.iter().map(|x| x * x).sum::<f32>();
    let rms = (power / (0.375 * window.len() as f32)).sqrt();
    if rms < 0.001 {
        return (0., [0.; 6]);
    }
    let band = |lo, hi, step| -> f32 {
        (lo..hi)
            .step_by(step)
            .map(|hz| {
                let k = 2. * (TAU * hz as f32 / rate).cos();
                let (mut a, mut b) = (0., 0.);
                for &sample in window {
                    (a, b) = (sample + k * a - b, a);
                }
                (a * a + b * b - k * a * b).max(0.)
            })
            .sum::<f32>()
            * step as f32
    };
    let low = band(80, 390, 50);
    let open = band(390, 950, 60);
    let rounded = band(950, 1450, 75);
    let front = band(1450, 3200, 100);
    let hiss = band(3500, 7600, 200);
    let total = low + open + rounded + front + hiss + 1e-6;
    let th = (hiss / total * 4.).min(1.);
    let m = ((low / total - 0.88) * 9.).clamp(0., 1.) * (1. - th);
    let ee = (front / total * 4.5).min(1.) * (1. - th - m);
    let oh = ((1.8 * rounded + 0.24 * low) / (open + rounded + 0.24 * low + 1e-6)).min(1.)
        * (1. - th - m - ee);
    (rms, [(1. - th - m - ee - oh).max(0.), ee, oh, m, th, 0.])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_sculpts_do_not_stack_two_gapes() {
        let cue = Mouth {
            jaw: 1.,
            weights: [0.7, 0.3, 0., 0., 0., 0.],
        };
        for manual in [0., 0.4, 0.9, 1.] {
            let mixed = cue.articulated(manual);
            assert!(mixed.jaw >= manual);
            let total = mixed.jaw + mixed.weights.iter().sum::<f32>();
            assert!((0.99999..=1.).contains(&total));
        }
        let noisy = Mouth {
            jaw: 1.,
            weights: [0.15, 0.18, 0.23, 0.2, 0.12, 0.15],
        };
        for i in 0..=1000 {
            let mixed = noisy.articulated(i as f32 / 1000.);
            assert!(mixed.jaw + mixed.weights.iter().sum::<f32>() <= 1.);
        }
        let closed = Mouth {
            jaw: 0.,
            weights: [0., 0., 0., 0.5, 0., 0.],
        }
        .articulated(0.);
        assert_eq!(closed.weights[3], 0.5);
        assert_eq!(closed.jaw, 0.);
        assert_eq!(Mouth::default().articulated(0.75).jaw, 0.75);
    }

    #[test]
    fn vowel_peak_and_pause_stay_on_their_sample_clock() {
        let mut pcm = vec![0; 16000];
        for (i, x) in pcm[4000..8000].iter_mut().enumerate() {
            *x = (9000. * (TAU * 660. * i as f32 / 16000.).sin()) as i16;
        }
        let track = Track::analyse(&pcm, 16000);
        assert_eq!(track.at(0.1).jaw, 0.);
        assert!(track.at(0.25).jaw > 0.3);
        assert!(track.at(0.4).weights[0] > 0.9);
        assert!(track.at(0.4).jaw > 0.9);
        assert_eq!(track.at(0.56).jaw, 0.);
        assert_eq!(track.at(1.5).weights, [0.; 6]);
        assert_eq!(track.at(0.1).weights, [0.; 6]);
    }
}
