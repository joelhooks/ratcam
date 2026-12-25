//! Desk pose. Local +Z runs from the heel of the paw to the fingertips.
use super::Coat;
use crate::mesh::{Scene, TAG_RAT, deg, lerp3};
use crate::rig::Arm;
use glam::{Mat4, Quat, Vec3};

const DESK: f32 = -0.715;

fn guard(side: f32, forward: Vec3) -> Vec3 {
    let turn = ((side * forward.x - 0.38) * 3.5).clamp(0., 1.);
    let outward = Vec3::new(side * (1. - turn), 0., turn).normalize();
    outward - Vec3::Y * (1. + 0.7 * (1. - 2. * forward.x.abs()).max(0.) - 0.6 * turn)
}

pub(super) fn draw(
    scene: &mut Scene,
    coat: &Coat,
    pair: [Arm; 2],
    face_start: usize,
    holding: bool,
    forward: Vec3,
    held: Option<(usize, Mat4)>,
) -> Option<Mat4> {
    let face_end = scene.tris.len();
    let mut prop = None;
    for (side, a) in [(1., pair[0]), (-1., pair[1])] {
        // The forearm stays below/outside a plane tangent to the posed face.
        // This includes the open jaw, even with head follow and roll combined.
        // When he turns toward this arm, pass in front of the snout instead
        // of stretching sideways all the way past the tip of his nose.
        let normal = guard(side, forward);
        let escape = normal.with_y(0.);
        let held_jaw = held.iter().flat_map(|&(start, delta)| {
            scene.tris[start..face_end]
                .iter()
                .flat_map(|t| t.p)
                .map(move |v| delta.transform_point3(v))
        });
        let mut chin = 0_f32;
        let mut cheek = 0_f32;
        for v in scene.tris[face_start..face_end]
            .iter()
            .flat_map(|t| t.p)
            .chain(held_jaw)
        {
            chin = chin.max(normal.dot(v));
            cheek = cheek.max(side * v.x);
        }
        chin += 0.012;
        cheek += 0.012;
        let grip = holding && side < 0.;
        let inward = (-a.out).max(0.);
        let wide = a.out.max(0.);
        let lift = a.raise * (1. - 0.62 * inward);
        let reach = if grip {
            // Keep the upright shaft outside the head, even when he turns toward it.
            0.665 + 0.29 * wide - 0.055 * inward
        } else {
            0.395 + 0.02 * side + 0.45 * wide + 0.38 * lift * (1. - inward) - 0.29 * inward
        };
        let mut wrist = Vec3::new(
            side * reach,
            DESK + 0.08 + 0.46 * lift,
            0.465 + 0.05 * side + 0.09 * inward,
        );
        let rotate = if grip {
            let room = 1. - inward;
            let bend = a.bend.max(0.) + a.bend.min(0.) * 0.16 * room;
            let turn = a.turn.max(0.) + a.turn.min(0.) * 0.2 * room;
            Mat4::from_rotation_z(deg(bend * 22.))
                * Mat4::from_rotation_x(deg(-90. + 20. * turn))
                * Mat4::from_rotation_y(deg(-90.))
        } else {
            Mat4::from_rotation_y(deg(side * (-16. - 7. * side + 22. * wide + 16. * inward)))
                * Mat4::from_rotation_x(deg(-68. * lift - 32. * a.bend))
                * Mat4::from_rotation_z(deg(side * 85. * a.turn))
        };
        let start = scene.tris.len();
        paw(
            scene,
            coat,
            rotate,
            side,
            if grip { 0.74 + 0.26 * a.curl } else { a.curl },
        );
        // Move the paw as one piece. Seat its lowest point on the desk at rest,
        // then stop the inside finger short of both the midline and the chin.
        let mut floor = DESK;
        let mut inside = 0_f32;
        let mut clearance = 0_f32;
        for v in scene.tris[start..].iter().flat_map(|t| t.p) {
            floor = floor.max(DESK - v.y);
            wrist.z = wrist.z.max(0.32 - v.z);
            inside = inside.min(side * v.x);
            clearance = clearance.min(normal.dot(v));
        }
        wrist.x = side * (side * wrist.x).max(0.01 - inside);
        if !grip {
            wrist.y = wrist.y.max(floor);
            // The paw can also clear the entire face sideways. Slide out and
            // down along one ray until either plane separates the whole paw.
            // A paw already beside the cheek need not follow the talking jaw.
            let across = cheek - side * wrist.x - inside;
            let run = side * normal.x - normal.y;
            let below = (chin - clearance - normal.dot(wrist)) / run;
            // The forearm always stays under the slanted plane, so its wrist end must too.
            let joint = (chin - normal.dot(wrist)) / run;
            let slide = across.min(below).max(joint).min(wrist.y - floor).max(0.);
            wrist.x += side * slide;
            wrist.y -= slide;
            // At desk height slide forward and out. This direction has positive
            // projection on both planes even when he turns fully sideways.
            let along_desk = Vec3::new(side, 0., 1.);
            let across = cheek - side * wrist.x - inside;
            let run = normal.dot(along_desk);
            let below = (chin - clearance - normal.dot(wrist)) / run;
            let joint = (chin - normal.dot(wrist)) / run;
            wrist += along_desk * across.min(below).max(joint).max(0.);
        } else {
            // Keep the shaft clear as well as the paw.
            let ceiling = (wrist.dot(escape) + clearance - chin) / -normal.y;
            wrist.y = wrist.y.min(ceiling.max(wrist.y - 0.15)).max(floor);
            wrist += escape * (chin - clearance - normal.dot(wrist)).max(0.);
        }
        for v in scene.tris[start..].iter_mut().flat_map(|t| &mut t.p) {
            *v += wrist;
        }
        if grip {
            let shaft = rotate.transform_vector3(Vec3::X);
            let center = wrist + rotate.transform_vector3(Vec3::new(0., -0.069, 0.115));
            prop = Some(Mat4::from_rotation_translation(
                Quat::from_rotation_arc(Vec3::Y, shaft),
                center - shaft * 0.39,
            ));
        }
        forearm(scene, coat, side, wide, wrist, (normal, chin));
    }
    prop
}

fn paw(scene: &mut Scene, coat: &Coat, palm: Mat4, side: f32, curl: f32) {
    let mut lump = |xf, size| {
        scene.sphere(
            &(palm * xf * Mat4::from_scale(size)),
            7,
            4,
            coat.skin,
            TAG_RAT,
        )
    };
    lump(
        Mat4::from_translation(Vec3::new(0., 0., 0.073)),
        Vec3::new(0.137, 0.08, 0.126),
    );
    for (i, length) in [0.115, 0.15, 0.14, 0.10].into_iter().enumerate() {
        let lane = i as f32 - 1.5;
        let knuckle = Mat4::from_translation(Vec3::new(
            side * lane * 0.058,
            0.,
            0.135 - 0.024 * lane.abs(),
        )) * Mat4::from_rotation_y(deg(side * lane * 6.))
            * Mat4::from_rotation_x(deg(10. + 105. * curl));
        lump(
            knuckle * Mat4::from_translation(Vec3::Z * (length * 0.33)),
            Vec3::new(0.034, 0.038, length * 0.64),
        );
    }
    lump(
        Mat4::from_translation(Vec3::new(-side * 0.124, -0.025, 0.079))
            * Mat4::from_rotation_y(deg(-side * 32.)),
        Vec3::new(0.041, 0.04, 0.074),
    );
}

fn forearm(
    scene: &mut Scene,
    coat: &Coat,
    side: f32,
    wide: f32,
    wrist: Vec3,
    (normal, chin): (Vec3, f32),
) {
    let start = scene.tris.len();
    let escape = normal.with_y(0.);
    let mut shoulder = Vec3::new(side * 0.28, -0.565, -0.015);
    shoulder.y = shoulder
        .y
        .min((escape.dot(shoulder) - chin) / -normal.y)
        .max(DESK + 0.08);
    let mut elbow = Vec3::new(side * (0.505 + 0.12 * wide), DESK + 0.14, 0.13);
    elbow += escape * (chin + 0.16 - normal.dot(elbow)).max(0.);
    let upper = elbow - shoulder;
    let cap = Mat4::from_rotation_translation(
        Quat::from_rotation_arc(Vec3::Z, upper.normalize()),
        shoulder,
    );
    scene.lathe_z(
        &cap,
        &[
            (0., 0.106, 0.105, 0.),
            (upper.length() * 0.76, 0.14, 0.13, 0.),
            (upper.length(), 0.122, 0.12, 0.),
        ],
        9,
        &|_| coat.fur,
        TAG_RAT,
    );
    let axis = wrist - elbow;
    let frame = Mat4::from_rotation_translation(
        Quat::from_rotation_arc(Vec3::Z, axis.try_normalize().unwrap_or(Vec3::Z)),
        elbow,
    );
    let d = axis.length();
    let rings = [
        (-0.05, 0.103, 0.103, 0.),
        (0., 0.123, 0.123, 0.),
        (0.38 * d, 0.111, 0.111, 0.),
        (d, 0.077, 0.077, 0.),
    ];
    scene.lathe_z(
        &frame,
        &rings,
        9,
        &|k| lerp3(coat.fur, coat.muzzle, k as f32 * 0.24),
        TAG_RAT,
    );
    for v in scene.tris[start..].iter_mut().flat_map(|t| &mut t.p) {
        v.y = v.y.max(DESK);
        // Support plane along the front quarter of the pear, between its two shoulder rings.
        let chest = 0.1103 - 0.436 * v.y - 0.76 * v.z;
        v.x = side * (side * v.x).max(chest).max(0.01);
        *v += escape * (chin - normal.dot(*v)).max(0.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rat::{Overlays, build_rat_with_prop, head_xf};
    use crate::rig::Pose;

    fn mesh(p: &Pose, holding: bool) -> Scene {
        let mut scene = Scene::default();
        build_rat_with_prop(
            p,
            &Coat::default(),
            Overlays::default(),
            &mut scene,
            holding,
        );
        scene
    }

    fn corner(bits: u32) -> Arm {
        let unit = |bit: u32| ((bits >> bit) & 1) as f32;
        Arm {
            raise: unit(0),
            out: 2. * unit(1) - 1.,
            turn: 2. * unit(2) - 1.,
            bend: 2. * unit(3) - 1.,
            curl: unit(4),
        }
    }

    #[test]
    fn wrist_cap_stays_inside_palm() {
        let neutral = Pose::default();
        let bare = mesh(&neutral, false);
        let rest = mesh(
            &Pose {
                arms: Some(Default::default()),
                ..neutral
            },
            false,
        );
        let start = rest
            .tris
            .iter()
            .zip(&bare.tris)
            .position(|(a, b)| a.p != b.p)
            .unwrap();
        let count = (rest.triangles() - bare.triangles()) / 2;
        // The palm is the first sphere; lathe_z ends with the wrist cap's centre.
        let mut palm = Scene::default();
        palm.sphere(&Mat4::IDENTITY, 7, 4, Coat::default().skin, TAG_RAT);
        let mut scene = Scene::default();
        let mut check = |pose: Pose, holding, held| {
            scene.tris.clear();
            scene.segs.clear();
            crate::rat::build_rat_guarded(
                &pose,
                &Coat::default(),
                Default::default(),
                &mut scene,
                holding,
                held,
            );
            for limb in scene.tris[start..start + 2 * count].chunks_exact(count) {
                let wrist = limb[count - 1].p[0];
                let shell = &limb[..palm.triangles()];
                let center =
                    shell.iter().flat_map(|t| t.p).sum::<Vec3>() / (shell.len() * 3) as f32;
                // The convex palm contains the wrist iff every face has the
                // wrist and the palm centre on the same side.
                for t in shell {
                    let [a, b, c] = t.p;
                    let n = (b - a).cross(c - a);
                    assert!(
                        n.dot(wrist - a) * n.dot(center - a) >= 0.,
                        "detached wrist: holding={holding} held={held} pose={pose:?}"
                    );
                }
            }
        };
        let lifts = [0.75, 1.].map(|raise| Arm {
            raise,
            ..Default::default()
        });
        for held in [0., 22.] {
            for pitch in [-45., -30., -20., 0., 22., 45.] {
                for yaw in [0., -30., 30., -60., 60.] {
                    for roll in [0., -45., 45.] {
                        let head = Pose {
                            head_pitch: pitch,
                            head_yaw: yaw,
                            head_roll: roll,
                            ..neutral
                        };
                        for arm in lifts.into_iter().chain((0..32).map(corner)) {
                            for holding in [false, true] {
                                check(
                                    Pose {
                                        arms: Some([arm; 2]),
                                        ..head
                                    },
                                    holding,
                                    held,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn arms_clear_desk_chest_each_other_and_posed_jaw() {
        // Find the body/face and face/arm seams without depending on tessellation counts.
        let first_change = |a: &Scene, b: &Scene| {
            a.tris
                .iter()
                .zip(&b.tris)
                .position(|(a, b)| a.p != b.p)
                .unwrap()
        };
        let neutral = Pose::default();
        let body_end = first_change(
            &mesh(&neutral, false),
            &mesh(
                &Pose {
                    head_pitch: 5.,
                    ..neutral
                },
                false,
            ),
        );
        for (yaw, pitch, roll, jaw) in [
            (0., 0., 0., 0.),
            (45., -30., 45., 31.),
            (-100., -80., -45., 31.),
            (100., 0., 0., 26.),
        ] {
            let mut p = Pose {
                head_yaw: yaw,
                head_pitch: pitch,
                head_roll: roll,
                jaw_deg: jaw,
                cheek_puff: 1.,
                ..neutral
            };
            let bare = mesh(&p, false);
            p.arms = Some([Arm::default(); 2]);
            let rest = mesh(&p, false);
            let start = first_change(&bare, &rest);
            let count = (rest.triangles() - bare.triangles()) / 2;
            for (i, side) in [1., -1.].into_iter().enumerate() {
                let n = guard(side, head_xf(&p).transform_vector3(Vec3::Z));
                let chest_normal = Vec3::new(side, 0.436, 0.76);
                let body = bare.tris[..body_end].iter().flat_map(|t| t.p);
                let front = body.clone().map(|v| v.z).fold(0., f32::max);
                let chest = body.map(|v| chest_normal.dot(v)).fold(0., f32::max);
                let cheek = bare.tris[body_end..start]
                    .iter()
                    .flat_map(|t| t.p)
                    .map(|v| side * v.x)
                    .fold(0., f32::max);
                let face = bare.tris[body_end..start]
                    .iter()
                    .flat_map(|t| t.p)
                    .map(|v| n.dot(v))
                    .fold(0., f32::max);
                // Arms are independent; their disjoint half-spaces cover every pairing.
                for bits in 0..32 {
                    p.arms = Some([corner(bits); 2]);
                    for holding in [false, true] {
                        let scene = mesh(&p, holding);
                        let from = start + i * count;
                        for t in &scene.tris[from..from + count] {
                            for v in t.p {
                                assert!(v.y >= DESK - 1e-6 && side * v.x > 0.);
                            }
                            assert!(
                                t.p.iter().all(|v| n.dot(*v) > face)
                                    || t.p.iter().all(|v| side * v.x > cheek)
                            );
                            // A whole triangle must clear one separating plane, not just its corners individually.
                            assert!(
                                t.p.iter().all(|v| v.z > front)
                                    || t.p.iter().all(|v| chest_normal.dot(*v) > chest)
                            );
                        }
                    }
                }
            }
        }
    }
}
