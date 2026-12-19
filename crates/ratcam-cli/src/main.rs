//! ratcam CLI.
//!
//!   ratcam render --pack characters/shitrat --perf performances/rat_test.perf --models models --out out/rat.mp4
//!   ratcam rig    --pack characters/shitrat --perf performances/behaviour_demo.perf --mode behaviour --out rig.csv
//!   ratcam bench  --pack characters/shitrat --models models --frames 300
//!
//! Common flags: --backend apple|null, --units gpu|ane|all|cpu, --split (time W and G separately),
//! --mode explicit|behaviour (default: behaviour if the performance has cues, else explicit).

use anyhow::{Context, Result, anyhow, bail};
use ratcam_core::backend::{Frame, NullBackend, RenderBackend};
use ratcam_core::character::{CharacterPack, load_rgb_png, write_rgb_png};
use ratcam_core::director::{Director, Mode};
use ratcam_core::kp::{Mlp, RigSolver, SourceInfo};
use ratcam_core::perf::Performance;
use ratcam_core::rig::Channel;
use ratcam_core::timing::FrameBudget;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Args {
    cmd: String,
    kv: HashMap<String, String>,
    flags: Vec<String>,
}

impl Args {
    fn parse() -> Result<Args> {
        let mut it = std::env::args().skip(1);
        let cmd = it.next().unwrap_or_else(|| "help".into());
        let (mut kv, mut flags) = (HashMap::new(), vec![]);
        let rest: Vec<String> = it.collect();
        let mut i = 0;
        while i < rest.len() {
            let a = &rest[i];
            let key = a.strip_prefix("--").ok_or_else(|| anyhow!("unexpected argument {a}"))?;
            if matches!(key, "split" | "fused" | "json") {
                flags.push(key.to_string());
                i += 1;
            } else {
                let v = rest.get(i + 1).ok_or_else(|| anyhow!("--{key} needs a value"))?;
                kv.insert(key.to_string(), v.clone());
                i += 2;
            }
        }
        Ok(Args { cmd, kv, flags })
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.kv.get(k).map(|s| s.as_str())
    }
    fn path(&self, k: &str, default: &str) -> PathBuf {
        PathBuf::from(self.get(k).unwrap_or(default))
    }
    fn flag(&self, k: &str) -> bool {
        self.flags.iter().any(|f| f == k)
    }
}

const HELP: &str = "ratcam — neural-rendered character engine

USAGE:
  ratcam render --pack DIR --perf FILE [--models DIR] [--out out.mp4] [--frames-dir DIR]
                [--rig-csv FILE] [--timings FILE] [--snapshots FILE] [--ffmpeg PATH]
  ratcam rig    --pack DIR --perf FILE [--mode explicit|behaviour] [--out rig.csv] [--snapshots FILE]
  ratcam bench  --pack DIR --models DIR [--perf FILE] [--frames N] [--json]

OPTIONS:
  --backend apple|null   renderer (default apple on macOS)
  --units gpu|ane|all|cpu  Core ML compute units (default gpu)
  --fused                use the single fused warp+decode model (default: split W, G; split was faster on M5 Max)
  --mode explicit|behaviour  default: behaviour when the performance has cues
";

fn main() -> Result<()> {
    let a = Args::parse()?;
    match a.cmd.as_str() {
        "render" => render(&a, false),
        "bench" => render(&a, true),
        "rig" => rig(&a),
        _ => {
            print!("{HELP}");
            Ok(())
        }
    }
}

fn mode_for(a: &Args, perf: &Performance) -> Result<Mode> {
    Ok(match a.get("mode") {
        Some("explicit") => Mode::Explicit,
        Some("behaviour") | Some("behavior") => Mode::Behaviour,
        Some(o) => bail!("unknown mode {o}"),
        None if perf.has_cues() => Mode::Behaviour,
        None => Mode::Explicit,
    })
}

fn csv_header() -> String {
    let mut s = "frame,t".to_string();
    for c in Channel::ALL {
        s += ",";
        s += c.name();
    }
    s + "\n"
}

fn csv_row(i: usize, t: f64, r: &ratcam_core::RigParams) -> String {
    let mut s = format!("{i},{t:.4}");
    for c in Channel::ALL {
        s += &format!(",{:.6}", r.get(c));
    }
    s + "\n"
}

fn rig(a: &Args) -> Result<()> {
    let pack = CharacterPack::load(&a.path("pack", "characters/shitrat"))?;
    let perf = Performance::load(&a.path("perf", "performances/rat_test.perf"))?;
    let mode = mode_for(a, &perf)?;
    let mut dir = Director::new(&pack, perf.clone(), mode);
    let mut csv = csv_header();
    let mut snaps = String::new();
    for i in 0..perf.frame_count() {
        let t = i as f64 / perf.fps;
        let r = dir.rig_at(t);
        csv += &csv_row(i, t, &r);
        if let Some(sim) = &dir.sim {
            snaps += &serde_json::to_string(&sim.snapshot())?;
            snaps.push('\n');
        }
    }
    write_out(a.get("out"), &csv)?;
    if let Some(p) = a.get("snapshots") {
        std::fs::write(p, snaps)?;
    }
    Ok(())
}

fn write_out(path: Option<&str>, s: &str) -> Result<()> {
    match path {
        Some(p) => std::fs::write(p, s).with_context(|| format!("writing {p}")),
        None => {
            std::io::stdout().write_all(s.as_bytes())?;
            Ok(())
        }
    }
}

#[cfg_attr(not(target_vendor = "apple"), allow(unused_variables))]
fn make_backend(a: &Args, budget: &mut FrameBudget) -> Result<Box<dyn RenderBackend>> {
    let default = if cfg!(target_vendor = "apple") { "apple" } else { "null" };
    match a.get("backend").unwrap_or(default) {
        "null" => Ok(Box::new(NullBackend { size: 512 })),
        #[cfg(target_vendor = "apple")]
        "apple" => {
            use ratcam_apple::{AppleBackend, AppleOptions, ComputeUnits};
            let units = ComputeUnits::parse(a.get("units").unwrap_or("gpu")).ok_or_else(|| anyhow!("bad --units"))?;
            let opts = AppleOptions { models: a.path("models", "models"), units, split: !a.flag("fused") };
            Ok(Box::new(AppleBackend::new(opts, budget)?))
        }
        o => bail!("backend {o} is not available on this platform"),
    }
}

fn find_ffmpeg(a: &Args) -> String {
    a.get("ffmpeg").map(String::from).or_else(|| std::env::var("RATCAM_FFMPEG").ok()).unwrap_or_else(|| "ffmpeg".into())
}

fn render(a: &Args, bench: bool) -> Result<()> {
    let pack_dir = a.path("pack", "characters/shitrat");
    let pack = CharacterPack::load(&pack_dir)?;
    let perf_path = a.path("perf", "performances/rat_test.perf");
    let perf = Performance::load(&perf_path)?;
    let mode = mode_for(a, &perf)?;
    let mut budget = FrameBudget::new(perf.fps);
    let mut backend = make_backend(a, &mut budget)?;
    let info = backend.info();
    eprintln!("ratcam: {} on {} — {} ({:?} mode)", pack.name, info.device, perf_path.display(), mode);

    // once per character
    let (w, h, rgb) = load_rgb_png(&pack.source_image_path())?;
    if (w, h) != (256, 256) {
        bail!("{} must be 256x256 (run tools/build_pack.py)", pack.source_image_path().display());
    }
    let raw = backend.prepare(&rgb, &mut budget)?;
    let source = SourceInfo::from_raw(&raw)?;
    let models = a.path("models", "models");
    let mlp = Mlp::load(&models.join("stitching.bin"))?;
    let solver = RigSolver::new(&pack, source.clone(), mlp);
    eprintln!("ratcam: source pose pitch {:.2} yaw {:.2} roll {:.2}", source.pitch, source.yaw, source.roll);

    let mut dir = Director::new(&pack, perf.clone(), mode);
    let n: usize = if bench { a.get("frames").map(|s| s.parse()).transpose()?.unwrap_or(perf.frame_count()) } else { perf.frame_count() };
    let mut frame = Frame::new(info.output_size, info.output_size);

    // warm up the per-frame path, then discard warm-up timings
    for _ in 0..3 {
        backend.render(&solver.kp_source, &solver.kp_source, &mut frame, &mut budget)?;
    }
    let once: Vec<(String, f64)> = budget.stats().into_iter().filter(|(k, _)| k.ends_with("_once")).map(|(k, s)| (k, s.median_ms)).collect();
    budget.clear();
    for (k, v) in &once {
        budget.record(k, *v);
    }

    let mut enc = if bench {
        None
    } else if let Some(out) = a.get("out") {
        if let Some(p) = Path::new(out).parent() {
            std::fs::create_dir_all(p)?;
        }
        let s = info.output_size.to_string();
        let child = Command::new(find_ffmpeg(a))
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{s}x{s}"), "-r", &perf.fps.to_string(), "-i", "-"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16", "-preset", "slow", "-movflags", "+faststart", out])
            .stdin(Stdio::piped())
            .spawn()
            .context("starting ffmpeg (pass --ffmpeg PATH or set RATCAM_FFMPEG)")?;
        Some(child)
    } else {
        None
    };
    let frames_dir = a.get("frames-dir").map(PathBuf::from);
    if let Some(d) = &frames_dir {
        std::fs::create_dir_all(d)?;
    }
    let mut csv = csv_header();
    let mut snaps = String::new();
    let wall = std::time::Instant::now();
    for i in 0..n {
        let t = (i % perf.frame_count().max(1)) as f64 / perf.fps;
        let t0 = budget.start();
        let r = dir.rig_at(t);
        budget.stop("behaviour+director", t0);
        let t0 = budget.start();
        let kd = solver.driving(&r);
        budget.stop("rig_to_kp", t0);
        let t0 = budget.start();
        backend.render(&solver.kp_source, &kd, &mut frame, &mut budget)?;
        budget.stop("frame_total", t0);
        frame.pts = t;
        if let Some(c) = enc.as_mut() {
            let t0 = budget.start();
            c.stdin.as_mut().unwrap().write_all(&frame.rgb)?;
            budget.stop("encode_pipe", t0);
        }
        if let Some(d) = &frames_dir {
            write_rgb_png(&d.join(format!("{i:05}.png")), frame.width, frame.height, &frame.rgb)?;
        }
        csv += &csv_row(i, t, &r);
        if let (Some(sim), Some(_)) = (&dir.sim, a.get("snapshots")) {
            snaps += &serde_json::to_string(&sim.snapshot())?;
            snaps.push('\n');
        }
    }
    let wall_s = wall.elapsed().as_secs_f64();
    if let Some(mut c) = enc {
        drop(c.stdin.take());
        if !c.wait()?.success() {
            bail!("ffmpeg failed");
        }
    }
    if let Some(p) = a.get("rig-csv") {
        std::fs::write(p, &csv)?;
    }
    if let Some(p) = a.get("snapshots") {
        std::fs::write(p, &snaps)?;
    }
    let fps = n as f64 / wall_s;
    eprint!("{}", budget.report());
    eprintln!("ratcam: {n} frames in {wall_s:.2}s = {fps:.1} fps end to end");
    let report = serde_json::json!({
        "backend": info,
        "mode": format!("{mode:?}"),
        "frames": n,
        "wall_s": wall_s,
        "fps_end_to_end": fps,
        "stages": budget.stats(),
        "source_pose_deg": [source.pitch, source.yaw, source.roll],
    });
    if a.flag("json") {
        println!("{}", serde_json::to_string_pretty(&report)?);
    }
    if let Some(p) = a.get("timings") {
        std::fs::write(p, serde_json::to_string_pretty(&report)?)?;
    }
    Ok(())
}
