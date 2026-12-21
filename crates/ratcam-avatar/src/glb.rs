//! Runtime assets: embedded glTF 2.0 triangle meshes (including masked hair cards).
//! Retain indexed geometry; resolve morph names per mesh, then deform in world space.
//! Import is opt-in. No filesystem references in a GLB are followed.
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec2, Vec3, Vec4};
use gltf::{Gltf, texture::WrappingMode};
use image::RgbaImage;
use std::{collections::HashMap, path::Path};

pub struct Asset {
    nodes: Vec<Node>,
    parts: Vec<Part>,
    images: Vec<RgbaImage>,
    scale: f32,
}

struct Node {
    parent: Option<usize>,
    name: Option<String>,
    local: Mat4,
}

struct Part {
    node: usize,
    positions: Vec<Vec3>,
    vertex_normals: Vec<Vec3>,
    indices: Vec<u32>,
    morphs: Vec<(String, f32, Vec<Vec3>)>,
    skin: Option<Skin>,
    color: Vec<Vec4>,
    detail: Option<Vec<Vec4>>,
    finish: Option<Vec<Vec4>>,
    transfer: Option<Vec<u8>>,
    mesh_name: Option<String>,
    uv: Vec<Vec2>,
    material: Material,
}

struct Skin {
    joints: Vec<(usize, Mat4)>,
    influences: Vec<([u16; 4], [f32; 4])>,
}

pub struct Material {
    pub name: Option<String>,
    pub factor: Vec4,
    pub metallic: f32,
    pub roughness: f32,
    pub double_sided: bool,
    pub cutoff: Option<f32>,
    pub texture: Option<usize>,
    pub wrap: [WrappingMode; 2],
}

/// Local bone deltas follow the authored local transform. A missing morph uses
/// the node/mesh default. A supplied zero explicitly returns it to rest.
#[derive(Default)]
pub struct Pose {
    pub bones: HashMap<String, Mat4>,
    pub weights: HashMap<String, f32>,
}

pub struct Frame<'a> {
    pub meshes: Vec<Mesh<'a>>,
    /// Named world frames, including attachment sockets. Multiply by a fit's
    /// root transform in metres; never by its parent's inverse bind matrix.
    pub sockets: HashMap<&'a str, Mat4>,
}

pub struct Mesh<'a> {
    pub positions: Vec<Vec3>,
    pub vertex_normals: Vec<Vec3>,
    pub indices: &'a [u32],
    pub colors: &'a [Vec4],
    pub detail: Option<&'a [Vec4]>,
    pub finish: Option<&'a [Vec4]>,
    pub transfer: Option<&'a [u8]>,
    pub mesh_name: Option<&'a str>,
    pub uv: &'a [Vec2],
    pub material: &'a Material,
    pub texture: Option<&'a RgbaImage>,
}

impl Mesh<'_> {
    /// Linear base color at a vertex. GPU clients can instead sample the retained
    /// sRGB texture after interpolating UVs and linear vertex colors.
    pub fn base_color(&self, vertex: usize) -> Vec4 {
        self.material.factor * self.colors[vertex] * self.texel(self.uv.get(vertex).copied().unwrap_or_default())
    }

    pub(crate) fn texel(&self, uv: Vec2) -> Vec4 {
        if let Some(image) = self.texture {
            let coord = |u: f32, mode, n| {
                let t = match mode {
                    WrappingMode::Repeat => u.rem_euclid(1.),
                    WrappingMode::MirroredRepeat => 1. - (u.rem_euclid(2.) - 1.).abs(),
                    WrappingMode::ClampToEdge => u.clamp(0., 1.),
                };
                ((t * n as f32) as u32).min(n - 1)
            };
            let [s, t] = self.material.wrap;
            let rgba = image
                .get_pixel(
                    coord(uv.x, s, image.width()),
                    coord(uv.y, t, image.height()),
                )
                .0;
            let mut texel = Vec4::from_array(rgba.map(|v| v as f32 / 255.));
            for i in 0..3 {
                let c = texel[i];
                texel[i] = if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                };
            }
            texel
        } else {
            Vec4::ONE
        }
    }
}

impl Asset {
    pub(crate) fn has_morph(&self, name: &str) -> bool {
        self.parts.iter().any(|part| part.morphs.iter().any(|(key, _, _)| key == name))
    }

    /// Load a character directory. The model is a sibling of its manifest.
    pub fn load(dir: &Path) -> Result<Self> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Manifest {
            model: String,
            meters_per_head_unit: f32,
        }
        let info: Manifest = serde_json::from_slice(&std::fs::read(dir.join("character.json"))?)?;
        let model = Path::new(&info.model);
        ensure!(
            model.file_name() == Some(model.as_os_str())
                && model.extension().is_some_and(|s| s == "glb"),
            "expected a sibling GLB"
        );
        Self::decode(&std::fs::read(dir.join(model))?, info.meters_per_head_unit)
    }

    pub fn decode(bytes: &[u8], meters_per_unit: f32) -> Result<Self> {
        Self::decode_meshes(bytes, meters_per_unit, false)
    }

    pub(crate) fn decode_fit(bytes: &[u8]) -> Result<Self> {
        Self::decode_meshes(bytes, 0.06, true)
    }

    fn decode_meshes(bytes: &[u8], meters_per_unit: f32, fit: bool) -> Result<Self> {
        ensure!(
            meters_per_unit > 0. && meters_per_unit.recip().is_finite(),
            "invalid model scale"
        );
        let gltf = Gltf::from_slice(bytes)?;
        let blob = gltf.blob.as_deref().context("missing GLB binary chunk")?;
        ensure!(
            gltf.buffers().len() == 1
                && gltf
                    .buffers()
                    .all(|b| matches!(b.source(), gltf::buffer::Source::Bin)
                        && b.length() <= blob.len()),
            "expected one embedded buffer"
        );
        for view in gltf.views() {
            ensure!(
                view.offset().saturating_add(view.length()) <= blob.len(),
                "buffer view outside GLB"
            );
        }
        let mut images = Vec::new();
        for img in gltf.images() {
            let gltf::image::Source::View { view, .. } = img.source() else {
                anyhow::bail!("expected embedded image")
            };
            images.push(
                image::load_from_memory(&blob[view.offset()..view.offset() + view.length()])?
                    .into_rgba8(),
            );
        }
        let scene = gltf
            .default_scene()
            .or_else(|| gltf.scenes().next())
            .context("missing scene")?;
        // Record a parent-first order independent of the order of the JSON nodes.
        let mut stack: Vec<_> = scene.nodes().map(|node| (None, node)).collect();
        let mut order = HashMap::new();
        let mut nodes = Vec::new();
        let mut meshes = Vec::new();
        while let Some((parent, node)) = stack.pop() {
            let index = nodes.len();
            ensure!(
                order.insert(node.index(), index).is_none(),
                "duplicate or cyclic node"
            );
            nodes.push(Node {
                parent,
                name: node.name().map(str::to_owned),
                local: Mat4::from_cols_array_2d(&node.transform().matrix()),
            });
            stack.extend(node.children().map(|c| (Some(index), c)));
            if node.mesh().is_some() {
                meshes.push((index, node));
            }
        }
        let mut parts = Vec::new();
        for (index, node) in meshes {
            let mesh = node.mesh().context("missing mesh")?;
            let extras = mesh
                .extras()
                .as_ref()
                .map(|v| serde_json::from_str::<serde_json::Value>(v.get()))
                .transpose()?;
            let defaults = node
                .weights()
                .or_else(|| mesh.weights())
                .unwrap_or_default();
            let transfers = extras.as_ref()
                .and_then(|v| v.get("roomTransfer")?.as_array())
                .filter(|rows| rows.len() == mesh.primitives().len());
            for (slot, primitive) in mesh.primitives().enumerate() {
                ensure!(
                    primitive.mode() == gltf::mesh::Mode::Triangles,
                    "expected TRIANGLES"
                );
                let reader = primitive.reader(|_| Some(blob));
                let positions: Vec<_> = reader
                    .read_positions()
                    .context("missing POSITION")?
                    .map(Vec3::from)
                    .collect();
                let len = positions.len();
                let indices: Vec<_> = reader
                    .read_indices()
                    .context("missing indices")?
                    .into_u32()
                    .collect();
                ensure!(
                    indices.len() % 3 == 0 && indices.iter().all(|&i| (i as usize) < len),
                    "invalid triangle indices"
                );
                let mut morphs = Vec::new();
                for (i, (delta, _, _)) in reader.read_morph_targets().enumerate() {
                    let Some(delta) = delta else { continue };
                    let name = extras
                        .as_ref()
                        .and_then(|e| e["targetNames"][i].as_str())
                        .context("missing mesh morph name")?;
                    let delta: Vec<_> = delta.map(Vec3::from).collect();
                    ensure!(delta.len() == len, "morph count mismatch");
                    morphs.push((
                        name.to_owned(),
                        defaults.get(i).copied().unwrap_or(0.),
                        delta,
                    ));
                }
                let skin = if let Some(skin) = node.skin() {
                    let binds: Vec<_> =
                        match skin.reader(|_| Some(blob)).read_inverse_bind_matrices() {
                            Some(it) => it.map(|m| Mat4::from_cols_array_2d(&m)).collect(),
                            None => {
                                ensure!(
                                    skin.inverse_bind_matrices().is_none(),
                                    "invalid inverse binds"
                                );
                                vec![Mat4::IDENTITY; skin.joints().len()]
                            }
                        };
                    ensure!(
                        binds.len() == skin.joints().len(),
                        "inverse bind count mismatch"
                    );
                    let joints = skin
                        .joints()
                        .zip(binds)
                        .map(|(j, b)| {
                            Ok((*order.get(&j.index()).context("joint outside scene")?, b))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let ids = reader
                        .read_joints(0)
                        .context("missing JOINTS_0")?
                        .into_u16();
                    let weights = reader
                        .read_weights(0)
                        .context("missing WEIGHTS_0")?
                        .into_f32();
                    ensure!(
                        ids.len() == len && weights.len() == len,
                        "skin count mismatch"
                    );
                    let mut influences = Vec::with_capacity(len);
                    for (ids, weights) in ids.zip(weights) {
                        let sum = weights.iter().sum::<f32>();
                        ensure!(
                            ids.iter().all(|&i| (i as usize) < joints.len())
                                && weights.iter().all(|&w| w >= 0.)
                                && sum > 0.
                                && sum.is_finite(),
                            "invalid joint influences"
                        );
                        influences.push((ids, weights.map(|w| w / sum)));
                    }
                    Some(Skin { joints, influences })
                } else {
                    None
                };
                let mat = primitive.material();
                let pbr = mat.pbr_metallic_roughness();
                let color = reader
                    .read_colors(0)
                    .map(|c| c.into_rgba_f32().map(Vec4::from).collect::<Vec<_>>())
                    .unwrap_or_else(|| vec![Vec4::ONE; len]);
                ensure!(color.len() == len, "color count mismatch");
                // Only the normalized RGBA8 variant carries our material masks.
                let material_layer = |set| match reader.read_colors(set) {
                    Some(gltf::mesh::util::ReadColors::RgbaU8(values))
                        if values.len() == len && primitive.get(&gltf::Semantic::Colors(set)).is_some_and(|a| a.normalized()) =>
                    {
                        Some(values.map(|v| Vec4::from(v.map(|b| b as f32 / 255.))).collect())
                    }
                    _ => None,
                };
                let mut material = Material {
                    name: mat.name().map(str::to_owned),
                    factor: pbr.base_color_factor().into(),
                    metallic: pbr.metallic_factor(),
                    roughness: pbr.roughness_factor(),
                    double_sided: mat.double_sided(),
                    cutoff: (mat.alpha_mode() == gltf::material::AlphaMode::Mask).then(|| mat.alpha_cutoff().unwrap_or(0.5)),
                    texture: None,
                    wrap: [WrappingMode::Repeat; 2],
                };
                let mut uv = Vec::new();
                if let Some(info) = pbr.base_color_texture() {
                    let texture = info.texture();
                    let sampler = texture.sampler();
                    material.texture = Some(texture.source().index());
                    material.wrap = [sampler.wrap_s(), sampler.wrap_t()];
                    uv = reader
                        .read_tex_coords(info.tex_coord())
                        .context("missing base color UV")?
                        .into_f32()
                        .map(Vec2::from)
                        .collect();
                    ensure!(uv.len() == len, "UV count mismatch");
                }
                // The groom's authored normals follow the pelt, not each
                // ribbon's flat face. Rigid fits also preserve authored seams.
                let vertex_normals = if fit || (mat.name() == Some("Groom") && material.cutoff.is_some()) {
                    reader.read_normals().map(|n| n.map(Vec3::from).collect::<Vec<_>>()).unwrap_or_default()
                } else { Vec::new() };
                ensure!(vertex_normals.is_empty() || vertex_normals.len() == len, "normal count mismatch");
                let transfer = transfers.and_then(|rows| {
                    let id = usize::try_from(rows.get(slot)?.as_u64()?).ok()?;
                    let a = gltf.accessors().nth(id)?;
                    let view = a.view()?;
                    let expected = if mat.name() == Some("Groom") { len } else { len.checked_mul(3)? };
                    if a.data_type() != gltf::accessor::DataType::U8
                        || a.dimensions() != gltf::accessor::Dimensions::Scalar
                        || a.normalized() || a.sparse().is_some() || a.count() != expected
                        || view.stride().is_some() || view.target().is_some()
                        || a.offset().checked_add(expected)? > view.length() {
                        return None;
                    }
                    let start = view.offset().checked_add(a.offset())?;
                    Some(blob.get(start..start.checked_add(expected)?)?.to_vec())
                });
                parts.push(Part {
                    transfer,
                    node: index,
                    vertex_normals,
                    positions,
                    indices,
                    morphs,
                    skin,
                    color,
                    detail: material_layer(1),
                    finish: material_layer(2),
                    mesh_name: mesh.name().map(str::to_owned),
                    uv,
                    material,
                });
            }
        }
        ensure!(!parts.is_empty(), "empty scene");
        Ok(Self {
            nodes,
            parts,
            images,
            scale: meters_per_unit.recip(),
        })
    }

    pub fn pose(&self, pose: &Pose) -> Frame<'_> {
        let root = Mat4::from_scale(Vec3::splat(self.scale));
        let mut world = Vec::with_capacity(self.nodes.len());
        let mut sockets = HashMap::new();
        for node in &self.nodes {
            let mut xf = node.parent.map_or(root, |i| world[i]) * node.local;
            if let Some(name) = node.name.as_deref() {
                if let Some(&delta) = pose.bones.get(name) {
                    xf *= delta;
                }
                sockets.insert(name, xf);
            }
            world.push(xf);
        }
        let meshes = self
            .parts
            .iter()
            .map(|part| {
                let mut positions = part.positions.clone();
                let mut vertex_normals = part.vertex_normals.clone();
                for (name, default, delta) in &part.morphs {
                    let w = pose.weights.get(name).unwrap_or(default).clamp(0., 1.);
                    if w != 0. {
                        for (p, d) in positions.iter_mut().zip(delta) {
                            *p += *d * w;
                        }
                    }
                }
                if let Some(skin) = &part.skin {
                    // Mesh transform cancels in world-space linear blend skinning.
                    let palette: Vec<_> = skin
                        .joints
                        .iter()
                        .map(|&(i, bind)| world[i] * bind)
                        .collect();
                    if !vertex_normals.is_empty() {
                        let normals: Vec<_> = palette.iter().map(|m| m.inverse().transpose()).collect();
                        for (n, (ids, weights)) in vertex_normals.iter_mut().zip(&skin.influences) {
                            let mut sum = Vec3::ZERO;
                            for j in 0..4 {
                                if weights[j] > 0. {
                                    sum += normals[ids[j] as usize].transform_vector3(*n) * weights[j];
                                }
                            }
                            *n = sum.normalize_or_zero();
                        }
                    }
                    for (p, (ids, weights)) in positions.iter_mut().zip(&skin.influences) {
                        let mut pos = Vec3::ZERO;
                        for j in 0..4 {
                            if weights[j] > 0. {
                                pos += palette[ids[j] as usize].transform_point3(*p) * weights[j];
                            }
                        }
                        *p = pos;
                    }
                } else {
                    if !vertex_normals.is_empty() {
                        let normal = world[part.node].inverse().transpose();
                        for n in &mut vertex_normals { *n = normal.transform_vector3(*n).normalize_or_zero(); }
                    }
                    for p in &mut positions {
                        *p = world[part.node].transform_point3(*p);
                    }
                }
                Mesh {
                    positions,
                    vertex_normals,
                    indices: &part.indices,
                    colors: &part.color,
                    detail: part.detail.as_deref(),
                    finish: part.finish.as_deref(),
                    transfer: part.transfer.as_deref(),
                    mesh_name: part.mesh_name.as_deref(),
                    uv: &part.uv,
                    material: &part.material,
                    texture: part.material.texture.map(|i| &self.images[i]),
                }
            })
            .collect();
        Frame { meshes, sockets }
    }
}
