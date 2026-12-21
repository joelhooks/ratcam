//! Causal proxies, not phoneme labels. Use the playback sender's trailing
//! window, never the caller, and never hold the audio to predict a stop.
use ratcam_avatar::speech::Mouth;

/// Low voice, open, round, front, hiss power fractions; last vs first third dB.
pub type Bands = [f32; 6];

pub fn valid(b: &Bands) -> bool {
    b[..5].iter().all(|v| (0.0..=1.0).contains(v))
        && b[..5].iter().sum::<f32>() <= 1.001
        && (-101.0..=101.0).contains(&b[5])
}

#[derive(Default)]
pub(super) struct Driver {
    vowel: Option<[f32; 3]>,
    last_input: Option<f32>,
    low_since: Option<f64>,
    closure: Option<f64>,
}

impl Driver {
    pub(super) fn cue(
        &mut self,
        t: f64,
        dt: f64,
        input: f32,
        open: f32,
        bands: Option<Bands>,
    ) -> Option<Mouth> {
        let Some([low, broad, round, front, hiss, rise]) = bands else {
            *self = Self::default();
            return None;
        };
        let previous = self.last_input.replace(input);
        if input < 0.04 || low + broad + round + front + hiss < 0.01 {
            self.vowel = None;
            self.low_since = None;
            return None;
        }
        // A voiced trough before a burst can be a lip seal even when RMS
        // never reaches silence. Don't close on a bright vowel restart.
        let nasal = if low > 0.99 {
            let age = t - *self.low_since.get_or_insert(t);
            (0.025..0.065).contains(&age) && rise.abs() < 2.
        } else {
            self.low_since = None;
            false
        };
        let trough = low > 0.99 && input < 0.76 && rise < -2.5;
        let burst = low > 0.99 && input < 0.72 && rise > 15. && previous.is_some_and(|v| v < 0.12);
        if (trough || burst || nasal) && self.closure.is_none_or(|last| t - last > 0.14) {
            self.closure = Some(t);
            self.vowel = None;
            let mut weights = [0.; 6];
            weights[if nasal { 3 } else { 5 }] = 0.82;
            return Some(Mouth { jaw: 0., weights });
        }
        // Favor a high second band peak over low voicing; don't interpret
        // a sustained fricative as a wide-open vowel.
        let scores = [
            broad + 0.08,
            3.2 * front + 0.35 * hiss,
            2.8 * round + 0.30 * low,
        ];
        let total = scores.iter().sum::<f32>();
        let target = scores.map(|v| v / total);
        let mix = self.vowel.get_or_insert(target);
        let alpha = 1. - (-dt * 36.).exp() as f32;
        for (weight, new) in mix.iter_mut().zip(target) {
            *weight += alpha * (new - *weight);
        }
        let mut weights = [0.; 6];
        let amount = open * (1. - 0.65 * hiss);
        weights[..3].copy_from_slice(&mix.map(|v| v * amount));
        Some(Mouth {
            jaw: 0.9 * amount,
            weights,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_level_different_vowels_and_a_brief_stop() {
        for (i, b) in [
            [0., 1., 0., 0., 0., 0.],
            [0., 0., 0., 1., 0., 0.],
            [0., 0., 1., 0., 0., 0.],
        ]
        .into_iter()
        .enumerate()
        {
            let cue = Driver::default().cue(0., 0.033, 0.8, 0.6, Some(b)).unwrap();
            assert!(cue.weights[i] > 0.5);
        }
        let mut d = Driver::default();
        assert!(d.cue(0., 0.033, 0., 0., Some([0.; 6])).is_none());
        let burst = Some([1., 0., 0., 0., 0., 28.]);
        let cue = d.cue(0.033, 0.033, 0.6, 0.3, burst).unwrap();
        assert_eq!(cue.jaw, 0.);
        assert!(cue.weights[5] > 0.8);
        assert_eq!(d.cue(0.066, 0.033, 0.6, 0.3, burst).unwrap().weights[5], 0.);
        assert!(d.cue(0.1, 0.033, 0.5, 0.3, None).is_none());
    }
}
