//! Continuous normalized box exposure of a rigid *translation* of the
//! already admitted open-shutter piecewise-affine mesh. The reviewed
//! texture is held throughout this exposure. Pixel entry/exit times are
//! affine in open destination coordinates. Their min/max envelope yields
//! exact disjoint polygons with nonnegative affine time duration; multiply
//! by each nonnegative bilinear UV basis and integrate its cubic
//! polynomial by positive triangle moments. No shutter taps or averaged
//! color × independently averaged coverage.
use super::*;

const MIN_NONZERO_DISPLACEMENT: f64 = 1. / 4096.;
const TIME_ROUNDOFF: f64 = 2e-8;
#[derive(Clone, Copy)]
enum Bound {
    Constant(f64),
    Axis { axis: usize, edge: f64, shift: f64 },
}
impl Bound {
    fn at(self, p: P) -> f64 {
        match self {
            Self::Constant(x) => x,
            Self::Axis { axis, edge, shift } => (edge - p[axis]) / shift,
        }
    }
}
fn swept(b: [f64; 4], d: P) -> [f64; 4] {
    [
        b[0] + d[0].min(0.),
        b[1] + d[1].min(0.),
        b[2] + d[0].max(0.),
        b[3] + d[1].max(0.),
    ]
}
pub(in super::super) fn validate_motion(
    mesh: &Mesh,
    d: P,
    w: usize,
    h: usize,
) -> Result<(), String> {
    let extent = 16. * w.max(h) as f64;
    if d.iter().any(|v| {
        !v.is_finite() || v.abs() > extent || (*v != 0. && v.abs() < MIN_NONZERO_DISPLACEMENT)
    }) || swept(mesh.bounds, d)
        .iter()
        .any(|v| !v.is_finite() || v.abs() > extent)
    {
        return Err("mesh shutter requires zero or bounded displacement components of at least 1/4096 pixel, within finite swept raster extent".into());
    }
    Ok(())
}
fn poly_area(p: &Poly) -> Result<f64, String> {
    if p.n < 3 {
        return Ok(0.);
    }
    let mut a = Sum::default();
    for j in 1..p.n - 1 {
        a.add(orient(p.v[0].p, p.v[j].p, p.v[j + 1].p) * 0.5);
    }
    let z = a.get();
    if !z.is_finite() || z < -2e-12 {
        return Err("mesh shutter nonpositive or invalid clipped polygon orientation".into());
    }
    Ok(z.max(0.))
}
fn cut(poly: &Poly, f: impl Fn(P) -> f64, work: &mut usize) -> Result<(Poly, Poly), String> {
    spend(work, 2 * poly.n + 1)?;
    if poly.n < 3 {
        return Ok((Poly::new(), Poly::new()));
    }
    let mut distances = [0.; MAX_VERT];
    for (j, d) in distances.iter_mut().enumerate().take(poly.n) {
        *d = f(poly.v[j].p);
        if !d.is_finite() {
            return Err("mesh shutter nonfinite affine clipping predicate".into());
        }
    }
    // A whole polygon on the boundary belongs only to the positive side.
    if distances[..poly.n].iter().all(|x| *x >= 0.) {
        return Ok((*poly, Poly::new()));
    }
    if distances[..poly.n].iter().all(|x| *x <= 0.) {
        return Ok((Poly::new(), *poly));
    }
    let mut yes = Poly::new();
    let mut no = Poly::new();
    for j in 0..poly.n {
        let k = (j + 1) % poly.n;
        let a = poly.v[j];
        let b = poly.v[k];
        let (da, db) = (distances[j], distances[k]);
        if da >= 0. {
            yes.push(a)?;
        }
        if da <= 0. {
            no.push(a)?;
        }
        if (da > 0. && db < 0.) || (da < 0. && db > 0.) {
            let t = da / (da - db);
            if !(0. ..=1.).contains(&t) {
                return Err("mesh shutter unresolved affine polygon intersection".into());
            }
            let v = V {
                p: std::array::from_fn(|i| (b.p[i] - a.p[i]).mul_add(t, a.p[i])),
                uv: std::array::from_fn(|i| (b.uv[i] - a.uv[i]).mul_add(t, a.uv[i])),
            };
            // Exactly shared intersection vertex, including affine UV.
            yes.push(v)?;
            no.push(v)?;
        }
    }
    yes.close()?;
    no.close()?;
    let a = poly_area(poly)?;
    let b = poly_area(&yes)? + poly_area(&no)?;
    if (a - b).abs() > 3e-11 + 2e-10 * a {
        return Err("mesh shutter disjoint geometric partition closure unresolved".into());
    }
    Ok((yes, no))
}
fn envelope(
    poly: Poly,
    current: Bound,
    remaining: &[Bound],
    max: bool,
    work: &mut usize,
    emit: &mut impl FnMut(Poly, Bound, &mut usize) -> Result<(), String>,
) -> Result<(), String> {
    spend(work, 1)?;
    if poly_area(&poly)? == 0. {
        return Ok(());
    }
    if let Some((&other, rest)) = remaining.split_first() {
        let (keep, replace) = cut(
            &poly,
            |p| {
                if max {
                    current.at(p) - other.at(p)
                } else {
                    other.at(p) - current.at(p)
                }
            },
            work,
        )?;
        envelope(keep, current, rest, max, work, emit)?;
        envelope(replace, other, rest, max, work, emit)
    } else {
        emit(poly, current, work)
    }
}
fn moment(a: [f64; 3], b: [f64; 3], c: [f64; 3], area: f64) -> f64 {
    // Dirichlet triangle barycentric moments: coefficients are 1/60
    // (all distinct), 1/30 (two equal), 1/10 (all equal). Expand them as
    // positive sums to avoid signed polynomial coefficient cancellation.
    let sa = a.iter().sum::<f64>();
    let sb = b.iter().sum::<f64>();
    let sc = c.iter().sum::<f64>();
    let dot = |x: [f64; 3], y: [f64; 3]| x.into_iter().zip(y).map(|(x, y)| x * y).sum::<f64>();
    let triple = (0..3).map(|j| a[j] * b[j] * c[j]).sum::<f64>();
    area * (sa * sb * sc + dot(a, b) * sc + dot(a, c) * sb + dot(b, c) * sa + 2. * triple) / 60.
}
fn time_weights(v: [V; 3], duration: [f64; 3], area: f64) -> Result<[f64; 4], String> {
    let u = v.map(|p| p.uv[0]);
    let t = v.map(|p| p.uv[1]);
    if u.iter()
        .chain(t.iter())
        .any(|v| !(-2e-9..=1. + 2e-9).contains(v))
        || duration.iter().any(|v| !(0. ..=1.).contains(v))
    {
        return Err("mesh shutter polynomial basis escaped admitted affine domain".into());
    }
    let u = u.map(|v| v.clamp(0., 1.));
    let t = t.map(|v| v.clamp(0., 1.));
    let c = u.map(|v| 1. - v);
    let d = t.map(|v| 1. - v);
    let weights = [
        moment(c, d, duration, area),
        moment(u, d, duration, area),
        moment(u, t, duration, area),
        moment(c, t, duration, area),
    ];
    // This is integrated *exposure duration*, not geometric open area.
    // The sum of the four basis weights is independently known.
    let mass = area * duration.iter().sum::<f64>() / 3.;
    if mass == 0. {
        return Ok([0.; 4]);
    }
    let sum = weights.iter().sum::<f64>();
    if !sum.is_finite() || sum <= 0. || (sum / mass - 1.).abs() > 3e-12 {
        return Err("mesh shutter cubic weight duration closure unresolved".into());
    }
    Ok(weights.map(|v| v * (mass / sum)))
}
fn pixel(
    poly: Poly,
    x: usize,
    y: usize,
    shift: P,
    tex: [&[f32]; 4],
    acc: &mut Acc,
    work: &mut usize,
) -> Result<(), String> {
    let p = [x as f64, y as f64];
    // Intersect open coordinates with the swept pixel query envelope.
    // A zero displacement component is simply a static spatial cut.
    let poly = poly.rect(
        [
            p[0] - shift[0].max(0.),
            p[1] - shift[1].max(0.),
            p[0] + 1. - shift[0].min(0.),
            p[1] + 1. - shift[1].min(0.),
        ],
        work,
    )?;
    if poly_area(&poly)? == 0. {
        return Ok(());
    }
    let mut starts = [Bound::Constant(0.); 2];
    let mut ends = [Bound::Constant(1.); 2];
    let mut n = 0;
    for i in 0..2 {
        if shift[i] == 0. {
            continue;
        }
        let (lo, hi) = if shift[i] > 0. {
            (p[i], p[i] + 1.)
        } else {
            (p[i] + 1., p[i])
        };
        starts[n] = Bound::Axis {
            axis: i,
            edge: lo,
            shift: shift[i],
        };
        ends[n] = Bound::Axis {
            axis: i,
            edge: hi,
            shift: shift[i],
        };
        n += 1;
    }
    let mut pieces = 0;
    let constant = tex[1..].iter().all(|t| *t == tex[0]);
    envelope(
        poly,
        Bound::Constant(0.),
        &starts[..n],
        true,
        work,
        &mut |poly, enter, work| {
            envelope(
                poly,
                Bound::Constant(1.),
                &ends[..n],
                false,
                work,
                &mut |poly, exit, work| {
                    let (inside, _) = cut(&poly, |p| exit.at(p) - enter.at(p), work)?;
                    if inside.n < 3 {
                        return Ok(());
                    }
                    pieces += 1;
                    if pieces > 16 {
                        return Err("mesh shutter exceeded bounded time dominance pieces".into());
                    }
                    for j in 1..inside.n - 1 {
                        spend(work, if constant { 15 } else { 84 })?;
                        let v = [inside.v[0], inside.v[j], inside.v[j + 1]];
                        let area = orient(v[0].p, v[1].p, v[2].p) * 0.5;
                        if !area.is_finite() || area < -2e-12 {
                            return Err(
                                "mesh shutter clipped temporal fan orientation unresolved".into()
                            );
                        }
                        if area <= 0. {
                            continue;
                        }
                        let mut duration = [0.; 3];
                        for k in 0..3 {
                            let a = enter.at(v[k].p);
                            let b = exit.at(v[k].p);
                            if !(-TIME_ROUNDOFF..=1. + TIME_ROUNDOFF).contains(&a)
                                || !(-TIME_ROUNDOFF..=1. + TIME_ROUNDOFF).contains(&b)
                                || b - a < -TIME_ROUNDOFF
                            {
                                return Err(
                                    "mesh shutter clipped entry/exit interval unresolved".into()
                                );
                            }
                            duration[k] = (b.clamp(0., 1.) - a.clamp(0., 1.)).max(0.);
                        }
                        if constant {
                            acc.add(area * duration.iter().sum::<f64>() / 3., tex[0]);
                        } else {
                            let q = time_weights(v, duration, area)?;
                            for i in 0..4 {
                                acc.add(q[i], tex[i]);
                            }
                        }
                    }
                    Ok(())
                },
            )
        },
    )
}

// Independent moving EXTERIOR boundary audit. Parameterize each directed
// edge by s∈[0,1], normalized exposure by t∈[0,1]. x(s,t), y(s,t)
// are affine; dy=(b_y-a_y) ds at fixed t. In the unit (s,t) square
// clip by the current pixel row's swept y-band and integrate
// clamp(x(s,t)-pixel_x,0,1) exactly over the remaining polygon times
// directed edge dy. This is Green's theorem integrated continuously
// across exposure, entirely independent of patch time envelope/UVs.
fn sweep_boundary(
    mesh: &Mesh,
    shift: P,
    canvas: [usize; 4],
    diff: &mut [Sum],
    work: &mut usize,
) -> Result<(), String> {
    let [x0, y0, x1, y1] = canvas;
    let rw = x1 - x0;
    if rw == 0 || y1 == y0 {
        return Ok(());
    }
    let mut square = Poly::new();
    for p in [[0., 0.], [1., 0.], [1., 1.], [0., 1.]] {
        square.push(V { p, uv: [0.; 2] })?;
    }
    for i in 0..mesh.boundary.len() {
        let a = mesh.boundary[i];
        let b = mesh.boundary[(i + 1) % mesh.boundary.len()];
        let e = sub(b, a);
        if e[1] == 0. {
            continue;
        }
        let ys = a[1].min(b[1]) + shift[1].min(0.);
        let yh = a[1].max(b[1]) + shift[1].max(0.);
        let yl = ys.floor().clamp(y0 as f64, y1 as f64) as usize;
        let yh = yh.ceil().clamp(y0 as f64, y1 as f64) as usize;
        for y in yl..yh {
            guard::check();
            let fy = |p: P| e[1].mul_add(p[0], shift[1] * p[1]) + a[1] - y as f64;
            let (low, _) = cut(&square, fy, work)?;
            let (row, _) = cut(&low, |p| 1. - fy(p), work)?;
            let area = poly_area(&row)?;
            if area == 0. {
                continue;
            }
            let xv = |p: P| e[0].mul_add(p[0], shift[0] * p[1]) + a[0];
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for v in &row.v[..row.n] {
                let x = xv(v.p);
                min = min.min(x);
                max = max.max(x);
            }
            let xl = min.floor().clamp(x0 as f64, x1 as f64) as usize;
            let xh = max.ceil().clamp(x0 as f64, x1 as f64) as usize;
            let dest = &mut diff[(y - y0) * rw..(y - y0 + 1) * rw];
            range_add(dest, 0, xl - x0, e[1] * area);
            for x in xl..xh {
                spend(work, 2)?;
                let (positive, _) = cut(&row, |p| xv(p) - x as f64, work)?;
                let (plateau, ramp) = cut(&positive, |p| xv(p) - (x as f64 + 1.), work)?;
                let mut mass = Sum::default();
                mass.add(poly_area(&plateau)?);
                for j in 1..ramp.n.saturating_sub(1) {
                    spend(work, 5)?;
                    let v = [ramp.v[0], ramp.v[j], ramp.v[j + 1]];
                    let a = orient(v[0].p, v[1].p, v[2].p) * 0.5;
                    if a < -2e-12 {
                        return Err("mesh shutter boundary ramp fan orientation unresolved".into());
                    }
                    if a <= 0. {
                        continue;
                    }
                    let t = v.map(|p| xv(p.p) - x as f64);
                    if t.iter()
                        .any(|v| !(-TIME_ROUNDOFF..=1. + TIME_ROUNDOFF).contains(v))
                    {
                        return Err("mesh shutter boundary ramp clipping unresolved".into());
                    }
                    mass.add(a * t.map(|v| v.clamp(0., 1.)).iter().sum::<f64>() / 3.);
                }
                let z = mass.get();
                if !z.is_finite() || z < 0. || z > area + 2e-10 {
                    return Err(
                        "mesh shutter independent boundary integral outside unit domain".into(),
                    );
                }
                range_add(dest, x - x0, x - x0 + 1, e[1] * z);
            }
        }
    }
    Ok(())
}
pub(in super::super) fn raster_shutter(
    mesh: &Mesh,
    d: P,
    tw: usize,
    th: usize,
    tex: &[f32],
    w: usize,
    h: usize,
    budget: usize,
) -> Result<ResultFrame, String> {
    validate_motion(mesh, d, w, h)?;
    // Explicit zero movement is exactly the existing W31 static operation,
    // including arithmetic order and output words, not a new approximation.
    if d == [0., 0.] {
        return raster(mesh, tw, th, tex, w, h, budget);
    }
    if tw
        .checked_mul(th)
        .filter(|n| *n > 0 && *n <= MAX_TEXTURE)
        .and_then(|n| n.checked_mul(4))
        != Some(tex.len())
        || tex
            .chunks_exact(4)
            .any(|p| p.iter().any(|x| !x.is_finite()) || !(0. ..=1.).contains(&p[3]))
    {
        return Err(
            "mesh shutter requires bounded finite straight FLOAT32 RGBA with physical alpha".into(),
        );
    }
    let canvas = canvas_box(swept(mesh.bounds, d), w, h);
    let [x0, y0, x1, y1] = canvas;
    let rw = x1 - x0;
    let n = rw
        .checked_mul(y1 - y0)
        .ok_or("mesh shutter workspace overflow")?;
    let pixels = w
        .checked_mul(h)
        .filter(|v| {
            *v > 0 && *v <= MAX_CANVAS && *v as u64 <= resource_limits::current().max_pixels
        })
        .ok_or("mesh shutter output raster exceeds budget")?;
    resource_limits::reserve(
        n.checked_mul(std::mem::size_of::<Acc>() + std::mem::size_of::<Sum>())
            .and_then(|v| v.checked_add(pixels * 16))
            .ok_or("mesh shutter workspace byte overflow")?,
    )?;
    let mut a = Vec::new();
    a.try_reserve_exact(n).map_err(|e| e.to_string())?;
    a.resize(n, Acc::default());
    let mut diff = Vec::new();
    diff.try_reserve_exact(n).map_err(|e| e.to_string())?;
    diff.resize(n, Sum::default());
    let cap = budget.min(MAX_WORK);
    let mut work = cap;
    spend(&mut work, mesh.topology_work)?;
    spend(&mut work, pixels + tw * th)?;
    for tri in &mesh.triangles {
        guard::check();
        let b = bounds(&tri.src);
        let (sl, sh) = patch_range(tw, b[0], b[2]);
        let (tl, thigh) = patch_range(th, b[1], b[3]);
        spend(&mut work, (sh - sl) * (thigh - tl))?;
        let mut sp = Poly::new();
        for &p in &tri.src {
            sp.push(V { p, uv: [0.; 2] })?;
        }
        for j in tl..thigh {
            guard::check();
            for i in sl..sh {
                let uv = [axis(tw, i), axis(th, j), axis(tw, i + 1), axis(th, j + 1)];
                let source = sp.rect(uv, &mut work)?;
                if source.n < 3 {
                    continue;
                }
                let q = map_patch(tri, &source, uv)?;
                if q.n < 3 {
                    continue;
                }
                // Candidate bounds are only the actual swept reconstruction
                // patch; time-envelope clipping further removes the corners.
                let [xl, yl, xh, yh] = canvas_box(swept(q.b(), d), w, h);
                // Barycentric mapping may overshoot an exactly integral boundary
                // by an ulp. The actual polygon is contained by the exterior
                // bounds: never index outside its allocated accumulator window.
                let (xl, yl, xh, yh) = (
                    xl.clamp(x0, x1),
                    yl.clamp(y0, y1),
                    xh.clamp(x0, x1),
                    yh.clamp(y0, y1),
                );

                spend(&mut work, (xh - xl) * (yh - yl))?;
                let [u0, u1] = samples(tw, i);
                let [v0, v1] = samples(th, j);
                let ids = [v0 * tw + u0, v0 * tw + u1, v1 * tw + u1, v1 * tw + u0];
                let tex = ids.map(|k| &tex[4 * k..4 * k + 4]);
                for y in yl..yh {
                    guard::check();
                    for x in xl..xh {
                        pixel(q, x, y, d, tex, &mut a[(y - y0) * rw + x - x0], &mut work)?;
                    }
                }
            }
        }
    }
    sweep_boundary(mesh, d, canvas, &mut diff, &mut work)?;
    let mut out = Vec::new();
    out.try_reserve_exact(pixels * 4)
        .map_err(|e| e.to_string())?;
    out.resize(pixels * 4, 0.);
    let mut max_closure: f64 = 0.;
    let mut total = Sum::default();
    let mut partial = 0;
    let mut full = 0;
    for y in y0..y1 {
        guard::check();
        let mut independent = Sum::default();
        for x in x0..x1 {
            spend(&mut work, 1)?;
            let i = (y - y0) * rw + x - x0;
            independent.add(diff[i].get());
            let cov = independent.get();
            let area = a[i].area.get();
            let err = (cov - area).abs();
            max_closure = max_closure.max(err);
            if !cov.is_finite()
                || !area.is_finite()
                || cov < -AREA_CLOSURE
                || cov > 1. + AREA_CLOSURE
                || area < 0.
                || area > 1. + AREA_CLOSURE
                || err > AREA_CLOSURE
            {
                return Err(format!("mesh shutter independent swept seam/coverage disagreement at ({x},{y}): {area} vs {cov}"));
            }
            total.add(area);
            if area == 0. {
                continue;
            }
            if (area - 1.).abs() <= AREA_CLOSURE {
                full += 1;
            } else {
                partial += 1;
            }
            let scale = area.min(1.) / area;
            let alpha = a[i].alpha.get() * scale;
            if !alpha.is_finite() || alpha < 0. || alpha > area.min(1.) + AREA_CLOSURE {
                return Err("mesh shutter integrated alpha exceeds physical swept coverage".into());
            }
            let k = 4 * (y * w + x);
            let aa = alpha.clamp(0., 1.) as f32;
            for j in 0..3 {
                let c = (a[i].rgb[j].get() * scale) as f32;
                if !c.is_finite() || (aa == 0. && c != 0.) || (aa > 0. && !(c / aa).is_finite()) {
                    return Err("mesh shutter associated FLOAT32 output cannot be represented by ordinary verified straight RGBA".into());
                }
                out[k + j] = if aa == 0. { 0. } else { c };
            }
            out[k + 3] = aa;
        }
    }
    Ok(ResultFrame {
        associated: out,
        work: cap - work,
        max_closure,
        visible_area: total.get(),
        partial,
        full,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn grid(c: usize, r: usize, x: f64, y: f64, w: f64, h: f64) -> Vec<P> {
        (0..r)
            .flat_map(|j| {
                (0..c).map(move |i| {
                    [
                        x + i as f64 * w / (c - 1) as f64,
                        y + j as f64 * h / (r - 1) as f64,
                    ]
                })
            })
            .collect()
    }
    #[test]
    fn diagonal_unit_square_continuous_exposure_closed_form_and_zero_motion() {
        let m = validate(2, 2, &grid(2, 2, 0., 0., 1., 1.), 1, 1, 2, 2).unwrap();
        let rgb = [2., -3., 0.5, 0.75];
        let a = raster_shutter(&m, [1., 1.], 1, 1, &rgb, 2, 2, MAX_WORK).unwrap();
        let e = [1. / 3., 1. / 6., 1. / 6., 1. / 3.];
        for i in 0..4 {
            let alpha = e[i] * 0.75;
            assert!((f64::from(a.associated[4 * i + 3]) - alpha).abs() < 1e-7);
            assert!((f64::from(a.associated[4 * i]) - 2. * alpha).abs() < 1e-7);
            assert!((f64::from(a.associated[4 * i + 1]) + 3. * alpha).abs() < 1e-7);
        }
        assert!((a.visible_area - 1.).abs() < 1e-13 && a.max_closure < 1e-13);
        let reversed = validate(2, 2, &grid(2, 2, 1., 1., 1., 1.), 1, 1, 2, 2).unwrap();
        assert_eq!(
            raster_shutter(&reversed, [-1., -1.], 1, 1, &rgb, 2, 2, MAX_WORK)
                .unwrap()
                .associated,
            a.associated
        );
        let old = raster(&m, 1, 1, &rgb, 2, 2, MAX_WORK).unwrap();
        assert_eq!(
            raster_shutter(&m, [0., 0.], 1, 1, &rgb, 2, 2, MAX_WORK)
                .unwrap()
                .associated,
            old.associated
        );
        assert!(validate_motion(&m, [1e-10, 0.], 2, 2).is_err());
        assert!(validate_motion(&m, [f64::NAN, 0.], 2, 2).is_err());
        assert!(raster_shutter(&m, [1., 1.], 1, 1, &rgb, 2, 2, 10).is_err());
    }
    // Independent 1D exact integral of linear source-center tents over
    // one time-shifted pixel: direct trapezoids of the tent breakpoints.
    fn tent(n: usize, lo: f64, hi: f64) -> Vec<f64> {
        let lo = lo.max(0.);
        let hi = hi.min(n as f64);
        let mut out = vec![0.; n];
        if hi <= lo {
            return out;
        }
        let mut cuts = vec![lo, hi];
        for i in 0..n {
            let a = i as f64 + 0.5;
            if lo < a && a < hi {
                cuts.push(a);
            }
        }
        cuts.sort_by(f64::total_cmp);
        for seg in cuts.windows(2) {
            for &x in seg {
                let z = (x - 0.5).clamp(0., (n - 1) as f64);
                let i = z.floor() as usize;
                let r = z - i as f64;
                out[i] += (seg[1] - seg[0]) * 0.5 * (1. - r);
                out[(i + 1).min(n - 1)] += (seg[1] - seg[0]) * 0.5 * r;
            }
        }
        out
    }
    fn breaks(n: usize, pixel: f64, origin: f64, extent: f64, shift: f64, cuts: &mut Vec<f64>) {
        if shift == 0. {
            return;
        }
        for x in [pixel, pixel + 1.] {
            for b in (0..n).map(|i| (i as f64 + 0.5) / n as f64).chain([0., 1.]) {
                let t = (x - origin - extent * b) / shift;
                if 0. < t && t < 1. {
                    cuts.push(t);
                }
            }
        }
    }
    #[test]
    fn exact_mixed_signed_hdr_and_partial_alpha_temporal_tensor_oracle() {
        let (tw, th, w, h) = (6, 3, 10, 8);
        let (ox, oy, sx, sy) = (-0.41, 0.35, 7.2, 5.4);
        let tex = (0..tw * th)
            .flat_map(|i| {
                [
                    i as f32 * 1.1 - 1.5,
                    if i % 2 == 0 { 12. } else { -7. },
                    (i % 7) as f32 * 0.9,
                    (i % 5) as f32 * 0.25,
                ]
            })
            .collect::<Vec<_>>();
        let p = grid(4, 3, ox, oy, sx, sy);
        let m = validate(4, 3, &p, tw, th, w, h).unwrap();
        let mut count = 0;
        let mut worst: f64 = 0.;
        for d in [
            [1.6, 0.],
            [-1.25, 2.9],
            [0., -2.],
            [-1.3, -0.9],
            [0.003, 0.004],
        ] {
            let a = raster_shutter(&m, d, tw, th, &tex, w, h, MAX_WORK).unwrap();
            assert!(a.max_closure < 2e-10);
            for y in 0..h {
                for x in 0..w {
                    let mut cuts = vec![0., 1.];
                    breaks(tw, x as f64, ox, sx, d[0], &mut cuts);
                    breaks(th, y as f64, oy, sy, d[1], &mut cuts);
                    cuts.sort_by(f64::total_cmp);
                    let mut exp = [0.; 4];
                    // As a function of time, each separable integrated tent
                    // is piecewise quadratic. On the union of exact crossing
                    // times their product is degree≤4; independent positive
                    // Gauss3 integrates the two-variable texture exactly.
                    for seg in cuts.windows(2) {
                        for (z, wt) in [
                            (0.1127016653792583, 5. / 18.),
                            (0.5, 4. / 9.),
                            (0.8872983346207417, 5. / 18.),
                        ] {
                            let t = seg[0] + z * (seg[1] - seg[0]);
                            let wx = tent(
                                tw,
                                (x as f64 - ox - d[0] * t) * tw as f64 / sx,
                                (x as f64 + 1. - ox - d[0] * t) * tw as f64 / sx,
                            );
                            let wy = tent(
                                th,
                                (y as f64 - oy - d[1] * t) * th as f64 / sy,
                                (y as f64 + 1. - oy - d[1] * t) * th as f64 / sy,
                            );
                            for j in 0..th {
                                for i in 0..tw {
                                    let weight = (seg[1] - seg[0]) * wt * wx[i] * wy[j] * sx * sy
                                        / (tw * th) as f64;
                                    let src = &tex[4 * (j * tw + i)..][..4];
                                    let a = weight * f64::from(src[3]);
                                    exp[3] += a;
                                    for k in 0..3 {
                                        exp[k] += a * f64::from(src[k]);
                                    }
                                }
                            }
                        }
                    }
                    for k in 0..4 {
                        worst = worst.max(
                            (a.associated[4 * (y * w + x) + k] as f64 - exp[k] as f32 as f64).abs(),
                        );
                        count += 1;
                    }
                }
            }
        }
        eprintln!("continuous shutter independent temporal tensor {count} full words max {worst}");
        assert!(worst < 2e-6);
    }
}
