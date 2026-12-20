//! Optional, complete v4 material set. Bake the linear gain once at load time.
use crate::glb::Mesh;
use glam::Vec4;

// Order shared with studio.wgsl, kinds -7 through -12.
const NAMES: [&str; 6] = ["Groom", "Coat", "Pinna", "Foot", "Nose", "Lip"];
const COUNTS: [usize; 6] = [2, 1, 2, 6, 1, 1];

fn encode(base: Vec4, detail: Vec4, channel: usize) -> Vec4 {
    // Pack half a unit below the integral kind. The vertex shader separates
    // the interpolated mask from the flat kind. Never borrow opacity or UVs.
    let kind = -7. - channel as f32;
    (base * detail * 1.25).with_w(kind - detail.w * 0.5)
}

pub(super) type Layers = Vec<Option<Vec<Vec4>>>;

pub(super) fn prepare(version: u32, meshes: &[Mesh<'_>], colors: &[Vec<Vec4>]) -> Option<Layers> {
    if version != 4 {
        return None;
    }
    let mut counts = [0; 6];
    let mut layers = Vec::with_capacity(meshes.len());
    for (mesh, colors) in meshes.iter().zip(colors) {
        let Some(channel) = NAMES
            .iter()
            .position(|&name| mesh.material.name.as_deref() == Some(name))
        else {
            layers.push(None);
            continue;
        };
        let detail = mesh.detail?;
        let masked = mesh.material.cutoff.is_some()
            && !mesh.vertex_normals.is_empty()
            && mesh.texture.is_some();
        if masked != (channel == 0) || detail.len() != colors.len() {
            return None;
        }
        counts[channel] += 1;
        layers.push(Some(
            detail
                .iter()
                .enumerate()
                .map(|(i, &sample)| {
                    let base = if masked {
                        mesh.colors[i] * mesh.material.factor
                    } else {
                        colors[i]
                    };
                    encode(base, sample, channel)
                })
                .collect(),
        ));
    }
    (counts == COUNTS).then_some(layers)
}

// The median cleft and lower backing share Rose. Never interpolate the
// cleft's coat blend into a wall of the mouth, even on a partial export.
fn rose_split(rows: &[Vec4], indices: &[u32]) -> bool {
    rows.len() == 93
        && rows.iter().filter(|r| r.w >= 0.5).count() == 35
        && rows.iter().all(|r| r.w == 0. || r.w >= 0.5)
        && indices.chunks_exact(3).all(|face| {
            let cleft = rows[face[0] as usize].w >= 0.5;
            face.iter().all(|&i| (rows[i as usize].w >= 0.5) == cleft)
        })
}

/// Only replace the affected rows. In particular the main guard cards and
/// pinnae still come straight from the fibre layer. Tags match studio.wgsl.
pub(super) fn finish(meshes: &[Mesh<'_>], colors: &[Vec<Vec4>], fibre: &Layers) -> Option<Layers> {
    let mut counts = [0; 8];
    let mut layers = Vec::with_capacity(meshes.len());
    for (index, mesh) in meshes.iter().enumerate() {
        let channel = match mesh.material.name.as_deref() {
            Some("Groom") if mesh.mesh_name == Some("Jaw down") => 0,
            Some("Coat") => 1,
            Some("Foot") => 2,
            Some("Nose") => 3,
            Some("Lip") => 4,
            Some("Rose") => 5,
            Some("Throat") => 6,
            Some("Tongue") => 7,
            _ => {
                layers.push(None);
                continue;
            }
        };
        let samples = mesh.finish?;
        let source = fibre[index].as_ref().unwrap_or(&colors[index]);
        if samples.len() != source.len() || (channel == 5 && !rose_split(samples, mesh.indices)) {
            return None;
        }
        let matte = samples.iter().any(|s| s.w > 0.);
        if (2..=4).contains(&channel) && matte && samples.iter().any(|s| s.w == 0.) {
            // Skin and neutral cartilage must not share a flat shader tag.
            return None;
        }
        counts[channel] += 1;
        let rows = source
            .iter()
            .zip(samples)
            .map(|(&base, &sample)| {
                let tag = match channel {
                    0 | 1 => base.w,
                    // Retain the transmission mask. Zero matte (ear cartilage)
                    // stays on the original shader path.
                    2..=4 if matte => base.w - 6.,
                    2..=4 => base.w,
                    5 if sample.w >= 0.5 => -15.,
                    5 | 6 => -13.,
                    _ => -14.,
                };
                (base * sample * 1.25).with_w(tag)
            })
            .collect();
        layers.push(Some(rows));
    }
    (counts == [1, 1, 6, 1, 1, 1, 1, 1]).then_some(layers)
}

#[test]
fn cleft_requires_a_separate_surface() {
    let mut rows = [Vec4::ZERO; 93];
    rows[..35].fill(Vec4::ONE);
    assert!(rose_split(&rows, &[0, 1, 2, 35, 36, 37]));
    assert!(!rose_split(&rows, &[0, 1, 35]));
    rows[36].w = 0.1;
    assert!(!rose_split(&rows, &[0, 1, 2]));
}

#[test]
fn neutral_gain_and_mask_endpoints_preserve_the_material_tag() {
    for channel in 0..NAMES.len() {
        for b in 0..=255 {
            let mask = b as f32 / 255.;
            let row = encode(Vec4::ONE, Vec4::splat(204. / 255.).with_w(mask), channel);
            assert_eq!(row.truncate(), glam::Vec3::ONE);
            assert_eq!(row.w.ceil(), -7. - channel as f32);
            assert!(((row.w.ceil() - row.w) * 2. - mask).abs() < 0.000002);
        }
    }
}
