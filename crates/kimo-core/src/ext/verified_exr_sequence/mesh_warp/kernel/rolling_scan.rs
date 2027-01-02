//! Exact area reconstruction over calibrated monotone rolling scan strips.
//! Between actual raster line-center knots and the two raster boundaries,
//! the declared map is piecewise affine. No optical-flow, temporal taps,
//! guessed camera trajectory, hidden-scene fill or within-line deblur.
use super::*;

pub(in super::super) const MAX_ROLLING_PIXELS: usize = 4_194_304;
pub(in super::super) const MAX_ROLLING_WORK: usize = 360_000_000;
const MAX_RATIO: u64 = 100_000_000;
const MIN_SCALE: f64 = 1. / 16.;
const MAX_SCALE: f64 = 16.;
const MAX_SHEAR: f64 = 16.;
const MAX_ROUNDTRIP: f64 = 2e-8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Scan {
    TopToBottom,
    BottomToTop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Operation {
    Rectify,
    Matchback,
}
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Ratio {
    pub num: u64,
    pub den: u64,
}
fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let n = a % b;
        a = b;
        b = n;
    }
    a
}
impl Ratio {
    fn valid(self) -> bool {
        self.den > 0
            && self.num <= MAX_RATIO
            && self.den <= MAX_RATIO
            && gcd(self.num, self.den) == 1
    }
}
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Timing {
    readout: Ratio,
    reference: Ratio,
    scan: Scan,
}
impl Timing {
    pub(in super::super) fn new(
        rate_num: i64,
        rate_den: i64,
        readout: Ratio,
        reference: Ratio,
        scan: Scan,
    ) -> Result<Self, String> {
        if rate_num <= 0
            || rate_den <= 0
            || !readout.valid()
            || readout.num == 0
            || !reference.valid()
            || reference.num > reference.den
            || (readout.num as u128) * (rate_num as u128)
                > (readout.den as u128) * (rate_den as u128)
        {
            return Err("rolling scan requires reduced exact rational positive readout no longer than one frame and reference fraction in [0,1]".into());
        }
        Ok(Self {
            readout,
            reference,
            scan,
        })
    }
    fn seconds(self, y2: usize, h: usize) -> f64 {
        let den = 2 * h;
        let t = match self.scan {
            Scan::TopToBottom => y2,
            Scan::BottomToTop => den - y2,
        };
        let n = (t as i128 * self.reference.den as i128 - den as i128 * self.reference.num as i128)
            * self.readout.num as i128;
        let d = den as i128 * self.reference.den as i128 * self.readout.den as i128;
        n as f64 / d as f64
    }
    fn signed_seconds_per_pixel(self, h: usize) -> f64 {
        let sign = if self.scan == Scan::TopToBottom {
            1.
        } else {
            -1.
        };
        sign * self.readout.num as f64 / self.readout.den as f64 / h as f64
    }
}
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Motion {
    pub velocity: P,
    pub acceleration: P,
}
impl Motion {
    fn displacement(self, t: f64) -> P {
        std::array::from_fn(|j| (0.5 * self.acceleration[j] * t + self.velocity[j]) * t)
    }
}
#[derive(Clone, Copy, Debug)]
struct Strip {
    source: P,
    destination: P,
    shift: P,
}
impl Strip {
    fn eval(self, y: f64) -> P {
        if y == self.source[0] {
            return [self.destination[0], self.shift[0]];
        }
        if y == self.source[1] {
            return [self.destination[1], self.shift[1]];
        }
        let u = (y - self.source[0]) / (self.source[1] - self.source[0]);
        [
            (self.destination[1] - self.destination[0]).mul_add(u, self.destination[0]),
            (self.shift[1] - self.shift[0]).mul_add(u, self.shift[0]),
        ]
    }
    fn inverse(self) -> Self {
        Self {
            source: self.destination,
            destination: self.source,
            shift: self.shift.map(|v| -v),
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Landmark {
    pub observed_row_y: f64,
    pub relative_time_seconds: f64,
    pub ideal_row_y: f64,
    pub ideal_x_offset: f64,
}
pub(in super::super) struct Plan {
    strips: Vec<Strip>,
    outline: Mesh,
    pub knots: usize,
    pub max_inverse_roundtrip_error_px: f64,
    pub min_vertical_scale: f64,
    pub max_vertical_scale: f64,
    pub max_horizontal_shear: f64,
    pub landmarks: Vec<Landmark>,
}
impl Plan {
    pub(in super::super) fn strip_count(&self) -> usize {
        self.strips.len()
    }
    pub(in super::super) fn topology_work(&self) -> usize {
        self.outline.topology_work
    }
}
pub(in super::super) fn plan(
    w: usize,
    h: usize,
    timing: Timing,
    motion: Motion,
    op: Operation,
) -> Result<Plan, String> {
    if w == 0
        || h == 0
        || w > 4096
        || h > 4096
        || w.checked_mul(h).is_none_or(|n| {
            n > MAX_ROLLING_PIXELS || n as u64 > resource_limits::current().max_pixels
        })
    {
        return Err("rolling scan exceeds bounded exact source/output raster".into());
    }
    if motion
        .velocity
        .iter()
        .chain(&motion.acceleration)
        .any(|v| !v.is_finite() || v.abs() > 1e8)
    {
        return Err(
            "rolling scan motion requires bounded finite authored pixel velocity and acceleration"
                .into(),
        );
    }
    // The continuous quadratic trajectory is monotonic over the entire
    // interval too: its derivative is affine in row-time, so checking both
    // endpoints suffices. The actual reconstruction below uses only the
    // declared piecewise-affine sample-center knots, not sub-line exposure.
    let dt_dy = timing.signed_seconds_per_pixel(h);
    for y2 in [0, 2 * h] {
        let t = timing.seconds(y2, h);
        let scale = 1. - (motion.velocity[1] + motion.acceleration[1] * t) * dt_dy;
        let shear = -(motion.velocity[0] + motion.acceleration[0] * t) * dt_dy;
        if !(MIN_SCALE..=MAX_SCALE).contains(&scale)
            || !shear.is_finite()
            || shear.abs() > MAX_SHEAR
        {
            return Err("rolling scan projected trajectory folds or exceeds bounded continuous scan derivative".into());
        }
    }
    // Exactly the sample-center reconstruction boundaries, including
    // the edge half-cells. Unique ordered vertical coordinates certify
    // all full-width strips have disjoint interiors in O(height).
    let mut knots = Vec::with_capacity(h + 2);
    let mut landmarks = Vec::new();
    let indices = [0, h / 4, h / 2, 3 * h / 4, h - 1];
    let extent = 16. * w.max(h) as f64;
    for y2 in std::iter::once(0)
        .chain((0..h).map(|j| 2 * j + 1))
        .chain(std::iter::once(2 * h))
    {
        guard::check();
        let y = y2 as f64 * 0.5;
        let dt = timing.seconds(y2, h);
        let delta = motion.displacement(dt);
        let p_y = y - delta[1];
        let shift = -delta[0];
        if [p_y, shift, w as f64 + shift]
            .iter()
            .any(|v| !v.is_finite() || v.abs() > extent)
        {
            return Err(
                "rolling scan authored projected knot outside bounded finite raster extent".into(),
            );
        }
        knots.push((y, p_y, shift));
        if y2 % 2 == 1 && indices.contains(&((y2 - 1) / 2)) {
            landmarks.push(Landmark {
                observed_row_y: y,
                relative_time_seconds: dt,
                ideal_row_y: p_y,
                ideal_x_offset: shift,
            });
        }
    }
    let mut strips = Vec::with_capacity(knots.len() - 1);
    let mut min_scale = f64::INFINITY;
    let mut max_scale = 0f64;
    let mut max_shear = 0f64;
    let mut roundtrip = 0f64;
    for pair in knots.windows(2) {
        guard::check();
        let (q0, p0, x0) = pair[0];
        let (q1, p1, x1) = pair[1];
        let scale = (p1 - p0) / (q1 - q0);
        let shear = (x1 - x0) / (q1 - q0);
        if !(MIN_SCALE..=MAX_SCALE).contains(&scale)
            || !shear.is_finite()
            || shear.abs() > MAX_SHEAR
        {
            return Err("rolling scan nonmonotone or unsupported strip slope".into());
        }
        min_scale = min_scale.min(scale);
        max_scale = max_scale.max(scale);
        max_shear = max_shear.max(shear.abs());
        let f = Strip {
            source: [q0, q1],
            destination: [p0, p1],
            shift: [x0, x1],
        };
        let inv = f.inverse();
        // Check independently evaluated forward/inverse sample endpoints
        // and midpoint before deriving any source-raster clipping.
        for y in [q0, (q0 + q1) * 0.5, q1] {
            let [p, s] = f.eval(y);
            let [back, dx] = inv.eval(p);
            roundtrip = roundtrip.max((back - y).abs()).max((s + dx).abs());
        }
        if op == Operation::Rectify {
            strips.push(f);
        } else {
            // Source now the global raster. Intersect the inverse strip
            // with actual source support, never extrapolate outside it.
            let a = p0.max(0.);
            let b = p1.min(h as f64);
            if b <= a {
                continue;
            }
            let [qa, sa] = inv.eval(a);
            let [qb, sb] = inv.eval(b);
            let clipped = Strip {
                source: [a, b],
                destination: [qa, qb],
                shift: [sa, sb],
            };
            if qa >= qb {
                return Err("rolling scan inverse clipped strip not monotone".into());
            }
            for p in [a, (a + b) * 0.5, b] {
                let [q, dx] = clipped.eval(p);
                let [back, s] = f.eval(q);
                roundtrip = roundtrip.max((back - p).abs()).max((s + dx).abs());
            }
            strips.push(clipped);
        }
    }
    if strips.is_empty() {
        return Err("rolling scan no actual source strip support for requested direction".into());
    }
    if !roundtrip.is_finite() || roundtrip > MAX_ROUNDTRIP {
        return Err("rolling scan forward/inverse strip roundtrip unresolved".into());
    }
    for s in strips.windows(2) {
        if s[0].source[1] != s[1].source[0]
            || s[0].destination[1] != s[1].destination[0]
            || s[0].shift[1] != s[1].shift[0]
        {
            return Err(
                "rolling scan adjacent inverse/forward strips do not share exact boundary".into(),
            );
        }
    }
    let first = strips[0];
    let mut left = vec![[first.shift[0], first.destination[0]]];
    let mut right = vec![[first.shift[0] + w as f64, first.destination[0]]];
    for s in &strips {
        left.push([s.shift[1], s.destination[1]]);
        right.push([s.shift[1] + w as f64, s.destination[1]]);
    }
    // Two monotone chain sides separated by strictly positive raster
    // width plus top/bottom edges. Independent directed Green integral
    // audits actual patch coverage without using strip UV/color.
    let mut boundary = Vec::with_capacity(left.len() + right.len());
    boundary.push(left[0]);
    boundary.extend(right);
    boundary.extend(left[1..].iter().rev().copied());
    let outline = Mesh {
        triangles: Vec::new(),
        bounds: bounds(&boundary),
        boundary,
        topology_work: knots.len() * 32 + strips.len() * 32,
    };
    Ok(Plan {
        strips,
        outline,
        knots: knots.len(),
        max_inverse_roundtrip_error_px: roundtrip,
        min_vertical_scale: min_scale,
        max_vertical_scale: max_scale,
        max_horizontal_shear: max_shear,
        landmarks,
    })
}
pub(in super::super) fn raster_rolling(
    plan: &Plan,
    w: usize,
    h: usize,
    tex: &[f32],
    require_full: bool,
    budget: usize,
) -> Result<ResultFrame, String> {
    if w.checked_mul(h)
        .filter(|n| {
            *n > 0 && *n <= MAX_ROLLING_PIXELS && *n as u64 <= resource_limits::current().max_pixels
        })
        .and_then(|n| n.checked_mul(4))
        != Some(tex.len())
    {
        return Err("rolling scan bounded source/output raster mismatch".into());
    }
    if tex
        .chunks_exact(4)
        .any(|p| p.iter().any(|v| !v.is_finite()) || !(0. ..=1.).contains(&p[3]))
    {
        return Err(
            "rolling scan finite straight FLOAT32 source color and physical alpha required".into(),
        );
    }
    let canvas = canvas_box(plan.outline.bounds, w, h);
    let [x0, y0, x1, y1] = canvas;
    let rw = x1 - x0;
    let touched = rw
        .checked_mul(y1 - y0)
        .ok_or("rolling scan workspace overflow")?;
    if touched == 0 {
        return Err("rolling scan has no supported output geometry".into());
    }
    if require_full && canvas != [0, 0, w, h] {
        return Err(
            "rolling scan full geometric coverage requested but raster bounds are unsupported"
                .into(),
        );
    }
    let pixels = w * h;
    resource_limits::reserve(
        touched
            .checked_mul(std::mem::size_of::<Acc>() + std::mem::size_of::<Sum>())
            .and_then(|v| v.checked_add(pixels * 16))
            .ok_or("rolling scan workspace byte overflow")?,
    )?;
    let mut acc = Vec::new();
    acc.try_reserve_exact(touched).map_err(|e| e.to_string())?;
    acc.resize(touched, Acc::default());
    let mut diff = Vec::new();
    diff.try_reserve_exact(touched).map_err(|e| e.to_string())?;
    diff.resize(touched, Sum::default());
    let cap = budget.min(MAX_ROLLING_WORK);
    let mut work = cap;
    spend(&mut work, plan.topology_work())?;
    spend(&mut work, pixels * 2)?;
    for strip in &plan.strips {
        guard::check();
        let (jl, jh) = patch_range(h, strip.source[0], strip.source[1]);
        spend(&mut work, (jh - jl) * (w + 1))?;
        for j in jl..jh {
            let ya = axis(h, j);
            let yb = axis(h, j + 1);
            let sa = ya.max(strip.source[0]);
            let sb = yb.min(strip.source[1]);
            if sb <= sa {
                continue;
            }
            let va = (sa - ya) / (yb - ya);
            let vb = (sb - ya) / (yb - ya);
            let [dy0, dx0] = strip.eval(sa);
            let [dy1, dx1] = strip.eval(sb);
            if dy1 <= dy0 {
                return Err(
                    "rolling scan reconstruction patch collapsed within admitted strip".into(),
                );
            }
            let [v0, v1] = samples(h, j);
            for i in 0..=w {
                if i % 256 == 0 {
                    guard::check();
                }
                let xa = axis(w, i);
                let xb = axis(w, i + 1);
                let mut p = Poly::new();
                for (point, uv) in [
                    ([xa + dx0, dy0], [0., va]),
                    ([xb + dx0, dy0], [1., va]),
                    ([xb + dx1, dy1], [1., vb]),
                    ([xa + dx1, dy1], [0., vb]),
                ] {
                    p.push(V { p: point, uv })?;
                }
                let [xl, yl, xh, yh] = canvas_box(p.b(), w, h);
                let (xl, yl, xh, yh) = (
                    xl.clamp(x0, x1),
                    yl.clamp(y0, y1),
                    xh.clamp(x0, x1),
                    yh.clamp(y0, y1),
                );
                spend(&mut work, (xh - xl) * (yh - yl))?;
                let [u0, u1] = samples(w, i);
                let ids = [v0 * w + u0, v0 * w + u1, v1 * w + u1, v1 * w + u0];
                let samples = ids.map(|q| &tex[4 * q..4 * q + 4]);
                let constant = samples[1..].iter().all(|s| *s == samples[0]);
                for y in yl..yh {
                    for x in xl..xh {
                        let cell = p.rect(
                            [x as f64, y as f64, x as f64 + 1., y as f64 + 1.],
                            &mut work,
                        )?;
                        if cell.n < 3 {
                            continue;
                        }
                        let a = &mut acc[(y - y0) * rw + x - x0];
                        for k in 1..cell.n - 1 {
                            spend(&mut work, if constant { 4 } else { 12 })?;
                            let v = [cell.v[0], cell.v[k], cell.v[k + 1]];
                            let area = orient(v[0].p, v[1].p, v[2].p) * 0.5;
                            if !area.is_finite() || area < -2e-13 {
                                return Err(
                                    "rolling scan clipped reconstruction orientation unresolved"
                                        .into(),
                                );
                            }
                            if area <= 0. {
                                continue;
                            }
                            if constant {
                                a.add(area, samples[0]);
                            } else {
                                let q = weights(v, area)?;
                                for k in 0..4 {
                                    a.add(q[k], samples[k]);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    coverage(&plan.outline, canvas, &mut diff, &mut work)?;
    let mut out = Vec::new();
    out.try_reserve_exact(pixels * 4)
        .map_err(|e| e.to_string())?;
    out.resize(pixels * 4, 0.);
    let mut total = Sum::default();
    let mut max_closure = 0f64;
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
            let area = acc[i].area.get();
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
                return Err(format!("rolling scan independent strip/exterior coverage disagreement at ({x},{y}): {area} vs {cov}"));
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
            let alpha = acc[i].alpha.get() * scale;
            if !alpha.is_finite() || alpha < 0. || alpha > area.min(1.) + AREA_CLOSURE {
                return Err("rolling scan integrated alpha exceeds geometric coverage".into());
            }
            let k = 4 * (y * w + x);
            let aa = alpha.clamp(0., 1.) as f32;
            for j in 0..3 {
                let c = (acc[i].rgb[j].get() * scale) as f32;
                if !c.is_finite() || (aa == 0. && c != 0.) || (aa > 0. && !(c / aa).is_finite()) {
                    return Err("rolling scan associated FLOAT32 output cannot be represented by verified straight RGBA".into());
                }
                out[k + j] = if aa == 0. { 0. } else { c };
            }
            out[k + 3] = aa;
        }
    }
    if total.get() == 0. {
        return Err("rolling scan no supported output area".into());
    }
    if require_full && full != pixels {
        return Err(
            "rolling scan full geometric coverage requested but actual support has exterior/gaps"
                .into(),
        );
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
    fn timing(scan: Scan) -> Timing {
        Timing::new(
            24,
            1,
            Ratio { num: 1, den: 48 },
            Ratio { num: 1, den: 2 },
            scan,
        )
        .unwrap()
    }
    #[test]
    fn exact_row_clock_and_curved_scan_geometry_both_directions() {
        let (w, h) = (8, 6);
        let motion = Motion {
            velocity: [120., -48.],
            acceleration: [6000., 2400.],
        };
        let top = plan(w, h, timing(Scan::TopToBottom), motion, Operation::Rectify).unwrap();
        let bottom = plan(w, h, timing(Scan::BottomToTop), motion, Operation::Rectify).unwrap();
        assert_eq!(top.knots, h + 2);
        assert_eq!(top.strip_count(), h + 1);
        let p = top.landmarks[0];
        let q = bottom.landmarks[0];
        assert_eq!(p.relative_time_seconds, -q.relative_time_seconds);
        let t = (-0.5 + 0.5 / 6.) / 48.;
        assert!((p.relative_time_seconds - t).abs() < 1e-15);
        assert!((p.ideal_x_offset + 120. * t + 3000. * t * t).abs() < 1e-14);
        assert!((p.ideal_row_y - (0.5 + 48. * t - 1200. * t * t)).abs() < 1e-14);
        let rev = plan(
            w,
            h,
            timing(Scan::TopToBottom),
            motion,
            Operation::Matchback,
        )
        .unwrap();
        assert!(
            rev.max_inverse_roundtrip_error_px < 1e-12
                && top.max_inverse_roundtrip_error_px < 1e-12
        );
        assert!(Timing::new(
            24,
            1,
            Ratio { num: 1, den: 20 },
            Ratio { num: 1, den: 2 },
            Scan::TopToBottom
        )
        .is_err());
        assert!(Timing::new(
            24,
            1,
            Ratio { num: 2, den: 96 },
            Ratio { num: 1, den: 2 },
            Scan::TopToBottom
        )
        .is_err());
        assert!(plan(
            w,
            h,
            timing(Scan::TopToBottom),
            Motion {
                velocity: [0., 1000.],
                acceleration: [0.; 2]
            },
            Operation::Rectify
        )
        .err()
        .unwrap()
        .contains("folds"));
    }
    #[test]
    fn neutral_exact_area_matches_existing_static_reconstruction_not_point_copy() {
        let (w, h) = (6, 4);
        let tex = (0..w * h)
            .flat_map(|i| [i as f32 * 0.25, -2., 0.4, (i % 4) as f32 / 3.])
            .collect::<Vec<_>>();
        let m = validate(
            2,
            2,
            &[
                [0., 0.],
                [w as f64, 0.],
                [0., h as f64],
                [w as f64, h as f64],
            ],
            w,
            h,
            w,
            h,
        )
        .unwrap();
        let old = raster(&m, w, h, &tex, w, h, MAX_WORK).unwrap();
        for op in [Operation::Rectify, Operation::Matchback] {
            let p = plan(
                w,
                h,
                timing(Scan::TopToBottom),
                Motion {
                    velocity: [0.; 2],
                    acceleration: [0.; 2],
                },
                op,
            )
            .unwrap();
            let a = raster_rolling(&p, w, h, &tex, true, MAX_WORK).unwrap();
            assert_eq!(a.associated, old.associated);
            assert_eq!(a.full, w * h);
            assert_eq!(a.partial, 0);
        }
    }
    #[test]
    fn constant_signed_hdr_inverse_support_and_full_coverage_refusal() {
        let (w, h) = (6, 4);
        let motion = Motion {
            velocity: [100., -70.],
            acceleration: [9000., -5000.],
        };
        let tex = [2., -0.5, 0.75, 0.5].repeat(w * h);
        for op in [Operation::Rectify, Operation::Matchback] {
            let p = plan(w, h, timing(Scan::TopToBottom), motion, op).unwrap();
            let a = raster_rolling(&p, w, h, &tex, false, MAX_WORK).unwrap();
            assert!(a.max_closure < 1e-12 && a.partial > 0 && a.full < w * h);
            for q in a.associated.chunks_exact(4) {
                assert!((f64::from(q[0]) - 2. * f64::from(q[3])).abs() < 1e-7);
                assert!((f64::from(q[1]) + 0.5 * f64::from(q[3])).abs() < 1e-7);
            }
            assert!(raster_rolling(&p, w, h, &tex, true, MAX_WORK).is_err());
            assert!(raster_rolling(&p, w, h, &tex, false, 4).is_err());
        }
    }
}
