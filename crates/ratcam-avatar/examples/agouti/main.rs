//! Isolated ortho lookdev: run `cargo run --release -p ratcam-avatar --example agouti -- NEW_DIR`.
use anyhow::{Result, ensure};
use glam::Vec3;
use std::{f32::consts::TAU, path::Path};

#[cfg(target_os = "macos")]
mod metal;

// Each instance is one tapered segment. Tangents agree at shared endpoints,
// so rotating the object never opens cracks in the camera-facing ribbons.
type Segment = [[f32; 4]; 5];
#[derive(Default)]
struct Coat(Vec<Segment>);

impl Coat {
    fn strand(&mut self, points: &[(Vec3, f32)], kind: f32, tint: f32) -> Result<()> {
        ensure!(points.len() >= 2);
        let mut length = vec![0.];
        for pair in points.windows(2) {
            let step = pair[0].0.distance(pair[1].0);
            ensure!(step.is_finite() && step > 0.);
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
        for i in 0..end {
            self.0.push([
                pos(i),
                pos(i + 1),
                tangent(i),
                tangent(i + 1),
                [kind, tint, 0., 0.],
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

impl Groom {
    fn build(self) -> Result<Coat> {
        ensure!(
            self.version == 1 && self.units == "mm" && self.core_radius == 30.,
            "expected v1, mm and a 30 mm core"
        );
        ensure!(!self.strands.is_empty(), "missing strands");
        let mut coat = Coat::default();
        for strand in self.strands {
            let kind = match strand.kind.as_str() {
                "under" => 0.,
                "guard" | "wisp" => 1.,
                "pale" => 2.,
                "whisker" if strand.child % 2 == 0 => 3.,
                "whisker" => 4.,
                other => anyhow::bail!("unknown fibre {other}"),
            };
            let mut points = Vec::with_capacity(strand.points.len());
            for [x, y, z, r] in strand.points {
                ensure!(
                    (0.0..=1.0).contains(&r),
                    "invalid radius at clump {} child {}",
                    strand.clump,
                    strand.child
                );
                points.push((Vec3::new(x, y, z), r));
            }
            coat.strand(&points, kind, 1.)?;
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
            coat.strand(&points, kind, tone * (0.55 + 0.9 * rand()))?;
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
            coat.strand(&points, if i == 0 || j == 0 { 3. } else { 4. }, 1.)?;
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
        (2..=4).contains(&args.len()),
        "NEW_DIR [still|turn|bench] [groom.json]"
    );
    let path = Path::new(&args[1]);
    let mode = args.get(2).and_then(|s| s.to_str()).unwrap_or("still");
    ensure!(matches!(mode, "still" | "turn" | "bench"));
    let coat = match args.get(3) {
        Some(file) => serde_json::from_slice::<Groom>(&std::fs::read(file)?)?.build()?,
        None => sphere()?,
    };
    eprintln!("{} segments, initial yaw {}", coat.0.len(), yaw(0));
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
            .build()
            .unwrap();
        assert_eq!(coat.0[0][0][3], 0.029);
        assert_eq!(coat.0[0][1][3], 0.002);
        assert!(
            serde_json::from_str::<Groom>(&json.replace("mm", "cm"))
                .unwrap()
                .build()
                .is_err()
        );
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
            1.,
            1.,
        )
        .unwrap();
        let [a, b] = &coat.0[..] else { panic!() };
        assert_eq!(a[1], b[0]);
        assert_eq!(a[3], b[2]);
        assert_eq!(a[3][3], 0.25);
        assert_eq!(b[3][3], 1.);
        assert_eq!(yaw(0), yaw(180));
        assert_eq!(yaw(45), -yaw(135));
    }
}
