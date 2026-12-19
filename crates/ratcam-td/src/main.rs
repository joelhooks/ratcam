//! ratcam-td: the technical-director editor for the ShitRat avatar rig.
//!
//! The editor is one client of the `ratcam-commands` catalogue. Every click and drag calls a
//! command on the session; agents call the same commands over the control socket
//! (`ratcam_commands::control`) and their calls show live here, in the agent-activity strip.
//!
//! Viewports render on Metal or CPU (`ratcam_avatar::raster`) into Rune `Pixels`.
//! Headless proofs: `ratcam-td --snap out.png --scene throne --size 1440x900 --scale 2`.
//! `RATCAM_BATCH=file.json` applies a command batch at start (used by `ratcam eval --editor-png`).

#![forbid(unsafe_code)]

mod sheet;
mod ui;

use ratcam_commands::control::{self, Request};
use ratcam_commands::session::find_fits_dir;
use ratcam_commands::{CallOpts, Session, Source, render};
use rune::{AppSpec, Pixels, Tx};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

pub static WINDOWED: AtomicBool = AtomicBool::new(false);
pub const WIN: (f32, f32) = (1440.0, 900.0);
pub const PX_SCALE: f32 = 2.0;

pub struct Hud {
    pub fps: f64,
    pub frame_ms: f64,
    pub render_ms: f64,
    pub tris: usize,
    pub megapixels: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Editor,
    /// The fixed eval-suite rig sheet (`sheet.rs`).
    Sheet,
}

pub struct State {
    pub layout: Layout,
    pub sheet: Vec<(ratcam_commands::render::Shot, Pixels)>,
    pub session: Session,
    pub px: [Pixels; 4],
    pub program: Pixels,
    browser: ui::Browser,
    pub query: rune::TextEdit,
    pub council: Option<Value>,
    pub hud: Hud,
    pub status: String,
    pub socket: String,
    pub frame_acc: (u32, f64),
    pub hud_at: f64,
    pub last_t: f64,
    pub drag0: [f32; 2],
    pub seed: u64,
    pub saved: u32,
    rx: mpsc::Receiver<Request>,
    tx: Option<mpsc::Sender<Request>>,
}

impl State {
    /// The UI's only way to change anything: call a command.
    pub fn act(&mut self, name: &str, params: Value, coalesce: Option<String>) -> Option<Value> {
        let r = self.session.call(Source::Ui, name, params, &CallOpts { coalesce });
        let out = match r {
            Ok(v) => {
                if let Some(removed) = v.get("removed").and_then(|r| r.as_array()).filter(|r| !r.is_empty()) {
                    self.status = format!("swapped out {}", removed.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "));
                } else if let Some(p) = v.get("path").and_then(|p| p.as_str()) {
                    self.status = format!("saved {p}");
                }
                Some(v)
            }
            Err(e) => {
                self.status = e.to_string();
                None
            }
        };
        self.render_if_dirty();
        out
    }

    pub fn render_if_dirty(&mut self) {
        if self.layout == Layout::Editor {
            self.browser.refresh(&self.session);
        }
        if !self.session.dirty {
            return;
        }
        self.session.dirty = false;
        let start = std::time::Instant::now();
        let (mut views, triangles) = render::workspace(&self.session, PX_SCALE, true);
        let program = (views.len() > self.session.views.len()).then(|| views.pop().unwrap());
        let mut px = 0;
        for (i, (w, h, rgba)) in views.into_iter().enumerate() {
            px += w * h;
            self.px[i].set(w as u32, h as u32, rgba);
        }
        // Clean camera feed: the current expression, not the suite's webcam preset.
        let (_, _, rgba) = program.unwrap_or_else(|| {
            let mut camera = render::shot("webcam").expect("webcam camera");
            camera.preset = None;
            camera.eye_contact = false;
            render::render_shot(&self.session, camera, 512, 288, PX_SCALE)
        });
        self.program.set(512, 288, rgba);
        self.hud.render_ms = start.elapsed().as_secs_f64() * 1000.0;
        self.hud.megapixels = px as f64 / 1e6;
        self.hud.tris = triangles;
    }
}

fn init() -> State {
    ratcam_commands::data::take_flag(&std::env::args().collect::<Vec<_>>());
    let mut session = Session::new(find_fits_dir());
    if WINDOWED.load(Ordering::Relaxed) && std::env::var_os("RATCAM_SPEECH_WAV").is_some() {
        session.time = 0.;
    }
    for (i, v) in ui::view_sizes().iter().enumerate() {
        session.views[i].size = *v;
    }
    let lib_note = format!("{} items  ·  {} outfits", session.lib.items.len(), session.lib.outfits.len());
    let (tx, rx) = mpsc::channel();
    let mut s = State {
        layout: Layout::Editor,
        sheet: Vec::new(),
        session,
        px: std::array::from_fn(|_| Pixels::new()),
        program: Pixels::new(),
        browser: ui::Browser::default(),
        query: rune::TextEdit::new(""),
        council: ui::last_round(),
        hud: Hud { fps: 0.0, frame_ms: 0.0, render_ms: 0.0, tris: 0, megapixels: 0.0 },
        status: lib_note,
        socket: "socket: off (headless)".into(),
        frame_acc: (0, 0.0),
        hud_at: 0.0,
        last_t: 0.0,
        drag0: [0.0; 2],
        seed: 7,
        saved: 0,
        rx,
        tx: Some(tx),
    };
    if let Some(path) = std::env::var_os("RATCAM_BATCH") {
        match std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            Some(v) => {
                let cmds = v.get("commands").cloned().unwrap_or(v);
                s.session.display.playing = false;
                s.act("batch", json!({"commands": cmds}), None);
            }
            None => s.status = format!("RATCAM_BATCH: can't read {}", std::path::Path::new(&path).display()),
        }
    }
    s.render_if_dirty();
    s
}

/// Headless camera throughput, not presentation FPS. Run with --ignored --nocapture.
#[test]
#[ignore]
fn measured_viewport_throughput() {
    let mut s = init();
    s.act("outfit.load", json!({"name":"Throne"}), None);
    s.act("expression.apply", json!({"preset":"eye-contact"}), None);
    s.act("gaze.target", json!({"view":"persp"}), None);
    if std::env::var_os("RATCAM_GLB").is_some() { assert!(s.session.model.character.is_some()); }
    s.session.display.playing = true;
    let mut times = vec![];
    for i in 0..200 {
        let start = std::time::Instant::now();
        s.session.tick(1.0/30.0);
        assert!(s.session.dirty);
        s.render_if_dirty();
        if i >= 20 { times.push(start.elapsed().as_secs_f64()*1000.); }
    }
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    eprintln!("TIMING 180 frames, mean={mean:.3} ms median={:.3} ms p95={:.3} ms fps={:.2}", times[89], times[170], 1000./mean);
}

/// Opt-in real-time capture of the same Pixels feed shown by the editor.
/// Never opens a camera or writes a default file. Pipe the resulting 512x288
/// RGBA at 30 Hz through a video encoder outside the editor.
#[test]
#[ignore]
fn capture_program() {
    use std::{io::Write, time::{Duration, Instant}};
    let path = std::env::var_os("RATCAM_PROGRAM_RGBA").expect("set a new capture path");
    let mut s = init();
    if std::env::var_os("RATCAM_GLB").is_some() { assert!(s.session.model.character.is_some()); }
    scene(&mut s, json!([
        {"command":"outfit.load","params":{"name":"Throne"}},
        {"command":"expression.apply","params":{"preset":"eye-contact"}}
    ]));
    s.session.display.playing = true;
    assert!(s.session.model.rig.auto_blink);
    s.session.time = 0.;
    let mut cues = Vec::with_capacity(300);
    let mut out = std::fs::File::create_new(path).unwrap();
    let mut misses = 0;
    let mut blink_frames = 0;
    let start = Instant::now();
    let mut last = start;
    for i in 0..300 {
        let due = start + Duration::from_secs_f64(i as f64 / 30.);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let now = Instant::now();
        s.session.tick((now - last).as_secs_f64());
        last = now;
        s.render_if_dirty();
        cues.push((s.session.time, s.session.mouth_weights()));
        let frame = s.program.rgba();
        assert_eq!(frame.len(),512*288*4);
        out.write_all(&frame).unwrap();
        if s.session.model.rig.pose(s.session.time).lid_close > 0.5 { blink_frames += 1; }
        if due.elapsed() > Duration::from_secs_f64(1./30.) { misses += 1; }
    }
    eprintln!("Program capture: 300 frames in {:.3}s, {misses} deadline misses, {blink_frames} blink frames", start.elapsed().as_secs_f64());
    assert!(blink_frames > 0);
    if let Some(path) = std::env::var_os("RATCAM_MOUTH_TRACE") {
        let mut log = std::fs::File::create_new(path).unwrap();
        for (time, cue) in &cues {
            writeln!(log, "{time:.6} {:.8} {}",
                     cue.jaw, cue.weights.map(|w| format!("{w:.8}")).join(" ")).unwrap();
        }
    }
    if std::env::var_os("RATCAM_SPEECH_WAV").is_some() {
        assert!(cues.iter().any(|(_, m)| m.jaw > 0.5 || m.weights.iter().any(|&w| w > 0.5)),
                "no audible speech");
    }
}

fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    let mut rebuild = false;
    while let Ok(req) = s.rx.try_recv() {
        if req.method == "window.capture" {
            capture(s, req, tx);
            continue;
        }
        let r = s.session.call(Source::Socket, &req.method, req.params, &CallOpts::default());
        let _ = req.reply.send(r);
        rebuild = true;
    }
    let dt = (t - s.last_t).max(0.0);
    s.last_t = t;
    if s.session.display.playing && dt > 0.0 {
        let had_perf = s.session.playback.is_some();
        s.session.tick(dt);
        rebuild |= had_perf;
        s.frame_acc.0 += 1;
        s.frame_acc.1 += dt;
    }
    s.render_if_dirty();
    if t - s.hud_at > 0.33 && s.frame_acc.0 > 0 {
        s.hud.fps = s.frame_acc.0 as f64 / s.frame_acc.1.max(1e-6);
        s.hud.frame_ms = 1000.0 * s.frame_acc.1 / s.frame_acc.0 as f64;
        s.frame_acc = (0, 0.0);
        s.hud_at = t;
        rebuild = true;
    }
    rebuild
}

/// `window.capture`: validate through the catalogue's schema, then read back the next
/// presented frame and write it as PNG.
fn capture(s: &mut State, req: Request, tx: &mut Tx) {
    let p: ratcam_commands::catalogue::WindowCaptureParams = match serde_json::from_value(req.params.clone()) {
        Ok(p) => p,
        Err(e) => {
            let _ = req.reply.send(Err(ratcam_commands::CmdError::new("invalid_params", e.to_string())));
            return;
        }
    };
    s.status = format!("capturing window → {}", p.path);
    let reply = req.reply;
    let path = p.path.clone();
    let done = move |_s: &mut State, res: Result<rune::FramePixels, rune::CaptureError>, _tx: &mut Tx| {
        let out = match res {
            Ok(fp) => ratcam_avatar::raster::write_png(std::path::Path::new(&path), fp.width as usize, fp.height as usize, &fp.rgba)
                .map(|_| json!({"path": path, "width": fp.width, "height": fp.height, "scale": fp.scale}))
                .map_err(|e| ratcam_commands::CmdError::new("io", e.to_string())),
            Err(e) => Err(ratcam_commands::CmdError::new("failed", format!("{e:?}"))),
        };
        let _ = reply.send(out);
    };
    match p.rect {
        Some(r) => tx.capture_frame_rect(r, done),
        None => tx.capture_frame(done),
    }
}

fn setup(s: &mut State, wake: rune::Waker) {
    if !WINDOWED.load(Ordering::Relaxed) {
        return;
    }
    if let Some(tx) = s.tx.take() {
        let w = wake.clone();
        s.socket = match control::serve(tx, move || w()) {
            Ok(p) => format!("socket: {}", p.display()),
            Err(e) => format!("socket off: {e}"),
        };
    }
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_micros(16_000));
            wake();
        }
    });
}

fn scene(s: &mut State, cmds: Value) {
    s.session.display.playing = false;
    s.act("batch", json!({"commands": cmds}), None);
}

fn main() {
    WINDOWED.store(
        !std::env::args().any(|a| matches!(a.as_str(), "--snap" | "--trace" | "--tree" | "--frames" | "--strip" | "--first-pixels" | "--list-scenes" | "--script")),
        Ordering::Relaxed,
    );
    rune::run(AppSpec::<State> {
        scenes: &[
            ("default", |s| scene(s, json!([]))),
            ("throne", |s| scene(s, json!([{"command":"outfit.load","params":{"name":"Throne"}}]))),
            ("wizard", |s| scene(s, json!([{"command":"outfit.load","params":{"name":"Dark wizard"}}]))),
            ("dapper", |s| scene(s, json!([{"command":"outfit.load","params":{"name":"Dapper"}}]))),
            ("studio", |s| scene(s, json!([{"command":"outfit.load","params":{"name":"Studio"}}]))),
            ("happy-bruxing", |s| scene(s, json!([{"command":"outfit.load","params":{"name":"Throne"}},{"command":"expression.apply","params":{"preset":"happy-bruxing"}}]))),
            ("ears-back-annoyed", |s| scene(s, json!([{"command":"outfit.load","params":{"name":"Studio"}},{"command":"expression.apply","params":{"preset":"ears-back-annoyed"}}]))),
            ("curious-whisking", |s| scene(s, json!([{"command":"expression.apply","params":{"preset":"curious-whisking"}}]))),
            ("rig-sheet", |s| {
                scene(s, json!([{"command":"outfit.load","params":{"name":"Throne"}}]));
                s.layout = Layout::Sheet;
                sheet::render_sheet(s);
            }),
            ("eval-editor", |s| scene(s, json!([{"command":"outfit.load","params":{"name":"Throne"}},{"command":"expression.apply","params":{"preset":"eye-contact"}},{"command":"gaze.target","params":{"view":"persp"}}]))),
            ("smug-crown-adjust", |s| scene(s, json!([{"command":"outfit.load","params":{"name":"Throne"}},{"command":"expression.apply","params":{"preset":"smug-crown-adjust"}}]))),
        ],
        setup: Some(setup),
        poll: Some(poll),
        min_size: Some((1200.0, 780.0)),
        ..AppSpec::new("ratcam TD", WIN, init, ui::view)
    });
}
