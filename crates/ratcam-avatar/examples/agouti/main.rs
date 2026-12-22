//! Isolated ortho lookdev: run `cargo run --release -p ratcam-avatar --example agouti -- NEW_DIR`.
//! A coat is either the standard ball's JSON or a whole body's `.safetensors` (see `body.rs`).
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use std::{f32::consts::TAU, path::Path};

mod body;
#[cfg(target_os = "macos")]
mod metal;

/// Radius of the standard ball, in millimetres.
const CORE: f32 = 30.;

// Each instance is one tapered segment. Tangents agree at shared endpoints,
// so rotating the object never opens cracks in the camera-facing ribbons.
// Both ends' position, tangent, material, then both ends' skin vector.
type Segment = [[f32; 4]; 7];
#[derive(Default)]
struct Coat {
    segments: Vec<Segment>,
    strands: usize,
    /// Linear root, band and tip per pigment. Row 0 is unused: it means the shader's own ramps.
    ramps: Vec<[[f32; 4]; 3]>,
    /// Kind and pigment row of each imported hair.
    hairs: Vec<(u8, usize)>,
    camera: Camera,
    /// What the hair grows on. None means the standard ball, which the shader draws itself.
    body: Option<body::Body>,
}

/// Level orthographic view in millimetres: its height, the height it centres on,
/// and its depth range about the origin.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Camera {
    high: f32,
    mid: f32,
    deep: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            high: 100.,
            mid: 0.8,
            deep: 120.,
        }
    }
}

impl Coat {
    /// An empty coat, ready for one `import` per kind.
    fn new(pigment: Option<Pigment>, kinds: &[u8]) -> Result<Self> {
        ensure!(!kinds.is_empty(), "missing strands");
        if let Some(i) = kinds.iter().position(|k| *k > 4) {
            anyhow::bail!("hair {i} is unknown kind {}", kinds[i]);
        }
        let (ramps, rows) = match pigment {
            Some(p) => p.resolve(kinds)?,
            None => (Vec::new(), vec![0; kinds.len()]),
        };
        Ok(Self {
            ramps,
            hairs: kinds.iter().copied().zip(rows).collect(),
            ..Self::default()
        })
    }

    fn import(&mut self, i: usize, points: &[(Vec3, f32)], skin: Option<&[Vec3]>) -> Result<()> {
        ensure!(
            points.iter().all(|(_, r)| (0.0..=1.0).contains(r)),
            "invalid radius"
        );
        let (kind, row) = self.hairs[i];
        self.strand(points, skin, kind as f32, 1., row as f32)
    }

    /// `skin` is the skin's direction at each point, `CORE` plus its height above the skin long.
    /// On the ball that is the point itself, so None means the ball.
    fn strand(
        &mut self,
        points: &[(Vec3, f32)],
        skin: Option<&[Vec3]>,
        kind: f32,
        tint: f32,
        pigment: f32,
    ) -> Result<()> {
        ensure!(points.len() >= 2);
        let mut length = vec![0.];
        for pair in points.windows(2) {
            let step = pair[0].0.distance(pair[1].0);
            ensure!(step.is_finite() && step > 0., "two points in one place");
            length.push(length.last().unwrap() + step);
        }
        let end = points.len() - 1;
        let tangent = |i: usize| {
            let d = points[(i + 1).min(end)].0 - points[i.saturating_sub(1)].0;
            d.normalize_or_zero()
                .extend(length[i] / length[end])
                .to_array()
        };
        let pos = |i: usize| points[i].0.extend(points[i].1).to_array();
        let out = |i: usize| skin.map_or(points[i].0, |s| s[i]).extend(0.).to_array();
        // Spread evenly, so neighbours in one lock don't all keep the same samples.
        let pick = (self.strands as f64 * 0.618_033_988_749_894_9).fract() as f32;
        self.strands += 1;
        for i in 0..end {
            self.segments.push([
                pos(i),
                pos(i + 1),
                tangent(i),
                tangent(i + 1),
                [kind, tint, pigment, pick],
                out(i),
                out(i + 1),
            ]);
        }
        Ok(())
    }
}

#[derive(serde::Deserialize)]
struct Groom {
    version: u32,
    units: String,
    core_radius: f32,
    strands: Vec<Strand>,
}

#[derive(serde::Deserialize)]
struct Strand {
    #[serde(rename = "type")]
    kind: String,
    clump: i32,
    child: u32,
    points: Vec<[f32; 4]>,
}

/// Pigment for one groom, kept beside it so a colour change never touches the strands.
/// Row 0 of each palette is the default ramp. Pale fibres and whiskers always use row 0.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Pigment {
    version: u32,
    parent: Parent,
    palette: Palette,
    /// One palette row per strand, in the groom's order.
    index: Vec<usize>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Parent {
    #[serde(rename = "sha256")]
    _sha256: String,
    strands: usize,
}

/// sRGB hex stops at the ramps' existing positions.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Palette {
    under: Vec<[String; 2]>,
    guard: Vec<[String; 3]>,
}

const UNDER: [&str; 2] = ["554639", "9D8773"];
const GUARD: [&str; 3] = ["493729", "D3B487", "362B26"];
const MAX_RAMPS: usize = 64;

fn linear(hex: &str) -> Result<[f32; 4]> {
    ensure!(
        hex.len() == 6 && hex.is_ascii(),
        "expected RRGGBB, not {hex}"
    );
    let mut c = [1.; 4];
    for (i, c) in c.iter_mut().take(3).enumerate() {
        let v = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16)? as f32 / 255.;
        *c = if v < 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        };
    }
    Ok(c)
}

impl Pigment {
    /// Colour ramps, with guard rows after the undercoat rows, and one row per strand.
    fn resolve(self, kinds: &[u8]) -> Result<(Vec<[[f32; 4]; 3]>, Vec<usize>)> {
        let Palette { under, guard } = self.palette;
        ensure!(self.version == 1, "expected pigment v1");
        ensure!(
            self.parent.strands == kinds.len() && self.index.len() == kinds.len(),
            "pigment has {} rows for {} strands",
            self.index.len(),
            kinds.len()
        );
        ensure!(
            under.first().is_some_and(|r| *r == UNDER)
                && guard.first().is_some_and(|r| *r == GUARD),
            "row 0 must be the default ramp"
        );
        ensure!(under.len() + guard.len() <= MAX_RAMPS, "too many ramps");
        let mut ramps = Vec::new();
        for [root, tip] in &under {
            ramps.push([linear(root)?, linear(tip)?, linear(tip)?]);
        }
        for [root, band, tip] in &guard {
            ramps.push([linear(root)?, linear(band)?, linear(tip)?]);
        }
        let mut rows = Vec::with_capacity(kinds.len());
        for (i, kind) in self.index.into_iter().zip(kinds) {
            let (len, start) = match kind {
                0 => (under.len(), 0),
                1 => (guard.len(), under.len()),
                _ => (1, 0),
            };
            ensure!(i < len, "no pigment row {i} for kind {kind}");
            rows.push(if i == 0 { 0 } else { start + i });
        }
        Ok((ramps, rows))
    }
}

impl Groom {
    fn build(self, pigment: Option<Pigment>) -> Result<Coat> {
        ensure!(
            self.version == 1 && self.units == "mm" && self.core_radius == CORE,
            "expected v1, mm and a 30 mm core"
        );
        let kind = |strand: &Strand| {
            Ok(match strand.kind.as_str() {
                "under" => 0,
                "guard" | "wisp" => 1,
                "pale" => 2,
                "whisker" if strand.child % 2 == 0 => 3,
                "whisker" => 4,
                other => anyhow::bail!("unknown fibre {other}"),
            })
        };
        let kinds: Vec<_> = self.strands.iter().map(kind).collect::<Result<_>>()?;
        let mut coat = Coat::new(pigment, &kinds)?;
        for (i, strand) in self.strands.into_iter().enumerate() {
            let points: Vec<_> = strand
                .points
                .into_iter()
                .map(|[x, y, z, r]| (Vec3::new(x, y, z), r))
                .collect();
            coat.import(i, &points, None)
                .with_context(|| format!("clump {} child {}", strand.clump, strand.child))?;
        }
        Ok(coat)
    }
}

// A fixed diagnostic groom for tuning before importing artist guides.
fn sphere() -> Result<Coat> {
    let mut coat = Coat::default();
    let mut seed = 19_u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / 16777216.
    };
    for g in 0..410 {
        let y = (g as f32 + 0.5) / 205. - 1.;
        let r = (1. - y * y).sqrt();
        let a = g as f32 * 2.3999631;
        let normal = Vec3::new(r * a.cos(), y, r * a.sin());
        let side = Vec3::new(-a.sin(), 0., a.cos());
        let up = normal.cross(side);
        let crown = Vec3::new(0.19, 0.53, 0.83);
        let flow = -crown
            + normal * normal.dot(crown)
            + 0.43 * (normal.y * 7.).sin() * normal.cross(crown);
        let dir =
            (flow.normalize_or_zero() + side * (rand() - 0.5) * 1.9 + up * (rand() - 0.5) * 1.7)
                .normalize_or_zero();
        let lay = 1.02 + 0.37 * rand();
        let tone = 0.26 + 1.2 * rand();
        for child in 0..350 {
            let phi = TAU * rand();
            let offset = 5.2 * rand().sqrt() * (side * phi.cos() + up * phi.sin());
            let root = (normal * 30. + offset).normalize();
            let pale = rand() < 0.17;
            let (kind, len, radius, steps) = match child {
                0..=2 => (if pale { 2. } else { 1. }, 12. + 5. * rand(), 0.035, 5),
                3..=68 => (if pale { 2. } else { 1. }, 7. + 4. * rand(), 0.052, 7),
                _ => (0., 4. + 2. * rand(), 0.056, 6),
            };
            let under = kind == 0.;
            let spread = if under { 1.2 } else { 0.45 };
            let sweep = (dir + (rand() - 0.5) * spread * side + (rand() - 0.5) * spread * up)
                .normalize_or_zero();
            let cross = root.cross(sweep);
            let mut p = root * 29.93;
            let mut points = vec![(p, radius)];
            let bend = (rand() - 0.5) * 0.28 - if child < 3 { 0.35 } else { 0. };
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                let angle = lay * (0.51 + 0.87 * t) + bend;
                let wave = if under {
                    0.66 * (phi + 9. * t).sin()
                } else {
                    0.20 * (phi + 5. * t).sin()
                };
                let incline = if under {
                    0.86 * angle + wave * 0.32
                } else {
                    angle
                };
                let d = root * incline.cos() + sweep * incline.sin() + cross * wave
                    - offset * (0.16 * t);
                p += d.normalize_or_zero() * len / steps as f32;
                let taper = if kind == 2. { t.powi(4) } else { t * t };
                points.push((p, radius * (1. - 0.94 * taper)));
            }
            coat.strand(&points, None, kind, tone * (0.55 + 0.9 * rand()), 0.)?;
        }
    }
    for (i, x) in [-1., 1.].into_iter().enumerate() {
        for j in 0..4 {
            let root = Vec3::new(if i == 0 { 5. } else { 19. }, j as f32 * 0.9 - 2., 26.)
                .normalize()
                * 30.;
            let points: Vec<_> = (0..=20)
                .map(|k| {
                    let t = k as f32 / 20.;
                    let delta = Vec3::new(
                        x * (16. + 3. * j as f32),
                        (j as f32 - 1.) * 4. - 10. * t + x * 6.,
                        16. - 7. * t,
                    );
                    (root + t * delta, 0.085 * (1. - 0.95 * t))
                })
                .collect();
            let kind = if i == 0 || j == 0 { 3. } else { 4. };
            coat.strand(&points, None, kind, 1., 0.)?;
        }
    }
    Ok(coat)
}

fn yaw(frame: usize) -> f32 {
    35_f32.to_radians() * (TAU * (frame % 180) as f32 / 180.).sin()
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    ensure!(
        (2..=5).contains(&args.len()),
        "NEW_DIR [still|turn|bench] [ball.json|body.safetensors [pigment.json]]"
    );
    let path = Path::new(&args[1]);
    let mode = args.get(2).and_then(|s| s.to_str()).unwrap_or("still");
    ensure!(matches!(mode, "still" | "turn" | "bench"));
    let coat = match args.get(3) {
        Some(file) => {
            let pigment = args
                .get(4)
                .map(|p| anyhow::Ok(serde_json::from_slice::<Pigment>(&std::fs::read(p)?)?))
                .transpose()?;
            let bytes = std::fs::read(file)?;
            if Path::new(file)
                .extension()
                .is_some_and(|e| e == "safetensors")
            {
                body::load(&bytes, pigment)?
            } else {
                serde_json::from_slice::<Groom>(&bytes)?.build(pigment)?
            }
        }
        None => sphere()?,
    };
    eprintln!("{} segments, initial yaw {}", coat.segments.len(), yaw(0));
    #[cfg(target_os = "macos")]
    return metal::run(path, mode, &coat);
    #[cfg(not(target_os = "macos"))]
    anyhow::bail!("{} requires Metal", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imported_radii_are_not_diameters() {
        let json = r#"{"version":1,"units":"mm","core_radius":30,"strands":[{"type":"guard","clump":7,"child":24,"points":[[0,0,30,0.029],[0,1,33,0.002]]}]}"#;
        let coat = serde_json::from_str::<Groom>(json)
            .unwrap()
            .build(None)
            .unwrap();
        assert_eq!(coat.segments[0][0][3], 0.029);
        assert_eq!(coat.segments[0][1][3], 0.002);
        assert_eq!(coat.segments[0][4], [1., 1., 0., 0.]);
        // On the ball each point is its own skin vector.
        assert_eq!(coat.segments[0][6], [0., 1., 33., 0.]);
        assert!(
            serde_json::from_str::<Groom>(&json.replace("mm", "cm"))
                .unwrap()
                .build(None)
                .is_err()
        );
    }
    #[test]
    fn pigment_rows_follow_strand_order() {
        let strand = |kind: &str| {
            format!(
                r#"{{"type":"{kind}","clump":0,"child":0,"points":[[0,0,30,0.02],[0,1,33,0.01]]}}"#
            )
        };
        let groom = format!(
            r#"{{"version":1,"units":"mm","core_radius":30,"strands":[{}]}}"#,
            ["under", "guard", "pale", "wisp"].map(strand).join(",")
        );
        let pigment = |index: &str, root: &str| {
            format!(
                r#"{{"version":1,"parent":{{"sha256":"","strands":4}},"palette":{{
                "under":[["554639","9D8773"],["000000","FFFFFF"]],
                "guard":[["{root}","D3B487","362B26"],["FF0000","00FF00","0000FF"]]}},"index":{index}}}"#
            )
        };
        let build = |index: &str, root: &str| {
            serde_json::from_str::<Groom>(&groom)
                .unwrap()
                .build(Some(serde_json::from_str(&pigment(index, root)).unwrap()))
        };
        let coat = build("[1,1,0,0]", "493729").unwrap();
        let rows: Vec<_> = coat.segments.iter().map(|s| s[4][2]).collect();
        assert_eq!(rows, [1., 3., 0., 0.]);
        assert_eq!(coat.ramps[3][1], [0., 1., 0., 1.]);
        for (index, root) in [
            ("[1,1,1,0]", "493729"), // pale stays on the default
            ("[2,0,0,0]", "493729"),
            ("[0,0,0]", "493729"),
            ("[0,0,0,0]", "493728"), // row 0 is the control
        ] {
            assert!(build(index, root).is_err(), "{index} {root}");
        }
    }
    #[test]
    fn bands_follow_arc_length() {
        let mut coat = Coat::default();
        coat.strand(
            &[
                (Vec3::ZERO, 1.),
                (Vec3::X, 0.5),
                (Vec3::X + Vec3::Y * 3., 0.),
            ],
            None,
            1.,
            1.,
            0.,
        )
        .unwrap();
        let [a, b] = &coat.segments[..] else { panic!() };
        assert_eq!(a[1], b[0]);
        assert_eq!(a[3], b[2]);
        assert_eq!(a[3][3], 0.25);
        assert_eq!(b[3][3], 1.);
        assert_eq!(yaw(0), yaw(180));
        assert_eq!(yaw(45), -yaw(135));
    }
}
