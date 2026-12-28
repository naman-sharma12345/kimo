//! Reviewed, explicitly registered linear-exposure radiance recovery.
//! Censored measurements never contribute to the fit. A separate visible,
//! unsaturated exposure independently validates each recovered RGB channel.
pub(super) const PROFILE: &str = "reviewed_linear_bracket_hdr_reconstruction_v1";
const MIN_GAIN: f64 = 1. / 256.;
const MAX_GAIN: f64 = 64.;
const GAIN_SEPARATION: f64 = 1.125;
const MAX_RGB: f64 = 1_000_000.;
#[derive(Clone, Copy, Debug)]
pub(super) struct Response {
    pub black: [f32; 3],
    pub floor: [f32; 3],
    pub ceiling: [f32; 3],
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Gates {
    pub min_interior_margin: f64,
    pub max_capture_residual: f64,
    pub max_radiance_residual: f64,
    pub max_rounding_radiance_bound: f64,
    pub max_collar_residual: f64,
}
impl Gates {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(1e-6..=0.1).contains(&self.min_interior_margin)
            || !(1e-7..=0.02).contains(&self.max_capture_residual)
            || !(1e-6..=0.2).contains(&self.max_radiance_residual)
            || !(1e-8..=0.01).contains(&self.max_rounding_radiance_bound)
            || !(0. ..=0.1).contains(&self.max_collar_residual)
            || self.min_interior_margin <= 2. * self.max_capture_residual
            || self.max_rounding_radiance_bound > self.max_radiance_residual
        {
            return Err("HDR reconstruction invalid review gates or unresolved clipping/rounding separation".into());
        }
        Ok(())
    }
}
impl Response {
    pub(super) fn validate(self, g: Gates) -> Result<(), String> {
        for j in 0..3 {
            let [lo, b, hi] = [self.floor[j], self.black[j], self.ceiling[j]].map(f64::from);
            if [lo, b, hi].iter().any(|v| !(-16. ..=16.).contains(v))
                || b <= lo
                || b >= hi
                || hi - lo <= 2. * g.min_interior_margin
            {
                return Err("HDR reconstruction requires finite encoded black strictly inside distinct calibrated floor/ceiling".into());
            }
        }
        Ok(())
    }
    fn lo(self, j: usize) -> f64 {
        f64::from(self.floor[j])
    }
    fn hi(self, j: usize) -> f64 {
        f64::from(self.ceiling[j])
    }
    fn b(self, j: usize) -> f64 {
        f64::from(self.black[j])
    }
    fn unclipped(self, j: usize, gain: f64, r: f64) -> f64 {
        gain.mul_add(r, self.b(j))
    }
    fn projected(self, j: usize, gain: f64, r: f64) -> f64 {
        self.unclipped(j, gain, r).clamp(self.lo(j), self.hi(j))
    }
}
pub(super) fn validate_gains(train: &[f64], heldout: f64) -> Result<(), String> {
    if !(3..=4).contains(&train.len()) {
        return Err("HDR reconstruction requires three or four training exposure gains".into());
    }
    let mut g = train.to_vec();
    g.push(heldout);
    if g.iter().any(|v| !(MIN_GAIN..=MAX_GAIN).contains(v)) {
        return Err(
            "HDR reconstruction exposure gains outside bounded positive linear response".into(),
        );
    }
    g.sort_by(f64::total_cmp);
    if g.windows(2).any(|w| w[1] / w[0] < GAIN_SEPARATION) {
        return Err("HDR reconstruction training/heldout gains must be distinct and separated by at least 1.125x".into());
    }
    Ok(())
}
pub(super) fn validate_picture(p: &[f32], w: usize, h: usize) -> Result<(), String> {
    if w == 0
        || h == 0
        || w > 4096
        || h > 4096
        || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(p.len())
    {
        return Err("HDR reconstruction requires exact bounded picture raster".into());
    }
    for (i, v) in p.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if v[3].to_bits() != 1f32.to_bits()
            || v[..3]
                .iter()
                .any(|x| !x.is_finite() || f64::from(x.abs()) > MAX_RGB)
        {
            return Err(format!(
                "HDR reconstruction finite opaque picture required at pixel {i}"
            ));
        }
    }
    Ok(())
}
fn validate_mask(p: &[f32], w: usize, h: usize) -> Result<(), String> {
    validate_picture(p, w, h)?;
    for (i, v) in p.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if !(v[0].to_bits() == 0f32.to_bits() || v[0].to_bits() == 1f32.to_bits())
            || v[1].to_bits() != v[0].to_bits()
            || v[2].to_bits() != v[0].to_bits()
        {
            return Err(format!("HDR reconstruction requires explicit binary grayscale visibility/repair mask at pixel {i}"));
        }
    }
    Ok(())
}
fn validate_capture(p: &[f32], w: usize, h: usize, r: Response) -> Result<(), String> {
    validate_picture(p, w, h)?;
    for (i, v) in p.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        for j in 0..3 {
            if !(r.floor[j]..=r.ceiling[j]).contains(&v[j]) {
                return Err(format!("HDR reconstruction capture sample outside declared encoded clipping interval at pixel {i}, channel {j}"));
            }
        }
    }
    Ok(())
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Exposure<'a> {
    pub gain: f64,
    pub capture: &'a [f32],
    pub visibility: &'a [f32],
}
#[derive(Clone, Copy, Debug)]
struct Observation {
    gain: f64,
    c: f32,
    visible: bool,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Class {
    Lower,
    Upper,
    Interior,
}
fn class(c: f32, r: Response, j: usize, g: Gates) -> Result<Class, String> {
    if c == r.floor[j] {
        return Ok(Class::Lower);
    }
    if c == r.ceiling[j] {
        return Ok(Class::Upper);
    }
    let c = f64::from(c);
    if c - r.lo(j) < g.min_interior_margin || r.hi(j) - c < g.min_interior_margin {
        return Err(
            "HDR reconstruction ambiguous visible sample near calibrated clipping endpoint".into(),
        );
    }
    Ok(Class::Interior)
}
// A simple conservative half of the larger adjacent FLOAT32 spacing;
// inputs are finite and bounded. This bounds stored-value rounding only.
fn half_ulp(c: f32) -> f64 {
    let a = c.abs();
    let b = f32::from_bits(a.to_bits() + 1);
    (f64::from(b) - f64::from(a)) * 0.5
}
#[derive(Default, Clone, Debug)]
pub(super) struct ExposureCounts {
    pub lower_censored: u64,
    pub upper_censored: u64,
    pub unsaturated: u64,
    pub excluded: u64,
}
#[derive(Default, Debug)]
pub(super) struct Metrics {
    pub active_pixels: usize,
    pub collar_pixels: usize,
    pub protected_pixels: usize,
    pub recovered_lower_censored_channels: usize,
    pub recovered_upper_censored_channels: usize,
    pub exposure_counts: [ExposureCounts; 4],
    pub min_support: Option<usize>,
    pub min_gain_span: Option<f64>,
    pub max_training_capture_residual: f64,
    pub max_training_radiance_residual: f64,
    pub max_holdout_capture_residual: f64,
    pub max_holdout_radiance_residual: f64,
    pub max_rounding_radiance_bound: f64,
    pub max_training_observation_rounding_bound: f64,
    pub max_heldout_observation_rounding_bound: f64,
    pub max_collar_residual: f64,
}
fn residual(
    obs: Observation,
    typ: Class,
    r: Response,
    j: usize,
    fitted: f64,
    stored: f64,
    g: Gates,
    heldout: bool,
) -> Result<(f64, f64), String> {
    let label = if heldout { "heldout" } else { "training" };
    let c = f64::from(obs.c);
    let mut cap = 0f64;
    let mut radiance = 0f64;
    for value in [fitted, stored] {
        let un = r.unclipped(j, obs.gain, value);
        let pred = r.projected(j, obs.gain, value);
        cap = cap
            .max((c - pred).abs())
            .max((c - f64::from(pred as f32)).abs());
        match typ {
            Class::Upper => {
                if un < r.hi(j) - g.max_capture_residual {
                    return Err(format!("HDR reconstruction {label} upper-censored response inconsistent with model"));
                }
            }
            Class::Lower => {
                if un > r.lo(j) + g.max_capture_residual {
                    return Err(format!("HDR reconstruction {label} lower-censored response inconsistent with model"));
                }
            }
            Class::Interior => {
                radiance = radiance.max(((c - r.b(j)) / obs.gain - value).abs());
            }
        }
    }
    if cap > g.max_capture_residual || radiance > g.max_radiance_residual {
        return Err(format!("HDR reconstruction {label} measured capture/radiance residual {cap}/{radiance} exceeds reviewed gate"));
    }
    Ok((cap, radiance))
}
fn solve_channel(
    train: &[Observation],
    heldout: Observation,
    resp: Response,
    j: usize,
    g: Gates,
    active: bool,
    m: &mut Metrics,
) -> Result<f32, String> {
    let mut kinds = [None; 4];
    let mut n = 0usize;
    let mut lo = f64::INFINITY;
    let mut hi = 0f64;
    let mut num = 0.;
    let mut den = 0.;
    let mut uncertain = 0.;
    let mut upper = false;
    let mut lower = false;
    for (k, obs) in train.iter().enumerate() {
        if !obs.visible {
            if active {
                m.exposure_counts[k].excluded += 1;
            }
            continue;
        }
        let c = class(obs.c, resp, j, g)?;
        kinds[k] = Some(c);
        match c {
            Class::Lower => {
                lower = true;
                if active {
                    m.exposure_counts[k].lower_censored += 1;
                }
            }
            Class::Upper => {
                upper = true;
                if active {
                    m.exposure_counts[k].upper_censored += 1;
                }
            }
            Class::Interior => {
                if active {
                    m.exposure_counts[k].unsaturated += 1;
                }
                let individual = half_ulp(obs.c) / obs.gain;
                if !individual.is_finite() || individual > g.max_rounding_radiance_bound {
                    return Err(format!("HDR reconstruction unsaturated training FLOAT32 exposure precision underresolved: individual radiance rounding {individual}"));
                }
                m.max_training_observation_rounding_bound =
                    m.max_training_observation_rounding_bound.max(individual);
                n += 1;
                lo = lo.min(obs.gain);
                hi = hi.max(obs.gain);
                num += obs.gain * (f64::from(obs.c) - resp.b(j));
                den += obs.gain * obs.gain;
                uncertain += obs.gain * half_ulp(obs.c);
            }
        }
    }
    if n < 2 || hi / lo < GAIN_SEPARATION {
        return Err("HDR reconstruction requires at least two visible, separated, unsaturated training exposures per channel".into());
    }
    m.min_support = Some(m.min_support.map_or(n, |v| v.min(n)));
    let span = hi / lo;
    m.min_gain_span = Some(m.min_gain_span.map_or(span, |v| v.min(span)));
    let r = num / den;
    if !r.is_finite() || r.abs() > MAX_RGB {
        return Err(
            "HDR reconstruction fitted radiance outside representable bounded profile".into(),
        );
    }
    let out = r as f32;
    let encoded = f64::from(out);
    // Known gains/black encoded in the declared response, not uncertain
    // fitted camera behavior. Positive linear weights give a conservative
    // half-ULP bound for the actual recorded FLOAT32 measurements.
    let round = uncertain / den + (encoded - r).abs() + 64. * f64::EPSILON * (r.abs() + 1.);
    if !round.is_finite() || round > g.max_rounding_radiance_bound {
        return Err(format!("HDR reconstruction recorded FLOAT32 exposure precision underresolved: radiance rounding bound {round}"));
    }
    m.max_rounding_radiance_bound = m.max_rounding_radiance_bound.max(round);
    for (obs, typ) in train.iter().zip(kinds) {
        if let Some(typ) = typ {
            let (cap, rad) = residual(*obs, typ, resp, j, r, encoded, g, false)?;
            m.max_training_capture_residual = m.max_training_capture_residual.max(cap);
            m.max_training_radiance_residual = m.max_training_radiance_residual.max(rad);
        }
    }
    if !heldout.visible {
        return Err("HDR reconstruction independently heldout exposure is not visible at reconstructed sample".into());
    }
    if class(heldout.c, resp, j, g)? != Class::Interior {
        return Err("HDR reconstruction independently heldout exposure must be unsaturated for every recovered channel".into());
    }
    let independent_precision = half_ulp(heldout.c) / heldout.gain;
    if !independent_precision.is_finite() || independent_precision > g.max_rounding_radiance_bound {
        return Err(format!("HDR reconstruction independent heldout FLOAT32 exposure precision underresolved: radiance rounding {independent_precision}"));
    }
    m.max_heldout_observation_rounding_bound = m
        .max_heldout_observation_rounding_bound
        .max(independent_precision);
    let (cap, rad) = residual(heldout, Class::Interior, resp, j, r, encoded, g, true)?;
    m.max_holdout_capture_residual = m.max_holdout_capture_residual.max(cap);
    m.max_holdout_radiance_residual = m.max_holdout_radiance_residual.max(rad);
    if active {
        if upper {
            m.recovered_upper_censored_channels += 1;
        }
        if lower {
            m.recovered_lower_censored_channels += 1;
        }
    }
    Ok(out)
}
fn collar(region: &[f32], w: usize, h: usize, x: usize, y: usize) -> bool {
    let xmin = x.saturating_sub(1);
    let xmax = (x + 1).min(w - 1);
    let ymin = y.saturating_sub(1);
    let ymax = (y + 1).min(h - 1);
    (ymin..=ymax).any(|y| (xmin..=xmax).any(|x| region[4 * (y * w + x)] == 1.))
}
pub(super) fn render(
    train: &[Exposure<'_>],
    heldout: Exposure<'_>,
    base: &[f32],
    region: &[f32],
    w: usize,
    h: usize,
    resp: Response,
    g: Gates,
) -> Result<(Vec<f32>, Metrics), String> {
    g.validate()?;
    resp.validate(g)?;
    validate_gains(
        &train.iter().map(|e| e.gain).collect::<Vec<_>>(),
        heldout.gain,
    )?;
    validate_picture(base, w, h)?;
    validate_mask(region, w, h).map_err(|e| format!("repair region: {e}"))?;
    for (i, e) in train.iter().chain(std::iter::once(&heldout)).enumerate() {
        validate_capture(e.capture, w, h, resp).map_err(|e| format!("exposure {i}: {e}"))?;
        validate_mask(e.visibility, w, h).map_err(|e| format!("exposure {i}: {e}"))?;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(base.len())
        .map_err(|e| e.to_string())?;
    let mut metrics = Metrics::default();
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            let k = 4 * (y * w + x);
            let active = region[k] == 1.;
            let is_collar = !active && collar(region, w, h, x, y);
            if !active {
                metrics.protected_pixels += 1;
            }
            if !active && !is_collar {
                out.extend_from_slice(&base[k..][..4]);
                continue;
            }
            let mut p = [1.; 4];
            for j in 0..3 {
                // Fixed four-element observation array; only reviewed roles
                // are passed to the solver and no image-sized work is hidden.
                let obs: [Observation; 4] = std::array::from_fn(|i| {
                    if let Some(e) = train.get(i) {
                        Observation {
                            gain: e.gain,
                            c: e.capture[k + j],
                            visible: e.visibility[k] == 1.,
                        }
                    } else {
                        Observation {
                            gain: 1.,
                            c: 0.,
                            visible: false,
                        }
                    }
                });
                let hobs = Observation {
                    gain: heldout.gain,
                    c: heldout.capture[k + j],
                    visible: heldout.visibility[k] == 1.,
                };
                p[j] = solve_channel(&obs[..train.len()], hobs, resp, j, g, active, &mut metrics)
                    .map_err(|e| format!("pixel ({x},{y}) channel {j}: {e}"))?;
            }
            if active {
                metrics.active_pixels += 1;
                out.extend(p);
            } else {
                metrics.collar_pixels += 1;
                let err = (0..3)
                    .map(|j| (f64::from(p[j]) - f64::from(base[k + j])).abs())
                    .fold(0., f64::max);
                if err > g.max_collar_residual {
                    return Err(format!("HDR reconstruction protected collar radiance discrepancy {err} at ({x},{y})"));
                }
                metrics.max_collar_residual = metrics.max_collar_residual.max(err);
                out.extend_from_slice(&base[k..][..4]);
            }
        }
    }
    Ok((out, metrics))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn resp() -> Response {
        Response {
            black: [0.125; 3],
            floor: [-0.125; 3],
            ceiling: [1.125; 3],
        }
    }
    fn gates() -> Gates {
        Gates {
            min_interior_margin: 0.0001,
            max_capture_residual: 1e-6,
            max_radiance_residual: 1e-5,
            max_rounding_radiance_bound: 1e-5,
            max_collar_residual: 1e-5,
        }
    }
    fn measured(r: f64, gs: &[f64], response: Response, j: usize) -> Vec<Observation> {
        gs.iter()
            .map(|&gain| Observation {
                gain,
                c: response.projected(j, gain, r) as f32,
                visible: true,
            })
            .collect()
    }
    #[test]
    fn signed_and_hdr_from_actual_censored_and_independent_interior_brackets() {
        let response = resp();
        let g = gates();
        let mut m = Metrics::default();
        for (j, r) in [3.25, -0.75, 0.5].into_iter().enumerate() {
            let a = measured(r, &[1., 0.5, 0.125, 0.0625], response, j);
            let h = measured(r, &[0.09375], response, j)[0];
            assert_eq!(
                solve_channel(&a, h, response, j, g, true, &mut m).unwrap(),
                r as f32
            );
        }
        assert_eq!(m.recovered_upper_censored_channels, 1);
        assert_eq!(m.recovered_lower_censored_channels, 1);
        assert_eq!(m.min_support, Some(2));
        assert!(m.max_rounding_radiance_bound < 1e-5);
    }
    #[test]
    fn refuses_unresolved_visibility_clip_precision_and_independent_disagreement() {
        let response = resp();
        let g = gates();
        let a = measured(3.25, &[1., 0.5, 0.125, 0.0625], response, 0);
        let h = measured(3.25, &[0.09375], response, 0)[0];
        let mut m = Metrics::default();
        let mut v = a.clone();
        v[2].visible = false;
        assert!(solve_channel(&v, h, response, 0, g, true, &mut m)
            .unwrap_err()
            .contains("at least two"));
        let mut v = a.clone();
        v[2].c += 0.02;
        assert!(solve_channel(&v, h, response, 0, g, true, &mut m)
            .unwrap_err()
            .contains("training"));
        let mut bad = h;
        bad.c += 0.02;
        assert!(solve_channel(&a, bad, response, 0, g, true, &mut m)
            .unwrap_err()
            .contains("heldout"));
        let mut bad = h;
        bad.visible = false;
        assert!(solve_channel(&a, bad, response, 0, g, true, &mut m)
            .unwrap_err()
            .contains("not visible"));
        let mut bad = h;
        bad.c = response.ceiling[0];
        assert!(solve_channel(&a, bad, response, 0, g, true, &mut m)
            .unwrap_err()
            .contains("must be unsaturated"));
        let mut v = a.clone();
        v[0].c = response.ceiling[0] - 0.00001;
        assert!(solve_channel(&v, h, response, 0, g, true, &mut m)
            .unwrap_err()
            .contains("ambiguous"));
        let bright = Response {
            black: [8.; 3],
            floor: [7.; 3],
            ceiling: [9.; 3],
        };
        let a = measured(1., &[0.015625, 0.0078125, 0.00390625], bright, 0);
        let h = measured(1., &[0.03125], bright, 0)[0];
        let mut strict = g;
        strict.max_rounding_radiance_bound = 1e-7;
        assert!(solve_channel(&a, h, bright, 0, strict, true, &mut m)
            .unwrap_err()
            .contains("precision underresolved"));
    }
    #[test]
    fn partial_repair_audits_collar_and_preserves_every_protected_word() {
        let (w, h) = (5, 5);
        let response = resp();
        let mut base = [0.25, 0.5, 0.75, 1.].repeat(w * h);
        base[..4].copy_from_slice(&[-0., 4., -9., 1.]);
        let mut r = base.clone();
        r[..4].copy_from_slice(&[0.25, 0.5, 0.75, 1.]);
        let k = 4 * (2 * w + 2);
        r[k] = 3.25;
        r[k + 1] = -0.75;
        let vis = [1.; 4].repeat(w * h);
        let mut region = [0., 0., 0., 1.].repeat(w * h);
        region[k..k + 4].fill(1.);
        let gains = [1., 0.5, 0.125, 0.0625];
        let captures = gains.map(|gain| {
            r.chunks_exact(4)
                .flat_map(|p| {
                    [
                        response.projected(0, gain, p[0] as f64) as f32,
                        response.projected(1, gain, p[1] as f64) as f32,
                        response.projected(2, gain, p[2] as f64) as f32,
                        1.,
                    ]
                })
                .collect::<Vec<_>>()
        });
        let hold = r
            .chunks_exact(4)
            .flat_map(|p| {
                [
                    response.projected(0, 0.09375, p[0] as f64) as f32,
                    response.projected(1, 0.09375, p[1] as f64) as f32,
                    response.projected(2, 0.09375, p[2] as f64) as f32,
                    1.,
                ]
            })
            .collect::<Vec<_>>();
        let a = gains
            .iter()
            .enumerate()
            .map(|(i, &gain)| Exposure {
                gain,
                capture: &captures[i],
                visibility: &vis,
            })
            .collect::<Vec<_>>();
        let hobs = Exposure {
            gain: 0.09375,
            capture: &hold,
            visibility: &vis,
        };
        let (out, m) = render(&a, hobs, &base, &region, w, h, response, gates()).unwrap();
        assert_eq!(&out[k..k + 4], &r[k..k + 4]);
        assert_eq!(m.active_pixels, 1);
        assert_eq!(m.collar_pixels, 8);
        assert_eq!(m.protected_pixels, 24);
        for i in 0..base.len() {
            if !(k..k + 4).contains(&i) {
                assert_eq!(out[i].to_bits(), base[i].to_bits());
            }
        }
        base[k - 4] += 0.01;
        assert!(render(&a, hobs, &base, &region, w, h, response, gates())
            .unwrap_err()
            .contains("collar"));
    }
}
