//! Fixed-step acting comparisons only. No socket, OBS, or wall-clock scheduling.
use super::*;
use std::{fs, io::BufWriter, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Take {
    seed: u64,
    warm_frames: usize,
    settings: serde_json::Value,
    /// [speech, caller] dBFS at each frame boundary, including silence.
    levels: Vec<[f32; 2]>,
    bands: Option<Vec<spectrum::Bands>>,
    /// Booth journal (v1, 30 fps). Absent: the undirected program framing, unchanged.
    director: Option<crate::booth::Journal>,
    /// A camera of the take's own: one `[zoom, x, y]` per output frame, as in `booth::Program`.
    camera: Option<Vec<[f32; 3]>>,
    /// Output frames, first and last included, where he keeps his eyes open.
    #[serde(default)]
    no_blink: Vec<[usize; 2]>,
}

/// Keeps his eyes open over chosen frames. It only takes or lets go while they are open, so a blink
/// already under way finishes instead of snapping, and one hidden by a hold never shows half done.
pub(super) struct Stare {
    holds: Vec<[usize; 2]>,
    on: bool,
}

impl Stare {
    pub(super) fn new(holds: Vec<[usize; 2]>) -> Self {
        Self { holds, on: false }
    }

    pub(super) fn apply(&mut self, frame: Option<usize>, rest: f32, rig: &mut ratcam_avatar::RigParams) {
        if rig.lids <= rest + 0.02 {
            self.on = frame.is_some_and(|f| self.holds.iter().any(|[a, b]| (*a..=*b).contains(&f)));
        }
        if self.on {
            rig.lids = rig.lids.min(rest);
            rig.auto_blink = false;
        }
    }
}

pub(super) fn run(
    args: &[String],
    w: usize,
    h: usize,
    fps: f64,
    quality: u8,
) -> Result<(), String> {
    let input = flag(args, "--replay").ok_or("--replay requires a JSON file")?;
    let out = flag(args, "--out")
        .filter(|v| !v.starts_with("--"))
        .ok_or("--replay requires --out NEW_DIRECTORY")?;
    let take: Take = serde_json::from_slice(&fs::read(input).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if take.levels.is_empty() || !fps.is_finite() || w == 0 || h == 0 || w > 8192 || h > 8192 {
        return Err("replay requires levels, finite fps and dimensions in 1..8192".into());
    }
    if let Some(bands) = &take.bands {
        if bands.len() != take.levels.len() || !bands.iter().all(spectrum::valid) {
            return Err("expected one valid playback band vector per output frame".into());
        }
    }
    let director = take.director.clone()
        .map(|j| {
            if fps != crate::booth::FPS as f64 {
                return Err(format!("a director journal replays at {} fps", crate::booth::FPS));
            }
            crate::booth::Director::new(j, take.levels.len() as u32)
        })
        .transpose()?;
    if let Some(camera) = &take.camera {
        if camera.len() != take.levels.len() {
            return Err(format!("camera has {} rows; it needs one per output frame, {}", camera.len(), take.levels.len()));
        }
        if let Some(i) = camera.iter().position(|[zoom, x, y]| {
            !(0.2..=1.).contains(zoom) || !(0. ..=1.).contains(x) || !(0. ..=1.).contains(y)
        }) {
            return Err(format!("camera row {i} is {:?}; zoom must be 0.2 to 1, and x and y 0 to 1", camera[i]));
        }
        if director.is_some() {
            return Err("a camera track and a director journal both move the camera; use one".into());
        }
    }
    if let Some([a, b]) = take.no_blink.iter().find(|[a, b]| a > b || *b >= take.levels.len()) {
        return Err(format!("no_blink {a} to {b} must run forward and end before frame {}", take.levels.len()));
    }
    let mut stare = Stare::new(take.no_blink);
    let mut s = live_session(w, h);
    s.call(Source::Cli, "live.set", take.settings, &CallOpts::default())
        .map_err(|e| e.message)?;
    if director.is_some() && (s.avatar.is_none() || !s.live.close_frame) {
        return Err("a director journal needs the loaded character pack on the close_frame program lens \
            (settings.close_frame: true); the procedural fallback has no booth framing".into());
    }
    if take.camera.is_some() && (s.avatar.is_none() || !s.live.close_frame) {
        return Err("a camera track needs the loaded character pack and settings.close_frame: true".into());
    }
    let setup = s.live.setup_shot;
    if setup && take.camera.is_some() {
        return Err("setup_shot and a camera track both cut the camera; use one".into());
    }
    if setup && director.is_some() {
        return Err("setup_shot and a director journal both cut the camera; use one".into());
    }
    if setup && !booth_ready(&s) {
        return Err("setup_shot needs the loaded character pack, close_frame on and nothing worn".into());
    }
    s.live.stats.running = true;
    let dir = Path::new(&out);
    fs::create_dir(dir).map_err(|e| format!("{out}: {e}"))?;
    let file = |name: &str| {
        fs::File::create_new(dir.join(name))
            .map(BufWriter::new)
            .map_err(|e| e.to_string())
    };
    let mut video = file("frames.mjpg")?;
    let mut trace = file("trace.jsonl")?;
    let mut shapes = take.bands.as_ref().map(|_| file("mouth.jsonl")).transpose()?;
    let mut muzzle = s.live.muzzle_follow.then(|| file("muzzle.jsonl")).transpose()?;
    let mut paws = s.live.paw_weight.then(|| file("paws.jsonl")).transpose()?;
    let mut idle = Idle::new(take.seed);
    let mut canvas = raster::Canvas::new(w, h);
    let epoch = Instant::now();
    let dt = 1. / fps;
    let warm = std::iter::repeat_n([-120., -120.], take.warm_frames);
    for (frame, [voice, caller]) in warm.chain(take.levels).enumerate() {
        let t = frame as f64 / fps;
        let now = epoch + Duration::from_secs_f64(t);
        let level = voice_level(None, Some(voice));
        s.live.bands = frame.checked_sub(take.warm_frames)
            .and_then(|i| take.bands.as_ref().map(|b| b[i]));
        match s.live.voice_src {
            VoiceSource::Play => s.live.playback = Some((now, level)),
            VoiceSource::Meter => {
                s.live.voice_at = Some(now);
                s.live.voice = level;
            }
        }
        s.live.caller = Some((now, voice_level(None, Some(caller))));
        s.tick(dt);
        let saved = s.model.rig;
        idle.apply_at(&mut s, t, dt, now);
        stare.apply(frame.checked_sub(take.warm_frames), saved.lids, &mut s.model.rig);
        let lids = s.model.rig.lids;
        if let Some(out) = &mut shapes {
            if frame >= take.warm_frames {
                let m = s.mouth_weights();
                let row = serde_json::json!({"frame":frame-take.warm_frames,"jaw":m.jaw,"weights":m.weights});
                writeln!(out, "{row}").map_err(|e| e.to_string())?;
            }
        }
        if let Some(out) = &mut muzzle {
            if frame >= take.warm_frames {
                let requested = s.motion.map(|m| m.muzzle).unwrap_or_default();
                let [fan, sweep] = requested.whiskers(&s.model.rig.pose(s.time), s.mouth());
                let row = serde_json::json!({
                    "frame":frame-take.warm_frames, "requested":requested,
                    "whisker_fan":fan, "whisker_sweep":sweep,
                    "muzzle_ready":s.avatar.as_ref().is_some_and(|a| a.muzzle_ready)
                });
                writeln!(out, "{row}").map_err(|e| e.to_string())?;
            }
        }
        if let Some(out) = &mut paws {
            if frame >= take.warm_frames {
                let motion = s.motion.unwrap_or_default();
                let contacts = s.avatar.as_ref().and_then(|a| a.paw_contacts_mm(&motion));
                let row = serde_json::json!({
                    "frame":frame-take.warm_frames, "weights":motion.paws,
                    "arms":motion.arms, "contacts_mm":contacts, "spine":motion.spine,
                });
                writeln!(out, "{row}").map_err(|e| e.to_string())?;
            }
        }
        let program = if let Some(camera) = &take.camera {
            frame.checked_sub(take.warm_frames).map(|i| {
                let [zoom, x, y] = camera[i];
                crate::booth::Program { zoom, at: [x, y], graphic: 0., id: None }
            }).filter(|p| *p != crate::booth::stage::wide())
        } else if setup {
            // The call comes up at output frame zero, and its heartbeat never stops.
            if frame >= take.warm_frames {
                s.setup.up("replay-call-00001", now)?;
            }
            let ready = booth_ready(&s);
            s.setup.program(true, idle.actor.speaking, now, ready)
        } else {
            director.as_ref().zip(frame.checked_sub(take.warm_frames)).map(|(d, i)| d.at(i as u32))
                .filter(|p| *p != crate::booth::stage::wide())
        };
        render_program(&s, &mut canvas, frame as u32, program);
        s.model.rig = saved;
        if frame < take.warm_frames {
            continue;
        }
        jpeg_encoder::Encoder::new(&mut video, quality)
            .encode(
                &canvas.rgba,
                w as u16,
                h as u16,
                jpeg_encoder::ColorType::Rgba,
            )
            .map_err(|e| e.to_string())?;
        let index = frame - take.warm_frames;
        let row = serde_json::json!({"frame":index,"t_rel_talk_onset":index as f64 / fps,
            "voice_src":s.live.stats.voice_src,"mouth":s.live.stats.mouth,
            "listening":idle.actor.listening,"nod":idle.actor.nod(t as f32),"lids":lids});
        writeln!(trace, "{row}").map_err(|e| e.to_string())?;
    }
    if setup {
        // What it cut, as a journal that `director` accepts.
        let journal = serde_json::to_vec(&s.setup.status().journal).map_err(|e| e.to_string())?;
        file("setup.json")?.write_all(&journal).map_err(|e| e.to_string())?;
    }
    if let Some(out) = &mut paws {
        out.flush().map_err(|e| e.to_string())?;
    }
    if let Some(out) = &mut muzzle {
        out.flush().map_err(|e| e.to_string())?;
    }
    if let Some(out) = &mut shapes {
        out.flush().map_err(|e| e.to_string())?;
    }
    video
        .flush()
        .and_then(|_| trace.flush())
        .map_err(|e| e.to_string())
}
