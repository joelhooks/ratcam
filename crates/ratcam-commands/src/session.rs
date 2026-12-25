//! The editor session: undoable model, cameras, the fits library, history, activity log and
//! performance playback. Every mutation goes through [`Session::call`].

use crate::{CmdError, CmdResult, Effect, catalogue};
use ratcam_avatar::{RigParams, fits};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ViewKind {
    Persp,
    Front,
    Side,
    Top,
}

/// One viewport's camera. Sizes are in points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ViewCam {
    pub kind: ViewKind,
    pub size: [f32; 2],
    /// Orbit yaw/pitch (degrees) and distance, perspective only.
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    /// Pan in world units (screen right, screen up).
    pub pan: [f32; 2],
    /// Ortho half height in world units (zoom).
    pub half_h: f32,
}

impl ViewCam {
    pub fn new(kind: ViewKind, size: [f32; 2]) -> ViewCam {
        let half_h = match kind {
            ViewKind::Top => 1.05,
            _ => 1.15,
        };
        ViewCam { kind, size, yaw: 28.0, pitch: 10.0, dist: 6.2, pan: [0.0, 0.0], half_h }
    }
    pub fn reset(&mut self) {
        *self = ViewCam::new(self.kind, self.size);
    }
}

/// The undoable editor state.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub rig: RigParams,
    /// Blend-space puck (valence, arousal).
    pub emotion: (f32, f32),
    pub preset: Option<String>,
    pub wardrobe: fits::Wardrobe,
    /// The loaded character pack (character.load), if any.
    pub character: Option<String>,
    /// The 3D rig's coat colours (from the character's `coat` block, else the default).
    pub coat: ratcam_avatar::rat::Coat,
}

/// Display toggles (not undoable).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Display {
    pub wire: bool,
    pub gizmos: bool,
    /// Show the agent-activity strip.
    pub activity: bool,
    /// Advance time (procedural layers, performances).
    pub playing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Ui,
    Socket,
    Cli,
    Batch,
    Performance,
}

#[derive(Clone, Debug, Default)]
pub struct CallOpts {
    /// Merge consecutive undo steps with the same key (a slider drag is one step).
    pub coalesce: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Activity {
    pub seq: u64,
    pub source: Source,
    pub command: String,
    pub ok: bool,
    pub ms: f64,
    /// Set only on the call that created a history entry (not its coalesced edits).
    #[serde(skip)]
    pub undo_point: bool,
    /// The error, or a short form of the params.
    pub note: String,
}

/// One timed cue in a performance: run `command` with `params` at `t` seconds.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Cue {
    pub t: f64,
    pub command: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Clone, Debug)]
pub struct Playback {
    pub cues: Vec<Cue>,
    pub start: f64,
    pub next: usize,
    pub looped: bool,
    pub length: f64,
}

pub struct Session {
    pub model: Model,
    /// Optional, immutable runtime character. Never re-decode it per camera.
    pub(crate) avatar: Option<std::sync::Arc<ratcam_avatar::character::Character>>,
    speech: Option<std::sync::Arc<ratcam_avatar::speech::Track>>,
    pub views: Vec<ViewCam>,
    pub display: Display,
    pub lib: fits::Library,
    pub lib_dir: Option<PathBuf>,
    pub time: f64,
    pub undo: Vec<Model>,
    pub redo: Vec<Model>,
    last_coalesce: Option<(String, f64)>,
    pub activity: VecDeque<Activity>,
    seq: u64,
    pub playback: Option<Playback>,
    batch_depth: u32,
    /// Set when the model, cameras or display changed; the UI re-renders and clears it.
    pub dirty: bool,
    /// Wall clock for coalescing (seconds since start).
    clock: std::time::Instant,
    /// Live-camera controls (`live.*` commands); only `ratcam live` acts on them.
    pub live: crate::live::LiveCtl,
    pub(crate) gestures: crate::live::gestures::Player,
    pub(crate) motion: Option<ratcam_avatar::character::Motion>,
    /// Clearance for the built-in paws, set only while drawing a live frame.
    pub(crate) arm_jaw_deg: f32,
    /// Live booth direction. Only `ratcam live --booth SOCKET` sets it.
    pub(crate) booth: Option<crate::booth::stage::Stage>,
    /// The automatic setup shot. The booth, when on, owns the camera instead.
    pub(crate) setup: crate::booth::setup::Setup,
}

pub fn default_views() -> Vec<ViewCam> {
    vec![
        ViewCam::new(ViewKind::Persp, [500.0, 526.0]),
        ViewCam::new(ViewKind::Front, [558.0, 249.0]),
        ViewCam::new(ViewKind::Side, [276.0, 249.0]),
        ViewCam::new(ViewKind::Top, [276.0, 249.0]),
    ]
}

/// The fits library to load: the data root's `fits/`, else the repo example's (see `data`).
pub fn find_fits_dir() -> Option<PathBuf> {
    crate::data::fits_dir()
}

impl Session {
    pub fn new(lib_dir: Option<PathBuf>) -> Session {
        Self::init(lib_dir, true)
    }

    fn init(lib_dir: Option<PathBuf>, load_pack: bool) -> Session {
        let root = crate::data::root().0;
        let packs = root.join("characters");
        let selected = match std::env::var("RATCAM_GLB") {
            Ok(name) => (std::path::Path::new(&name).file_name() == Some(name.as_ref()))
                .then(|| (name.clone(), packs.join(name))),
            Err(_) if root.join("character.json").is_file() => Some(("default".into(), root)),
            Err(_) if packs.join("shitrat3d/character.json").is_file() =>
                Some(("shitrat3d".into(), packs.join("shitrat3d"))),
            _ => None,
        };
        let avatar = selected.as_ref().filter(|_| load_pack).and_then(|(_, dir)| {
            match ratcam_avatar::character::Character::load(dir) {
                Ok(asset) => Some(std::sync::Arc::new(asset)),
                Err(e) => { eprintln!("character unavailable, using procedural rig: {e}"); None }
            }
        });
        let speech = std::env::var_os("RATCAM_SPEECH_WAV").filter(|_| avatar.is_some()).and_then(|path| {
            match ratcam_avatar::speech::Track::load(std::path::Path::new(&path)) {
                Ok(track) => Some(std::sync::Arc::new(track)),
                Err(e) => { eprintln!("speech track unavailable: {e}"); None }
            }
        });
        let lib = fits::Library::load_with_meshes(lib_dir.as_deref(), avatar.is_some());
        let mut wardrobe = fits::Wardrobe::default();
        let _ = wardrobe.equip(&lib, "crown.circuit", 0);
        Session {
            model: Model { rig: RigParams::default(), emotion: (0.0, 0.0), preset: Some("neutral".into()), wardrobe, character: selected.map(|(name, _)| name).filter(|_| avatar.is_some()), coat: Default::default() },
            avatar,
            speech,
            views: default_views(),
            display: Display { wire: true, gizmos: true, activity: true, playing: true },
            lib,
            lib_dir,
            time: 0.6,
            undo: Vec::new(),
            redo: Vec::new(),
            last_coalesce: None,
            activity: VecDeque::new(),
            seq: 0,
            playback: None,
            batch_depth: 0,
            dirty: true,
            clock: std::time::Instant::now(),
            live: Default::default(),
            motion: None,
            arm_jaw_deg: 0.,
            gestures: Default::default(),
            booth: None,
            setup: Default::default(),
        }
    }

    pub fn mouth(&self) -> ratcam_avatar::speech::Mouth {
        if self.live.stats.running && (self.live.voice_at.is_some()
            || (self.live.voice_src == crate::live::VoiceSource::Play && self.live.playback.is_some()))
        {
            return self.live.shaped.unwrap_or_else(|| crate::live::loudness_mouth(self.live.stats.mouth));
        }
        self.speech.as_ref().map(|track| track.at(self.time)).unwrap_or_default()
    }

    /// The actual jaw and six viseme morphs, not the incoming acoustic cue.
    pub fn mouth_weights(&self) -> ratcam_avatar::speech::Mouth {
        let cue = self.mouth();
        self.avatar.as_ref().map_or(cue, |avatar| {
            avatar.speech_weights(&self.model.rig.pose(self.time), cue)
        })
    }

    /// A copy with the same model, cameras and library, for offscreen renders.
    pub fn clone_for_render(&self) -> Session {
        let mut s = Session::init(None, false);
        s.model = self.model.clone();
        s.avatar = self.avatar.clone();
        s.speech = self.speech.clone();
        s.views = self.views.clone();
        s.display = self.display;
        s.lib = self.lib.clone();
        s.lib_dir = self.lib_dir.clone();
        s.time = self.time;
        s
    }

    /// Run a command. The only way the editor state changes.
    pub fn call(&mut self, source: Source, name: &str, params: Value, opts: &CallOpts) -> CmdResult<Value> {
        let cat = catalogue::catalogue();
        let Some(cmd) = cat.iter().find(|c| c.name == name) else {
            let close: Vec<&str> = cat.iter().map(|c| c.name).filter(|n| n.split('.').next() == name.split('.').next()).collect();
            return Err(CmdError::new("unknown_command", format!("no command {name}"))
                .hint(if close.is_empty() { "ratcam commands list".to_string() } else { format!("did you mean one of: {}", close.join(", ")) }));
        };
        let start = std::time::Instant::now();
        let note = short(&params);
        let before = self.model.clone();
        let r = (cmd.run)(self, params);
        if cmd.effect != Effect::Read {
            self.dirty = true;
        }
        let mut undo_point = false;
        if r.is_ok() && cmd.undoable && self.batch_depth == 0 && self.model != before {
            let now = self.clock.elapsed().as_secs_f64();
            let merge = match (&opts.coalesce, &self.last_coalesce) {
                (Some(k), Some((lk, at))) => k == lk && now - at < 1.5,
                _ => false,
            };
            if !merge {
                undo_point = true;
                self.undo.push(before);
                if self.undo.len() > 500 {
                    self.undo.remove(0);
                }
            }
            self.redo.clear();
            self.last_coalesce = opts.coalesce.clone().map(|k| (k, now));
        }
        if name != "commands.list" && name != "commands.describe" && name != "live.voice" && name != "live.listen" && name != "live.status" && name != "live.call" && !name.starts_with("booth.") {
            self.seq += 1;
            self.activity.push_front(Activity {
                seq: self.seq,
                undo_point,
                source: if self.batch_depth > 0 && source != Source::Performance { Source::Batch } else { source },
                command: name.to_string(),
                ok: r.is_ok(),
                ms: start.elapsed().as_secs_f64() * 1000.0,
                note: match &r {
                    Err(e) => e.to_string(),
                    Ok(_) => note,
                },
            });
            self.activity.truncate(64);
        }
        r
    }

    /// Run a list of commands as one atomic, single-undo-step change.
    pub fn batch(&mut self, source: Source, cmds: &[(String, Value)]) -> CmdResult<Vec<Value>> {
        let saved = self.model.clone();
        self.batch_depth += 1;
        let mut out = Vec::new();
        for (i, (name, params)) in cmds.iter().enumerate() {
            if name == "batch" {
                self.batch_depth -= 1;
                self.model = saved;
                return Err(CmdError::new("invalid_params", format!("command {i}: batch can't nest")));
            }
            match self.call(source, name, params.clone(), &CallOpts::default()) {
                Ok(v) => out.push(v),
                Err(e) => {
                    self.batch_depth -= 1;
                    self.model = saved;
                    return Err(CmdError { message: format!("command {i} ({name}) failed, batch rolled back: {}", e.message), ..e });
                }
            }
        }
        self.batch_depth -= 1;
        Ok(out)
    }

    /// Advance time by `dt` seconds (when playing) and fire due performance cues.
    pub fn tick(&mut self, dt: f64) {
        if !self.display.playing {
            return;
        }
        self.time += dt.clamp(0.0, 0.1);
        self.dirty = true;
        let Some(mut pb) = self.playback.take() else { return };
        let mut elapsed = self.time - pb.start;
        if pb.looped && pb.length > 0.0 && elapsed > pb.length {
            pb.start += pb.length;
            pb.next = 0;
            elapsed = self.time - pb.start;
        }
        while pb.next < pb.cues.len() && pb.cues[pb.next].t <= elapsed {
            let c = pb.cues[pb.next].clone();
            pb.next += 1;
            let _ = self.call(Source::Performance, &c.command, c.params, &CallOpts::default());
        }
        if pb.next < pb.cues.len() || pb.looped {
            self.playback = Some(pb);
        }
    }

    pub fn undo_step(&mut self) -> bool {
        match self.undo.pop() {
            Some(m) => {
                self.redo.push(std::mem::replace(&mut self.model, m));
                self.last_coalesce = None;
                true
            }
            None => false,
        }
    }
    pub fn redo_step(&mut self) -> bool {
        match self.redo.pop() {
            Some(m) => {
                self.undo.push(std::mem::replace(&mut self.model, m));
                self.last_coalesce = None;
                true
            }
            None => false,
        }
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.len() > 90 { format!("{}…", &s[..s.char_indices().take_while(|(i, _)| *i < 88).last().map(|(i, _)| i).unwrap_or(0)]) } else { s }
}
