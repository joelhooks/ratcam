//! Triangle-soup scene and low-poly primitive builders. Flat shading needs no shared
//! vertices, so every primitive appends world-space triangles with one colour each.

use glam::{Mat4, Vec3};

pub type Rgb = [f32; 3];

#[derive(Clone, Copy, Debug)]
pub struct Tri {
    pub p: [Vec3; 3],
    /// Split normals in corner order. Zero means use the geometric normal.
    pub normals: [Vec3; 3],
    pub c: Rgb,
    /// Which part of the scene this belongs to (for wire colouring and picking).
    pub tag: u16,
}

impl Tri {
    pub fn shading_normals(&self) -> [Vec3; 3] {
        let face = (self.p[1] - self.p[0]).cross(self.p[2] - self.p[0]).normalize_or_zero();
        self.normals.map(|n| if n == Vec3::ZERO { face } else { n })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Seg {
    pub a: Vec3,
    pub b: Vec3,
    pub c: Rgb,
    /// Line width in device pixels at scale 1.
    pub w: f32,
    /// Draw on top of geometry (gizmos) instead of depth tested.
    pub overlay: bool,
}

pub const TAG_RAT: u16 = 0;
pub const TAG_FIT: u16 = 1;

/// Triangles of a posed body. They never change, so the GPU keeps its copy.
#[derive(Debug, Default)]
pub struct Indices {
    pub list: Vec<u32>,
    #[cfg(target_os = "macos")]
    pub(crate) upload: std::sync::OnceLock<wgpu::Buffer>,
}

/// One immutable deformed body, shared by all cameras for this tick.
/// Position/coverage, normal/kind, linear base color/roughness. On the
/// optional fibre path the kind's fractional part carries the material mask.
#[derive(Debug, Default)]
pub struct Surface {
    pub vertices: Vec<[[f32; 4]; 3]>,
    pub indices: std::sync::Arc<Indices>,
    /// Shared longitudinal texture on masked ribbons (kinds -2 and -7). The last
    /// colour channel on those vertices is V instead of roughness.
    pub groom: [[f32; 4]; 16],
    /// Complete baked transport; optional receiver follows the posed paw pads.
    pub(crate) room_light: bool,
    pub(crate) face_fill: bool,
    #[cfg(target_os = "macos")]
    pub(crate) ledge: Option<Ledge>,
    /// Posed tube centrelines and authored dark/light group for the program view.
    pub(crate) whiskers: Vec<(Vec<Vec3>, bool)>,
    #[cfg(target_os = "macos")]
    pub(crate) upload: std::sync::OnceLock<wgpu::Buffer>,
}

#[cfg(target_os = "macos")]
#[derive(Debug)]
pub(crate) struct Ledge {
    pub origin: Vec3,
    pub mm_per_unit: f32,
    pub pads: [Vec3; 2],
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub body: Option<std::sync::Arc<Surface>>,
    pub tris: Vec<Tri>,
    pub segs: Vec<Seg>,
}

impl Scene {
    pub fn triangles(&self) -> usize {
        self.tris.len() + self.body.as_ref().map_or(0, |body| body.indices.list.len() / 3)
    }

    pub fn tri(&mut self, xf: &Mat4, a: Vec3, b: Vec3, c: Vec3, col: Rgb, tag: u16) {
        self.tris.push(Tri {
            p: [xf.transform_point3(a), xf.transform_point3(b), xf.transform_point3(c)],
            normals: [Vec3::ZERO; 3],
            c: col,
            tag,
        });
    }
    pub fn quad(&mut self, xf: &Mat4, a: Vec3, b: Vec3, c: Vec3, d: Vec3, col: Rgb, tag: u16) {
        self.tri(xf, a, b, c, col, tag);
        self.tri(xf, a, c, d, col, tag);
    }
    pub fn line(&mut self, xf: &Mat4, pts: &[Vec3], c: Rgb, w: f32, overlay: bool) {
        for p in pts.windows(2) {
            self.segs.push(Seg { a: xf.transform_point3(p[0]), b: xf.transform_point3(p[1]), c, w, overlay });
        }
    }

    /// Ellipsoid-ready unit sphere (scale it with `xf`), optionally only latitudes
    /// `lat0..lat1` (radians from -π/2 at -Y to π/2 at +Y).
    pub fn sphere_part(&mut self, xf: &Mat4, segs: u32, rings: u32, lat0: f32, lat1: f32, col: Rgb, tag: u16) {
        let pt = |i: u32, j: u32| {
            let lon = i as f32 / segs as f32 * std::f32::consts::TAU;
            let lat = lat0 + (lat1 - lat0) * j as f32 / rings as f32;
            Vec3::new(lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin())
        };
        for j in 0..rings {
            for i in 0..segs {
                let (a, b, c, d) = (pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1));
                if j == 0 && lat0 <= -std::f32::consts::FRAC_PI_2 + 1e-4 {
                    self.tri(xf, a, c, d, col, tag);
                } else if j == rings - 1 && lat1 >= std::f32::consts::FRAC_PI_2 - 1e-4 {
                    self.tri(xf, a, b, c, col, tag);
                } else {
                    self.quad(xf, a, b, c, d, col, tag);
                }
            }
        }
    }
    pub fn sphere(&mut self, xf: &Mat4, segs: u32, rings: u32, col: Rgb, tag: u16) {
        use std::f32::consts::FRAC_PI_2;
        self.sphere_part(xf, segs, rings, -FRAC_PI_2, FRAC_PI_2, col, tag);
    }
    /// A spherical cap around +Z of half-angle `ang` (radians), unit radius.
    pub fn cap_z(&mut self, xf: &Mat4, segs: u32, rings: u32, ang: f32, col: Rgb, tag: u16) {
        use std::f32::consts::FRAC_PI_2;
        let to_z = *xf * Mat4::from_rotation_x(FRAC_PI_2);
        self.sphere_part(&to_z, segs, rings, FRAC_PI_2 - ang, FRAC_PI_2, col, tag);
    }

    /// Cylinder/cone/frustum along +Y from y=0 to y=h.
    pub fn cylinder(&mut self, xf: &Mat4, r_bot: f32, r_top: f32, h: f32, segs: u32, caps: bool, col: Rgb, tag: u16) {
        let ring = |i: u32, r: f32, y: f32| {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU;
            Vec3::new(a.cos() * r, y, a.sin() * r)
        };
        for i in 0..segs {
            let (a, b) = (ring(i, r_bot, 0.0), ring(i + 1, r_bot, 0.0));
            let (c, d) = (ring(i + 1, r_top, h), ring(i, r_top, h));
            if r_top <= 1e-6 {
                self.tri(xf, a, b, c, col, tag);
            } else {
                self.quad(xf, a, b, c, d, col, tag);
            }
            if caps {
                self.tri(xf, Vec3::ZERO, b, a, col, tag);
                if r_top > 1e-6 {
                    self.tri(xf, Vec3::new(0.0, h, 0.0), d, c, col, tag);
                }
            }
        }
    }

    /// Box centered at the origin.
    pub fn cuboid(&mut self, xf: &Mat4, size: Vec3, col: Rgb, tag: u16) {
        let h = size * 0.5;
        let v = |x: f32, y: f32, z: f32| Vec3::new(x * h.x, y * h.y, z * h.z);
        let f = [
            [v(-1., -1., 1.), v(1., -1., 1.), v(1., 1., 1.), v(-1., 1., 1.)],
            [v(1., -1., -1.), v(-1., -1., -1.), v(-1., 1., -1.), v(1., 1., -1.)],
            [v(1., -1., 1.), v(1., -1., -1.), v(1., 1., -1.), v(1., 1., 1.)],
            [v(-1., -1., -1.), v(-1., -1., 1.), v(-1., 1., 1.), v(-1., 1., -1.)],
            [v(-1., 1., 1.), v(1., 1., 1.), v(1., 1., -1.), v(-1., 1., -1.)],
            [v(-1., -1., -1.), v(1., -1., -1.), v(1., -1., 1.), v(-1., -1., 1.)],
        ];
        for q in f {
            self.quad(xf, q[0], q[1], q[2], q[3], col, tag);
        }
    }

    /// Torus in the XZ plane (axis +Y), optionally a partial arc starting at +X.
    pub fn torus(&mut self, xf: &Mat4, major: f32, minor: f32, segs: u32, sides: u32, arc: f32, col: Rgb, tag: u16) {
        let pt = |i: u32, j: u32| {
            let u = i as f32 / segs as f32 * arc;
            let v = j as f32 / sides as f32 * std::f32::consts::TAU;
            let r = major + minor * v.cos();
            Vec3::new(u.cos() * r, minor * v.sin(), u.sin() * r)
        };
        for i in 0..segs {
            for j in 0..sides {
                self.quad(xf, pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1), col, tag);
            }
        }
    }

    /// Lathe along +Z. Each ring is (z, radius_x, radius_y, y_center); `colour(ring)` picks
    /// the colour of the band that starts at that ring. The ends are closed.
    pub fn lathe_z(&mut self, xf: &Mat4, rings: &[(f32, f32, f32, f32)], segs: u32, colour: &dyn Fn(usize) -> Rgb, tag: u16) {
        let pt = |r: &(f32, f32, f32, f32), i: u32| {
            let a = i as f32 / segs as f32 * std::f32::consts::TAU + std::f32::consts::FRAC_PI_2;
            Vec3::new(a.cos() * r.1, r.3 + a.sin() * r.2, r.0)
        };
        for (k, w) in rings.windows(2).enumerate() {
            let col = colour(k);
            for i in 0..segs {
                self.quad(xf, pt(&w[0], i), pt(&w[0], i + 1), pt(&w[1], i + 1), pt(&w[1], i), col, tag);
            }
        }
        let (f, l) = (rings[0], rings[rings.len() - 1]);
        for i in 0..segs {
            self.tri(xf, Vec3::new(0.0, f.3, f.0), pt(&f, i + 1), pt(&f, i), colour(0), tag);
            self.tri(xf, Vec3::new(0.0, l.3, l.0), pt(&l, i), pt(&l, i + 1), colour(rings.len() - 2), tag);
        }
    }
}

pub fn lerp3(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

pub fn deg(d: f32) -> f32 {
    d.to_radians()
}

/// Translate · rotate (XYZ degrees, applied Y then X then Z) · scale.
pub fn trs(pos: Vec3, rot_deg: Vec3, scale: Vec3) -> Mat4 {
    Mat4::from_translation(pos)
        * Mat4::from_rotation_y(deg(rot_deg.y))
        * Mat4::from_rotation_x(deg(rot_deg.x))
        * Mat4::from_rotation_z(deg(rot_deg.z))
        * Mat4::from_scale(scale)
}
