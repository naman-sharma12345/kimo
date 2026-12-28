//! Recover one *shared* point-remap for all transmitting RGB channels
//! from independently authored radiometric black/white and x/y ramps.
//! A held-out textured backing is evaluated only after fitting. No
//! extrapolation, optical flow, fallback keying or unidentified scattering.
#[derive(Clone, Copy, Debug)]
pub(super) struct Gates {
    pub min_transmission: f64,
    pub max_training_residual: f64,
    pub max_holdout_residual: f64,
    pub min_holdout_separation: f64,
}
impl Gates {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(1e-4..=1.).contains(&self.min_transmission)
            || !(1e-7..=0.01).contains(&self.max_training_residual)
            || !(1e-7..=0.01).contains(&self.max_holdout_residual)
            || !(1e-5..=1.).contains(&self.min_holdout_separation)
            || self.min_holdout_separation
                <= (2. * self.max_holdout_residual)
                    .max(self.max_holdout_residual + self.max_training_residual)
        {
            return Err("refractive review thresholds invalid or heldout separation does not resolve residual gate".into());
        }
        Ok(())
    }
}
pub(super) const PROFILE: &str = "reviewed_shared_point_remap_calibrated_refractive_plate_v1";
const MAX_RGB: f64 = 1_000_000.;
const MAX_COORD_ERROR: f64 = 1. / 1024.;
const MAX_CAPTURE_ROUNDING_COORD_BOUND_PX: f64 = 1. / 16.; // encoded model coordinate error, not camera calibration accuracy
pub(super) type C = [f64; 3];

#[derive(Clone, Copy, Debug)]
struct Fit {
    p: C,
    t: C,
    q: [f64; 2],
}
#[derive(Clone, Copy, Debug)]
struct Model32 {
    p: [f32; 3],
    t: [f32; 3],
    q: [f32; 2],
}
impl Model32 {
    fn widen(self) -> Fit {
        Fit {
            p: self.p.map(f64::from),
            t: self.t.map(f64::from),
            q: self.q.map(f64::from),
        }
    }
}
#[derive(Default, Debug)]
pub(super) struct Metrics {
    pub opaque_pixels: usize,
    pub transmitting_pixels: usize,
    pub exact_identity_pixels: usize,
    pub max_training_residual: f64,
    pub max_holdout_residual: f64,
    pub min_holdout_separation: Option<f64>,
    pub min_holdout_local_response: Option<f64>,
    pub max_encoded_coordinate_error_px: f64,
    pub max_capture_rounding_coordinate_bound_px: f64,
    pub max_measured_displacement_px: f64,
}
fn valid_sample(p: &[f32]) -> bool {
    p.len() == 4
        && p[3].to_bits() == 1f32.to_bits()
        && p[..3]
            .iter()
            .all(|&v| v.is_finite() && f64::from(v).abs() <= MAX_RGB)
}
pub(super) fn validate_picture(p: &[f32], w: usize, h: usize) -> Result<(), String> {
    if w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(p.len())
        || w < 2
        || h < 2
        || w > 4096
        || h > 4096
    {
        return Err("refractive input requires exact bounded 2..4096 raster axes".into());
    }
    for (i, v) in p.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if !valid_sample(v) {
            return Err(format!(
                "refractive input requires finite bounded opaque RGBA at pixel {i}"
            ));
        }
    }
    Ok(())
}
fn scale(n: usize) -> f64 {
    n.next_power_of_two() as f64
}
fn pattern(role: usize, x: f64, y: f64, w: usize, h: usize) -> f64 {
    match role {
        0 => 0.,
        1 => 1.,
        2 => x / scale(w),
        3 => y / scale(h),
        _ => unreachable!(),
    }
}
pub(super) fn validate_pattern(role: usize, p: &[f32], w: usize, h: usize) -> Result<(), String> {
    validate_picture(p, w, h)?;
    if role > 3 {
        return Err("invalid calibration pattern role".into());
    }
    for (i, v) in p.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let expected = pattern(role, (i % w) as f64, (i / w) as f64, w, h) as f32;
        if v[..3].iter().any(|x| x.to_bits() != expected.to_bits()) {
            return Err(format!("refractive calibration backing {role} differs from exact authored pattern at ({},{})",i%w,i/w));
        }
    }
    Ok(())
}
/// A constant color or another affine ramp is not a spatially informative
/// heldout. Require *actual* non-affine texture along both raster axes.
pub(super) fn holdout_texture(
    p: &[f32],
    w: usize,
    h: usize,
    min_span: f64,
) -> Result<[f64; 2], String> {
    validate_picture(p, w, h)?;
    let mut peak = [0f64; 2];
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            let k = 4 * (y * w + x);
            for (axis, offset, supported) in
                [(0, 4, x > 0 && x + 1 < w), (1, 4 * w, y > 0 && y + 1 < h)]
            {
                if supported {
                    for c in 0..3 {
                        let second = f64::from(p[k - offset + c]) - 2. * f64::from(p[k + c])
                            + f64::from(p[k + offset + c]);
                        peak[axis] = peak[axis].max(second.abs());
                    }
                }
            }
        }
    }
    if peak.iter().any(|v| *v < min_span) {
        return Err("refractive heldout backing must contain resolved non-affine texture along both raster axes".into());
    }
    Ok(peak)
}
fn rgb(p: &[f32]) -> C {
    std::array::from_fn(|i| f64::from(p[i]))
}
fn max_diff(a: C, b: C) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0., f64::max)
}
fn inside(q: [f64; 2], w: usize, h: usize) -> bool {
    (0. ..=(w - 1) as f64).contains(&q[0]) && (0. ..=(h - 1) as f64).contains(&q[1])
}
// For the recorded FLOAT32 captures, conservatively bound half the
// neighboring representable spacing. If even rounding alone can destroy
// subpixel coordinate identifiability, a tiny shared-model residual is
// not sufficient. This is a checked arithmetic bound, not a photon, camera
// noise, or physical scene uncertainty certificate.
fn half_ulp(v: f64) -> f64 {
    let f = v.abs() as f32;
    let upper = f32::from_bits(f.to_bits() + 1);
    (f64::from(upper) - f64::from(f)) * 0.5
}
fn capture_rounding_bound(c: [C; 4], f: Fit, w: usize, h: usize) -> f64 {
    if f.t == [0.; 3] {
        return 0.;
    }
    (0..2)
        .map(|axis| {
            let s = scale(if axis == 0 { w } else { h });
            let u = f.q[axis] / s;
            (0..3)
                .filter(|&j| f.t[j] > 0.)
                .map(|j| {
                    let black = half_ulp(c[0][j]);
                    let t_uncertainty = black + half_ulp(c[1][j]);
                    let lower = f.t[j] - t_uncertainty;
                    if lower <= 0. {
                        return f64::INFINITY;
                    }
                    let observed_residual = (c[axis + 2][j] - f.p[j] - f.t[j] * u).abs();
                    let err = observed_residual
                        + half_ulp(c[axis + 2][j])
                        + black
                        + u.abs() * t_uncertainty;
                    s * err / lower
                })
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0., f64::max)
}
fn fit(c: [C; 4], w: usize, h: usize, g: Gates) -> Result<(Fit, Model32, f64), String> {
    let p = c[0];
    let t = std::array::from_fn(|i| c[1][i] - p[i]);
    if t.iter()
        .any(|&x| !(0. ..=1.).contains(&x) || (x != 0. && x < g.min_transmission))
    {
        return Err("refractive nonphysical or underidentified positive transmission".into());
    }
    // Exact zero transport is opaque. These channels may still emit signed/HDR
    // foreground light. We never divide by them or invent visible samples.
    let den = t.iter().map(|v| v * v).sum::<f64>();
    let q = if den == 0. {
        [0., 0.]
    } else {
        std::array::from_fn(|k| {
            let cov = (0..3).map(|i| t[i] * (c[k + 2][i] - p[i])).sum::<f64>();
            cov / den * scale(if k == 0 { w } else { h })
        })
    };
    if !inside(q, w, h) {
        return Err("refractive measured coordinate outside fully supported raster; no clamp or extrapolation".into());
    }
    let f = Fit { p, t, q };
    let m = Model32 {
        p: p.map(|v| v as f32),
        t: t.map(|v| v as f32),
        q: q.map(|v| v as f32),
    };
    if !inside(m.widen().q, w, h)
        || (f.q[0] - f64::from(m.q[0])).hypot(f.q[1] - f64::from(m.q[1])) > MAX_COORD_ERROR
    {
        return Err(
            "refractive stored FLOAT32 coordinate exceeds support or encoding precision".into(),
        );
    }
    let precision = capture_rounding_bound(c, f, w, h);
    // Check residual mismatch separately with its more useful diagnostic;
    // a well-fitting but poorly resolvable measurement must also refuse.
    Ok((f, m, precision))
}
fn sample(src: &[f32], w: usize, h: usize, q: [f64; 2]) -> C {
    // The admitted coordinate is within the pixel-center raster. The last
    // sample is an exact endpoint, not an extrapolating/clamped footprint.
    debug_assert!(inside(q, w, h));
    let x = q[0].floor() as usize;
    let y = q[1].floor() as usize;
    let u = q[0] - x as f64;
    let v = q[1] - y as f64;
    let mut total = [0.; 3];
    if u == 0. && v == 0. {
        return rgb(&src[4 * (y * w + x)..][..4]);
    }
    for (j, wy) in [(y, 1. - v), (y + 1, v)] {
        if wy == 0. {
            continue;
        }
        for (i, wx) in [(x, 1. - u), (x + 1, u)] {
            if wx == 0. {
                continue;
            }
            for k in 0..3 {
                total[k] += f64::from(src[4 * (j * w + i) + k]) * wx * wy;
            }
        }
    }
    total
}
fn eval(f: Fit, b: C) -> C {
    std::array::from_fn(|i| {
        if f.t[i] == 0. {
            f.p[i]
        } else if f.p[i] == 0. && f.t[i] == 1. {
            b[i]
        } else {
            f.t[i].mul_add(b[i], f.p[i])
        }
    })
}
// Do not accept a heldout with texture only elsewhere on the plate.
// At this *actual mapped location* demand a resolvable spatial response
// along each axis within a fully supported half-pixel displacement.
fn local_response(f: Fit, center: C, bg: &[f32], w: usize, h: usize) -> [f64; 2] {
    std::array::from_fn(|axis| {
        let mut peak = 0f64;
        for d in [-0.5, 0.5] {
            let mut q = f.q;
            q[axis] += d;
            if inside(q, w, h) {
                let other = sample(bg, w, h, q);
                let peak_delta = (0..3)
                    .map(|j| (f.t[j] * (other[j] - center[j])).abs())
                    .fold(0., f64::max);
                peak = peak.max(peak_delta);
            }
        }
        peak
    })
}
fn encoded(a: C) -> C {
    a.map(|v| f64::from(v as f32))
}
fn pixel(
    c: [C; 4],
    holdout: C,
    bg: &[f32],
    target: &[f32],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    g: Gates,
    stats: &mut Metrics,
) -> Result<[f32; 4], String> {
    let (f, m, precision) = fit(c, w, h, g)?;
    let e = m.widen();
    let mut train: f64 = 0.;
    // All training roles are evaluated both in f64 and with the actual
    // stored model and final FLOAT32 picture rounding. Shared-coordinate
    // disagreement, zero-throughput inconsistency and out-of-profile
    // temporal/capture differences are never silently accepted.
    for k in 0..4 {
        let exact = eval(f, [pattern(k, f.q[0], f.q[1], w, h); 3]);
        let rounded = eval(e, [pattern(k, e.q[0], e.q[1], w, h); 3]);
        train = train
            .max(max_diff(c[k], exact))
            .max(max_diff(c[k], rounded))
            .max(max_diff(c[k], encoded(rounded)));
    }
    if train > g.max_training_residual {
        return Err(format!(
            "refractive common-coordinate training residual {train} exceeds reviewed gate"
        ));
    }
    if !precision.is_finite() || precision > MAX_CAPTURE_ROUNDING_COORD_BOUND_PX {
        return Err(format!("refractive FLOAT32 capture rounding cannot resolve subpixel coordinate: {precision} px conservative bound"));
    }
    stats.max_capture_rounding_coordinate_bound_px = stats
        .max_capture_rounding_coordinate_bound_px
        .max(precision);
    // Heldout pairs never choose a coefficient, path, endpoint, clamp or
    // tolerance. Compare both fitted and encoded model directly.
    let hb = sample(bg, w, h, f.q);
    let he = sample(bg, w, h, e.q);
    let a = eval(f, hb);
    let b = eval(e, he);
    let held = max_diff(holdout, a)
        .max(max_diff(holdout, b))
        .max(max_diff(holdout, encoded(b)));
    if held > g.max_holdout_residual {
        return Err(format!(
            "refractive heldout textured capture residual {held} exceeds reviewed gate"
        ));
    }
    if f.t == [0.; 3] {
        stats.opaque_pixels += 1;
    } else {
        // Require physically informative heldout capture, not a replica of
        // black/white/ramp observations at that same mapped sample.
        for k in 0..4 {
            let ref_f = eval(f, [pattern(k, f.q[0], f.q[1], w, h); 3]);
            let ref_e = eval(e, [pattern(k, e.q[0], e.q[1], w, h); 3]);
            let sep = max_diff(a, ref_f).min(max_diff(b, ref_e));
            if sep < g.min_holdout_separation {
                return Err(format!("refractive heldout backing insufficiently informative against training role {k}: {sep}"));
            }
            stats.min_holdout_separation =
                Some(stats.min_holdout_separation.map_or(sep, |v| v.min(sep)));
        }
        let peak_f = local_response(f, hb, bg, w, h);
        let peak_e = local_response(e, he, bg, w, h);
        let span = peak_f
            .into_iter()
            .chain(peak_e)
            .fold(f64::INFINITY, f64::min);
        if span < g.min_holdout_separation {
            return Err(format!("refractive heldout backing lacks locally informative transmitted texture along both axes: {span}"));
        }
        stats.min_holdout_local_response = Some(
            stats
                .min_holdout_local_response
                .map_or(span, |v| v.min(span)),
        );
        stats.transmitting_pixels += 1;
        stats.max_encoded_coordinate_error_px = stats
            .max_encoded_coordinate_error_px
            .max((f.q[0] - e.q[0]).hypot(f.q[1] - e.q[1]));
        stats.max_measured_displacement_px = stats
            .max_measured_displacement_px
            .max((e.q[0] - x as f64).hypot(e.q[1] - y as f64));
    }
    stats.max_training_residual = stats.max_training_residual.max(train);
    stats.max_holdout_residual = stats.max_holdout_residual.max(held);
    let is_identity = e.p == [0.; 3] && e.t == [1.; 3] && e.q == [x as f64, y as f64];
    let out = if is_identity {
        stats.exact_identity_pixels += 1;
        let v = &target[4 * (y * w + x)..][..4];
        [v[0], v[1], v[2], v[3]]
    } else {
        let col = eval(e, sample(target, w, h, e.q));
        [col[0] as f32, col[1] as f32, col[2] as f32, 1.]
    };
    if out[..3].iter().any(|v| !v.is_finite()) {
        return Err("refractive output cannot be represented as FLOAT32".into());
    }
    Ok(out)
}
pub(super) fn render(
    c: [&[f32]; 4],
    heldout_capture: &[f32],
    heldout_backing: &[f32],
    target: &[f32],
    w: usize,
    h: usize,
    g: Gates,
) -> Result<(Vec<f32>, Metrics), String> {
    g.validate()?;
    for picture in c
        .iter()
        .copied()
        .chain([heldout_capture, heldout_backing, target])
    {
        validate_picture(picture, w, h)?;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(target.len())
        .map_err(|e| e.to_string())?;
    let mut stats = Metrics::default();
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            let i = 4 * (y * w + x);
            let color = c.map(|p| rgb(&p[i..][..4]));
            let a = pixel(
                color,
                rgb(&heldout_capture[i..][..4]),
                heldout_backing,
                target,
                w,
                h,
                x,
                y,
                g,
                &mut stats,
            )
            .map_err(|e| format!("pixel ({x},{y}): {e}"))?;
            out.extend(a);
        }
    }
    Ok((out, stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn gates() -> Gates {
        Gates {
            min_transmission: 0.05,
            max_training_residual: 1e-6,
            max_holdout_residual: 1e-6,
            min_holdout_separation: 0.002,
        }
    }
    #[test]
    fn signed_chromatic_half_pixel_transport_and_inactive_channel() {
        let c = [
            [-0.125, 2., 0.125],
            [0.375, 2., 0.375],
            [-0.09375, 2., 0.140625],
            [-0.03125, 2., 0.171875],
        ];
        // q=(.125,.375) for the 2x2 support from the exact ramp ratios.
        let f = fit(c, 2, 2, gates()).unwrap().0;
        assert_eq!(f.q, [0.125, 0.375]);
        let backing = [
            0.3, 0.4, 0.7, 1., 0.6, 0.5, 0.8, 1., 0.5, 0.6, 0.9, 1., 0.9, 0.6, 0.2, 1.,
        ];
        let hold = eval(f, sample(&backing, 2, 2, f.q));
        let target = [
            -4., 3., 5., 1., 4., -4., 1., 1., 0., 1., -1., 1., 8., 6., -5., 1.,
        ];
        let a = pixel(
            c,
            hold,
            &backing,
            &target,
            2,
            2,
            0,
            0,
            gates(),
            &mut Metrics::default(),
        )
        .unwrap();
        // Independent tent in two coordinates.
        assert_eq!(a, [-0.875, 2., 0.6875, 1.]);
    }
    #[test]
    fn strict_training_and_holdout_reject_known_model_inconsistencies() {
        let c = [[0.; 3], [1.; 3], [0.125; 3], [0.25; 3]];
        let backing = [
            0.4, 0.6, 0.8, 1., 0.6, 0.4, 0.7, 1., 0.7, 0.8, 0.6, 1., 0.8, 0.7, 0.9, 1.,
        ];
        let hold = sample(&backing, 2, 2, [0.25, 0.5]);
        let mut stats = Metrics::default();
        assert!(pixel(c, hold, &backing, &backing, 2, 2, 0, 0, gates(), &mut stats).is_ok());
        let mut color = c;
        color[2][2] += 0.05;
        assert!(pixel(
            color,
            hold,
            &backing,
            &backing,
            2,
            2,
            0,
            0,
            gates(),
            &mut stats
        )
        .unwrap_err()
        .contains("training"));
        assert!(pixel(
            c,
            [0.; 3],
            &backing,
            &backing,
            2,
            2,
            0,
            0,
            gates(),
            &mut stats
        )
        .unwrap_err()
        .contains("heldout"));
        let mut color = c;
        color[3] = [0.75; 3];
        assert!(fit(color, 2, 2, gates()).unwrap_err().contains("outside"));
        let mut color = c;
        color[1][0] = 0.001;
        assert!(fit(color, 2, 2, gates())
            .unwrap_err()
            .contains("underidentified"));
        let bright = [65536.; 3];
        let underresolved = [bright, [65536.25; 3], bright, bright];
        assert!(pixel(
            underresolved,
            bright,
            &backing,
            &backing,
            2,
            2,
            0,
            0,
            gates(),
            &mut stats
        )
        .unwrap_err()
        .contains("FLOAT32 capture rounding"));
        let poor = [0.125, 0.125, 0.125, 1.].repeat(4);
        assert!(
            pixel(c, [0.125; 3], &poor, &poor, 2, 2, 0, 0, gates(), &mut stats)
                .unwrap_err()
                .contains("informative")
        );
    }
    #[test]
    fn exact_pattern_identity_opaque_and_verified_float_storage() {
        let mut ramp = Vec::new();
        for y in 0..2 {
            for x in 0..4 {
                let v = pattern(2, x as f64, y as f64, 4, 2) as f32;
                ramp.extend([v, v, v, 1.]);
            }
        }
        validate_pattern(2, &ramp, 4, 2).unwrap();
        ramp[2] = 0.001;
        assert!(validate_pattern(2, &ramp, 4, 2).is_err());
        let c = [[0.; 3], [1.; 3], [0.; 3], [0.; 3]];
        let b = [
            0.4, 0.6, 0.8, 1., 0.5, 0.4, 0.9, 1., 0.7, 0.8, 0.4, 1., 0.8, 0.7, 0.9, 1.,
        ];
        let t = [-0., 4., -3., 1.].repeat(4);
        let mut stats = Metrics::default();
        let q = pixel(c, rgb(&b[..4]), &b, &t, 2, 2, 0, 0, gates(), &mut stats).unwrap();
        assert_eq!(q.map(f32::to_bits), [-0f32, 4., -3., 1.].map(f32::to_bits));
        assert_eq!(stats.exact_identity_pixels, 1);
        let col = [-1., 2., 1.];
        assert_eq!(
            pixel([col; 4], col, &b, &t, 2, 2, 0, 0, gates(), &mut stats).unwrap(),
            [-1., 2., 1., 1.]
        );
        assert_eq!(stats.opaque_pixels, 1);
    }
}
