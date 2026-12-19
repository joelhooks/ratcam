//! The data root: where characters, converted models, fits and performances live at runtime.
//!
//! Resolution: `--data-dir`, then `$RATCAM_DATA`, then the platform data dir
//! (`~/Library/Application Support/ratcam` on macOS, `$XDG_DATA_HOME/ratcam` or
//! `~/.local/share/ratcam` elsewhere). The repo ships one example root in `examples/data/`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static FLAG: OnceLock<PathBuf> = OnceLock::new();

/// Record `--data-dir` (call once at startup, before any session).
pub fn set_flag(dir: PathBuf) {
    let _ = FLAG.set(dir);
}

/// Pull `--data-dir <dir>` out of an argument list.
pub fn take_flag(args: &[String]) {
    if let Some(d) = args.windows(2).find(|w| w[0] == "--data-dir").map(|w| PathBuf::from(&w[1])) {
        set_flag(d);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RootSource {
    Flag,
    Env,
    Default,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DataPaths {
    pub root: String,
    /// Where the root came from: --data-dir, $RATCAM_DATA or the platform default.
    pub source: RootSource,
    pub characters: String,
    pub fits_items: String,
    pub fits_outfits: String,
    pub performances: String,
    /// Whether the root has a fits library; if not, the example's fits are used.
    pub has_fits: bool,
    pub has_characters: bool,
    /// The repo's example data root, when found (seed it with data.init).
    pub example: Option<String>,
    /// The fits directory the session actually loads from.
    pub fits_in_use: Option<String>,
}

pub fn platform_default() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/ratcam")
    } else if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
        PathBuf::from(x).join("ratcam")
    } else {
        home.join(".local/share/ratcam")
    }
}

pub fn root() -> (PathBuf, RootSource) {
    if let Some(f) = FLAG.get() {
        return (f.clone(), RootSource::Flag);
    }
    if let Some(e) = std::env::var_os("RATCAM_DATA").filter(|e| !e.is_empty()) {
        return (PathBuf::from(e), RootSource::Env);
    }
    (platform_default(), RootSource::Default)
}

/// The repo's `examples/data`, looked for under the working directory and the executable's
/// ancestors (a build tree or an app bundle's Resources).
pub fn example_root() -> Option<PathBuf> {
    let mut cands = vec![PathBuf::from("examples/data")];
    if let Ok(exe) = std::env::current_exe() {
        for a in exe.ancestors().skip(1).take(7) {
            cands.push(a.join("examples/data"));
            cands.push(a.join("Resources/examples/data"));
        }
    }
    cands.into_iter().find(|p| p.join("fits/items").is_dir()).map(|p| std::fs::canonicalize(&p).unwrap_or(p))
}

/// The fits directory to load: the data root's if it has items, else the example's.
pub fn fits_dir() -> Option<PathBuf> {
    let (r, _) = root();
    let f = r.join("fits");
    if f.join("items").is_dir() {
        return Some(f);
    }
    example_root().map(|e| e.join("fits"))
}

pub fn paths() -> DataPaths {
    let (r, source) = root();
    let s = |p: &Path| p.display().to_string();
    DataPaths {
        root: s(&r),
        source,
        characters: s(&r.join("characters")),
        fits_items: s(&r.join("fits/items")),
        fits_outfits: s(&r.join("fits/outfits")),
        performances: s(&r.join("performances")),
        has_fits: r.join("fits/items").is_dir(),
        has_characters: r.join("characters").is_dir(),
        example: example_root().map(|p| s(&p)),
        fits_in_use: fits_dir().map(|p| s(&p)),
    }
}

/// Never copied into a data root by `data.init`: models, weights, caches.
pub fn is_heavy(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(ext, "mlpackage" | "mlmodelc" | "pth" | "safetensors" | "onnx" | "bin" | "pt" | "ckpt") || matches!(name, "cache" | "models" | "reference.png")
}

/// Copy `from` into `to` without overwriting; returns (copied, skipped) relative paths.
pub fn copy_tree(from: &Path, to: &Path) -> std::io::Result<(Vec<String>, Vec<String>)> {
    let (mut copied, mut skipped) = (Vec::new(), Vec::new());
    fn walk(base: &Path, dir: &Path, to: &Path, copied: &mut Vec<String>, skipped: &mut Vec<String>) -> std::io::Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            let rel = p.strip_prefix(base).unwrap_or(&p).to_path_buf();
            if is_heavy(&p) {
                skipped.push(format!("{} (model/weights/cache)", rel.display()));
                continue;
            }
            let dst = to.join(&rel);
            if p.is_dir() {
                std::fs::create_dir_all(&dst)?;
                walk(base, &p, to, copied, skipped)?;
            } else if dst.exists() {
                skipped.push(format!("{} (exists)", rel.display()));
            } else {
                if let Some(parent) = dst.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&p, &dst)?;
                copied.push(rel.display().to_string());
            }
        }
        Ok(())
    }
    std::fs::create_dir_all(to)?;
    walk(from, from, to, &mut copied, &mut skipped)?;
    Ok((copied, skipped))
}

/// A character pack on disk.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CharacterInfo {
    pub name: String,
    pub dir: String,
    /// "data" (the data root) or "example" (the repo example).
    pub origin: String,
    /// The neural renderer's model id from character.json.
    pub model: Option<String>,
    /// Source/crop images present (e.g. source_256.png).
    pub images: Vec<String>,
    /// Converted models found (models/, *.mlpackage, *.mlmodelc); never in the repo.
    pub models: Vec<String>,
    /// Whether character.json has a `coat` block for the 3D rig.
    pub has_coat: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn characters() -> Vec<CharacterInfo> {
    let mut out = Vec::new();
    let (r, _) = root();
    let mut roots = vec![(r.join("characters"), "data")];
    if let Some(e) = example_root() {
        roots.push((e.join("characters"), "example"));
    }
    for (dir, origin) in roots {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for d in dirs {
            let name = d.file_name().unwrap_or_default().to_string_lossy().to_string();
            if out.iter().any(|c: &CharacterInfo| c.name == name) {
                continue; // the data root shadows the example
            }
            out.push(read_character(&d, &name, origin));
        }
    }
    out
}

pub fn read_character(d: &Path, name: &str, origin: &str) -> CharacterInfo {
    let mut info = CharacterInfo {
        name: name.into(),
        dir: d.display().to_string(),
        origin: origin.into(),
        model: None,
        images: vec![],
        models: vec![],
        has_coat: false,
        error: None,
    };
    match std::fs::read_to_string(d.join("character.json")).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|e| e.to_string())) {
        Ok(v) => {
            info.model = v.get("model").and_then(|m| m.as_str()).map(String::from);
            info.has_coat = v.get("coat").is_some();
        }
        Err(e) => info.error = Some(format!("character.json: {e}")),
    }
    if let Ok(rd) = std::fs::read_dir(d) {
        let mut names: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        names.sort();
        for p in names {
            let n = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if matches!(ext, "png" | "jpg" | "jpeg" | "webp") {
                info.images.push(n);
            } else if matches!(ext, "mlpackage" | "mlmodelc") || n == "models" {
                info.models.push(n);
            }
        }
    }
    info
}
