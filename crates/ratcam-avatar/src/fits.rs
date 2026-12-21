//! Composable fits: wardrobe items as data, attached to rig sockets.
//!
//! An item is one RON file in `fits/items/`. It names the socket it attaches to, the slots
//! it claims, tags, explicit conflicts/requirements, colour variants, and a mesh: a
//! procedural recipe of primitives now, a mesh file later. Outfits (`fits/outfits/`) are named
//! sets of (item, variant). See `examples/data/fits/README.md` for the format.
//!
//! Rules:
//! * Two items that claim the same slot conflict, unless either lists the other in
//!   `coexists` (by id or `tag:...`).
//! * `conflicts` adds explicit conflicts; `requires` needs another equipped item (id or tag).
//! * Locked items never get removed by equip or randomise; an equip that would remove one
//!   fails with a reason.

use crate::mesh::{Rgb, Scene, TAG_FIT};
use crate::rat::{Socket, Sockets};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub socket: Socket,
    #[serde(default)]
    pub slots: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub coexists: Vec<String>,
    pub variants: Vec<Variant>,
    pub mesh: MeshSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Variant {
    pub id: String,
    pub base: Rgb,
    #[serde(default = "grey")]
    pub accent: Rgb,
    #[serde(default = "dark")]
    pub detail: Rgb,
}
fn grey() -> Rgb {
    [0.6, 0.6, 0.6]
}
fn dark() -> Rgb {
    [0.08, 0.08, 0.09]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum MeshSource {
    /// Built from primitives at load time.
    Recipe(Vec<Part>),
    /// A socket-local binary glTF under the fits directory, with a procedural stand-in.
    File { path: String, fallback: Vec<Part> },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Part {
    pub shape: Shape,
    #[serde(default)]
    pub pos: (f32, f32, f32),
    /// Degrees, applied Y then X then Z.
    #[serde(default)]
    pub rot: (f32, f32, f32),
    #[serde(default = "one3")]
    pub scale: (f32, f32, f32),
    #[serde(default)]
    pub mat: Mat,
    /// Also emit a copy mirrored across X (lenses, ear cups).
    #[serde(default)]
    pub mirror_x: bool,
    /// Repeat `count` times around +Y (crown points), each copy rotated 360/count degrees.
    #[serde(default)]
    pub radial: Option<u32>,
}
fn one3() -> (f32, f32, f32) {
    (1.0, 1.0, 1.0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Shape {
    Box(f32, f32, f32),
    /// bottom radius, top radius, height, segments (along +Y from 0).
    Cylinder(f32, f32, f32, u32),
    /// radius x, y, z, segments, rings.
    Sphere(f32, f32, f32, u32, u32),
    /// Upper half sphere: radius x, y, z, segments, rings.
    Dome(f32, f32, f32, u32, u32),
    /// major, minor, segments, sides, arc degrees (XZ plane, axis +Y).
    Torus(f32, f32, u32, u32, f32),
    /// A polyline drawn as a line strip, width in px.
    Line(Vec<(f32, f32, f32)>, f32),
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub enum Mat {
    #[default]
    Base,
    Accent,
    Detail,
    Rgb(f32, f32, f32),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Outfit {
    pub name: String,
    /// (item id, variant id); an empty variant means the first.
    pub items: Vec<(String, String)>,
    #[serde(default)]
    pub locked: Vec<String>,
}

/// Starter library compiled into the binary so a bare app bundle still has fits; files on
/// disk with the same id override these.
pub const BUILTIN_ITEMS: &[(&str, &str)] = &[
    ("crown-circuit.ron", include_str!("../../../examples/data/fits/items/crown-circuit.ron")),
    ("crown-gem.ron", include_str!("../../../examples/data/fits/items/crown-gem.ron")),
    ("top-hat.ron", include_str!("../../../examples/data/fits/items/top-hat.ron")),
    ("beanie.ron", include_str!("../../../examples/data/fits/items/beanie.ron")),
    ("wizard-hat.ron", include_str!("../../../examples/data/fits/items/wizard-hat.ron")),
    ("headphones.ron", include_str!("../../../examples/data/fits/items/headphones.ron")),
    ("sunglasses.ron", include_str!("../../../examples/data/fits/items/sunglasses.ron")),
    ("monocle.ron", include_str!("../../../examples/data/fits/items/monocle.ron")),
    ("bow-tie.ron", include_str!("../../../examples/data/fits/items/bow-tie.ron")),
    ("scarf.ron", include_str!("../../../examples/data/fits/items/scarf.ron")),
    ("earring.ron", include_str!("../../../examples/data/fits/items/earring.ron")),
    ("usb-scepter.ron", include_str!("../../../examples/data/fits/items/usb-scepter.ron")),
];
pub const BUILTIN_OUTFITS: &[(&str, &str)] = &[
    ("throne.ron", include_str!("../../../examples/data/fits/outfits/throne.ron")),
    ("wizard.ron", include_str!("../../../examples/data/fits/outfits/wizard.ron")),
    ("dapper.ron", include_str!("../../../examples/data/fits/outfits/dapper.ron")),
    ("studio.ron", include_str!("../../../examples/data/fits/outfits/studio.ron")),
];

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub items: BTreeMap<String, Item>,
    /// Static socket-local triangles shared with clones used for suite shots.
    pub meshes: BTreeMap<String, std::sync::Arc<[crate::mesh::Tri]>>,
    pub outfits: Vec<Outfit>,
    pub errors: Vec<String>,
}

fn ron_opts() -> ron::Options {
    ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
}

impl Library {
    pub fn builtin() -> Library {
        let mut lib = Library::default();
        for (name, src) in BUILTIN_ITEMS {
            lib.add_item_src(name, src);
        }
        for (name, src) in BUILTIN_OUTFITS {
            lib.add_outfit_src(name, src);
        }
        lib
    }
    /// Built-ins, then every `items/*.ron` and `outfits/*.ron` under `dir` (overriding by id/name).
    pub fn load(dir: Option<&Path>) -> Library {
        Self::load_with_meshes(dir, std::env::var_os("RATCAM_GLB").is_some())
    }

    pub fn load_with_meshes(dir: Option<&Path>, enabled: bool) -> Library {
        let mut lib = Library::builtin();
        if let Some(dir) = dir {
            for (sub, outfit) in [("items", false), ("outfits", true)] {
                let Ok(rd) = std::fs::read_dir(dir.join(sub)) else { continue };
                let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "ron")).collect();
                paths.sort();
                for p in paths {
                    match std::fs::read_to_string(&p) {
                        Ok(src) => {
                            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                            if outfit {
                                lib.add_outfit_src(&name, &src)
                            } else {
                                lib.load_item(dir, &name, &src, enabled);
                            }
                        }
                        Err(e) => lib.errors.push(format!("{}: {e}", p.display())),
                    }
                }
            }
        }
        lib
    }
    fn load_item(&mut self, dir: &Path, name: &str, src: &str, enabled: bool) {
        let item = match ron_opts().from_str::<Item>(src) {
            Ok(item) => item,
            Err(e) => { self.errors.push(format!("{name}: {e}")); return; }
        };
        self.meshes.remove(&item.id);
        if let MeshSource::File { path, .. } = &item.mesh {
            if enabled {
                match read_fit(dir, path) {
                    Ok(tris) => {
                        eprintln!("mesh fit {}: {} triangles", item.id, tris.len());
                        self.meshes.insert(item.id.clone(), tris.into());
                    }
                    Err(e) => self.errors.push(format!("{name}: {e}; using procedural recipe")),
                }
            }
            // Keep the full starter recipe, including variants, instead of
            // replacing it with the file item's minimal placeholder.
            if !self.meshes.contains_key(&item.id) && self.items.contains_key(&item.id) { return; }
        }
        self.items.insert(item.id.clone(), item);
    }

    pub fn add_item_src(&mut self, name: &str, src: &str) {
        match ron_opts().from_str::<Item>(src) {
            Ok(item) => {
                self.items.insert(item.id.clone(), item);
            }
            Err(e) => self.errors.push(format!("{name}: {e}")),
        }
    }
    pub fn add_outfit_src(&mut self, name: &str, src: &str) {
        match ron_opts().from_str::<Outfit>(src) {
            Ok(o) => {
                self.outfits.retain(|x| x.name != o.name);
                self.outfits.push(o);
            }
            Err(e) => self.errors.push(format!("{name}: {e}")),
        }
    }
    pub fn outfit(&self, name: &str) -> Option<&Outfit> {
        self.outfits.iter().find(|o| o.name == name)
    }
}

fn matches(rule: &str, item: &Item) -> bool {
    if let Some(tag) = rule.strip_prefix("tag:") {
        item.tags.iter().any(|t| t == tag)
    } else if let Some(slot) = rule.strip_prefix("slot:") {
        item.slots.iter().any(|s| s == slot)
    } else {
        rule == item.id
    }
}

/// Whether two items can't be worn together, and why.
pub fn conflict(a: &Item, b: &Item) -> Option<String> {
    if a.id == b.id {
        return None;
    }
    if a.conflicts.iter().any(|r| matches(r, b)) || b.conflicts.iter().any(|r| matches(r, a)) {
        return Some(format!("{} conflicts with {}", a.name, b.name));
    }
    let shared: Vec<&String> = a.slots.iter().filter(|s| b.slots.contains(s)).collect();
    if !shared.is_empty() {
        let ok = a.coexists.iter().any(|r| matches(r, b)) || b.coexists.iter().any(|r| matches(r, a));
        if !ok {
            return Some(format!("{} and {} both claim {}", a.name, b.name, shared[0]));
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub struct Worn {
    pub item: String,
    pub variant: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wardrobe {
    pub worn: Vec<Worn>,
    pub locked: BTreeSet<String>,
}

impl Wardrobe {
    pub fn is_worn(&self, id: &str) -> bool {
        self.worn.iter().any(|w| w.item == id)
    }
    pub fn variant_of(&self, id: &str) -> Option<usize> {
        self.worn.iter().find(|w| w.item == id).map(|w| w.variant)
    }

    fn requires_met(lib: &Library, item: &Item, worn: &[Worn]) -> Option<String> {
        for r in &item.requires {
            let ok = worn.iter().filter_map(|w| lib.items.get(&w.item)).any(|i| matches(r, i));
            if !ok {
                return Some(format!("{} needs {}", item.name, r.trim_start_matches("tag:")));
            }
        }
        None
    }

    /// Equip `id` (variant index), removing what it conflicts with. Returns removed ids.
    pub fn equip(&mut self, lib: &Library, id: &str, variant: usize) -> Result<Vec<String>, String> {
        let item = lib.items.get(id).ok_or_else(|| format!("no item {id}"))?;
        if let Some(w) = self.worn.iter_mut().find(|w| w.item == id) {
            w.variant = variant;
            return Ok(vec![]);
        }
        let mut removed = Vec::new();
        for w in &self.worn {
            let other = &lib.items[&w.item];
            if let Some(why) = conflict(item, other) {
                if self.locked.contains(&w.item) {
                    return Err(format!("{why} (locked)"));
                }
                removed.push(w.item.clone());
            }
        }
        let mut next: Vec<Worn> = self.worn.iter().filter(|w| !removed.contains(&w.item)).cloned().collect();
        if let Some(why) = Self::requires_met(lib, item, &next) {
            return Err(why);
        }
        next.push(Worn { item: id.to_string(), variant: variant.min(item.variants.len().saturating_sub(1)) });
        // Cascade: drop anything whose requirement went away.
        loop {
            let before = next.len();
            let snapshot = next.clone();
            next.retain(|w| Self::requires_met(lib, &lib.items[&w.item], &snapshot).is_none());
            for w in &snapshot {
                if !next.contains(w) {
                    removed.push(w.item.clone());
                }
            }
            if next.len() == before {
                break;
            }
        }
        self.worn = next;
        Ok(removed)
    }

    pub fn unequip(&mut self, lib: &Library, id: &str) -> Result<Vec<String>, String> {
        if self.locked.contains(id) {
            return Err(format!("{id} is locked"));
        }
        self.worn.retain(|w| w.item != id);
        let mut removed = vec![id.to_string()];
        loop {
            let snapshot = self.worn.clone();
            self.worn.retain(|w| Self::requires_met(lib, &lib.items[&w.item], &snapshot).is_none());
            if self.worn.len() == snapshot.len() {
                break;
            }
            removed.extend(snapshot.iter().filter(|w| !self.worn.contains(w)).map(|w| w.item.clone()));
        }
        Ok(removed)
    }

    pub fn toggle(&mut self, lib: &Library, id: &str) -> Result<Vec<String>, String> {
        if self.is_worn(id) { self.unequip(lib, id) } else { self.equip(lib, id, 0) }
    }

    pub fn cycle_variant(&mut self, lib: &Library, id: &str) {
        let n = lib.items.get(id).map(|i| i.variants.len()).unwrap_or(1).max(1);
        if let Some(w) = self.worn.iter_mut().find(|w| w.item == id) {
            w.variant = (w.variant + 1) % n;
        }
    }

    pub fn wear_outfit(&mut self, lib: &Library, o: &Outfit) -> Vec<String> {
        let mut errs = Vec::new();
        self.worn.retain(|w| self.locked.contains(&w.item));
        for (id, var) in &o.items {
            let v = lib.items.get(id).and_then(|i| i.variants.iter().position(|x| &x.id == var)).unwrap_or(0);
            if let Err(e) = self.equip(lib, id, v) {
                errs.push(e);
            }
        }
        for l in &o.locked {
            if self.is_worn(l) {
                self.locked.insert(l.clone());
            }
        }
        errs
    }

    pub fn to_outfit(&self, lib: &Library, name: &str) -> Outfit {
        Outfit {
            name: name.to_string(),
            items: self
                .worn
                .iter()
                .map(|w| (w.item.clone(), lib.items.get(&w.item).and_then(|i| i.variants.get(w.variant)).map(|v| v.id.clone()).unwrap_or_default()))
                .collect(),
            locked: self.locked.iter().cloned().collect(),
        }
    }

    /// Random outfit honouring locks and rules. Deterministic for a seed.
    pub fn randomize(&mut self, lib: &Library, seed: u64) {
        let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        self.worn.retain(|w| self.locked.contains(&w.item));
        let mut ids: Vec<&String> = lib.items.keys().collect();
        for i in (1..ids.len()).rev() {
            let j = (next() % (i as u64 + 1)) as usize;
            ids.swap(i, j);
        }
        for id in ids {
            if next() % 100 < 55 {
                let item = &lib.items[id];
                let clash = self.worn.iter().any(|w| conflict(item, &lib.items[&w.item]).is_some());
                if !clash && Self::requires_met(lib, item, &self.worn).is_none() {
                    let v = (next() % item.variants.len().max(1) as u64) as usize;
                    self.worn.push(Worn { item: id.clone(), variant: v });
                }
            }
        }
    }
}

fn mat_color(m: Mat, v: &Variant) -> Rgb {
    match m {
        Mat::Base => v.base,
        Mat::Accent => v.accent,
        Mat::Detail => v.detail,
        Mat::Rgb(r, g, b) => [r, g, b],
    }
}

fn emit_part(scene: &mut Scene, xf: &Mat4, part: &Part, col: Rgb) {
    let t = TAG_FIT;
    let local = crate::mesh::trs(Vec3::from(part.pos), Vec3::from(part.rot), Vec3::from(part.scale));
    let copies = part.radial.unwrap_or(1).max(1);
    for k in 0..copies {
        let spin = Mat4::from_rotation_y(k as f32 / copies as f32 * std::f32::consts::TAU);
        for mirror in if part.mirror_x { &[false, true][..] } else { &[false][..] } {
            let m = if *mirror { Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) } else { Mat4::IDENTITY };
            let x = *xf * m * spin * local;
            match &part.shape {
                Shape::Box(a, b, c) => scene.cuboid(&x, Vec3::new(*a, *b, *c), col, t),
                Shape::Cylinder(rb, rt, h, s) => scene.cylinder(&x, *rb, *rt, *h, (*s).max(3), true, col, t),
                Shape::Sphere(rx, ry, rz, s, r) => scene.sphere(&(x * Mat4::from_scale(Vec3::new(*rx, *ry, *rz))), (*s).max(3), (*r).max(2), col, t),
                Shape::Dome(rx, ry, rz, s, r) => scene.sphere_part(&(x * Mat4::from_scale(Vec3::new(*rx, *ry, *rz))), (*s).max(3), (*r).max(1), 0.0, std::f32::consts::FRAC_PI_2, col, t),
                Shape::Torus(maj, min, s, sides, arc) => scene.torus(&x, *maj, *min, (*s).max(3), (*sides).max(3), arc.to_radians(), col, t),
                Shape::Line(pts, w) => {
                    let p: Vec<Vec3> = pts.iter().map(|&q| Vec3::from(q)).collect();
                    scene.line(&x, &p, col, *w, false);
                }
            }
        }
    }
}

/// Add every worn item to the scene at its socket.
pub fn build_fits(lib: &Library, wardrobe: &Wardrobe, sockets: &Sockets, scene: &mut Scene) {
    build_fits_report(lib, wardrobe, sockets, scene);
}

/// Like [`build_fits`], and returns each worn item's world bounding box (min, max).
pub fn build_fits_report(lib: &Library, wardrobe: &Wardrobe, sockets: &Sockets, scene: &mut Scene) -> Vec<(String, Vec3, Vec3)> {
    let mut report = Vec::new();
    for w in &wardrobe.worn {
        let first = scene.tris.len();
        build_one(lib, w, sockets, scene);
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for t in &scene.tris[first..] {
            for p in t.p {
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        report.push((w.item.clone(), lo, hi));
    }
    report
}

fn read_fit(dir: &Path, path: &str) -> anyhow::Result<Vec<crate::mesh::Tri>> {
    let file = dir.join(path).canonicalize()?;
    anyhow::ensure!(file.starts_with(dir.canonicalize()?) && file.extension().is_some_and(|s| s == "glb"), "expected a GLB under fits");
    let asset = crate::glb::Asset::decode_fit(&std::fs::read(file)?)?;
    let frame = asset.pose(&crate::glb::Pose::default());
    let mut tris = Vec::new();
    for m in frame.meshes {
        for tri in m.indices.chunks_exact(3) {
            let ids = [tri[0] as usize,tri[1] as usize,tri[2] as usize];
            let linear = ids.into_iter().map(|i| m.base_color(i).truncate()).sum::<Vec3>() / 3.;
            tris.push(crate::mesh::Tri {
                p: ids.map(|i| m.positions[i]),
                normals: ids.map(|i| m.vertex_normals.get(i).copied().unwrap_or_default()),
                c: linear.powf(1./1.9).to_array(),
                tag: TAG_FIT,
            });
        }
    }
    anyhow::ensure!(!tris.is_empty() && tris.iter().flat_map(|t| t.p).all(|p| p.is_finite()), "invalid fit geometry");
    Ok(tris)
}

fn build_one(lib: &Library, w: &Worn, sockets: &Sockets, scene: &mut Scene) {
    {
        let Some(item) = lib.items.get(&w.item) else { return };
        let Some(v) = item.variants.get(w.variant).or(item.variants.first()) else { return };
        let xf = sockets.get(item.socket);
        if let Some(mesh) = lib.meshes.get(&w.item) {
            let normal = xf.inverse().transpose();
            scene.tris.extend(mesh.iter().map(|t| crate::mesh::Tri {
                p: t.p.map(|p| xf.transform_point3(p)),
                normals: t.normals.map(|n| normal.transform_vector3(n).normalize_or_zero()),
                ..*t
            }));
            return;
        }
        let parts = match &item.mesh {
            MeshSource::Recipe(p) => p,
            MeshSource::File { fallback, .. } => fallback,
        };
        for part in parts {
            emit_part(scene, &xf, part, mat_color(part.mat, v));
        }
    }
}

/// Every slot any item in the library claims, sorted (for the wardrobe's grouping).
pub fn slot_groups(lib: &Library) -> Vec<(String, Vec<String>)> {
    let mut g: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for it in lib.items.values() {
        let key = it.slots.first().cloned().unwrap_or_else(|| "misc".into());
        let group = key.split('.').next().unwrap_or("misc").to_string();
        g.entry(group).or_default().push(it.id.clone());
    }
    g.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_override_preserves_the_starter_recipe() {
        let mut lib = Library::builtin();
        let mut override_item = lib.items["crown.circuit"].clone();
        override_item.mesh = MeshSource::File {path:"meshes/missing.glb".into(),fallback: vec![]};
        lib.load_item(Path::new("."), "override.ron", &ron::to_string(&override_item).unwrap(), true);
        assert!(matches!(lib.items["crown.circuit"].mesh,MeshSource::Recipe(_)));
        assert!(lib.errors.iter().any(|s| s.contains("using procedural recipe")));
    }

    #[test]
    fn builtins_parse() {
        let lib = Library::builtin();
        assert!(lib.errors.is_empty(), "{:?}", lib.errors);
        assert_eq!(lib.items.len(), BUILTIN_ITEMS.len());
        assert_eq!(lib.outfits.len(), BUILTIN_OUTFITS.len());
    }

    #[test]
    fn crown_and_top_hat_swap_on_head_top() {
        let lib = Library::builtin();
        let mut w = Wardrobe::default();
        w.equip(&lib, "crown.circuit", 0).unwrap();
        let removed = w.equip(&lib, "hat.top", 0).unwrap();
        assert_eq!(removed, vec!["crown.circuit".to_string()]);
        assert!(w.is_worn("hat.top") && !w.is_worn("crown.circuit"));
    }

    #[test]
    fn monocle_coexists_with_sunglasses() {
        let lib = Library::builtin();
        let mut w = Wardrobe::default();
        w.equip(&lib, "eyes.sunglasses", 0).unwrap();
        assert!(w.equip(&lib, "eyes.monocle", 0).unwrap().is_empty());
        assert!(w.is_worn("eyes.sunglasses") && w.is_worn("eyes.monocle"));
    }

    #[test]
    fn locks_block_swaps_and_requires_cascade() {
        let lib = Library::builtin();
        let mut w = Wardrobe::default();
        assert!(w.equip(&lib, "crown.gem", 0).is_err(), "gem needs the crown");
        w.equip(&lib, "crown.circuit", 0).unwrap();
        w.equip(&lib, "crown.gem", 0).unwrap();
        let removed = w.equip(&lib, "hat.wizard", 0).unwrap();
        assert!(removed.contains(&"crown.gem".to_string()), "gem falls off with the crown");
        w.equip(&lib, "crown.circuit", 0).unwrap();
        w.locked.insert("crown.circuit".into());
        assert!(w.equip(&lib, "hat.beanie", 0).is_err());
        assert!(w.equip(&lib, "audio.headphones", 0).is_ok());
        assert!(w.equip(&lib, "neck.bowtie", 0).is_ok());
        assert!(w.equip(&lib, "neck.scarf", 0).unwrap().contains(&"neck.bowtie".to_string()));
    }

    #[test]
    fn randomize_respects_rules() {
        let lib = Library::builtin();
        for seed in 0..200 {
            let mut w = Wardrobe::default();
            w.equip(&lib, "crown.circuit", 0).unwrap();
            w.locked.insert("crown.circuit".into());
            w.randomize(&lib, seed);
            assert!(w.is_worn("crown.circuit"));
            for a in &w.worn {
                for b in &w.worn {
                    assert!(conflict(&lib.items[&a.item], &lib.items[&b.item]).is_none());
                }
            }
        }
    }
}
