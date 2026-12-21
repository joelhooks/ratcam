//! Two-link solve in bind spine coordinates (metres). Anchor a point on
//! the pad, not the wrist pivot, so a loaded wrist can roll in place.
use super::{Character, Motion, ARM_JOINTS};
use glam::{Mat4, Quat, Vec3};
use std::collections::HashMap;

#[derive(serde::Deserialize)]
pub(super) struct Rest {
    rotations: HashMap<String, Quat>,
    pad_l: Vec3,
    pad_r: Vec3,
}

#[derive(Clone, Copy)]
struct Arm {
    bind: [Mat4; 3],
    rest: [Quat; 3],
    pad: Vec3,
}

pub(super) struct Rig {
    arms: [Arm; 2],
    model_from_spine: Mat4,
}

fn rotation(m: Mat4) -> Quat {
    m.to_scale_rotation_translation().1.normalize()
}
fn point(m: Mat4) -> Vec3 {
    m.w_axis.truncate()
}

impl Rig {
    pub(super) fn new(rest: &Rest, nodes: &HashMap<&str, Mat4>, unit: f32) -> Option<Self> {
        let spine = *nodes.get("spine")?;
        let arm = |side: usize, pad: Vec3| {
            let mut bind = [Mat4::IDENTITY; 3];
            let mut rotations = [Quat::IDENTITY; 3];
            let mut parent = spine;
            for j in 0..3 {
                let name = ARM_JOINTS[3 * side + j];
                let child = *nodes.get(name)?;
                let q = *rest.rotations.get(name)?;
                if !q.is_normalized() || parent.determinant().abs() < 1e-9 {
                    return None;
                }
                bind[j] = parent.inverse() * child;
                if !bind[j].is_finite()
                    || !bind[j]
                        .to_scale_rotation_translation()
                        .0
                        .abs_diff_eq(Vec3::ONE, 0.001)
                {
                    return None;
                }
                rotations[j] = q.normalize();
                parent = child;
            }
            if !pad.is_finite() || pad.length() > 0.1 {
                return None;
            }
            Some(Arm {
                bind,
                rest: rotations,
                pad,
            })
        };
        Some(Self {
            arms: [arm(0, rest.pad_l)?, arm(1, rest.pad_r)?],
            model_from_spine: Mat4::from_scale(Vec3::splat(unit)) * spine,
        })
    }
}

impl Arm {
    fn forward(self, local: &[Quat]) -> [Mat4; 3] {
        let mut m = Mat4::IDENTITY;
        std::array::from_fn(|i| {
            m = m * self.bind[i] * Mat4::from_quat(local[i]);
            m
        })
    }
    fn plant(self, spine: Mat4, roll: f32, load: f32) -> Option<[Quat; 3]> {
        let [upper, lower, hand] = self.forward(&self.rest);
        let target = spine.inverse();
        let wrist = rotation(target * hand) * Quat::from_rotation_z(roll);
        let goal = target.transform_point3(hand.transform_point3(self.pad)) - wrist * self.pad;
        self.solve(
            [upper, lower, hand],
            goal,
            wrist,
            target.transform_point3(point(lower)),
            load,
        )
    }

    // Once the sleeve starts down, the wrist can still be rotated outward.
    // Blend the pad's position, not just joint angles: otherwise the trailing
    // hand can swing through the ledge before the wrist finishes rolling.
    fn land(
        self,
        spine: Mat4,
        local: &[Quat],
        lifted: Mat4,
        w: PawWeight,
        up: Vec3,
    ) -> Option<[Quat; 3]> {
        let joints = self.forward(local);
        let [_, lower, _] = joints;
        let rest = spine.inverse() * self.forward(&self.rest)[2];
        let anchor = rest.transform_point3(self.pad);
        // Let the fingers turn toward the surface before the pad arrives.
        // The clearance arc vanishes at both the apex and the planted pose.
        let clearance = w.clearance;
        let contact = anchor.lerp(lifted.transform_point3(self.pad), w.wrist) + up * clearance;
        let planted = rotation(rest) * Quat::from_rotation_z(w.roll);
        let wrist = planted.slerp(rotation(lifted), (w.release + w.wrist) * 0.5);
        self.solve(joints, contact - wrist * self.pad, wrist, point(lower), 0.)
    }

    fn solve(
        self,
        [upper, lower, _]: [Mat4; 3],
        goal: Vec3,
        wrist: Quat,
        pole: Vec3,
        load: f32,
    ) -> Option<[Quat; 3]> {
        let shoulder = point(upper);
        let a = point(lower) - shoulder;
        let b = lower.transform_vector3(point(self.bind[2]));
        let axis = (goal - shoulder).try_normalize()?;
        let d = goal.distance(shoulder);
        // Intersect the two reach spheres. Bend on the authored side, then
        // yield around the shoulder-to-wrist axis without shortening a bone.
        let x = (a.length_squared() - b.length_squared() + d * d) / (2. * d);
        let radius = (a.length_squared() - x * x).sqrt();
        if !radius.is_finite() {
            return None;
        }
        let pole = pole - shoulder;
        let bend = (pole - axis * pole.dot(axis)).try_normalize()?;
        let elbow = shoulder + axis * x + Quat::from_axis_angle(axis, load) * bend * radius;
        // Preserve tiny corrections that a near-parallel arc rounds to identity.
        let align = |v: Vec3, w: Vec3| {
            let (v, w) = (v.normalize(), w.normalize());
            let half = (v + w).normalize();
            Quat::from_vec4(v.cross(half).extend(v.dot(half)))
        };
        let u = align(a, elbow - shoulder) * rotation(upper);
        let l = align(b, goal - elbow) * rotation(lower);
        let qs = [
            rotation(self.bind[0]).inverse() * u,
            (u * rotation(self.bind[1])).inverse() * l,
            (l * rotation(self.bind[2])).inverse() * wrist,
        ];
        qs.iter()
            .all(|q| q.is_finite())
            .then(|| qs.map(Quat::normalize))
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct PawWeight {
    pub release: f32,
    pub wrist: f32,
    /// Additional lift during the return arc, in metres.
    pub clearance: f32,
    pub curl: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<f32>,
    pub roll: f32,
    pub load: f32,
}

impl Character {
    pub fn has_paw_rest(&self) -> bool {
        self.paws.is_some()
    }
    /// Commit both sides together, or leave the gesture and curls alone.
    pub fn plant_paws(&self, motion: &mut Motion, weights: [PawWeight; 2]) -> Option<()> {
        let rig = self.paws.as_ref()?;
        let mut arms = motion.arms?;
        for (side, w) in weights.into_iter().enumerate() {
            let arm = rig.arms[side];
            let start = side * 3;
            let lifted = arm.forward(&arms[start..])[2];
            let rest = arm.plant(motion.spine, w.roll, w.load)?;
            for (j, q) in rest.into_iter().enumerate() {
                let i = side * 3 + j;
                let blend = if j == 2 { w.wrist } else { w.release };
                if blend < 1. {
                    arms[i] = q.slerp(arms[i], blend).normalize();
                }
            }
            if w.wrist > w.release {
                let up = rotation(rig.model_from_spine * motion.spine).inverse() * Vec3::Y;
                let corrected = arm.land(motion.spine, &arms[start..], lifted, w, up)?;
                arms[start..start + 3].copy_from_slice(&corrected);
            }
        }
        motion.arms = Some(arms);
        motion.paws = Some(weights);
        Some(())
    }
    pub fn paw_contacts_mm(&self, motion: &Motion) -> Option<[Vec3; 2]> {
        let rig = self.paws.as_ref()?;
        let arms = motion.arms?;
        Some(std::array::from_fn(|i| {
            let arm = rig.arms[i];
            let hand = arm.forward(&arms[i * 3..])[2];
            (rig.model_from_spine * motion.spine * hand).transform_point3(arm.pad) * 1000.
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pad_stays_put_through_spine_shift_roll_and_elbow_load() {
        let arm = Arm {
            bind: [
                Mat4::from_translation(Vec3::X * 0.02),
                Mat4::from_translation(Vec3::Y * 0.04),
                Mat4::from_translation(Vec3::Y * 0.025),
            ],
            rest: [
                Quat::from_rotation_x(0.3),
                Quat::from_rotation_z(1.1),
                Quat::from_rotation_y(-0.5),
            ],
            pad: Vec3::new(0.003, 0.011, -0.002),
        };
        let anchor = arm.forward(&arm.rest)[2].transform_point3(arm.pad);
        for sign in [-1., 1.] {
            let spine = Mat4::from_rotation_translation(
                Quat::from_rotation_z(sign * 0.04),
                Vec3::Y * 0.001,
            );
            let local = arm.plant(spine, sign * 0.15, sign * 0.08).unwrap();
            let actual = (spine * arm.forward(&local)[2]).transform_point3(arm.pad);
            assert!(anchor.distance(actual) < 1e-6);
            let lifted = arm.forward(&arm.rest)[2];
            let w = PawWeight {
                wrist: 0.3,
                clearance: 0.00252,
                ..Default::default()
            };
            let landed = arm
                .land(
                    spine,
                    &local,
                    lifted,
                    w,
                    rotation(spine).inverse() * Vec3::Y,
                )
                .unwrap();
            let pad = (spine * arm.forward(&landed)[2]).transform_point3(arm.pad);
            let expected = anchor.lerp(spine.transform_point3(anchor), 0.3) + Vec3::Y * 0.00252;
            assert!(expected.distance(pad) < 1e-6);
        }
        assert!(arm.plant(Mat4::from_translation(Vec3::Y), 0., 0.).is_none());
    }
}
