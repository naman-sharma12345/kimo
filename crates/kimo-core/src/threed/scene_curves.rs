//! Native finite tapered open C1 curve sweeps. The admitted opaque polygonal
//! surface is the actual rendering geometry, not a ribbon or screen line.
//! Explicit cubic Hermite centers/radii, transported circular rings and hard
//! end caps. No claimed global intersection-free or hair transport model.
use super::{
    animate::Animation,
    mesh::Matrix,
    primitives::Vertex,
    scene::{Node, Scene, Source},
    scene_displacement::stream_hash,
    vertex_stream::{unit, Stream},
};
use serde::{Deserialize, Serialize};

type V = [f64; 3];
const MAX_GEO: usize = 250_000;
const MAX_STRANDS: usize = 256;
const MAX_COORD: f64 = 10_000.;
const MAX_RADIUS: f64 = 100.;
const MIN_RADIUS: f64 = 1e-5;
const MIN_ADVANCE: f64 = 1e-9;
const COS_CONE: f64 = 0.8660254037844386; // 30 degrees
fn bad(s: &str) -> String {
    format!("invalid_native_curve: {s}")
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn mul(a: V, b: f64) -> V {
    a.map(|x| x * b)
}
fn dot(a: V, b: V) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: V) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}
fn finite(v: V) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORD)
}
fn normalized(a: V) -> Result<V, String> {
    unit(a).map_err(|_| bad("nonfinite or degenerate sweep frame"))
}
fn count_add(a: usize, b: usize) -> Result<usize, String> {
    a.checked_add(b)
        .ok_or("limit_exceeded: native curve count sum".into())
}
fn count_mul(a: usize, b: usize) -> Result<usize, String> {
    a.checked_mul(b)
        .ok_or("limit_exceeded: native curve count product".into())
}

/// Derivatives are with respect to each unit-length segment parameter, shared
/// at every knot; hence both center and radius are C1 by construction.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Knot {
    pub position: V,
    pub tangent: V,
    pub radius: f64,
    pub radius_tangent: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Strand {
    pub knots: Vec<Knot>,
    pub seam_reference: V,
    pub axial_steps_per_segment: usize,
    pub radial_sides: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CurveSource {
    pub strands: Vec<Strand>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CurveNode {
    /// Relative to the appended curve_sources, never the ordinary scene.
    pub source: usize,
    pub material: usize,
    pub world: Matrix,
}
#[derive(Clone, Copy, Default, Debug, Serialize)]
struct Counts {
    strands: usize,
    rings: usize,
    vertices: usize,
    triangles: usize,
}
impl Counts {
    fn add(self, other: Self) -> Result<Self, String> {
        Ok(Self {
            strands: count_add(self.strands, other.strands)?,
            rings: count_add(self.rings, other.rings)?,
            vertices: count_add(self.vertices, other.vertices)?,
            triangles: count_add(self.triangles, other.triangles)?,
        })
    }
    fn admit(self, diagnostic: bool) -> Result<Self, String> {
        let (max_v, max_t) = if diagnostic {
            (20_000, 40_000)
        } else {
            (MAX_GEO, MAX_GEO)
        };
        if self.strands > MAX_STRANDS || self.vertices > max_v || self.triangles > max_t {
            return Err(
                "limit_exceeded: native curve aggregate strand/mesh or diagnostic JSON budget"
                    .into(),
            );
        }
        Ok(self)
    }
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct StrandReceipt {
    pub knots: usize,
    pub rings: usize,
    pub sides: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub side_triangles: usize,
    pub cap_triangles: usize,
    pub sampled_centerline_length: f64,
    pub max_local_radius_curvature_bound: f64,
    pub min_local_derivative_projection: f64,
    pub max_sample_tangent_turn_degrees: f64,
    pub min_actual_double_area: f64,
    pub min_actual_outward_alignment: f64,
    pub min_actual_shading_alignment: f64,
    pub min_actual_uv_tangent_alignment: f64,
    pub first_vertex: usize,
    pub first_triangle: usize,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SourceReceipt {
    pub source: usize,
    pub instances: usize,
    pub strands: Vec<StrandReceipt>,
    pub vertices: usize,
    pub triangles: usize,
    pub rings: usize,
    pub stream_sha256: String,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ShotReceipt {
    pub generated_sources: Vec<SourceReceipt>,
    pub curve_nodes: usize,
    pub generated_vertices: usize,
    pub generated_triangles: usize,
    pub instanced_vertices: usize,
    pub instanced_triangles: usize,
}
fn strand_counts(s: &Strand) -> Result<Counts, String> {
    if !(2..=33).contains(&s.knots.len())
        || !(2..=32).contains(&s.axial_steps_per_segment)
        || !(8..=32).contains(&s.radial_sides)
    {
        return Err(bad(
            "2..33 open knots, 2..32 axial steps/segment and 8..32 radial sides required",
        ));
    }
    let axial = count_mul(s.knots.len() - 1, s.axial_steps_per_segment)?;
    let rings = count_add(axial, 1)?;
    let verts = count_add(
        count_mul(rings, s.radial_sides + 1)?,
        count_mul(2, s.radial_sides + 1)?,
    )?;
    let tris = count_mul(count_mul(2, s.radial_sides)?, rings)?;
    Ok(Counts {
        strands: 1,
        rings,
        vertices: verts,
        triangles: tris,
    })
}
fn source_counts(s: &CurveSource) -> Result<Counts, String> {
    if s.strands.is_empty() || s.strands.len() > MAX_STRANDS {
        return Err(bad("1..256 explicit open strands per source required"));
    }
    s.strands
        .iter()
        .try_fold(Counts::default(), |a, s| a.add(strand_counts(s)?))
}
fn valid_radius(x: f64) -> bool {
    x.is_finite() && (MIN_RADIUS..=MAX_RADIUS).contains(&x)
}

/// Exact shared endpoints and derivatives. Use Hermite basis here; the proof
/// independently uses cubic Bernstein evaluation.
fn scalar(a: f64, d: f64, b: f64, e: f64, u: f64) -> (f64, f64) {
    if u == 0. {
        return (a, d);
    }
    if u == 1. {
        return (b, e);
    }
    let u2 = u * u;
    let u3 = u2 * u;
    (
        a + (-2. * u3 + 3. * u2) * (b - a) + (u3 - 2. * u2 + u) * d + (u3 - u2) * e,
        (-6. * u2 + 6. * u) * (b - a) + (3. * u2 - 4. * u + 1.) * d + (3. * u2 - 2. * u) * e,
    )
}
#[derive(Clone, Copy)]
struct Sample {
    p: V,
    d: V,
    r: f64,
    dr: f64,
}
fn eval(a: &Knot, b: &Knot, u: f64) -> Sample {
    let v: [(f64, f64); 3] = std::array::from_fn(|i| {
        scalar(a.position[i], a.tangent[i], b.position[i], b.tangent[i], u)
    });
    let (r, dr) = scalar(a.radius, a.radius_tangent, b.radius, b.radius_tangent, u);
    Sample {
        p: v.map(|x| x.0),
        d: v.map(|x| x.1),
        r,
        dr,
    }
}
/// Exact restricted cubic derivative Bernstein controls bound every point in
/// the subinterval. Positive projected controls certify a nonzero tangent;
/// their common forward cone refuses unresolved turns. ||C'|| >= m and
/// ||C''|| <= M imply kappa <= M/m². A positive radius with r*kappa < 1
/// makes an ideal continuously transported local sweep regular, not a global
/// intersection or finite tessellation error certificate.
fn interval(a: Sample, b: Sample, mid: Sample, h: f64) -> Result<(f64, f64), String> {
    let t = normalized(a.d)?;
    let d0 = mul(a.d, h);
    let d2 = mul(b.d, h);
    // Quadratic derivative Bernstein midpoint relation, avoids subtracting
    // nearly identical sampled positions at large source offsets.
    let d1 = sub(mul(mid.d, 2. * h), mul(add(d0, d2), 0.5));
    let ds = [d0, d1, d2];
    let mut m = f64::INFINITY;
    for d in ds {
        let l = len(d);
        let proj = dot(t, d);
        if !l.is_finite() || proj <= MIN_ADVANCE || proj < l * COS_CONE {
            return Err(bad(
                "cusp, reversal or underresolved derivative cone; refine authored axial steps",
            ));
        }
        m = m.min(proj);
    }
    let dd = 2. * len(sub(d1, d0)).max(len(sub(d2, d1)));
    let r = [a.r, a.r + h * a.dr / 3., b.r - h * b.dr / 3., b.r];
    if r.iter().any(|&x| !valid_radius(x)) {
        return Err(bad("positive bounded restricted radius controls required"));
    }
    let rmax = r.iter().copied().fold(0., f64::max);
    let bound = rmax * dd / (m * m);
    if !bound.is_finite() || bound > 0.5 {
        return Err(bad("radius-curvature envelope is not locally regular or resolved; refine smaller radius or curve"));
    }
    Ok((bound, m))
}
#[derive(Clone, Copy)]
struct Ring {
    p: V,
    t: V,
    n: V,
    b: V,
    r: f64,
    u: f32,
}
fn transport(t0: V, t1: V, n: V) -> Result<V, String> {
    let c = dot(t0, t1).clamp(-1., 1.);
    if c < COS_CONE - 1e-12 {
        return Err(bad("underresolved transported tangent turn"));
    }
    let v = cross(t0, t1);
    let q = add(
        add(n, cross(v, n)),
        mul(cross(v, cross(v, n)), 1. / (1. + c)),
    );
    normalized(sub(q, mul(t1, dot(q, t1))))
}

fn rings(s: &Strand) -> Result<(Vec<Ring>, f64, f64, f64, f64), String> {
    let counts = strand_counts(s)?;
    if !finite(s.seam_reference) || len(s.seam_reference) < 1e-8 {
        return Err(bad("finite nonzero initial seam reference required"));
    }
    for k in &s.knots {
        if !finite(k.position)
            || !finite(k.tangent)
            || len(k.tangent) < 1e-8
            || !valid_radius(k.radius)
            || !k.radius_tangent.is_finite()
            || k.radius_tangent.abs() > 3. * MAX_RADIUS
        {
            return Err(bad(
                "bounded finite knot positions, nonzero C1 tangents and positive radii required",
            ));
        }
    }
    if len(sub(s.knots[0].position, s.knots.last().unwrap().position)) < 1e-7 {
        return Err(bad("closed or coincident endpoint strand not admitted"));
    }
    let mut samples = Vec::with_capacity(counts.rings);
    let (mut max_curv, mut min_deriv) = (0f64, f64::INFINITY);
    for pair in s.knots.windows(2) {
        crate::guard::check();
        let (a, b) = (&pair[0], &pair[1]);
        if [
            add(a.position, mul(a.tangent, 1. / 3.)),
            sub(b.position, mul(b.tangent, 1. / 3.)),
        ]
        .into_iter()
        .any(|v| !finite(v))
            || !valid_radius(a.radius + a.radius_tangent / 3.)
            || !valid_radius(b.radius - b.radius_tangent / 3.)
        {
            return Err(bad(
                "finite cubic center controls and positive bounded cubic radius controls required",
            ));
        }
        let h = 1. / s.axial_steps_per_segment as f64;
        let mut left = eval(a, b, 0.);
        if samples.is_empty() {
            samples.push(left);
        }
        for i in 1..=s.axial_steps_per_segment {
            let right = eval(a, b, i as f64 / s.axial_steps_per_segment as f64);
            let mid = eval(a, b, (i as f64 - 0.5) / s.axial_steps_per_segment as f64);
            let (curv, m) = interval(left, right, mid, h)?;
            max_curv = max_curv.max(curv);
            min_deriv = min_deriv.min(m);
            if !finite(right.p)
                || !valid_radius(right.r)
                || len(sub(right.p, left.p)) <= MIN_ADVANCE
            {
                return Err(bad("collapsed or out-of-bounds actual ring interval"));
            }
            samples.push(right);
            left = right;
        }
    }
    let t0 = normalized(samples[0].d)?;
    let refn = normalized(s.seam_reference)?;
    let np = sub(refn, mul(t0, dot(t0, refn)));
    if len(np) < 1e-4 {
        return Err(bad("initial seam reference nearly parallel to tangent"));
    }
    let mut n = normalized(np)?;
    let mut result = Vec::with_capacity(counts.rings);
    let mut dist = 0.;
    let mut lengths = Vec::with_capacity(counts.rings);
    let mut max_turn = 0f64;
    for (i, p) in samples.iter().enumerate() {
        let t = normalized(p.d)?;
        if i > 0 {
            let prev: &Ring = &result[i - 1];
            max_turn = max_turn.max(dot(prev.t, t).clamp(-1., 1.).acos().to_degrees());
            n = transport(prev.t, t, prev.n)?;
            dist += len(sub(prev.p, p.p));
        }
        let b = normalized(cross(t, n))?;
        n = normalized(cross(b, t))?;
        result.push(Ring {
            p: p.p,
            t,
            n,
            b,
            r: p.r,
            u: 0.,
        });
        lengths.push(dist);
    }
    if !dist.is_finite() || dist <= 0. {
        return Err(bad("invalid sampled centerline length"));
    }
    for (i, q) in result.iter_mut().enumerate() {
        q.u = (lengths[i] / dist) as f32;
        if i > 0 && (lengths[i - 1] / dist) as f32 >= q.u {
            return Err(bad("underresolved FLOAT32 longitudinal UV"));
        }
    }
    Ok((result, dist, max_curv, min_deriv, max_turn))
}
fn radial(q: Ring, j: usize, s: usize) -> V {
    // Seam index uses exactly angle zero, never a rounded sin(2*pi).
    let theta = if j == s {
        0.
    } else {
        std::f64::consts::TAU * j as f64 / s as f64
    };
    add(mul(q.n, theta.cos()), mul(q.b, theta.sin()))
}
#[derive(Clone, Copy, Default)]
struct Sum {
    n: V,
    t: V,
    b: V,
}
impl Sum {
    fn add(&mut self, raw: V, t: V, b: V, a: f64) {
        self.n = add(self.n, raw);
        self.t = add(self.t, mul(t, a));
        self.b = add(self.b, mul(b, a));
    }
    fn frame(self) -> Result<(V, [f32; 4]), String> {
        let n = normalized(self.n)?;
        let t = normalized(sub(self.t, mul(n, dot(self.t, n))))?;
        let h = dot(cross(n, t), normalized(self.b)?);
        if h.abs() < 1e-5 {
            return Err(bad("ambiguous actual tangent handedness"));
        }
        Ok((
            n,
            [
                t[0] as f32,
                t[1] as f32,
                t[2] as f32,
                if h < 0. { -1. } else { 1. },
            ],
        ))
    }
}
fn derivative(v: [Vertex; 3]) -> Result<(V, V, V, f64, f64), String> {
    let e = sub(v[1].position.map(f64::from), v[0].position.map(f64::from));
    let f = sub(v[2].position.map(f64::from), v[0].position.map(f64::from));
    let raw = cross(e, f);
    let area = len(raw);
    let u = f64::from(v[1].uv[0]) - f64::from(v[0].uv[0]);
    let w = f64::from(v[1].uv[1]) - f64::from(v[0].uv[1]);
    let x = f64::from(v[2].uv[0]) - f64::from(v[0].uv[0]);
    let y = f64::from(v[2].uv[1]) - f64::from(v[0].uv[1]);
    let det = u * y - w * x;
    if !area.is_finite() || area < 1e-20 || !det.is_finite() || det.abs() < 1e-15 {
        return Err(bad("collapsed actual FLOAT32 geometric or UV triangle"));
    }
    Ok((
        raw,
        mul(sub(mul(e, y), mul(f, w)), 1. / det),
        mul(sub(mul(f, u), mul(e, x)), 1. / det),
        area,
        det,
    ))
}
#[derive(Clone, Copy)]
struct Check {
    area: f64,
    out: f64,
    shade: f64,
    tangent: f64,
}
impl Default for Check {
    fn default() -> Self {
        Self {
            area: f64::INFINITY,
            out: 1.,
            shade: 1.,
            tangent: 1.,
        }
    }
}
impl Check {
    fn raw(&mut self, raw: V, area: f64, out: V) -> Result<(), String> {
        let align = dot(normalized(raw)?, normalized(out)?);
        if align <= 1e-5 {
            return Err(bad(
                "actual FLOAT32 facet is folded or outward winding disagrees with sweep",
            ));
        }
        self.area = self.area.min(area);
        self.out = self.out.min(align);
        Ok(())
    }
    fn shading(&mut self, v: [Vertex; 3], hand: f32) -> Result<(), String> {
        let (raw, t, b, _, det) = derivative(v)?;
        let g = normalized(raw)?;
        if det.signum() as f32 != hand {
            return Err(bad("unexpected actual sweep UV chart orientation"));
        }
        for q in v {
            let n = normalized(q.normal.map(f64::from))?;
            let qt = [
                f64::from(q.tangent[0]),
                f64::from(q.tangent[1]),
                f64::from(q.tangent[2]),
            ];
            let t = normalized(sub(t, mul(n, dot(t, n))))?;
            let bv = normalized(sub(b, mul(n, dot(b, n))))?;
            let a = dot(g, n);
            let ta = dot(qt, t);
            let h = f64::from(hand) * dot(cross(n, t), bv);
            if a <= 1e-5 || ta < 0.75 || h <= 1e-5 || q.tangent[3] != hand {
                return Err(bad("actual smooth frame disagrees with finite facet or UV differential; refine sweep"));
            }
            self.shade = self.shade.min(a);
            self.tangent = self.tangent.min(ta);
        }
        Ok(())
    }
}
fn vertex(p: V, uv: [f32; 2]) -> Vertex {
    Vertex {
        position: p.map(|x| x as f32),
        normal: [0., 0., 1.],
        uv,
        tangent: [1., 0., 0., 1.],
    }
}
fn get(s: &Stream, ids: [u32; 3]) -> [Vertex; 3] {
    ids.map(|i| s.vertices[i as usize])
}
fn cap(
    s: &mut Stream,
    q: Ring,
    side_base: usize,
    sides: usize,
    end: bool,
    check: &mut Check,
) -> Result<(), String> {
    let base = s.vertices.len();
    for j in 0..sides {
        let angle = std::f64::consts::TAU * j as f64 / sides as f64;
        let mut v = s.vertices[side_base + j];
        v.uv = [
            (0.5 + 0.5 * angle.cos()) as f32,
            (0.5 + 0.5 * angle.sin()) as f32,
        ];
        s.vertices.push(v);
    }
    s.vertices.push(vertex(q.p, [0.5, 0.5]));
    let center = (base + sides) as u32;
    let first = s.indices.len();
    let mut sum = Sum::default();
    let out = mul(q.t, if end { 1. } else { -1. });
    for j in 0..sides {
        let a = (base + j) as u32;
        let b = (base + (j + 1) % sides) as u32;
        let ids = if end { [center, a, b] } else { [center, b, a] };
        let (raw, t, b, area, _) = derivative(get(s, ids))?;
        check.raw(raw, area, out)?;
        if dot(normalized(raw)?, out) < 0.9999 {
            return Err(bad("actual FLOAT32 cap facet is not reliably planar"));
        }
        sum.add(raw, t, b, area);
        s.indices.push(ids);
    }
    let (n, t) = sum.frame()?;
    if dot(n, out) < 0.9999 || t[3] != if end { 1. } else { -1. } {
        return Err(bad("actual FLOAT32 cap is not reliably planar/outward"));
    }
    for v in &mut s.vertices[base..] {
        v.normal = n.map(|x| x as f32);
        v.tangent = t;
    }
    for ids in &s.indices[first..] {
        check.shading(get(s, *ids), t[3])?;
    }
    Ok(())
}
fn strand(s: &Strand, out: &mut Stream) -> Result<StrandReceipt, String> {
    let counts = strand_counts(s)?;
    let (rs, length, max_curv, min_deriv, max_turn) = rings(s)?;
    let sides = s.radial_sides;
    let stride = sides + 1;
    let first_v = out.vertices.len();
    let first_t = out.indices.len();
    let mut sums = vec![Sum::default(); count_mul(rs.len(), sides)?];
    let mut check = Check::default();
    for (i, &q) in rs.iter().enumerate() {
        if i % 128 == 0 {
            crate::guard::check();
        }
        for j in 0..sides {
            out.vertices.push(vertex(
                add(q.p, mul(radial(q, j, sides), q.r)),
                [q.u, j as f32 / sides as f32],
            ));
        }
        let mut v = out.vertices[first_v + i * stride];
        v.uv[1] = 1.;
        out.vertices.push(v);
    }
    let absolute = |i: usize, j: usize| (first_v + i * stride + j) as u32;
    for i in 0..rs.len() - 1 {
        if i % 128 == 0 {
            crate::guard::check();
        }
        for j in 0..sides {
            for corners in [
                [(i, j), (i, j + 1), (i + 1, j)],
                [(i, j + 1), (i + 1, j + 1), (i + 1, j)],
            ] {
                let ids = corners.map(|(r, c)| absolute(r, c));
                let (raw, t, b, area, det) = derivative(get(out, ids))?;
                if det >= 0. {
                    return Err(bad("unexpected side chart orientation"));
                }
                let expected = corners
                    .iter()
                    .fold([0.; 3], |a, &(r, c)| add(a, radial(rs[r], c, sides)));
                check.raw(raw, area, expected)?;
                for (r, c) in corners {
                    sums[r * sides + c % sides].add(raw, t, b, area);
                }
                out.indices.push(ids);
            }
        }
    }
    for (i, row) in sums.chunks_exact(sides).enumerate() {
        for (j, &sum) in row.iter().enumerate() {
            let (n, t) = sum.frame()?;
            if t[3] != -1. || dot(n, radial(rs[i], j, sides)) <= 1e-5 {
                return Err(bad(
                    "actual side smooth frame is not outward or correctly handed",
                ));
            }
            let v = &mut out.vertices[first_v + i * stride + j];
            v.normal = n.map(|x| x as f32);
            v.tangent = t;
        }
        let mut copy = out.vertices[first_v + i * stride];
        copy.uv[1] = 1.;
        out.vertices[first_v + i * stride + sides] = copy;
    }
    for (j, ids) in out.indices[first_t..].iter().enumerate() {
        if j % 2048 == 0 {
            crate::guard::check();
        }
        check.shading(get(out, *ids), -1.)?;
    }
    let side_triangles = out.indices.len() - first_t;
    cap(out, rs[0], first_v, sides, false, &mut check)?;
    cap(
        out,
        *rs.last().unwrap(),
        first_v + (rs.len() - 1) * stride,
        sides,
        true,
        &mut check,
    )?;
    if out.vertices.len() - first_v != counts.vertices
        || out.indices.len() - first_t != counts.triangles
    {
        return Err("internal: actual native curve stream topology differs from admission".into());
    }
    Ok(StrandReceipt {
        knots: s.knots.len(),
        rings: rs.len(),
        sides,
        vertices: counts.vertices,
        triangles: counts.triangles,
        side_triangles,
        cap_triangles: 2 * sides,
        sampled_centerline_length: length,
        max_local_radius_curvature_bound: max_curv,
        min_local_derivative_projection: min_deriv,
        max_sample_tangent_turn_degrees: max_turn,
        min_actual_double_area: check.area,
        min_actual_outward_alignment: check.out,
        min_actual_shading_alignment: check.shade,
        min_actual_uv_tangent_alignment: check.tangent,
        first_vertex: first_v,
        first_triangle: first_t,
    })
}
fn generate(
    s: &CurveSource,
    count: Counts,
    source: usize,
    instances: usize,
) -> Result<(Stream, SourceReceipt), String> {
    let mut out = Stream {
        vertices: Vec::with_capacity(count.vertices),
        indices: Vec::with_capacity(count.triangles),
    };
    let mut receipt = Vec::with_capacity(s.strands.len());
    for sam in &s.strands {
        crate::guard::check();
        receipt.push(strand(sam, &mut out)?);
    }
    if out.vertices.len() != count.vertices || out.indices.len() != count.triangles {
        return Err("internal: curve aggregate count mismatch".into());
    }
    out.validate().map_err(|e| bad(&e))?;
    let stats = SourceReceipt {
        source,
        instances,
        strands: receipt,
        vertices: count.vertices,
        triangles: count.triangles,
        rings: count.rings,
        stream_sha256: stream_hash(&out),
    };
    Ok((out, stats))
}
pub(crate) fn diagnostic(s: &CurveSource) -> Result<(Stream, SourceReceipt), String> {
    generate(s, source_counts(s)?.admit(true)?, 0, 1)
}
fn rigid(m: &Matrix) -> bool {
    if m[3] != [0., 0., 0., 1.]
        || m.iter().flatten().any(|x| !x.is_finite())
        || m[..3].iter().any(|r| r[3].abs() > MAX_COORD)
    {
        return false;
    }
    let r: [V; 3] = std::array::from_fn(|i| [m[i][0], m[i][1], m[i][2]]);
    for i in 0..3 {
        for j in 0..3 {
            if (dot(r[i], r[j]) - if i == j { 1. } else { 0. }).abs() > 1e-8 {
                return false;
            }
        }
    }
    (dot(cross(r[0], r[1]), r[2]) - 1.).abs() <= 1e-8
}
/// Count aggregate geometry and appended instances before building any
/// stream; ordinary native shutter preflight adds per-tap resource bounds.
pub(crate) fn append(
    scene: &mut Scene,
    animation: &Animation,
    sources: &[CurveSource],
    nodes: &[CurveNode],
) -> Result<ShotReceipt, String> {
    if scene.materials.len() > 64
        || sources.is_empty()
        || nodes.is_empty()
        || count_add(scene.sources.len(), sources.len())? > 64
        || count_add(scene.nodes.len(), nodes.len())? > 256
    {
        return Err(bad("nonempty bounded curve sources and nodes required"));
    }
    if scene
        .sources
        .iter()
        .any(|s| !matches!(s, Source::Primitive { .. } | Source::Stream { .. }))
        || scene.materials.iter().any(|m| {
            [&m.base, &m.metal_rough, &m.occlusion, &m.normal]
                .iter()
                .any(|s| s.is_some())
        })
    {
        return Err(bad(
            "only opaque untextured native primitive/stream scene admitted with curve sweeps",
        ));
    }
    let base_source = scene.sources.len();
    let base_node = scene.nodes.len();
    let counts: Vec<Counts> = sources
        .iter()
        .map(source_counts)
        .collect::<Result<_, _>>()?;
    let total = counts
        .iter()
        .try_fold(Counts::default(), |a, &b| a.add(b))?
        .admit(false)?;
    let mut instances = vec![0usize; sources.len()];
    let (mut iv, mut it) = (0usize, 0usize);
    for n in nodes {
        if n.source >= counts.len() || n.material >= scene.materials.len() || !rigid(&n.world) {
            return Err(bad("curve instance needs in-range relative source/material and proper unit rigid world"));
        }
        instances[n.source] = count_add(instances[n.source], 1)?;
        iv = count_add(iv, counts[n.source].vertices)?;
        it = count_add(it, counts[n.source].triangles)?;
    }
    if instances.contains(&0) {
        return Err(bad("all authored curve sources must be instantiated"));
    }
    if iv > MAX_GEO || it > MAX_GEO {
        return Err("limit_exceeded: native curve instanced topology".into());
    }
    for n in &animation.nodes {
        if n.node >= base_node
            && (n.node >= base_node + nodes.len()
                || n.scale
                    .as_ref()
                    .is_some_and(|k| k.values.iter().any(|v| *v != [1.; 3])))
        {
            return Err(bad(
                "appended curve node animation must be rigid translation/rotation, unit scale only",
            ));
        }
    }
    let (curve_iv, curve_it) = (iv, it);
    let (mut sv, mut st) = (total.vertices, total.triangles);
    let mut base_counts = Vec::with_capacity(scene.sources.len());
    for s in &scene.sources {
        let (v, t) = match s {
            Source::Primitive { primitive } => primitive.counts()?,
            Source::Stream { stream } => (stream.vertices.len(), stream.indices.len()),
            _ => unreachable!(),
        };
        sv = count_add(sv, v)?;
        st = count_add(st, t)?;
        base_counts.push((v, t));
    }
    if sv > 500_000 || st > 250_000 {
        return Err("limit_exceeded: combined registered curve scene topology".into());
    }
    for node in &scene.nodes {
        let &(v, t) = base_counts
            .get(node.source)
            .ok_or_else(|| bad("ordinary scene node must reference an ordinary scene source"))?;
        iv = count_add(iv, v)?;
        it = count_add(it, t)?;
    }
    if iv > 500_000 || it > 250_000 {
        return Err("limit_exceeded: combined registered curve scene instance topology".into());
    }
    super::scene::validate(scene)?;
    let mut generated = Vec::with_capacity(sources.len());
    let mut receipts = Vec::with_capacity(sources.len());
    for (i, s) in sources.iter().enumerate() {
        let (stream, receipt) = generate(s, counts[i], base_source + i, instances[i])?;
        generated.push(Source::Stream { stream });
        receipts.push(receipt);
    }
    scene.sources.extend(generated);
    scene.nodes.extend(nodes.iter().map(|n| Node {
        source: base_source + n.source,
        material: n.material,
        world: n.world,
    }));
    super::scene::validate(scene)?;
    super::animate::validate(scene, animation)?;
    Ok(ShotReceipt {
        generated_sources: receipts,
        curve_nodes: nodes.len(),
        generated_vertices: total.vertices,
        generated_triangles: total.triangles,
        instanced_vertices: curve_iv,
        instanced_triangles: curve_it,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn straight() -> CurveSource {
        CurveSource {
            strands: vec![Strand {
                knots: vec![
                    Knot {
                        position: [0., 0., 0.],
                        tangent: [0., 0., 2.],
                        radius: 0.25,
                        radius_tangent: -0.125,
                    },
                    Knot {
                        position: [0., 0., 2.],
                        tangent: [0., 0., 2.],
                        radius: 0.125,
                        radius_tangent: -0.125,
                    },
                ],
                seam_reference: [1., 0., 0.],
                axial_steps_per_segment: 4,
                radial_sides: 16,
            }],
        }
    }
    #[test]
    fn native_curve_actual_seam_caps_and_frustum_volume() {
        let (src, stats) = diagnostic(&straight()).unwrap();
        assert_eq!(
            (stats.vertices, stats.triangles, stats.rings),
            (119, 160, 5)
        );
        let r = &stats.strands[0];
        assert_eq!(r.cap_triangles, 32);
        for (i, row) in src.vertices[..85].chunks_exact(17).enumerate() {
            let a = row[0];
            let b = row[16];
            assert_eq!(a.position, b.position);
            assert_eq!(a.normal, b.normal);
            assert_eq!(a.tangent, b.tangent);
            assert_eq!(a.uv, [i as f32 / 4., 0.]);
            assert_eq!(b.uv, [i as f32 / 4., 1.]);
            assert_eq!(a.tangent[3], -1.);
        }
        for j in 0..16 {
            assert_eq!(src.vertices[85 + j].position, src.vertices[j].position);
            assert_eq!(
                src.vertices[102 + j].position,
                src.vertices[68 + j].position
            );
        }
        let actual = src
            .indices
            .iter()
            .map(|ids| {
                let [a, b, c] = get(&src, *ids).map(|v| v.position.map(f64::from));
                dot(a, cross(b, c)) / 6.
            })
            .sum::<f64>();
        let poly = 8. * (std::f64::consts::TAU / 16.).sin();
        let want = poly * 2. * (0.25 * 0.25 + 0.25 * 0.125 + 0.125 * 0.125) / 3.;
        assert!((actual - want).abs() < 1e-8, "{actual} {want}");
    }
    #[test]
    fn native_curve_rejects_radius_cusp_seam_and_resource() {
        let mut s = straight();
        s.strands[0].knots[0].radius_tangent = -2.;
        assert!(diagnostic(&s).unwrap_err().contains("radius"));
        let mut s = straight();
        s.strands[0].seam_reference = [0., 0., 1.];
        assert!(diagnostic(&s).unwrap_err().contains("parallel"));
        let mut s = straight();
        s.strands[0].knots[0].tangent = [0., 0., -2.];
        assert!(diagnostic(&s).is_err());
        let mut s = straight();
        s.strands = vec![s.strands[0].clone(); MAX_STRANDS + 1];
        assert!(diagnostic(&s).is_err());
    }
}
