//! `ratcam live`: the rat as a webcam. A headless loop renders the perspective view at a fixed
//! size and rate, serves it as MJPEG on loopback (for an OBS Browser Source), and serves the
//! same control socket as the editor, so agents drive it with the same catalogue.
//!
//! ```text
//! ratcam live [--size 1280x720] [--fps 30] [--port 8787] [--quality 85]
//!   http://127.0.0.1:<port>/            page with the stream, full-bleed (point OBS here)
//!   http://127.0.0.1:<port>/stream.mjpg multipart JPEG stream (browsers)
//!   http://127.0.0.1:<port>/raw.mjpg    concatenated JPEGs (ffmpeg / OBS Media Source: format mjpeg, framerate=<fps>)
//!   http://127.0.0.1:<port>/frame.jpg   latest frame
//!   http://127.0.0.1:<port>/status      the live.status JSON
//! ```
//!
//! On top of whatever the rig says, the loop adds idle life (random blinks, eye contact with
//! the lens with micro-saccades and occasional look-aways, a slow head sway) and drives the
//! jaw from `live.voice` levels. `live.set` tunes it; `live.status` reports fps and timing.

use crate::control;
use crate::session::{Session, Source, ViewCam, ViewKind, find_fits_dir};
use crate::{CallOpts, render};
use ratcam_avatar::{Vec3, raster, rat};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Prefer playback levels only while the bridge is reporting them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VoiceSource {
    #[default]
    Meter,
    Play,
}

/// Live-camera controls and stats.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct LiveCtl {
    /// Idle life on top of the rig: random blinks, eye contact with the lens (micro-saccades,
    /// occasional look-aways) and a slow head sway. Off: the rig's gaze and blink are used as is.
    pub idle: bool,
    /// Glance away from the lens now and then (needs `idle`).
    pub look_aways: bool,
    /// Voice level to jaw gain (1 = level 1.0 opens the jaw fully).
    pub mouth_gain: f32,
    /// Background gradient, top and bottom, [r,g,b] 0..1. Set both the same for a flat key.
    pub bg_top: [f32; 3],
    pub bg_bottom: [f32; 3],
    /// Preferred speech input. Playback falls back to the meter after 150 ms.
    #[serde(default)]
    pub voice_src: VoiceSource,
    /// Leave room for syllable dips and close sooner on playback silence.
    #[serde(default)]
    pub articulate: bool,
    /// Settle toward the relaxed paw during a second listening pause.
    #[serde(default)]
    pub weight_shift: bool,
    /// Blink during a confirmed break in speech rather than on the next accent.
    #[serde(default)]
    pub gap_blink: bool,
    /// Let the ears trail the dip of a spoken paw beat.
    #[serde(default)]
    pub ear_overlap: bool,
    /// Look aside on a gap blink and down on the first caller pause.
    #[serde(default)]
    pub gaze_breaks: bool,
    /// Shape speech from fresh playback bands, falling back to loudness.
    #[serde(default)]
    pub sound_shapes: bool,
    /// Tighter face framing with room for raised paws and automatic hat clearance.
    #[serde(default)]
    pub close_frame: bool,
    /// Reflect one soft window in wet eyes on the Metal renderer.
    #[serde(default)]
    pub soft_window: bool,
    /// Follow live playback with the v4 muzzle shapes and whisker fan.
    #[serde(default)]
    pub muzzle_follow: bool,
    /// Spread muzzle nose attacks over two frames, without delaying the jaw.
    #[serde(default)]
    pub ease_nose: bool,
    /// Plant empty paws and flex fingers on compatible eye-contact packs.
    #[serde(default)]
    pub paw_weight: bool,
    /// Carry both wrists through the return and spread the pads under load.
    #[serde(default)]
    pub paw_cushion: bool,
    /// Use the complete coat and skin material set when available.
    #[serde(default)]
    pub fibre_light: bool,
    /// Soften lip borders and skin highlights on complete fibre packs.
    #[serde(default)]
    pub soft_mouth: bool,
    /// Daylight camera response in the Metal program feed.
    #[serde(default)]
    pub photo_camera: bool,
    /// Relight compatible materials from the room's window and indirect return.
    #[serde(default)]
    pub room_light: bool,
    /// Reduce warm indirect fill on the facial coat without changing the window key.
    #[serde(default)]
    pub face_fill: bool,
    /// Cut to medium on the rat's first phrase of each call, then ease back to wide.
    #[serde(default)]
    pub setup_shot: bool,
    #[serde(skip)]
    #[schemars(skip)]
    pub bands: Option<[f32; 6]>,
    #[serde(skip)]
    #[schemars(skip)]
    pub shaped: Option<ratcam_avatar::speech::Mouth>,
    #[serde(skip)]
    #[schemars(skip)]
    pub playback: Option<(Instant, f32)>,
    /// Latest meter level (0..1), retained even during playback.
    pub voice: f32,
    /// Filled in by the running `ratcam live` loop.
    pub stats: LiveStats,
    #[serde(skip)]
    #[schemars(skip)]
    pub voice_at: Option<Instant>,
    #[serde(skip)]
    #[schemars(skip)]
    pub caller: Option<(Instant, f32)>,
    /// Automatically accent stressed syllables with a paw beat.
    pub talking_gestures: bool,
    /// Live eye-contact acting layer. Disable to compare the same feed with legacy idle.
    pub acting: bool,
    /// Reduce drift and delay secondary motion on the live acting layer.
    pub quiet_holds: bool,
    /// Relax one wrist and refocus on a returning caller during a hold.
    pub refocus: bool,
    /// Blink before acknowledging a resumed caller phrase.
    pub listening_blink: bool,
}

impl Default for LiveCtl {
    fn default() -> Self {
        LiveCtl {
            idle: true,
            look_aways: true,
            mouth_gain: 1.0,
            bg_top: [0.20, 0.21, 0.23],
            bg_bottom: [0.07, 0.075, 0.085],
            voice_src: VoiceSource::Meter,
            articulate: false,
            weight_shift: false,
            gap_blink: false,
            ear_overlap: false,
            gaze_breaks: false,
            sound_shapes: false,
            close_frame: false,
            soft_window: false,
            muzzle_follow: false,
            ease_nose: false,
            paw_weight: false,
            paw_cushion: false,
            fibre_light: false,
            soft_mouth: false,
            photo_camera: false,
            room_light: false,
            face_fill: false,
            setup_shot: false,
            bands: None,
            shaped: None,
            playback: None,
            voice: 0.0,
            stats: LiveStats::default(),
            voice_at: None,
            caller: None,
            talking_gestures: true,
            acting: true,
            quiet_holds: true,
            refocus: true,
            listening_blink: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct LiveStats {
    /// True when this process is the `ratcam live` loop.
    pub running: bool,
    pub url: String,
    pub width: usize,
    pub height: usize,
    pub fps_target: f32,
    /// Measured over the last second.
    pub fps: f32,
    /// Mean per-frame scene build + raster, and JPEG encode, over the last second (ms).
    pub render_ms: f32,
    pub encode_ms: f32,
    pub jpeg_kb: f32,
    /// Connected stream clients (OBS is one).
    pub clients: usize,
    pub frames: u64,
    /// Publications past the scheduled deadline since start (same as trace late).
    #[serde(default)]
    pub late_frames: u64,
    /// Frames taking longer than one target period from tick to publication.
    #[serde(default)]
    pub over_budget_frames: u64,
    /// Longest tick-to-publication time since start, including JPEG encoding (ms).
    #[serde(default)]
    pub max_frame_ms: f64,
    /// Source used on the last frame, including fallback.
    #[serde(default)]
    pub voice_src: VoiceSource,
    /// Current jaw drive from voice, 0..1.
    pub mouth: f32,
    /// Caller activity after the pause gate (no audio retained).
    pub listening: bool,
    /// Current pause response, 0..1.
    pub nod: f32,
}

/// Map a `live.voice` call to a 0..1 level: `level` as is, or `db` (dBFS) from -44..-12.
pub fn voice_level(level: Option<f32>, db: Option<f32>) -> f32 {
    match (level, db) {
        (Some(l), _) => l.clamp(0.0, 1.0),
        (None, Some(d)) => ((d + 44.0) / 32.0).clamp(0.0, 1.0),
        _ => 0.0,
    }
}

pub(crate) fn loudness_mouth(open: f32) -> ratcam_avatar::speech::Mouth {
    // Round quiet syllables, spread louder ones. Loudness cannot identify
    // consonants or emphasis; leave those channels untouched.
    let aa = open * (0.35 + 0.45 * open);
    ratcam_avatar::speech::Mouth {
        jaw: open * 0.9,
        weights: [aa, 0., open - aa, 0., 0., 0.],
    }
}

// ---------- idle life ----------

struct Rng(u64);
impl Rng {
    fn f(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.f()
    }
}

mod acting;
mod muzzle;
mod paws;
pub(crate) mod spectrum;
pub(crate) mod gestures;

struct Idle {
    actor: acting::Actor,
    spectrum: spectrum::Driver,
    muzzle: muzzle::Driver,
    paws: paws::Driver,
    arm_pose: Option<ratcam_avatar::RigParams>,
    arm_jaw_deg: f32,
    jaw_quiet: f32,
    rng: Rng,
    next_blink: f64,
    blink_at: f64,
    double: bool,
    next_look: f64,
    look_until: f64,
    look_off: (f32, f32),
    next_micro: f64,
    micro: (f32, f32),
    gaze: Option<(f32, f32)>,
    mouth: f32,
}

impl Idle {
    fn new(seed: u64) -> Idle {
        Idle {
            actor: Default::default(),
            spectrum: Default::default(),
            muzzle: Default::default(),
            paws: Default::default(),
            arm_pose: None,
            arm_jaw_deg: 0.,
            jaw_quiet: 0.,
            rng: Rng(seed | 1),
            next_blink: 1.0,
            blink_at: -10.0,
            double: false,
            next_look: 6.0,
            look_until: 0.0,
            look_off: (0.0, 0.0),
            next_micro: 0.5,
            micro: (0.0, 0.0),
            gaze: None,
            mouth: 0.0,
        }
    }

    /// Apply idle life and the voice-driven jaw to `s.model.rig` for one frame at wall time `t`.
    fn apply(&mut self, s: &mut Session, t: f64, dt: f64) {
        self.apply_at(s, t, dt, Instant::now());
    }

    fn apply_at(&mut self, s: &mut Session, t: f64, dt: f64, now: Instant) {
        let ctl = s.live.clone();
        let empty = ctl.acting && gestures::eligible(s);
        let r = &mut s.model.rig;

        // Ease only the rendered copy; commands and performance cues set exact targets.
        if s.avatar.is_none() && r.show_arms {
            let prev = self.arm_pose.get_or_insert(*r);
            let mix = 1.0 - (-14.0 * dt as f32).exp();
            macro_rules! ease {
                ($($field:ident),*) => { $(
                    prev.$field += (r.$field - prev.$field) * mix;
                    r.$field = prev.$field;
                )* };
            }
            ease!(arm_l_raise, arm_l_out, arm_l_turn, paw_l_bend, paw_l_curl, arm_r_raise, arm_r_out, arm_r_turn, paw_r_bend, paw_r_curl);
        } else {
            self.arm_pose = None;
        }

        // Mouth: fast attack, slower release; silence after 0.4 s without a level.
        let playback = ctl.playback.filter(|(at, _)| {
            ctl.voice_src == VoiceSource::Play && now.duration_since(*at) < Duration::from_millis(150)
        });
        let (source, input) = if let Some((_, level)) = playback {
            (VoiceSource::Play, level)
        } else {
            let fresh = ctl.voice_at.is_some_and(|a| now.duration_since(a) < Duration::from_millis(400));
            (VoiceSource::Meter, if fresh { ctl.voice } else { 0.0 })
        };
        s.live.stats.voice_src = source;
        let target = (input * ctl.mouth_gain).clamp(0.0, 1.0);
        let quiet = ctl.acting && ctl.quiet_holds && s.avatar.is_some()
            && s.model.preset.as_deref() == Some("eye-contact");
        let rate = if target > self.mouth { 40.0 } else if quiet && target < 0.04 { 29.0 } else { 14.0 };
        self.mouth += (target - self.mouth) * (1.0 - (-dt * rate).exp()) as f32;
        // Keep the original envelope for head and paw accents. High playback
        // levels otherwise sit against the shared sculpt budget across syllables.
        let mouth = if ctl.articulate && source == VoiceSource::Play {
            let previous = ctl.stats.mouth;
            let shaped = target * (0.18 + 0.56 * target);
            let rate = if shaped > previous { 40.0 } else if target < 0.04 { 46.0 } else { 24.0 };
            previous + (shaped - previous) * (1.0 - (-dt * rate).exp()) as f32
        } else {
            self.mouth
        };
        // A complete sculpt already opens the jaw. Let Character::speech_weights
        // share the budget rather than also forcing the procedural jaw.
        if s.avatar.is_none() {
            r.jaw_open = r.jaw_open.max(mouth * 0.9);
        }
        // Reserve the phrase's widest opening immediately. Bridge short gaps
        // between syllables, then give the space back over about a second.
        if s.avatar.is_none() && r.show_arms {
            let jaw = r.pose(s.time).jaw_deg;
            self.jaw_quiet = if jaw >= self.arm_jaw_deg * 0.75 { 0. } else { self.jaw_quiet + dt as f32 };
            if self.jaw_quiet > 1.2 {
                self.arm_jaw_deg *= (-dt as f32 * 3.).exp();
            }
            self.arm_jaw_deg = self.arm_jaw_deg.max(jaw);
        } else {
            self.arm_jaw_deg = 0.;
            self.jaw_quiet = 0.;
        }
        s.arm_jaw_deg = self.arm_jaw_deg;
        s.live.stats.mouth = mouth;
        let bands = ctl.bands.filter(|_| ctl.sound_shapes && source == VoiceSource::Play);
        s.live.shaped = self.spectrum.cue(t, dt, input, mouth, bands);

        let follow = ctl.muzzle_follow && ctl.idle && ctl.acting && source == VoiceSource::Play
            && s.avatar.is_some() && s.model.preset.as_deref() == Some("eye-contact");
        if !follow { self.muzzle = Default::default(); }
        s.motion = None;
        let caller = ctl.caller.filter(|(at,_)|now.duration_since(*at)<Duration::from_millis(400)).map_or(0.,|(_,level)|level);
        let level = if ctl.idle && ctl.talking_gestures { self.mouth } else { 0. };
        let plant = ctl.paw_weight && ctl.idle && empty && s.avatar.as_ref().is_some_and(|a| a.has_paw_rest());
        if !plant { self.paws = Default::default(); }
        let (arms, nod) = s.gestures.sample(t as f32, dt as f32, level, empty, quiet);
        if !ctl.idle {
            s.motion = arms.map(|arms| ratcam_avatar::character::Motion { arms:Some(arms), ..Default::default() });
            return;
        }
        if ctl.acting && s.avatar.is_some() && s.model.preset.as_deref() == Some("eye-contact") {
            self.actor.cue_gap(t as f32, input, caller, quiet && ctl.gap_blink);
            self.actor.trail_dip(nod, dt as f32, quiet && ctl.ear_overlap);
            s.motion = Some(self.actor.pose(
                r, &mut self.rng, t as f32, dt as f32, self.mouth,
                ctl.look_aways, s.model.wardrobe.is_worn("audio.headphones"), caller, nod, quiet, ctl.refocus && quiet,
                ctl.listening_blink,
            ));
            if let Some(motion) = &mut s.motion {
                if quiet && ctl.look_aways && ctl.gaze_breaks {
                    self.actor.break_gaze(motion, r, t as f32);
                }
                self.actor.shift_weight(motion, t as f32, dt as f32, ctl.weight_shift);
                motion.arms = arms;
                if plant {
                    if let Some(avatar) = &s.avatar {
                        let cushion = ctl.paw_cushion && avatar.paw_pressure_ready;
                        let weights = self.paws.step(s.gestures.phase(), motion.spine, nod, dt as f32, cushion);
                        avatar.plant_paws(motion, weights);
                    }
                }
                if motion.paws.is_none() && s.gestures.at_rest() {
                    self.actor.relax_wrist(motion, t as f32);
                }
            }
            if follow {
                let muscles = self.muzzle.step(s.mouth_weights(), dt as f32, ctl.ease_nose);
                if let Some(motion) = &mut s.motion { motion.muzzle = muscles; }
            }
            return;
        }
        // Blinks: 2–6 s apart, sometimes doubled; plus one when a look-away starts.
        if t >= self.next_blink {
            self.blink_at = t;
            self.double = self.rng.f() < 0.18;
            self.next_blink = t + self.rng.range(2.0, 6.0);
        }
        let tri = |p: f64| if (0.0..0.15).contains(&p) { (1.0 - (p / 0.075 - 1.0).abs()) as f32 } else { 0.0 };
        let mut blink = tri(t - self.blink_at);
        if self.double {
            blink = blink.max(tri(t - self.blink_at - 0.26));
        }
        r.auto_blink = false;
        r.lids = r.lids.max(blink);

        // Slow head sway, and a little nod with speech.
        r.head_yaw += (2.0 * (t * 0.21).sin() + 0.8 * (t * 0.53 + 1.3).sin()) as f32;
        r.head_pitch += (1.2 * (t * 0.27 + 1.0).sin()) as f32 - self.mouth * 2.5;
        r.head_roll += (1.4 * (t * 0.15 + 2.0).sin()) as f32;

        // Eye contact with the lens, micro-saccades, occasional look-aways.
        let cam = render::camera(&s.views[0]).eye;
        let d = cam - Vec3::new(0.0, 0.1, 0.42);
        let yaw = d.x.atan2(d.z).to_degrees();
        let pitch = d.y.atan2((d.x * d.x + d.z * d.z).sqrt()).to_degrees();
        let k = 1.0 + 0.2 * r.head_follow;
        let base = ((yaw - r.head_yaw) / k, (pitch - r.head_pitch) / k);
        if t >= self.next_micro {
            self.micro = (self.rng.range(-1.2, 1.2) as f32, self.rng.range(-0.8, 0.8) as f32);
            self.next_micro = t + self.rng.range(0.4, 1.6);
        }
        if ctl.look_aways && t >= self.next_look {
            let side = if self.rng.f() < 0.5 { -1.0 } else { 1.0 };
            self.look_off = ((side * self.rng.range(10.0, 22.0)) as f32, self.rng.range(-7.0, 5.0) as f32);
            self.look_until = t + self.rng.range(0.6, 1.8);
            self.next_look = self.look_until + self.rng.range(4.0, 11.0);
            if self.rng.f() < 0.5 {
                self.blink_at = t;
                self.double = false;
            }
        }
        let away = if t < self.look_until { self.look_off } else { (0.0, 0.0) };
        let want = (base.0 + away.0 + self.micro.0, base.1 + away.1 + self.micro.1);
        let g = self.gaze.get_or_insert(want);
        let a = (1.0 - (-dt * 20.0).exp()) as f32;
        g.0 += (want.0 - g.0) * a;
        g.1 += (want.1 - g.1) * a;
        r.gaze_yaw = g.0.clamp(-40.0, 40.0);
        r.gaze_pitch = g.1.clamp(-35.0, 35.0);
    }
}

// ---------- frames over HTTP ----------

struct Frames {
    latest: Mutex<(u64, Arc<Vec<u8>>)>,
    cv: Condvar,
    status: Mutex<String>,
    clients: AtomicUsize,
}

const PAGE: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>ratcam live</title>
<style>html,body{margin:0;height:100%;background:#000;overflow:hidden}img{width:100%;height:100%;object-fit:cover;display:block}</style>
</head><body><img id="f" alt=""><script>
// Reconnect when the stream errors or the renderer restarts (its frame counter goes backwards
// or stalls), so a supervised restart heals without touching OBS.
const f=document.getElementById('f');let n=0,last=-1,stall=0;
function go(){f.src='/stream.mjpg?'+(n++);stall=0;}
f.onerror=()=>setTimeout(go,1000);
setInterval(()=>{fetch('/status',{cache:'no-store'}).then(r=>r.json()).then(j=>{
  const fr=j.stats.frames;if(fr<last||fr===last){if(++stall>=2||fr<last)go();}else stall=0;last=fr;
}).catch(()=>{stall++;});},1500);
go();
</script></body></html>"#;

fn serve_http(port: u16, frames: Arc<Frames>) -> Result<String, String> {
    let l = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("127.0.0.1:{port}: {e}"))?;
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let fr = frames.clone();
            std::thread::spawn(move || {
                let _ = http_conn(c, &fr);
            });
        }
    });
    Ok(format!("http://127.0.0.1:{port}/"))
}

fn local_host(value: &str) -> bool {
    let host = match value.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok() => host,
        _ => value,
    };
    host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost") || host == "[::1]"
}

fn http_conn(mut c: TcpStream, fr: &Frames) -> std::io::Result<()> {
    c.set_nodelay(true)?;
    let mut rd = BufReader::new(c.try_clone()?);
    let mut line = String::new();
    rd.read_line(&mut line)?;
    // A browser can resolve another site's name to loopback. Only serve the feed
    // under its own names, retaining hostless HTTP/1.0 clients.
    let mut host = None;
    loop {
        let mut h = String::new();
        if rd.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = h.split_once(':') {
            if name.trim().eq_ignore_ascii_case("host") {
                host = Some(host.is_none() && local_host(value.trim()));
            }
        }
    }
    if !host.unwrap_or_else(|| line.split_whitespace().last() == Some("HTTP/1.0")) {
        let body = format!("Open http://127.0.0.1:{}/ on this computer.\n", c.local_addr()?.port());
        return write!(c, "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/").to_string();
    let mut w = c;
    let send = |w: &mut TcpStream, ctype: &str, body: &[u8]| -> std::io::Result<()> {
        write!(w, "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len())?;
        w.write_all(body)
    };
    match path.as_str() {
        "/" | "/index.html" => send(&mut w, "text/html; charset=utf-8", PAGE.as_bytes()),
        "/status" => {
            let s = fr.status.lock().unwrap().clone();
            send(&mut w, "application/json", s.as_bytes())
        }
        "/frame.jpg" => {
            let img = fr.latest.lock().unwrap().1.clone();
            send(&mut w, "image/jpeg", &img)
        }
        "/stream.mjpg" | "/raw.mjpg" => {
            // multipart for browsers; raw concatenated JPEGs for ffmpeg (`-f mjpeg -framerate N`,
            // e.g. an OBS Media Source), whose multipart demuxer would stamp frames at 25 fps.
            let raw = path == "/raw.mjpg";
            if raw {
                write!(w, "HTTP/1.1 200 OK\r\nContent-Type: video/x-motion-jpeg\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
            } else {
                write!(w, "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=ratframe\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n--ratframe\r\n")?;
            }
            fr.clients.fetch_add(1, Ordering::Relaxed);
            let r = (|| -> std::io::Result<()> {
                let mut seen = 0u64;
                loop {
                    let img = {
                        let mut g = fr.latest.lock().unwrap();
                        while g.0 == seen {
                            let (ng, to) = fr.cv.wait_timeout(g, Duration::from_secs(5)).unwrap();
                            g = ng;
                            if to.timed_out() && g.0 == seen {
                                break;
                            }
                        }
                        seen = g.0;
                        g.1.clone()
                    };
                    if raw {
                        w.write_all(&img)?;
                    } else {
                        // Trailing boundary right after the frame, so browsers show it immediately.
                        write!(w, "Content-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", img.len())?;
                        w.write_all(&img)?;
                        w.write_all(b"\r\n--ratframe\r\n")?;
                    }
                    w.flush()?;
                }
            })();
            fr.clients.fetch_sub(1, Ordering::Relaxed);
            r
        }
        _ => {
            let body = b"not found\n";
            write!(w, "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
            w.write_all(body)
        }
    }
}

// ---------- the loop ----------

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

/// The webcam framing: head and shoulders, slightly off-axis.
pub fn webcam_view(w: usize, h: usize) -> ViewCam {
    ViewCam { kind: ViewKind::Persp, size: [w as f32, h as f32], yaw: 6.0, pitch: 4.0, dist: 3.7, pan: [0.0, 0.27], half_h: 1.15 }
}

pub fn main(args: &[String]) -> i32 {
    #[cfg(target_os = "macos")]
    let result = {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
        // QoS alone does not prevent timer throttling in a background shell.
        // Hold the activity only for capture, never for a CLI control client.
        let process = NSProcessInfo::processInfo();
        let token = process.beginActivityWithOptions_reason(
            NSActivityOptions::UserInteractive,
            &NSString::from_str("Streaming live camera video"),
        );
        let result = run(args);
        // SAFETY: exactly the token returned above, ended once by its owner.
        unsafe { process.endActivity(&token) };
        result
    };
    #[cfg(not(target_os = "macos"))]
    let result = run(args);
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{}", serde_json::json!({"error": {"code": "failed", "message": e}}));
            1
        }
    }
}

// Re-aim the shot without moving the lens used for eye contact. At 512x288
// the neutral eye midpoint moves from (298, 101) to roughly (269, 102).
fn close_frame(mut cam: raster::Camera) -> raster::Camera {
    let forward = (cam.target - cam.eye).normalize();
    let right = forward.cross(cam.up).normalize();
    let up = right.cross(forward);
    cam.target += right * 0.165 + up * 0.027;
    cam.proj = raster::Projection::Perspective { fov_y_deg: 14.5 };
    cam
}

// Keep the program lens and lower crop fixed. Raise the top edge only
// when a worn mesh needs it, leaving a little room for motion.
fn headroom(mut cam: raster::Camera, fits: &[ratcam_avatar::mesh::Tri]) -> raster::Camera {
    let raster::Projection::Perspective { fov_y_deg } = cam.proj else { return cam };
    let forward = (cam.target - cam.eye).normalize();
    let up = forward.cross(cam.up).normalize().cross(forward);
    let half = 0.5 * fov_y_deg.to_radians();
    let top = fits.iter().flat_map(|tri| tri.p).fold(half, |top, p| {
        let d = p - cam.eye;
        top.max(d.dot(up).atan2(d.dot(forward)) + 0.012)
    });
    if top > half {
        cam.target = cam.eye + forward + up * ((top - half) * 0.5).tan();
        cam.proj = raster::Projection::Perspective { fov_y_deg: (top + half).to_degrees() };
    }
    cam
}

/// The booth's framings are measured on the plain program lens. A hat re-aims it.
pub(crate) fn booth_ready(s: &Session) -> bool {
    s.avatar.is_some() && s.live.close_frame && s.model.wardrobe.worn.is_empty()
}

/// Render one frame, optionally re-aimed and with the booth graphic. `None` is the
/// undirected program path, unchanged.
fn render_program(s: &Session, canvas: &mut raster::Canvas, frame: u32, program: Option<crate::booth::Program>) {
    let (scene, _) = render::build_scene(s, rat::Overlays::default());
    let (cam, mut style) = if s.avatar.is_some() {
        let (cam, style, _) = render::shot_setup(s, "webcam", 1.);
        let cam = if s.live.close_frame { close_frame(cam) } else { cam };
        (headroom(cam, &scene.tris), style)
    } else {
        (render::camera(&s.views[0]), raster::Style::default())
    };
    let cam = match program {
        Some(p) => crate::booth::aim(cam, p, canvas.w as f32 / canvas.h as f32),
        None => cam,
    };
    style.soft_window = s.live.soft_window;
    style.bg_top = s.live.bg_top;
    style.bg_bottom = s.live.bg_bottom;
    if style.bg_top == style.bg_bottom { style.daylight = false; }
    style.photo_frame = (style.daylight && s.live.photo_camera).then_some(frame);
    raster::render(&scene, &cam, &style, canvas);
    if let Some((id, t)) = program.and_then(|p| p.id.map(|id| (id, p.graphic))) {
        crate::booth::composite(&mut canvas.rgba, canvas.w, canvas.h, id, t);
    }
}

fn live_session(w: usize, h: usize) -> Session {
    let mut s = Session::new(find_fits_dir());
    s.display.wire = false;
    s.display.gizmos = false;
    s.display.activity = false;
    s.display.playing = true;
    s.views = vec![webcam_view(w, h)];
    if s.avatar.is_some() {
        s.model.preset = Some("eye-contact".into());
        s.gestures = gestures::Player::load(&crate::data::root().0);
        let _ = s.model.wardrobe.unequip(&s.lib, "crown.circuit");
        let (_, style, _) = render::shot_setup(&s, "webcam", 1.);
        s.live.bg_top = style.bg_top;
        s.live.bg_bottom = style.bg_bottom;
    }
    s
}

mod pipeline;
mod replay;
#[cfg(test)]
mod tests;

fn run(args: &[String]) -> Result<(), String> {
    let (w, h) = flag(args, "--size")
        .and_then(|s| s.split_once('x').and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))))
        .unwrap_or((1280, 720));
    let fps: f64 = flag(args, "--fps").and_then(|f| f.parse().ok()).unwrap_or(30.0f64).clamp(1.0, 60.0);
    let port: u16 = flag(args, "--port").and_then(|p| p.parse().ok()).unwrap_or(8787);
    let quality: u8 = flag(args, "--quality").and_then(|p| p.parse().ok()).unwrap_or(85).clamp(30, 100);

    if args.iter().any(|a| a == "--replay") {
        return replay::run(args, w, h, fps, quality);
    }
    let mut s = live_session(w, h);
    let booth = args.iter().any(|a| a == "--booth").then(|| {
        flag(args, "--booth").filter(|p| !p.starts_with("--")).ok_or("--booth needs a socket path in a private folder")
    }).transpose()?;
    if booth.is_some() {
        if fps != crate::booth::FPS as f64 {
            return Err(format!("--booth runs at {} fps", crate::booth::FPS));
        }
        s.booth = Some(Default::default());
    }
    let mut canvas = raster::Canvas::new(w, h);
    // Prime the real Metal path through readback before accepting commands or
    // starting the frame clock. No publication, animation tick or RNG advance.
    #[cfg(target_os = "macos")]
    if s.avatar.is_some() && std::env::var_os("RATCAM_CPU").is_none() {
        let photo = std::mem::replace(&mut s.live.photo_camera, true);
        render_program(&s, &mut canvas, 0, None);
        s.live.photo_camera = photo;
    }

    let (tx, rx) = mpsc::channel::<control::Request>();
    if let Some(path) = &booth {
        control::serve_only(std::path::Path::new(path), "booth.", tx.clone())?;
    }
    let sock = control::serve(tx, || {})?;
    let frames = Arc::new(Frames { latest: Mutex::new((0, Arc::new(Vec::new()))), cv: Condvar::new(), status: Mutex::new("{}".into()), clients: AtomicUsize::new(0) });
    let url = serve_http(port, frames.clone())?;
    s.live.stats = LiveStats { running: true, url: url.clone(), width: w, height: h, fps_target: fps as f32, ..Default::default() };
    eprintln!("{}", serde_json::json!({"live": url, "socket": sock.display().to_string(), "size": [w, h], "fps": fps}));

    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7);
    let mut idle = Idle::new(seed);
    pipeline::interactive();
    let timer = pipeline::Timer::new();
    let period = Duration::from_secs_f64(1.0 / fps);
    let trace = args.iter().any(|a| a == "--trace-frames");
    let t0 = Instant::now();
    let mut last = t0;
    let mut next = t0;
    let mut frame = 0u32;
    let encoder = pipeline::Pipeline::new(frames.clone(), s.live.stats.clone(), quality, t0, period);

    loop {
        // Commands first, so a call lands in the very next frame.
        while let Ok(req) = rx.try_recv() {
            let r = s.call(Source::Socket, &req.method, req.params, &CallOpts::default());
            let _ = req.reply.send(r);
        }

        let now = Instant::now();
        let dt = (now - last).as_secs_f64();
        last = now;
        s.tick(dt);
        let t = (now - t0).as_secs_f64();

        // Render with idle life layered on a copy of the rig; the session's rig stays as set.
        let saved = s.model.rig;
        idle.apply(&mut s, t, dt);
        let r0 = Instant::now();
        // The scheduled time, not `now`: wake-up jitter must not stutter an eased move.
        let ready = booth_ready(&s);
        let program = match s.booth.as_mut() {
            Some(booth) => booth.program(next, ready),
            None => s.setup.program(s.live.setup_shot, idle.actor.speaking, next, ready),
        };
        render_program(&s, &mut canvas, frame, program);
        frame = frame.wrapping_add(1);
        s.model.rig = saved;
        s.arm_jaw_deg = 0.;
        next += period;
        let (pixels, mut stats) = encoder.submit(pipeline::Frame {
            pixels: std::mem::take(&mut canvas.rgba),
            start: last,
            deadline: next,
            render: r0.elapsed(),
            cue: trace.then(|| s.mouth_weights()),
        })?;
        canvas.rgba = pixels;
        stats.mouth = s.live.stats.mouth;
        stats.voice_src = s.live.stats.voice_src;
        if s.motion.is_some() && s.live.idle {
            stats.listening = idle.actor.listening;
            stats.nod = idle.actor.nod(t as f32);
        }
        s.live.stats = stats;
        *frames.status.lock().unwrap() = serde_json::to_string(&s.live).unwrap_or_default();

        let now = Instant::now();
        if next > now {
            timer.wait_until(next);
        } else if now - next > period * 3 {
            next = now; // fell behind: don't try to catch up in a burst
        }
    }
}
