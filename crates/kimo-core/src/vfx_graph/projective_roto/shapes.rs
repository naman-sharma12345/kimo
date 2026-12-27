//! Index-corresponded artist keys in *reference* space. The measured plane
//! track stays unmodified; controls are interpolated before its homography.
use super::{ExtraContour, Point, Role, Spec, Value, Vertex};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ShapeKey {
    pub(super) t: f64,
    pub(super) points: Vec<Vertex>,
    #[serde(default)]
    pub(super) contours: Vec<ExtraContour>,
}

// Bound and check the raw layout before serde allocates vectors for every key.
// No implicit insertions, deletions, nearest correspondence, or changed roles.
pub(super) fn check_key_counts(v: &Value) -> Result<(), String> {
    let Some(raw) = v.get("shape_keys") else {
        return Ok(());
    };
    let keys = raw
        .as_array()
        .filter(|ks| (1..=32).contains(&ks.len()))
        .ok_or("projective roto shape_keys must contain 1..32 complete shape refinements")?;
    let count = |v: &Value| v.get("points").and_then(Value::as_array).map(Vec::len);
    let base = count(v)
        .filter(|n| (3..=256).contains(n))
        .ok_or("projective roto shape_keys need a valid base path")?;
    let extras = |v: &Value| {
        v.get("contours")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0)
    };
    let nc = extras(v);
    if nc > 31 {
        return Err("projective roto shape_keys exceed 31 additional contours".into());
    }
    let mut vertices = 0usize;
    for k in keys {
        if count(k) != Some(base)
            || extras(k) != nc
            || k.get("contours").is_some() != v.get("contours").is_some()
        {
            return Err("projective roto shape_keys cannot change vertex or contour counts".into());
        }
        vertices += base;
        for j in 0..nc {
            let a = &v["contours"][j];
            let b = &k["contours"][j];
            let n = count(a)
                .filter(|x| (3..=256).contains(x))
                .ok_or("projective roto shape_keys invalid base contour")?;
            if a.get("role") != b.get("role") || count(b) != Some(n) {
                return Err("projective roto shape_keys require matching contour roles and vertex counts in declared order".into());
            }
            vertices += n;
        }
        if vertices > 4096 {
            return Err(
                "projective roto shape_keys exceed 4096 additional authored vertices".into(),
            );
        }
    }
    Ok(())
}
fn blend(a: Point, b: Point, t: f64) -> Point {
    [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]
}
impl Spec {
    pub(super) fn curves_at(&self, t: f64) -> Vec<(bool, Vec<[Point; 4]>)> {
        if self.shape_keys.is_empty() {
            return self.compound_curves();
        }
        let i = self.shape_keys.partition_point(|k| k.t <= t);
        let (t0, base, extras) = if i == 0 {
            (0., self.points.as_slice(), self.contours.as_slice())
        } else {
            let k = &self.shape_keys[i - 1];
            (k.t, k.points.as_slice(), k.contours.as_slice())
        };
        let next = self.shape_keys.get(i);
        // Exact-key and post-last times use authored controls, not arithmetic
        // approximations to the endpoint. Near-zero tolerated graph time uses base.
        let u = next.map_or(0., |k| ((t - t0) / (k.t - t0)).clamp(0., 1.));
        let curves = |a: &[Vertex], b: Option<&[Vertex]>| {
            let mut c = Self::curves_for(a);
            if let Some(b) = b.filter(|_| u > 0.) {
                for (curve, other) in c.iter_mut().zip(Self::curves_for(b)) {
                    for j in 0..4 {
                        curve[j] = blend(curve[j], other[j], u);
                    }
                }
            }
            c
        };
        std::iter::once((false, curves(base, next.map(|k| k.points.as_slice()))))
            .chain(extras.iter().enumerate().map(|(i, c)| {
                (
                    c.role == Role::Hole,
                    curves(&c.points, next.map(|k| k.contours[i].points.as_slice())),
                )
            }))
            .collect()
    }
}
