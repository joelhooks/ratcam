//! Causal follow-through from the final v4 articulation. Do not feed this
//! back into the jaw, gesture envelope or the playback clock.
use ratcam_avatar::{character::Muzzle, speech::Mouth};

#[derive(Default)]
pub(super) struct Driver {
    previous: f32,
    pose: Muzzle,
}

impl Driver {
    pub(super) fn step(&mut self, mouth: Mouth, dt: f32, ease_nose: bool) -> Muzzle {
        let [aa, ee, oh, m, _, b] = mouth.weights;
        let drive = ((mouth.jaw + aa + ee + oh) / 0.94).clamp(0., 1.);
        let accent = (2. * (drive - self.previous)).clamp(0., 1.);
        self.previous = drive;
        let round = (oh / 0.54).clamp(0., 1.);
        let wide = (ee / 0.58).clamp(0., 1.);
        let broad = (aa / 0.61).clamp(0., 1.);
        // Author time constants in 30 fps frames, integrate with elapsed time.
        let follow = |old: f32, goal: f32, attack: f32, release: f32| {
            let tau = if goal > old { attack } else { release };
            let next = old + (goal - old) * (1. - (-30. * dt / tau).exp());
            if next < 0.001 {
                0.
            } else {
                next
            }
        };
        let p = &mut self.pose;
        let last_nose = p.nose_bob;
        p.nose_bob = follow(p.nose_bob, 0.75 * (0.40 * drive + 0.60 * accent), 0.35, 1.);
        p.pad_push = follow(
            p.pad_push,
            0.85 * (0.55 * drive + 0.30 * round + 0.15 * accent),
            0.8,
            1.6,
        );
        p.extra_fan = follow(p.extra_fan, 0.30 * p.pad_push, 0.8, 1.5);
        if m + b > 0. {
            // The seal wins over residual motion below and above the lips.
            p.upper_lip_lift = 0.;
            p.chin_drop = 0.;
        } else {
            p.upper_lip_lift = follow(
                p.upper_lip_lift,
                0.75 * (0.30 * drive + 0.50 * wide + 0.20 * broad),
                0.5,
                1.,
            );
            p.chin_drop = follow(p.chin_drop, 0.80 * (0.60 * drive + 0.40 * broad), 1., 1.8);
        }
        // Keep the unmodified crest in the driver. Start its rise now, then
        // play the crest and its release one frame behind the jaw. Never
        // carry a pending accent into a seal or across a dropped frame.
        let mut out = *p;
        if ease_nose && m + b == 0. && dt < 0.05 {
            out.nose_bob = last_nose + 0.5 * (p.nose_bob - last_nose).max(0.);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vowel(index: usize) -> Mouth {
        let mut weights = [0.; 6];
        weights[index] = 0.65;
        Mouth { jaw: 0.29, weights }
    }

    #[test]
    fn vowels_bias_different_muscles_without_spending_jaw_weight() {
        let [aa, ee, oh] = [0, 1, 2].map(|i| Driver::default().step(vowel(i), 1. / 30., false));
        assert!(aa.chin_drop > ee.chin_drop);
        assert!(ee.upper_lip_lift > aa.upper_lip_lift);
        assert!(oh.pad_push > aa.pad_push);
        assert!(oh.nose_bob > oh.pad_push && oh.extra_fan < 0.30 * oh.pad_push);
    }

    #[test]
    fn nose_reaches_the_same_crest_after_the_jaw() {
        let mut base = Driver::default();
        let mut eased = Driver::default();
        let dt = 1. / 30.;
        let mut seal = vowel(5);
        seal.jaw = 0.;
        let mut crest = 0.;
        for (i, mouth) in [vowel(0), vowel(0), seal, vowel(2)].into_iter().enumerate() {
            let mut original = base.step(mouth, dt, false);
            let result = eased.step(mouth, dt, true);
            match i {
                0 => {
                    crest = original.nose_bob;
                    assert_eq!(result.nose_bob, crest * 0.5);
                }
                1 => assert_eq!(result.nose_bob, crest),
                2 => assert_eq!(result.nose_bob, original.nose_bob),
                _ => assert!(result.nose_bob < original.nose_bob),
            }
            original.nose_bob = result.nose_bob;
            assert_eq!(original, result);
        }
    }

    #[test]
    fn seals_stop_lip_and_chin_but_allow_follow_through() {
        for index in [3, 5] {
            let mut d = Driver::default();
            let dt = 1. / 30.;
            for i in 0..90 {
                let p = d.step(vowel(i % 3), dt, true);
                assert!(p.pad_push <= 0.85 && p.nose_bob <= 0.75 && p.extra_fan <= 0.255);
                assert!(p.upper_lip_lift <= 0.75 && p.chin_drop <= 0.80);
            }
            let mut seal = vowel(index);
            seal.jaw = 0.;
            let p = d.step(seal, dt, true);
            assert_eq!((p.upper_lip_lift, p.chin_drop), (0., 0.));
            assert!(p.pad_push > 0. && p.extra_fan > 0.);
            for _ in 0..20 {
                d.step(Mouth::default(), dt, true);
            }
            assert_eq!(d.pose, Muzzle::default());
        }
    }
}
