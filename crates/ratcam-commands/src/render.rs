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

pub(crate) fn body(s: &Session, pose: &ratcam_avatar::rig::Pose, ov: rat::Overlays, scene: &mut Scene) -> rat::Sockets {
    if let Some(avatar) = &s.avatar {
        let sockets = avatar.pose_lit(s.model.preset.as_deref(), pose, s.mouth(), Some(program_camera().eye), s.motion.as_ref(), s.live.fibre_light, s.live.soft_mouth,
            s.live.room_light && s.live.photo_camera && s.live.bg_top != s.live.bg_bottom, s.live.face_fill, scene);
        if ov.sockets { draw_sockets(scene, &sockets); }
        sockets
    } else {
        let holding = s.model.wardrobe.worn.iter().any(|w| s.lib.items.get(&w.item).is_some_and(|item| item.socket == rat::Socket::PropR));
        let guard = pose.jaw_deg.max(s.arm_jaw_deg);
        rat::build_rat_guarded(pose, &s.model.coat, ov, scene, holding, guard)
    }
}

fn draw_sockets(scene: &mut Scene, sockets: &rat::Sockets) {
    for (_, xf) in &sockets.0 {
        for (axis,color) in [(Vec3::X,[1.,0.3,0.1]),(Vec3::Y,[0.2,1.,0.3]),(Vec3::Z,[0.35,0.7,1.])] {
            scene.line(xf, &[Vec3::ZERO, axis*0.13], color, 1.2, true);
        }
    }
}

fn program_scene(s: &Session, sockets: &rat::Sockets, scene: &Scene) -> Scene {
    // The call camera is uncrowned. Keep the hand prop and all non-head fits.
    let mut wardrobe = s.model.wardrobe.clone();
    wardrobe.worn.retain(|w| !s.lib.items.get(&w.item).is_some_and(|i| i.socket == rat::Socket::HeadTop));
    let mut clean = Scene { body: scene.body.clone(), ..Default::default() };
    fits::build_fits(&s.lib, &wardrobe, sockets, &mut clean);
    clean
}

/// Build the rat plus worn fits at the session's current time.
pub fn build_scene(s: &Session, ov: rat::Overlays) -> (Scene, rat::Sockets) {
    let pose = s.model.rig.pose(s.time);
    let mut scene = Scene::default();
    let sockets = body(s, &pose, ov, &mut scene);
    fits::build_fits(&s.lib, &s.model.wardrobe, &sockets, &mut scene);
    (scene, sockets)
}

/// Render the four views (in parallel) at `px_scale` device pixels per point.
/// Returns (width, height, rgba) per view, in `Session::views` order.
pub fn render_views(s: &Session, px_scale: f32) -> Vec<(usize, usize, Vec<u8>)> {
    workspace(s, px_scale, false).0
}

pub type Image = (usize, usize, Vec<u8>);

/// With the live tile enabled, tick and skin once for all five cameras. The
/// readbacks use the same immutable pose even if a new control event arrives.
pub fn workspace(s: &Session, px_scale: f32, program: bool) -> (Vec<Image>, usize) {
    let g = s.display.gizmos;
    let (plain, sockets) = build_scene(s, rat::Overlays { gaze_rays: g, ..Default::default() });
    let rigged = if s.avatar.is_some() {
        let mut scene = plain.clone();
        if g { draw_sockets(&mut scene, &sockets); }
        scene
    } else {
        build_scene(s, rat::Overlays { gaze_rays: g, sockets: g, joints: g }).0
    };
    let tile = (program && s.avatar.is_some()).then(|| program_scene(s, &sockets, &plain));
    let jobs: Vec<_> = s
        .views
        .iter()
        .map(|v| {
            let w = (v.size[0] * px_scale) as usize;
            let h = (v.size[1] * px_scale) as usize;
            let mut cam = camera(v);
            if s.avatar.is_some() {
                if let raster::Projection::Ortho { ref mut half_h } = cam.proj {
                    *half_h *= 1.7;
                    if v.kind != ViewKind::Top { cam.eye.y -= 0.65; cam.target.y -= 0.65; }
                } else {
                    cam.eye.y -= 0.5;
                    cam.target.y -= 0.5;
                    cam.eye = cam.target + (cam.eye - cam.target) * 1.23;
                }
            }
            (cam, style(s, v.kind, px_scale), w.max(1), h.max(1), v.kind == ViewKind::Persp)
        })
        .collect();
    let views = std::thread::scope(|sc| {
        let mut hs: Vec<_> = jobs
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
        if let Some(tile) = &tile {
            hs.push(sc.spawn(move || {
                let (cam, style, _) = shot_setup(s, "webcam", px_scale);
                let mut cv = raster::Canvas::new(512, 288);
                raster::render(tile, &cam, &style, &mut cv);
                (cv.w, cv.h, cv.rgba)
            }));
        }
        hs.into_iter().map(|h| h.join().expect("viewport render")).collect()
    });
    (views, plain.triangles())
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

/// One shot of the fixed eval suite (the panels of the concept rig sheet). Each shot is a
/// camera, a style, overlays and optionally an expression applied to a copy of the session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub id: &'static str,
    pub label: &'static str,
    /// Expression preset applied before rendering (`None` keeps the session's).
    pub preset: Option<&'static str>,
    /// Point the eyes at this shot's camera.
    pub eye_contact: bool,
}

pub const SUITE: [Shot; 17] = [
    Shot { id: "beauty", label: "PERSPECTIVE BEAUTY", preset: None, eye_contact: true },
    Shot { id: "front", label: "FRONT ORTHO [WIRE + RIG]", preset: None, eye_contact: false },
    Shot { id: "side", label: "SIDE ORTHO [PROFILE]", preset: None, eye_contact: false },
    Shot { id: "top", label: "TOP VIEW [CRANIAL]", preset: None, eye_contact: false },
    Shot { id: "topology", label: "TOPOLOGY WIREFRAME", preset: None, eye_contact: false },
    Shot { id: "groom", label: "STRAND FUR GROOM GUIDES", preset: None, eye_contact: false },
    Shot { id: "whisker", label: "WHISKER STRAND RIG", preset: None, eye_contact: false },
    Shot { id: "eye", label: "EYE RIG: CORNEA | IRIS | WET LINE", preset: None, eye_contact: true },
    Shot { id: "ear_jaw", label: "EAR & JAW RIG", preset: None, eye_contact: false },
    Shot { id: "webcam", label: "LIVE WEBCAM PREVIEW", preset: Some("eye-contact"), eye_contact: true },
    Shot { id: "expr_neutral", label: "NEUTRAL", preset: Some("neutral"), eye_contact: true },
    Shot { id: "expr_eye_contact", label: "EYE CONTACT", preset: Some("eye-contact"), eye_contact: true },
    Shot { id: "expr_thinking", label: "THINKING (LOOK-AWAY)", preset: Some("thinking"), eye_contact: false },
    Shot { id: "expr_happy_bruxing", label: "HAPPY BRUXING", preset: Some("happy-bruxing"), eye_contact: true },
    Shot { id: "expr_curious_whisking", label: "CURIOUS WHISKING", preset: Some("curious-whisking"), eye_contact: false },
    Shot { id: "expr_ears_back_annoyed", label: "EARS-BACK ANNOYED", preset: Some("ears-back-annoyed"), eye_contact: true },
    Shot { id: "expr_smug_crown_adjust", label: "SMUG CROWN ADJUST", preset: Some("smug-crown-adjust"), eye_contact: false },
];

pub fn shot(id: &str) -> Option<Shot> {
    SUITE.iter().copied().find(|s| s.id == id)
}

fn program_camera() -> raster::Camera {
    raster::Camera::orbit(Vec3::new(-0.23, -0.155, 0.26), 0., 2., 5.6, 16.)
}

/// The camera, style and overlays for a suite shot. `aspect` is width / height.
pub(crate) fn shot_setup(s: &Session, id: &str, px_scale: f32) -> (raster::Camera, raster::Style, rat::Overlays) {
    use raster::Camera;
    let persp = raster::Style { px_scale, bg_top: [0.20, 0.21, 0.23], bg_bottom: [0.07, 0.075, 0.085], ..Default::default() };
    let ortho = style(s, ViewKind::Front, px_scale);
    let head = Vec3::new(0.0, 0.05, 0.25);
    let none = rat::Overlays::default();
    let all = rat::Overlays { gaze_rays: true, sockets: true, joints: true };
    match id {
        "beauty" if s.avatar.is_some() => (Camera::orbit(Vec3::new(0.,-0.73,0.),20.,6.,7.6,30.),persp,none),
        // Leave room on camera left for the raised plug even in the narrower
        // rig sheet. Keep the eye line one third down in both program crops.
        "webcam" if s.avatar.is_some() => (
            program_camera(),
            raster::Style { daylight: true, bg_top: [0.55, 0.52, 0.48], bg_bottom: [0.30, 0.28, 0.26], ..persp },
            none,
        ),
        "front" | "side" if s.avatar.is_some() => (Camera::ortho(if id == "front" {Vec3::Z} else {Vec3::X},Vec3::Y,Vec3::new(0.,-0.78,0.),1.94),raster::Style {wire:0.14,..ortho},all),
        "top" if s.avatar.is_some() => (Camera::ortho(Vec3::Y,-Vec3::Z,Vec3::new(0.,0.,-0.2),1.72),raster::Style {wire:0.10,..ortho},none),
        "eye" if s.avatar.is_some() => (Camera::orbit(Vec3::new(0.356,0.064,0.38),30.,4.,1.09,30.),persp,none),
        "ear_jaw" if s.avatar.is_some() => (Camera::orbit(Vec3::new(0.3,-0.04,0.15),64.,6.,3.2,30.),raster::Style {wire:0.10,..ortho},all),
        _ if s.avatar.is_some() && id.starts_with("expr_") => (Camera::orbit(Vec3::new(0.,0.07,0.27),12.,5.,3.65,30.),persp,none),
        "beauty" => (Camera::orbit(Vec3::new(0.0, -0.55, 0.0), 24.0, 8.0, 5.0, 30.0), persp, none),
        "front" => (Camera::ortho(Vec3::Z, Vec3::Y, Vec3::new(0.0, -0.15, 0.0), 0.95), raster::Style { wire: 0.32, ..ortho }, all),
        "side" => (Camera::ortho(Vec3::X, Vec3::Y, Vec3::new(0.0, -0.15, 0.1), 0.95), raster::Style { wire: 0.2, ..ortho }, all),
        "top" => (Camera::ortho(Vec3::Y, Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 0.05), 1.0), raster::Style { wire: 0.15, ..ortho }, none),
        "topology" => (
            Camera::orbit(head, 38.0, 12.0, 2.6, 30.0),
            raster::Style { wire: 0.9, wire_color: [0.15, 0.15, 0.16], bg_top: [0.82, 0.83, 0.85], bg_bottom: [0.70, 0.71, 0.73], shade: true, ..persp },
            none,
        ),
        "groom" => (Camera::orbit(head, 42.0, 10.0, 2.6, 30.0), persp, none),
        "whisker" => (Camera::orbit(Vec3::new(0.25, -0.15, 0.65), 62.0, 8.0, 1.9, 30.0), raster::Style { wire: 0.0, ..ortho }, none),
        "eye" => (Camera::orbit(Vec3::new(0.235, 0.10, 0.40), 36.0, 4.0, 0.7, 30.0), persp, all),
        "ear_jaw" => (Camera::orbit(Vec3::new(0.3, 0.05, 0.1), 62.0, 10.0, 2.0, 30.0), raster::Style { wire: 0.25, ..ortho }, all),
        "webcam" => (Camera::orbit(Vec3::new(0.0, -0.2, 0.1), 8.0, 4.0, 4.2, 30.0), raster::Style { bg_top: [0.55, 0.52, 0.48], bg_bottom: [0.30, 0.28, 0.26], ..persp }, none),
        _ => (Camera::orbit(Vec3::new(0.0, 0.08, 0.2), 14.0, 6.0, 2.5, 30.0), persp, none),
    }
}

/// Render one suite shot from a copy of `s`. Returns (w, h, rgba) at `w`×`h` pixels.
pub fn render_shot(s: &Session, sh: Shot, w: usize, h: usize, px_scale: f32) -> (usize, usize, Vec<u8>) {
    let mut tmp = s.clone_for_render();
    tmp.display.playing = false;
    if let Some(p) = sh.preset {
        let _ = tmp.call(crate::Source::Batch, "expression.apply", serde_json::json!({"preset": p}), &Default::default());
    }
    let (cam, st, ov) = shot_setup(&tmp, sh.id, px_scale);
    if sh.eye_contact {
        let e = cam.eye;
        let _ = tmp.call(crate::Source::Batch, "gaze.target", serde_json::json!({"point": [e.x, e.y, e.z]}), &Default::default());
    }
    let (mut scene, sockets) = build_scene(&tmp, ov);
    if tmp.avatar.is_some() && sh.id == "webcam" { scene = program_scene(&tmp, &sockets, &scene); }
    let mut cv = raster::Canvas::new(w.max(1), h.max(1));
    raster::render(&scene, &cam, &st, &mut cv);
    (cv.w, cv.h, cv.rgba)
}
