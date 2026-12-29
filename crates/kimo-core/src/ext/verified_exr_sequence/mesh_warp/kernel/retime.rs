//! Reviewed two-endpoint correspondence midpoint. Fixed, regular outer
//! perimeter, positive continuous determinant certificate and full
//! actual source coverage, no guessed flow/occlusion or extrapolation.
use super::*;
pub(in super::super) const PROFILE: &str = "reviewed_correspondence_double_rate_plate_v1";
pub(in super::super) const MAX_PIXELS: usize = MAX_TEXTURE;
const MAX_BERNSTEIN_DEPTH: usize = 16;
const MAX_CERT_NODES: usize = 2048;
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Gates {
    pub absolute_rgb: f64,
    pub relative_rgb: f64,
    pub absolute_alpha: f64,
}
impl Gates {
    pub(in super::super) fn validate(self) -> Result<(), String> {
        if !(1e-7..=0.05).contains(&self.absolute_rgb)
            || !(0. ..=0.05).contains(&self.relative_rgb)
            || !(1e-7..=0.025).contains(&self.absolute_alpha)
        {
            return Err("retime requires strict bounded finite transported associated RGB/alpha disagreement gates".into());
        }
        Ok(())
    }
}
fn validate_anchor(
    cols: usize,
    rows: usize,
    points: &[P],
    w: usize,
    h: usize,
) -> Result<Mesh, String> {
    if !(2..=17).contains(&cols)
        || !(2..=17).contains(&rows)
        || points.len() != cols * rows
        || w.checked_mul(h).is_none_or(|n| n == 0 || n > MAX_PIXELS)
    {
        return Err(
            "retime requires bounded 2..17 exact shared-grid dimensions and source raster".into(),
        );
    }
    for (i, &p) in points.iter().enumerate() {
        let (x, y) = (i % cols, i / cols);
        if x == 0 || x == cols - 1 || y == 0 || y == rows - 1 {
            let canonical = [
                x as f64 * w as f64 / (cols - 1) as f64,
                y as f64 * h as f64 / (rows - 1) as f64,
            ];
            if p != canonical {
                return Err("retime authored correspondence requires fixed exact regular outer perimeter at every anchor".into());
            }
        } else if !(0. ..w as f64).contains(&p[0])
            || !(0. ..h as f64).contains(&p[1])
            || p[0] == 0.
            || p[1] == 0.
        {
            return Err(
                "retime interior correspondence vertex outside actual open source raster".into(),
            );
        }
    }
    validate(cols, rows, points, w, h, w, h)
        .map_err(|e| format!("retime actual endpoint topology: {e}"))
}
fn certify_triangle(a: [P; 3], b: [P; 3], canvas_scale: f64) -> Result<(f64, usize), String> {
    // For linearly moving indexed vertices, determinant is exactly a
    // quadratic Bernstein polynomial. Its three control ordinates are
    // cross(e0,f0), (cross(e0,f1)+cross(e1,f0))/2, cross(e1,f1).
    // Every subinterval's coefficient convex hull bounds the whole
    // continuous determinant, not just the samples at 0, 1/2, 1.
    let e = [sub(a[1], a[0]), sub(b[1], b[0])];
    let f = [sub(a[2], a[0]), sub(b[2], b[0])];
    let g = [sub(a[2], a[1]), sub(b[2], b[1])];
    let edge = e
        .into_iter()
        .chain(f)
        .chain(g)
        .map(|x| x[0].hypot(x[1]))
        .fold(0., f64::max);
    let uncertainty = 1024. * f64::EPSILON * canvas_scale * canvas_scale;
    // Covers coordinate, product, and repeated half-sum rounding by a
    // conservative uniform allowance; also retain legacy normalized
    // minimum orientation threshold at all times, not only endpoints.
    let required = 1e-10 * edge * edge + uncertainty;
    let coef = [
        cross(e[0], f[0]),
        0.5 * (cross(e[0], f[1]) + cross(e[1], f[0])),
        cross(e[1], f[1]),
    ];
    if !required.is_finite() || coef.iter().any(|x| !x.is_finite()) {
        return Err("retime continuous determinant certificate is nonfinite".into());
    }
    let mut stack = vec![(coef, 0usize)];
    let mut count = 0;
    let mut bound = f64::INFINITY;
    while let Some((c, depth)) = stack.pop() {
        count += 1;
        if count > MAX_CERT_NODES {
            return Err("retime continuous determinant certificate work exceeded".into());
        }
        if count % 64 == 0 {
            guard::check();
        }
        let lo = c.into_iter().fold(f64::INFINITY, f64::min);
        if lo > required {
            bound = bound.min(lo - uncertainty);
            continue;
        }
        let m01 = (c[0] + c[1]) * 0.5;
        let m12 = (c[1] + c[2]) * 0.5;
        let m = (m01 + m12) * 0.5;
        if c[0] <= required || c[2] <= required || m <= required {
            return Err("retime linear interval folds, degenerates or cannot certify positive continuous determinant".into());
        }
        if depth >= MAX_BERNSTEIN_DEPTH {
            return Err(
                "retime continuous determinant unresolved within bounded Bernstein subdivision"
                    .into(),
            );
        }
        stack.push(([m, m12, c[2]], depth + 1));
        stack.push(([c[0], m01, m], depth + 1));
    }
    if !bound.is_finite() || bound <= 0. {
        return Err("retime continuous determinant lower bound unresolved".into());
    }
    Ok((bound, count))
}
pub(in super::super) struct PairPlan {
    open: Mesh,
    close: Mesh,
    pub topology_work: usize,
    pub bernstein_nodes: usize,
    pub min_certified_determinant: f64,
    pub min_midpoint_determinant: f64,
}
pub(in super::super) fn pair_plan(
    cols: usize,
    rows: usize,
    a: &[P],
    b: &[P],
    w: usize,
    h: usize,
) -> Result<PairPlan, String> {
    let a_mesh = validate_anchor(cols, rows, a, w, h)?;
    let b_mesh = validate_anchor(cols, rows, b, w, h)?;
    let mut nodes = 0usize;
    let mut determinant = f64::INFINITY;
    for (ta, tb) in a_mesh.triangles.iter().zip(&b_mesh.triangles) {
        guard::check();
        if ta.ids != tb.ids {
            return Err("retime endpoint indexed topology mismatch".into());
        }
        let (min, n) = certify_triangle(ta.dst, tb.dst, w.max(h) as f64)?;
        determinant = determinant.min(min);
        nodes = nodes
            .checked_add(n)
            .ok_or("retime determinant certificate work overflow")?;
    }
    // Fixed simple perimeter + strictly positive oriented triangles at
    // every instant certify the whole piecewise-affine disk by degree
    // one. Explicit actual sampled midpoint global pair topology is
    // independently checked too, including non-indexed contacts.
    let mid = a
        .iter()
        .zip(b)
        .map(|(s, t)| [(s[0] + t[0]) * 0.5, (s[1] + t[1]) * 0.5])
        .collect::<Vec<_>>();
    let m = validate_anchor(cols, rows, &mid, w, h)
        .map_err(|e| format!("retime actual midpoint topology: {e}"))?;
    let min_mid = m
        .triangles
        .iter()
        .map(|t| orient(t.dst[0], t.dst[1], t.dst[2]))
        .fold(f64::INFINITY, f64::min);
    let topology_work = a_mesh
        .topology_work()
        .checked_add(b_mesh.topology_work())
        .and_then(|v| v.checked_add(m.topology_work()))
        .and_then(|v| v.checked_add(nodes.saturating_mul(8)))
        .ok_or("retime certified topology work overflow")?;
    let actual = |points: &[P]| Mesh {
        triangles: m
            .triangles
            .iter()
            .map(|q| Tri {
                ids: q.ids,
                src: q.ids.map(|i| points[i]),
                dst: q.dst,
                bounds: q.bounds,
            })
            .collect(),
        boundary: m.boundary.clone(),
        bounds: m.bounds,
        // Endpoint and midpoint topology/certificate are charged once
        // by the returned plan's explicit topology_work.
        topology_work: 0,
    };
    Ok(PairPlan {
        open: actual(a),
        close: actual(b),
        topology_work,
        bernstein_nodes: nodes,
        min_certified_determinant: determinant,
        min_midpoint_determinant: min_mid,
    })
}
pub(in super::super) fn validate_support(v: &[f32], w: usize, h: usize) -> Result<(), String> {
    if w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(v.len()) {
        return Err("retime registered independent source validity raster extent mismatch".into());
    }
    for (i, p) in v.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            guard::check();
        }
        // Fixed full perimeter transports every source sample. This
        // profile requires each to be explicitly reviewed/available;
        // alpha=0 is actual known transparency, not missing support.
        if p != [1., 1., 1., 1.] {
            return Err(format!("retime requires full actual reviewed source validity, canonical opaque RGB=1; missing/invalid sample ({},{})",i%w,i/w));
        }
    }
    Ok(())
}
struct Transport {
    values: Vec<[f64; 4]>,
    work: usize,
    max_seam: f64,
    max_full_error: f64,
    area: f64,
}
fn transport(
    mesh: &Mesh,
    w: usize,
    h: usize,
    tex: &[f32],
    budget: usize,
) -> Result<Transport, String> {
    let RasterAccum {
        canvas,
        acc,
        diff,
        cap,
        mut work,
    } = raster_accumulate(mesh, w, h, tex, w, h, budget, 32)?;
    if canvas != [0, 0, w, h] {
        return Err("retime midpoint transport must cover entire reviewed raster".into());
    }
    let n = w * h;
    let mut values = Vec::new();
    values.try_reserve_exact(n).map_err(|e| e.to_string())?;
    let mut ms = 0f64;
    let mut mf = 0f64;
    let mut total = Sum::default();
    for y in 0..h {
        guard::check();
        let mut independent = Sum::default();
        for x in 0..w {
            spend(&mut work, 1)?;
            let i = y * w + x;
            independent.add(diff[i].get());
            let cov = independent.get();
            let a = acc[i].area.get();
            let seam = (cov - a).abs();
            let fe = (cov - 1.).abs().max((a - 1.).abs());
            ms = ms.max(seam);
            mf = mf.max(fe);
            if !a.is_finite()
                || !cov.is_finite()
                || a <= 0.
                || seam > AREA_CLOSURE
                || fe > AREA_CLOSURE
            {
                return Err(format!("retime two-endpoint independent full coverage/seam disagreement at ({x},{y}): {a} vs {cov}"));
            }
            total.add(a);
            // Whole-raster independent support is exactly one. Normalize
            // the admitted tiny numerical area residual, not an actual
            // coverage hole; f64 associated channels are retained.
            let mut scale = 1. / a;
            let alpha = acc[i].alpha.get() * scale;
            if !alpha.is_finite() || alpha < 0. || alpha > 1. + AREA_CLOSURE {
                return Err("retime transported associated alpha outside physical coverage".into());
            }
            if alpha > 1. {
                scale /= alpha;
            }
            let p = [
                acc[i].rgb[0].get() * scale,
                acc[i].rgb[1].get() * scale,
                acc[i].rgb[2].get() * scale,
                alpha.min(1.),
            ];
            if p.iter().any(|x| !x.is_finite()) || (p[3] == 0. && p[..3].iter().any(|x| *x != 0.)) {
                return Err(
                    "retime transported f64 associated picture nonfinite or zero-alpha emission"
                        .into(),
                );
            }
            values.push(p);
        }
    }
    Ok(Transport {
        values,
        work: cap - work,
        max_seam: ms,
        max_full_error: mf,
        area: total.get(),
    })
}
#[derive(Debug)]
pub(in super::super) struct Metrics {
    pub open_work: usize,
    pub close_work: usize,
    pub blend_work: usize,
    pub max_seam: f64,
    pub max_full_coverage_error: f64,
    pub open_integrated_area: f64,
    pub close_integrated_area: f64,
    pub max_rgb_disagreement: f64,
    pub max_alpha_disagreement: f64,
    pub max_rgb_gate_fraction: f64,
    pub zero_alpha_pixels: usize,
}
pub(in super::super) fn render_pair(
    plan: &PairPlan,
    w: usize,
    h: usize,
    open: &[f32],
    close: &[f32],
    gates: Gates,
    budget: usize,
) -> Result<(Vec<f32>, Metrics), String> {
    gates.validate()?;
    let a = transport(&plan.open, w, h, open, budget)?;
    let remaining = budget
        .checked_sub(a.work)
        .ok_or("retime total pair work exceeded")?;
    let b = transport(&plan.close, w, h, close, remaining)?;
    let n = w * h;
    let used = a
        .work
        .checked_add(b.work)
        .and_then(|x| x.checked_add(n))
        .ok_or("retime midpoint work overflow")?;
    if used > budget {
        return Err("retime aggregate midpoint analytic work exceeded".into());
    }
    resource_limits::reserve(
        n.checked_mul(16)
            .ok_or("retime midpoint straight result bytes overflow")?,
    )?;
    let mut out = Vec::new();
    out.try_reserve_exact(n * 4).map_err(|e| e.to_string())?;
    let mut mr = 0f64;
    let mut ma = 0f64;
    let mut frac = 0f64;
    let mut zero = 0;
    for (i, (p, q)) in a.values.iter().zip(&b.values).enumerate() {
        if i % 65536 == 0 {
            guard::check();
        }
        let da = (p[3] - q[3]).abs();
        ma = ma.max(da);
        if da > gates.absolute_alpha {
            return Err(format!(
                "retime actual transported endpoint alpha disagreement at ({},{}): {da}",
                i % w,
                i / w
            ));
        }
        for c in 0..3 {
            let d = (p[c] - q[c]).abs();
            let bound = gates.absolute_rgb + gates.relative_rgb * p[c].abs().max(q[c].abs());
            mr = mr.max(d);
            frac = frac.max(d / bound);
            if !d.is_finite() || d > bound {
                return Err(format!("retime actual transported endpoint associated RGB disagreement at ({},{}) channel {c}: {d} exceeds {bound}",i%w,i/w));
            }
        }
        // Exact half-time associated linear model. No f32 intermediate
        // transport image, straight-alpha crossfade, or guessed endpoint.
        let v = std::array::from_fn::<_, 4, _>(|c| 0.5 * (p[c] + q[c]));
        if v[3] == 0. {
            if v[..3].iter().any(|x| *x != 0.) {
                return Err("retime zero-alpha midpoint emission unresolved".into());
            }
            out.extend([0.; 4]);
            zero += 1;
            continue;
        }
        let alpha = v[3] as f32;
        let rgb: [f32; 3] = std::array::from_fn(|c| (v[c] / v[3]) as f32);
        if alpha <= 0. || alpha > 1. || !alpha.is_finite() || rgb.iter().any(|v| !v.is_finite()) {
            return Err("retime midpoint associated model not representable by physical straight FLOAT32 RGBA".into());
        }
        out.extend([rgb[0], rgb[1], rgb[2], alpha]);
    }
    Ok((
        out,
        Metrics {
            open_work: a.work,
            close_work: b.work,
            blend_work: n,
            max_seam: a.max_seam.max(b.max_seam),
            max_full_coverage_error: a.max_full_error.max(b.max_full_error),
            open_integrated_area: a.area,
            close_integrated_area: b.area,
            max_rgb_disagreement: mr,
            max_alpha_disagreement: ma,
            max_rgb_gate_fraction: frac,
            zero_alpha_pixels: zero,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    const G: Gates = Gates {
        absolute_rgb: 1e-5,
        relative_rgb: 0.,
        absolute_alpha: 1e-5,
    };
    fn grid() -> [P; 9] {
        [
            [0., 0.],
            [4., 0.],
            [8., 0.],
            [0., 4.],
            [4., 4.],
            [8., 4.],
            [0., 8.],
            [4., 8.],
            [8., 8.],
        ]
    }
    #[test]
    fn continuous_fold_between_valid_endpoint_and_midpoint_orientations_refused() {
        let a = [[0., 0.], [-0.2, 0.], [0., -0.3]];
        let b = [[0., 0.], [0.8, 0.], [0., 0.7]];
        let m: [P; 3] = std::array::from_fn(|i| std::array::from_fn(|j| (a[i][j] + b[i][j]) * 0.5));
        assert!(
            orient(a[0], a[1], a[2]) > 0.
                && orient(b[0], b[1], b[2]) > 0.
                && orient(m[0], m[1], m[2]) > 0.
        );
        assert!(certify_triangle(a, b, 1.)
            .unwrap_err()
            .contains("continuous determinant"));
        let a = [[0., 0.], [1., 0.], [0., 1.]];
        let b = [[0., 0.], [1., 0.3], [-0.2, 1.]];
        let (lower, n) = certify_triangle(a, b, 2.).unwrap();
        assert!(lower > 0. && n > 0);
    }
    #[test]
    fn full_actual_two_endpoint_area_transport_signed_hdr_and_physical_alpha() {
        let a = grid();
        let mut b = a;
        b[4] = [5., 3.5];
        let plan = pair_plan(3, 3, &a, &b, 8, 8).unwrap();
        let p = vec![[2., -1., 8., 0.5]; 64].into_flattened();
        let (out, m) = render_pair(&plan, 8, 8, &p, &p, G, MAX_WORK).unwrap();
        assert_eq!(out, p);
        assert_eq!(m.max_rgb_disagreement, 0.);
        assert_eq!(m.max_alpha_disagreement, 0.);
        assert!(
            m.max_seam < 1e-12
                && m.max_full_coverage_error < 1e-12
                && plan.min_certified_determinant > 0.
        );
        let p = vec![[-99., 8., -0., 0.]; 64].into_flattened();
        let (out, m) = render_pair(&plan, 8, 8, &p, &p, G, MAX_WORK).unwrap();
        assert!(out.iter().all(|x| x.to_bits() == 0));
        assert_eq!(m.zero_alpha_pixels, 64);
    }
    #[test]
    fn actual_photometric_and_alpha_disagreement_are_refused_independently() {
        let p = pair_plan(3, 3, &grid(), &grid(), 8, 8).unwrap();
        let a = vec![[1., -2., 8., 0.5]; 64].into_flattened();
        let b = vec![[1.1, -2., 8., 0.5]; 64].into_flattened();
        assert!(render_pair(&p, 8, 8, &a, &b, G, MAX_WORK)
            .unwrap_err()
            .contains("associated RGB disagreement"));
        let b = vec![[1., -2., 8., 0.6]; 64].into_flattened();
        assert!(render_pair(&p, 8, 8, &a, &b, G, MAX_WORK)
            .unwrap_err()
            .contains("alpha disagreement"));
        assert!(Gates {
            relative_rgb: 0.1,
            ..G
        }
        .validate()
        .is_err());
        assert!(render_pair(&p, 8, 8, &a, &a, G, 1).is_err());
    }
    #[test]
    fn fixed_outer_perimeter_and_explicit_complete_source_support() {
        let a = grid();
        let mut b = a;
        b[1] = [4., 0.1];
        assert!(pair_plan(3, 3, &a, &b, 8, 8)
            .err()
            .unwrap()
            .contains("fixed exact regular outer perimeter"));
        b = a;
        b[4] = [0., 4.];
        assert!(pair_plan(3, 3, &a, &b, 8, 8).is_err());
        let mut v = vec![1.; 4 * 64];
        assert!(validate_support(&v, 8, 8).is_ok());
        v[4] = 0.;
        assert!(validate_support(&v, 8, 8)
            .unwrap_err()
            .contains("missing/invalid"));
    }
}
