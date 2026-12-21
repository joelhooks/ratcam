//! Optional baked diffuse transport. Match the whole authoring set or keep the prior light.
use super::fibre::Layers;
use crate::glb::Mesh;
use glam::{Vec3, Vec4};

// The room path doesn't consume the old cover mask. Reuse that fraction
// of the material tag, keeping a single value across each guard triangle.
pub(super) fn face_tags(meshes: &[Mesh<'_>], unit: f32) -> Vec<Option<Vec<f32>>> {
    meshes
        .iter()
        .map(|mesh| {
            let (stride, kind) = match mesh.material.name.as_deref() {
                Some("Groom") => (3, -7.),
                Some("Coat") => (1, -8.),
                _ => return None,
            };
            let mut tags = Vec::with_capacity(mesh.positions.len());
            for row in mesh.positions.chunks_exact(stride) {
                let weight = match (mesh.mesh_name, stride) {
                    (Some("Guard cards" | "Jaw down"), 3) | (Some("Skin"), 1) => {
                        face_weight(row, unit * 1000.)
                    }
                    _ => 0.,
                };
                tags.extend(std::iter::repeat_n(kind - 0.5 * weight, stride));
            }
            Some(tags)
        })
        .collect()
}

fn face_weight(row: &[Vec3], mm: f32) -> f32 {
    let smooth = |a: f32, b: f32, v: f32| {
        let t = ((v - a) / (b - a)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let root = (row[0] + row.get(1).copied().unwrap_or(row[0])) * (0.5 * mm);
    // Bind-space eye centre and a clearance beyond the lid and its first
    // edge ring. Exclude the entire card if even its tip reaches the lid.
    let eye = Vec3::new(11.62, 146.84, 60.95);
    let mut low = f32::INFINITY;
    let mut distance = f32::INFINITY;
    for &v in row {
        let p = v * mm;
        low = low.min(p.y);
        distance = distance.min(Vec3::new(p.x.abs(), p.y, p.z).distance(eye));
    }
    smooth(123.5, 129., low)
        * smooth(37., 50., root.z)
        * (1. - smooth(20., 29., root.x.abs()))
        * smooth(5.65, 13., distance)
}

#[test]
fn face_return_spares_lids_and_chest() {
    let muzzle = Vec3::new(0., 132., 66.);
    assert_eq!(face_weight(&[muzzle], 1.), 1.);
    for x in [-11.62, 11.62] {
        let lid = Vec3::new(x, 146.84, 55.4);
        assert_eq!(face_weight(&[lid], 1.), 0.);
        assert_eq!(face_weight(&[muzzle, muzzle, lid], 1.), 0.);
    }
    assert_eq!(face_weight(&[Vec3::new(0., 116., 54.)], 1.), 0.);
}

// Negative exact integers distinguish packed rows from ordinary coverage.
// Position.w is unpacked before interpolation (studio.wgsl and CPU fallback).
fn pack(coverage: f32, key: u8, bounce: u8) -> f32 {
    let alpha = (coverage.clamp(0., 1.) * 255.).round() as u32;
    -1. - ((alpha << 16) | ((key as u32) << 8) | bounce as u32) as f32
}

pub(super) fn prepare(
    meshes: &[Mesh<'_>],
    colors: &[Vec<Vec4>],
    fibre: &Layers,
    finish: &Layers,
) -> Option<Layers> {
    let mut counts = [0; 7];
    let mut total = 0;
    let mut layers = Vec::with_capacity(meshes.len());
    for (index, mesh) in meshes.iter().enumerate() {
        let channel = match mesh.material.name.as_deref() {
            Some("Groom") => 0,
            Some("Coat") => 1,
            Some("Pinna") => 2,
            Some("Foot") => 3,
            Some("Nose") => 4,
            Some("Lip") => 5,
            Some("Orbit") => 6,
            _ => {
                layers.push(None);
                continue;
            }
        };
        let bytes = mesh.transfer?;
        let base = finish[index]
            .as_ref()
            .or(fibre[index].as_ref())
            .unwrap_or(&colors[index]);
        let stride = if channel == 0 {
            if mesh.indices.len() != base.len()
                || base.len() % 3 != 0
                || !mesh.indices.iter().copied().eq(0..base.len() as u32)
            {
                return None;
            }
            3
        } else {
            1
        };
        if bytes.len() != 3 * (base.len() / stride) {
            return None;
        }
        counts[channel] += 1;
        total += bytes.len() / 3;
        let rows = base
            .iter()
            .enumerate()
            .map(|(i, pigment)| {
                let j = 3 * (i / stride);
                let gain = bytes[j + 2] as f32 / 128.;
                (*pigment * gain).with_w(pack(colors[index][i].w, bytes[j], bytes[j + 1]))
            })
            .collect();
        layers.push(Some(rows));
    }
    (counts == [2, 1, 2, 6, 1, 1, 2] && total == 99_210).then_some(layers)
}

#[test]
fn transport_survives_float_vertex_storage() {
    for alpha in [0u8, 1, 127, 128, 254, 255] {
        for rg in 0..=65535u32 {
            let encoded = pack(alpha as f32 / 255., (rg >> 8) as u8, rg as u8);
            assert!(encoded < 0.);
            assert_eq!((-encoded - 1.) as u32, (alpha as u32) << 16 | rg);
        }
    }
}
