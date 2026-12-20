//! A single arm track over the authored empty-paw rest. Changing gestures
//! crossfades from the current sample, not from the bind (prop grip) pose.
use super::acting::ease;
use crate::{CmdError, Session};
use anyhow::{Result, ensure};
use ratcam_avatar::{Quat, character::ARM_JOINTS, rat::Socket};
use serde::Deserialize;
use std::collections::BTreeMap;

type Arms = [Quat; 6];
#[derive(Deserialize)]
struct File {
    version: u32,
    gestures: BTreeMap<String, Vec<Key>>,
}
#[derive(Deserialize)]
struct Key {
    ms: u32,
    bones: BTreeMap<String, [f32; 4]>,
}
struct Track(Vec<(f32, Arms)>);
impl Track {
    fn at(&self, age: f32) -> Option<Arms> {
        let pair = self.0.windows(2).find(|p| p[1].0 > age)?;
        let [(a, from), (b, to)] = [pair[0], pair[1]];
        Some(mix(from, to, ease((age - a) / (b - a))))
    }
}
struct Set {
    rest: Arms,
    left: Track,
    right: Track,
    wave: Track,
}

fn mix(a: Arms, b: Arms, u: f32) -> Arms {
    std::array::from_fn(|i| a[i].slerp(b[i], u))
}

impl Set {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let file: File = serde_json::from_slice(bytes)?;
        ensure!(file.version == 1, "unsupported gesture version");
        let read = |name: &str| -> Result<Track> {
            let keys = file
                .gestures
                .get(name)
                .ok_or_else(|| anyhow::anyhow!("missing {name}"))?;
            ensure!(
                keys.first().is_some_and(|k| k.ms == 0)
                    && keys.windows(2).all(|p| p[1].ms > p[0].ms),
                "invalid key times in {name}"
            );
            let mut samples = Vec::new();
            for key in keys {
                let mut arms = [Quat::IDENTITY; 6];
                for (slot, bone) in arms.iter_mut().zip(ARM_JOINTS) {
                    let q = Quat::from_array(
                        *key.bones
                            .get(bone)
                            .ok_or_else(|| anyhow::anyhow!("missing {bone}"))?,
                    );
                    ensure!(
                        (q.length_squared() - 1.).abs() < 0.002,
                        "invalid {bone} rotation"
                    );
                    *slot = q.normalize();
                }
                samples.push((key.ms as f32 / 1000., arms));
            }
            Ok(Track(samples))
        };
        let rest = read("rest_empty")?.0[0].1;
        let motion = |name: &str| -> Result<Track> {
            let track = read(name)?;
            ensure!(track.0.len() >= 3, "missing apex in {name}");
            for &(_, arms) in [&track.0[0], track.0.last().unwrap()] {
                ensure!(
                    arms.iter().zip(rest).all(|(a, b)| a.dot(b).abs() > 0.9999),
                    "{name} must start and end at rest"
                );
            }
            Ok(track)
        };
        Ok(Self {
            rest,
            left: motion("beat_l")?,
            right: motion("beat_r")?,
            wave: motion("wave")?,
        })
    }
}

#[derive(Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Gesture {
    Beat,
    Wave,
}

#[derive(Default)]
pub(crate) struct Player {
    set: Option<Set>,
    active: Option<(Gesture, f32, f32)>,
    left: bool,
    transition: Option<(Arms, f32)>,
    previous: Option<Arms>,
    clock: f32,
    cooldown: f32,
    envelope: f32,
}

pub(crate) fn eligible(s: &Session) -> bool {
    s.model.preset.as_deref() == Some("eye-contact")
        && !s.model.wardrobe.worn.iter().any(|w| {
            s.lib
                .items
                .get(&w.item)
                .is_some_and(|i| i.socket == Socket::PropR)
        })
}

impl Player {
    pub fn load(root: &std::path::Path) -> Self {
        let path = root.join("gestures/gestures.json");
        let mut player = Self::default();
        if path.is_file() {
            match std::fs::read(path)
                .map_err(anyhow::Error::from)
                .and_then(|b| Set::parse(&b))
            {
                Ok(set) => player.set = Some(set),
                Err(e) => eprintln!("gestures unavailable: {e}"),
            }
        }
        player
    }

    /// Same clock and side as the sampled track, including manual waves.
    pub(super) fn phase(&self) -> Option<(Gesture, usize, f32, f32)> {
        let (gesture, start, _) = self.active?;
        let set = self.set.as_ref()?;
        let track = match gesture {
            Gesture::Wave => &set.wave,
            Gesture::Beat if self.left => &set.left,
            Gesture::Beat => &set.right,
        };
        Some((gesture, usize::from(!self.left), self.clock - start, track.0.last()?.0))
    }

    pub fn at_rest(&self) -> bool {
        self.active.is_none() && self.transition.is_none()
    }

    pub fn play(&mut self, gesture: Option<Gesture>) -> Result<(), CmdError> {
        if self.set.is_none() {
            return Err(CmdError::new("unavailable", "no live gesture pack"));
        }
        self.transition = self.previous.map(|arms| (arms, self.clock));
        self.active = gesture.map(|g| (g, self.clock, 1.));
        self.cooldown = self.clock + 1.2;
        if matches!(gesture, Some(Gesture::Beat)) {
            self.left = !self.left;
        }
        Ok(())
    }

    pub fn sample(
        &mut self,
        t: f32,
        dt: f32,
        voice: f32,
        allowed: bool,
        quiet: bool,
    ) -> (Option<Arms>, f32) {
        self.clock = t;
        let Some(set) = &self.set else {
            return (None, 0.);
        };
        if !allowed {
            self.active = None;
            self.previous = None;
            self.transition = None;
            return (None, 0.);
        }
        // Stress is a rise over recent speech, not a level held across a vowel.
        let attack = voice - self.envelope;
        self.envelope += attack * (1. - (-dt * 4.).exp());
        if self.active.is_none() && t >= self.cooldown && voice > 0.49 && attack > 0.18 {
            self.left = !self.left;
            self.active = Some((Gesture::Beat, t, 0.72));
            self.cooldown = t + 1.28;
        }
        let mut arms = set.rest;
        let mut nod = 0.;
        if let Some((gesture, start, weight)) = self.active {
            let age = t - start;
            let track = match gesture {
                Gesture::Wave => &set.wave,
                Gesture::Beat if self.left => &set.left,
                Gesture::Beat => &set.right,
            };
            // Keep the accent on its authored key. From the apex, let the
            // wrists trail the sleeves by up to three frames on the return.
            let wrist_age = if quiet && matches!(gesture, Gesture::Beat) {
                age - 0.10 * ease((age - 0.205) / 0.28)
            } else {
                age
            };
            if let Some(wrists) = track.at(wrist_age) {
                let mut pose = track.at(age).unwrap_or(set.rest);
                for (i, bone) in ARM_JOINTS.iter().enumerate() {
                    if bone.starts_with("paw_") {
                        pose[i] = wrists[i];
                    }
                }
                arms = mix(set.rest, pose, weight);
                if matches!(gesture, Gesture::Beat) {
                    nod = weight
                        * (1.2 * super::acting::pulse(age, 0.075, 0.15)
                            - 3.8 * super::acting::pulse(age - 0.08, 0.13, 0.41));
                }
            } else {
                self.active = None;
            }
        }
        if let Some((from, start)) = self.transition {
            let u = ease((t - start) / 0.18);
            arms = mix(from, arms, u);
            if u >= 1. {
                self.transition = None;
            }
        }
        self.previous = Some(arms);
        (Some(arms), nod)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> serde_json::Value {
        let key = |ms, angle| {
            let q = Quat::from_rotation_x(angle).to_array();
            let bones = ARM_JOINTS
                .map(|n| (n, q))
                .into_iter()
                .collect::<BTreeMap<_, _>>();
            json!({"ms":ms,"bones":bones})
        };
        let track = |angle| [key(0, 0.), key(200, angle), key(500, 0.)];
        json!({"version":1,"gestures":{"rest_empty":[key(0,0.)],"beat_l":track(0.8),"beat_r":track(-0.8),"wave":track(1.2)}})
    }
    #[test]
    fn one_track_alternates_on_accents_and_yields_to_props() {
        let mut player = Player {
            set: Some(Set::parse(&serde_json::to_vec(&fixture()).unwrap()).unwrap()),
            ..Default::default()
        };
        let at = |p: &mut Player, t, voice| p.sample(t, 0.05, voice, true, false).0.unwrap()[0].x;
        assert_eq!(at(&mut player, 0., 0.03), 0.);
        at(&mut player, 0.1, 0.9);
        assert!(at(&mut player, 0.3, 0.7) > 0.);
        at(&mut player, 0.7, 0.);
        at(&mut player, 0.8, 0.9);
        assert_eq!(at(&mut player, 1., 0.), 0., "cooldown");
        at(&mut player, 1.6, 1.);
        assert!(at(&mut player, 1.8, 0.) < 0.);
        player.play(Some(Gesture::Wave)).unwrap();
        assert!(at(&mut player, 2., 0.) > 0.);
        player.play(None).unwrap();
        assert!(at(&mut player, 2.1, 0.) > 0.);
        assert_eq!(at(&mut player, 2.3, 0.), 0.);
        assert!(player.sample(2.5, 0.05, 1., false, false).0.is_none());
    }
    #[test]
    fn wrist_finishes_after_the_sleeve_without_moving_the_accent() {
        let mut player = Player {
            set: Some(Set::parse(&serde_json::to_vec(&fixture()).unwrap()).unwrap()),
            ..Default::default()
        };
        player.play(Some(Gesture::Beat)).unwrap();
        let mut at = |t| player.sample(t, 1. / 30., 0., true, true).0.unwrap();
        let apex = at(0.2);
        assert_eq!(apex[0], apex[2]);
        let release = at(0.51);
        assert_eq!(release[0], Quat::IDENTITY);
        assert!(release[2].x > 0.);
        assert_eq!(at(0.61)[2], Quat::IDENTITY);
    }

    #[test]
    fn invalid_keys_do_not_reach_the_pose() {
        for bad in [json!([0., 0., 0., 0.]), json!([1., 2., 3., 4.])] {
            let mut file = fixture();
            file["gestures"]["wave"][1]["bones"]["paw_l"] = bad;
            assert!(Set::parse(&serde_json::to_vec(&file).unwrap()).is_err());
        }
    }
}
