use anyhow::{Context, Result, anyhow, bail};
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_ml::{
    MLComputeUnits, MLDictionaryFeatureProvider, MLFeatureProvider, MLFeatureValue, MLModel, MLModelConfiguration, MLMultiArray,
    MLMultiArrayDataType,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString, NSURL};
use ratcam_core::backend::{BackendInfo, Frame, RenderBackend};
use ratcam_core::kp::{Kp, MotionRaw, flatten_f32};
use ratcam_core::timing::FrameBudget;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputeUnits {
    CpuAndGpu,
    CpuAndNeuralEngine,
    All,
    CpuOnly,
}

impl ComputeUnits {
    pub fn parse(s: &str) -> Option<ComputeUnits> {
        match s {
            "gpu" | "cpu_and_gpu" => Some(ComputeUnits::CpuAndGpu),
            "ane" | "cpu_and_ne" => Some(ComputeUnits::CpuAndNeuralEngine),
            "all" => Some(ComputeUnits::All),
            "cpu" => Some(ComputeUnits::CpuOnly),
            _ => None,
        }
    }
    fn ml(self) -> MLComputeUnits {
        match self {
            ComputeUnits::CpuAndGpu => MLComputeUnits::CPUAndGPU,
            ComputeUnits::CpuAndNeuralEngine => MLComputeUnits::CPUAndNeuralEngine,
            ComputeUnits::All => MLComputeUnits::All,
            ComputeUnits::CpuOnly => MLComputeUnits::CPUOnly,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppleOptions {
    /// Directory with the .mlpackage files (compiled .mlmodelc are cached next to them).
    pub models: PathBuf,
    pub units: ComputeUnits,
    /// Run W and G as two calls (per-stage timing) instead of the fused model.
    pub split: bool,
}

pub struct AppleBackend {
    opts: AppleOptions,
    f: Retained<MLModel>,
    m: Retained<MLModel>,
    w: Option<Retained<MLModel>>,
    g: Option<Retained<MLModel>>,
    wg: Option<Retained<MLModel>>,
    feature_3d: Option<Retained<MLMultiArray>>,
    kp_s: Retained<MLMultiArray>,
    kp_d: Retained<MLMultiArray>,
}

fn ns_err(e: Retained<NSError>) -> anyhow::Error {
    anyhow!("{}", e.localizedDescription())
}

fn ns_url(p: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()))
}

fn load_model(dir: &Path, name: &str, units: ComputeUnits) -> Result<Retained<MLModel>> {
    let compiled = dir.join(format!("{name}.mlmodelc"));
    if !compiled.exists() {
        let pkg = dir.join(format!("{name}.mlpackage"));
        if !pkg.exists() {
            bail!("missing {} (run tools/convert_coreml.py)", pkg.display());
        }
        #[allow(deprecated)]
        let tmp = unsafe { MLModel::compileModelAtURL_error(&ns_url(&pkg)) }.map_err(ns_err).with_context(|| format!("compiling {name}"))?;
        let tmp_path = tmp.path().ok_or_else(|| anyhow!("compiled model has no path"))?.to_string();
        if std::fs::rename(&tmp_path, &compiled).is_err() {
            let st = std::process::Command::new("cp").arg("-R").arg(&tmp_path).arg(&compiled).status()?;
            if !st.success() {
                bail!("could not cache compiled model at {}", compiled.display());
            }
        }
    }
    let cfg = unsafe { MLModelConfiguration::new() };
    unsafe { cfg.setComputeUnits(units.ml()) };
    unsafe { MLModel::modelWithContentsOfURL_configuration_error(&ns_url(&compiled), &cfg) }
        .map_err(ns_err)
        .with_context(|| format!("loading {name}"))
}

fn new_array(shape: &[usize]) -> Result<Retained<MLMultiArray>> {
    let nums: Vec<Retained<NSNumber>> = shape.iter().map(|&s| NSNumber::new_isize(s as isize)).collect();
    let shape = NSArray::from_retained_slice(&nums);
    unsafe { MLMultiArray::initWithShape_dataType_error(MLMultiArray::alloc(), &shape, MLMultiArrayDataType::Float32) }.map_err(ns_err)
}

fn dims(a: &MLMultiArray) -> (Vec<usize>, Vec<usize>) {
    let shape = unsafe { a.shape() };
    let strides = unsafe { a.strides() };
    (
        shape.iter().map(|n| n.as_isize() as usize).collect(),
        strides.iter().map(|n| n.as_isize() as usize).collect(),
    )
}

/// Write a contiguous f32 slice into a freshly created (contiguous) Float32 array.
fn fill(a: &MLMultiArray, src: &[f32]) -> Result<()> {
    let (shape, _) = dims(a);
    if shape.iter().product::<usize>() != src.len() {
        bail!("fill: shape {shape:?} vs {} values", src.len());
    }
    #[allow(deprecated)]
    let ptr = unsafe { a.dataPointer() }.as_ptr() as *mut f32;
    unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), ptr, src.len()) };
    Ok(())
}

/// Read any Float32/Float16 array (honouring strides) into a contiguous Vec<f32>.
fn read(a: &MLMultiArray) -> Result<Vec<f32>> {
    let (shape, strides) = dims(a);
    let n: usize = shape.iter().product();
    let dt = unsafe { a.dataType() };
    #[allow(deprecated)]
    let base = unsafe { a.dataPointer() }.as_ptr();
    // fast path: contiguous Float32
    let contiguous = {
        let mut expect = 1usize;
        let mut ok = true;
        for d in (0..shape.len()).rev() {
            if shape[d] > 1 && strides[d] != expect {
                ok = false;
            }
            expect *= shape[d];
        }
        ok
    };
    if contiguous && dt == MLMultiArrayDataType::Float32 {
        return Ok(unsafe { std::slice::from_raw_parts(base as *const f32, n) }.to_vec());
    }
    let mut out = Vec::with_capacity(n);
    let rank = shape.len();
    let mut idx = vec![0usize; rank];
    for _ in 0..n {
        let off: usize = idx.iter().zip(&strides).map(|(i, s)| i * s).sum();
        let v = if dt == MLMultiArrayDataType::Float32 {
            unsafe { *(base as *const f32).add(off) }
        } else if dt == MLMultiArrayDataType::Float16 {
            f16_to_f32(unsafe { *(base as *const u16).add(off) })
        } else {
            bail!("unsupported output dtype {dt:?}");
        };
        out.push(v);
        for d in (0..rank).rev() {
            idx[d] += 1;
            if idx[d] < shape[d] {
                break;
            }
            idx[d] = 0;
        }
    }
    Ok(out)
}

fn f16_to_f32(h: u16) -> f32 {
    let s = ((h >> 15) & 1) as u32;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = if e == 0 {
        if m == 0 {
            s << 31
        } else {
            let mut e2 = 127 - 15 + 1;
            let mut m2 = m;
            while m2 & 0x400 == 0 {
                m2 <<= 1;
                e2 -= 1;
            }
            (s << 31) | ((e2 as u32) << 23) | ((m2 & 0x3ff) << 13)
        }
    } else if e == 31 {
        (s << 31) | 0x7f80_0000 | (m << 13)
    } else {
        (s << 31) | ((e + 127 - 15) << 23) | (m << 13)
    };
    f32::from_bits(bits)
}

fn predict(model: &MLModel, inputs: &[(&str, &MLMultiArray)]) -> Result<Retained<ProtocolObject<dyn MLFeatureProvider>>> {
    let keys: Vec<Retained<NSString>> = inputs.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let vals: Vec<Retained<MLFeatureValue>> = inputs.iter().map(|(_, a)| unsafe { MLFeatureValue::featureValueWithMultiArray(a) }).collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let val_refs: Vec<&AnyObject> = vals.iter().map(|v| -> &AnyObject { v }).collect();
    let dict: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(&key_refs, &val_refs);
    let provider = unsafe { MLDictionaryFeatureProvider::initWithDictionary_error(MLDictionaryFeatureProvider::alloc(), &dict) }.map_err(ns_err)?;
    unsafe { model.predictionFromFeatures_error(ProtocolObject::from_ref(&*provider)) }.map_err(ns_err)
}

fn output(p: &ProtocolObject<dyn MLFeatureProvider>, name: &str) -> Result<Retained<MLMultiArray>> {
    let v = unsafe { p.featureValueForName(&NSString::from_str(name)) }.ok_or_else(|| anyhow!("model has no output {name}"))?;
    unsafe { v.multiArrayValue() }.ok_or_else(|| anyhow!("output {name} is not a multi-array"))
}

impl AppleBackend {
    pub fn new(opts: AppleOptions, budget: &mut FrameBudget) -> Result<AppleBackend> {
        let t = budget.start();
        let u = opts.units;
        let f = load_model(&opts.models, "F_appearance", u)?;
        let m = load_model(&opts.models, "M_motion", u)?;
        let (w, g, wg) = if opts.split {
            (Some(load_model(&opts.models, "W_warp", u)?), Some(load_model(&opts.models, "G_decode", u)?), None)
        } else {
            (None, None, Some(load_model(&opts.models, "WG_fused", u)?))
        };
        budget.stop("load_models_once", t);
        Ok(AppleBackend { opts, f, m, w, g, wg, feature_3d: None, kp_s: new_array(&[1, 21, 3])?, kp_d: new_array(&[1, 21, 3])? })
    }
}

impl RenderBackend for AppleBackend {
    fn info(&self) -> BackendInfo {
        BackendInfo {
            name: "apple".into(),
            device: format!("Core ML / {:?}{}", self.opts.units, if self.opts.split { " / split W,G" } else { " / fused WG" }),
            output_size: 512,
        }
    }

    fn prepare(&mut self, rgb: &[u8], budget: &mut FrameBudget) -> Result<MotionRaw> {
        if rgb.len() != 256 * 256 * 3 {
            bail!("source must be 256x256 RGB");
        }
        let mut chw = vec![0f32; 3 * 256 * 256];
        for (i, px) in rgb.chunks(3).enumerate() {
            for c in 0..3 {
                chw[c * 256 * 256 + i] = px[c] as f32 / 255.0;
            }
        }
        let img = new_array(&[1, 3, 256, 256])?;
        fill(&img, &chw)?;
        autoreleasepool(|_| -> Result<MotionRaw> {
            // warm-up, then the timed once-per-character passes
            predict(&self.f, &[("image", &img)])?;
            let t = budget.start();
            let fo = predict(&self.f, &[("image", &img)])?;
            self.feature_3d = Some(output(&fo, "feature_3d")?);
            budget.stop("F_appearance_once", t);
            predict(&self.m, &[("image", &img)])?;
            let t = budget.start();
            let mo = predict(&self.m, &[("image", &img)])?;
            budget.stop("M_motion_once", t);
            Ok(MotionRaw {
                kp: out_vec(&mo, "kp")?,
                exp: out_vec(&mo, "exp")?,
                pitch: out_vec(&mo, "pitch")?,
                yaw: out_vec(&mo, "yaw")?,
                roll: out_vec(&mo, "roll")?,
                t: out_vec(&mo, "t")?,
                scale: out_vec(&mo, "scale")?[0],
            })
        })
    }

    fn render(&mut self, kp_s: &Kp, kp_d: &Kp, out: &mut Frame, budget: &mut FrameBudget) -> Result<()> {
        let feat = self.feature_3d.as_ref().ok_or_else(|| anyhow!("prepare() first"))?;
        fill(&self.kp_s, &flatten_f32(kp_s))?;
        fill(&self.kp_d, &flatten_f32(kp_d))?;
        let ins = [("feature_3d", &**feat), ("kp_source", &*self.kp_s), ("kp_driving", &*self.kp_d)];
        autoreleasepool(|_| -> Result<()> {
            let image = if let Some(wg) = &self.wg {
                let t = budget.start();
                let o = predict(wg, &ins)?;
                budget.stop("WG_fused", t);
                output(&o, "image")?
            } else {
                let t = budget.start();
                let wo = predict(self.w.as_ref().unwrap(), &ins)?;
                let warped = output(&wo, "warped")?;
                budget.stop("W_warp", t);
                let t = budget.start();
                let go = predict(self.g.as_ref().unwrap(), &[("warped", &*warped)])?;
                budget.stop("G_decode", t);
                output(&go, "image")?
            };
            let t = budget.start();
            let v = read(&image)?;
            let n = 512 * 512;
            if v.len() != 3 * n {
                bail!("decoder output has {} values", v.len());
            }
            if out.width != 512 || out.height != 512 {
                *out = Frame::new(512, 512);
            }
            for i in 0..n {
                for c in 0..3 {
                    out.rgb[i * 3 + c] = (v[c * n + i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
            budget.stop("readback", t);
            Ok(())
        })
    }
}

fn out_vec(p: &ProtocolObject<dyn MLFeatureProvider>, name: &str) -> Result<Vec<f32>> {
    let a = output(p, name)?;
    read(&a)
}
