//! Bounded, index-matched, purely absorbing thin sheets. This is explicit
//! optical thickness, NOT surface alpha, volumetric scattering or glass.
use super::{cross, dot, sub, unit, CutoutMaterial, Geometry, Ray, Scene, TextureSet, V3};
use crate::threed::{scene::Source, spatial::watertight_segment, texture_material::Slot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MAX_SHEETS: usize = 8;
const MAX_WORK: u64 = 128_000_000;
const GRAZING: f64 = 1e-7;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ThinAbsorber {
    pub material: usize,
    pub normal_optical_depth: V3,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<Slot>,
}

#[derive(Default, Clone, Debug, Serialize)]
pub struct AbsorberStats {
    pub validated_sheets: u64,
    pub primary_crossings: u64,
    pub foreground_shadow_crossings: u64,
    pub receiver_shadow_crossings: u64,
    pub charged_intersections_and_texels: u64,
}
impl AbsorberStats {
    pub(super) fn add(&mut self, b: Self) {
        self.validated_sheets += b.validated_sheets;
        self.primary_crossings += b.primary_crossings;
        self.foreground_shadow_crossings += b.foreground_shadow_crossings;
        self.receiver_shadow_crossings += b.receiver_shadow_crossings;
        self.charged_intersections_and_texels += b.charged_intersections_and_texels;
    }
}
#[derive(Default)]
pub(super) struct AbsorberPlan {
    by_draw: Vec<Option<ThinAbsorber>>,
    per_segment: u64,
}
fn invalid(msg: &str) -> String {
    format!("invalid_thin_absorber: {msg}")
}
fn texels(b: &ThinAbsorber) -> u64 {
    b.slot.as_ref().map_or(0, |s| if s.linear { 4 } else { 1 })
}
impl AbsorberPlan {
    pub(super) fn new(
        scene: &Scene,
        sheets: &[ThinAbsorber],
        cutouts: &[CutoutMaterial],
        maps: Option<usize>,
    ) -> Result<Self, String> {
        if sheets.is_empty() {
            return Ok(Self::default());
        }
        if sheets.len() > MAX_SHEETS {
            return Err(invalid("at most eight sheet roles"));
        }
        let forbidden: BTreeSet<_> = scene
            .materials
            .iter()
            .flat_map(|s| [&s.base, &s.occlusion, &s.normal, &s.metal_rough])
            .flatten()
            .map(|s| s.image)
            .chain(cutouts.iter().map(|c| c.slot.image))
            .collect();
        let mut used = BTreeSet::new();
        for b in sheets {
            let m = scene
                .materials
                .get(b.material)
                .ok_or_else(|| invalid("unknown material"))?;
            if !used.insert(b.material)
                || cutouts.iter().any(|c| c.material == b.material)
                || !scene.nodes.iter().any(|n| n.material == b.material)
            {
                return Err(invalid(
                    "unique instantiated role, distinct from cutout, required",
                ));
            }
            if !m.double_sided
                || m.albedo != [0.; 3]
                || m.roughness != 1.
                || m.metallic != 0.
                || m.ao_strength != 1.
                || m.normal_scale != 1.
                || [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                    .iter()
                    .any(|s| s.is_some())
            {
                return Err(invalid("sheet requires neutral sentinel: double_sided black, roughness 1, metallic 0, AO/normal scales 1, no PBR slots"));
            }
            if b.normal_optical_depth
                .iter()
                .any(|v| !v.is_finite() || !(0.0..=64.).contains(v))
            {
                return Err(invalid(
                    "normal RGB optical depths must each be finite in [0,64]",
                ));
            }
            if b.slot
                .as_ref()
                .is_some_and(|s| s.image >= maps.unwrap_or(0) || forbidden.contains(&s.image))
            {
                return Err(invalid(
                    "dedicated reviewed raw RGB optical-depth map required",
                ));
            }
        }
        let mut by_draw = Vec::with_capacity(scene.nodes.len());
        let mut n = 0;
        let mut per_segment = 0;
        for node in &scene.nodes {
            let b = sheets.iter().find(|s| s.material == node.material);
            if let Some(b) = b {
                n += 1;
                if n > MAX_SHEETS {
                    return Err(invalid("at most eight sheet instances"));
                }
                let counts = match &scene.sources[node.source] {
                    Source::Stream { stream } => (stream.vertices.len(), stream.indices.len()),
                    Source::Primitive { primitive } => primitive.counts()?,
                    _ => return Err(invalid("explicit indexed quad required")),
                };
                if counts != (4, 2) {
                    return Err(invalid(
                        "sheet must consist of four vertices and two triangles",
                    ));
                }
                per_segment += 2 + texels(b);
            }
            by_draw.push(b.cloned());
        }
        Ok(Self {
            by_draw,
            per_segment,
        })
    }
    pub(super) fn bound(&self, rays: u64) -> Result<u64, String> {
        rays.checked_mul(self.per_segment)
            .filter(|n| *n <= MAX_WORK)
            .ok_or_else(|| "limit_exceeded: registered absorber intersection/texel budget".into())
    }
    pub(super) fn is_empty(&self) -> bool {
        self.by_draw.is_empty()
    }
    pub(super) fn is_sheet(&self, draw: usize) -> bool {
        self.by_draw.get(draw).is_some_and(Option::is_some)
    }
    pub(super) fn validate_maps(&self, t: &TextureSet) -> Result<(), String> {
        let mut checked = BTreeSet::new();
        for b in self.by_draw.iter().flatten() {
            if let Some(s) = &b.slot {
                if checked.insert(s.image) {
                    t.validate_absorber_map(s)?
                }
            }
        }
        Ok(())
    }
    pub(super) fn compile<'a>(
        &'a self,
        g: &Geometry,
        t: &TextureSet,
    ) -> Result<Vec<Sheet<'a>>, String> {
        if self.is_empty() {
            return Ok(vec![]);
        }
        if self.by_draw.len() != g.surfaces.len() {
            return Err(invalid("compiled draw count differs from plan"));
        }
        let mut out = Vec::with_capacity(MAX_SHEETS);
        for (draw, b) in self.by_draw.iter().enumerate() {
            let Some(b) = b else { continue };
            let mut ids = g
                .triangles
                .iter()
                .enumerate()
                .filter(|(_, f)| f.surface == draw)
                .map(|(i, _)| i);
            let faces = [
                ids.next()
                    .ok_or_else(|| invalid("missing sheet triangle"))?,
                ids.next()
                    .ok_or_else(|| invalid("missing second triangle"))?,
            ];
            if ids.next().is_some() {
                return Err(invalid("extra sheet triangle"));
            }
            let corners = faces.map(|i| g.triangles[i].indices);
            let unique: BTreeSet<_> = corners.into_iter().flatten().collect();
            if unique.len() != 4 {
                return Err(invalid("four distinct indexed sheet corners required"));
            }
            let nonshared = [0usize, 1].map(|k| {
                corners[k]
                    .iter()
                    .position(|c| !corners[1 - k].contains(c))
                    .unwrap()
            });
            let [a, bf] = corners;
            let [i, j] = nonshared;
            if a[(i + 1) % 3] != bf[(j + 2) % 3] || a[(i + 2) % 3] != bf[(j + 1) % 3] {
                return Err(invalid("shared diagonal must run in opposite winding"));
            }
            let tri = faces.map(|id| g.index.triangle_points(id));
            let ring = [
                tri[0][i],
                tri[0][(i + 1) % 3],
                tri[1][j],
                tri[0][(i + 2) % 3],
            ];
            let n = g.triangles[faces[0]].geometric;
            let length = |v: V3| v[0].hypot(v[1]).hypot(v[2]);
            let scale = ring
                .iter()
                .map(|p| length(sub(*p, ring[0])))
                .fold(0f64, f64::max);
            if scale == 0.
                || dot(n, g.triangles[faces[1]].geometric) < 1. - 1e-10
                || dot(n, sub(ring[2], ring[0])).abs() > scale * 2e-6
            {
                return Err(invalid("non-planar or inconsistent transformed sheet"));
            }
            for k in 0..4 {
                let e = sub(ring[(k + 1) % 4], ring[k]);
                let f = sub(ring[(k + 2) % 4], ring[(k + 1) % 4]);
                if dot(cross(e, f), n) <= 1e-8 * scale * scale {
                    return Err(invalid(
                        "strictly convex, well-conditioned transformed sheet required",
                    ));
                }
            }
            let uv = corners.map(|f| f.map(|v| g.uvs[v as usize]));
            if let Some(slot) = &b.slot {
                let mut signs = [0.; 2];
                for k in 0..2 {
                    let [u, v, w] = uv[k];
                    for p in [u, v, w] {
                        t.validate_cutout_uv(slot, p)?
                    }
                    let a = [v[0] - u[0], v[1] - u[1]];
                    let c = [w[0] - u[0], w[1] - u[1]];
                    let size = a.into_iter().chain(c).map(f64::abs).fold(0., f64::max);
                    let det = a[0] * c[1] - a[1] * c[0];
                    if size == 0. || det.abs() < 1e-8 * size * size {
                        return Err(invalid("degenerate sheet UV chart"));
                    }
                    signs[k] = det.signum();
                }
                if signs[0] != signs[1] {
                    return Err(invalid("folded sheet UV chart"));
                }
            }
            out.push(Sheet {
                role: b,
                tri,
                uv,
                nonshared,
                normals: faces.map(|id| g.triangles[id].geometric),
                ring,
                scale,
            });
        }
        Ok(out)
    }
}
pub(super) struct Sheet<'a> {
    role: &'a ThinAbsorber,
    tri: [[V3; 3]; 2],
    uv: [[[f64; 2]; 3]; 2],
    nonshared: [usize; 2],
    normals: [V3; 2],
    ring: [V3; 4],
    scale: f64,
}
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 64. * f64::EPSILON * a.abs().max(b.abs()).max(1.)
}
fn charge(w: &mut u64, n: u64) -> Result<(), String> {
    *w = w
        .checked_sub(n)
        .ok_or("limit_exceeded: registered absorber actual intersection/texel budget")?;
    Ok(())
}
/// A coplanar ray has no unique path length. Clip to the four convex
/// half-planes so a disjoint parallel ray is not spuriously rejected.
fn coplanar_crosses(s: &Sheet<'_>, r: &Ray) -> bool {
    let mut lo = r.t_min;
    let mut hi = r.t_max;
    for k in 0..4 {
        let n = cross(s.normals[0], sub(s.ring[(k + 1) % 4], s.ring[k]));
        let a = dot(n, sub(r.origin, s.ring[k]));
        let b = dot(n, r.direction);
        if b == 0. {
            if a < 0. {
                return false;
            }
        } else if b > 0. {
            lo = lo.max(-a / b)
        } else {
            hi = hi.min(-a / b)
        }
        if lo > hi {
            return false;
        }
    }
    true
}
pub(super) fn transmission(
    sheets: &[Sheet<'_>],
    textures: &TextureSet,
    r: &Ray,
    end: f64,
    remaining: &mut u64,
    traversal: &mut u64,
    crossings: &mut u64,
) -> Result<V3, String> {
    if sheets.is_empty() {
        return Ok([1.; 3]);
    }
    if end < r.t_min {
        return Ok([1.; 3]);
    }
    let ray = Ray {
        origin: r.origin,
        direction: r.direction,
        t_min: r.t_min,
        t_max: end + 64. * f64::EPSILON * end.abs().max(1.),
    };
    let d = unit(ray.direction)?;
    let mut total = [0.; 3];
    let mut depths = [0.; MAX_SHEETS];
    let mut count = 0;
    for sheet in sheets {
        charge(remaining, 2)?;
        charge(traversal, 2)?;
        let plane_cosine = dot(sheet.normals[0], d).abs();
        if plane_cosine <= 64. * f64::EPSILON
            && dot(sheet.normals[0], sub(sheet.ring[0], ray.origin)).abs()
                <= 64. * f64::EPSILON * sheet.scale.max(1.)
            && coplanar_crosses(sheet, &ray)
        {
            return Err(invalid(
                "ray lies in optical sheet; finite crossing undefined",
            ));
        }
        let h = sheet.tri.map(|p| watertight_segment(p, &ray));
        let (k, z, bary) = match h {
            [None, None] => continue,
            [Some((z, w)), None] => (0, z, w),
            [None, Some((z, w))] => (1, z, w),
            [Some((z, w)), Some((z2, w2))] => {
                if !near(z, z2) || w[sheet.nonshared[0]] != 0. || w2[sheet.nonshared[1]] != 0. {
                    return Err(invalid(
                        "ambiguous two-face crossing outside shared diagonal",
                    ));
                }
                (0, z, w)
            }
        };
        if near(z, end) || near(z, ray.t_min) {
            return Err(invalid(
                "sheet coincides with segment origin/near plane or terminal",
            ));
        }
        if z > end {
            continue;
        }
        // Native transformed coordinates are FLOAT32, so the second face
        // can differ by a few ulps even on an authored plane. Evaluate the
        // actual crossing's geometric cosine, not an averaged normal.
        let incidence = dot(sheet.normals[k], d).abs();
        if incidence < GRAZING {
            return Err(invalid("grazing sheet hit below supported cosine 1e-7"));
        }
        if depths[..count].iter().any(|q| near(*q, z)) {
            return Err(invalid("coincident distinct optical sheets"));
        }
        depths[count] = z;
        count += 1;
        *crossings += 1;
        let map = if let Some(slot) = &sheet.role.slot {
            charge(remaining, texels(sheet.role))?;
            let sum = bary.iter().sum::<f64>();
            if !sum.is_finite() || sum <= 0. {
                return Err(invalid("invalid barycentric sheet hit"));
            }
            let uv =
                std::array::from_fn(|j| (0..3).map(|v| sheet.uv[k][v][j] * (bary[v] / sum)).sum());
            textures.absorber_map(slot, uv)?
        } else {
            [1.; 3]
        };
        for j in 0..3 {
            total[j] += sheet.role.normal_optical_depth[j] * map[j] / incidence;
        }
    }
    Ok(total.map(|v| (-v).exp()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn role() -> ThinAbsorber {
        ThinAbsorber {
            material: 0,
            normal_optical_depth: [0., 2f64.ln(), 4f64.ln()],
            slot: None,
        }
    }
    fn panel(b: &ThinAbsorber, z: f64) -> Sheet<'_> {
        let ring = [[-2., -2., z], [2., -2., z], [2., 2., z], [-2., 2., z]];
        Sheet {
            role: b,
            tri: [[ring[0], ring[1], ring[2]], [ring[0], ring[2], ring[3]]],
            uv: [[[0.; 2]; 3]; 2],
            nonshared: [1, 2],
            normals: [[0., 0., 1.]; 2],
            ring,
            scale: 32f64.sqrt(),
        }
    }
    fn ray(o: V3, d: V3) -> Ray {
        Ray {
            origin: o,
            direction: d,
            t_min: 0.,
            t_max: 10.,
        }
    }
    fn trace(s: &[Sheet<'_>], r: &Ray, end: f64) -> Result<(V3, u64), String> {
        let t = TextureSet::prepare(&[], 0)?;
        let mut n = 0;
        let value = transmission(s, &t, r, end, &mut 100, &mut 100, &mut n)?;
        Ok((value, n))
    }
    #[test]
    fn diagonal_counts_once_and_two_sides_obey_beer_lambert() {
        let b = role();
        let s = [panel(&b, 1.)];
        for (o, d) in [([0.; 3], [0., 0., 3.]), ([0., 0., 3.], [0., 0., -2.])] {
            let (t, n) = trace(&s, &ray(o, d), 9.).unwrap();
            assert_eq!(n, 1);
            assert_eq!(t, [1., 0.5, 0.25]);
        }
        let (t, n) = trace(&s, &ray([-1., 0., 0.], [1., 0., 1.]), 9.).unwrap();
        assert_eq!(n, 1);
        for (x, tau) in t.into_iter().zip(b.normal_optical_depth) {
            assert!((x - (-tau * 2f64.sqrt()).exp()).abs() < 1e-14)
        }
    }
    #[test]
    fn finite_segments_stop_and_refuse_ambiguous_contacts() {
        let b = role();
        let s = [panel(&b, 1.), panel(&b, 3.)];
        let r = ray([0.; 3], [0., 0., 1.]);
        assert_eq!(trace(&s, &r, 0.5).unwrap(), ([1.; 3], 0));
        assert_eq!(trace(&s, &r, 2.).unwrap(), ([1., 0.5, 0.25], 1));
        let (t, n) = trace(&s, &r, 4.).unwrap();
        assert_eq!(n, 2);
        assert!((t[1] - 0.25).abs() < 1e-15 && (t[2] - 0.0625).abs() < 1e-15);
        assert!(trace(&s, &r, 3.).unwrap_err().contains("terminal"));
        assert!(trace(&[panel(&b, 1.), panel(&b, 1.)], &r, 4.)
            .unwrap_err()
            .contains("coincident"));
        assert!(trace(&s, &ray([0., 0., 1.], [1., 0., 0.]), 2.)
            .unwrap_err()
            .contains("ray lies"));
        assert_eq!(
            trace(&s, &ray([0., 9., 1.], [1., 0., 0.]), 2.).unwrap(),
            ([1.; 3], 0)
        );
        assert!(trace(&s, &ray([-1., 0., 1. - 1e-9], [1., 0., 1e-9]), 2.)
            .unwrap_err()
            .contains("grazing"));
    }
}
