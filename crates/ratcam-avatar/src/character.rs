//! Bridge from a runtime character pack to the editor's head-unit coordinate
//! system. Poses and socket frames always come from the same evaluation.
use crate::{
    glb,
    mesh::{Indices, Scene, Surface},
    rat::{Socket, Sockets},
    rig::Pose,
};
use anyhow::{Result, ensure};
use glam::{Mat4, Quat, Vec3, Vec4};
use serde::Deserialize;
use std::{collections::HashMap, path::Path};

#[derive(Deserialize, Default)]
struct Rotation {
    yaw: f32,
    pitch: f32,
    roll: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(rename = "paw_rest")]
    paw_rest: Option<paws::Rest>,
    #[serde(default)]
    version: u32,
    meters_per_head_unit: f32,
    #[serde(default)]
    head_fit_pivot: Vec3,
    #[serde(default)]
    head_fit_rotations_yxz: HashMap<String, Rotation>,
}

// Presets sculpt the head turn into vertex positions, including the globe.
// Rotate the pupil about that *posed* centre, not the original bind pivot.
fn contact(center: Vec3, forward: Vec3, lens: Vec3, blink: f32) -> Mat4 {
    let ray = lens - center;
    let below = ray.length() * 2_f32.to_radians().tan();
    let Some(aim) = (ray - below * Vec3::Y).try_normalize() else {
        return Mat4::IDENTITY;
    };
    // Leave the authored lid plane intact as the eye flattens shut.
    let open = ((1. - blink) / 0.65).clamp(0., 1.);
    let turn = Quat::IDENTITY.slerp(Quat::from_rotation_arc(forward, aim), open);
    let inset = forward * (0.003 * open);
    Mat4::from_translation(center - inset) * Mat4::from_quat(turn) * Mat4::from_translation(-center)
}

// Each tube has indexed quads between four-vertex rings, then two caps.
// Accept only that topology. Unknown exports keep their original triangles.
fn whisker_lines(positions: &[Vec3], mut ids: &[u32], origin: Vec3) -> Option<Vec<Vec<Vec3>>> {
    let mut lines = Vec::new();
    let mut i = 0u32;
    while !ids.is_empty() {
        let root = i;
        while ids.starts_with(&[i + 3, i, i + 4]) {
            for j in [3, 0, 1, 2] {
                let a = i + j;
                let b = i + (j + 1) % 4;
                ids = ids.strip_prefix(&[a, b, b + 4, a, b + 4, a + 4])?;
            }
            i += 4;
        }
        if i == root {
            return None;
        }
        ids = ids.strip_prefix(&[
            root + 3,
            root + 2,
            root + 1,
            root + 3,
            root + 1,
            root,
            i,
            i + 1,
            i + 2,
            i,
            i + 2,
            i + 3,
        ])?;
        i += 4;
        let rings = positions.get(root as usize..i as usize)?;
        lines.push(
            rings
                .chunks_exact(4)
                .map(|r| r.iter().copied().sum::<Vec3>() * 0.25 - origin)
                .collect(),
        );
    }
    (i as usize == positions.len() && !lines.is_empty()).then_some(lines)
}

mod paws;
mod fibre;
mod room;
pub use paws::PawWeight;

pub const ARM_JOINTS: [&str; 6] = [
    "upperarm_l", "forearm_l", "paw_l", "upperarm_r", "forearm_r", "paw_r",
];

/// Additive soft-tissue offsets, independent of the jaw/viseme budget.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Muzzle {
    pub pad_push: f32,
    pub nose_bob: f32,
    pub upper_lip_lift: f32,
    pub chin_drop: f32,
    pub extra_fan: f32,
}

impl Muzzle {
    fn shapes(self) -> [(&'static str, f32); 4] {
        [
            ("pad_push", self.pad_push),
            ("nose_bob", self.nose_bob),
            ("upper_lip_lift", self.upper_lip_lift),
            ("chin_drop", self.chin_drop),
        ]
    }

    pub fn whiskers(self, p: &Pose, cue: crate::speech::Mouth) -> [f32; 2] {
        [
            (p.whisker_fan + 0.25 * cue.jaw + self.extra_fan).clamp(0., 1.),
            (p.whisker_sweep + 0.22 * cue.jaw).clamp(0., 1.),
        ]
    }
}

/// Frame-local offsets on the live eye-contact sculpt. Rotations follow
/// the authored bone transforms; gaze offsets move the fixation target.
#[derive(Clone, Copy, Debug, Default)]
pub struct Motion {
    pub spine: Mat4,
    pub head: Quat,
    pub ears: [Quat; 2],
    pub focus: Vec3,
    pub arms: Option<[Quat; 6]>,
    pub muzzle: Muzzle,
    pub paws: Option<[PawWeight; 2]>,
}

pub struct Character {
    asset: glb::Asset,
    config: Config,
    origin: Vec3,
    colors: Vec<Vec<Vec4>>,
    fibre: Option<fibre::Layers>,
    finish: Option<fibre::Layers>,
    room: Option<fibre::Layers>,
    facial: Vec<Option<Vec<f32>>>,
    vertex_count: usize,
    indices: std::sync::Arc<Indices>,
    pub muzzle_ready: bool,
    paws: Option<paws::Rig>,
    pub paw_pressure_ready: bool,
}

impl Character {
    pub fn load(path: &Path) -> Result<Self> {
        let asset = glb::Asset::load(path)?;
        let config: Config = serde_json::from_slice(&std::fs::read(path.join("character.json"))?)?;
        let rest = asset.pose(&glb::Pose::default());
        for socket in Socket::ALL {
            ensure!(
                rest.sockets.contains_key(socket.name()),
                "missing socket {}",
                socket.name()
            );
        }
        // Anchor the original camera controls at the centre of the skull, not the feet.
        let ears = (rest.sockets["ear_l"].w_axis + rest.sockets["ear_r"].w_axis).truncate() * 0.5;
        let origin = ears + Vec3::new(0., -0.13, 0.21);
        let colors: Vec<Vec<Vec4>> = rest
            .meshes
            .iter()
            .map(|mesh| {
                (0..mesh.positions.len())
                    .map(|i| {
                        let mut c = mesh.base_color(i);
                        c.w = mesh
                            .material
                            .cutoff
                            .map_or(1., |cutoff| (c.w - cutoff + 0.5).clamp(0., 1.));
                        c
                    })
                    .collect()
            })
            .collect();
        let fibre = fibre::prepare(config.version, &rest.meshes, &colors);
        let finish = fibre.as_ref().and_then(|layers| fibre::finish(&rest.meshes, &colors, layers));
        let room = fibre.as_ref().zip(finish.as_ref()).and_then(|(a,b)| room::prepare(&rest.meshes, &colors, a, b));
        let facial = room.as_ref().map(|_| room::face_tags(&rest.meshes, config.meters_per_head_unit)).unwrap_or_default();
        let vertex_count = rest.meshes.iter().map(|m| m.indices.len()).sum();
        ensure!(vertex_count > 0, "no character triangles");
        eprintln!(
            "character ready: {} triangles, {} sockets",
            vertex_count / 3,
            Socket::ALL.len()
        );
        let muzzle_ready = config.version == 4 && Muzzle::default()
            .shapes().iter().all(|(name, _)| asset.has_morph(name));
        let paws = config.paw_rest.as_ref()
            .filter(|_| config.version == 4 && asset.has_morph("paw_curl_l") && asset.has_morph("paw_curl_r"))
            .and_then(|rest_pose| paws::Rig::new(rest_pose, &rest.sockets, config.meters_per_head_unit));
        let paw_pressure_ready = paws.is_some()
            && asset.has_morph("paw_press_l") && asset.has_morph("paw_press_r");
        let mut corners = Vec::with_capacity(vertex_count);
        let mut first = 0;
        for mesh in &rest.meshes {
            let ids = mesh.indices;
            corners.extend(ids.iter().map(|i| first + i));
            first += mesh.positions.len() as u32;
        }
        Ok(Self {
            paw_pressure_ready,
            paws,
            muzzle_ready,
            asset,
            config,
            origin,
            colors,
            fibre,
            finish,
            room,
            facial,
            vertex_count: first as usize,
            indices: Indices { list: corners, ..Default::default() }.into(),
        })
    }

    pub fn pose(&self, preset: Option<&str>, p: &Pose, scene: &mut Scene) -> Sockets {
        self.pose_speaking(preset, p, Default::default(), scene)
    }

    /// Before v4 the visemes are offsets on top of an independent jaw.
    pub fn speech_weights(&self, p: &Pose, cue: crate::speech::Mouth) -> crate::speech::Mouth {
        let rig_jaw = (p.jaw_deg / 26.).clamp(0., 1.);
        if self.config.version >= 4 {
            cue.articulated(rig_jaw)
        } else {
            crate::speech::Mouth {
                jaw: rig_jaw.max(cue.jaw),
                ..cue
            }
        }
    }

    pub fn pose_speaking(
        &self,
        preset: Option<&str>,
        p: &Pose,
        mouth: crate::speech::Mouth,
        scene: &mut Scene,
    ) -> Sockets {
        self.pose_for_lens(preset, p, mouth, None, scene)
    }

    pub fn pose_for_lens(
        &self,
        preset: Option<&str>,
        p: &Pose,
        mouth: crate::speech::Mouth,
        lens: Option<Vec3>,
        scene: &mut Scene,
    ) -> Sockets {
        self.pose_with_motion(preset, p, mouth, lens, None, scene)
    }

    pub fn pose_with_motion(
        &self,
        preset: Option<&str>,
        p: &Pose,
        mouth: crate::speech::Mouth,
        lens: Option<Vec3>,
        motion: Option<&Motion>,
        scene: &mut Scene,
    ) -> Sockets {
        self.pose_lit(preset, p, mouth, lens, motion, false, false, false, false, scene)
    }

    pub fn pose_lit(
        &self,
        preset: Option<&str>,
        p: &Pose,
        mouth: crate::speech::Mouth,
        lens: Option<Vec3>,
        motion: Option<&Motion>,
        fibre_light: bool,
        soft_mouth: bool,
        room_light: bool,
        face_fill: bool,
        scene: &mut Scene,
    ) -> Sockets {
        let name = match preset.unwrap_or("neutral") {
            "thinking" => "thinking_look_away".into(),
            s => s.replace('-', "_"),
        };
        let mut pose = glb::Pose::default();
        let mut lens = lens;
        if let Some(m) = motion.filter(|_| self.config.version == 4 && name == "eye_contact") {
            pose.bones.insert("spine".into(), m.spine);
            pose.bones.insert("head".into(), Mat4::from_quat(m.head));
            for (joint, q) in ["ear_joint_l", "ear_joint_r"].into_iter().zip(m.ears) {
                pose.bones.insert(joint.into(), Mat4::from_quat(q));
            }
            if let Some(arms) = m.arms {
                if let Some(weights) = m.paws.filter(|_| self.paws.is_some()) {
                    if self.paw_pressure_ready {
                        for (key, w) in ["paw_press_l", "paw_press_r"].into_iter().zip(weights) {
                            if let Some(press) = w.press {
                                pose.weights.insert(key.into(), press.clamp(0., 1.));
                            }
                        }
                    }
                    for (key, w) in ["paw_curl_l", "paw_curl_r"].into_iter().zip(weights) {
                        pose.weights.insert(key.into(), w.curl.clamp(0., 1.));
                    }
                }
                for (bone, q) in ARM_JOINTS.into_iter().zip(arms) {
                    pose.bones.insert(bone.into(), Mat4::from_quat(q));
                }
            }
            lens = lens.map(|point| point + m.focus);
        }
        pose.weights.insert(name.clone(), 1.);
        let speech = self.speech_weights(p, mouth);
        // A partial pack must not fan whiskers independently of the pads.
        let muzzle = motion.filter(|_| self.muzzle_ready && name == "eye_contact")
            .map_or_else(Muzzle::default, |m| m.muzzle);
        for (key, weight) in muzzle.shapes() {
            if weight > 0. {
                pose.weights.insert(key.into(), weight.clamp(0., 1.));
            }
        }
        let [fan, sweep] = muzzle.whiskers(p, mouth);
        for (key, weight) in [
            ("blink", p.lid_close),
            ("jaw_open", speech.jaw),
            ("ear_back", p.ear_flatten),
            ("ear_perk", p.ear_rotate / 35.),
            ("whisker_sweep", sweep),
            ("whisker_fan", fan),
        ] {
            pose.weights.insert(key.to_owned(), weight.clamp(0., 1.));
        }
        for (name, weight) in crate::speech::SHAPES.into_iter().zip(speech.weights) {
            if weight > 0. {
                pose.weights.insert(name.to_owned(), weight);
            }
        }
        // Presets already include head motion in their sculpt. Only apply a
        // skeletal head delta when the operator is driving the rig manually.
        if preset.is_none() {
            pose.bones.insert(
                "head".into(),
                Mat4::from_rotation_y(p.head_yaw.to_radians())
                    * Mat4::from_rotation_x(-p.head_pitch.to_radians())
                    * Mat4::from_rotation_z(-p.head_roll.to_radians()),
            );
        }
        // The nose and whisker roots are skinned to the head. Follow stress
        // with a small nod, keeping all socket-local attachments in sync.
        if mouth.jaw > 0. {
            let head = pose.bones.entry("head".into()).or_insert(Mat4::IDENTITY);
            *head *= Mat4::from_rotation_x(0.026 * mouth.jaw);
        }
        let unit = self.config.meters_per_head_unit;
        let pivot = self.config.head_fit_pivot / unit;
        let head = self
            .config
            .head_fit_rotations_yxz
            .get(&name)
            .map_or(Mat4::IDENTITY, |r| {
                Mat4::from_translation(pivot)
                    * Mat4::from_rotation_y(r.yaw)
                    * Mat4::from_rotation_x(r.pitch)
                    * Mat4::from_rotation_z(r.roll)
                    * Mat4::from_translation(-pivot)
            });
        let frame = self.asset.pose(&pose);
        let eyes = [("eye_joint_l", "eye_l"), ("eye_joint_r", "eye_r")].map(|(joint, socket)| {
            let bind = frame.sockets.get(joint)?;
            let pivot = (head * *bind).w_axis.truncate();
            let center = frame
                .meshes
                .iter()
                .filter(|m| m.material.name.as_deref() == Some("Cornea"))
                .filter_map(|m| {
                    let &first = m.positions.first()?;
                    let (lo, hi) = m
                        .positions
                        .iter()
                        .fold((first, first), |(lo, hi), &p| (lo.min(p), hi.max(p)));
                    Some((lo + hi) * 0.5)
                })
                .min_by(|a, b| {
                    a.distance_squared(pivot)
                        .total_cmp(&b.distance_squared(pivot))
                })?;
            let forward = (head * frame.sockets[socket])
                .z_axis
                .truncate()
                .try_normalize()?;
            let delta = lens
                .filter(|_| name == "eye_contact")
                .map_or(Mat4::IDENTITY, |eye| {
                    contact(center, forward, eye + self.origin, p.lid_close)
                });
            Some((socket, center, delta, forward))
        });
        let mut sockets = Sockets::default();
        for socket in Socket::ALL {
            // Cancel the metres-to-head-units factor on the basis only: fit
            // geometry is already decoded in head units. Do not inverse-bind.
            let mut xf = frame.sockets[socket.name()] * Mat4::from_scale(Vec3::splat(unit));
            if !matches!(socket, Socket::Back | Socket::Neck | Socket::PropR) {
                xf = head * xf;
            }
            for &(id, _, delta, _) in eyes.iter().flatten() {
                if socket.name() == id {
                    xf = delta * xf;
                }
            }
            xf.w_axis -= self.origin.extend(0.);
            sockets.0.push((socket, xf));
            sockets.1.push((socket.name(), xf.w_axis.truncate()));
            let dir = match socket {
                Socket::EyeL => "gaze_l",
                Socket::EyeR => "gaze_r",
                Socket::Nose => "head_forward",
                Socket::EarL => "ear_l_normal",
                Socket::EarR => "ear_r_normal",
                _ => continue,
            };
            sockets
                .2
                .push((dir, xf.z_axis.truncate().normalize_or_zero()));
        }
        let mut surface = Surface::default();
        surface.indices = self.indices.clone();
        surface.vertices.reserve(self.vertex_count);
        let layers = self.fibre.as_ref().filter(|_| fibre_light);
        let finish = self.finish.as_ref().filter(|_| fibre_light && soft_mouth);
        let transport = self.room.as_ref().filter(|_| room_light && finish.is_some());
        surface.room_light = transport.is_some();
        surface.face_fill = surface.room_light && face_fill;
        #[cfg(target_os = "macos")]
        if surface.room_light && name == "eye_contact" {
            surface.ledge = motion.filter(|m| m.paws.is_some()).and_then(|m| self.paw_contacts_mm(m))
                .map(|pads| crate::mesh::Ledge { pads, origin: self.origin, mm_per_unit: unit * 1000. });
        }
        for (index, (mesh, colors)) in frame.meshes.iter().zip(&self.colors).enumerate() {
            let tags = if surface.face_fill { self.facial[index].as_ref() } else { None };
            let baked = transport.and_then(|all| all[index].as_ref());
            let overlay = finish.and_then(|all| all[index].as_ref());
            let layer = overlay.or_else(|| layers.and_then(|all| all[index].as_ref()));
            if let Some(cutoff) = mesh
                .material
                .cutoff
                .filter(|_| !mesh.vertex_normals.is_empty() && mesh.texture.is_some())
            {
                // The groom image varies only along V. Preserve the bright
                // guard-hair band between root and tip, absent at the vertices.
                surface.groom = std::array::from_fn(|i| {
                    let c = mesh.texel(glam::Vec2::new(0.5, (i as f32 + 0.5) / 16.));
                    c.with_w(c.w - cutoff + 0.5).to_array()
                });
                for i in 0..mesh.positions.len() {
                    let (tint, kind) = match layer {
                        Some(row) => (row[i], row[i].w),
                        None => (mesh.colors[i] * mesh.material.factor, -2.),
                    };
                    let sample = baked.map_or(tint.with_w(colors[i].w), |row| row[i]);
                    surface.vertices.push([
                        (mesh.positions[i] - self.origin)
                            .extend(sample.w)
                            .to_array(),
                        mesh.vertex_normals[i].extend(tags.map_or(kind, |t| t[i])).to_array(),
                        sample.with_w(mesh.uv[i].y).to_array(),
                    ]);
                }
                continue;
            }
            // Indexed, area-weighted normals preserve the exporter's split
            // vertices. Never weld neighbouring cards by quantized position.
            let mut normals = vec![Vec3::ZERO; mesh.positions.len()];
            for ids in mesh.indices.chunks_exact(3) {
                let a = mesh.positions[ids[0] as usize];
                let n = (mesh.positions[ids[1] as usize] - a)
                    .cross(mesh.positions[ids[2] as usize] - a);
                for &i in ids {
                    normals[i as usize] += n;
                }
            }
            for n in &mut normals {
                *n = n.normalize_or_zero();
            }
            let roughness = mesh.material.roughness.clamp(0.09, 1.);
            // Opt into wet shading only for rigs with both corneal domes.
            let wet = eyes.iter().all(Option::is_some);
            let kind = match mesh.material.name.as_deref() {
                Some(group @ ("Vibrissa" | "Dark hair")) => {
                    if let Some(lines) = whisker_lines(&mesh.positions, mesh.indices, self.origin) {
                        surface
                            .whiskers
                            .extend(lines.into_iter().map(|line| (line, group == "Dark hair")));
                        -6.
                    } else {
                        -1.
                    }
                }
                Some("Pinna") => -3.,
                Some("Cornea" | "Iris" | "Pupil") if wet => -4.,
                Some("Glint") if wet => -5., // baked dots remain for CPU fallback
                _ => -1.,
            };
            if kind == -4. {
                // The iris and pupil are separate shells. Give the clear
                // film over all three one continuous reflected image.
                let Some(&sample) = mesh.positions.first() else {
                    continue;
                };
                if let Some(&(_, center, delta, forward)) = eyes.iter().flatten().min_by(|a, b| {
                    sample
                        .distance_squared(a.1)
                        .total_cmp(&sample.distance_squared(b.1))
                }) {
                    let turn = if mesh.material.name.as_deref() == Some("Cornea") {
                        Mat4::from_translation(delta.transform_point3(center) - center)
                    } else {
                        delta
                    };
                    // The exposed corneal dome bulges out from the globe.
                    let dome_center = delta.transform_point3(center) + forward * 0.026;
                    for i in 0..mesh.positions.len() {
                        let pos = turn.transform_point3(mesh.positions[i]);
                        let radial = (pos - dome_center).normalize_or_zero();
                        surface.vertices.push([
                            (pos - self.origin).extend(colors[i].w).to_array(),
                            radial.extend(kind).to_array(),
                            colors[i].with_w(roughness).to_array(),
                        ]);
                    }
                    continue;
                }
            }
            for i in 0..mesh.positions.len() {
                let (color, kind) = match layer {
                    Some(row) => (row[i], row[i].w),
                    None => (colors[i], kind),
                };
                let color = baked.map_or(color.with_w(colors[i].w), |row| row[i]);
                surface.vertices.push([
                    (mesh.positions[i] - self.origin).extend(color.w).to_array(),
                    normals[i].extend(tags.map_or(kind, |t| t[i])).to_array(),
                    // Finished skin sends matte strength in place of fixed roughness.
                    color.with_w(match mesh.finish {
                        Some(rows) if kind <= -13. => rows[i].w,
                        _ => roughness,
                    }).to_array(),
                ]);
            }
        }
        scene.body = Some(surface.into());
        sockets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whisker_rings_follow_the_pose_and_reject_broken_tubes() {
        let mut points = vec![Vec3::X; 4];
        points.extend([Vec3::Y; 4]);
        let mut ids = vec![
            3, 0, 4, 3, 4, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 2, 1, 3, 1,
            0, 4, 5, 6, 4, 6, 7,
        ];
        let lines = whisker_lines(&points, &ids, Vec3::X).unwrap();
        assert_eq!(lines, vec![vec![Vec3::ZERO, Vec3::Y - Vec3::X]]);
        assert!(whisker_lines(&points[..7], &ids, Vec3::ZERO).is_none());
        ids[14] = 7;
        assert!(whisker_lines(&points, &ids, Vec3::ZERO).is_none());
    }

    #[test]
    fn contact_converges_below_the_lens_and_releases_for_a_blink() {
        let lens = Vec3::new(-0.23, 0.04, 5.86);
        for sign in [-1., 1.] {
            let center = Vec3::new(sign * 0.29, 0.1, 0.37);
            let outward = Vec3::new(sign * 0.86, 0.04, 0.5).normalize();
            let delta = contact(center, outward, lens, 0.);
            let direction = delta.transform_vector3(outward);
            let original = (lens - center).normalize();
            assert!((direction.angle_between(original).to_degrees() - 2.).abs() < 0.01);
            assert!(direction.y < original.y);
            assert!((delta.transform_point3(center) - center).dot(outward) < 0.);
            assert!(contact(center, outward, lens, 1.).abs_diff_eq(Mat4::IDENTITY, 1e-6));
        }
    }
}
