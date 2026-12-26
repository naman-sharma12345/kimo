//! Deterministic bounded planar nonzero-winding tessellation of flattened glyph outlines.
//! A strip between consecutive vertex/intersection ordinates has a fixed edge order.
//! Filled intervals become disjoint trapezoids; their exposed edges are the actual
//! extrusion boundary (not every input contour edge, and never a guessed hole bridge).
pub(super) type P = [f64; 2];
const MAX_EDGES: usize = 4096;
const MAX_LEVELS: usize = 16384;
const MAX_CELLS: usize = 16_777_216;
const MAX_PARTS: usize = 65536;
pub(super) fn cross(a: P, b: P, c: P) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
fn det(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn near(a: P, b: P, e: f64) -> bool {
    (a[0] - b[0]).abs() <= e && (a[1] - b[1]).abs() <= e
}
#[derive(Clone, Copy)]
struct Edge {
    a: P,
    b: P,
    lo: f64,
    hi: f64,
    delta: i32,
}
impl Edge {
    fn new(a: P, b: P) -> Self {
        Self {
            a,
            b,
            lo: a[1].min(b[1]),
            hi: a[1].max(b[1]),
            delta: if b[1] > a[1] { 1 } else { -1 },
        }
    }
    fn x(&self, y: f64) -> f64 {
        let t = ((y - self.a[1]) / (self.b[1] - self.a[1])).clamp(0., 1.);
        self.a[0] + (self.b[0] - self.a[0]) * t
    }
}
#[derive(Default, Debug)]
pub(super) struct Tessellation {
    pub faces: Vec<[P; 3]>,
    pub boundary: Vec<(P, P)>,
    pub workload: usize,
}
impl Tessellation {
    fn check(&self) -> Result<(), String> {
        if self.faces.len() + self.boundary.len() > MAX_PARTS {
            return Err("limit_exceeded: glyph tessellation parts".into());
        }
        Ok(())
    }
    fn face(&mut self, a: P, b: P, c: P, eps: f64) -> Result<(), String> {
        let v = cross(a, b, c);
        if v > eps * eps {
            self.faces.push([a, b, c]);
        } else if v < -eps * eps {
            return Err("glyph strip triangle orientation inverted".into());
        }
        self.check()
    }
    fn wall(&mut self, a: P, b: P, eps: f64) -> Result<(), String> {
        if !near(a, b, eps) {
            self.boundary.push((a, b));
        }
        self.check()
    }
}
// Horizontal boundaries are the symmetric difference between filled ranges
// immediately above/below this ordinate. Directed segments keep fill on left.
fn horizontal(
    out: &mut Tessellation,
    y: f64,
    above: &[[f64; 2]],
    below: &[[f64; 2]],
    eps: f64,
) -> Result<(), String> {
    let mut xs: Vec<f64> = above.iter().chain(below).flat_map(|v| *v).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() <= eps);
    let (mut i, mut j) = (0, 0);
    for w in xs.windows(2) {
        if w[1] - w[0] <= eps {
            continue;
        }
        let x = w[0] + (w[1] - w[0]) * 0.5;
        while i < above.len() && above[i][1] <= x {
            i += 1;
        }
        while j < below.len() && below[j][1] <= x {
            j += 1;
        }
        let a = i < above.len() && above[i][0] < x && x < above[i][1];
        let b = j < below.len() && below[j][0] < x && x < below[j][1];
        if a != b {
            let (p, q) = ([w[0], y], [w[1], y]);
            if b {
                out.wall(p, q, eps)?;
            } else {
                out.wall(q, p, eps)?;
            }
        }
    }
    Ok(())
}
/// TrueType/OpenType nonzero winding, including holes, disjoint and overlapping
/// components. Pairwise interior edge crossings split the event strips so an
/// active-edge order can never change within a trapezoid.
pub(super) fn tessellate(contours: &[Vec<P>]) -> Result<Tessellation, String> {
    let input_count = contours.iter().try_fold(0usize, |n, c| {
        n.checked_add(c.len())
            .ok_or("glyph outline edge count overflow")
    })?;
    if input_count > MAX_EDGES {
        return Err("limit_exceeded: glyph outline max4096 vertices".into());
    }
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in contours.iter().flatten() {
        if p.iter().any(|v| !v.is_finite() || v.abs() > 1e9) {
            return Err("glyph outline coordinates must be finite and bounded".into());
        }
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if input_count < 3 {
        return Err("empty glyph outline".into());
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.);
    let eps = span * 1e-10;
    let mut edges = Vec::with_capacity(input_count);
    let mut levels = Vec::with_capacity(input_count);
    for contour in contours {
        let mut clean = Vec::with_capacity(contour.len());
        for &p in contour {
            if clean.last().is_none_or(|&q| !near(p, q, eps)) {
                clean.push(p);
            }
        }
        if clean.len() > 1 && near(clean[0], *clean.last().unwrap(), eps) {
            clean.pop();
        }
        if clean.len() < 3 {
            continue;
        }
        for i in 0..clean.len() {
            let a = clean[i];
            let b = clean[(i + 1) % clean.len()];
            levels.push(a[1]);
            if (a[1] - b[1]).abs() > eps {
                edges.push(Edge::new(a, b));
            }
        }
    }
    if edges.len() < 2 {
        return Err("glyph outline has no planar fill".into());
    }
    let pair_work = edges.len().saturating_mul(edges.len().saturating_sub(1)) / 2;
    if pair_work as u64 > crate::resource_limits::current().max_samples {
        return Err("limit_exceeded: glyph contour intersection workload".into());
    }
    // Detect crossings in the interior of both nonhorizontal edges. Horizontal
    // edges already contributed their exact Y event through the vertices.
    for (i, e) in edges.iter().enumerate() {
        if i % 64 == 0 {
            crate::guard::check();
        }
        let r = sub(e.b, e.a);
        for f in &edges[i + 1..] {
            if e.hi.min(f.hi) - e.lo.max(f.lo) <= eps
                || e.a[0].max(e.b[0]) < f.a[0].min(f.b[0]) - eps
                || f.a[0].max(f.b[0]) < e.a[0].min(e.b[0]) - eps
            {
                continue;
            }
            let s = sub(f.b, f.a);
            let d = det(r, s);
            if d == 0. {
                continue;
            }
            let qp = sub(f.a, e.a);
            let t = det(qp, s) / d;
            let u = det(qp, r) / d;
            if t > 0. && t < 1. && u > 0. && u < 1. {
                let y = e.a[1] + t * r[1];
                if y.is_finite() {
                    levels.push(y);
                    if levels.len() > MAX_LEVELS {
                        return Err("limit_exceeded: glyph outline intersection events".into());
                    }
                }
            }
        }
    }
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() <= eps);
    let work = edges
        .len()
        .checked_mul(levels.len())
        .ok_or("glyph work overflow")?;
    let workload = work
        .checked_add(pair_work)
        .ok_or("glyph aggregate work overflow")?;
    if work > MAX_CELLS || workload as u64 > crate::resource_limits::current().max_samples {
        return Err("limit_exceeded: glyph tessellation strip workload".into());
    }
    let mut out = Tessellation {
        workload,
        ..Tessellation::default()
    };
    let mut above: Vec<[f64; 2]> = vec![];
    // Scratch arrays are bounded by the original edge count, independent of
    // outline coordinate magnitude and filled area.
    let mut active = Vec::<(f64, usize)>::with_capacity(edges.len());
    for y in levels.windows(2) {
        crate::guard::check();
        let (y0, y1) = (y[0], y[1]);
        if y1 - y0 <= eps {
            continue;
        }
        let ym = y0 + (y1 - y0) * 0.5;
        active.clear();
        for (i, e) in edges.iter().enumerate() {
            if e.lo < ym && ym < e.hi {
                active.push((e.x(ym), i));
            }
        }
        active.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut winding = 0i32;
        let mut left = None;
        let mut top = Vec::new();
        let mut bottom = Vec::new();
        let mut i = 0;
        while i < active.len() {
            let x = active[i].0;
            let representative = active[i].1;
            let mut change = 0;
            let old = winding;
            while i < active.len() && (active[i].0 - x).abs() <= eps {
                change += edges[active[i].1].delta;
                i += 1;
            }
            winding += change;
            if old == 0 && winding != 0 {
                left = Some(representative);
            } else if old != 0 && winding == 0 {
                let l = edges[left.take().ok_or("unbalanced glyph winding interval")?];
                let r = edges[representative];
                let (a, mut b, mut c, d) =
                    ([l.x(y0), y0], [r.x(y0), y0], [r.x(y1), y1], [l.x(y1), y1]);
                if b[0] < a[0] - eps || c[0] < d[0] - eps {
                    return Err("glyph intersection ordering not representable".into());
                }
                // At an exact crossing, independently evaluated edge intersections may
                // differ by an ulp. Coalesce only that roundoff at the strip endpoint.
                if b[0] < a[0] {
                    b[0] = a[0];
                }
                if c[0] < d[0] {
                    c[0] = d[0];
                }
                out.face(a, b, c, eps)?;
                out.face(a, c, d, eps)?;
                out.wall(d, a, eps)?;
                out.wall(b, c, eps)?;
                if b[0] - a[0] > eps {
                    top.push([a[0], b[0]]);
                }
                if c[0] - d[0] > eps {
                    bottom.push([d[0], c[0]]);
                }
            }
        }
        if winding != 0 || left.is_some() {
            return Err("glyph outline has unbalanced fill winding".into());
        }
        horizontal(&mut out, y0, &above, &top, eps)?;
        above = bottom;
    }
    if let Some(&last) = levels.last() {
        horizontal(&mut out, last, &above, &[], eps)?;
    }
    if out.faces.is_empty() {
        return Err("glyph has no nonzero filled region".into());
    }
    // The oriented exposed boundary integral must equal the triangulated fill.
    // A numerical gap, mistaken hole direction or internal side wall is a
    // typed failure rather than a plausible-looking partial mesh.
    let fa: f64 = out
        .faces
        .iter()
        .map(|t| cross(t[0], t[1], t[2]) * 0.5)
        .sum();
    let ba: f64 = out.boundary.iter().map(|(a, b)| det(*a, *b) * 0.5).sum();
    if (fa - ba).abs() > fa * 1e-8 + span * span * 1e-10 {
        return Err("glyph cap/boundary area mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
pub(super) fn test_winding(contours: &[Vec<P>], p: P) -> i32 {
    tests::winding(contours, p)
}
#[cfg(test)]
pub(super) fn assert_test_coverage(contours: &[Vec<P>], t: &Tessellation) {
    tests::independent_coverage(contours, t);
}
#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<P> {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    }
    fn perimeter(t: &Tessellation) -> f64 {
        t.boundary
            .iter()
            .map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]))
            .sum()
    }
    fn face_area(t: &Tessellation) -> f64 {
        t.faces.iter().map(|p| cross(p[0], p[1], p[2]) * 0.5).sum()
    }
    // Independent ray winding on the original contour segments. The oracle
    // neither bridges holes nor sorts/constructs tessellation strips.
    pub(super) fn winding(contours: &[Vec<P>], p: P) -> i32 {
        let mut w = 0;
        for c in contours {
            for i in 0..c.len() {
                let (a, b) = (c[i], c[(i + 1) % c.len()]);
                if a[1] <= p[1] && b[1] > p[1] && cross(a, b, p) > 0. {
                    w += 1;
                } else if a[1] > p[1] && b[1] <= p[1] && cross(a, b, p) < 0. {
                    w -= 1;
                }
            }
        }
        w
    }
    pub(super) fn independent_coverage(contours: &[Vec<P>], t: &Tessellation) -> f64 {
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for p in contours.iter().flatten() {
            for j in 0..2 {
                lo[j] = lo[j].min(p[j]);
                hi[j] = hi[j].max(p[j]);
            }
        }
        let pad = (hi[0] - lo[0]).max(hi[1] - lo[1]) * 0.03 + 1e-6;
        let mut seen = 0;
        let mut intended = 0usize;
        for j in 0..151 {
            for i in 0..149 {
                // Irrational-ish offsets avoid testing only integer-aligned glyph edges.
                let p = [
                    lo[0] - pad + (hi[0] - lo[0] + 2. * pad) * (i as f64 + 0.392938) / 149.,
                    lo[1] - pad + (hi[1] - lo[1] + 2. * pad) * (j as f64 + 0.61934) / 151.,
                ];
                let mut hits = 0;
                let mut on_edge = false;
                for q in &t.faces {
                    let e = [
                        cross(q[0], q[1], p),
                        cross(q[1], q[2], p),
                        cross(q[2], q[0], p),
                    ];
                    if e.iter().all(|&x| x > 1e-9) {
                        hits += 1;
                    } else if e.iter().all(|&x| x >= -1e-9) {
                        on_edge = true;
                    }
                }
                let expected = usize::from(winding(contours, p) != 0);
                intended += expected;
                if on_edge {
                    continue;
                } // boundary equality has zero area
                assert_eq!(
                    hits, expected,
                    "independent fill at {p:?}: wanted {expected}, got {hits}"
                );
                seen += 1;
            }
        }
        assert!(seen > 22000);
        (hi[0] - lo[0] + 2. * pad) * (hi[1] - lo[1] + 2. * pad) * intended as f64 / (149. * 151.)
    }
    #[test]
    fn exact_inter_bold_a_regression_covers_outline_without_overlaps() {
        let v: serde_json::Value = serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/text3d/inter-bold-A.json")))
        .unwrap();
        let contours: Vec<Vec<P>> = serde_json::from_value(v["contours"].clone()).unwrap();
        assert_eq!(
            contours.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![40, 4]
        );
        let t = tessellate(&contours).unwrap();
        // This fixture has overlapping same-winding components (and a
        // self-crossing flattened outline), so simply adding signed contour
        // areas is not a valid oracle. Independent ray-winding raster gives
        // a direct union area estimate and exact coverage at sampled points.
        let expected = independent_coverage(&contours, &t);
        assert!((face_area(&t) - expected).abs() < expected * 0.01);
    }
    #[test]
    fn holes_disjoint_and_concave_outlines_cover_exact_fill() {
        let outer = rect(0., 0., 12., 10.);
        let mut hole = rect(2., 2., 2., 3.);
        hole.reverse();
        let mut second = rect(7., 2., 3., 5.);
        second.reverse();
        let c = vec![outer, hole, second, rect(14., 1., 2., 2.)];
        let t = tessellate(&c).unwrap();
        assert!((face_area(&t) - (120. - 6. - 15. + 4.)).abs() < 1e-10);
        independent_coverage(&c, &t);
        let c = vec![vec![
            [0., 0.],
            [6., 0.],
            [6., 2.],
            [2., 2.],
            [2., 6.],
            [0., 6.],
        ]];
        let t = tessellate(&c).unwrap();
        assert!((face_area(&t) - 20.).abs() < 1e-10);
        independent_coverage(&c, &t);
    }
    #[test]
    fn overlapping_components_create_only_exposed_walls_and_true_nonzero_fill() {
        let a = rect(0., 0., 10., 10.);
        let b = rect(5., 0., 10., 10.);
        let c = vec![a.clone(), b.clone()];
        let t = tessellate(&c).unwrap();
        assert!((face_area(&t) - 150.).abs() < 1e-10);
        assert!((perimeter(&t) - 50.).abs() < 1e-10);
        independent_coverage(&c, &t);
        // Coincident components count once, not a duplicated cap or hidden walls.
        let c = vec![a.clone(), a.clone()];
        let t = tessellate(&c).unwrap();
        assert!((face_area(&t) - 100.).abs() < 1e-10);
        assert!((perimeter(&t) - 40.).abs() < 1e-10);
        let mut rev = b;
        rev.reverse();
        let c = vec![a.clone(), rev];
        let t = tessellate(&c).unwrap();
        assert!((face_area(&t) - 100.).abs() < 1e-10);
        assert!((perimeter(&t) - 60.).abs() < 1e-10);
        independent_coverage(&c, &t);
        // Diagonal crossings and tangencies require explicit event ordinates.
        let c = vec![vec![[0., 0.], [8., 8.], [0., 8.], [8., 0.]]];
        let t = tessellate(&c).unwrap();
        assert!((face_area(&t) - 32.).abs() < 1e-10);
        independent_coverage(&c, &t);
    }
    #[test]
    fn malformed_or_excessive_input_refused() {
        assert!(tessellate(&[vec![[0., 0.], [f64::NAN, 1.], [1., 0.]]]).is_err());
        assert!(tessellate(&[vec![[0., 0.]; 4097]])
            .unwrap_err()
            .contains("limit_exceeded"));
        assert!(tessellate(&[vec![[0., 0.], [1., 0.], [2., 0.]]]).is_err());
    }
}
