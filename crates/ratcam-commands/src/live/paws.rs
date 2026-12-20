//! Contact phases follow the existing track, never a second beat clock.
use super::{acting::ease, gestures::Gesture};
use ratcam_avatar::{character::PawWeight, Mat4};

#[derive(Default)]
pub(super) struct Driver {
    pressure: [f32; 2],
    release: [f32; 2],
    wrist: [f32; 2],
    load: [f32; 2],
}

impl Driver {
    pub(super) fn step(
        &mut self,
        phase: Option<(Gesture, usize, f32, f32)>,
        spine: Mat4,
        nod: f32,
        dt: f32,
        cushion: bool,
    ) -> [PawWeight; 2] {
        std::array::from_fn(|i| {
            let side = if i == 0 { 1. } else { -1. };
            // The low shoulder takes more weight. Keep the response behind
            // the body by roughly two frames at 30 fps.
            let target =
                (-spine.w_axis.y * 920. - side * spine.x_axis.y * 26. - nod * 0.24).clamp(-1., 1.);
            self.pressure[i] += (target - self.pressure[i]) * (1. - (-dt * 13.).exp());
            let mut release = 0.;
            let mut wrist = 0.;
            let mut unload = 0.;
            let mut land = 0.;
            match phase {
                Some((Gesture::Beat, active, t, end)) if active == i => {
                    let apex = 0.205;
                    let up = ease(t / apex);
                    let down = |lag: f32| 1. - ease((t - apex - lag) / (end - apex));
                    release = up * down(0.);
                    wrist = ease((t - 0.055) / (apex - 0.055)) * down(0.075);
                    unload = ease((t - 0.065) / 0.145) * (1. - ease((t - end + 0.16) / 0.21));
                    land = ease((t - end + 0.075) / 0.14) * (1. - ease((t - end - 0.065) / 0.32));
                }
                Some((Gesture::Wave, _, t, end)) => {
                    // Both arms participate in a manual wave. Retarget only
                    // its endpoints; keep the authored arc between them.
                    release = ease(t / 0.15) * ease((end - t) / 0.15);
                    wrist = release;
                    unload = release;
                }
                _ => {}
            }
            // If a gesture is cancelled, don't snap its wrist to the ledge.
            self.release[i] = release.max(self.release[i] - dt * 6.);
            self.wrist[i] = wrist.max(self.wrist[i] - dt * 6.);
            let pressure = self.pressure[i];
            // The track ends before the elbow has finished taking weight.
            self.load[i] = land.max(self.load[i] * (-dt * 10.).exp());
            if self.load[i] < 0.001 {
                self.load[i] = 0.;
            }
            let loaded = pressure * 0.55 + self.load[i];
            // The curled right hand points down earlier than the flatter left.
            // Carry it while the sleeve leads, not after the fingers roll flat.
            let trail = (self.wrist[i] - self.release[i]).max(0.);
            let clearance = if i == 1 || cushion {
                0.012 * trail * self.wrist[i].powi(4)
            } else if trail > 0. {
                0.012 * self.wrist[i] * (1. - self.wrist[i])
            } else {
                0.
            };
            // A returning hand takes pressure only as the pad makes contact.
            // Existing elbow follow supplies the impact and recovery. Lean load
            // comes from the filtered shoulder, not a second pulse or timer.
            let press = cushion.then(|| {
                let free = self.wrist[i].max(self.release[i]);
                let contact = 1. - ease(free / 0.16);
                let weight = self.load[i].powi(2).max(ease(pressure));
                contact * (0.15 + 0.82 * weight)
            });
            PawWeight {
                press,
                clearance,
                release: self.release[i],
                wrist: self.wrist[i],
                curl: (0.55 + 0.30 * loaded - 0.40 * unload).clamp(0.15, 0.85),
                roll: side * 0.095 * loaded,
                load: side * 0.085 * loaded,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn beat_keeps_one_side_down_then_loads_the_landing() {
        let mut d = Driver::default();
        let mut sample = |t| {
            d.step(
                Some((Gesture::Beat, 1, t, 0.49)),
                Mat4::IDENTITY,
                0.,
                1. / 30.,
                false,
            )
        };
        let [support, lift] = sample(0.205);
        assert_eq!(support.release, 0.);
        assert_eq!(lift.release, 1.);
        assert!(lift.curl < 0.2);
        for i in 7..14 {
            sample(i as f32 / 30.);
        }
        let landing = sample(0.49)[1];
        assert!(landing.release < 0.001 && landing.wrist > 0.);
        assert!(sample(0.555)[1].curl > 0.84);
    }
    #[test]
    fn pressure_is_separate_from_curl_and_recovers_after_landing() {
        let mut old = Driver::default();
        let mut new = Driver::default();
        let mut peak = 0f32;
        for frame in 0..42 {
            let t = frame as f32 / 30.;
            let beat = (t < 0.59).then_some((Gesture::Beat, 0, t, 0.49));
            let base = old.step(beat, Mat4::IDENTITY, 0., 1. / 30., false)[0];
            let paw = new.step(beat, Mat4::IDENTITY, 0., 1. / 30., true)[0];
            assert_eq!(base.press, None);
            assert_eq!(base.curl, paw.curl);
            let press = paw.press.unwrap();
            if frame == 9 {
                assert!(paw.clearance > base.clearance);
            }
            if frame == 12 {
                assert!(paw.clearance < base.clearance);
            }
            if (4..14).contains(&frame) {
                assert_eq!(press, 0.);
            }
            if frame == 41 {
                assert!((press - 0.15).abs() < 0.001);
            }
            peak = peak.max(press);
        }
        assert!((0.9..=1.).contains(&peak));
        for _ in 0..12 {
            new.step(None, Mat4::from_rotation_z(0.04), 0., 1. / 30., true);
        }
        let [left, right] = new.step(None, Mat4::from_rotation_z(0.04), 0., 1. / 30., true);
        assert_eq!(left.press, Some(0.15));
        assert!(right.press.unwrap() > 0.9);
    }

    #[test]
    fn wave_has_an_unmodified_middle_and_body_load_lags() {
        let mut d = Driver::default();
        let wave = d.step(
            Some((Gesture::Wave, 0, 0.5, 1.48)),
            Mat4::IDENTITY,
            0.,
            1. / 30.,
            false,
        );
        assert!(wave.iter().all(|w| w.release == 1. && w.wrist == 1.));
        let mut sample = || d.step(None, Mat4::from_rotation_z(0.03), 0., 1. / 30., false);
        let first = sample();
        let next = sample();
        assert!(first[0].curl > next[0].curl && first[1].curl < next[1].curl);
    }
}
