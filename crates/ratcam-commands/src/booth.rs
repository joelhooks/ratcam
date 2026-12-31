//! The broadcast booth: a producer's typed camera tools, the recording adapter that journals
//! accepted beats by audio-relative frame, and the executor that turns a journal into a
//! framing and a graphic at any frame.
//!
//! The producer makes every decision. This module only checks and executes them. One
//! `Recorder` holds every guard; the replay re-runs a journal through it, so a journal
//! replays only if each beat would have been accepted live. Guard version: `free-hide-v2`.
//!
//! ```text
//! ratcam booth tools                        JSON Schema of one adapter line, the guards and refusals
//! ratcam booth record --frames N --out J    stdin JSONL {"frame":F,"cue":{...}}
//!                                           stdout JSONL {"accepted":true} | {"accepted":false,"reason":"..."}
//!                                           J (never overwritten) is saved after each accepted beat;
//!                                           a session with no accepted beat writes nothing
//! ```
//!
//! Frame 0 is the first frame after warm-up, which is also the first audio sample of the mix.
//! The executor is a pure function of (journal, frame): no clock, no RNG, no actor state. A
//! replay without a journal takes the old render path unchanged. A directed replay needs the
//! loaded character pack on the `close_frame` program lens.

use ratcam_avatar::{Vec3, raster};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::Path;

pub mod setup;
pub mod stage;

pub const VERSION: u32 = 1;
pub const FPS: u32 = 30;
/// Minimum frames between two accepted beats (2 s).
pub const GAP: u32 = 60;
/// Beats accepted per adapter session.
pub const MAX_BEATS: usize = 8;
/// Zoom moves (push-ins) accepted per adapter session.
pub const MAX_ZOOMS: usize = 1;
/// A close cut or a push eases back to wide this long after the last camera beat (8 s).
pub const SHOT_TTL: u32 = 240;
/// A medium cut sets up a punchline, so it waits longer for the push (12 s).
pub const MEDIUM_TTL: u32 = 360;
/// A graphic hides itself this long after it was shown (6 s).
pub const GRAPHIC_TTL: u32 = 180;
const PUSH_FRAMES: u32 = 36;
const RETURN_FRAMES: u32 = 30;
const FADE_FRAMES: u32 = 12;
const AIM_FRAMES: u32 = 18;
const PUSH_FACTOR: f32 = 0.82;
/// A hide is legal once the box has been fully visible this long.
const READ_FRAMES: u32 = 15;
/// The guard rules' version, for producers and the MCP mirror.
pub const GUARDS: &str = "free-hide-v2";
/// Longest take a journal may cover (10 minutes). Keeps every guard sum far from overflow.
pub const MAX_FRAMES: u32 = 10 * 60 * FPS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shot {
    Wide,
    Medium,
    Close,
}

/// Approved graphics only. Each is drawn in code; nothing is loaded by name or path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphicId {
    BargainBin,
}

/// One producer tool call. Strict: unknown tools, fields and values are rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "tool", rename_all = "snake_case", deny_unknown_fields)]
pub enum Cue {
    /// Hard cut to a framing. The lens never moves, so eye contact holds.
    CameraCut { name: Shot },
    /// Eased zoom-in from the current framing. One per session.
    CameraPushIn {},
    /// Re-aim the face camera-left, then ease in the over-the-shoulder box. Wide or medium only.
    GraphicShow { id: GraphicId },
    GraphicHide {},
}

impl Cue {
    fn is_zoom(&self) -> bool {
        matches!(self, Cue::CameraPushIn {})
    }
    fn is_camera(&self) -> bool {
        matches!(self, Cue::CameraCut { .. } | Cue::CameraPushIn {})
    }
}

/// One adapter line and one journal event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Beat {
    /// Audio-relative output frame at 30 fps; 0 is the first post-warm frame.
    pub frame: u32,
    pub cue: Cue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub version: u32,
    pub fps: u32,
    pub events: Vec<Beat>,
}

/// What the executor asks of one output frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Program {
    /// Field-of-view tangent scale against the base program lens (1 = wide).
    pub zoom: f32,
    /// Where the face anchor sits in the output frame, 0..1, y down.
    pub at: [f32; 2],
    /// Graphic coverage 0..1 (eased in and out; never a flash).
    pub graphic: f32,
    /// The graphic being drawn, whenever `graphic > 0`.
    pub id: Option<GraphicId>,
}

/// The face in the base (wide) program frame, 0..1, y down: between the eyes and the nose.
/// Measured on the `close_frame` program lens; a directed replay requires that lens.
pub const ANCHOR: [f32; 2] = [0.53, 0.40];
/// Where the face moves while the over-the-shoulder box is up.
const SHOULDER_X: f32 = 0.34;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Framing {
    zoom: f32,
    at: [f32; 2],
}

fn framing(s: Shot) -> Framing {
    match s {
        Shot::Wide => Framing { zoom: 1.0, at: ANCHOR },
        Shot::Medium => Framing { zoom: 0.78, at: [0.5, 0.41] },
        // Wide enough, and low enough, that both ear tips stay in frame on head turns.
        Shot::Close => Framing { zoom: 0.66, at: [0.5, 0.47] },
    }
}

/// Where a push in from `s` settles. From medium it also lowers the face, as close does, so
/// the ears stay in frame.
fn pushed(s: Shot) -> Framing {
    let Framing { zoom, at } = framing(s);
    let at = if s == Shot::Medium { [at[0], 0.48] } else { at };
    Framing { zoom: zoom * PUSH_FACTOR, at }
}

fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Clone, Copy, Debug)]
struct Move {
    from: Framing,
    to: Framing,
    start: u32,
    len: u32,
}

impl Move {
    fn at(&self, f: u32) -> Framing {
        if self.len == 0 || f >= self.start + self.len {
            return self.to;
        }
        let t = ease(f.saturating_sub(self.start) as f32 / self.len as f32);
        Framing {
            zoom: lerp(self.from.zoom, self.to.zoom, t),
            at: [lerp(self.from.at[0], self.to.at[0], t), lerp(self.from.at[1], self.to.at[1], t)],
        }
    }
}

/// The state the guards read: the camera's current shot and the graphic's interval.
///
/// A graphic runs in four eased phases so the framing holds while it is read:
/// re-aim the face camera-left (`AIM_FRAMES`), fade the box in (`FADE_FRAMES`), hold,
/// fade it out, then re-aim back. Camera beats wait until all of that is done.
#[derive(Clone, Copy, Debug)]
struct State {
    cam: Move,
    shot: Shot,
    pushed: bool,
    /// When the shot eases back to wide on its own.
    cam_due: Option<u32>,
    /// (shown at, hides at) of the current or most recent graphic.
    graphic: Option<(u32, u32)>,
    graphic_id: Option<GraphicId>,
}

impl State {
    fn new() -> State {
        let w = framing(Shot::Wide);
        State { cam: Move { from: w, to: w, start: 0, len: 0 }, shot: Shot::Wide, pushed: false, cam_due: None, graphic: None, graphic_id: None }
    }

    /// The frame at which the last graphic has fully cleared (box out, aim back).
    fn clear_at(&self) -> u32 {
        self.graphic.map_or(0, |(_, b)| b.saturating_add(FADE_FRAMES + AIM_FRAMES))
    }

    /// The first frame a hide may land on: reveal done, then `READ_FRAMES` fully visible.
    fn hide_from(&self) -> u32 {
        self.graphic.map_or(u32::MAX, |(a, _)| a.saturating_add(AIM_FRAMES + FADE_FRAMES + READ_FRAMES))
    }

    /// Whether a graphic is shown at `f` (not yet hidden by its beat or TTL).
    fn graphic_up(&self, f: u32) -> bool {
        self.graphic.is_some_and(|(a, b)| a <= f && f < b)
    }

    /// Whether the graphic still owns the frame at `f`: shown, fading or re-aiming.
    fn graphic_busy(&self, f: u32) -> bool {
        self.graphic.is_some() && f < self.clear_at()
    }

    /// The frame at which the current camera move (cut, push or TTL return) settles.
    fn still_at(&self) -> u32 {
        self.cam.start.saturating_add(self.cam.len)
    }

    /// Run the shot TTL up to frame `f`. A shot never expires under a graphic: the
    /// return waits until the graphic has cleared.
    fn expire(&mut self, f: u32) {
        let Some(due) = self.cam_due else { return };
        let due = if self.graphic.is_some_and(|(a, _)| a <= due) { due.max(self.clear_at()) } else { due };
        if due <= f && (self.shot != Shot::Wide || self.pushed) {
            self.cam = Move { from: self.cam.at(due), to: framing(Shot::Wide), start: due, len: RETURN_FRAMES };
            self.shot = Shot::Wide;
            self.pushed = false;
            self.cam_due = None;
        }
    }

    fn apply(&mut self, b: Beat) {
        let f = b.frame;
        match b.cue {
            Cue::CameraCut { name } => {
                let to = framing(name);
                self.cam = Move { from: to, to, start: f, len: 0 };
                self.shot = name;
                self.pushed = false;
            }
            Cue::CameraPushIn {} => {
                let from = self.cam.at(f);
                let to = pushed(self.shot);
                self.cam = Move { from, to, start: f, len: PUSH_FRAMES };
                self.pushed = true;
            }
            Cue::GraphicShow { id } => {
                self.graphic = Some((f, f.saturating_add(GRAPHIC_TTL)));
                self.graphic_id = Some(id);
            }
            Cue::GraphicHide {} => {
                if let Some((a, _)) = self.graphic {
                    self.graphic = Some((a, f));
                }
            }
        }
        if b.cue.is_camera() {
            let ttl = if self.shot == Shot::Medium && !self.pushed { MEDIUM_TTL } else { SHOT_TTL };
            self.cam_due = Some(f.saturating_add(ttl));
        }
    }

    fn program(&self, f: u32) -> Program {
        let cam = self.cam.at(f);
        let (aim, fade) = match self.graphic {
            Some((a, b)) if f >= a => {
                let ramp = |start: u32, len: u32| ease(f.saturating_sub(start) as f32 / len as f32) * (f >= start) as u8 as f32;
                let fade = ramp(a.saturating_add(AIM_FRAMES), FADE_FRAMES).min(1.0 - ramp(b, FADE_FRAMES));
                let aim = ramp(a, AIM_FRAMES).min(1.0 - ramp(b.saturating_add(FADE_FRAMES), AIM_FRAMES));
                (aim, fade)
            }
            _ => (0.0, 0.0),
        };
        let id = if fade > 0.0 { self.graphic_id } else { None };
        Program { zoom: cam.zoom, at: [lerp(cam.at[0], SHOULDER_X, aim), cam.at[1]], graphic: fade, id }
    }
}

/// Guards shared by the recording adapter and the replay. A journal replays only if every
/// beat would have been accepted live.
#[derive(Clone, Debug)]
pub struct Recorder {
    frames: u32,
    beats: Vec<Beat>,
    /// The last beat that counts toward the gap and the cap (every beat but a hide).
    counted: Option<u32>,
    count: usize,
    zooms: usize,
    state: State,
}

impl Recorder {
    /// `frames` is the take length: beats must land in 0..frames, at most `MAX_FRAMES`.
    pub fn new(frames: u32) -> Result<Recorder, String> {
        if frames == 0 || frames > MAX_FRAMES {
            return Err(format!("take length must be 1..={MAX_FRAMES} frames"));
        }
        Ok(Recorder { frames, beats: Vec::new(), counted: None, count: 0, zooms: 0, state: State::new() })
    }

    pub fn offer(&mut self, b: Beat) -> Result<(), String> {
        if b.frame >= self.frames {
            return Err(format!("frame {} is past the take (0..{})", b.frame, self.frames));
        }
        if let Some(last) = self.beats.last() {
            if b.frame <= last.frame {
                return Err(format!("frame {} is not after the last beat at frame {}", b.frame, last.frame));
            }
        }
        // A hide is cleanup: it neither checks nor restarts the gap, and costs no budget.
        let hide = matches!(b.cue, Cue::GraphicHide {});
        if let Some(last) = self.counted.filter(|_| !hide) {
            if b.frame < last.saturating_add(GAP) {
                return Err(format!("frame {} is under the {GAP}-frame gap after frame {last}", b.frame));
            }
        }
        if !hide && self.count >= MAX_BEATS {
            return Err(format!("this session already has {MAX_BEATS} beats"));
        }
        if b.cue.is_zoom() && self.zooms >= MAX_ZOOMS {
            return Err(format!("only {MAX_ZOOMS} push-in per session"));
        }
        let mut next = self.state;
        next.expire(b.frame);
        let f = b.frame;
        match b.cue {
            _ if b.cue.is_camera() && next.graphic_busy(f) => {
                return Err(format!("the graphic holds the framing until frame {}; hide it first or wait", next.clear_at()));
            }
            Cue::CameraCut { name } if name == next.shot && !next.pushed => return Err(format!("already on {}", shot_name(name))),
            Cue::CameraPushIn {} if next.pushed => return Err("already pushed in".into()),
            Cue::CameraPushIn {} if next.shot == Shot::Close => return Err("no push from close; push from wide or medium".into()),
            Cue::CameraPushIn {} if f < next.still_at() => {
                return Err(format!("the camera is still moving until frame {}", next.still_at()));
            }
            Cue::GraphicShow { .. } if next.graphic_busy(f) => return Err(format!("a graphic is up or clearing until frame {}", next.clear_at())),
            Cue::GraphicShow { .. } if next.pushed || next.shot == Shot::Close => {
                return Err("cut to wide or medium before showing a graphic".into());
            }
            Cue::GraphicShow { .. } if f < next.still_at() => {
                return Err(format!("the camera is still moving until frame {}", next.still_at()));
            }
            Cue::GraphicHide {} if !next.graphic_up(f) => return Err("no graphic is up".into()),
            Cue::GraphicHide {} if f < next.hide_from() => {
                return Err(format!("let the graphic be read; hide from frame {}", next.hide_from()));
            }
            _ => {}
        }
        next.apply(b);
        self.state = next;
        self.zooms += b.cue.is_zoom() as usize;
        if !hide {
            self.counted = Some(b.frame);
            self.count += 1;
        }
        self.beats.push(b);
        Ok(())
    }

    pub fn journal(&self) -> Journal {
        Journal { version: VERSION, fps: FPS, events: self.beats.clone() }
    }
}

fn shot_name(s: Shot) -> &'static str {
    match s {
        Shot::Wide => "wide",
        Shot::Medium => "medium",
        Shot::Close => "close",
    }
}

/// The executor: replays a checked journal into a `Program` per frame.
#[derive(Clone, Debug)]
pub struct Director {
    beats: Vec<Beat>,
}

impl Director {
    /// Check `j` with the same guards as the recording adapter.
    pub fn new(j: Journal, frames: u32) -> Result<Director, String> {
        if j.version != VERSION || j.fps != FPS {
            return Err(format!("director journal must be version {VERSION} at {FPS} fps"));
        }
        let mut r = Recorder::new(frames)?;
        for (i, b) in j.events.iter().enumerate() {
            r.offer(*b).map_err(|e| format!("director event {i}: {e}"))?;
        }
        Ok(Director { beats: j.events })
    }

    /// The framing and graphic at output frame `f`.
    pub fn at(&self, f: u32) -> Program {
        let mut s = State::new();
        for b in self.beats.iter().take_while(|b| b.frame <= f) {
            s.expire(b.frame);
            s.apply(*b);
        }
        s.expire(f.saturating_add(1));
        s.program(f)
    }
}

/// Re-aim and zoom `base` about the fixed lens so the face anchor lands at `p.at`.
pub fn aim(base: raster::Camera, p: Program, aspect: f32) -> raster::Camera {
    let raster::Projection::Perspective { fov_y_deg } = base.proj else { return base };
    let forward = (base.target - base.eye).normalize();
    let right = forward.cross(base.up).normalize();
    let up = right.cross(forward);
    let th = (0.5 * fov_y_deg.to_radians()).tan();
    let tw = th * aspect;
    let tangent = |at: [f32; 2], k: f32| ((at[0] - 0.5) * 2.0 * tw * k, (0.5 - at[1]) * 2.0 * th * k);
    let a = tangent(ANCHOR, 1.0);
    let o = tangent(p.at, p.zoom);
    let (cx, cy) = (a.0 - o.0, a.1 - o.1);
    raster::Camera {
        eye: base.eye,
        target: base.eye + forward + right * cx + up * cy,
        up: base.up,
        proj: raster::Projection::Perspective { fov_y_deg: 2.0 * (th * p.zoom).atan().to_degrees() },
    }
}

// ---------- the over-the-shoulder box ----------

const PANEL: [f32; 3] = [30.0, 77.0, 92.0];
const CREAM: [f32; 3] = [243.0, 233.0, 210.0];
const PINK: [f32; 3] = [232.0, 138.0, 154.0];
const INK: [f32; 3] = [38.0, 30.0, 34.0];

/// 5x7 glyphs, one row per byte, high bit on the left.
fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        '$' => [0b00100, 0b01111, 0b10100, 0b01110, 0b00101, 0b11110, 0b00100],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        ' ' => [0; 7],
        _ => panic!("no glyph for {c:?}"),
    }
}

struct Layer<'a> {
    rgba: &'a mut [u8],
    w: usize,
    h: usize,
    alpha: f32,
}

impl Layer<'_> {
    fn blend(&mut self, x: usize, y: usize, c: [f32; 3], a: f32) {
        if x >= self.w || y >= self.h {
            return;
        }
        let a = (a * self.alpha).clamp(0.0, 1.0);
        let i = (y * self.w + x) * 4;
        for k in 0..3 {
            let v = self.rgba[i + k] as f32;
            self.rgba[i + k] = (v + (c[k] - v) * a).round().clamp(0.0, 255.0) as u8;
        }
    }

    /// Antialiased rounded rectangle; `x0..x1` and `y0..y1` in pixels.
    fn rounded(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, c: [f32; 3], a: f32) {
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let (hx, hy) = ((x1 - x0) * 0.5 - r, (y1 - y0) * 0.5 - r);
        for y in (y0.floor().max(0.0) as usize)..(y1.ceil().max(0.0) as usize).min(self.h) {
            for x in (x0.floor().max(0.0) as usize)..(x1.ceil().max(0.0) as usize).min(self.w) {
                let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let (qx, qy) = (px.abs() - hx, py.abs() - hy);
                let d = Vec3::new(qx.max(0.0), qy.max(0.0), 0.0).length() + qx.max(qy).min(0.0) - r;
                let cover = (0.5 - d).clamp(0.0, 1.0);
                if cover > 0.0 {
                    self.blend(x, y, c, a * cover);
                }
            }
        }
    }

    fn text(&mut self, s: &str, x0: f32, y0: f32, px: f32, c: [f32; 3]) {
        for (i, ch) in s.chars().enumerate() {
            let rows = glyph(ch);
            for (gy, row) in rows.iter().enumerate() {
                for gx in 0..5 {
                    if row & (0b10000 >> gx) != 0 {
                        let x = x0 + (i * 6 + gx) as f32 * px;
                        let y = y0 + gy as f32 * px;
                        self.rounded(x, y, x + px, y + px, 0.0, c, 1.0);
                    }
                }
            }
        }
    }
}

fn text_width(s: &str, px: f32) -> f32 {
    (s.chars().count() * 6 - 1) as f32 * px
}

/// Box geometry in pixels: (x0, y0, x1, y1) before the slide.
pub fn graphic_rect(w: usize, h: usize) -> [f32; 4] {
    let (w, h) = (w as f32, h as f32);
    [0.645 * w, 0.10 * h, 0.945 * w, 0.47 * h]
}

/// Draw the over-the-shoulder box at coverage `t` (0 = absent, untouched pixels).
pub fn composite(rgba: &mut [u8], w: usize, h: usize, id: GraphicId, t: f32) {
    if t <= 0.0 {
        return;
    }
    match id {
        GraphicId::BargainBin => bargain_bin(rgba, w, h, t),
    }
}

fn bargain_bin(rgba: &mut [u8], w: usize, h: usize, t: f32) {
    let [x0, y0, x1, y1] = graphic_rect(w, h);
    let slide = (1.0 - t) * 0.03 * w as f32;
    let (x0, x1) = (x0 + slide, x1 + slide);
    let u = h as f32 / 720.0;
    let mut l = Layer { rgba, w, h, alpha: t };
    l.rounded(x0 + 6.0 * u, y0 + 8.0 * u, x1 + 6.0 * u, y1 + 8.0 * u, 18.0 * u, [10.0, 10.0, 12.0], 0.28);
    l.rounded(x0, y0, x1, y1, 18.0 * u, CREAM, 1.0);
    l.rounded(x0 + 4.0 * u, y0 + 4.0 * u, x1 - 4.0 * u, y1 - 4.0 * u, 15.0 * u, PANEL, 1.0);
    let mid = (x0 + x1) * 0.5;
    // Floor, so the caption never outgrows the box at small sizes (720p: 5 and 8).
    let small = (5.0 * u).floor().max(1.0);
    let big = (8.0 * u).floor().max(1.0);
    let mut y = y0 + 30.0 * u;
    l.text("TEMU", mid - text_width("TEMU", small) * 0.5, y, small, CREAM);
    y += 7.0 * small + 18.0 * u;
    l.text("SHITRAT", mid - text_width("SHITRAT", big) * 0.5, y, big, CREAM);
    y += 7.0 * big + 28.0 * u;
    let tw = text_width("$3.84", small);
    let (tx0, tx1) = (mid - tw * 0.5 - 14.0 * u, mid + tw * 0.5 + 14.0 * u);
    l.rounded(tx0, y - 9.0 * u, tx1, y + 7.0 * small + 9.0 * u, 8.0 * u, PINK, 1.0);
    l.text("$3.84", mid - tw * 0.5, y, small, INK);
}

// ---------- CLI ----------

fn line_schema() -> serde_json::Value {
    serde_json::json!({
        "line": schemars::schema_for!(Beat),
        "reply": {"accepted": "bool", "reason": "string, only when rejected"},
        "journal": schemars::schema_for!(Journal),
        "guards": {"version": GUARDS, "fps": FPS, "max_frames": MAX_FRAMES, "gap_frames": GAP,
            "max_beats": MAX_BEATS, "max_push_in": MAX_ZOOMS, "shot_ttl_frames": SHOT_TTL, "medium_ttl_frames": MEDIUM_TTL,
            "shot_return_frames": RETURN_FRAMES, "push_frames": PUSH_FRAMES, "push_factor": PUSH_FACTOR,
            "graphic_ttl_frames": GRAPHIC_TTL, "graphic_reveal_frames": AIM_FRAMES + FADE_FRAMES,
            "graphic_hide_from_show_plus": AIM_FRAMES + FADE_FRAMES + READ_FRAMES,
            "graphic_clear_frames": FADE_FRAMES + AIM_FRAMES},
        "free": "graphic_hide costs no budget and neither checks nor restarts the gap",
        "refusals": [
            "a frame past the take, or not after the previous beat",
            "under the 60-frame gap after the previous non-hide beat",
            "more than 8 non-hide beats, or a second push_in",
            "any cut or push from a graphic show until the graphic has cleared (hide or TTL, then 30 frames)",
            "camera_cut to the current unpushed shot",
            "camera_push_in when already pushed, from close, or while the camera is still moving",
            "graphic_show from close or a pushed shot, while the camera is still moving, or while a graphic is up or clearing",
            "graphic_hide with no graphic up, or before show + 45",
        ],
    })
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

/// Read JSONL beats from `input` and reply per line on `output`. `saved` runs after every
/// accepted beat with the journal so far, and once more at EOF if any beat was accepted.
pub fn record(
    frames: u32,
    input: impl BufRead,
    mut output: impl Write,
    mut saved: impl FnMut(&Journal) -> Result<(), String>,
) -> Result<Journal, String> {
    let mut r = Recorder::new(frames)?;
    for line in input.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let verdict = serde_json::from_str::<Beat>(&line).map_err(|e| e.to_string()).and_then(|b| r.offer(b));
        let accepted = verdict.is_ok();
        if accepted {
            saved(&r.journal())?;
        }
        let reply = match verdict {
            Ok(()) => serde_json::json!({"accepted": true}),
            Err(reason) => serde_json::json!({"accepted": false, "reason": reason}),
        };
        writeln!(output, "{reply}").and_then(|_| output.flush()).map_err(|e| e.to_string())?;
    }
    let j = r.journal();
    if !j.events.is_empty() {
        saved(&j)?;
    }
    Ok(j)
}

/// Write `j` to `out` durably: a fsynced sibling temp file, then a no-clobber link for the
/// first write and an atomic rename after that. A crash leaves either no journal (so a retry
/// can create it) or a complete journal of the beats accepted so far.
fn save(out: &Path, first: &mut bool, j: &Journal) -> Result<(), String> {
    let tmp = out.with_extension(format!("partial-{}", std::process::id()));
    let text = serde_json::to_string_pretty(j).map_err(|e| e.to_string())?;
    let mut f = std::fs::File::create_new(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let wrote = f.write_all(text.as_bytes()).and_then(|_| f.sync_all());
    let placed = wrote.and_then(|_| {
        if *first {
            std::fs::hard_link(&tmp, out).and_then(|_| std::fs::remove_file(&tmp))
        } else {
            std::fs::rename(&tmp, out)
        }
    });
    if let Err(e) = placed {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", out.display()));
    }
    *first = false;
    Ok(())
}

pub fn main(args: &[String]) -> i32 {
    let result: Result<(), String> = match args.first().map(String::as_str) {
        Some("tools") => {
            println!("{}", serde_json::to_string_pretty(&line_schema()).unwrap_or_default());
            Ok(())
        }
        Some("record") => (|| -> Result<(), String> {
            let frames: u32 = flag(args, "--frames")
                .and_then(|f| f.parse().ok())
                .filter(|f| (1..=MAX_FRAMES).contains(f))
                .ok_or(format!("record needs --frames N (the take length, 1..={MAX_FRAMES})"))?;
            let out = flag(args, "--out").ok_or("record needs --out NEW_JOURNAL.json")?;
            let path = Path::new(&out);
            if path.exists() {
                return Err(format!("{out} already exists; journals are never overwritten"));
            }
            let mut first = true;
            let stdin = std::io::stdin();
            let j = record(frames, stdin.lock(), std::io::stdout().lock(), |j| save(path, &mut first, j))?;
            eprintln!("{}", serde_json::json!({"journal": out, "events": j.events.len()}));
            Ok(())
        })(),
        _ => Err("usage: ratcam booth tools | ratcam booth record --frames N --out NEW_JOURNAL.json".into()),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{}", serde_json::json!({"error": {"code": "failed", "message": e}}));
            1
        }
    }
}

#[cfg(test)]
mod tests;
