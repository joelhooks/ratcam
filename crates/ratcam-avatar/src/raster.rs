//! Shared RGBA viewport for interactive and headless clients. Prefer Metal on macOS;
//! keep the software path for other hosts, oversized targets and unavailable adapters.

#[cfg(target_os = "macos")]
mod metal;

pub fn backend() -> &'static str {
    #[cfg(target_os = "macos")]
    if metal::active() {
        return "wgpu · Metal";
    }
    "cpu raster"
}

use crate::mesh::{Rgb, Scene};
use glam::{Mat4, Vec3, Vec4};

#[derive(Clone, Copy, Debug)]
pub enum Projection {
    Perspective { fov_y_deg: f32 },
    /// Half the visible height in world units.
    Ortho { half_h: f32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub proj: Projection,
}

impl Camera {
    pub fn orbit(target: Vec3, yaw_deg: f32, pitch_deg: f32, dist: f32, fov_y_deg: f32) -> Camera {
        let (y, p) = (yaw_deg.to_radians(), pitch_deg.to_radians());
        let eye = target + Vec3::new(y.sin() * p.cos(), p.sin(), y.cos() * p.cos()) * dist;
        Camera { eye, target, up: Vec3::Y, proj: Projection::Perspective { fov_y_deg } }
    }
    pub fn ortho(dir_to_eye: Vec3, up: Vec3, target: Vec3, half_h: f32) -> Camera {
        Camera { eye: target + dir_to_eye * 10.0, target, up, proj: Projection::Ortho { half_h } }
    }
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let view = Mat4::look_at_rh(self.eye, self.target, self.up);
        let proj = match self.proj {
            Projection::Perspective { fov_y_deg } => Mat4::perspective_rh(fov_y_deg.to_radians(), aspect, 0.05, 50.0),
            Projection::Ortho { half_h } => {
                let hw = half_h * aspect;
                Mat4::orthographic_rh(-hw, hw, -half_h, half_h, 0.05, 50.0)
            }
        };
        proj * view
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub bg_top: Rgb,
    pub bg_bottom: Rgb,
    pub grid: bool,
    /// Window daylight and defocused interior in the Metal program feed.
    pub daylight: bool,
    /// Reflect one soft window in wet eyes on the Metal renderer.
    pub soft_window: bool,
    /// Some(frame ordinal) enables the Metal daylight camera pass.
    pub photo_frame: Option<u32>,
    /// Wireframe overlay alpha (0 = none).
    pub wire: f32,
    pub wire_color: Rgb,
    pub shade: bool,
    pub px_scale: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            bg_top: [0.16, 0.17, 0.19],
            bg_bottom: [0.08, 0.085, 0.095],
            grid: false,
            daylight: false,
            soft_window: false,
            photo_frame: None,
            wire: 0.0,
            wire_color: [0.75, 0.78, 0.82],
            shade: true,
            px_scale: 1.0,
        }
    }
}

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    depth: Vec<f32>,
    // Canvas-local: simultaneous camera jobs cannot overwrite one another.
    #[cfg(target_os = "macos")]
    photo_depth: Option<wgpu::Texture>,
}

#[inline]
fn to8(v: f32) -> u8 {
    // Linear-ish shading values to sRGB-ish bytes with a gentle curve.
    (v.clamp(0.0, 1.0).powf(1.0 / 1.15) * 255.0 + 0.5) as u8
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas {
            w, h, rgba: vec![0; w * h * 4], depth: vec![f32::INFINITY; w * h],
            #[cfg(target_os = "macos")]
            photo_depth: None,
        }
    }
    fn clear(&mut self, s: &Style) {
        for y in 0..self.h {
            let t = y as f32 / self.h.max(1) as f32;
            let c = crate::mesh::lerp3(s.bg_top, s.bg_bottom, t);
            let px = [to8(c[0]), to8(c[1]), to8(c[2]), 255];
            for x in 0..self.w {
                let i = (y * self.w + x) * 4;
                self.rgba[i..i + 4].copy_from_slice(&px);
            }
        }
        self.depth.fill(f32::INFINITY);
    }
    #[inline]
    fn put(&mut self, x: usize, y: usize, c: Rgb, a: f32) {
        let i = (y * self.w + x) * 4;
        for k in 0..3 {
            let old = self.rgba[i + k] as f32 / 255.0;
            let new = c[k].clamp(0.0, 1.0);
            self.rgba[i + k] = ((old * (1.0 - a) + new * a) * 255.0 + 0.5) as u8;
        }
    }

    /// Draw a line in screen space with depth (z) test unless `overlay`.
    fn line_px(&mut self, a: Vec3, b: Vec3, c: Rgb, width: f32, overlay: bool, alpha: f32) {
        let d = b - a;
        let steps = d.x.abs().max(d.y.abs()).ceil().max(1.0) as i32;
        let r = (width * 0.5).max(0.5);
        let ri = r.ceil() as i32;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let p = a + d * t;
            for oy in -ri + 1..=ri {
                for ox in -ri + 1..=ri {
                    if ri > 1 && ((ox * ox + oy * oy) as f32) > r * r + 0.5 {
                        continue;
                    }
                    let (x, y) = (p.x as i32 + ox, p.y as i32 + oy);
                    if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
                        continue;
                    }
                    let (x, y) = (x as usize, y as usize);
                    let di = y * self.w + x;
                    if overlay || p.z <= self.depth[di] + 0.002 {
                        self.put(x, y, c, alpha);
                    }
                }
            }
        }
    }
}

const KEY: Vec3 = Vec3::new(0.45, 0.75, 0.55);
const FILL: Vec3 = Vec3::new(-0.7, 0.1, 0.4);

/// Render `scene` from `cam` into `canvas`.
pub fn render(scene: &Scene, cam: &Camera, style: &Style, canvas: &mut Canvas) {
    #[cfg(target_os = "macos")]
    if metal::draw(scene, cam, style, canvas) {
        return;
    }
    canvas.clear(style);
    let (w, h) = (canvas.w as f32, canvas.h as f32);
    let vp = cam.view_proj(w / h);
    let to_screen = |p: Vec3| -> Option<Vec3> {
        let c: Vec4 = vp * p.extend(1.0);
        if c.w <= 1e-4 {
            return None;
        }
        let n = c.truncate() / c.w;
        Some(Vec3::new((n.x * 0.5 + 0.5) * w, (1.0 - (n.y * 0.5 + 0.5)) * h, n.z))
    };
    let key = KEY.normalize();
    let fill = FILL.normalize();
    let view_dir = (cam.target - cam.eye).normalize();
    let ortho = matches!(cam.proj, Projection::Ortho { .. });

    if style.grid {
        // Grid on the plane through the target, facing the camera.
        let right = view_dir.cross(cam.up).normalize();
        let up = right.cross(view_dir).normalize();
        let step = 0.1f32;
        let n = 40;
        let base = cam.target - view_dir * 3.0;
        for i in -n..=n {
            let major = i % 5 == 0;
            let axis = i == 0;
            let c = if axis { [0.55, 0.22, 0.22] } else if major { [0.30, 0.31, 0.34] } else { [0.21, 0.22, 0.24] };
            let o = i as f32 * step;
            for (a, b) in [
                (base + right * o - up * (n as f32 * step), base + right * o + up * (n as f32 * step)),
                (base + up * o - right * (n as f32 * step), base + up * o + right * (n as f32 * step)),
            ] {
                if let (Some(sa), Some(sb)) = (to_screen(a), to_screen(b)) {
                    canvas.line_px(sa, sb, c, style.px_scale, true, 1.0);
                }
            }
        }
    }

    if let Some(body) = &scene.body {
        for ids in body.indices.list.chunks_exact(3) {
            let tri: [_; 3] = std::array::from_fn(|i| body.vertices[ids[i] as usize]);
            let pos = |i: usize| to_screen(Vec4::from(tri[i][0]).truncate());
            let (Some(a), Some(b), Some(c)) = (pos(0), pos(1), pos(2)) else { continue };
            let normal = Vec4::from(tri[0][1]).truncate();
            let light = 0.33 + 0.72 * normal.dot(key).abs();
            let mut base = Vec4::from(tri[0][2]).truncate();
            if tri[0][1][3] == -2. || tri[0][1][3].ceil() == -7. {
                // Flat CPU preview samples the middle of the guard hair.
                base *= Vec4::from(body.groom[8]).truncate();
            }
            let color = (base.powf(0.5) * light).to_array();
            let coverage = |w: f32| if w < 0. { (((-w - 1.) as u32) >> 16) as f32 / 255. } else { w };
            raster_tri::<false>(canvas, a, b, c, color, std::array::from_fn(|i| coverage(tri[i][0][3])));
        }
    }
    for t in &scene.tris {
        let (Some(a), Some(b), Some(c)) = (to_screen(t.p[0]), to_screen(t.p[1]), to_screen(t.p[2])) else { continue };
        let mut n = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]);
        if n.length_squared() < 1e-12 {
            continue;
        }
        n = n.normalize();
        let to_eye = if ortho { -view_dir } else { (cam.eye - t.p[0]).normalize() };
        if n.dot(to_eye) < 0.0 {
            n = -n;
        }
        let col = if style.shade {
            let l = 0.30 + 0.62 * n.dot(key).max(0.0) + 0.18 * n.dot(fill).max(0.0);
            let rim = (1.0 - n.dot(to_eye).max(0.0)).powi(3) * 0.18;
            [t.c[0] * l + rim, t.c[1] * l + rim, t.c[2] * l + rim]
        } else {
            [0.55, 0.57, 0.6]
        };
        if scene.body.is_none() {
            raster_tri::<true>(canvas, a, b, c, col, [1.; 3]);
        } else {
            raster_tri::<false>(canvas, a, b, c, col, [1.; 3]);
        }
    }

    if style.wire > 0.0 {
        for t in &scene.tris {
            let (Some(a), Some(b), Some(c)) = (to_screen(t.p[0]), to_screen(t.p[1]), to_screen(t.p[2])) else { continue };
            for (p, q) in [(a, b), (b, c), (c, a)] {
                canvas.line_px(p, q, style.wire_color, style.px_scale * 0.9, false, style.wire);
            }
        }
    }

    for s in &scene.segs {
        if let (Some(a), Some(b)) = (to_screen(s.a), to_screen(s.b)) {
            canvas.line_px(a, b, s.c, s.w * style.px_scale, s.overlay, 1.0);
        }
    }
}

fn raster_tri<const SPANS: bool>(cv: &mut Canvas, a: Vec3, b: Vec3, c: Vec3, col: Rgb, coverage: [f32; 3]) {
    let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if area.abs() < 1e-8 {
        return;
    }
    let minx = a.x.min(b.x).min(c.x).floor().max(0.0) as i32;
    let maxx = a.x.max(b.x).max(c.x).ceil().min(cv.w as f32 - 1.0) as i32;
    let miny = a.y.min(b.y).min(c.y).floor().max(0.0) as i32;
    let maxy = a.y.max(b.y).max(c.y).ceil().min(cv.h as f32 - 1.0) as i32;
    if minx > maxx || miny > maxy {
        return;
    }
    let px = [to8(col[0]), to8(col[1]), to8(col[2]), 255];
    let inv = 1.0 / area;
    // Long diagonal facets (especially the forearms) cover very little of their
    // bounding box. Walk only the span between the two edges crossing this row.
    // Round outwards with a pixel to spare; the original barycentric tests still
    // decide coverage. Keep the box for tiny triangles and nearly horizontal edges.
    let mut corners = [a, b, c];
    let spans = SPANS && maxx - minx > 16;
    if spans {
        corners.sort_by(|p, q| p.y.total_cmp(&q.y));
    }
    let [top, mid, bottom] = corners;
    let edge = |p: Vec3, q: Vec3| {
        let slope = (q.x - p.x) / (q.y - p.y);
        move |y: f32| p.x + (y - p.y) * slope
    };
    let long = edge(top, bottom);
    let upper = edge(top, mid);
    let lower = edge(mid, bottom);
    for y in miny..=maxy {
        let fy = y as f32 + 0.5;
        let (left, right) = if spans && fy > top.y && fy < bottom.y && (fy - mid.y).abs() > 0.01 {
            let u = long(fy);
            let v = if fy < mid.y { upper(fy) } else { lower(fy) };
            (minx.max((u.min(v) - 1.) as i32), maxx.min((u.max(v) + 1.) as i32))
        } else {
            (minx, maxx)
        };
        for x in left..=right {
            let fx = x as f32 + 0.5;
            let w0 = ((b.x - fx) * (c.y - fy) - (b.y - fy) * (c.x - fx)) * inv;
            let w1 = ((c.x - fx) * (a.y - fy) - (c.y - fy) * (a.x - fx)) * inv;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            if coverage[0] * w0 + coverage[1] * w1 + coverage[2] * w2 < 0.5 { continue; }
            let z = a.z * w0 + b.z * w1 + c.z * w2;
            let di = y as usize * cv.w + x as usize;
            if z < cv.depth[di] {
                cv.depth[di] = z;
                cv.rgba[di * 4..di * 4 + 4].copy_from_slice(&px);
            }
        }
    }
}

#[test]
fn diagonal_spans_match_box_coverage_and_depth() {
    for mid in [-10., 0.5, 12., 31.5, 31.501, 41.] {
        let a = Vec3::new(-5., 0.5, 0.1);
        let b = Vec3::new(53., 31.5, 0.2);
        let c = Vec3::new(28., mid, 0.7);
        for (p, q) in [(a, b), (b, a)] {
            let mut reference = Canvas::new(48, 32);
            let mut spans = Canvas::new(48, 32);
            raster_tri::<false>(&mut reference, p, q, c, [1.; 3], [1.; 3]);
            raster_tri::<true>(&mut spans, p, q, c, [1.; 3], [1.; 3]);
            assert_eq!(reference.rgba, spans.rgba);
            assert_eq!(reference.depth, spans.depth);
        }
    }
}

/// Write RGBA to a PNG file.
pub fn write_png(path: &std::path::Path, w: usize, h: usize, rgba: &[u8]) -> anyhow::Result<()> {
    let f = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}
