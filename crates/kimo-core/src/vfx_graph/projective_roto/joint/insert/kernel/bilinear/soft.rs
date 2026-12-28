//! Authored straight convex holdouts in *projected destination pixels*.
//! Clip the actual texture-patch/pixel intersection before integrating.
//! A role's alpha is smoothstep(min_i r_i); different roles transmit
//! multiplicatively. This is a mitered edge metric, not Euclidean corner
//! distance, captured alpha recovery, or temporal filtering.
use super::*;

#[derive(Clone, Copy, Default)]
struct Edge {
    origin: P,
    n: P,
    outer: f64,
    inv: f64,
}
impl Edge {
    fn r(self, p: P) -> f64 {
        let d = sub(p, self.origin);
        (self.n[0].mul_add(d[0], self.n[1] * d[1]) + self.outer) * self.inv
    }
}
pub(super) struct Role {
    edges: Vec<Edge>,
}
impl Role {
    pub(super) fn new(p: &[P], widths: &[[f64; 2]]) -> Result<Self, String> {
        if p.len() != widths.len() || !(3..=16).contains(&p.len()) || !strict_convex(p) {
            return Err("plate insert soft holdout edge count or geometry invalid".into());
        }
        let mut edges = Vec::with_capacity(p.len());
        for (i, &[inner, outer]) in widths.iter().enumerate() {
            if [inner, outer]
                .into_iter()
                .any(|w| !(1. / 256. ..=4096.).contains(&w))
            {
                return Err(
                    "plate insert soft holdout widths must each be 1/256..4096 projected pixels"
                        .into(),
                );
            }
            let d = sub(p[(i + 1) % p.len()], p[i]);
            let l = d[0].hypot(d[1]);
            if !l.is_finite() || l <= 0. {
                return Err("plate insert degenerate projected soft edge".into());
            }
            edges.push(Edge {
                origin: p[i],
                n: [-d[1] / l, d[0] / l],
                outer,
                inv: 1. / (inner + outer),
            });
        }
        Ok(Self { edges })
    }
}

fn cut(p: &Poly, f: impl Fn(P) -> f64, work: &mut usize) -> Result<(Poly, Poly), String> {
    spend(work, 2 * p.n + 1)?;
    let mut ds = [0.; MAX_VERTICES];
    for (d, &q) in ds.iter_mut().zip(p.slice()) {
        *d = f(q);
        if !d.is_finite() {
            return Err("plate insert soft edge predicate nonfinite".into());
        }
    }
    // A whole cell on the boundary belongs only to the positive side.
    // Mid-edge crossings use a *single* point for both output polygons.
    if ds[..p.n].iter().all(|&d| d >= 0.) {
        return Ok((*p, Poly::empty()));
    }
    if ds[..p.n].iter().all(|&d| d <= 0.) {
        return Ok((Poly::empty(), *p));
    }
    let mut yes = Poly::empty();
    let mut no = Poly::empty();
    for j in 0..p.n {
        let k = (j + 1) % p.n;
        let (v, w) = (ds[j], ds[k]);
        if v >= 0. {
            yes.push(p.p[j])?;
        }
        if v <= 0. {
            no.push(p.p[j])?;
        }
        if (v > 0. && w < 0.) || (v < 0. && w > 0.) {
            let t = v / (v - w);
            if !t.is_finite() || !(0. ..=1.).contains(&t) {
                return Err("plate insert unresolved soft intersection".into());
            }
            let a = p.p[j];
            let b = p.p[k];
            let q = [
                (b[0] - a[0]).mul_add(t, a[0]),
                (b[1] - a[1]).mul_add(t, a[1]),
            ];
            yes.push(q)?;
            no.push(q)?;
        }
    }
    yes.close();
    no.close();
    let expected = p.area()?;
    let actual = yes.area()? + no.area()?;
    if (actual - expected).abs() > 3e-11 + expected * 2e-10 {
        return Err("plate insert soft geometric split closure unresolved".into());
    }
    Ok((yes, no))
}

#[derive(Clone, Copy, Default)]
struct Factors {
    edges: [Edge; 3],
    n: usize,
}
impl Factors {
    fn add(mut self, e: Edge) -> Result<Self, String> {
        if self.n == 3 {
            return Err("plate insert exceeds three soft transmissions".into());
        }
        self.edges[self.n] = e;
        self.n += 1;
        Ok(self)
    }
}

// Return disjoint final pieces, carrying the affine edge for each
// active feather. Clear/opaque classification is exact on convex cells
// (linear extrema are attained at vertices). Labels on boundaries only
// affect zero area. All recursive paths have at most 3*16 comparisons.
fn classify(
    p: Poly,
    roles: &[Role],
    factors: Factors,
    work: &mut usize,
    leaves: &mut usize,
    emit: &mut impl FnMut(&Poly, Factors, &mut usize) -> Result<(), String>,
) -> Result<(), String> {
    if p.area()? == 0. {
        return Ok(());
    }
    let Some((role, rest)) = roles.split_first() else {
        spend(leaves, 1)
            .map_err(|_| "plate insert soft partition exceeds bounded piece count".to_string())?;
        return emit(&p, factors, work);
    };
    let mut opaque = true;
    for &e in &role.edges {
        spend(work, p.n + 1)?;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &q in p.slice() {
            let v = e.r(q);
            lo = lo.min(v);
            hi = hi.max(v);
        }
        if hi <= 0. {
            return classify(p, rest, factors, work, leaves, emit);
        }
        opaque &= lo >= 1.;
    }
    if opaque {
        return Ok(());
    }
    let mut accept = |piece: Poly, e: Edge, work: &mut usize| -> Result<(), String> {
        let (ramp_plus, clear) = cut(&piece, |q| e.r(q), work)?;
        classify(clear, rest, factors, work, leaves, emit)?;
        if ramp_plus.area()? > 0. {
            let (ramp, _opaque) = cut(&ramp_plus, |q| 1. - e.r(q), work)?;
            classify(ramp, rest, factors.add(e)?, work, leaves, emit)?;
        }
        Ok(())
    };
    envelope(p, role.edges[0], &role.edges[1..], work, &mut accept)
}
fn envelope(
    p: Poly,
    incumbent: Edge,
    remaining: &[Edge],
    work: &mut usize,
    emit: &mut impl FnMut(Poly, Edge, &mut usize) -> Result<(), String>,
) -> Result<(), String> {
    if p.area()? == 0. {
        return Ok(());
    }
    if let Some((&e, rest)) = remaining.split_first() {
        let (keep, new) = cut(&p, |q| e.r(q) - incumbent.r(q), work)?;
        envelope(keep, incumbent, rest, work, emit)?;
        envelope(new, e, rest, work, emit)
    } else {
        emit(p, incumbent, work)
    }
}

type Ramps = [[f64; 3]; 3]; // [role][triangle vertex], r in [0,1]
fn transmitted(rs: &Ramps, n: usize, l: [f64; 3]) -> f64 {
    let mut t = 1.;
    for v in &rs[..n] {
        let r = l[0] * v[0] + l[1] * v[1] + l[2] * v[2];
        let s = l[0] * (1. - v[0]) + l[1] * (1. - v[1]) + l[2] * (1. - v[2]);
        t *= s * s * (1. + 2. * r);
    }
    t
}
/// Independent integral of T (not the sum of sampled basis terms):
/// multiply affine factors in the triangular Bernstein basis. All
/// coefficients are nonnegative. Every degree-d basis polynomial has
/// the same triangle integral, 2*area/((d+1)(d+2)).
fn transmission_mass(rs: &Ramps, n: usize, area: f64, work: &mut usize) -> Result<f64, String> {
    let mut b = [[0.; 10]; 10];
    b[0][0] = 1.;
    let mut degree = 0;
    for &r in &rs[..n] {
        let s = r.map(|x| 1. - x);
        for f in [s, s, r.map(|x| 1. + 2. * x)] {
            degree += 1;
            spend(work, (degree + 1) * (degree + 2) / 2)?;
            // Descending indices allow in-place multiplication:
            // all degree d-1 coefficients being read are still intact.
            for i in (0..=degree).rev() {
                for j in (0..=degree - i).rev() {
                    let k = degree - i - j;
                    let a = if i > 0 {
                        i as f64 * f[0] * b[i - 1][j]
                    } else {
                        0.
                    };
                    let c = if j > 0 {
                        j as f64 * f[1] * b[i][j - 1]
                    } else {
                        0.
                    };
                    let d = if k > 0 { k as f64 * f[2] * b[i][j] } else { 0. };
                    b[i][j] = (a + c + d) / degree as f64;
                }
            }
        }
    }
    let mut sum = Sum::default();
    for (i, row) in b.iter().enumerate().take(degree + 1) {
        for v in &row[..=degree - i] {
            sum.add(*v);
        }
    }
    let t = 2. * area * sum.get() / ((degree + 1) * (degree + 2)) as f64;
    if !(0. ..=area * (1. + 1e-13)).contains(&t) {
        return Err("plate insert soft transmission moment outside physical bounds".into());
    }
    Ok(t)
}
const G12: Rule = &[
    (0.009219682876640378, 0.023587668193255917),
    (0.0479413718147626, 0.05346966299765909),
    (0.11504866290284765, 0.08003916427167317),
    (0.20634102285669126, 0.10158371336153292),
    (0.31608425050090994, 0.11674626826917739),
    (0.43738329574426554, 0.12457352290670144),
    (0.5626167042557345, 0.12457352290670144),
    (0.6839157494990901, 0.11674626826917739),
    (0.7936589771433087, 0.10158371336153292),
    (0.8849513370971523, 0.08003916427167317),
    (0.9520586281852375, 0.05346966299765909),
    (0.9907803171233596, 0.023587668193255917),
];
const G16: Rule = &[
    (0.005299532504175031, 0.013576229705877029),
    (0.0277124884633837, 0.031126761969323888),
    (0.06718439880608412, 0.04757925584124645),
    (0.1222977958224985, 0.06231448562776697),
    (0.19106187779867811, 0.07479799440828841),
    (0.2709916111713863, 0.08457825969750128),
    (0.35919822461037054, 0.0913017075224618),
    (0.4524937450811813, 0.09472530522753424),
    (0.5475062549188188, 0.09472530522753424),
    (0.6408017753896295, 0.0913017075224618),
    (0.7290083888286136, 0.08457825969750128),
    (0.8089381222013219, 0.07479799440828841),
    (0.8777022041775016, 0.06231448562776697),
    (0.9328156011939159, 0.04757925584124645),
    (0.9722875115366163, 0.031126761969323888),
    (0.994700467495825, 0.013576229705877029),
];
fn rule_soft(rho: f64, n: usize) -> Option<(Rule, f64)> {
    if !rho.is_finite() || !(0. ..1.).contains(&rho) {
        return None;
    }
    for rule in [G2, G3, G4, G6, G8, G12, G16] {
        // Degree N2*T = 2 + 3n. Duffy contributes one power; floor
        // m = 2k - 4 - 3n guarantees exact quadrature for N2*T*delta^m.
        let m = 2 * rule.len() as i32 - 4 - 3 * n as i32;
        if m < 0 {
            continue;
        }
        let eps =
            (1. + rho).powi(2) * rho.powi(m + 1) * (f64::from(m + 2) - f64::from(m + 1) * rho)
                / (1. - rho).powi(2);
        if eps <= REL_TAIL {
            return Some((rule, 2. * eps / (1. - eps)));
        }
    }
    None
}
fn weighted(
    v: [H; 3],
    rs: Ramps,
    n: usize,
    area: f64,
    depth: usize,
    work: &mut usize,
    m: &mut Meter,
) -> Result<Weight, String> {
    spend(work, 1)?;
    let lo = (0..3).min_by(|&a, &b| v[a][2].total_cmp(&v[b][2])).unwrap();
    let hi = (0..3).max_by(|&a, &b| v[a][2].total_cmp(&v[b][2])).unwrap();
    let ratio = v[lo][2] / v[hi][2];
    if !(ratio > 0. && ratio <= 1.) {
        return Err("plate insert soft triangle near horizon".into());
    }
    let rho = (1. - ratio) / (1. + ratio) + 16. * f64::EPSILON;
    if let Some((rule, rel)) = rule_soft(rho, n) {
        let mass = transmission_mass(&rs, n, area, work)?;
        if mass == 0. {
            return Ok([0.; 4]);
        }
        let eval = rule.len() * rule.len();
        spend(work, (8 + 3 * n) * eval)?;
        m.evaluations += eval;
        m.max_relative = m.max_relative.max(rel);
        let mut q = [Sum::default(); 4];
        for &(u, wu) in rule {
            for &(z, wz) in rule {
                let l = [(1. - u) * (1. - z), u, (1. - u) * z];
                let h = std::array::from_fn(|j| l[0] * v[0][j] + l[1] * v[1][j] + l[2] * v[2][j]);
                let w = 2. * area * wu * wz * (1. - u) * transmitted(&rs, n, l);
                let b = basis(h)?;
                for j in 0..4 {
                    q[j].add(w * b[j]);
                }
            }
        }
        // Their sum is T, not geometric area. Since sum(B_i)=1 the
        // positive rule integrates that sum polynomial exactly even
        // though each individual rational term has a truncation bound.
        return normalize(q.map(Sum::get), mass);
    }
    if depth >= MAX_DEPTH || lo == hi {
        return Err("plate insert soft perspective exceeds bounded rational accuracy".into());
    }
    let o = 3 - lo - hi;
    let mid = mix_h(v[lo], v[hi]);
    let r1 = rs.map(|r| [r[lo], (r[lo] + r[hi]) * 0.5, r[o]]);
    let r2 = rs.map(|r| [(r[lo] + r[hi]) * 0.5, r[hi], r[o]]);
    let a = weighted([v[lo], mid, v[o]], r1, n, area * 0.5, depth + 1, work, m)?;
    let b = weighted([mid, v[hi], v[o]], r2, n, area * 0.5, depth + 1, work, m)?;
    Ok(std::array::from_fn(|j| a[j] + b[j]))
}

pub(super) fn integrate(
    pieces: &[Poly],
    hard_area: f64,
    roles: &[Role],
    bounds: [f64; 4],
    inverse: &impl Fn(P) -> Result<H, String>,
    constant: bool,
    work: &mut usize,
    meter: &mut Meter,
) -> Result<Weight, String> {
    let mut weights = [Sum::default(); 4];
    let mut leaves = 256;
    let mut total = Sum::default();
    for p in pieces {
        total.add(p.area()?);
        classify(
            *p,
            roles,
            Factors::default(),
            work,
            &mut leaves,
            &mut |part, f, work| {
                let expected = part.area()?;
                if f.n == 0 {
                    if constant {
                        weights[0].add(expected);
                    } else {
                        let v = integrate_pieces(
                            std::slice::from_ref(part),
                            expected,
                            bounds,
                            inverse,
                            work,
                            meter,
                        )?;
                        for i in 0..4 {
                            weights[i].add(v[i]);
                        }
                    }
                    return Ok(());
                }
                let mut tris = Sum::default();
                let a = part.p[0];
                for i in 1..part.n - 1 {
                    spend(work, 1)?;
                    let vertices = [a, part.p[i], part.p[i + 1]];
                    let area = 0.5 * cross(sub(vertices[1], a), sub(vertices[2], a));
                    if !area.is_finite() || area < -2e-14 {
                        return Err("plate insert soft fan orientation unresolved".into());
                    }
                    if area <= 0. {
                        continue;
                    }
                    tris.add(area);
                    let mut rs = Ramps::default();
                    for (j, edge) in f.edges[..f.n].iter().enumerate() {
                        for (k, &v) in vertices.iter().enumerate() {
                            let r = edge.r(v);
                            if !(-LOCAL_ROUNDOFF..=1. + LOCAL_ROUNDOFF).contains(&r) {
                                return Err("plate insert soft ramp cell closure unresolved".into());
                            }
                            rs[j][k] = r.clamp(0., 1.);
                        }
                    }
                    if constant {
                        weights[0].add(transmission_mass(&rs, f.n, area, work)?);
                    } else {
                        let h = [
                            local(inverse(a)?, bounds)?,
                            local(inverse(vertices[1])?, bounds)?,
                            local(inverse(vertices[2])?, bounds)?,
                        ];
                        let v = weighted(h, rs, f.n, area, 0, work, meter)?;
                        for i in 0..4 {
                            weights[i].add(v[i]);
                        }
                    }
                }
                if (tris.get() - expected).abs() > 2e-13 + expected * 2e-10 {
                    return Err(
                        "plate insert soft triangulation geometric closure unresolved".into(),
                    );
                }
                Ok(())
            },
        )?;
    }
    let w = weights.map(Sum::get);
    let t = w.iter().sum::<f64>();
    if (total.get() - hard_area).abs() > 3e-11 + hard_area * 2e-10
        || !t.is_finite()
        || t < 0.
        || t > hard_area + 3e-11 + hard_area * 2e-10
    {
        return Err(
            "plate insert soft physical transmission or geometric closure unresolved".into(),
        );
    }
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rectangle(x: f64, y: f64, hi: f64) -> Vec<P> {
        vec![[x, y], [hi, y], [hi, hi], [x, hi]]
    }
    fn smooth_power(n: usize) -> Vec<f64> {
        // Expanded ordinary power basis for independent closed-form integration.
        let mut coeff = vec![1.];
        for _ in 0..n {
            let mut q = vec![0.; coeff.len() + 3];
            for (i, &v) in coeff.iter().enumerate() {
                q[i] += v;
                q[i + 2] -= 3. * v;
                q[i + 3] += 2. * v;
            }
            coeff = q;
        }
        coeff
    }
    fn moment(n: usize, extra: i32, b: f64) -> f64 {
        smooth_power(n)
            .iter()
            .enumerate()
            .map(|(j, &c)| {
                let d = j as i32 + extra + 1;
                c * b.powi(d) / f64::from(d)
            })
            .sum()
    }
    #[test]
    fn projected_ramps_multiply_inside_associated_texture_integral() {
        let grid = (0..4)
            .flat_map(|j| (0..4).map(move |i| [2. * axis(2, i) - 0.5, 2. * axis(2, j) - 0.5]))
            .collect::<Vec<_>>();
        let inverse = |p: P| Ok([(p[0] + 0.5) * 0.5, (p[1] + 0.5) * 0.5, 1.]);
        let widths = vec![[0.625, 0.375]; 4];
        // Interior texture basis varies across entire unit pixel. Left
        // sample is quarter-alpha HDR; right is three-quarter alpha signed.
        let tex = [
            8., -4., 2., 0.25, -2., 4., 1., 0.75, 8., -4., 2., 0.25, -2., 4., 1., 0.75,
        ];
        for n in 1..=3 {
            for hard in [false, true] {
                if n == 3 && hard {
                    continue;
                }
                let mut roles = vec![rectangle(0.375, -4., 5.); n];
                let mut soft = vec![Some(widths.clone()); n];
                if hard {
                    roles.push(rectangle(0.5, -4., 5.));
                    soft.push(None);
                }
                let r = raster_profile(1, 1, 2, 2, &grid, &tex, &roles, &soft, inverse).unwrap();
                let x = if hard { 0.5 } else { 1. };
                let area = moment(n, 0, x);
                let rhs = moment(n, 1, x);
                let lhs = area - rhs;
                let a = r.a[0];
                assert!((a.area.get() - area).abs() < 5e-13);
                assert!((a.alpha.get() - (0.25 * lhs + 0.75 * rhs)).abs() < 5e-13);
                assert!((a.rgb[0].get() - (2. * lhs - 1.5 * rhs)).abs() < 5e-13);
                // Independently averaging texture and transmission is detectably wrong.
                let wrong = 0.5 * area;
                assert!((wrong - a.alpha.get()).abs() > 0.02);
                let r =
                    raster_profile(1, 1, 2, 2, &grid, &[1.; 16], &roles, &soft, inverse).unwrap();
                assert!((r.a[0].alpha.get() - area).abs() < 5e-13);
            }
        }
        // Corner is mitered min(x,y), not rounded: both edge owners
        // cover a triangle. Mass = 2*integral_0^1 (1-x)*T(x) dx.
        let r = raster_profile(
            1,
            1,
            2,
            2,
            &grid,
            &[1.; 16],
            &[rectangle(0.375, 0.375, 5.)],
            &[Some(widths)],
            inverse,
        )
        .unwrap();
        assert!((r.a[0].alpha.get() - 2. * (moment(1, 0, 1.) - moment(1, 1, 1.))).abs() < 5e-13);
    }
    #[test]
    fn bounded_rules_use_transmission_polynomial_degree_and_refuse_unresolved_shapes() {
        assert_eq!(rule_soft(1e-15, 3).unwrap().0.len(), 8);
        let mut w = 200000;
        let mut m = Meter::default();
        let r = [[0.05, 0.9, 0.4], [0.9, 0.2, 0.7], [0.3, 0.8, 0.14]];
        let vs = [[0., 0., 1.], [1.8, 0., 2.], [0., 0.5, 0.5]];
        let q = weighted(vs, r, 3, 0.5, 0, &mut w, &mut m).unwrap();
        let mass = transmission_mass(&r, 3, 0.5, &mut w).unwrap();
        assert!((q.iter().sum::<f64>() / mass - 1.).abs() < 2e-13);
        assert!(m.max_relative < 4.1e-10 && m.evaluations > 64);
        let poly = rectangle(0., 0., 2.);
        for w in [0., -1., f64::NAN, 4096.1] {
            assert!(Role::new(&poly, &[[w, 1.]; 4]).is_err());
        }
        assert!(Role::new(&poly, &[[1., 1.]; 3]).is_err());
        let mut low = 2;
        assert!(weighted(vs, r, 3, 0.5, 0, &mut low, &mut m).is_err());
    }
}
