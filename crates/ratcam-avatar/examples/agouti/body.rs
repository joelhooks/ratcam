//! A coat on a real body: one `.safetensors` file with the skin mesh and every hair.
//!
//! Right-handed millimetres, +X to the viewer's right, +Y up, +Z toward the camera.
//! The string metadata must hold `version: "2"` and `units: "mm"`. Arrays:
//!
//! | name          | type       | meaning                                            |
//! |---------------|------------|----------------------------------------------------|
//! | `counts`      | U32 `[n]`  | points in each hair, at least 2                    |
//! | `kind`        | U8 `[n]`   | 0 under, 1 guard, 2 pale, 3 pale and 4 dark whisker |
//! | `points`      | F32 `[p,4]`| x, y, z, radius; hair after hair, root to tip      |
//! | `skin`        | F32 `[p,4]`| unit skin direction and height above the skin      |
//! | `body_points` | F32 `[v,3]`| skin mesh vertices                                 |
//! | `body_tris`   | U32 `[t,3]`| vertex indices, counter-clockwise from outside     |
//!
//! `skin` belongs to the nearest place on the body, not to the hair's root.
//! Other arrays are ignored. Pigment stays in its own file, one row per hair.
use super::*;
use anyhow::Context;
use std::collections::HashMap;

/// The mesh that hides the hairs behind it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) struct Body {
    /// Position, then normal.
    pub points: Vec<[f32; 6]>,
    pub tris: Vec<[u32; 3]>,
}

#[derive(serde::Deserialize)]
struct Array {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

struct File<'a> {
    arrays: HashMap<String, serde_json::Value>,
    data: &'a [u8],
}

impl<'a> File<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self> {
        let (size, rest) = bytes.split_first_chunk::<8>().context("no header")?;
        let size = usize::try_from(u64::from_le_bytes(*size))?;
        let (head, data) = rest.split_at_checked(size).context("header cut short")?;
        let arrays: HashMap<String, serde_json::Value> = serde_json::from_slice(head)?;
        let about = |key| {
            arrays
                .get("__metadata__")
                .and_then(|m| m.get(key)?.as_str())
        };
        ensure!(
            about("version") == Some("2") && about("units") == Some("mm"),
            "expected version 2 in mm"
        );
        Ok(Self { arrays, data })
    }

    /// Rows of `C` little-endian values, each `B` bytes.
    fn rows<const B: usize, const C: usize, T>(
        &self,
        name: &str,
        dtype: &str,
        read: fn([u8; B]) -> T,
    ) -> Result<Vec<[T; C]>> {
        let array = self
            .arrays
            .get(name)
            .with_context(|| format!("no {name}"))?;
        let a: Array = serde_json::from_value(array.clone())?;
        let flat = C == 1 && a.shape.len() == 1;
        ensure!(
            a.dtype == dtype && (flat || (a.shape.len() == 2 && a.shape[1] == C)),
            "{name} is {} {:?}, not {dtype} by {C}",
            a.dtype,
            a.shape
        );
        let [from, to] = a.data_offsets;
        let raw = self
            .data
            .get(from..to)
            .with_context(|| format!("{name} runs past the end of the file"))?;
        ensure!(
            a.shape[0].checked_mul(B * C) == Some(raw.len()),
            "{name} holds {} bytes for {:?}",
            raw.len(),
            a.shape
        );
        let value = |b: &[u8]| read(b.try_into().expect("chunk size"));
        Ok(raw
            .chunks_exact(B * C)
            .map(|row| std::array::from_fn(|i| value(&row[i * B..][..B])))
            .collect())
    }

    fn floats<const C: usize>(&self, name: &str) -> Result<Vec<[f32; C]>> {
        let rows = self.rows(name, "F32", f32::from_le_bytes)?;
        let bad = rows.iter().position(|r| r.iter().any(|v| !v.is_finite()));
        ensure!(bad.is_none(), "{name} row {} is not finite", bad.unwrap());
        Ok(rows)
    }
}

pub(super) fn load(bytes: &[u8], pigment: Option<Pigment>) -> Result<Coat> {
    let file = File::open(bytes)?;
    let counts: Vec<[u32; 1]> = file.rows("counts", "U32", u32::from_le_bytes)?;
    let kinds: Vec<[u8; 1]> = file.rows("kind", "U8", u8::from_le_bytes)?;
    let points: Vec<[f32; 4]> = file.floats("points")?;
    let skin: Vec<[f32; 4]> = file.floats("skin")?;
    let total: usize = counts.iter().map(|[n]| *n as usize).sum();
    ensure!(
        !counts.is_empty() && counts.len() == kinds.len(),
        "{} counts for {} kinds",
        counts.len(),
        kinds.len()
    );
    ensure!(
        total == points.len() && total == skin.len(),
        "counts add up to {total}, with {} points and {} skin rows",
        points.len(),
        skin.len()
    );
    let kinds = kinds.concat();
    let body = mesh(
        file.floats("body_points")?,
        file.rows("body_tris", "U32", u32::from_le_bytes)?,
    )?;
    let mut coat = Coat::new(pigment, &kinds)?;
    coat.camera = frame(&body);
    let mut at = 0;
    for (i, [n]) in counts.into_iter().enumerate() {
        let span = at..at + n as usize;
        at = span.end;
        let hair = || format!("hair {i}");
        let mut out = Vec::with_capacity(span.len());
        for [x, y, z, height] in &skin[span.clone()] {
            let normal = Vec3::new(*x, *y, *z);
            ensure!(
                (normal.length() - 1.).abs() < 1e-3,
                "{}: skin direction is {} long, not 1",
                hair(),
                normal.length()
            );
            // Below the centre of the standard ball the direction would flip.
            ensure!(*height > -CORE, "{}: {height} mm above the skin", hair());
            out.push(normal.normalize() * (CORE + height));
        }
        let points: Vec<_> = points[span]
            .iter()
            .map(|[x, y, z, r]| (Vec3::new(*x, *y, *z), *r))
            .collect();
        coat.import(i, &points, Some(&out)).with_context(hair)?;
    }
    coat.body = Some(body);
    Ok(coat)
}

fn mesh(points: Vec<[f32; 3]>, tris: Vec<[u32; 3]>) -> Result<Body> {
    ensure!(!tris.is_empty(), "no body triangles");
    let mut normals = vec![Vec3::ZERO; points.len()];
    for (i, tri) in tris.iter().enumerate() {
        let corner = |k: usize| points.get(tri[k] as usize).copied().map(Vec3::from);
        let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) else {
            anyhow::bail!("body triangle {i} needs a vertex past {}", points.len());
        };
        // Twice the area, so big faces count for more.
        let n = (b - a).cross(c - a);
        for v in tri {
            normals[*v as usize] += n;
        }
    }
    let points = points
        .into_iter()
        .zip(normals)
        .map(|([x, y, z], n)| {
            let n = n.normalize_or_zero();
            [x, y, z, n.x, n.y, n.z]
        })
        .collect();
    Ok(Body { points, tris })
}

/// Fit the body's height with room for fur, and keep every turn inside the depth range.
fn frame(body: &Body) -> Camera {
    let (mut low, mut high, mut reach) = (f32::MAX, f32::MIN, 0_f32);
    for [x, y, z, ..] in &body.points {
        low = low.min(*y);
        high = high.max(*y);
        reach = reach.max(x.hypot(*z));
    }
    Camera {
        high: 1.08 * (high - low),
        mid: 0.5 * (low + high),
        deep: 3. * reach,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two hairs on a tetrahedron, with one array swapped out.
    fn file(swap: &str, dtype: &str, shape: &str, bytes: &[u8]) -> Vec<u8> {
        let f = |v: &[f32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
        let u = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
        let hairs = [
            [0., 5., 0., 0.02],
            [0., 6., 0., 0.01],
            [0., 5., 1., 0.02],
            [0., 6., 2., 0.02],
            [0., 6., 4., 0.01],
        ];
        let skin = [
            [0., 1., 0., 0.],
            [0., 1., 0., 1.],
            [0., 0., 1., -0.5],
            [0., 0., 1., 0.5],
            [0., 0., 1., 2.],
        ];
        let corners = [0., 5., 0., -5., -5., 5., 5., -5., 5., 0., -5., -5.];
        let arrays = [
            ("counts", "U32", "[2]", u(&[2, 3])),
            ("kind", "U8", "[2]", vec![0, 1]),
            ("points", "F32", "[5,4]", f(&hairs.concat())),
            ("skin", "F32", "[5,4]", f(&skin.concat())),
            ("body_points", "F32", "[4,3]", f(&corners)),
            ("root_tri", "I64", "[2]", vec![0; 16]), // unknown, so ignored
            (
                "body_tris",
                "U32",
                "[4,3]",
                u(&[0, 1, 2, 0, 2, 3, 0, 3, 1, 1, 3, 2]),
            ),
        ];
        let mut head = r#"{"__metadata__":{"version":"2","units":"mm"}"#.to_owned();
        let mut data = Vec::new();
        for (name, d, s, raw) in &arrays {
            let (d, s, raw) = if *name == swap {
                (dtype, shape, bytes)
            } else {
                (*d, *s, &raw[..])
            };
            let from = data.len();
            data.extend_from_slice(raw);
            let to = data.len();
            head +=
                &format!(r#","{name}":{{"dtype":"{d}","shape":{s},"data_offsets":[{from},{to}]}}"#);
        }
        head += "}";
        [
            &(head.len() as u64).to_le_bytes()[..],
            head.as_bytes(),
            &data,
        ]
        .concat()
    }

    #[test]
    fn hairs_carry_their_own_skin() {
        let coat = load(&file("", "", "", &[]), None).unwrap();
        assert_eq!((coat.strands, coat.segments.len()), (2, 3));
        assert_eq!(coat.segments[0][5][..3], [0., 30., 0.]);
        assert_eq!(coat.segments[0][6][..3], [0., 31., 0.]);
        assert_eq!(coat.segments[1][5][..3], [0., 0., 29.5]);
        assert_eq!(coat.segments[2][6][..3], [0., 0., 32.]);
        assert_eq!(coat.segments[2][4][0], 1.);
        let body = coat.body.unwrap();
        for [x, y, z, nx, ny, nz] in body.points {
            let centre = Vec3::new(0., -2.5, 1.25);
            assert!((Vec3::new(x, y, z) - centre).dot(Vec3::new(nx, ny, nz)) > 0.);
        }
        assert_eq!(coat.camera.mid, 0.);
    }

    #[test]
    fn broken_files_are_refused() {
        let zeros = [0; 80];
        for (name, dtype, shape, bytes) in [
            ("counts", "U32", "[2]", &[2, 0, 0, 0, 4, 0, 0, 0][..]), // one point too many
            ("counts", "I64", "[1]", &zeros[..8]),
            ("kind", "U8", "[2]", &[0, 5]),
            ("kind", "U8", "[3]", &[0, 0, 0]),
            ("points", "F32", "[5,4]", &zeros), // every point in one place
            ("points", "F32", "[4,4]", &zeros[..64]),
            ("points", "F32", "[5,4]", &[255; 80]),
            ("skin", "F32", "[5,4]", &zeros), // no direction
            ("skin", "F32", "[5,4]", &zeros[..64]),
            ("body_tris", "U32", "[1,3]", &[9; 12]),
            ("body_tris", "U32", "[0,3]", &[]),
        ] {
            assert!(
                load(&file(name, dtype, shape, bytes), None).is_err(),
                "{name} {shape}"
            );
        }
        let good = file("", "", "", &[]);
        assert!(load(&good[..good.len() - 1], None).is_err());
        assert!(load(&good[..40], None).is_err());
        assert!(load(b"{}", None).is_err());
    }
}
