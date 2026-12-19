//! Viewport cameras, styles and scene building, shared by the editor and headless renders.

use crate::session::{Session, ViewCam, ViewKind};
use ratcam_avatar::{Vec3, fits, mesh::Scene, raster, rat};

pub fn camera(v: &ViewCam) -> raster::Camera {
    let target = Vec3::new(0.0, -0.25, 0.0);
    match v.kind {
        ViewKind::Persp => raster::Camera::orbit(target + Vec3::new(v.pan[0], v.pan[1], 0.0), v.yaw, v.pitch, v.dist, 30.0),
        ViewKind::Front => raster::Camera::ortho(Vec3::Z, Vec3::Y, Vec3::new(v.pan[0], v.pan[1], 0.0), v.half_h),
        ViewKind::Side => raster::Camera::ortho(Vec3::X, Vec3::Y, Vec3::new(0.0, -0.2 + v.pan[1], 0.15 - v.pan[0]), v.half_h),
        ViewKind::Top => raster::Camera::ortho(Vec3::Y, Vec3::new(0.0, 0.0, -1.0), Vec3::new(v.pan[0], 0.0, 0.05 - v.pan[1]), v.half_h),
    }
}

pub fn style(s: &Session, k: ViewKind, px_scale: f32) -> raster::Style {
    let base = raster::Style { px_scale, ..Default::default() };
    let wire = s.display.wire;
    match k {
        ViewKind::Persp => raster::Style { bg_top: [0.20, 0.21, 0.23], bg_bottom: [0.07, 0.075, 0.085], ..base },
        ViewKind::Front => raster::Style { grid: true, wire: if wire { 0.32 } else { 0.0 }, bg_top: [0.13, 0.135, 0.15], bg_bottom: [0.11, 0.115, 0.125], ..base },
        ViewKind::Side | ViewKind::Top => raster::Style { grid: true, wire: if wire { 0.12 } else { 0.0 }, bg_top: [0.13, 0.135, 0.15], bg_bottom: [0.11, 0.115, 0.125], ..base },
    }
}

/// Build the rat plus worn fits at the session's current time.
pub fn build_scene(s: &Session, ov: rat::Overlays) -> (Scene, rat::Sockets) {
    let pose = s.model.rig.pose(s.time);
    let mut scene = Scene::default();
    let sockets = rat::build_rat(&pose, &rat::Coat::default(), ov, &mut scene);
    fits::build_fits(&s.lib, &s.model.wardrobe, &sockets, &mut scene);
    (scene, sockets)
}

/// Render the four views (in parallel) at `px_scale` device pixels per point.
/// Returns (width, height, rgba) per view, in `Session::views` order.
pub fn render_views(s: &Session, px_scale: f32) -> Vec<(usize, usize, Vec<u8>)> {
    let g = s.display.gizmos;
    let (plain, _) = build_scene(s, rat::Overlays { gaze_rays: g, ..Default::default() });
    let (rigged, _) = build_scene(s, rat::Overlays { gaze_rays: g, sockets: g, joints: g });
    let jobs: Vec<_> = s
        .views
        .iter()
        .map(|v| {
            let w = (v.size[0] * px_scale) as usize;
            let h = (v.size[1] * px_scale) as usize;
            (camera(v), style(s, v.kind, px_scale), w.max(1), h.max(1), v.kind == ViewKind::Persp)
        })
        .collect();
    std::thread::scope(|sc| {
        let hs: Vec<_> = jobs
            .iter()
            .map(|(cam, st, w, h, persp)| {
                let scene = if *persp { &plain } else { &rigged };
                sc.spawn(move || {
                    let mut cv = raster::Canvas::new(*w, *h);
                    raster::render(scene, cam, st, &mut cv);
                    (*w, *h, cv.rgba)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().expect("viewport render")).collect()
    })
}

/// One view, or all four tiled 2×2 (`quad`), as RGBA.
pub fn render_image(s: &Session, view: Option<ViewKind>, width: usize, height: usize) -> (usize, usize, Vec<u8>) {
    let mut tmp = s.clone_for_render();
    match view {
        Some(k) => {
            let i = tmp.views.iter().position(|v| v.kind == k).unwrap_or(0);
            let v = tmp.views[i];
            tmp.views = vec![ViewCam { size: [width as f32, height as f32], ..v }];
            let mut out = render_views(&tmp, 1.0);
            out.remove(0)
        }
        None => {
            let (hw, hh) = (width / 2, height / 2);
            for v in tmp.views.iter_mut() {
                v.size = [hw as f32, hh as f32];
            }
            let tiles = render_views(&tmp, 1.0);
            let (w, h) = (hw * 2, hh * 2);
            let mut rgba = vec![0u8; w * h * 4];
            for (i, (tw, th, t)) in tiles.iter().enumerate() {
                let (ox, oy) = ((i % 2) * hw, (i / 2) * hh);
                for y in 0..*th {
                    let src = &t[y * tw * 4..(y + 1) * tw * 4];
                    let d = ((oy + y) * w + ox) * 4;
                    rgba[d..d + tw * 4].copy_from_slice(src);
                }
            }
            (w, h, rgba)
        }
    }
}
