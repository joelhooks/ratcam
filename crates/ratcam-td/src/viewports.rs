//! Viewport rendering: build the rig scene once per frame, rasterize four views in
//! parallel, and hand the RGBA to Rune `Pixels`.

use crate::{Kind, State, View};
use ratcam_avatar::{Vec3, fits, mesh::Scene, raster, rat};

pub const PX_SCALE: f32 = 2.0;

pub fn camera(v: &View) -> raster::Camera {
    let target = Vec3::new(0.0, -0.25, 0.0);
    match v.kind {
        Kind::Persp => raster::Camera::orbit(target + Vec3::new(v.pan.0, v.pan.1, 0.0), v.yaw, v.pitch, v.dist, 30.0),
        Kind::Front => raster::Camera::ortho(Vec3::Z, Vec3::Y, Vec3::new(v.pan.0, 0.0 + v.pan.1, 0.0), v.half_h),
        Kind::Side => raster::Camera::ortho(Vec3::X, Vec3::Y, Vec3::new(0.0, -0.2 + v.pan.1, 0.15 - v.pan.0), v.half_h),
        Kind::Top => raster::Camera::ortho(Vec3::Y, Vec3::new(0.0, 0.0, -1.0), Vec3::new(v.pan.0, 0.0, 0.05 - v.pan.1), v.half_h),
    }
}

fn style(s: &State, k: Kind) -> raster::Style {
    let base = raster::Style { px_scale: PX_SCALE, ..Default::default() };
    match k {
        Kind::Persp => raster::Style { bg_top: [0.20, 0.21, 0.23], bg_bottom: [0.07, 0.075, 0.085], ..base },
        Kind::Front => raster::Style { grid: true, wire: if s.wire { 0.32 } else { 0.0 }, bg_top: [0.13, 0.135, 0.15], bg_bottom: [0.11, 0.115, 0.125], ..base },
        Kind::Side | Kind::Top => raster::Style { grid: true, wire: if s.wire { 0.12 } else { 0.0 }, bg_top: [0.13, 0.135, 0.15], bg_bottom: [0.11, 0.115, 0.125], ..base },
    }
}

pub fn build_scene(s: &State, ov: rat::Overlays) -> Scene {
    let pose = s.rig.pose(s.time);
    let mut scene = Scene::default();
    let sockets = rat::build_rat(&pose, &rat::Coat::default(), ov, &mut scene);
    fits::build_fits(&s.lib, &s.wardrobe, &sockets, &mut scene);
    scene
}

pub fn render_all(s: &mut State) {
    let start = std::time::Instant::now();
    let plain = build_scene(s, rat::Overlays { gaze_rays: s.gizmos, ..Default::default() });
    let rigged = build_scene(s, rat::Overlays { gaze_rays: s.gizmos, sockets: s.gizmos, joints: s.gizmos });
    let jobs: Vec<(usize, raster::Camera, raster::Style, usize, usize, bool)> = s
        .views
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let w = (v.size.0 * PX_SCALE) as usize;
            let h = (v.size.1 * PX_SCALE) as usize;
            (i, camera(v), style(s, v.kind), w, h, v.kind == Kind::Persp)
        })
        .collect();
    let mut out: Vec<(usize, usize, usize, Vec<u8>)> = Vec::new();
    std::thread::scope(|sc| {
        let hs: Vec<_> = jobs
            .iter()
            .map(|(i, cam, st, w, h, persp)| {
                let scene = if *persp { &plain } else { &rigged };
                sc.spawn(move || {
                    let mut cv = raster::Canvas::new(*w, *h);
                    raster::render(scene, cam, st, &mut cv);
                    (*i, *w, *h, cv.rgba)
                })
            })
            .collect();
        for h in hs {
            out.push(h.join().expect("viewport render"));
        }
    });
    let mut px = 0usize;
    for (i, w, h, rgba) in out {
        px += w * h;
        s.px[i].set(w as u32, h as u32, rgba);
    }
    s.hud.render_ms = start.elapsed().as_secs_f64() * 1000.0;
    s.hud.tris = plain.tris.len();
    s.hud.megapixels = px as f64 / 1e6;
}
