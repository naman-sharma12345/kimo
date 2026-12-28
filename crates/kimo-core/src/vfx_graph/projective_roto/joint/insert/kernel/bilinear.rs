//! Joint hard visibility and inverse-projective bilinear reconstruction.
//! Interpolation is on *associated* working-light RGB and alpha, using
//! sample-centre cells and clamp-to-edge half cells. Integrate the four
//! nonnegative basis weights on each actual visible triangle before over.
//! No center-only UV sample, separately averaged alpha, or screen-space UV.
use super::*;
mod soft;

const MAX_PATCHES: usize = 1_060_000;
const MAX_BILINEAR_WORK: usize = 160_000_000;
const MAX_DEPTH: usize = 12;
// Analytic integration error (not including machine-arithmetic roundoff).
// A positive quadrature rule exactly integrates the truncated polynomial.
// The uniform *relative* residual of the rational basis bounds the
// integral/quad relative error even for arbitrarily small nonzero bases.
const REL_TAIL: f64 = 2e-10;
const LOCAL_ROUNDOFF: f64 = 2e-9;

type H = [f64; 3]; // local homogeneous S,T,Q
type Weight = [f64; 4];
type Rule = &'static [(f64, f64)]; // nodes/weights on [0,1]
                                   // Symmetric Gauss-Legendre rules, mapped from [-1,1].
const G2: Rule = &[(0.21132486540518713, 0.5), (0.7886751345948129, 0.5)];
const G3: Rule = &[
    (0.1127016653792583, 0.2777777777777778),
    (0.5, 0.4444444444444444),
    (0.8872983346207417, 0.2777777777777778),
];
const G4: Rule = &[
    (0.06943184420297371, 0.17392742256872692),
    (0.33000947820757187, 0.3260725774312731),
    (0.6699905217924281, 0.3260725774312731),
    (0.9305681557970262, 0.17392742256872692),
];
const G6: Rule = &[
    (0.033765242898423975, 0.08566224618958517),
    (0.16939530676686776, 0.1803807865240693),
    (0.38069040695840155, 0.23395696728634552),
    (0.6193095930415985, 0.23395696728634552),
    (0.8306046932331322, 0.1803807865240693),
    (0.966234757101576, 0.08566224618958517),
];
const G8: Rule = &[
    (0.019855071751231884, 0.05061426814518813),
    (0.10166676129318664, 0.11119051722668724),
    (0.2372337950418355, 0.15685332293894364),
    (0.4082826787521751, 0.181341891689181),
    (0.5917173212478249, 0.181341891689181),
    (0.7627662049581645, 0.15685332293894364),
    (0.8983332387068134, 0.11119051722668724),
    (0.9801449282487681, 0.05061426814518813),
];

fn rule_for(rho: f64) -> Option<(Rule, f64)> {
    if !rho.is_finite() || !(0. ..1.).contains(&rho) {
        return None;
    }
    for rule in [G2, G3, G4, G6, G8] {
        // f=N2/Q², Q=q0(1+δ), |δ|≤ρ. A k×k positive Duffy-
        // mapped Gauss-Legendre rule integrates N2 δ^m exactly for
        // m=2k−4: transformed polynomial degree ≤2k−1 in each axis.
        let m = (2 * rule.len() - 4) as i32;
        let tail =
            rho.powi(m + 1) * (f64::from(m + 2) - f64::from(m + 1) * rho) / (1. - rho).powi(2);
        let eps = (1. + rho).powi(2) * tail;
        if eps <= REL_TAIL {
            // Positive basis numerator N2≥0 implies |f−P|≤eps*f.
            // Both actual integral I and positive quadrature J satisfy
            // |I−J|≤eps*(I+J), hence |I−J|/I≤2eps/(1−eps).
            return Some((rule, 2. * eps / (1. - eps)));
        }
    }
    None
}
#[derive(Default)]
struct Meter {
    max_relative: f64,
    evaluations: usize,
}
fn normalize(a: Weight, area: f64) -> Result<Weight, String> {
    let sum = a.iter().sum::<f64>();
    if area <= 0.
        || !area.is_finite()
        || sum <= 0.
        || !sum.is_finite()
        || a.iter().any(|v| !v.is_finite() || *v < 0.)
        || (sum / area - 1.).abs() > 2e-10
    {
        return Err("plate insert bilinear basis numerical area closure unresolved".into());
    }
    Ok(a.map(|v| v * (area / sum)))
}
fn mix_h(a: H, b: H) -> H {
    std::array::from_fn(|j| a[j] * 0.5 + b[j] * 0.5)
}
fn basis(q: H) -> Result<Weight, String> {
    if q.iter().any(|v| !v.is_finite()) || q[2] <= 0. {
        return Err("plate insert bilinear near-horizon sample".into());
    }
    let u = q[0] / q[2];
    let v = q[1] / q[2];
    // The local triangle vertices have nonnegative homogeneous basis
    // components; interior positive barycentrics preserve that domain.
    // Cap only machine rounding of u/v, not an actual out-of-cell sample.
    if !(-LOCAL_ROUNDOFF..=1. + LOCAL_ROUNDOFF).contains(&u)
        || !(-LOCAL_ROUNDOFF..=1. + LOCAL_ROUNDOFF).contains(&v)
    {
        return Err("plate insert bilinear sample escaped its reviewed reconstruction cell".into());
    }
    let (u, v) = (u.clamp(0., 1.), v.clamp(0., 1.));
    Ok([(1. - u) * (1. - v), u * (1. - v), u * v, (1. - u) * v])
}
fn local(h: H, b: [f64; 4]) -> Result<H, String> {
    let u = (h[0] / h[2] - b[0]) / (b[2] - b[0]);
    let v = (h[1] / h[2] - b[1]) / (b[3] - b[1]);
    if h[2] <= 0.
        || !h[2].is_finite()
        || !(-LOCAL_ROUNDOFF..=1. + LOCAL_ROUNDOFF).contains(&u)
        || !(-LOCAL_ROUNDOFF..=1. + LOCAL_ROUNDOFF).contains(&v)
    {
        return Err("plate insert bilinear inverse cell closure unresolved".into());
    }
    Ok([u.clamp(0., 1.) * h[2], v.clamp(0., 1.) * h[2], h[2]])
}
/// Integrate four nonnegative projective bilinear basis functions in one
/// visible triangle. Area is the physical screen area, not UV area.
fn triangle(
    a: H,
    b: H,
    c: H,
    area: f64,
    depth: usize,
    work: &mut usize,
    m: &mut Meter,
) -> Result<Weight, String> {
    spend(work, 1)?;
    if area <= 0. {
        return Ok([0.; 4]);
    }
    let vs = [a, b, c];
    let mut lo = 0;
    let mut hi = 0;
    for j in 1..3 {
        if vs[j][2] < vs[lo][2] {
            lo = j;
        }
        if vs[j][2] > vs[hi][2] {
            hi = j;
        }
    }
    if vs[lo][2] <= 0. || !vs[hi][2].is_finite() {
        return Err("plate insert bilinear horizon".into());
    }
    // δ extrema are at triangle vertices (Q affine). Add a small
    // conservative roundoff margin, not a tolerance allowing poles.
    let rho = (1. - vs[lo][2] / vs[hi][2]) / (1. + vs[lo][2] / vs[hi][2]) + 16. * f64::EPSILON;
    if let Some((rule, rel)) = rule_for(rho) {
        let eval = rule.len() * rule.len();
        spend(work, 8 * eval)?;
        m.evaluations = m
            .evaluations
            .checked_add(eval)
            .ok_or("plate insert bilinear evaluation counter overflow")?;
        m.max_relative = m.max_relative.max(rel);
        let mut s = [Sum::default(); 4];
        for &(r, wr) in rule {
            for &(t, wt) in rule {
                // Duffy transform: r in [0,1], t in [0,1],
                // (u,v)=(r,(1-r)t) and Jacobian 1-r.
                let l = [(1. - r) * (1. - t), r, (1. - r) * t];
                let h =
                    std::array::from_fn(|j| vs[0][j] * l[0] + vs[1][j] * l[1] + vs[2][j] * l[2]);
                let z = basis(h)?;
                let w = 2. * area * wr * wt * (1. - r);
                for i in 0..4 {
                    s[i].add(z[i] * w);
                }
            }
        }
        // All four basis functions sum to one, so normalization removes
        // only machine-roundoff constant-function quadrature drift.
        normalize(s.map(Sum::get), area)
    } else {
        if depth >= MAX_DEPTH || lo == hi {
            return Err(
                "plate insert bilinear perspective exceeds bounded relative integration accuracy"
                    .into(),
            );
        }
        // Bisect the edge with greatest homogeneous denominator variation.
        // Both subtriangles have exactly half the physical original area.
        let mid = mix_h(vs[lo], vs[hi]);
        let other = 3 - lo - hi;
        let q = triangle(vs[lo], mid, vs[other], area * 0.5, depth + 1, work, m)?;
        let r = triangle(mid, vs[hi], vs[other], area * 0.5, depth + 1, work, m)?;
        normalize(std::array::from_fn(|j| q[j] + r[j]), area)
    }
}

fn integrate_pieces(
    pieces: &[Poly],
    area: f64,
    b: [f64; 4],
    inverse: &impl Fn(P) -> Result<H, String>,
    work: &mut usize,
    m: &mut Meter,
) -> Result<Weight, String> {
    let mut weights = [Sum::default(); 4];
    let mut known = Sum::default();
    for p in pieces {
        if p.n < 3 {
            continue;
        }
        let expected = p.area()?;
        if expected == 0. {
            continue;
        }
        let mut tri_total = Sum::default();
        let mut pweights = [Sum::default(); 4];
        let origin = p.p[0];
        let a = local(inverse(origin)?, b)?;
        for i in 1..p.n - 1 {
            spend(work, 1)?;
            let signed = 0.5 * cross(sub(p.p[i], origin), sub(p.p[i + 1], origin));
            // A convex clipped polygon can have collinear points; a
            // genuinely reversed fan triangle is not silently discarded.
            if !signed.is_finite() || signed < -2e-14 {
                return Err("plate insert bilinear clipped fan orientation unresolved".into());
            }
            if signed <= 0. {
                continue;
            }
            let c = local(inverse(p.p[i])?, b)?;
            let d = local(inverse(p.p[i + 1])?, b)?;
            let q = triangle(a, c, d, signed, 0, work, m)?;
            tri_total.add(signed);
            for j in 0..4 {
                pweights[j].add(q[j]);
            }
        }
        let actual = tri_total.get();
        if actual <= 0. || (actual / expected - 1.).abs() > 2e-10 {
            return Err("plate insert bilinear triangulation area closure unresolved".into());
        }
        let q = normalize(pweights.map(Sum::get), expected)?;
        for j in 0..4 {
            weights[j].add(q[j]);
        }
        known.add(expected);
    }
    if (known.get() / area - 1.).abs() > 2e-10 {
        return Err("plate insert bilinear joint visible-area closure unresolved".into());
    }
    normalize(weights.map(Sum::get), area)
}
/// Boundaries of piecewise bilinear patches. Native samples are centered
/// at (i+.5)/n. End half-cells use duplicate edge sample values so there is
/// no black/transparent extrapolation beyond the reviewed clip edge.
pub(in super::super) fn axis(n: usize, i: usize) -> f64 {
    if i == 0 {
        0.
    } else if i == n + 1 {
        1.
    } else {
        (i as f64 - 0.5) / n as f64
    }
}
fn sample_indices(n: usize, i: usize) -> (usize, usize) {
    (i.saturating_sub(1).min(n - 1), i.min(n - 1))
}

/// Lattice is projected source sample-center boundaries, including the
/// edge half-cells (tw+2)x(th+2). Each cell may be magnified or minified;
/// use actual native pixels/geometry rather than approximation in either.
pub(in super::super) fn raster(
    w: usize,
    h: usize,
    tw: usize,
    th: usize,
    lattice: &[P],
    texture: &[f32],
    holdouts: &[Vec<P>],
    inverse: impl Fn(P) -> Result<H, String>,
) -> Result<Raster, String> {
    raster_profile(w, h, tw, th, lattice, texture, holdouts, &[], inverse)
}
pub(in super::super) fn raster_profile(
    w: usize,
    h: usize,
    tw: usize,
    th: usize,
    lattice: &[P],
    texture: &[f32],
    holdouts: &[Vec<P>],
    widths: &[Option<Vec<[f64; 2]>>],
    inverse: impl Fn(P) -> Result<H, String>,
) -> Result<Raster, String> {
    let n = w
        .checked_mul(h)
        .filter(|n| {
            *n > 0 && *n <= MAX_CANVAS && *n as u64 <= resource_limits::current().max_pixels
        })
        .ok_or("plate insert bilinear canvas budget exceeded")?;
    let _ = n;
    if !(1..=3).contains(&holdouts.len())
        || tw == 0
        || th == 0
        || tw > 4096
        || th > 4096
        || tw
            .checked_mul(th)
            .filter(|n| *n <= MAX_TEXELS)
            .and_then(|n| n.checked_mul(4))
            != Some(texture.len())
        || (tw + 1).checked_mul(th + 1).is_none_or(|v| v > MAX_PATCHES)
        || (tw + 2).checked_mul(th + 2) != Some(lattice.len())
    {
        return Err("plate insert bilinear bounded texture/patch lattice/profile mismatch".into());
    }
    if texture
        .chunks_exact(4)
        .any(|t| t.iter().any(|x| !x.is_finite()) || !(0. ..=1.).contains(&t[3]))
    {
        return Err(
            "plate insert bilinear texture requires finite straight FLOAT RGB and physical alpha"
                .into(),
        );
    }
    let extent = 16. * w.max(h) as f64;
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in lattice {
        if p.iter().any(|v| !v.is_finite() || v.abs() > extent) {
            return Err("plate insert bilinear chart extent exceeded".into());
        }
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    let (x0, y0, x1, y1) = canvas_box(b, w, h);
    let (rw, rh) = (x1 - x0, y1 - y0);
    let count = rw
        .checked_mul(rh)
        .ok_or("plate insert bilinear workspace overflow")?;
    resource_limits::reserve(
        count
            .checked_mul(std::mem::size_of::<Acc>())
            .and_then(|v| v.checked_add(2 * MAX_PIECES * std::mem::size_of::<Poly>()))
            .ok_or("plate insert bilinear workspace byte overflow")?,
    )?;
    let mut a = Vec::new();
    a.try_reserve_exact(count).map_err(|e| e.to_string())?;
    a.resize(count, Acc::default());
    let mut holds = Vec::new();
    let mut soft_roles = Vec::new();
    if !widths.is_empty() && widths.len() != holdouts.len() {
        return Err("plate insert soft holdout role count mismatch".into());
    }
    for (i, hold) in holdouts.iter().enumerate() {
        if !(3..=16).contains(&hold.len())
            || !strict_convex(hold)
            || hold.iter().flatten().any(|v| v.abs() > extent)
        {
            return Err(
                "plate insert bilinear holdouts require bounded positive convex straight paths"
                    .into(),
            );
        }
        if let Some(Some(ws)) = widths.get(i) {
            soft_roles.push(soft::Role::new(hold, ws)?);
            continue;
        }
        let poly = Poly::from(hold)?;
        holds.push(Hold {
            bounds: poly.bounds(),
            poly,
        });
    }
    let mut pieces = Vec::new();
    let mut next = Vec::new();
    pieces
        .try_reserve_exact(MAX_PIECES)
        .map_err(|e| e.to_string())?;
    next.try_reserve_exact(MAX_PIECES)
        .map_err(|e| e.to_string())?;
    let mut work = MAX_BILINEAR_WORK;
    let mut meter = Meter::default();
    let mut max_edge: f64 = 0.;
    let stride = tw + 2;
    for py in 0..=th {
        guard::check();
        for px in 0..=tw {
            spend(&mut work, 1)?;
            let k = py * stride + px;
            let q = [
                lattice[k],
                lattice[k + 1],
                lattice[k + stride + 1],
                lattice[k + stride],
            ];
            if !strict_convex(&q) {
                return Err("plate insert bilinear projected patch folds or degenerates".into());
            }
            let uv = [
                axis(tw, px),
                axis(th, py),
                axis(tw, px + 1),
                axis(th, py + 1),
            ];
            // Independent inverse verifies all shared lattice corners in
            // local cell units. Reject a poorly conditioned chart before
            // attempting to integrate even an offscreen patch.
            for (j, expected) in [[0., 0.], [1., 0.], [1., 1.], [0., 1.]].iter().enumerate() {
                let h = inverse(q[j])?;
                let u = (h[0] / h[2] - uv[0]) / (uv[2] - uv[0]);
                let v = (h[1] / h[2] - uv[1]) / (uv[3] - uv[1]);
                if h[2] <= 0.
                    || !u.is_finite()
                    || !v.is_finite()
                    || (u - expected[0]).abs() > LOCAL_ROUNDOFF
                    || (v - expected[1]).abs() > LOCAL_ROUNDOFF
                {
                    return Err("plate insert bilinear inverse/projected lattice numeric closure unresolved".into());
                }
                let d = sub(q[(j + 1) % 4], q[j]);
                max_edge = max_edge.max(d[0].hypot(d[1]));
            }
            let (u0, u1) = sample_indices(tw, px);
            let (v0, v1) = sample_indices(th, py);
            let ids = [v0 * tw + u0, v0 * tw + u1, v1 * tw + u1, v1 * tw + u0];
            let tex = ids.map(|i| &texture[4 * i..4 * i + 4]);
            let constant = tex[1..].iter().all(|t| *t == tex[0]);
            let poly = Poly::from(&q)?;
            let (xl, yl, xh, yh) = canvas_box(poly.bounds(), w, h);
            spend(
                &mut work,
                (xh - xl)
                    .checked_mul(yh - yl)
                    .ok_or("plate insert bilinear patch candidate overflow")?,
            )?;
            for y in yl..yh {
                guard::check();
                for x in xl..xh {
                    let cell = clip_cell(poly, x, y, &mut work)?;
                    let vis = visible_area(cell, &holds, &mut pieces, &mut next, &mut work)?;
                    if vis <= 0. {
                        continue;
                    }
                    let acc = &mut a[(y - y0) * rw + x - x0];
                    if !soft_roles.is_empty() {
                        let q = soft::integrate(
                            &pieces,
                            vis,
                            &soft_roles,
                            uv,
                            &inverse,
                            constant,
                            &mut work,
                            &mut meter,
                        )?;
                        for j in 0..4 {
                            acc.add(q[j], tex[j]);
                        }
                    } else if constant {
                        acc.add(vis, tex[0]);
                    } else {
                        let weights =
                            integrate_pieces(&pieces, vis, uv, &inverse, &mut work, &mut meter)?;
                        for j in 0..4 {
                            acc.add(weights[j], tex[j]);
                        }
                    }
                }
            }
        }
    }
    // The unnormalized quadrature error is relative per nonnegative
    // basis. Normalization by their sum adds at most another such error
    // (factor 2/(1-rel)); same for area-weighted subdivision, not per-node
    // compounding. Actual f64 closure is separately checked throughout.
    let relative = 2. * meter.max_relative / (1. - meter.max_relative);
    let r = Raster {
        x: x0,
        y: y0,
        w: rw,
        h: rh,
        a,
        max_edge,
        work: MAX_BILINEAR_WORK - work,
        quadrature: Some((relative, meter.evaluations)),
    };
    r.summary()?;
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<P> {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    }
    fn weights_1d(n: usize, lo: f64, hi: f64) -> Vec<f64> {
        // Independent sample-center linear interpolation, integrating a
        // direct trapezoid on every intersected breakpoint. This oracle
        // does not construct projected patch polygons, quadrature or
        // engine holdout difference partitions.
        let lo = lo.max(0.);
        let hi = hi.min(1.);
        let mut out = vec![0.; n];
        if hi <= lo {
            return out;
        }
        let mut cuts = vec![lo, hi];
        for j in 0..n {
            let s = (j as f64 + 0.5) / n as f64;
            if s > lo && s < hi {
                cuts.push(s);
            }
        }
        cuts.sort_by(f64::total_cmp);
        for b in cuts.windows(2) {
            for &x in b {
                let z = (x * n as f64 - 0.5).clamp(0., (n - 1) as f64);
                let i = z.floor() as usize;
                let j = (i + 1).min(n - 1);
                let t = z - i as f64;
                out[i] += (b[1] - b[0]) * 0.5 * (1. - t);
                out[j] += (b[1] - b[0]) * 0.5 * t;
            }
        }
        out
    }
    fn overlap_rect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
        [
            a[0].max(b[0]),
            a[1].max(b[1]),
            a[2].min(b[2]),
            a[3].min(b[3]),
        ]
    }
    fn integral_rect(
        r: [f64; 4],
        ox: f64,
        oy: f64,
        sx: f64,
        sy: f64,
        tw: usize,
        th: usize,
    ) -> Vec<f64> {
        let wx = weights_1d(tw, (r[0] - ox) / sx, (r[2] - ox) / sx);
        let wy = weights_1d(th, (r[1] - oy) / sy, (r[3] - oy) / sy);
        let mut out = vec![0.; tw * th];
        for j in 0..th {
            for i in 0..tw {
                out[j * tw + i] = wx[i] * wy[j] * sx * sy;
            }
        }
        out
    }
    #[test]
    fn affine_mixed_scale_full_pixel_integral_signed_hdr_alpha_and_overlapping_holdouts() {
        let (w, h) = (13, 10);
        let mut worst: f64 = 0.;
        let mut words = 0;
        for (tw, th) in [(2, 2), (2, 17), (19, 2), (1, 1), (8, 6)] {
            let tex = (0..tw * th)
                .flat_map(|i| {
                    [
                        i as f32 * 0.21 - 0.7,
                        (i % 7) as f32 * 1.3 + 0.2,
                        if i % 2 == 0 { 14. } else { -3. },
                        (i % 5) as f32 * 0.25,
                    ]
                })
                .collect::<Vec<_>>();
            for v in 0..5 {
                let (ox, oy, sx, sy) = (
                    -0.45 + v as f64 * 0.29,
                    0.23 + v as f64 * 0.11,
                    12.27 - v as f64 * 0.73,
                    8.31 - v as f64 * 0.83,
                );
                let grid = (0..=th + 1)
                    .flat_map(|j| {
                        (0..=tw + 1).map(move |i| [ox + sx * axis(tw, i), oy + sy * axis(th, j)])
                    })
                    .collect::<Vec<_>>();
                let holds = [
                    [2.1, 1.19, 5.69, 5.61],
                    [4.2, 3.1, 10.3, 7.17],
                    [7.1, 0.05, 8.3, 5.2],
                ];
                let hs = holds.map(|r| rect(r[0], r[1], r[2] - r[0], r[3] - r[1]));
                let r = raster(w, h, tw, th, &grid, &tex, &hs, |p| {
                    Ok([(p[0] - ox) / sx, (p[1] - oy) / sy, 1.])
                })
                .unwrap();
                assert!(r.max_edge > 1.);
                assert!(r.quadrature.unwrap().0 <= 1e-8);
                let mut actual = (0..w * h)
                    .flat_map(|i| [0.1, 0.3, -0.4, (i % 4) as f32 * 0.25])
                    .collect::<Vec<_>>();
                let before = actual.clone();
                r.composite(&mut actual, w, h).unwrap();
                for y in 0..h {
                    for x in 0..w {
                        let pixel = [x as f64, y as f64, x as f64 + 1., y as f64 + 1.];
                        let mut weights = integral_rect(pixel, ox, oy, sx, sy, tw, th);
                        // Exact set inclusion-exclusion, independently
                        // integrated over axis-aligned holdout intersections.
                        for mask in 1usize..8 {
                            let mut p = pixel;
                            for j in 0..3 {
                                if mask & (1 << j) != 0 {
                                    p = overlap_rect(p, holds[j]);
                                }
                            }
                            let a = integral_rect(p, ox, oy, sx, sy, tw, th);
                            for (u, v) in weights.iter_mut().zip(a) {
                                *u += if mask.count_ones() % 2 == 0 { v } else { -v };
                            }
                        }
                        let mut acc = [0.; 4];
                        for (i, v) in weights.iter().enumerate() {
                            let z = v.max(0.) * f64::from(tex[4 * i + 3]);
                            acc[3] += z;
                            for j in 0..3 {
                                acc[j] += z * f64::from(tex[4 * i + j]);
                            }
                        }
                        let k = 4 * (y * w + x);
                        let mut expected: [f32; 4] = before[k..k + 4].try_into().unwrap();
                        if acc[3] > 1e-13 {
                            let ba = f64::from(expected[3]) * (1. - acc[3]);
                            let alpha = acc[3] + ba;
                            for j in 0..3 {
                                expected[j] =
                                    ((acc[j] + ba * f64::from(expected[j])) / alpha) as f32;
                            }
                            expected[3] = alpha as f32;
                        }
                        for j in 0..4 {
                            worst = worst
                                .max((f64::from(expected[j]) - f64::from(actual[k + j])).abs());
                        }
                        if weights.iter().all(|v| v.abs() < 1e-14)
                            || tex.chunks_exact(4).all(|v| v[3] == 0.)
                        {
                            assert_eq!(&actual[k..k + 4], &before[k..k + 4]);
                        }
                        words += 4;
                    }
                }
            }
        }
        eprintln!("bilinear mixed affine {words} exact analytic output words max {worst}");
        assert!(worst < 2e-6);
    }
    #[test]
    fn rational_perspective_integral_is_relative_not_screen_linear() {
        // Independent closed-form integral on a triangle with Q=1+(k−1)s,
        // S=k*s, T=0. With triangle area A, integrate over s,t domain:
        // I_right = 2A*k/(k−1)*(1/2-[(k ln k)-(k−1)]/(k−1)^2).
        let area = 0.47;
        let mut worst: f64 = 0.;
        for k in [1.2f64, 2., 10.] {
            let a = k - 1.;
            let expected = 2. * area * k / a * (0.5 - (k * k.ln() - a) / (a * a));
            let mut work = MAX_BILINEAR_WORK;
            let mut m = Meter::default();
            let actual = triangle(
                [0., 0., 1.],
                [k, 0., k],
                [0., 0., 1.],
                area,
                0,
                &mut work,
                &mut m,
            )
            .unwrap();
            assert!(m.evaluations > 0 && m.max_relative <= 4.00000001e-10);
            let e = (actual[1] - expected).abs();
            assert!(e < expected * 1e-8);
            assert!((actual[0] + actual[1] - area).abs() < 1e-15);
            assert_eq!(actual[2], 0.);
            assert_eq!(actual[3], 0.);
            worst = worst.max(e);
        }
        eprintln!("independent perspective closed-form basis max {worst}");
        for k in [100., 1e10] {
            let mut m = Meter::default();
            let mut work = MAX_BILINEAR_WORK;
            assert!(triangle(
                [0., 0., 1.],
                [k, 0., k],
                [0., 0., 1.],
                area,
                0,
                &mut work,
                &mut m
            )
            .is_err());
        }
    }
    #[test]
    fn hidden_rgb_is_never_interpolated_and_exterior_stays_bit_exact() {
        // Two horizontally magnified samples: left opaque red, right zero
        // alpha but extreme hidden RGB. Premultiplied interpolation
        // must produce red only, retaining exact uncovered host samples.
        let tw = 2;
        let th = 1;
        let (w, h) = (8, 4);
        let grid = (0..=th + 1)
            .flat_map(|j| {
                (0..=tw + 1).map(move |i| [0.5 + 6. * axis(tw, i), 0.5 + 2. * axis(th, j)])
            })
            .collect::<Vec<_>>();
        let tex = [2., 0., 0., 1., -3000., 6000., 9000., 0.];
        let r = raster(
            w,
            h,
            tw,
            th,
            &grid,
            &tex,
            &[rect(1.1, 0.9, 0.7, 1.3)],
            |p| Ok([(p[0] - 0.5) / 6., (p[1] - 0.5) / 2., 1.]),
        )
        .unwrap();
        let before = [-0.3, 4., -7., 0.].repeat(w * h);
        let mut actual = before.clone();
        r.composite(&mut actual, w, h).unwrap();
        for (x, y) in actual.chunks_exact(4).zip(before.chunks_exact(4)) {
            if x[3] > 0. {
                assert!((x[0] - 2.).abs() < 1e-7);
                assert_eq!(x[1], 0.);
                assert_eq!(x[2], 0.);
            } else {
                assert_eq!(x, y);
            }
        }
        assert!(raster(
            w,
            h,
            tw,
            th,
            &grid,
            &tex,
            &[rect(1.1, 0.9, 0.7, 1.3)],
            |p| Ok([(p[0] - 0.5) / 6. + 0.001, (p[1] - 0.5) / 2., 1.])
        )
        .is_err());
    }
}
