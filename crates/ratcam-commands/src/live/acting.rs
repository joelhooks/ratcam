//! Live offsets, in seconds and degrees. One attention change starts three
//! overlapping arcs. The bones and the eye target share the same clock.
use super::Rng;
use ratcam_avatar::{Mat4, Quat, RigParams, Vec3, character::Motion};

pub(super) fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

pub(super) fn pulse(t: f32, peak: f32, end: f32) -> f32 {
    ease(t / peak) * (1. - ease((t - peak) / (end - peak)))
}

#[derive(Default)]
struct Spring {
    x: f32,
    v: f32,
}
impl Spring {
    fn follow(&mut self, target: f32, dt: f32, hz: f32) -> f32 {
        let w = std::f32::consts::TAU * hz;
        // Bound the step even after a suspended laptop resumes.
        let dt = dt.clamp(0., 0.12);
        let steps = (dt * 120.).ceil().max(1.) as u32;
        let h = dt / steps as f32;
        for _ in 0..steps {
            self.v += ((target - self.x) * w * w - 1.28 * w * self.v) * h;
            self.x += self.v * h;
        }
        self.x - target
    }
}

#[derive(Default)]
struct Look {
    from: f32,
    to: f32,
    start: f32,
    next: f32,
}
impl Look {
    fn sample(&self, t: f32, delay: f32, duration: f32) -> f32 {
        self.from + (self.to - self.from) * ease((t - self.start - delay) / duration)
    }
    fn turn(&mut self, t: f32, to: f32, hold: f32) {
        self.from = self.sample(t, 0., 0.09);
        self.to = to;
        self.start = t;
        self.next = t + hold;
    }
}

pub(super) struct Actor {
    look: Look,
    blink: f32,
    next_blink: f32,
    last_sound: f32,
    speaking: bool,
    last_caller: f32,
    listening: bool,
    nod_at: f32,
    attention: f32,
    ears: Spring,
    whiskers: Spring,
}
impl Default for Actor {
    fn default() -> Self {
        Self {
            look: Look {
                next: 3.4,
                ..Default::default()
            },
            blink: -10.,
            next_blink: 4.2,
            last_sound: -10.,
            speaking: false,
            last_caller: -10.,
            listening: false,
            nod_at: -10.,
            attention: 0.,
            ears: Spring::default(),
            whiskers: Spring::default(),
        }
    }
}

impl Actor {
    pub fn pose(
        &mut self,
        rig: &mut RigParams,
        rng: &mut Rng,
        t: f32,
        dt: f32,
        voice: f32,
        look_aways: bool,
        headphones: bool,
        caller: f32,
        beat: f32,
    ) -> Motion {
        if voice > 0.13 {
            self.last_sound = t;
        }
        let speaking = t - self.last_sound < 0.29;
        let change = speaking != self.speaking;
        self.speaking = speaking;
        if caller > 0.14 && !speaking {
            self.last_caller = t;
        }
        let listening = !speaking && t - self.last_caller < 0.21;
        if !speaking && self.listening && !listening && t - self.nod_at > 1.4 {
            self.nod_at = t;
        }
        self.listening = listening;
        self.attention += (listening as u8 as f32 - self.attention) * (1. - (-dt * 6.).exp());
        let engaged = speaking || t - self.last_caller < 0.8;
        let returning = self.look.to != 0. && (engaged || !look_aways || t >= self.look.next);
        let leaving = self.look.to == 0. && !engaged && look_aways && t >= self.look.next;
        if returning {
            self.look.turn(t, 0., rng.range(4.6, 8.5) as f32);
        } else if leaving {
            let side = if rng.f() < 0.5 { -1. } else { 1. };
            self.look.turn(
                t,
                side * rng.range(0.74, 1.) as f32,
                rng.range(0.7, 1.25) as f32,
            );
        }
        if t - self.blink > 1.45 && (change || leaving || returning || t >= self.next_blink) {
            self.blink = t + rng.range(0.01, 0.075) as f32;
            self.next_blink = t + rng.range(4.7, 7.1) as f32;
        }
        rig.auto_blink = false;
        rig.lids = rig.lids.max(pulse(t - self.blink, 0.065, 0.17));
        let eyes = self.look.sample(t, 0., 0.09);
        let head = self.look.sample(t, 0.10, 0.32);
        let body = self.look.sample(t, 0.22, 0.46);
        let phase = (t / 3.9 + 0.03 * (0.73 * t).sin()).fract();
        let breath = pulse(phase, 0.38, 1.);
        let shift = (0.67 * t).sin() + 0.3 * (1.26 * t).sin();
        let yaw = 5.6 * head + 1.35 * (1.14 * t).sin() + 0.55 * (1.83 * t).sin();
        let pitch = beat - 3.2 * pulse(t - self.nod_at, 0.16, 0.46) + 1.3 * (1.14 * t + 0.9).cos()
            - 1.6 * head.abs()
            + 0.6 * breath;
        let roll = 2.6 * self.attention - 1.6 * head + 1.15 * (0.83 * t + 0.6).sin();
        let lag = self.ears.follow(yaw + pitch * 0.6, dt, 2.6);
        let whisk = self.whiskers.follow(yaw - pitch, dt, 3.4);
        let flick = pulse(t - self.blink - 0.07, 0.09, 0.36);
        let ear = if headphones { 0.25 } else { 1. };
        rig.whisker_fan += (0.06 * breath + 0.05 * whisk).clamp(-0.18, 0.18);
        rig.whisker_sweep += (0.05 + 0.045 * whisk.abs() + 0.07 * flick).min(0.26);
        Motion {
            arms: None,
            spine: Mat4::from_translation(Vec3::Y * (0.00055 * breath))
                * Mat4::from_quat(turn(1.3 * body, -0.53 * breath, 0.52 * shift)),
            head: turn(yaw, -pitch, roll),
            ears: [1., -1.].map(|side| {
                turn(
                    0.,
                    ear * (0.68 * lag + side * 1.9 * flick - 2.5 * self.attention).clamp(-3., 3.),
                    ear * side * 0.8 * lag,
                )
            }),
            focus: Vec3::new(
                1.16 * eyes + 0.025 * (t * 2.2).sin(),
                -0.33 * eyes.abs() + 0.018 * (t * 1.64).sin(),
                0.,
            ),
        }
    }
}

fn turn(yaw: f32, pitch: f32, roll: f32) -> Quat {
    Quat::from_rotation_y(yaw.to_radians())
        * Quat::from_rotation_x(pitch.to_radians())
        * Quat::from_rotation_z(roll.to_radians())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attention_leads_and_secondary_motion_settles() {
        let mut look = Look::default();
        look.turn(1., 1., 1.);
        for (elapsed, eyes, head, spine) in [
            (0.08, true, false, false),
            (0.18, true, true, false),
            (0.3, true, true, true),
        ] {
            let t = 1. + elapsed;
            assert_eq!(look.sample(t, 0., 0.09) > 0., eyes);
            assert_eq!(look.sample(t, 0.1, 0.32) > 0., head);
            assert_eq!(look.sample(t, 0.22, 0.46) > 0., spine);
        }
        let mut spring = Spring::default();
        assert!(spring.follow(1., 1. / 30., 2.6) < 0.);
        for _ in 0..60 {
            spring.follow(1., 1. / 30., 2.6);
        }
        assert!((spring.x - 1.).abs() < 0.001);
    }
}
