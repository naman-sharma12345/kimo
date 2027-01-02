//! Reviewed Lambertian photometric calibration. Actual directional capture
//! responses fit common facing normal and diffuse albedo, then a genuinely
//! independent lit capture validates the measured model. No inferred shape,
//! shadow rays, specular or arbitrary BRDF.
pub(super) const PROFILE: &str = "reviewed_directional_capture_lambertian_plate_relight_v1";
pub(super) type V = [f64; 3];
type M = [[f64; 3]; 3];
const MIN_DIRECTION_SEPARATION: f64 = 0.1;
const MAX_RGB: f64 = 1_000_000.;
const MAX_TRAINING: usize = 6;

fn dot(a: V, b: V) -> f64 {
    (0..3).map(|j| a[j] * b[j]).sum()
}
fn norm(a: V) -> f64 {
    a[0].hypot(a[1]).hypot(a[2])
}
fn add(a: V, b: V) -> V {
    std::array::from_fn(|j| a[j] + b[j])
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|j| a[j] - b[j])
}
fn mul(a: V, s: f64) -> V {
    a.map(|v| v * s)
}
fn unit(v: V) -> Result<V, String> {
    let n = norm(v);
    if !n.is_finite() || (n - 1.).abs() > 1e-7 {
        return Err(
            "plate relight requires finite calibrated unit direction (camera-facing +Z)".into(),
        );
    }
    Ok(v.map(|x| x / n))
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Light {
    pub direction: V,
    pub irradiance: f64,
}
impl Light {
    pub(super) fn new(direction: V, irradiance: f64) -> Result<Self, String> {
        if !(1. / 256. ..=64.).contains(&irradiance) {
            return Err(
                "plate relight calibrated neutral irradiance outside bounded positive profile"
                    .into(),
            );
        }
        Ok(Self {
            direction: unit(direction)?,
            irradiance,
        })
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct NewLight {
    pub direction: V,
    pub irradiance: V,
}
impl NewLight {
    pub(super) fn new(direction: V, irradiance: V) -> Result<Self, String> {
        if irradiance.iter().any(|v| !(0. ..=64.).contains(v)) || irradiance == [0.; 3] {
            return Err("plate relight new directional RGB irradiance requires bounded nonnegative nonzero light".into());
        }
        Ok(Self {
            direction: unit(direction)?,
            irradiance,
        })
    }
}
pub(super) fn validate_lights(
    training: &[Light],
    heldout: Light,
    new: &[NewLight],
) -> Result<(), String> {
    if !(4..=MAX_TRAINING).contains(&training.len()) || !(1..=8).contains(&new.len()) {
        return Err(
            "plate relight requires 4..6 calibrated training lights and 1..8 new authored lights"
                .into(),
        );
    }
    for (i, a) in training.iter().chain(std::iter::once(&heldout)).enumerate() {
        for b in &training[..i.min(training.len())] {
            if norm(sub(a.direction, b.direction)) < MIN_DIRECTION_SEPARATION {
                return Err("plate relight each training and independently heldout direction must be separated by at least 0.1 unit-vector chord".into());
            }
        }
    }
    Ok(())
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Gates {
    pub min_lit_signal: f64,
    pub min_identifiable_albedo: f64,
    pub min_lit_cos: f64,
    pub min_view_cos: f64,
    pub max_condition: f64,
    pub max_rank_error: f64,
    pub max_capture_residual: f64,
    pub max_diffuse_residual: f64,
    pub max_normal_uncertainty: f64,
    pub max_albedo_uncertainty: f64,
}
impl Gates {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(1e-5..=1.).contains(&self.min_lit_signal)
            || !(1e-4..=0.5).contains(&self.min_identifiable_albedo)
            || !(0.01..=0.5).contains(&self.min_lit_cos)
            || !(0.01..=0.5).contains(&self.min_view_cos)
            || !(2. ..=512.).contains(&self.max_condition)
            || !(1e-7..=0.02).contains(&self.max_rank_error)
            || !(1e-7..=0.01).contains(&self.max_capture_residual)
            || !(1e-7..=0.02).contains(&self.max_diffuse_residual)
            || !(1e-6..=0.05).contains(&self.max_normal_uncertainty)
            || !(1e-6..=0.05).contains(&self.max_albedo_uncertainty)
            || self.min_lit_signal <= 2. * self.max_capture_residual
        {
            return Err("plate relight invalid reviewed rank/precision/signal gates".into());
        }
        Ok(())
    }
}
fn matrix_norm(a: M) -> f64 {
    a.iter()
        .map(|r| r.iter().map(|v| v.abs()).sum::<f64>())
        .fold(0., f64::max)
}
fn cholesky(a: M) -> Result<M, String> {
    let scale = matrix_norm(a);
    if !scale.is_finite() || scale <= 0. {
        return Err("plate relight directional Gram matrix nonfinite or empty".into());
    }
    let mut l = [[0.; 3]; 3];
    for i in 0..3 {
        for j in 0..=i {
            let d = a[i][j] - (0..j).map(|k| l[i][k] * l[j][k]).sum::<f64>();
            if i == j {
                if d <= 1e-12 * scale {
                    return Err(
                        "plate relight directional Gram matrix rank deficient or unresolved".into(),
                    );
                }
                l[i][i] = d.sqrt();
            } else {
                l[i][j] = d / l[j][j];
            }
        }
    }
    Ok(l)
}
fn chol_solve(l: M, b: V) -> V {
    let mut y = [0.; 3];
    let mut x = [0.; 3];
    for i in 0..3 {
        y[i] = (b[i] - (0..i).map(|j| l[i][j] * y[j]).sum::<f64>()) / l[i][i];
    }
    for i in (0..3).rev() {
        x[i] = (y[i] - (i + 1..3).map(|j| l[j][i] * x[j]).sum::<f64>()) / l[i][i];
    }
    x
}
#[derive(Clone, Debug)]
struct Rig {
    coef: [V; MAX_TRAINING],
    condition: f64,
    support: usize,
    projection_residual: f64,
}
fn rig(lights: &[Light], mask: usize, g: Gates) -> Result<Rig, String> {
    let n = mask.count_ones() as usize;
    if n < 3 {
        return Err(
            "plate relight requires at least three visible positive independent training lights"
                .into(),
        );
    }
    let mut rows = [[0.; 3]; MAX_TRAINING];
    let mut gram = [[0.; 3]; 3];
    for (i, l) in lights.iter().enumerate() {
        if mask & (1 << i) == 0 {
            continue;
        }
        rows[i] = mul(l.direction, l.irradiance);
        for j in 0..3 {
            for k in 0..3 {
                gram[j][k] += rows[i][j] * rows[i][k];
            }
        }
    }
    let chol = cholesky(gram)?;
    let mut inv = [[0.; 3]; 3];
    for j in 0..3 {
        let mut b = [0.; 3];
        b[j] = 1.;
        let col = chol_solve(chol, b);
        for k in 0..3 {
            inv[k][j] = col[k];
        }
    }
    // Inverse residual gives an a posteriori ||G^-1||_infinity bound:
    // if ||I-G*X||<1, ||G^-1|| <= ||X||/(1-||I-GX||).
    let residual: M = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            (if i == j { 1. } else { 0. }) - (0..3).map(|k| gram[i][k] * inv[k][j]).sum::<f64>()
        })
    });
    let defect = matrix_norm(residual) + 128. * f64::EPSILON * matrix_norm(gram) * matrix_norm(inv);
    let condition = matrix_norm(gram) * matrix_norm(inv) / (1. - defect);
    if !defect.is_finite() || defect > 1e-9 || !condition.is_finite() || condition > g.max_condition
    {
        return Err(format!(
            "plate relight measured directional Gram conditioning unresolved: bound {condition}"
        ));
    }
    let coef = std::array::from_fn(|i| chol_solve(chol, rows[i]));
    let projected: M = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            (if i == j { 1. } else { 0. })
                - (0..lights.len())
                    .map(|k| coef[k][i] * rows[k][j])
                    .sum::<f64>()
        })
    });
    let projection_residual = matrix_norm(projected);
    if !projection_residual.is_finite() || projection_residual > 1e-9 {
        return Err("plate relight directional pseudoinverse residual unresolved".into());
    }
    Ok(Rig {
        coef,
        condition,
        support: n,
        projection_residual,
    })
}
fn half_ulp(c: f32) -> f64 {
    let a = c.abs();
    let b = f32::from_bits(a.to_bits() + 1);
    (f64::from(b) - f64::from(a)) * 0.5
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Class {
    Dark,
    Lit,
}
#[derive(Clone, Copy, Debug)]
struct Obs {
    light: Light,
    c: [f32; 3],
    visible: bool,
}
fn darkness(o: Obs, p: [f32; 3], g: Gates) -> Result<Class, String> {
    let d = std::array::from_fn::<_, 3, _>(|j| f64::from(o.c[j]) - f64::from(p[j]));
    if d.iter().any(|v| *v < -g.max_capture_residual) {
        return Err("plate relight measured negative direct diffuse contribution".into());
    }
    let peak = d.into_iter().fold(0., f64::max);
    if peak >= g.min_lit_signal {
        return Ok(Class::Lit);
    }
    let abs = d.into_iter().map(f64::abs).fold(0., f64::max);
    if abs <= g.max_capture_residual && abs / o.light.irradiance <= g.max_diffuse_residual {
        return Ok(Class::Dark);
    }
    Err("plate relight visible illumination signal ambiguous between dark and resolvable positive observation".into())
}
#[derive(Clone, Copy, Debug)]
struct Model {
    n: V,
    a: V,
}
#[derive(Default, Debug)]
pub(super) struct Metrics {
    pub active_pixels: usize,
    pub protected_pixels: usize,
    pub positive_training_observations: usize,
    pub dark_training_observations: usize,
    pub excluded_training_observations: usize,
    pub min_lit_support: Option<usize>,
    pub max_condition_bound: f64,
    pub max_rank_error: f64,
    pub max_normal_uncertainty: f64,
    pub max_albedo_uncertainty: f64,
    pub max_training_capture_residual: f64,
    pub max_training_diffuse_residual: f64,
    pub max_holdout_capture_residual: f64,
    pub max_holdout_diffuse_residual: f64,
    pub min_heldout_cos: Option<f64>,
    pub min_view_cos: Option<f64>,
    pub max_training_observation_rounding: f64,
    pub max_heldout_observation_rounding: f64,
    pub back_facing_new_light_pixels: usize,
}
fn eval(p: [f32; 3], m: Model, l: Light) -> (V, V) {
    let cosine = dot(m.n, l.direction).max(0.);
    let d = mul(m.a, cosine);
    let cap = std::array::from_fn(|j| d[j].mul_add(l.irradiance, f64::from(p[j])));
    (cap, d)
}
fn capture_check(
    p: [f32; 3],
    o: Obs,
    c: Class,
    fit: Model,
    stored: Model,
    g: Gates,
    heldout: bool,
    m: &mut Metrics,
) -> Result<(), String> {
    let label = if heldout { "heldout" } else { "training" };
    let cosine = dot(fit.n, o.light.direction).min(dot(stored.n, o.light.direction));
    if c == Class::Lit && cosine < g.min_lit_cos {
        return Err(format!("plate relight {label} observed positive illumination is inconsistent with resolved lit normal"));
    }
    let mut cap = 0f64;
    let mut diff = 0f64;
    let mut precision = 0f64;
    for model in [fit, stored] {
        let (r, d) = eval(p, model, o.light);
        for j in 0..3 {
            let actual = f64::from(o.c[j]);
            let normalized = (actual - f64::from(p[j])) / o.light.irradiance;
            cap = cap
                .max((actual - r[j]).abs())
                .max((actual - f64::from(r[j] as f32)).abs());
            diff = diff.max((normalized - d[j]).abs());
        }
    }
    if cap > g.max_capture_residual || diff > g.max_diffuse_residual {
        return Err(format!("plate relight {label} measured diffuse/capture residual {diff}/{cap} exceeds reviewed gate"));
    }
    for j in 0..3 {
        let rounding = (half_ulp(o.c[j]) + half_ulp(p[j])) / o.light.irradiance;
        let bound = if c == Class::Lit {
            rounding / cosine
        } else {
            rounding
        };
        let limit = if c == Class::Lit {
            g.max_albedo_uncertainty
        } else {
            g.max_diffuse_residual
        };
        if !bound.is_finite() || bound > limit {
            return Err(format!("plate relight {label} FLOAT32 capture precision underresolved: individual normalized bound {bound}"));
        }
        precision = precision.max(bound);
    }
    if heldout {
        m.max_holdout_capture_residual = m.max_holdout_capture_residual.max(cap);
        m.max_holdout_diffuse_residual = m.max_holdout_diffuse_residual.max(diff);
        m.max_heldout_observation_rounding = m.max_heldout_observation_rounding.max(precision);
        m.min_heldout_cos = Some(m.min_heldout_cos.map_or(cosine, |v| v.min(cosine)));
    } else {
        m.max_training_capture_residual = m.max_training_capture_residual.max(cap);
        m.max_training_diffuse_residual = m.max_training_diffuse_residual.max(diff);
        m.max_training_observation_rounding = m.max_training_observation_rounding.max(precision);
    }
    Ok(())
}
fn fit_pixel(
    p: [f32; 3],
    obs: &[Obs],
    heldout: Obs,
    rigs: &[Result<Rig, String>],
    g: Gates,
    m: &mut Metrics,
) -> Result<Model, String> {
    let mut kinds = [None; MAX_TRAINING];
    let mut mask = 0usize;
    for (i, o) in obs.iter().enumerate() {
        if !o.visible {
            m.excluded_training_observations += 1;
            continue;
        }
        let k = darkness(*o, p, g).map_err(|e| format!("training {i}: {e}"))?;
        kinds[i] = Some(k);
        if k == Class::Lit {
            mask |= 1 << i;
            m.positive_training_observations += 1;
        } else {
            m.dark_training_observations += 1;
        }
    }
    let rig = rigs[mask].as_ref().map_err(|e| e.clone())?;
    m.min_lit_support = Some(
        m.min_lit_support
            .map_or(rig.support, |v| v.min(rig.support)),
    );
    m.max_condition_bound = m.max_condition_bound.max(rig.condition);
    // gradient per color channel, plus component-wise conservative actual
    // capture/ambient half-ULP propagation through the fixed inverse.
    let mut grads = [[0.; 3]; 3];
    let mut errs = [[0.; 3]; 3];
    for j in 0..3 {
        for k in 0..3 {
            let mut magnitude = 0.;
            for (i, o) in obs.iter().enumerate() {
                if mask & (1 << i) == 0 {
                    continue;
                }
                let weight = rig.coef[i][k];
                let delta = f64::from(o.c[j]) - f64::from(p[j]);
                let v = weight * delta;
                grads[j][k] += v;
                magnitude += v.abs();
                errs[j][k] += weight.abs() * (half_ulp(o.c[j]) + half_ulp(p[j]));
            }
            // Conservative arithmetic allowance from the checked Gram
            // condition and inverse closure, beyond stored capture words.
            errs[j][k] += (128. * f64::EPSILON * rig.condition + rig.projection_residual)
                * (magnitude + norm(grads[j]) + 1.);
        }
    }
    let s = add(add(grads[0], grads[1]), grads[2]);
    let len = norm(s);
    let uncertainty = norm(add(add(errs[0], errs[1]), errs[2]));
    if !len.is_finite()
        || len < g.min_identifiable_albedo
        || !uncertainty.is_finite()
        || uncertainty >= len * 0.25
    {
        return Err(
            "plate relight dark/underidentified normal or unresolved capture precision".into(),
        );
    }
    let n = mul(s, 1. / len);
    if n[2] < g.min_view_cos {
        return Err("plate relight fitted normal not resolved camera-facing".into());
    }
    let raw = n.map(|v| f64::from(v as f32));
    let raw_len = norm(raw);
    if (raw_len - 1.).abs() > 1e-6 {
        return Err("plate relight encoded normal not unit within FLOAT32 profile".into());
    }
    let n32 = mul(raw, 1. / raw_len);
    if n32[2] < g.min_view_cos {
        return Err("plate relight encoded normal not resolved camera-facing".into());
    }
    // For nonzero s and perturbation ||ds||<=u<len, normalized vector
    // chord error <=2u/(len-u). Include actual FLOAT32 model direction.
    let normal_bound = 2. * uncertainty / (len - uncertainty) + norm(sub(n, n32));
    if normal_bound > g.max_normal_uncertainty {
        return Err(format!(
            "plate relight normal capture precision underresolved: chord bound {normal_bound}"
        ));
    }
    let a: V = std::array::from_fn(|j| dot(grads[j], n));
    if a.iter().any(|v| !(0. ..=1.).contains(v))
        || a.into_iter().fold(0., f64::max) < g.min_identifiable_albedo
    {
        return Err(
            "plate relight nonphysical or unidentifiable shared-normal diffuse albedo".into(),
        );
    }
    let a32 = a.map(|v| f64::from(v as f32));
    let fit = Model { n, a };
    let stored = Model { n: n32, a: a32 };
    for j in 0..3 {
        let rank = norm(sub(grads[j], mul(n, a[j]))).max(norm(sub(grads[j], mul(n32, a32[j]))));
        if rank > g.max_rank_error {
            return Err(format!(
                "plate relight common rank-one diffuse fit mismatch {rank}, channel {j}"
            ));
        }
        let u = norm(errs[j]);
        let bound = u + (norm(grads[j]) + u) * normal_bound + (a[j] - a32[j]).abs();
        if !bound.is_finite() || bound > g.max_albedo_uncertainty {
            return Err(format!(
                "plate relight diffuse albedo capture precision underresolved: bound {bound}"
            ));
        }
        m.max_rank_error = m.max_rank_error.max(rank);
        m.max_albedo_uncertainty = m.max_albedo_uncertainty.max(bound);
    }
    m.max_normal_uncertainty = m.max_normal_uncertainty.max(normal_bound);
    let facing = n[2].min(n32[2]);
    m.min_view_cos = Some(m.min_view_cos.map_or(facing, |v| v.min(facing)));
    for (i, o) in obs.iter().enumerate() {
        if let Some(k) = kinds[i] {
            capture_check(p, *o, k, fit, stored, g, false, m)
                .map_err(|e| format!("training {i}: {e}"))?;
        }
    }
    if !heldout.visible {
        return Err(
            "plate relight independent heldout capture is not visible at active sample".into(),
        );
    }
    if darkness(heldout, p, g).map_err(|e| format!("heldout: {e}"))? != Class::Lit {
        return Err(
            "plate relight independent heldout must contain resolved positive illumination".into(),
        );
    }
    capture_check(p, heldout, Class::Lit, fit, stored, g, true, m)?;
    Ok(stored)
}
pub(super) fn validate_picture(p: &[f32], w: usize, h: usize) -> Result<(), String> {
    if w == 0
        || h == 0
        || w > 4096
        || h > 4096
        || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(p.len())
    {
        return Err("plate relight exact bounded picture raster required".into());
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
                "plate relight finite bounded opaque actual RGB required at pixel {i}"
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
            return Err(format!(
                "plate relight explicit binary grayscale visibility/repair required at pixel {i}"
            ));
        }
    }
    Ok(())
}
#[derive(Clone, Copy)]
pub(super) struct Exposure<'a> {
    pub light: Light,
    pub capture: &'a [f32],
    pub visibility: &'a [f32],
}
pub(super) fn render(
    train: &[Exposure<'_>],
    heldout: Exposure<'_>,
    ambient: &[f32],
    base: &[f32],
    region: &[f32],
    new: &[NewLight],
    w: usize,
    h: usize,
    g: Gates,
) -> Result<(Vec<f32>, Metrics), String> {
    g.validate()?;
    let lights = train.iter().map(|e| e.light).collect::<Vec<_>>();
    validate_lights(&lights, heldout.light, new)?;
    let count = 1usize << lights.len();
    let rigs = (0..count)
        .map(|mask| rig(&lights, mask, g))
        .collect::<Vec<_>>();
    // Even an entirely protected frame cannot legitimize a degenerate
    // declared overall calibration rig. Used lit subsets are gated too.
    rigs[count - 1].as_ref().map_err(|e| e.clone())?;
    validate_picture(ambient, w, h)?;
    validate_picture(base, w, h)?;
    validate_mask(region, w, h)?;
    for (i, e) in train.iter().chain(std::iter::once(&heldout)).enumerate() {
        validate_picture(e.capture, w, h).map_err(|e| format!("capture {i}: {e}"))?;
        validate_mask(e.visibility, w, h).map_err(|e| format!("visibility {i}: {e}"))?;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(base.len())
        .map_err(|e| e.to_string())?;
    let mut metrics = Metrics::default();
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            let k = 4 * (y * w + x);
            if region[k] == 0. {
                out.extend_from_slice(&base[k..][..4]);
                metrics.protected_pixels += 1;
                continue;
            }
            let p = std::array::from_fn(|j| ambient[k + j]);
            let obs: [Obs; MAX_TRAINING] = std::array::from_fn(|i| {
                if let Some(e) = train.get(i) {
                    Obs {
                        light: e.light,
                        c: std::array::from_fn(|j| e.capture[k + j]),
                        visible: e.visibility[k] == 1.,
                    }
                } else {
                    Obs {
                        light: heldout.light,
                        c: [0.; 3],
                        visible: false,
                    }
                }
            });
            let hobs = Obs {
                light: heldout.light,
                c: std::array::from_fn(|j| heldout.capture[k + j]),
                visible: heldout.visibility[k] == 1.,
            };
            let model = fit_pixel(p, &obs[..train.len()], hobs, &rigs, g, &mut metrics)
                .map_err(|e| format!("pixel ({x},{y}): {e}"))?;
            let mut total = [0.; 3];
            for l in new {
                let c = dot(model.n, l.direction).max(0.);
                if c == 0. {
                    metrics.back_facing_new_light_pixels += 1;
                }
                total = add(total, mul(l.irradiance, c));
            }
            for j in 0..3 {
                let value = model.a[j].mul_add(total[j], f64::from(p[j])) as f32;
                if !value.is_finite() {
                    return Err("plate relight result not representable as finite FLOAT32".into());
                }
                out.push(value);
            }
            out.push(1.);
            metrics.active_pixels += 1;
        }
    }
    Ok((out, metrics))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn gates() -> Gates {
        Gates {
            min_lit_signal: 0.002,
            min_identifiable_albedo: 0.01,
            min_lit_cos: 0.04,
            min_view_cos: 0.04,
            max_condition: 64.,
            max_rank_error: 2e-6,
            max_capture_residual: 2e-6,
            max_diffuse_residual: 2e-6,
            max_normal_uncertainty: 2e-5,
            max_albedo_uncertainty: 2e-5,
        }
    }
    fn lights() -> (Vec<Light>, Light) {
        let v = [
            [0.6, 0., 0.8],
            [-0.6, 0., 0.8],
            [0., 0.6, 0.8],
            [0., -0.6, 0.8],
            [0., 0., 1.],
        ];
        (
            v.into_iter().map(|v| Light::new(v, 1.).unwrap()).collect(),
            Light::new([0.36, 0.48, 0.8], 1.25).unwrap(),
        )
    }
    fn observed(p: [f32; 3], a: V, n: V, l: Light) -> Obs {
        // Direct independently known Lambert response for fixtures.
        let c = dot(n, l.direction).max(0.) * l.irradiance;
        Obs {
            light: l,
            c: std::array::from_fn(|j| (f64::from(p[j]) + a[j] * c) as f32),
            visible: true,
        }
    }
    #[test]
    fn measured_shared_normal_and_rgb_albedo_then_independent_lit_validation() {
        let g = gates();
        let (lights, h) = lights();
        let rigs = (0..1 << lights.len())
            .map(|m| rig(&lights, m, g))
            .collect::<Vec<_>>();
        let n = [0.0, 0.0, 1.0];
        let a = [0.4, 0.2, 0.6];
        let p = [-0.125, 0.25, 1.25];
        let obs = lights
            .iter()
            .map(|&l| observed(p, a, n, l))
            .collect::<Vec<_>>();
        let hold = observed(p, a, n, h);
        let mut m = Metrics::default();
        let model = fit_pixel(p, &obs, hold, &rigs, g, &mut m).unwrap();
        assert!(norm(sub(model.n, n)) < 1e-7 && norm(sub(model.a, a)) < 1e-6);
        assert!(
            m.max_normal_uncertainty < g.max_normal_uncertainty
                && m.min_heldout_cos.unwrap() > 0.79
        );
    }
    #[test]
    fn strict_dark_rank_holdout_and_degenerate_rig_refusals() {
        let g = gates();
        let (lights, h) = lights();
        let rigs = (0..1 << lights.len())
            .map(|m| rig(&lights, m, g))
            .collect::<Vec<_>>();
        let p = [0.125, 0.25, -0.125];
        let a = [0.3, 0.4, 0.5];
        let n = [0., 0., 1.];
        let obs = lights
            .iter()
            .map(|&l| observed(p, a, n, l))
            .collect::<Vec<_>>();
        let hobs = observed(p, a, n, h);
        let mut m = Metrics::default();
        let mut b = obs.clone();
        b[0].c[1] += 0.03;
        assert!(fit_pixel(p, &b, hobs, &rigs, g, &mut m)
            .unwrap_err()
            .contains("rank-one"));
        let mut b = hobs;
        b.c[0] += 0.03;
        assert!(fit_pixel(p, &obs, b, &rigs, g, &mut m)
            .unwrap_err()
            .contains("heldout"));
        let mut b = hobs;
        b.visible = false;
        assert!(fit_pixel(p, &obs, b, &rigs, g, &mut m)
            .unwrap_err()
            .contains("not visible"));
        let mut b = hobs;
        b.c = p;
        assert!(fit_pixel(p, &obs, b, &rigs, g, &mut m)
            .unwrap_err()
            .contains("positive illumination"));
        let b = obs.iter().map(|o| Obs { c: p, ..*o }).collect::<Vec<_>>();
        assert!(fit_pixel(p, &b, hobs, &rigs, g, &mut m)
            .unwrap_err()
            .contains("at least three"));
        let l = [
            [0., 0., 1.],
            [0.6, 0., 0.8],
            [-0.6, 0., 0.8],
            [0.8, 0., 0.6],
        ]
        .map(|x| Light::new(x, 1.).unwrap());
        assert!(rig(&l, 15, g).unwrap_err().contains("rank deficient"));
    }
    #[test]
    fn actual_relit_picture_retains_protected_signed_words_and_backfaces_contribute_zero() {
        let g = gates();
        let (lights, h) = lights();
        let p = [-0.125, 0.25, 1.25];
        let a = [0.4, 0.2, 0.6];
        let n = [0., 0., 1.];
        let opaque = |a: [f32; 3]| [a[0], a[1], a[2], 1.].repeat(9);
        let ambient = opaque(p);
        let base = opaque([-0., 3., -4.]);
        let vis = [1.; 4].repeat(9);
        let captures = lights
            .iter()
            .map(|&l| opaque(observed(p, a, n, l).c))
            .collect::<Vec<_>>();
        let held = opaque(observed(p, a, n, h).c);
        let exposure = lights
            .iter()
            .enumerate()
            .map(|(i, &light)| Exposure {
                light,
                capture: &captures[i],
                visibility: &vis,
            })
            .collect::<Vec<_>>();
        let held = Exposure {
            light: h,
            capture: &held,
            visibility: &vis,
        };
        let mut mask = [0., 0., 0., 1.].repeat(9);
        mask[16..20].fill(1.);
        let new = [
            NewLight::new([0., 0., 1.], [2., 0.5, 1.]).unwrap(),
            NewLight::new([0., 0., -1.], [64.; 3]).unwrap(),
        ];
        let (out, m) = render(&exposure, held, &ambient, &base, &mask, &new, 3, 3, g).unwrap();
        assert_eq!(m.active_pixels, 1);
        assert_eq!(m.protected_pixels, 8);
        assert_eq!(m.back_facing_new_light_pixels, 1);
        let expected = [0.675, 0.35, 1.85, 1.];
        for i in 0..out.len() {
            if (16..20).contains(&i) {
                assert!((out[i] - expected[i - 16]).abs() < 2e-6);
            } else {
                assert_eq!(out[i].to_bits(), base[i].to_bits());
            }
        }
    }
}
