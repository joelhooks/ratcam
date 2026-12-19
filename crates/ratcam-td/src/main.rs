//! ratcam-td: the technical-director editor for the ShitRat avatar rig.
//!
//! Four viewports (perspective, front, side, top) render the procedural rat on the CPU
//! (`ratcam_avatar::raster`) into Rune `Pixels`, which Rune draws as images. Every control
//! edits one `RigParams`; the wardrobe edits a `fits::Wardrobe` over the RON fits library.
//!
//! Headless proofs: `ratcam-td --snap out.png --scene throne --size 1440x900 --scale 2`.

#![forbid(unsafe_code)]

mod ui;
mod viewports;

use ratcam_avatar::{RigParams, emotion, fits};
use rune::{AppSpec, Pixels, Tx};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub static WINDOWED: AtomicBool = AtomicBool::new(false);

pub const WIN: (f32, f32) = (1440.0, 900.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Persp,
    Front,
    Side,
    Top,
}

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub kind: Kind,
    pub size: (f32, f32),
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub pan: (f32, f32),
    pub half_h: f32,
}

impl View {
    pub fn new(kind: Kind, size: (f32, f32)) -> View {
        let (dist, half_h) = match kind {
            Kind::Persp => (6.2, 1.0),
            Kind::Top => (0.0, 1.05),
            _ => (0.0, 1.15),
        };
        View { kind, size, yaw: 28.0, pitch: 10.0, dist, pan: (0.0, 0.0), half_h }
    }
    pub fn title(&self) -> &'static str {
        match self.kind {
            Kind::Persp => "PERSPECTIVE (LIT)",
            Kind::Front => "FRONT ORTHO (WIRE)",
            Kind::Side => "SIDE ORTHO (RIG)",
            Kind::Top => "TOP ORTHO",
        }
    }
}

pub struct Hud {
    pub fps: f64,
    pub frame_ms: f64,
    pub render_ms: f64,
    pub tris: usize,
    pub megapixels: f64,
}

pub struct State {
    pub rig: RigParams,
    pub time: f64,
    pub last_t: f64,
    pub live: bool,
    pub wire: bool,
    pub gizmos: bool,
    pub lib: fits::Library,
    pub lib_dir: Option<PathBuf>,
    pub wardrobe: fits::Wardrobe,
    pub views: [View; 4],
    pub px: [Pixels; 4],
    pub va: (f32, f32),
    pub preset: Option<usize>,
    pub status: String,
    pub hud: Hud,
    pub frame_acc: (u32, f64),
    pub hud_at: f64,
    pub drag0: (f32, f32, f32, f32),
    pub seed: u64,
    pub saved: u32,
}

fn find_fits_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("RATCAM_FITS") {
        return Some(PathBuf::from(d));
    }
    let mut cands = vec![PathBuf::from("fits")];
    if let Ok(exe) = std::env::current_exe() {
        for a in exe.ancestors().skip(1).take(6) {
            cands.push(a.join("fits"));
            cands.push(a.join("Resources/fits"));
        }
    }
    cands.into_iter().find(|p| p.join("items").is_dir())
}

fn init() -> State {
    let lib_dir = find_fits_dir();
    let lib = fits::Library::load(lib_dir.as_deref());
    let mut wardrobe = fits::Wardrobe::default();
    let _ = wardrobe.equip(&lib, "crown.circuit", 0);
    let status = if lib.errors.is_empty() {
        format!("{} items, {} outfits from {}", lib.items.len(), lib.outfits.len(), lib_dir.as_ref().map(|p| p.display().to_string()).unwrap_or("built-ins".into()))
    } else {
        format!("fit errors: {}", lib.errors.join("; "))
    };
    let mut s = State {
        rig: RigParams::default(),
        time: 0.6,
        last_t: 0.0,
        live: true,
        wire: true,
        gizmos: true,
        lib,
        lib_dir,
        wardrobe,
        views: ui::view_layout(),
        px: std::array::from_fn(|_| Pixels::new()),
        va: (0.0, 0.0),
        preset: Some(0),
        status,
        hud: Hud { fps: 0.0, frame_ms: 0.0, render_ms: 0.0, tris: 0, megapixels: 0.0 },
        frame_acc: (0, 0.0),
        hud_at: 0.0,
        drag0: (0.0, 0.0, 0.0, 0.0),
        seed: 7,
        saved: 0,
    };
    viewports::render_all(&mut s);
    s
}

fn poll(s: &mut State, t: f64, _tx: &mut Tx) -> bool {
    let dt = (t - s.last_t).max(0.0);
    s.last_t = t;
    if s.live && dt > 0.0 {
        s.time += dt.min(0.1);
        viewports::render_all(s);
        s.frame_acc.0 += 1;
        s.frame_acc.1 += dt;
    }
    if t - s.hud_at > 0.33 && s.frame_acc.0 > 0 {
        s.hud.fps = s.frame_acc.0 as f64 / s.frame_acc.1.max(1e-6);
        s.hud.frame_ms = 1000.0 * s.frame_acc.1 / s.frame_acc.0 as f64;
        s.frame_acc = (0, 0.0);
        s.hud_at = t;
        return true;
    }
    false
}

fn setup(_s: &mut State, wake: rune::Waker) {
    if !WINDOWED.load(Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_micros(16_000));
            wake();
        }
    });
}

// Headless scenes: outfits and expressions for proofs.
fn scene_outfit(s: &mut State, name: &str) {
    if let Some(o) = s.lib.outfit(name).cloned() {
        s.wardrobe.locked.clear();
        let errs = s.wardrobe.wear_outfit(&s.lib, &o);
        s.status = if errs.is_empty() { format!("wearing {name}") } else { errs.join("; ") };
    }
    s.live = false;
    viewports::render_all(s);
}
fn scene_preset(s: &mut State, id: &str) {
    if let Some(i) = emotion::PRESETS.iter().position(|p| p.id == id) {
        ui::apply_preset(s, i);
    }
    s.live = false;
    viewports::render_all(s);
}

fn main() {
    WINDOWED.store(
        !std::env::args().any(|a| matches!(a.as_str(), "--snap" | "--trace" | "--tree" | "--frames" | "--strip" | "--first-pixels" | "--list-scenes" | "--script")),
        Ordering::Relaxed,
    );
    rune::run(AppSpec::<State> {
        scenes: &[
            ("default", |s| { s.live = false; viewports::render_all(s) }),
            ("throne", |s| scene_outfit(s, "Throne")),
            ("wizard", |s| scene_outfit(s, "Dark wizard")),
            ("dapper", |s| scene_outfit(s, "Dapper")),
            ("studio", |s| scene_outfit(s, "Studio")),
            ("happy-bruxing", |s| { scene_outfit(s, "Throne"); scene_preset(s, "happy-bruxing") }),
            ("ears-back-annoyed", |s| { scene_outfit(s, "Studio"); scene_preset(s, "ears-back-annoyed") }),
            ("curious-whisking", |s| scene_preset(s, "curious-whisking")),
            ("smug-crown-adjust", |s| { scene_outfit(s, "Throne"); scene_preset(s, "smug-crown-adjust") }),
        ],
        setup: Some(setup),
        poll: Some(poll),
        min_size: Some((1200.0, 780.0)),
        ..AppSpec::new("ratcam TD", WIN, init, ui::view)
    });
}
