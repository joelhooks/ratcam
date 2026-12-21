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
    gap_start: Option<f32>,
    gap_blink: f32,
    last_sound: f32,
    pub(super) speaking: bool,
    last_caller: f32,
    pub(super) listening: bool,
    phrase_start: f32,
    first_pause: Option<f32>,
    thought_due: f32,
    nod_at: f32,
    hold_at: Option<f32>,
    resume_at: Option<f32>,
    blink_on_pause: bool,
    attention: f32,
    settle: f32,
    ears: Spring,
    ear_dip: f32,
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
            gap_start: None,
            gap_blink: -10.,
            last_sound: -10.,
            speaking: false,
            last_caller: -10.,
            listening: false,
            phrase_start: -10.,
            first_pause: None,
            thought_due: f32::INFINITY,
            nod_at: -10.,
            hold_at: None,
            resume_at: None,
            blink_on_pause: false,
            attention: 0.,
            settle: 0.,
            ears: Spring::default(),
            ear_dip: 0.,
            whiskers: Spring::default(),
        }
    }
}

impl Actor {
    // Use the incoming level, not the release tail. Only the speaking
    // window can arm this cue; a caller taking the floor cancels it.
    pub fn cue_gap(&mut self, t: f32, input: f32, caller: f32, enabled: bool) {
        if !enabled || !self.speaking || input > 0.125 || caller > 0.14 {
            self.gap_start = None;
            return;
        }
        let start = *self.gap_start.get_or_insert(t);
        // Check the refractory period at gap entry: never fire late just
        // because the cooldown expired during an already quiet hold.
        if t - start >= 0.18 && start - self.gap_blink.max(self.blink) > 1.45 {
            self.gap_blink = t;
        }
    }

    fn lid_time(&self) -> f32 {
        // Keep the original event clock for RNG, ears and gaze. Replace
        // the nearby lid closure rather than stacking a second blink.
        if self.blink < self.gap_blink + 0.85 {
            self.gap_blink
        } else {
            self.blink
        }
    }

    // A single pole can trail the downstroke and catch up on release,
    // but cannot ring. Ignore the positive anticipation and caller nods.
    pub fn trail_dip(&mut self, beat: f32, dt: f32, enabled: bool) {
        if !enabled {
            self.ear_dip = 0.;
            return;
        }
        let dip = beat.min(0.);
        self.ear_dip += (dip - self.ear_dip) * (1. - (-dt / 0.075).exp());
        if dip == 0. && self.ear_dip.abs() < 0.02 {
            self.ear_dip = 0.;
        }
    }

    // Redirect the existing fixation, not the gesture or idle clocks.
    // Eyes emerge from the gap blink looking aside, then lead the head
    // back to camera. Let the first listening nod carry the downward look.
    pub fn break_gaze(&self, motion: &mut Motion, rig: &mut RigParams, t: f32) {
        let age = t - self.gap_blink;
        if (0.0..0.42).contains(&age) && self.last_caller < self.gap_blink {
            let aside = ease(age / 0.08) * (1. - ease((age - 0.18) / 0.11));
            let replace = ease(age / 0.08) * (1. - ease((age - 0.30) / 0.12));
            motion.focus = motion.focus * (1. - replace) + Vec3::new(2.35, 0.65, 0.) * aside;
            motion.head = turn(4.5 * pulse(age - 0.08, 0.13, 0.33), 0., 0.) * motion.head;
        }
        if let Some(start) = self.first_pause {
            let age = t - start;
            let down = ease(age / 0.08) * (1. - ease((age - 0.19) / 0.14));
            motion.focus.y -= 1.85 * down;
            // The upper lid follows the downcast eye without closing it.
            rig.lids = rig.lids.max(0.26 * down);
        }
    }

    pub fn nod(&self, t: f32) -> f32 {
        pulse(t - self.nod_at, 0.16, 0.46)
    }

    pub fn shift_weight(&mut self, motion: &mut Motion, t: f32, dt: f32, enabled: bool) {
        // The second pause already relaxes the right wrist. Carry that side
        // down in a small arc. Unwind as the eyes refocus, before the head turns.
        // A long silence, interruption or toggle also eases back to neutral.
        let holding = enabled && self.resume_at.is_none()
            && self.hold_at.is_some_and(|start| t - start < 0.88);
        let step = dt.clamp(0., 0.12) / if holding { 0.38 } else { -0.52 };
        self.settle = (self.settle + step).clamp(0., 1.);
        if self.settle > 0. {
            let amount = ease(self.settle);
            motion.spine *= Mat4::from_translation(Vec3::new(-0.00032, -0.00042, 0.) * amount)
                * Mat4::from_quat(turn(0., 0., 1.65 * amount));
        }
    }

    pub fn relax_wrist(&self, motion: &mut Motion, t: f32) {
        let (Some(start), Some(arms)) = (self.hold_at, &mut motion.arms) else {
            return;
        };
        // Right paw in its own post-bind frame. Let gravity take it down,
        // then let it recover more slowly than the glance.
        let age = t - start;
        let amount = ease(age / 0.42) * (1. - ease((age - 0.76) / 0.56));
        let wrist = ratcam_avatar::character::ARM_JOINTS
            .iter()
            .position(|&n| n == "paw_r")
            .unwrap();
        arms[wrist] *= Quat::from_rotation_z(-0.23 * amount);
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
        refocus: bool,
        listening_blink: bool,
    ) -> Motion {
        if voice > 0.13 {
            if quiet && t - self.last_sound > 0.9 {
                self.thought_due = t + rng.range(1.65, 2.45) as f32;
            }
            self.first_pause = None;
            self.last_sound = t;
        }
        let speaking = t - self.last_sound < 0.29;
        let change = speaking != self.speaking;
        self.speaking = speaking;
        if !refocus || !listening_blink || speaking {
            self.blink_on_pause = false;
        }
        if !refocus || speaking || self.hold_at.is_some_and(|start| t - start > 1.6) {
            self.hold_at = None;
            self.resume_at = None;
        }
        if caller > 0.14 && !speaking {
            if !self.listening && self.hold_at.is_some() && self.resume_at.is_none() {
                self.resume_at = Some(t);
                // The phrase can outlast the wrist and gaze animation.
                self.blink_on_pause = listening_blink;
            }
            if !self.listening {
                if t - self.last_caller > 2.5 {
                    self.first_pause = None;
                }
                self.phrase_start = t;
            }
            self.last_caller = t;
        }
        let listening = !speaking && t - self.last_caller < 0.21;
        // A brief meter spike is not a phrase. Respond once to the pause,
        // without bobbing back to neutral between syllables.
        let phrase = self.last_caller - self.phrase_start;
        if !speaking && self.listening && !listening && (!quiet || phrase >= 0.22) {
            self.first_pause.get_or_insert(t);
            if refocus && t - self.nod_at <= 1.7 {
                // A second nearby pause gets a hold, not another identical nod.
                self.hold_at = Some(t);
                self.resume_at = None;
            } else if t - self.nod_at > 1.4 {
                self.nod_at = t;
                if self.blink_on_pause && t - self.blink.max(self.gap_blink) > 0.85 {
                    // Wait for the confirmed pause, then let the lids lead the
                    // head by three frames. Never predict an end mid-word.
                    self.blink = t;
                    self.next_blink = t + rng.range(4.7, 7.1) as f32;
                    self.nod_at += 0.10;
                }
            }
        }
        if !listening {
            self.blink_on_pause = false;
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
        if t - self.blink > 1.45
            && (change
                || leaving
                || returning
                || (t >= self.next_blink && (!self.blink_on_pause || t - self.phrase_start > 2.5)))
        {
            // Do not hide the saccade behind the lid.
            self.blink = t + if quiet && (leaving || returning) {
                0.21
            } else {
                rng.range(0.01, 0.075) as f32
            };
            self.next_blink = t + rng.range(4.7, 7.1) as f32;
        }
        rig.auto_blink = false;
        rig.lids = rig.lids.max(pulse(t - self.lid_time(), 0.065, 0.17));
        let eyes = self.look.sample(t, 0., 0.09);
        let refix = self
            .resume_at
            .map_or(0., |start| pulse(t - start, 0.105, 0.46));
        // The eye highlight is small at webcam scale. A slight delayed turn
        // carries the new fixation without adding another pitch accent.
        let follow = self
            .resume_at
            .map_or(0., |start| pulse(t - start - 0.15, 0.19, 0.69));
        let head = self.look.sample(t, if quiet { 0.15 } else { 0.10 }, 0.32) - 0.22 * follow;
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
        let overlap = if self.ear_dip == 0. {
            0.
        } else {
            // Carry the lag into the silhouette: pitch alone moves the
            // tips mostly in depth from the front-facing call camera.
            (3.6 * (beat.min(0.) - self.ear_dip)).clamp(-4., 4.)
        };
        rig.whisker_fan += (0.06 * breath + 0.05 * whisk).clamp(-0.18, 0.18);
        rig.whisker_sweep += (0.05 + 0.045 * whisk.abs() + 0.07 * flick).min(0.26);
        Motion {
            arms: None,
            muzzle: Default::default(),
            paws: None,
            spine: Mat4::from_translation(Vec3::Y * (0.00055 * breath))
                * Mat4::from_quat(turn(1.3 * body, -0.53 * breath, drift * 0.52 * shift)),
            head: turn(yaw, -pitch, roll),
            ears: [1., -1.].map(|side| {
                turn(
                    0.,
                    ear * (0.68 * lag + side * 1.9 * flick - 2.5 * self.attention + 0.5 * overlap)
                        .clamp(-3., 3.),
                    ear * side
                        * if quiet {
                            (0.8 * lag - overlap).clamp(-4., 4.)
                        } else {
                            0.8 * lag
                        },
                )
            }),
            focus: Vec3::new(
                (if quiet { 1.68 } else { 1.16 }) * eyes + 0.025 * (t * 2.2).sin() - 1.12 * refix,
                -0.33 * eyes.abs() + 0.018 * (t * 1.64).sin() - 0.19 * refix,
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
    fn eyes_lead_and_return_without_changing_the_nod_or_paws() {
        let actor = Actor { gap_blink: 1., ..Actor::default() };
        let sample = |t| {
            let mut motion = Motion::default();
            actor.break_gaze(&mut motion, &mut RigParams::default(), t);
            motion
        };
        assert!(sample(1.06).focus.x > 1.);
        assert_eq!(sample(1.06).head, Quat::IDENTITY);
        assert_ne!(sample(1.20).head, Quat::IDENTITY);
        assert_eq!(sample(1.30).focus, Vec3::ZERO);
        assert_eq!(sample(1.44).head, Quat::IDENTITY);
        let mut actor = Actor::default();
        let mut rng = Rng(41);
        let mut looks = Vec::new();
        for frame in 0..130 {
            let t = frame as f32 / 30.;
            let caller = if (1..24).contains(&frame) || (44..74).contains(&frame) {
                0.8
            } else {
                0.
            };
            let mut motion = actor.pose(
                &mut RigParams::default(), &mut rng, t, 1. / 30., 0., true,
                false, caller, 0., true, true, true,
            );
            let (head, focus) = (motion.head, motion.focus);
            let mut rig = RigParams::default();
            actor.break_gaze(&mut motion, &mut rig, t);
            assert!(rig.lids <= 0.26);
            assert_eq!(motion.head, head);
            assert!(motion.arms.is_none());
            if motion.focus.y < focus.y - 0.1 {
                assert!(rig.lids > 0.);
                looks.push(frame);
            }
        }
        assert!(!looks.is_empty() && looks.iter().all(|f| (30..41).contains(f)));
    }

    #[test]
    fn ears_trail_only_the_dip_and_settle_without_ringing() {
        let mut actor = Actor::default();
        let mut last = 0.;
        let mut signs = Vec::new();
        for frame in 0..30 {
            let age = frame as f32 / 30.;
            let beat = 0.72 * (1.2 * pulse(age, 0.075, 0.15)
                - 3.8 * pulse(age - 0.08, 0.13, 0.41));
            actor.trail_dip(beat, 1. / 30., true);
            let delta = beat.min(0.) - actor.ear_dip;
            if delta != 0. && signs.last() != Some(&delta.signum()) {
                signs.push(delta.signum());
            }
            if delta.abs() > 0.1 {
                last = age;
            }
        }
        assert_eq!(signs, [-1., 1.]);
        assert!(last <= 0.49 + 4. / 30.);
        assert_eq!(actor.ear_dip, 0.);
        actor.trail_dip(-2., 1. / 30., false);
        assert_eq!(actor.ear_dip, 0.);
    }

    #[test]
    fn gap_requires_continuous_quiet_and_replaces_the_nearby_blink() {
        let mut actor = Actor { speaking: true, ..Actor::default() };
        for (t, input, caller) in [
            (0., 0., 0.), (0.15, 0., 0.), (0.16, 0.7, 0.),
            (0.2, 0., 0.), (0.39, 0., 0.8),
            (0.4, 0., 0.), (0.56, 0., 0.),
        ] {
            actor.cue_gap(t, input, caller, true);
            assert!(actor.lid_time() < 0.);
        }
        actor.cue_gap(0.59, 0., 0., true);
        assert_eq!(actor.lid_time(), 0.59);
        actor.blink = 0.9;
        actor.cue_gap(1., 0., 0., true);
        assert_eq!(actor.lid_time(), 0.59);
        actor.cue_gap(3., 0., 0., true);
        assert_eq!(actor.lid_time(), 0.59);
        actor.blink = 1.6;
        assert_eq!(actor.lid_time(), 1.6);
        actor.cue_gap(3.01, 0.8, 0., true);
        actor.cue_gap(3.02, 0., 0., true);
        actor.cue_gap(3.22, 0., 0., true);
        assert_eq!(actor.lid_time(), 1.6);
        actor.speaking = false;
        actor.cue_gap(4., 0., 0., true);
        assert_eq!(actor.lid_time(), 1.6);
    }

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
                false,
                false,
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
    fn weight_shift_is_bounded_and_releases_even_if_interrupted() {
        let mut actor = Actor::default();
        let sample = |actor: &mut Actor, enabled, t| {
            let mut motion = Motion::default();
            actor.shift_weight(&mut motion, t, 1. / 30., enabled);
            motion.spine.transform_point3(Vec3::new(-0.025, 0.052, 0.))
        };
        let rest = sample(&mut actor, true, 0.);
        actor.hold_at = Some(0.);
        assert_eq!(sample(&mut actor, false, 0.), rest);
        let first = sample(&mut actor, true, 0.);
        assert!(first.distance(rest) < 0.0001);
        for i in 1..15 { sample(&mut actor, true, i as f32 / 30.); }
        let peak = sample(&mut actor, true, 0.5);
        assert!(peak.x < rest.x && peak.y < rest.y);
        assert!((0.0018..0.0025).contains(&peak.distance(rest)));
        actor.resume_at = Some(0.53);
        let release = sample(&mut actor, true, 0.53);
        assert!(release.distance(rest) < peak.distance(rest));
        assert!(release.distance(peak) < 0.0001);
        actor.hold_at = None;
        actor.resume_at = None;
        for i in 0..16 { sample(&mut actor, true, 0.57 + i as f32 / 30.); }
        assert_eq!(sample(&mut actor, true, 1.2), rest);
    }

    #[test]
    fn a_second_pause_relaxes_only_one_wrist_and_the_return_moves_the_eyes_once() {
        let mut actor = Actor::default();
        let mut rng = Rng(17);
        let mut nods = Vec::new();
        for frame in 0..144 {
            let t = frame as f32 / 30.;
            let caller = if frame < 24 || (44..67).contains(&frame) || (88..117).contains(&frame) {
                0.8
            } else {
                0.
            };
            let before = actor.nod_at;
            let mut motion = actor.pose(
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
                true,
                false,
            );
            if actor.nod_at != before {
                nods.push(frame);
            }
            motion.arms = Some([Quat::IDENTITY; 6]);
            actor.shift_weight(&mut motion, t, 1. / 30., true);
            if frame < 73 || frame >= 104 {
                assert_eq!(actor.settle, 0.);
            }
            if frame == 87 {
                assert_eq!(actor.settle, 1.);
            }
            actor.relax_wrist(&mut motion, t);
            let arms = motion.arms.unwrap();
            if frame == 87 {
                assert!(arms[5].z < -0.1);
                assert_eq!(arms[..5], [Quat::IDENTITY; 5]);
                assert!(motion.focus.x.abs() < 0.03);
            }
            if frame == 91 {
                assert!(motion.focus.x < -0.7);
            }
            if frame == 114 {
                assert!(motion.focus.x.abs() < 0.03);
                assert_eq!(arms, [Quat::IDENTITY; 6]);
            }
        }
        assert_eq!(nods, [30, 123]);
    }

    #[test]
    fn blink_only_leads_the_nod_after_refocus_even_when_the_phrase_outlasts_the_hold() {
        for enabled in [false, true] {
            let mut actor = Actor {
                next_blink: 20.,
                ..Default::default()
            };
            let mut rng = Rng(37);
            let mut shut = Vec::new();
            let mut nods = Vec::new();
            for frame in 0..222 {
                let t = frame as f32 / 30.;
                let speaking = frame < 24
                    || (44..67).contains(&frame)
                    || (88..151).contains(&frame)
                    || (178..208).contains(&frame);
                let mut rig = RigParams::default();
                let before = actor.nod_at;
                actor.pose(
                    &mut rig,
                    &mut rng,
                    t,
                    1. / 30.,
                    0.,
                    true,
                    false,
                    if speaking { 0.8 } else { 0. },
                    0.,
                    true,
                    true,
                    enabled,
                );
                if actor.nod_at != before {
                    nods.push((actor.nod_at * 30.).round() as i32);
                }
                if rig.lids > 0.9 {
                    assert_eq!(actor.nod(t), 0.);
                    shut.push(frame);
                }
            }
            assert_eq!(nods, [30, if enabled { 160 } else { 157 }, 214]);
            if enabled {
                assert_eq!(shut, [159]);
            } else {
                assert!(shut.is_empty());
            }
        }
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
