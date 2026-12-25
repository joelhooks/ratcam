//! The procedural low-poly rat: body stub, faceted head and snout, ears, aimable eyes with
//! lids, nose, an opening jaw with orange incisors, and whiskers as line strips.
//!
//! Frame: +Y up, +Z is where the rat looks (toward the camera at rest), +X is the rat's left.
//! The body frame is the world; the head pivots on the neck.

use crate::mesh::{Rgb, Scene, TAG_RAT, deg, lerp3};
use crate::rig::Pose;

mod arms;
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

/// Where items attach. Every socket is a transform that follows the rig.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Socket {
    HeadTop,
    Brow,
    EyeL,
    EyeR,
    EarL,
    EarR,
    Nose,
    Neck,
    Back,
    PropR,
}

impl Socket {
    pub const ALL: [Socket; 10] = [
        Socket::HeadTop,
        Socket::Brow,
        Socket::EyeL,
        Socket::EyeR,
        Socket::EarL,
        Socket::EarR,
        Socket::Nose,
        Socket::Neck,
        Socket::Back,
        Socket::PropR,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Socket::HeadTop => "head_top",
            Socket::Brow => "brow",
            Socket::EyeL => "eye_l",
            Socket::EyeR => "eye_r",
            Socket::EarL => "ear_l",
            Socket::EarR => "ear_r",
            Socket::Nose => "nose",
            Socket::Neck => "neck",
            Socket::Back => "back",
            Socket::PropR => "prop_r",
        }
    }
}

/// Socket transforms plus named measurement points and directions (for agents to verify
/// a pose numerically: eye aim, ear tips, jaw tip...).
#[derive(Clone, Debug, Default)]
pub struct Sockets(pub Vec<(Socket, Mat4)>, pub Vec<(&'static str, Vec3)>, pub Vec<(&'static str, Vec3)>);

impl Sockets {
    pub fn marks(&self) -> &[(&'static str, Vec3)] {
        &self.1
    }
    pub fn dirs(&self) -> &[(&'static str, Vec3)] {
        &self.2
    }
    pub fn get(&self, s: Socket) -> Mat4 {
        self.0.iter().find(|(k, _)| *k == s).map(|(_, m)| *m).unwrap_or(Mat4::IDENTITY)
    }
}

/// Coat and detail colours. Characters are data; this is ShitRat's default.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Coat {
    pub fur: Rgb,
    pub fur_dark: Rgb,
    pub muzzle: Rgb,
    pub skin: Rgb,
    pub ear_inner: Rgb,
    pub iris: Rgb,
    pub sclera: Rgb,
    pub teeth: Rgb,
    pub whisker: Rgb,
}

impl Default for Coat {
    fn default() -> Self {
        Coat {
            fur: [0.46, 0.42, 0.39],
            fur_dark: [0.33, 0.30, 0.28],
            muzzle: [0.66, 0.61, 0.57],
            skin: [0.86, 0.55, 0.58],
            ear_inner: [0.83, 0.58, 0.60],
            iris: [0.10, 0.05, 0.05],
            sclera: [0.82, 0.78, 0.74],
            teeth: [0.90, 0.62, 0.28],
            whisker: [0.90, 0.89, 0.86],
        }
    }
}

/// Extra rig visualisation drawn into the scene (gaze rays, joint rings, socket axes).
#[derive(Clone, Copy, Debug, Default)]
pub struct Overlays {
    pub gaze_rays: bool,
    pub sockets: bool,
    pub joints: bool,
}

pub const NECK_PIVOT: Vec3 = Vec3::new(0.0, -0.32, -0.18);
const EYE_R: f32 = 0.085;

fn eye_center(side: f32) -> Vec3 {
    Vec3::new(0.235 * side, 0.10, 0.40)
}
fn eye_rest_dir(side: f32) -> Vec3 {
    Vec3::new(0.62 * side, 0.12, 0.78).normalize()
}

/// The head's world transform for a pose.
pub fn head_xf(p: &Pose) -> Mat4 {
    Mat4::from_translation(NECK_PIVOT)
        * Mat4::from_rotation_y(deg(p.head_yaw))
        * Mat4::from_rotation_x(deg(-p.head_pitch))
        * Mat4::from_rotation_z(deg(-p.head_roll))
        * Mat4::from_translation(-NECK_PIVOT)
}

/// A rotation taking +Z to `dir`.
fn look(dir: Vec3) -> Mat4 {
    let yaw = dir.x.atan2(dir.z);
    let pitch = (-dir.y).asin();
    Mat4::from_rotation_y(yaw) * Mat4::from_rotation_x(pitch)
}

pub fn build_rat(p: &Pose, coat: &Coat, ov: Overlays, scene: &mut Scene) -> Sockets {
    build_rat_with_prop(p, coat, ov, scene, false)
}

/// A prop on the right socket closes the built-in paw around its handle.
pub fn build_rat_with_prop(
    p: &Pose,
    coat: &Coat,
    ov: Overlays,
    scene: &mut Scene,
    holding: bool,
) -> Sockets {
    build_rat_guarded(p, coat, ov, scene, holding, p.jaw_deg)
}

/// Reserve space for the live jaw's recent opening without changing the visible face.
pub fn build_rat_guarded(
    p: &Pose,
    coat: &Coat,
    ov: Overlays,
    scene: &mut Scene,
    holding: bool,
    guard_deg: f32,
) -> Sockets {
    let mut sockets = Vec::new();
    let mut marks: Vec<(&'static str, Vec3)> = Vec::new();
    let mut dirs: Vec<(&'static str, Vec3)> = Vec::new();
    let t = TAG_RAT;

    // Body stub (static, world frame): a faceted pear along +Y.
    let body_rings = [
        (-1.55, 0.42, 0.40, -0.30),
        (-1.20, 0.60, 0.56, -0.30),
        (-0.85, 0.58, 0.54, -0.26),
        (-0.55, 0.44, 0.42, -0.22),
        (-0.36, 0.30, 0.30, -0.18),
        (-0.22, 0.20, 0.20, -0.16),
    ];
    // Lathe runs along Z; rotate so its axis is +Y. Ring tuple is (axis, rx, r_depth, depth_center).
    let to_y = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let body: Vec<(f32, f32, f32, f32)> = body_rings.iter().map(|&(y, rx, rz, zc)| (y, rx, rz, -zc)).collect();
    scene.lathe_z(&to_y, &body, 10, &|k| if k < 2 { coat.fur_dark } else { coat.fur }, t);
    // Belly patch.
    scene.sphere(&(Mat4::from_translation(Vec3::new(0.0, -1.0, 0.05)) * Mat4::from_scale(Vec3::new(0.36, 0.4, 0.26))), 8, 5, coat.muzzle, t);
    sockets.push((Socket::Neck, Mat4::from_translation(Vec3::new(0.0, -0.42, -0.18))));
    sockets.push((Socket::Back, Mat4::from_translation(Vec3::new(0.0, -0.80, -0.70)) * Mat4::from_rotation_y(std::f32::consts::PI)));
    let mut prop = Mat4::from_translation(Vec3::new(-0.78, -1.0, 0.25));

    let face_start = scene.tris.len();
    let head = head_xf(p);

    // Cranium + snout lathe along +Z, lighter toward the muzzle.
    let rings = [
        (-0.50, 0.06, 0.06, 0.04),
        (-0.42, 0.30, 0.28, 0.05),
        (-0.24, 0.46, 0.41, 0.06),
        (-0.02, 0.50, 0.43, 0.05),
        (0.20, 0.42, 0.35, 0.00),
        (0.42, 0.29, 0.25, -0.07),
        (0.62, 0.185, 0.17, -0.115),
        (0.78, 0.11, 0.105, -0.135),
        (0.85, 0.035, 0.035, -0.14),
    ];
    let n = rings.len() - 1;
    scene.lathe_z(&head, &rings, 10, &|k| lerp3(coat.fur, coat.muzzle, (k as f32 / n as f32).powf(1.6)), t);

    // Cheeks (puff pushes them out).
    for side in [-1.0f32, 1.0] {
        let r = 0.13 + 0.06 * p.cheek_puff;
        let c = Vec3::new(0.19 * side * (1.0 + 0.25 * p.cheek_puff), -0.11, 0.42);
        scene.sphere(&(head * Mat4::from_translation(c) * Mat4::from_scale(Vec3::new(r, r * 0.8, r * 1.1))), 7, 4, coat.muzzle, t);
    }

    // Nose.
    let nose_c = Vec3::new(0.0, -0.13 + p.nose_offset * 0.012, 0.85 + p.nose_offset.abs() * 0.006);
    scene.sphere(&(head * Mat4::from_translation(nose_c) * Mat4::from_scale(Vec3::new(0.06 * (1.0 + 0.08 * p.nose_offset), 0.045, 0.04))), 7, 4, coat.skin, t);
    sockets.push((Socket::Nose, head * Mat4::from_translation(nose_c + Vec3::new(0.0, 0.0, 0.03))));

    // Upper incisors.
    for side in [-1.0f32, 1.0] {
        scene.cuboid(&(head * Mat4::from_translation(Vec3::new(0.014 * side, -0.235, 0.745))), Vec3::new(0.024, 0.07, 0.016), coat.teeth, t);
    }
    // Mouth interior (seen when the jaw opens).
    scene.cuboid(&(head * Mat4::from_translation(Vec3::new(0.0, -0.205, 0.42))), Vec3::new(0.2, 0.02, 0.62), [0.32, 0.09, 0.11], t);

    // Jaw: pivots near the back of the mouth; bruxing slides it fore/aft.
    let jaw_pivot = Vec3::new(0.0, -0.17, 0.12);
    let hinge = head * Mat4::from_translation(jaw_pivot + Vec3::new(0.0, 0.0, p.jaw_slide));
    let jaw = hinge
        * Mat4::from_rotation_x(deg(p.jaw_deg))
        * Mat4::from_translation(-jaw_pivot);
    let jaw_rings = [
        (0.05, 0.24, 0.07, -0.24),
        (0.30, 0.19, 0.065, -0.255),
        (0.55, 0.12, 0.05, -0.25),
        (0.72, 0.06, 0.035, -0.24),
        (0.76, 0.02, 0.02, -0.235),
    ];
    let jaw_start = scene.tris.len();
    scene.lathe_z(&jaw, &jaw_rings, 8, &|_| coat.muzzle, t);
    for side in [-1.0f32, 1.0] {
        scene.cuboid(&(jaw * Mat4::from_translation(Vec3::new(0.012 * side, -0.215, 0.72))), Vec3::new(0.02, 0.06, 0.014), coat.teeth, t);
    }

    if let Some(pair) = p.arms {
        let forward = head.transform_vector3(Vec3::Z);
        // Transform just the jaw vertices about the same hinge for the clearance test.
        let held = (guard_deg > p.jaw_deg).then(|| {
            let delta = hinge * Mat4::from_rotation_x(deg(guard_deg - p.jaw_deg)) * hinge.inverse();
            (jaw_start, delta)
        });
        prop = arms::draw(scene, coat, pair, face_start, holding, forward, held).unwrap_or(prop);
    }
    sockets.push((Socket::PropR, prop));

    // Eyes: sclera ball, iris and pupil caps aimed by gaze; boggle pushes the globe out.
    let gaze = Mat4::from_rotation_y(deg(p.gaze_yaw.clamp(-40.0, 40.0))) * Mat4::from_rotation_x(deg(-p.gaze_pitch.clamp(-35.0, 35.0)));
    for side in [-1.0f32, 1.0] {
        let rest = eye_rest_dir(side);
        let c = eye_center(side) + rest * (0.03 * p.boggle);
        let r = EYE_R * (1.0 + 0.14 * p.boggle);
        let aim = head * Mat4::from_translation(c) * look(rest) * gaze;
        let ball = aim * Mat4::from_scale(Vec3::splat(r));
        scene.sphere(&ball, 10, 6, coat.sclera, t);
        scene.cap_z(&(aim * Mat4::from_scale(Vec3::splat(r * 1.012))), 10, 3, deg(58.0), coat.iris, t);
        scene.cap_z(&(aim * Mat4::from_scale(Vec3::splat(r * 1.024))), 8, 2, deg(26.0), [0.01, 0.01, 0.01], t);
        // Catchlight (fixed to the head, so it reads as wet).
        let hl = head * Mat4::from_translation(c + (rest + Vec3::new(-0.25 * side, 0.45, 0.2)).normalize() * r * 1.02);
        scene.sphere(&(hl * Mat4::from_scale(Vec3::splat(r * 0.17))), 5, 3, [1.0, 1.0, 1.0], t);
        // Upper lid: a fur shell over the front hemisphere, rotated up when open.
        let lid_ang = -128.0 + 124.0 * p.lid_close;
        let lid = head * Mat4::from_translation(c) * look(rest) * Mat4::from_rotation_x(deg(lid_ang)) * Mat4::from_scale(Vec3::splat(r * 1.12));
        scene.cap_z(&lid, 10, 4, deg(90.0), coat.fur_dark, t);
        // Lower lid rim.
        let low = head * Mat4::from_translation(c) * look(rest) * Mat4::from_rotation_x(deg(62.0)) * Mat4::from_scale(Vec3::splat(r * 1.1));
        scene.cap_z(&low, 10, 2, deg(40.0), coat.fur_dark, t);
        let eye_socket = head * Mat4::from_translation(c) * look(rest) * Mat4::from_translation(Vec3::new(0.0, 0.0, r + 0.02));
        sockets.push((if side > 0.0 { Socket::EyeL } else { Socket::EyeR }, eye_socket));
        marks.push((if side > 0.0 { "eye_l" } else { "eye_r" }, aim.transform_point3(Vec3::ZERO)));
        dirs.push((if side > 0.0 { "gaze_l" } else { "gaze_r" }, aim.transform_vector3(Vec3::Z).normalize()));
        marks.push((if side > 0.0 { "lid_l_edge" } else { "lid_r_edge" }, lid.transform_point3(Vec3::new(0.0, -1.0, 0.0))));
        if ov.gaze_rays {
            let o = aim.transform_point3(Vec3::ZERO);
            let d = aim.transform_vector3(Vec3::Z).normalize();
            scene.segs.push(crate::mesh::Seg { a: o, b: o + d * 0.9, c: [0.35, 0.95, 0.55], w: 1.5, overlay: true });
        }
    }

    // Ears: outer disc + pink inner disc, rotate and flatten about the base.
    for side in [-1.0f32, 1.0] {
        let base = Vec3::new(0.30 * side, 0.30, -0.14);
        let tilt = -side * (28.0 + 22.0 * p.ear_flatten);
        let yaw = side * (22.0 - 40.0 * p.ear_rotate + 25.0 * p.ear_flatten);
        let pitch = -70.0 * p.ear_flatten;
        let ear = head * Mat4::from_translation(base) * Mat4::from_rotation_z(deg(tilt)) * Mat4::from_rotation_y(deg(yaw)) * Mat4::from_rotation_x(deg(pitch));
        let outer = ear * Mat4::from_translation(Vec3::new(0.0, 0.2, -0.012)) * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        scene.cylinder(&outer, 0.21, 0.21, 0.024, 9, true, coat.fur, t);
        let inner = ear * Mat4::from_translation(Vec3::new(0.0, 0.19, 0.012)) * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        scene.cylinder(&inner, 0.16, 0.16, 0.006, 9, true, coat.ear_inner, t);
        sockets.push((if side > 0.0 { Socket::EarL } else { Socket::EarR }, ear * Mat4::from_translation(Vec3::new(0.12 * side, 0.06, 0.0))));
        marks.push((if side > 0.0 { "ear_l_tip" } else { "ear_r_tip" }, ear.transform_point3(Vec3::new(0.0, 0.41, 0.0))));
        dirs.push((if side > 0.0 { "ear_l_normal" } else { "ear_r_normal" }, ear.transform_vector3(Vec3::Z).normalize()));
        if ov.joints {
            let a = ear.transform_point3(Vec3::ZERO);
            let b = ear.transform_point3(Vec3::new(0.0, 0.38, 0.0));
            scene.segs.push(crate::mesh::Seg { a, b, c: [0.95, 0.78, 0.25], w: 2.0, overlay: true });
        }
    }

    // Whiskers: six per side from the whisker pad, swept and fanned.
    for side in [-1.0f32, 1.0] {
        let pad = Vec3::new(0.10 * side, -0.15, 0.70);
        for i in 0..6 {
            let k = i as f32 - 2.5;
            let elev = deg(k * (3.0 + 9.0 * p.whisker_fan));
            let az = deg(18.0 + 32.0 * p.whisker_sweep + k.abs() * 2.0 * p.whisker_fan);
            let len = 0.78 - (k.abs() * 0.05);
            let dir = Vec3::new(side * az.cos() * elev.cos(), elev.sin(), az.sin() * elev.cos());
            let pts: Vec<Vec3> = (0..5)
                .map(|s| {
                    let u = s as f32 / 4.0;
                    pad + dir * len * u + Vec3::new(0.0, -0.10 * u * u, -0.10 * u * u)
                })
                .collect();
            scene.line(&head, &pts, coat.whisker, 1.2, false);
        }
    }

    marks.push(("jaw_tip", jaw.transform_point3(Vec3::new(0.0, -0.235, 0.76))));
    marks.push(("nose_tip", head.transform_point3(nose_c + Vec3::new(0.0, 0.0, 0.04))));
    dirs.push(("head_forward", head.transform_vector3(Vec3::Z).normalize()));
    // Head-top socket sits on the cranium, tipped back slightly.
    sockets.push((Socket::HeadTop, head * Mat4::from_translation(Vec3::new(0.0, 0.43, -0.10)) * Mat4::from_rotation_x(deg(-8.0))));
    sockets.push((Socket::Brow, head * Mat4::from_translation(Vec3::new(0.0, 0.12, 0.50))));

    if ov.joints {
        let o = Vec3::ZERO;
        let neck = NECK_PIVOT;
        let jp = head.transform_point3(jaw_pivot);
        let jt = jaw.transform_point3(Vec3::new(0.0, -0.24, 0.74));
        scene.segs.push(crate::mesh::Seg { a: neck, b: head.transform_point3(o), c: [0.95, 0.78, 0.25], w: 2.0, overlay: true });
        scene.segs.push(crate::mesh::Seg { a: jp, b: jt, c: [0.35, 0.75, 1.0], w: 2.0, overlay: true });
        scene.segs.push(crate::mesh::Seg { a: Vec3::new(0.0, -1.5, -0.3), b: neck, c: [0.95, 0.78, 0.25], w: 2.0, overlay: true });
    }
    let sockets = Sockets(sockets, marks, dirs);
    if ov.sockets {
        for (_, m) in &sockets.0 {
            let o = m.transform_point3(Vec3::ZERO);
            for (ax, c) in [(Vec3::X, [1.0, 0.3, 0.3]), (Vec3::Y, [0.3, 1.0, 0.4]), (Vec3::Z, [0.35, 0.55, 1.0])] {
                scene.segs.push(crate::mesh::Seg { a: o, b: o + m.transform_vector3(ax).normalize() * 0.08, c, w: 1.5, overlay: true });
            }
        }
    }
    sockets
}
