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

pub(super) fn prepare(
    version: u32,
    meshes: &[Mesh<'_>],
    colors: &[Vec<Vec4>],
) -> Option<Layers> {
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
