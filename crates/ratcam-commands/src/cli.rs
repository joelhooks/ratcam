//! The `ratcam` agent CLI. Same catalogue, two targets: the running editor (control socket)
//! or a headless session in this process.
//!
//! ```text
//! ratcam commands list [--json] [--effect read|edit|files|live]
//! ratcam commands describe <command>
//! ratcam run <command> [--params JSON] [--target auto|live|headless]
//! ratcam batch <file.json|-> [--target ...]        {"commands":[{"command":..,"params":{..}}]}
//! ratcam eval [--param k=v]... [--batch file] [--out png] [--view persp|front|side|top|quad]
//!             [--size WxH] [--t seconds] [--target ...] [--editor-png path]
//! ratcam socket                                    print the socket path and whether it's live
//! ratcam live [--size WxH] [--fps N] [--port P]     the rat as a webcam: MJPEG on 127.0.0.1, same socket (see live.rs)
//! ratcam booth tools | record --frames N --out J    producer camera beats as JSONL, journalled by frame (see booth.rs)
//! (any command) --data-dir <dir>                   data root for headless runs (else $RATCAM_DATA, else the platform dir)
//! ```
//!
//! Output is JSON on stdout. Errors are {"error":{code,message,hint}} with exit code 1.

use crate::session::{CallOpts, Session, Source, find_fits_dir};
use crate::{CmdError, catalogue, control};
use serde_json::{Value, json};

enum Target {
    Live(control::Client),
    Headless(Box<Session>),
}

impl Target {
    fn open(want: &str) -> Result<Target, CmdError> {
        match want {
            "live" => control::Client::connect().map(Target::Live).ok_or_else(|| {
                CmdError::new("io", format!("no editor on {}", control::socket_path().display())).hint("start ratcam-td, or use --target headless")
            }),
            "headless" => Ok(Target::Headless(Box::new(headless()))),
            _ => Ok(control::Client::connect().map(Target::Live).unwrap_or_else(|| Target::Headless(Box::new(headless())))),
        }
    }
    fn name(&self) -> &'static str {
        match self {
            Target::Live(_) => "live",
            Target::Headless(_) => "headless",
        }
    }
    fn call(&mut self, method: &str, mut params: Value) -> Result<Value, CmdError> {
        absolutize(&mut params);
        match self {
            Target::Live(c) => c.call(method, params),
            Target::Headless(s) => s.call(Source::Cli, method, params, &CallOpts::default()),
        }
    }
}

/// `path` params are relative to the caller, not the editor process: make them absolute
/// (also inside batch commands).
fn absolutize(v: &mut Value) {
    if let Some(p) = v.get_mut("path")
        && let Some(s) = p.as_str()
        && !std::path::Path::new(s).is_absolute()
        && let Ok(cwd) = std::env::current_dir()
    {
        *p = Value::String(cwd.join(s).display().to_string());
    }
    if let Some(cmds) = v.get_mut("commands").and_then(|c| c.as_array_mut()) {
        for c in cmds {
            if let Some(p) = c.get_mut("params") {
                absolutize(p);
            }
        }
    }
}

fn headless() -> Session {
    let mut s = Session::new(find_fits_dir());
    s.display.playing = false;
    s
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}
fn flags(args: &[String], name: &str) -> Vec<String> {
    args.windows(2).filter(|w| w[0] == name).map(|w| w[1].clone()).collect()
}

fn read_json(path: &str) -> Result<Value, CmdError> {
    let txt = if path == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| CmdError::new("io", e.to_string()))?;
        s
    } else {
        std::fs::read_to_string(path).map_err(|e| CmdError::new("io", format!("{path}: {e}")))?
    };
    serde_json::from_str(&txt).map_err(|e| CmdError::new("invalid_params", format!("{path}: {e}")))
}

fn value_of(v: &str) -> Value {
    serde_json::from_str(v).unwrap_or_else(|_| Value::String(v.to_string()))
}

const RIG_FIELDS: &[&str] = &[
    "head_yaw", "head_pitch", "head_roll", "gaze_yaw", "gaze_pitch", "head_follow", "lids", "ear_rotate", "ear_flatten", "whisker_sweep",
    "whisker_fan", "whisking", "nose_twitch", "jaw_open", "bruxing", "eye_boggle", "cheek_puff", "auto_blink",
    "arm_l_raise", "arm_l_out", "arm_l_turn", "paw_l_bend", "paw_l_curl", "arm_r_raise", "arm_r_out", "arm_r_turn", "paw_r_bend", "paw_r_curl", "show_arms",
];

/// `k=v` eval params → commands. Rig fields batch into one rig.set.
pub fn params_to_commands(pairs: &[String]) -> Result<Vec<Value>, CmdError> {
    let mut rig = serde_json::Map::new();
    let mut emo: Option<(f64, f64)> = None;
    let mut cmds = Vec::new();
    for p in pairs {
        let (k, v) = p.split_once('=').ok_or_else(|| CmdError::new("invalid_params", format!("--param {p}: expected k=v")))?;
        let num = || v.trim_end_matches("deg").trim().parse::<f64>().map_err(|_| CmdError::new("invalid_params", format!("{k}: {v} isn't a number")));
        match k {
            _ if RIG_FIELDS.contains(&k) => {
                rig.insert(k.into(), value_of(v.trim_end_matches("deg").trim()));
            }
            "valence" => emo = Some((num()?, emo.map(|e| e.1).unwrap_or(0.0))),
            "arousal" => emo = Some((emo.map(|e| e.0).unwrap_or(0.0), num()?)),
            "expression" | "preset" => cmds.push(json!({"command":"expression.apply","params":{"preset":v}})),
            "outfit" => cmds.push(json!({"command":"outfit.load","params":{"name":v}})),
            "equip" => {
                let (id, var) = v.split_once(':').map(|(a, b)| (a, Some(b))).unwrap_or((v, None));
                cmds.push(json!({"command":"fit.equip","params":{"id":id,"variant":var}}));
            }
            "unequip" => cmds.push(json!({"command":"fit.unequip","params":{"id":v}})),
            "gaze" => {
                let pts: Vec<f64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                cmds.push(if pts.len() == 3 { json!({"command":"gaze.target","params":{"point":pts}}) } else { json!({"command":"gaze.target","params":{"view":v}}) });
            }
            "t" | "time" => cmds.push(json!({"command":"time.set","params":{"t":num()?}})),
            _ => {
                return Err(CmdError::new("invalid_params", format!("unknown eval param {k}"))
                    .hint(format!("rig fields ({}), valence, arousal, expression, outfit, equip=id[:variant], unequip, gaze=view|x,y,z, t", RIG_FIELDS.join(", "))));
            }
        }
    }
    if let Some((v, a)) = emo {
        cmds.insert(0, json!({"command":"emotion.set","params":{"valence":v,"arousal":a}}));
    }
    if !rig.is_empty() {
        cmds.push(json!({"command":"rig.set","params":Value::Object(rig)}));
    }
    Ok(cmds)
}

fn out(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

pub fn main(args: Vec<String>) -> i32 {
    // Use the same usage listing before any subcommand can open a target or write a file.
    let args = if args.iter().any(|a| a == "--help" || a == "-h") { Vec::new() } else { args };
    if args.first().map(String::as_str) == Some("live") {
        crate::data::take_flag(&args);
        return crate::live::main(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("booth") {
        return crate::booth::main(&args[1..]);
    }
    match run(&args) {
        Ok(v) => {
            out(&v);
            0
        }
        Err(e) => {
            out(&json!({"error": e}));
            1
        }
    }
}

fn run(args: &[String]) -> Result<Value, CmdError> {
    crate::data::take_flag(args);
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--data-dir" {
            it.next();
        } else {
            rest.push(a.clone());
        }
    }
    let args = &rest[..];
    let sub = args.first().map(String::as_str).unwrap_or("help");
    let target = flag(args, "--target").unwrap_or_else(|| "auto".into());
    match sub {
        "commands" => match args.get(1).map(String::as_str) {
            Some("list") | None => {
                let full = args.iter().any(|a| a == "--json");
                let effect = flag(args, "--effect").map(|e| value_of(&format!("\"{e}\"")));
                let mut p = json!({"schemas": full});
                if let Some(e) = effect {
                    p["effect"] = e;
                }
                let mut s = headless();
                let list = s.call(Source::Cli, "commands.list", p, &CallOpts::default())?;
                Ok(if full { json!({"catalogue": "ratcam", "version": env!("CARGO_PKG_VERSION"), "effects": ["read","edit","files","live"], "commands": list}) } else { list })
            }
            Some("describe") => {
                let name = args.get(2).ok_or_else(|| CmdError::new("invalid_params", "ratcam commands describe <command>"))?;
                headless().call(Source::Cli, "commands.describe", json!({"name": name}), &CallOpts::default())
            }
            Some(x) => Err(CmdError::new("invalid_params", format!("commands {x}?")).hint("commands list | commands describe <name>")),
        },
        "run" => {
            let name = args.get(1).ok_or_else(|| CmdError::new("invalid_params", "ratcam run <command> [--params JSON]"))?;
            let params = flag(args, "--params").map(|p| serde_json::from_str(&p).map_err(|e| CmdError::new("invalid_params", format!("--params: {e}")))).transpose()?.unwrap_or(json!({}));
            let mut t = Target::open(&target)?;
            let r = t.call(name, params)?;
            Ok(json!({"target": t.name(), "result": r}))
        }
        "batch" => {
            let file = args.get(1).ok_or_else(|| CmdError::new("invalid_params", "ratcam batch <file.json|->"))?;
            let v = read_json(file)?;
            let cmds = v.get("commands").cloned().unwrap_or(v);
            let mut t = Target::open(&target)?;
            let r = t.call("batch", json!({"commands": cmds}))?;
            Ok(json!({"target": t.name(), "result": r}))
        }
        "eval" => {
            let mut t = Target::open(&target)?;
            let mut cmds: Vec<Value> = Vec::new();
            if let Some(b) = flag(args, "--batch") {
                let v = read_json(&b)?;
                cmds.extend(v.get("commands").cloned().unwrap_or(v).as_array().cloned().unwrap_or_default());
            }
            cmds.extend(params_to_commands(&flags(args, "--param"))?);
            if let Some(ts) = flag(args, "--t") {
                cmds.push(json!({"command":"time.set","params":{"t": value_of(&ts)}}));
            }
            if !cmds.is_empty() {
                t.call("batch", json!({"commands": cmds.clone()}))?;
            }
            let outp = flag(args, "--out").unwrap_or_else(|| "out/eval.png".into());
            let view = flag(args, "--view").filter(|v| v != "quad");
            let (w, h) = flag(args, "--size")
                .and_then(|s| s.split_once('x').and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?))))
                .unwrap_or(if view.is_some() { (800, 800) } else { (1200, 1000) });
            let png = t.call("snapshot.render", json!({"path": outp, "view": view, "width": w, "height": h}))?;
            let state = t.call("state.dump", json!({}))?;
            let inspect = t.call("rig.inspect", json!({}))?;
            let mut result = json!({"target": t.name(), "applied": cmds, "png": png, "state": state, "inspect": inspect});
            if let Some(ep) = flag(args, "--editor-png") {
                result["editor_png"] = editor_png(&ep, &cmds)?;
            }
            Ok(result)
        }
        "socket" => {
            let p = control::socket_path();
            Ok(json!({"path": p.display().to_string(), "live": control::Client::connect().is_some()}))
        }
        _ => Ok(json!({
            "usage": [
                "ratcam commands list [--json] [--effect read|edit|files|live]",
                "ratcam commands describe <command>",
                "ratcam run <command> [--params JSON] [--target auto|live|headless]",
                "ratcam batch <file.json|-> [--target ...]",
                "ratcam eval [--param k=v]... [--batch file] [--out png] [--view persp|front|side|top|quad] [--size WxH] [--t s] [--editor-png path]",
                "ratcam socket",
                "ratcam live [--size 1280x720] [--fps 30] [--port 8787] [--quality 85]",
                "ratcam booth tools | ratcam booth record --frames N --out NEW_JOURNAL.json"
            ],
            "commands": catalogue::catalogue().len()
        })),
    }
}

/// Render the full editor UI headless (Rune) after applying `cmds`, via the sibling
/// `ratcam-td` binary.
fn editor_png(path: &str, cmds: &[Value]) -> Result<Value, CmdError> {
    let exe = std::env::current_exe().map_err(|e| CmdError::new("io", e.to_string()))?;
    let td = exe.with_file_name("ratcam-td");
    let tmp = std::env::temp_dir().join(format!("ratcam-eval-{}.json", std::process::id()));
    std::fs::write(&tmp, json!({"commands": cmds}).to_string()).map_err(|e| CmdError::new("io", e.to_string()))?;
    let st = std::process::Command::new(&td)
        .args(["--snap", path, "--scene", "default", "--size", "1440x900", "--scale", "2"])
        .env("RATCAM_BATCH", &tmp)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| CmdError::new("io", format!("{}: {e}", td.display())).hint("build ratcam-td next to ratcam"))?;
    let _ = std::fs::remove_file(&tmp);
    if !st.success() {
        return Err(CmdError::new("failed", format!("ratcam-td --snap exited {st}")));
    }
    Ok(json!({"path": std::fs::canonicalize(path).map(|p| p.display().to_string()).unwrap_or(path.into())}))
}
