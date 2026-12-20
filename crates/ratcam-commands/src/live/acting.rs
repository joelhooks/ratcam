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
    head_from: f32,
    body_from: f32,
    to: f32,
    start: f32,
    next: f32,
}
impl Look {
    fn sample(&self, t: f32, delay: f32, duration: f32) -> f32 {
        let from = if delay == 0. {
            self.from
        } else if delay < 0.2 {
            self.head_from
        } else {
            self.body_from
        };
        from + (self.to - from) * ease((t - self.start - delay) / duration)
    }
    fn turn(&mut self, t: f32, to: f32, hold: f32, quiet: bool) {
        // An incoming voice may interrupt a glance while only the eyes have moved.
        self.head_from = self.sample(t, if quiet { 0.15 } else { 0.10 }, 0.32);
        self.body_from = self.sample(t, if quiet { 0.28 } else { 0.22 }, 0.46);
        self.from = self.sample(t, 0., 0.09);
        if !quiet {
            self.head_from = self.from;
            self.body_from = self.from;
        }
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
    pub(super) listening: bool,
    phrase_start: f32,
    thought_due: f32,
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
            phrase_start: -10.,
            thought_due: f32::INFINITY,
            nod_at: -10.,
            attention: 0.,
            ears: Spring::default(),
            whiskers: Spring::default(),
        }
    }
}

impl Actor {
    pub fn nod(&self, t: f32) -> f32 {
        pulse(t - self.nod_at, 0.16, 0.46)
    }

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
        quiet: bool,
    ) -> Motion {
        if voice > 0.13 {
            if quiet && t - self.last_sound > 0.9 {
                self.thought_due = t + rng.range(1.65, 2.45) as f32;
            }
            self.last_sound = t;
        }
        let speaking = t - self.last_sound < 0.29;
        let change = speaking != self.speaking;
        self.speaking = speaking;
        if caller > 0.14 && !speaking {
            if !self.listening {
                self.phrase_start = t;
            }
            self.last_caller = t;
        }
        let listening = !speaking && t - self.last_caller < 0.21;
        // A brief meter spike is not a phrase. Respond once to the pause,
        // without bobbing back to neutral between syllables.
        let phrase = self.last_caller - self.phrase_start;
        if !speaking
            && self.listening
            && !listening
            && t - self.nod_at > 1.4
            && (!quiet || phrase >= 0.22)
        {
            self.nod_at = t;
        }
        self.listening = listening;
        let attending = quiet && !speaking && t - self.last_caller < 1.15;
        let attentive = listening || attending;
        self.attention += (attentive as u8 as f32 - self.attention) * (1. - (-dt * 6.).exp());
        let engaged = speaking || attending || t - self.last_caller < 0.8;
        // One brief thought glance within a sustained line, never during a caller turn.
        let thought = quiet && speaking && t >= self.thought_due && t - self.last_caller > 1.;
        let returning = self.look.to != 0.
            && ((!quiet && engaged)
                || attending
                || (quiet && speaking && change)
                || !look_aways
                || t >= self.look.next);
        let leaving =
            self.look.to == 0. && look_aways && (thought || (!engaged && t >= self.look.next));
        if returning {
            self.look.turn(t, 0., rng.range(4.6, 8.5) as f32, quiet);
        } else if leaving {
            if thought {
                self.thought_due = f32::INFINITY;
            }
            let side = if rng.f() < 0.5 { -1. } else { 1. };
            self.look.turn(
                t,
                side * rng.range(0.74, 1.) as f32,
                if thought {
                    0.62
                } else {
                    rng.range(0.7, 1.25) as f32
                },
                quiet,
            );
        }
        if t - self.blink > 1.45 && (change || leaving || returning || t >= self.next_blink) {
            // Do not hide the saccade behind the lid.
            self.blink = t + if quiet && (leaving || returning) {
                0.21
            } else {
                rng.range(0.01, 0.075) as f32
            };
            self.next_blink = t + rng.range(4.7, 7.1) as f32;
        }
        rig.auto_blink = false;
        rig.lids = rig.lids.max(pulse(t - self.blink, 0.065, 0.17));
        let eyes = self.look.sample(t, 0., 0.09);
        let head = self.look.sample(t, if quiet { 0.15 } else { 0.10 }, 0.32);
        let body = self.look.sample(t, if quiet { 0.28 } else { 0.22 }, 0.46);
        let phase = (t / 3.9 + 0.03 * (0.73 * t).sin()).fract();
        let still = if quiet {
            0.55 + 0.36 * self.attention
        } else {
            0.
        };
        let drift = 1. - still;
        let breath = pulse(phase, 0.38, 1.) * (1. - 0.45 * still);
        let shift = (0.67 * t).sin() + 0.3 * (1.26 * t).sin();
        let yaw = 5.6 * head + drift * (1.35 * (1.14 * t).sin() + 0.55 * (1.83 * t).sin());
        let pitch = beat - 3.2 * self.nod(t) + drift * 1.3 * (1.14 * t + 0.9).cos()
            - 1.6 * head.abs()
            + 0.6 * breath;
        let roll = 2.6 * self.attention - 1.6 * head + drift * 1.15 * (0.83 * t + 0.6).sin();
        let lag = self
            .ears
            .follow(yaw + pitch * 0.6, dt, if quiet { 1.65 } else { 2.6 });
        let whisk = self.whiskers.follow(yaw - pitch, dt, 3.4);
        let flick = pulse(t - self.blink - 0.07, 0.09, 0.36);
        let ear = if headphones { 0.25 } else { 1. };
        rig.whisker_fan += (0.06 * breath + 0.05 * whisk).clamp(-0.18, 0.18);
        rig.whisker_sweep += (0.05 + 0.045 * whisk.abs() + 0.07 * flick).min(0.26);
        Motion {
            arms: None,
            spine: Mat4::from_translation(Vec3::Y * (0.00055 * breath))
                * Mat4::from_quat(turn(1.3 * body, -0.53 * breath, drift * 0.52 * shift)),
            head: turn(yaw, -pitch, roll),
            ears: [1., -1.].map(|side| {
                turn(
                    0.,
                    ear * (0.68 * lag + side * 1.9 * flick - 2.5 * self.attention).clamp(-3., 3.),
                    ear * side
                        * if quiet {
                            (0.8 * lag).clamp(-4., 4.)
                        } else {
                            0.8 * lag
                        },
                )
            }),
            focus: Vec3::new(
                (if quiet { 1.68 } else { 1.16 }) * eyes + 0.025 * (t * 2.2).sin(),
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
    fn interrupted_glance_does_not_teleport_the_head_or_spine() {
        let mut look = Look::default();
        look.turn(1., 1., 1., true);
        look.turn(1.12, 0., 1., true);
        assert!(look.sample(1.12, 0., 0.09) > 0.99);
        assert_eq!(look.sample(1.12, 0.15, 0.32), 0.);
        assert_eq!(look.sample(1.12, 0.28, 0.46), 0.);
    }

    #[test]
    fn caller_pauses_get_one_nod_but_a_meter_spike_gets_none() {
        let mut actor = Actor::default();
        let mut rng = Rng(41);
        let mut starts = Vec::new();
        for frame in 0..165 {
            let t = frame as f32 / 30.;
            let caller = if frame == 1 || (35..60).contains(&frame) || (80..105).contains(&frame) {
                0.8
            } else {
                0.
            };
            let before = actor.nod_at;
            actor.pose(
                &mut RigParams::default(),
                &mut rng,
                t,
                1. / 30.,
                0.,
                true,
                false,
                caller,
                0.,
                true,
            );
            if actor.nod_at != before {
                starts.push(frame);
            }
            if (55..130).contains(&frame) {
                assert!(actor.attention > 0.95);
            }
        }
        assert_eq!(starts, [66, 111]);
    }

    #[test]
    fn attention_leads_and_secondary_motion_settles() {
        let mut look = Look::default();
        look.turn(1., 1., 1., false);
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
