//! Every command, with its typed params and result. Doc comments on the types become the
//! JSON Schema descriptions, so keep them accurate: the rat-stack cartridge is generated from them.

use crate::session::{Activity, Cue, Display, Playback, Session, Source, ViewCam, ViewKind};
use crate::{CmdError, Command, CommandInfo, Effect, command, render};
use ratcam_avatar::emotion::{self, PRESETS};
use ratcam_avatar::rig::Pose;
use ratcam_avatar::{RigParams, Vec3, fits, raster, rat};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub fn catalogue() -> &'static [Command] {
    static CAT: OnceLock<Vec<Command>> = OnceLock::new();
    CAT.get_or_init(build)
}

// ---------- shared types ----------

/// No parameters.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoParams {}

/// A worn item.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct WornInfo {
    pub id: String,
    pub variant: String,
    pub socket: String,
    pub locked: bool,
}

/// The wardrobe after a change.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct WornChange {
    pub worn: Vec<WornInfo>,
    /// Items this change took off (slot conflicts, broken requirements).
    pub removed: Vec<String>,
    /// Non-fatal problems (outfit items that couldn't go on).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn worn_info(s: &Session) -> Vec<WornInfo> {
    s.model
        .wardrobe
        .worn
        .iter()
        .map(|w| {
            let item = s.lib.items.get(&w.item);
            WornInfo {
                id: w.item.clone(),
                variant: item.and_then(|i| i.variants.get(w.variant)).map(|v| v.id.clone()).unwrap_or_default(),
                socket: item.map(|i| i.socket.name().to_string()).unwrap_or_default(),
                locked: s.model.wardrobe.locked.contains(&w.item),
            }
        })
        .collect()
}

fn change(s: &Session, removed: Vec<String>) -> WornChange {
    WornChange { worn: worn_info(s), removed, warnings: vec![] }
}

fn fit_err(e: String) -> CmdError {
    let code = if e.contains("locked") {
        "locked"
    } else if e.contains("needs") {
        "requires"
    } else if e.contains("no item") {
        "not_found"
    } else {
        "conflict"
    };
    let hint = match code {
        "locked" => "unlock it first: fit.lock {id, locked: false}",
        "requires" => "equip the required item first, or use batch",
        "not_found" => "fits.list shows every item id",
        _ => "unequip the other item, or add a coexists rule to one item's file",
    };
    CmdError::new(code, e).hint(hint)
}

// ---------- commands.* ----------

/// List the catalogue.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// Include each command's params and result JSON Schemas.
    #[serde(default)]
    pub schemas: bool,
    /// Only commands with this effect.
    #[serde(default)]
    pub effect: Option<Effect>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DescribeParams {
    /// Command name, e.g. "rig.set".
    pub name: String,
}

// ---------- rig.* ----------

/// Rig values to change; omitted fields keep their value. Angles are degrees.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RigPatch {
    /// Add to the current values instead of replacing them.
    #[serde(default)]
    pub relative: bool,
    pub head_yaw: Option<f32>,
    pub head_pitch: Option<f32>,
    pub head_roll: Option<f32>,
    /// Eye aim yaw, degrees (-40..40).
    pub gaze_yaw: Option<f32>,
    /// Eye aim pitch, degrees (-35..35).
    pub gaze_pitch: Option<f32>,
    /// How much the head follows the gaze, 0..1.
    pub head_follow: Option<f32>,
    /// Eyelid closure 0 (open)..1 (shut).
    pub lids: Option<f32>,
    /// -1 (swung back)..1 (cupped forward).
    pub ear_rotate: Option<f32>,
    /// 0..1, pinned back.
    pub ear_flatten: Option<f32>,
    /// -1 (back)..1 (forward).
    pub whisker_sweep: Option<f32>,
    /// 0 (bunched)..1 (spread).
    pub whisker_fan: Option<f32>,
    /// Fast whisker oscillation amplitude 0..1.
    pub whisking: Option<f32>,
    pub nose_twitch: Option<f32>,
    pub jaw_open: Option<f32>,
    /// Tooth-grinding (happy rat) amplitude 0..1.
    pub bruxing: Option<f32>,
    pub eye_boggle: Option<f32>,
    pub cheek_puff: Option<f32>,
    /// Built-in rat only. Rat's left (picture right): forearm lift from desk, 0..1.
    pub arm_l_raise: Option<f32>,
    /// Built-in rat only. Rat's left (picture right): reach, -1 (in front of chest) .. 1 (wide).
    pub arm_l_out: Option<f32>,
    /// Built-in rat only. Rat's left (picture right): palm twist, -1..1.
    pub arm_l_turn: Option<f32>,
    /// Built-in rat only. Rat's left (picture right): wrist bend down to up, -1..1.
    pub paw_l_bend: Option<f32>,
    /// Built-in rat only. Rat's left (picture right): finger curl, 0..1.
    pub paw_l_curl: Option<f32>,
    /// Built-in rat only. Rat's right (picture left): forearm lift from desk, 0..1.
    pub arm_r_raise: Option<f32>,
    /// Built-in rat only. Rat's right (picture left): reach, -1 (in front of chest) .. 1 (wide).
    pub arm_r_out: Option<f32>,
    /// Built-in rat only. Rat's right (picture left): palm twist, -1..1.
    pub arm_r_turn: Option<f32>,
    /// Built-in rat only. Rat's right (picture left): wrist bend down to up, -1..1.
    pub paw_r_bend: Option<f32>,
    /// Built-in rat only. Rat's right (picture left): finger curl, 0..1.
    pub paw_r_curl: Option<f32>,
    /// Show both built-in arms (default true). Does not affect character packs.
    pub show_arms: Option<bool>,
    pub auto_blink: Option<bool>,
}

fn apply_patch(r: &mut RigParams, p: &RigPatch) {
    macro_rules! f {
        ($($n:ident: $lo:expr, $hi:expr);*) => {$(
            if let Some(v) = p.$n {
                let base = if p.relative { r.$n } else { 0.0 };
                r.$n = (base + v).clamp($lo, $hi);
            }
        )*};
    }
    f!(head_yaw: -60.0, 60.0; head_pitch: -45.0, 45.0; head_roll: -45.0, 45.0;
       gaze_yaw: -40.0, 40.0; gaze_pitch: -35.0, 35.0; head_follow: 0.0, 1.0; lids: 0.0, 1.0;
       ear_rotate: -1.0, 1.0; ear_flatten: 0.0, 1.0; whisker_sweep: -1.0, 1.0; whisker_fan: 0.0, 1.0;
       whisking: 0.0, 1.0; nose_twitch: 0.0, 1.0; jaw_open: 0.0, 1.0; bruxing: 0.0, 1.0;
       eye_boggle: 0.0, 1.0; cheek_puff: 0.0, 1.0;
       arm_l_raise: 0.0, 1.0;
       arm_l_out: -1.0, 1.0;
       arm_l_turn: -1.0, 1.0;
       paw_l_bend: -1.0, 1.0;
       paw_l_curl: 0.0, 1.0;
       arm_r_raise: 0.0, 1.0;
       arm_r_out: -1.0, 1.0;
       arm_r_turn: -1.0, 1.0;
       paw_r_bend: -1.0, 1.0;
       paw_r_curl: 0.0, 1.0);
    if let Some(show) = p.show_arms {
        r.show_arms = show;
    }
    if let Some(b) = p.auto_blink {
        r.auto_blink = b;
    }
}

/// Controls plus the evaluated pose at the current time.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct RigState {
    pub rig: RigParams,
    pub pose: Pose,
    pub time: f64,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectParams {
    /// Evaluate at this time (seconds) instead of now; doesn't change the session.
    #[serde(default)]
    pub t: Option<f64>,
}

/// A socket's world frame.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Frame {
    pub pos: [f32; 3],
    pub x: [f32; 3],
    pub y: [f32; 3],
    pub z: [f32; 3],
}

/// A worn item's world bounding box.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ItemBox {
    pub id: String,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Numbers to verify a pose without looking: points, unit directions, socket frames, item boxes.
/// World frame: +Y up, +Z out of the rat's face at rest, +X the rat's left.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Inspect {
    pub time: f64,
    pub pose: Pose,
    /// eye_l, eye_r, lid_l_edge, lid_r_edge, ear_l_tip, ear_r_tip, jaw_tip, nose_tip.
    pub marks: BTreeMap<String, [f32; 3]>,
    /// gaze_l, gaze_r, ear_l_normal, ear_r_normal, head_forward (unit vectors).
    pub dirs: BTreeMap<String, [f32; 3]>,
    pub sockets: BTreeMap<String, Frame>,
    pub items: Vec<ItemBox>,
    pub triangles: usize,
}

pub fn inspect(s: &Session, t: Option<f64>) -> Inspect {
    let time = t.unwrap_or(s.time);
    let pose = s.model.rig.pose(time);
    let mut scene = ratcam_avatar::mesh::Scene::default();
    let sockets = render::body(s, &pose, rat::Overlays::default(), &mut scene);
    let boxes = fits::build_fits_report(&s.lib, &s.model.wardrobe, &sockets, &mut scene);
    let a = |v: Vec3| [v.x, v.y, v.z];
    Inspect {
        time,
        pose,
        marks: sockets.marks().iter().map(|(k, v)| (k.to_string(), a(*v))).collect(),
        dirs: sockets.dirs().iter().map(|(k, v)| (k.to_string(), a(*v))).collect(),
        sockets: sockets
            .0
            .iter()
            .map(|(k, m)| {
                (
                    k.name().to_string(),
                    Frame {
                        pos: a(m.transform_point3(Vec3::ZERO)),
                        x: a(m.transform_vector3(Vec3::X).normalize()),
                        y: a(m.transform_vector3(Vec3::Y).normalize()),
                        z: a(m.transform_vector3(Vec3::Z).normalize()),
                    },
                )
            })
            .collect(),
        items: boxes.into_iter().map(|(id, lo, hi)| ItemBox { id, min: a(lo), max: a(hi) }).collect(),
        triangles: scene.triangles(),
    }
}

// ---------- expression / emotion / gaze ----------

/// Expression preset id.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum ExpressionId {
    Neutral,
    EyeContact,
    Thinking,
    HappyBruxing,
    CuriousWhisking,
    EarsBackAnnoyed,
    SmugCrownAdjust,
}

impl ExpressionId {
    pub fn id(self) -> &'static str {
        match self {
            ExpressionId::Neutral => "neutral",
            ExpressionId::EyeContact => "eye-contact",
            ExpressionId::Thinking => "thinking",
            ExpressionId::HappyBruxing => "happy-bruxing",
            ExpressionId::CuriousWhisking => "curious-whisking",
            ExpressionId::EarsBackAnnoyed => "ears-back-annoyed",
            ExpressionId::SmugCrownAdjust => "smug-crown-adjust",
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpressionParams {
    pub preset: ExpressionId,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ExpressionInfo {
    pub id: String,
    pub label: String,
    pub valence: f32,
    pub arousal: f32,
    pub rig: RigParams,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmotionParams {
    /// -1 (negative)..1 (positive).
    pub valence: f32,
    /// -1 (calm)..1 (excited).
    pub arousal: f32,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct EmotionState {
    pub valence: f32,
    pub arousal: f32,
    pub rig: RigParams,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GazeParams {
    /// World point to look at.
    #[serde(default)]
    pub point: Option<[f32; 3]>,
    /// Look into this viewport's camera (eye contact with it).
    #[serde(default)]
    pub view: Option<ViewKind>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct GazeResult {
    pub gaze_yaw: f32,
    pub gaze_pitch: f32,
    /// True when the target was outside the eye's range and got clamped.
    pub clamped: bool,
}

// ---------- fit.* / outfit.* ----------

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ItemInfo {
    pub id: String,
    pub name: String,
    pub socket: String,
    pub slots: Vec<String>,
    pub tags: Vec<String>,
    pub conflicts: Vec<String>,
    pub requires: Vec<String>,
    pub coexists: Vec<String>,
    pub variants: Vec<String>,
    /// "recipe" or the mesh file path.
    pub mesh: String,
    pub worn: bool,
    pub locked: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct OutfitInfo {
    pub name: String,
    pub items: Vec<(String, String)>,
    pub locked: Vec<String>,
}

/// A problem in the fits library, with what to do about it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct FitIssue {
    /// File name or item id.
    pub file: String,
    pub message: String,
    pub hint: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct FitList {
    /// The directory items load from (none: built-ins only).
    pub dir: Option<String>,
    pub items: Vec<ItemInfo>,
    pub outfits: Vec<OutfitInfo>,
    pub errors: Vec<FitIssue>,
    pub sockets: Vec<String>,
}

pub fn validate(lib: &fits::Library) -> Vec<FitIssue> {
    let mut out: Vec<FitIssue> = lib
        .errors
        .iter()
        .map(|e| {
            let (file, msg) = e.split_once(": ").unwrap_or(("?", e));
            FitIssue {
                file: file.into(),
                message: msg.into(),
                hint: "fix the RON at the line:col shown; fields, shapes and sockets are in examples/data/fits/README.md".into(),
            }
        })
        .collect();
    let ids: Vec<&String> = lib.items.keys().collect();
    let near = |x: &str| -> String {
        let stem = x.split('.').next().unwrap_or(x);
        let c: Vec<&str> = ids.iter().filter(|i| i.starts_with(stem) || i.contains(x)).map(|s| s.as_str()).collect();
        if c.is_empty() { "fits.list shows every id".into() } else { format!("did you mean {}?", c.join(", ")) }
    };
    for it in lib.items.values() {
        if it.variants.is_empty() {
            out.push(FitIssue { file: it.id.clone(), message: "no variants".into(), hint: "add Variant(id: \"default\", base: (r, g, b))".into() });
        }
        let parts = match &it.mesh {
            fits::MeshSource::Recipe(p) => p,
            fits::MeshSource::File { fallback, .. } => fallback,
        };
        if parts.is_empty() {
            out.push(FitIssue { file: it.id.clone(), message: "mesh has no parts".into(), hint: "add at least one Part(shape: ...)".into() });
        }
        for r in it.requires.iter().chain(it.conflicts.iter()).chain(it.coexists.iter()) {
            if !r.starts_with("tag:") && !r.starts_with("slot:") && !lib.items.contains_key(r) {
                out.push(FitIssue { file: it.id.clone(), message: format!("rule names unknown item {r}"), hint: near(r) });
            }
        }
    }
    for o in &lib.outfits {
        for (id, var) in &o.items {
            match lib.items.get(id) {
                None => out.push(FitIssue { file: format!("outfit {}", o.name), message: format!("unknown item {id}"), hint: near(id) }),
                Some(it) if !var.is_empty() && !it.variants.iter().any(|v| &v.id == var) => out.push(FitIssue {
                    file: format!("outfit {}", o.name),
                    message: format!("{id} has no variant {var}"),
                    hint: format!("variants: {}", it.variants.iter().map(|v| v.id.as_str()).collect::<Vec<_>>().join(", ")),
                }),
                _ => {}
            }
        }
    }
    out
}

pub fn fit_list(s: &Session) -> FitList {
    FitList {
        dir: s.lib_dir.as_ref().map(|p| p.display().to_string()),
        items: s
            .lib
            .items
            .values()
            .map(|i| ItemInfo {
                id: i.id.clone(),
                name: i.name.clone(),
                socket: i.socket.name().into(),
                slots: i.slots.clone(),
                tags: i.tags.clone(),
                conflicts: i.conflicts.clone(),
                requires: i.requires.clone(),
                coexists: i.coexists.clone(),
                variants: i.variants.iter().map(|v| v.id.clone()).collect(),
                mesh: match &i.mesh {
                    fits::MeshSource::Recipe(_) => "recipe".into(),
                    fits::MeshSource::File { path, .. } => path.clone(),
                },
                worn: s.model.wardrobe.is_worn(&i.id),
                locked: s.model.wardrobe.locked.contains(&i.id),
            })
            .collect(),
        outfits: s.lib.outfits.iter().map(|o| OutfitInfo { name: o.name.clone(), items: o.items.clone(), locked: o.locked.clone() }).collect(),
        errors: validate(&s.lib),
        sockets: rat::Socket::ALL.iter().map(|k| k.name().to_string()).collect(),
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EquipParams {
    pub id: String,
    /// Variant id; omitted keeps the current one (or the first).
    #[serde(default)]
    pub variant: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdParams {
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LockParams {
    pub id: String,
    pub locked: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RandomParams {
    /// Same seed, same fit.
    #[serde(default)]
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NameParams {
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct SavedOutfit {
    /// Written file, or none when no fits directory exists (kept in memory).
    pub path: Option<String>,
    pub outfit: OutfitInfo,
}

// ---------- camera / display / time / performance / snapshot / history ----------

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraParams {
    pub view: ViewKind,
    #[serde(default)]
    pub reset: bool,
    pub yaw: Option<f32>,
    pub pitch: Option<f32>,
    pub dist: Option<f32>,
    pub pan: Option<[f32; 2]>,
    pub half_h: Option<f32>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DisplayParams {
    pub wire: Option<bool>,
    pub gizmos: Option<bool>,
    /// Show the agent-activity strip.
    pub activity: Option<bool>,
    /// Advance time (procedural layers and performances).
    pub playing: Option<bool>,
}

/// Meter input: `level` (0..1) or `db` (dBFS; gated below -44, full at -12).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoiceParams {
    pub level: Option<f32>,
    pub db: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SpeechLevelParams {
    /// Playback only: five fractional band powers and trailing rise in dB.
    pub bands: Option<[f32; 6]>,
    pub level: Option<f32>,
    pub db: Option<f32>,
    /// Omit for the OBS meter. Use play for levels timed by the playback bridge.
    #[serde(default)]
    pub src: crate::live::VoiceSource,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct VoiceResult {
    pub level: f32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BoothCall {
    /// Opaque per-call id from the trusted call monitor.
    call: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CallParams {
    /// Opaque per-call id, 16 to 128 letters, digits, _ or -. Never a name or number.
    call: String,
    /// True while the call is up, at least every 15 s. False when it ends.
    up: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BoothCue {
    call: String,
    /// Frames since the call opened, as admitted by the bridge.
    frame: u32,
    cue: crate::booth::Cue,
}

impl BoothCue {
    fn beat(&self) -> crate::booth::Beat {
        crate::booth::Beat { frame: self.frame, cue: self.cue }
    }
}

fn booth(s: &mut Session) -> Result<&mut crate::booth::stage::Stage, CmdError> {
    s.booth.as_mut().ok_or_else(|| CmdError::new("unavailable", "the live booth is off").hint("start with ratcam live --booth SOCKET"))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GestureParams {
    name: crate::live::gestures::Gesture,
}

/// Live camera tuning; omitted fields stay as they are.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LiveSetParams {
    /// Prefer play while fresh (150 ms), or use only the meter (default).
    pub voice_src: Option<crate::live::VoiceSource>,
    /// Shape playback mouth levels independently of gesture accents.
    pub articulate: Option<bool>,
    /// Shift weight into a listening hold, releasing as attention returns.
    pub weight_shift: Option<bool>,
    /// Move the talking blink into a sustained gap in speech.
    pub gap_blink: Option<bool>,
    /// Let the ears trail the dip of a spoken paw beat.
    pub ear_overlap: Option<bool>,
    /// Look aside on a gap blink and down on the first caller pause.
    pub gaze_breaks: Option<bool>,
    /// Shape speech from fresh playback bands, falling back to loudness.
    pub sound_shapes: Option<bool>,
    /// Tighten the avatar shot without moving the eye-contact point.
    pub close_frame: Option<bool>,
    /// Reflect one soft window in wet eyes on the Metal renderer.
    pub soft_window: Option<bool>,
    /// Follow live playback with the v4 muzzle shapes and whisker fan.
    pub muzzle_follow: Option<bool>,
    /// Spread muzzle nose attacks over two frames, without delaying the jaw.
    pub ease_nose: Option<bool>,
    /// Plant empty paws and flex fingers on compatible eye-contact packs.
    pub paw_weight: Option<bool>,
    /// Carry both wrists through the return and spread the pads under load.
    pub paw_cushion: Option<bool>,
    /// Light groom fibres and thin skin on compatible packs (Metal).
    pub fibre_light: Option<bool>,
    /// Use moving lip shadows, mouth depth and matte skin with fibre_light.
    pub soft_mouth: Option<bool>,
    /// Apply photographic focus, exposure and seeded grain to the Metal daylight feed.
    pub photo_camera: Option<bool>,
    /// Use baked window visibility and indirect room light with compatible photographic packs.
    pub room_light: Option<bool>,
    /// Cool and reduce indirect facial coat light with room lighting enabled.
    pub face_fill: Option<bool>,
    /// Cut to medium on the rat's first phrase of each `live.call`, then ease back to wide.
    /// Needs acting and close_frame, and nothing worn. Switched on, it starts with the next call.
    pub setup_shot: Option<bool>,
    /// Compare the live acting layer with legacy idle on the same camera.
    pub acting: Option<bool>,
    /// Reduce idle drift and let the ears and wrists settle after the head and arms.
    pub quiet_holds: Option<bool>,
    /// Relax one wrist and refocus when the caller resumes during a quiet hold.
    pub refocus: Option<bool>,
    /// Blink before the nod that follows a refocused caller phrase.
    pub listening_blink: Option<bool>,
    /// Accent stressed syllables with alternating paw beats.
    pub talking_gestures: Option<bool>,
    /// Idle life: random blinks, eye contact with the lens, look-aways, head sway.
    pub idle: Option<bool>,
    /// Occasional glances away from the lens (needs idle).
    pub look_aways: Option<bool>,
    /// Voice level to jaw gain.
    pub mouth_gain: Option<f32>,
    /// Flat background [r,g,b] 0..1 (sets top and bottom).
    pub bg: Option<[f32; 3]>,
    /// Chroma-key green background (true) or the default studio gradient (false).
    pub chroma: Option<bool>,
    pub bg_top: Option<[f32; 3]>,
    pub bg_bottom: Option<[f32; 3]>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeParams {
    /// Seconds. Procedural layers (blink, bruxing, twitch) are functions of time.
    pub t: f64,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct TimeState {
    pub time: f64,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PerformanceParams {
    /// Timed commands. Give `cues` or `path`.
    #[serde(default)]
    pub cues: Option<Vec<Cue>>,
    /// A JSON file: {"cues": [...]} or a bare array of cues.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub looped: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct PerformanceState {
    pub playing: bool,
    pub cues: usize,
    pub length: f64,
    pub next: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SnapshotParams {
    /// Output PNG path.
    pub path: String,
    /// One view; omitted renders all four tiled 2x2.
    #[serde(default)]
    pub view: Option<ViewKind>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Time to evaluate at (seconds); default now.
    #[serde(default)]
    pub t: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Snapshot {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WindowCaptureParams {
    /// Output PNG path (absolute; the CLI absolutizes relative paths).
    pub path: String,
    /// Crop `[x, y, width, height]` in window points; omitted captures the whole window.
    #[serde(default)]
    pub rect: Option<[f32; 4]>,
}

/// A capture of the live window's presented frame (what's on screen, minus OS chrome such as
/// the macOS traffic lights).
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct WindowCapture {
    pub path: String,
    /// Device pixels.
    pub width: u32,
    pub height: u32,
    /// Device pixels per point.
    pub scale: f32,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DataInitParams {
    /// Example root to copy from; default: the repo's examples/data.
    #[serde(default)]
    pub from: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct DataInit {
    pub root: String,
    pub from: String,
    pub copied: Vec<String>,
    /// Existing files and models/weights/caches, which are never copied.
    pub skipped: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct CharacterLoaded {
    pub character: crate::data::CharacterInfo,
    /// Whether character.json had a `coat` block for the 3D rig.
    pub coat_applied: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct HistoryState {
    /// Whether this call moved the model.
    pub changed: bool,
    pub undo: usize,
    pub redo: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchItem {
    pub command: String,
    #[serde(default)]
    pub params: Value,
}

/// Run commands in order as one atomic change (one undo step). Any failure rolls back.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchParams {
    pub commands: Vec<BatchItem>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct BatchResult {
    pub results: Vec<Value>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct StateDump {
    pub rig: RigParams,
    pub pose: Pose,
    pub valence: f32,
    pub arousal: f32,
    pub preset: Option<String>,
    pub worn: Vec<WornInfo>,
    pub views: Vec<ViewCam>,
    pub display: Display,
    pub time: f64,
    pub undo: usize,
    pub redo: usize,
    pub performance: Option<PerformanceState>,
    pub fits_dir: Option<String>,
    pub fit_errors: usize,
    pub character: Option<String>,
    pub data_root: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ActivityParams {
    /// Most recent first; default 20.
    #[serde(default)]
    pub limit: Option<usize>,
}

fn perf_state(s: &Session) -> Option<PerformanceState> {
    s.playback.as_ref().map(|p| PerformanceState { playing: s.display.playing, cues: p.cues.len(), length: p.length, next: p.next })
}

pub fn dump(s: &Session) -> StateDump {
    StateDump {
        rig: s.model.rig,
        pose: s.model.rig.pose(s.time),
        valence: s.model.emotion.0,
        arousal: s.model.emotion.1,
        preset: s.model.preset.clone(),
        worn: worn_info(s),
        views: s.views.clone(),
        display: s.display,
        time: s.time,
        undo: s.undo.len(),
        redo: s.redo.len(),
        performance: perf_state(s),
        fits_dir: s.lib_dir.as_ref().map(|p| p.display().to_string()),
        fit_errors: validate(&s.lib).len(),
        character: s.model.character.clone(),
        data_root: crate::data::root().0.display().to_string(),
    }
}

fn view_index(s: &Session, k: ViewKind) -> usize {
    s.views.iter().position(|v| v.kind == k).unwrap_or(0)
}

pub fn apply_expression(s: &mut Session, id: ExpressionId) -> RigParams {
    let p = PRESETS.iter().find(|p| p.id == id.id()).expect("preset table matches ExpressionId");
    let rig = s.model.rig;
    s.model.rig = RigParams {
        arm_l_raise: rig.arm_l_raise,
        arm_l_out: rig.arm_l_out,
        arm_l_turn: rig.arm_l_turn,
        paw_l_bend: rig.paw_l_bend,
        paw_l_curl: rig.paw_l_curl,
        arm_r_raise: rig.arm_r_raise,
        arm_r_out: rig.arm_r_out,
        arm_r_turn: rig.arm_r_turn,
        paw_r_bend: rig.paw_r_bend,
        paw_r_curl: rig.paw_r_curl,
        show_arms: rig.show_arms,
        ..(p.make)()
    };
    s.model.emotion = p.va;
    s.model.preset = Some(p.id.into());
    if id == ExpressionId::SmugCrownAdjust && !s.model.wardrobe.is_worn("crown.circuit") {
        let _ = s.model.wardrobe.equip(&s.lib, "crown.circuit", 0);
    }
    s.model.rig
}

fn build() -> Vec<Command> {
    use Effect::*;
    vec![
        command("commands.list", Read, false, "List every command with its effect label; `schemas: true` adds params/result JSON Schemas.", |_s, p: ListParams| {
            Ok(catalogue().iter().filter(|c| p.effect.is_none_or(|e| e == c.effect)).map(|c| c.info(p.schemas)).collect::<Vec<CommandInfo>>())
        }),
        command("commands.describe", Read, false, "One command's description, effect and params/result JSON Schemas.", |_s, p: DescribeParams| {
            catalogue().iter().find(|c| c.name == p.name).map(|c| c.info(true)).ok_or_else(|| CmdError::new("unknown_command", format!("no command {}", p.name)).hint("ratcam commands list"))
        }),
        command("state.dump", Read, false, "The whole editor state: rig, pose, emotion, preset, worn fits, cameras, display, time, history depth.", |s, _: NoParams| Ok(dump(s))),
        command("rig.get", Read, false, "Current rig controls and the evaluated pose (controls plus procedural layers) at the current time.", |s, _: NoParams| {
            Ok(RigState { rig: s.model.rig, pose: s.model.rig.pose(s.time), time: s.time })
        }),
        command("rig.inspect", Read, false, "Measure the posed rat: eye centres and gaze directions, lid edges, ear tips and normals, jaw and nose tips, socket frames and worn items' bounding boxes. For verifying a pose numerically.", |s, p: InspectParams| Ok(inspect(s, p.t))),
        command("rig.set", Edit, true, "Set (or with `relative: true`, nudge) any rig controls; values clamp to their ranges. Clears the active preset.", |s, p: RigPatch| {
            apply_patch(&mut s.model.rig, &p);
            s.model.preset = None;
            Ok(s.model.rig)
        }),
        command("rig.reset", Edit, true, "Reset the rig to neutral, lowering both paws but keeping show_arms.", |s, _: NoParams| {
            s.model.rig = RigParams { show_arms: s.model.rig.show_arms, ..Default::default() };
            s.model.emotion = (0.0, 0.0);
            s.model.preset = Some("neutral".into());
            Ok(s.model.rig)
        }),
        command("expression.list", Read, false, "Expression presets with their blend-space position and rig values.", |_s, _: NoParams| {
            Ok(PRESETS.iter().map(|p| ExpressionInfo { id: p.id.into(), label: p.label.into(), valence: p.va.0, arousal: p.va.1, rig: (p.make)() }).collect::<Vec<_>>())
        }),
        command("expression.apply", Edit, true, "Apply an expression preset and move the blend-space puck. Keeps the arm and paw controls and show_arms. smug-crown-adjust also puts the circuit crown on if it's off.", |s, p: ExpressionParams| Ok(apply_expression(s, p.preset))),
        command("emotion.set", Edit, true, "Move the emotion blend-space puck (valence x arousal); the blend drives lids, ears, whiskers, nose, jaw, bruxing, boggle, cheeks and head pitch. Gaze and head yaw are kept.", |s, p: EmotionParams| {
            let (v, a) = (p.valence.clamp(-1.0, 1.0), p.arousal.clamp(-1.0, 1.0));
            emotion::blend(v, a).apply(&mut s.model.rig);
            s.model.emotion = (v, a);
            s.model.preset = None;
            Ok(EmotionState { valence: v, arousal: a, rig: s.model.rig })
        }),
        command("gaze.target", Edit, true, "Aim the eyes at a world point, or into a viewport's camera (`view`) for eye contact with it. Accounts for head follow.", |s, p: GazeParams| {
            let target = match (p.point, p.view) {
                (Some(pt), _) => Vec3::from(pt),
                (None, Some(k)) => render::camera(&s.views[view_index(s, k)]).eye,
                (None, None) => return Err(CmdError::new("invalid_params", "give point or view").hint("{\"view\": \"persp\"}")),
            };
            let d = target - Vec3::new(0.0, 0.1, 0.42);
            let yaw = d.x.atan2(d.z).to_degrees();
            let pitch = d.y.atan2((d.x * d.x + d.z * d.z).sqrt()).to_degrees();
            let r = &mut s.model.rig;
            let k = 1.0 + 0.2 * r.head_follow;
            let gy = (yaw - r.head_yaw) / k;
            let gp = (pitch - r.head_pitch) / k;
            r.gaze_yaw = gy.clamp(-40.0, 40.0);
            r.gaze_pitch = gp.clamp(-35.0, 35.0);
            if s.avatar.is_none() { s.model.preset = None; }
            Ok(GazeResult { gaze_yaw: r.gaze_yaw, gaze_pitch: r.gaze_pitch, clamped: r.gaze_yaw != gy || r.gaze_pitch != gp })
        }),
        command("data.paths", Read, false, "Where runtime data lives: the data root (--data-dir, $RATCAM_DATA or the platform data dir) and its characters, fits and performances directories, the repo example root, and which fits directory is in use.", |_s, _: NoParams| Ok(crate::data::paths())),
        command("data.init", Files, false, "Seed the data root from the repo example (characters, fits, performances). Never overwrites, never copies models, weights or caches. Reloads the fits library.", |s, p: DataInitParams| {
            let from = match p.from {
                Some(f) => std::path::PathBuf::from(f),
                None => crate::data::example_root().ok_or_else(|| CmdError::new("not_found", "no example data root found").hint("pass from: <repo>/examples/data"))?,
            };
            let (root, _) = crate::data::root();
            let (copied, skipped) = crate::data::copy_tree(&from, &root).map_err(|e| CmdError::new("io", format!("{}: {e}", root.display())))?;
            s.lib_dir = crate::data::fits_dir();
            s.lib = fits::Library::load_with_meshes(s.lib_dir.as_deref(), s.avatar.is_some());
            Ok(DataInit { root: root.display().to_string(), from: from.display().to_string(), copied, skipped })
        }),
        command("character.list", Files, false, "Character packs in the data root (and the repo example, unless shadowed): model id, images, converted models found, and whether character.json carries a 3D `coat`.", |_s, _: NoParams| Ok(crate::data::characters())),
        command("character.load", Edit, true, "Make a character pack current. Its character.json `coat` block (fur, fur_dark, muzzle, skin, ear_inner, iris, sclera, teeth, whisker as [r,g,b]) recolours the 3D rig; without one the default coat stays.", |s, p: NameParams| {
            let c = crate::data::characters().into_iter().find(|c| c.name == p.name).ok_or_else(|| {
                CmdError::new("not_found", format!("no character {}", p.name)).hint(format!("characters: {}", crate::data::characters().iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(", ")))
            })?;
            let mut coat = ratcam_avatar::rat::Coat::default();
            let mut applied = false;
            if let Some(v) = std::fs::read_to_string(std::path::Path::new(&c.dir).join("character.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.get("coat").cloned()) {
                let mut base = serde_json::to_value(coat).unwrap_or(Value::Null);
                if let (Some(b), Some(o)) = (base.as_object_mut(), v.as_object()) {
                    for (k, x) in o {
                        b.insert(k.clone(), x.clone());
                    }
                }
                coat = serde_json::from_value(base).map_err(|e| CmdError::new("invalid_params", format!("{}/character.json coat: {e}", c.dir)).hint("each coat entry is [r, g, b] in 0..1"))?;
                applied = true;
            }
            s.model.character = Some(c.name.clone());
            s.model.coat = coat;
            Ok(CharacterLoaded { character: c, coat_applied: applied })
        }),
        command("fits.list", Files, false, "Reload the fits library from disk and list items, outfits, sockets and validation errors (each with a fix). Call after writing an item file.", |s, _: NoParams| {
            s.lib = fits::Library::load_with_meshes(s.lib_dir.as_deref(), s.avatar.is_some());
            let lib = &s.lib;
            s.model.wardrobe.worn.retain(|w| lib.items.contains_key(&w.item));
            Ok(fit_list(s))
        }),
        command("fit.equip", Edit, true, "Put an item on (or switch its variant). Items claiming the same slot come off unless a coexists rule allows both; locked items block the change.", |s, p: EquipParams| {
            let item = s.lib.items.get(&p.id).ok_or_else(|| fit_err(format!("no item {}", p.id)))?;
            let v = match &p.variant {
                Some(vid) => item.variants.iter().position(|v| &v.id == vid).ok_or_else(|| {
                    CmdError::new("not_found", format!("{} has no variant {vid}", p.id)).hint(format!("variants: {}", item.variants.iter().map(|v| v.id.as_str()).collect::<Vec<_>>().join(", ")))
                })?,
                None => s.model.wardrobe.variant_of(&p.id).unwrap_or(0),
            };
            let removed = s.model.wardrobe.equip(&s.lib, &p.id, v).map_err(fit_err)?;
            Ok(change(s, removed))
        }),
        command("fit.unequip", Edit, true, "Take an item off (and anything that required it).", |s, p: IdParams| {
            if !s.model.wardrobe.is_worn(&p.id) {
                return Err(CmdError::new("not_found", format!("{} isn't worn", p.id)).hint("state.dump lists worn items"));
            }
            let removed = s.model.wardrobe.unequip(&s.lib, &p.id).map_err(fit_err)?;
            Ok(change(s, removed))
        }),
        command("fit.lock", Edit, true, "Lock or unlock a worn item: locked items survive randomise, clear, outfit loads and conflicting equips.", |s, p: LockParams| {
            if p.locked {
                if !s.model.wardrobe.is_worn(&p.id) {
                    return Err(CmdError::new("not_found", format!("{} isn't worn", p.id)).hint("fit.equip it first"));
                }
                s.model.wardrobe.locked.insert(p.id);
            } else {
                s.model.wardrobe.locked.remove(&p.id);
            }
            Ok(change(s, vec![]))
        }),
        command("fit.randomize", Edit, true, "Random outfit that obeys every rule and keeps locked items.", |s, p: RandomParams| {
            let seed = p.seed.unwrap_or_else(|| s.time.to_bits() ^ 0x5EED);
            let before: Vec<String> = s.model.wardrobe.worn.iter().map(|w| w.item.clone()).collect();
            s.model.wardrobe.randomize(&s.lib, seed);
            let removed = before.into_iter().filter(|i| !s.model.wardrobe.is_worn(i)).collect();
            Ok(change(s, removed))
        }),
        command("fit.clear", Edit, true, "Take everything off except locked items.", |s, _: NoParams| {
            let w = &mut s.model.wardrobe;
            let removed: Vec<String> = w.worn.iter().filter(|x| !w.locked.contains(&x.item)).map(|x| x.item.clone()).collect();
            let locked = w.locked.clone();
            w.worn.retain(|x| locked.contains(&x.item));
            Ok(change(s, removed))
        }),
        command("outfit.load", Edit, true, "Wear a named outfit (replaces everything except locked items).", |s, p: NameParams| {
            let o = s.lib.outfit(&p.name).cloned().ok_or_else(|| {
                CmdError::new("not_found", format!("no outfit {}", p.name)).hint(format!("outfits: {}", s.lib.outfits.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", ")))
            })?;
            let before: Vec<String> = s.model.wardrobe.worn.iter().map(|w| w.item.clone()).collect();
            let warnings = s.model.wardrobe.wear_outfit(&s.lib, &o);
            let removed = before.into_iter().filter(|i| !s.model.wardrobe.is_worn(i)).collect();
            Ok(WornChange { warnings, ..change(s, removed) })
        }),
        command("outfit.save", Files, false, "Save what's worn (with variants and locks) as a named outfit in fits/outfits/<name>.ron.", |s, p: NameParams| {
            let o = s.model.wardrobe.to_outfit(&s.lib, &p.name);
            let src = ron::ser::to_string_pretty(&o, ron::ser::PrettyConfig::default()).map_err(|e| CmdError::new("failed", e.to_string()))?;
            let path = match &s.lib_dir {
                Some(dir) => {
                    let slug: String = p.name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
                    let path = dir.join("outfits").join(format!("{slug}.ron"));
                    std::fs::write(&path, src).map_err(|e| CmdError::new("io", format!("{}: {e}", path.display())))?;
                    Some(path.display().to_string())
                }
                None => None,
            };
            s.lib.outfits.retain(|x| x.name != o.name);
            s.lib.outfits.push(o.clone());
            Ok(SavedOutfit { path, outfit: OutfitInfo { name: o.name, items: o.items, locked: o.locked } })
        }),
        command("camera.view", Edit, false, "Orbit/pan/zoom a viewport camera, or reset it. Not an undo step.", |s, p: CameraParams| {
            let i = view_index(s, p.view);
            let v = &mut s.views[i];
            if p.reset {
                v.reset();
            }
            if let Some(x) = p.yaw { v.yaw = x }
            if let Some(x) = p.pitch { v.pitch = x.clamp(-85.0, 85.0) }
            if let Some(x) = p.dist { v.dist = x.clamp(1.5, 30.0) }
            if let Some(x) = p.pan { v.pan = x }
            if let Some(x) = p.half_h { v.half_h = x.clamp(0.1, 10.0) }
            Ok(*v)
        }),
        command("display.set", Edit, false, "Toggle wireframe, gizmos, the agent-activity strip, or time playback. Not an undo step.", |s, p: DisplayParams| {
            let d = &mut s.display;
            if let Some(x) = p.wire { d.wire = x }
            if let Some(x) = p.gizmos { d.gizmos = x }
            if let Some(x) = p.activity { d.activity = x }
            if let Some(x) = p.playing { d.playing = x }
            Ok(*d)
        }),
        command("gesture.play", Live, false, "Play a beat or wave on the live eye-contact pose with empty paws. Replaces the previous gesture.", |s, p: GestureParams| {
            if !s.live.acting || !crate::live::gestures::eligible(s) {
                return Err(CmdError::new("unavailable", "enable acting, use eye-contact and remove the hand prop first"));
            }
            s.gestures.play(Some(p.name))?;
            Ok(true)
        }),
        command("gesture.release", Live, false, "Ease back to empty-paw rest.", |s, _: NoParams| {
            s.gestures.play(None)?;
            Ok(true)
        }),
        command("live.listen", Live, false, "Caller meter only. Drive listening attention without opening the mouth.", |s, p: VoiceParams| {
            let level = crate::live::voice_level(p.level, p.db);
            s.live.caller = Some((std::time::Instant::now(), level));
            Ok(VoiceResult { level })
        }),
        command("live.call", Live, false, "Call monitor only: a call is up (repeat at least every 15 s) or over. It drives the optional `setup_shot`. Returns the shot's phase and cuts. Not logged in activity.", |s, p: CallParams| {
            let now = std::time::Instant::now();
            let done = if p.up { s.setup.up(&p.call, now) } else { s.setup.down(&p.call, now) };
            done.map_err(|e| CmdError::new("conflict", e))?;
            Ok(s.setup.status())
        }),
        command("booth.status", Read, false, "The live booth: phase, guard version, refusals and the journal of accepted beats. Needs `ratcam live --booth SOCKET`.", |s, _: NoParams| {
            Ok(booth(s)?.status())
        }),
        command("booth.open", Live, false, "Trusted call monitor only. Start directing one call on the plain close_frame lens. An id opens once.", |s, p: BoothCall| {
            booth(s)?;
            if !crate::live::booth_ready(s) {
                return Err(CmdError::new("unavailable", "the booth needs the character pack, close_frame on and nothing worn"));
            }
            booth(s)?.open(&p.call, std::time::Instant::now()).map_err(|e| CmdError::new("conflict", e))?;
            Ok(true)
        }),
        command("booth.beat", Live, false, "Heartbeat. The camera returns to wide 15 s after the last one.", |s, p: BoothCall| {
            booth(s)?.beat(&p.call, std::time::Instant::now()).map_err(|e| CmdError::new("conflict", e))?;
            Ok(true)
        }),
        command("booth.cue", Live, false, "One guarded producer beat, stamped with its call-relative 30 Hz frame. Refused when late.", |s, p: BoothCue| {
            booth(s)?.cue(&p.call, p.beat(), std::time::Instant::now()).map_err(|e| CmdError::new("conflict", e))?;
            Ok(true)
        }),
        command("booth.end", Live, false, "End the call: fade any graphic and ease back to wide over one second.", |s, p: BoothCall| {
            booth(s)?.end(&p.call, std::time::Instant::now()).map_err(|e| CmdError::new("conflict", e))?;
            Ok(true)
        }),
        command("live.voice", Live, false, "Feed speech levels. Playback expires after 150 ms; the fallback meter expires after 400 ms. Not logged in activity.", |s, p: SpeechLevelParams| {
            let level = crate::live::voice_level(p.level, p.db);
            let now = std::time::Instant::now();
            if let Some(bands) = &p.bands {
                if p.src != crate::live::VoiceSource::Play || !crate::live::spectrum::valid(bands) {
                    return Err(CmdError::new("invalid_params", "invalid playback bands")
                        .hint("use src play, five power fractions totaling at most one and a rise in dB"));
                }
            }
            match p.src {
                crate::live::VoiceSource::Meter => {
                    s.live.voice = level;
                    s.live.voice_at = Some(now);
                }
                crate::live::VoiceSource::Play => {
                    s.live.playback = Some((now, level));
                    s.live.bands = p.bands;
                }
            }
            Ok(VoiceResult { level })
        }),
        command("live.set", Live, false, "Tune the live camera: idle life (blinks, eye contact, look-aways, head sway), mouth gain, background or chroma green. Not an undo step.", |s, p: LiveSetParams| {
            let l = &mut s.live;
            if let Some(x) = p.voice_src { l.voice_src = x }
            if let Some(x) = p.articulate { l.articulate = x }
            if let Some(x) = p.weight_shift { l.weight_shift = x }
            if let Some(x) = p.gap_blink { l.gap_blink = x }
            if let Some(x) = p.ear_overlap { l.ear_overlap = x }
            if let Some(x) = p.gaze_breaks { l.gaze_breaks = x }
            if let Some(x) = p.sound_shapes { l.sound_shapes = x }
            if let Some(x) = p.close_frame { l.close_frame = x }
            if let Some(x) = p.soft_window { l.soft_window = x }
            if let Some(x) = p.muzzle_follow { l.muzzle_follow = x }
            if let Some(x) = p.ease_nose { l.ease_nose = x }
            if let Some(x) = p.paw_weight { l.paw_weight = x }
            if let Some(x) = p.paw_cushion { l.paw_cushion = x }
            if let Some(x) = p.fibre_light { l.fibre_light = x }
            if let Some(x) = p.soft_mouth { l.soft_mouth = x }
            if let Some(x) = p.photo_camera { l.photo_camera = x }
            if let Some(x) = p.room_light { l.room_light = x }
            if let Some(x) = p.face_fill { l.face_fill = x }
            if let Some(x) = p.setup_shot { l.setup_shot = x }
            if let Some(x) = p.idle { l.idle = x }
            if let Some(x) = p.acting { l.acting = x }
            if let Some(x) = p.quiet_holds { l.quiet_holds = x }
            if let Some(x) = p.refocus { l.refocus = x }
            if let Some(x) = p.listening_blink { l.listening_blink = x }
            if let Some(x) = p.talking_gestures { l.talking_gestures = x }
            if let Some(x) = p.look_aways { l.look_aways = x }
            if let Some(x) = p.mouth_gain { l.mouth_gain = x.clamp(0.0, 4.0) }
            match p.chroma {
                Some(true) => { l.bg_top = [0.0, 0.69, 0.25]; l.bg_bottom = [0.0, 0.69, 0.25]; }
                Some(false) => { let d = crate::live::LiveCtl::default(); l.bg_top = d.bg_top; l.bg_bottom = d.bg_bottom; }
                None => {}
            }
            if let Some(c) = p.bg { l.bg_top = c; l.bg_bottom = c; }
            if let Some(c) = p.bg_top { l.bg_top = c }
            if let Some(c) = p.bg_bottom { l.bg_bottom = c }
            Ok(l.clone())
        }),
        command("live.status", Read, false, "The live camera's controls and stats: stream URL, size, measured fps, render and JPEG ms, clients, current mouth. `stats.running` is false outside `ratcam live`.", |s, _: NoParams| Ok(s.live.clone())),
        command("time.set", Edit, false, "Jump the clock (procedural blink, bruxing and twitch are functions of time). Not an undo step.", |s, p: TimeParams| {
            s.time = p.t.max(0.0);
            Ok(TimeState { time: s.time })
        }),
        command("performance.play", Edit, false, "Play timed commands (cues) from now: inline `cues` or a JSON `path`. The same file plays live or headless.", |s, p: PerformanceParams| {
            let mut cues = match (p.cues, p.path) {
                (Some(c), _) => c,
                (None, Some(path)) => {
                    let txt = std::fs::read_to_string(&path).map_err(|e| CmdError::new("io", format!("{path}: {e}")))?;
                    let v: Value = serde_json::from_str(&txt).map_err(|e| CmdError::new("invalid_params", format!("{path}: {e}")))?;
                    let arr = v.get("cues").cloned().unwrap_or(v);
                    serde_json::from_value(arr).map_err(|e| CmdError::new("invalid_params", format!("{path}: {e}")).hint("[{\"t\": 0.5, \"command\": \"rig.set\", \"params\": {...}}]"))?
                }
                (None, None) => return Err(CmdError::new("invalid_params", "give cues or path")),
            };
            for c in &cues {
                if !catalogue().iter().any(|x| x.name == c.command) {
                    return Err(CmdError::new("unknown_command", format!("cue at {}s: no command {}", c.t, c.command)).hint("ratcam commands list"));
                }
            }
            cues.sort_by(|a, b| a.t.total_cmp(&b.t));
            let length = cues.last().map(|c| c.t).unwrap_or(0.0) + 0.5;
            s.playback = Some(Playback { cues, start: s.time, next: 0, looped: p.looped, length });
            s.display.playing = true;
            Ok(perf_state(s).expect("just set"))
        }),
        command("performance.stop", Edit, false, "Stop the playing performance.", |s, _: NoParams| {
            s.playback = None;
            Ok(TimeState { time: s.time })
        }),
        command("snapshot.render", Read, false, "Render a PNG of one view or all four (2x2) with the current rig, fits and cameras. For agents to look at their work.", |s, p: SnapshotParams| {
            let (w, h) = (p.width.unwrap_or(if p.view.is_some() { 800 } else { 1200 }).clamp(16, 8192), p.height.unwrap_or(if p.view.is_some() { 800 } else { 1000 }).clamp(16, 8192));
            let mut tmp = s.clone_for_render();
            if let Some(t) = p.t {
                tmp.time = t;
            }
            let (w, h, rgba) = render::render_image(&tmp, p.view, w as usize, h as usize);
            let path = std::path::PathBuf::from(&p.path);
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir).map_err(|e| CmdError::new("io", e.to_string()))?;
            }
            raster::write_png(&path, w, h, &rgba).map_err(|e| CmdError::new("io", format!("{}: {e}", p.path)))?;
            Ok(Snapshot { path: std::fs::canonicalize(&path).unwrap_or(path).display().to_string(), width: w as u32, height: h as u32 })
        }),
        command("window.capture", Read, false, "Capture the live editor window's presented frame (the real GPU frame on screen) to a PNG. Only the running editor answers it; headless, use snapshot.render or `ratcam eval --editor-png`.", |_s, _p: WindowCaptureParams| {
            Err::<WindowCapture, _>(CmdError::new("unavailable", "window.capture needs the live editor").hint("start ratcam-td and use --target live, or use snapshot.render"))
        }),
        command("history.undo", Edit, false, "Undo the last undoable change (a batch is one step).", |s, _: NoParams| {
            let changed = s.undo_step();
            Ok(HistoryState { changed, undo: s.undo.len(), redo: s.redo.len() })
        }),
        command("history.redo", Edit, false, "Redo the last undone change.", |s, _: NoParams| {
            let changed = s.redo_step();
            Ok(HistoryState { changed, undo: s.undo.len(), redo: s.redo.len() })
        }),
        command("activity.list", Read, false, "Recent command calls from every client (UI, socket, CLI, batch, performance), newest first.", |s, p: ActivityParams| {
            Ok(s.activity.iter().take(p.limit.unwrap_or(20)).cloned().collect::<Vec<Activity>>())
        }),
        command("batch", Edit, true, "Run commands in order as one atomic change and one undo step; any failure rolls everything back and names the failing command.", |s, p: BatchParams| {
            let cmds: Vec<(String, Value)> = p.commands.into_iter().map(|c| (c.command, c.params)).collect();
            Ok(BatchResult { results: s.batch(Source::Batch, &cmds)? })
        }),
    ]
}
