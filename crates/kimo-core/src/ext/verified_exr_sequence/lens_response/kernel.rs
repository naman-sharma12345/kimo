//! Reviewed field-dependent additive optical emitter response.
//! Actual dark and twelve primary recordings establish a static RGB
//! transfer atlas; separately captured mixed emitters and their actual
//! simultaneous pair validate the declared linear field/spectral model.
//! No guessed lens, hidden glare-free image or inferred source visibility.
pub(super) const PROFILE: &str = "reviewed_measured_field_lens_emitter_response_v1";
pub(super) const MAX_TARGET_TERMS: usize = 120_000_000;
pub(super) const MAX_CALIBRATION_TERMS: usize = 400_000_000;
const MAX_RAW: f64 = 1e6;
const MAX_STRENGTH: f64 = 64.;
const MIN_STRENGTH: f64 = 1. / 256.;
#[derive(Clone, Copy, Debug)]
pub(super) struct Emitter {
    pub position: [f64; 2],
    pub energy: [f64; 3],
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Gates {
    pub heldout_abs: f64,
    pub pair_abs: f64,
    pub residual_relative: f64,
    pub precision_abs: f64,
    pub precision_relative: f64,
}
impl Gates {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(1e-8..=0.02).contains(&self.heldout_abs)
            || !(1e-8..=0.02).contains(&self.pair_abs)
            || !(0. ..=0.005).contains(&self.residual_relative)
            || !(1e-9..=0.001).contains(&self.precision_abs)
            || !(0. ..=0.001).contains(&self.precision_relative)
        {
            return Err("lens response requires strict finite heldout, superposition and precision gates within the bounded profile".into());
        }
        Ok(())
    }
    fn precision(self, x: f64) -> f64 {
        self.precision_abs + self.precision_relative * x
    }
    fn held(self, x: f64) -> f64 {
        self.heldout_abs + self.residual_relative * x
    }
    fn pair(self, x: f64) -> f64 {
        self.pair_abs + self.residual_relative * x
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Field {
    min: [f64; 2],
    max: [f64; 2],
    strength: [[f64; 3]; 4],
    minimum_strength: [f64; 3],
    weight_uncertainty: f64,
}
impl Field {
    pub(super) fn new(
        min: [f64; 2],
        max: [f64; 2],
        w: usize,
        h: usize,
        strength: [[f64; 3]; 4],
    ) -> Result<Self, String> {
        if w == 0
            || h == 0
            || !(0..2).all(|k| {
                let size = if k == 0 { w as f64 } else { h as f64 };
                (-size..=2. * size).contains(&min[k])
                    && (-size..=2. * size).contains(&max[k])
                    && max[k] - min[k] >= 1.
            })
        {
            return Err("lens response requires bounded finite calibrated field rectangle, at least one pixel span each axis".into());
        }
        if strength
            .iter()
            .flatten()
            .any(|v| !(MIN_STRENGTH..=MAX_STRENGTH).contains(v))
        {
            return Err("lens response training requires bounded finite positive individual RGB primary strengths".into());
        }
        let minimum_strength =
            std::array::from_fn(|c| strength.iter().map(|s| s[c]).fold(f64::INFINITY, f64::min));
        // Conservative absolute allowance for finite f64 field-weight
        // evaluation on bounded coordinates and >=1px field spans.
        // Calibration parameters are reviewed exact f64 values.
        let coordinate_scale = min.into_iter().chain(max).map(f64::abs).fold(1., f64::max);
        let span = (max[0] - min[0]).min(max[1] - min[1]);
        let weight_uncertainty = 256. * f64::EPSILON * (1. + coordinate_scale / span);
        Ok(Self {
            min,
            max,
            strength,
            minimum_strength,
            weight_uncertainty,
        })
    }
    pub(super) fn corners(self) -> [[f64; 2]; 4] {
        [
            self.min,
            [self.max[0], self.min[1]],
            [self.min[0], self.max[1]],
            self.max,
        ]
    }
    fn uv(self, p: [f64; 2]) -> Result<[f64; 2], String> {
        if !((self.min[0]..=self.max[0]).contains(&p[0])
            && (self.min[1]..=self.max[1]).contains(&p[1]))
        {
            return Err("lens response emitter position outside reviewed calibrated field; no extrapolation".into());
        }
        let u = std::array::from_fn(|i| (p[i] - self.min[i]) / (self.max[i] - self.min[i]));
        if u.iter().any(|x| !(0. ..=1.).contains(x)) {
            return Err("lens response field interpolation coordinate unresolved".into());
        }
        Ok(u)
    }
    fn single_energy(self, e: Emitter) -> Result<(), String> {
        self.uv(e.position)?;
        if (0..3).any(|c| !(0. ..=self.minimum_strength[c]).contains(&e.energy[c])) {
            return Err("lens response emitter RGB energy exceeds reviewed individual primary calibration range".into());
        }
        Ok(())
    }
    pub(super) fn holdout_range(self, a: Emitter, b: Emitter) -> Result<[f64; 3], String> {
        self.single_energy(a)?;
        self.single_energy(b)?;
        let ua = self.uv(a.position)?;
        let ub = self.uv(b.position)?;
        if ua
            .into_iter()
            .chain(ub)
            .any(|x| !(1. / 16. ..=15. / 16.).contains(&x))
            || (ua[0] - ub[0]).hypot(ua[1] - ub[1]) < 1. / 8.
            || a.energy.into_iter().chain(b.energy).any(|x| x <= 0.)
        {
            return Err("lens response requires two genuinely separate interior mixed-color heldout emitter positions and positive RGB energy".into());
        }
        let sa = a.energy.iter().sum::<f64>();
        let sb = b.energy.iter().sum::<f64>();
        let mix = (0..3)
            .map(|i| (a.energy[i] / sa - b.energy[i] / sb).powi(2))
            .sum::<f64>()
            .sqrt();
        if mix < 1. / 16. {
            return Err("lens response independent heldouts require distinguishable RGB mixtures, not only brightness scaling".into());
        }
        Ok(std::array::from_fn(|i| a.energy[i] + b.energy[i]))
    }
    pub(super) fn mix(self, emitters: &[Emitter], aggregate: [f64; 3]) -> Result<Mix, String> {
        if emitters.len() > 8 {
            return Err(
                "lens response requires at most eight authored visible emitters per frame".into(),
            );
        }
        let mut result = Mix {
            coeff: [0.; 12],
            coeff_uncertainty: [0.; 12],
            emitter_count: emitters.len(),
        };
        let mut sum = [0.; 3];
        for &e in emitters {
            self.single_energy(e)?;
            let [u, v] = self.uv(e.position)?;
            let w = [(1. - u) * (1. - v), u * (1. - v), (1. - u) * v, u * v];
            if w.iter().any(|x| !x.is_finite() || *x < 0.)
                || (w.iter().sum::<f64>() - 1.).abs() > 2e-12
            {
                return Err(
                    "lens response nonnegative field partition normalization unresolved".into(),
                );
            }
            for c in 0..3 {
                sum[c] += e.energy[c];
                if e.energy[c] == 0. {
                    continue;
                }
                for k in 0..4 {
                    let i = k * 3 + c;
                    let scale = e.energy[c] / self.strength[k][c];
                    let add = w[k] * scale;
                    result.coeff[i] += add;
                    result.coeff_uncertainty[i] +=
                        self.weight_uncertainty * scale + round_bound(add.abs() + scale);
                }
            }
        }
        if (0..3).any(|c| !sum[c].is_finite() || sum[c] > aggregate[c]) {
            return Err("lens response aggregate RGB energy exceeds actual reviewed simultaneous-pair calibration range".into());
        }
        if result
            .coeff
            .iter()
            .chain(&result.coeff_uncertainty)
            .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(
                "lens response aggregate convex field/color coefficients unresolved".into(),
            );
        }
        Ok(result)
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Mix {
    coeff: [f64; 12],
    coeff_uncertainty: [f64; 12],
    pub emitter_count: usize,
}
impl Mix {
    fn empty(self) -> bool {
        self.coeff.into_iter().all(|x| x == 0.)
    }
}
#[derive(Clone, Copy)]
pub(super) struct Atlas<'a> {
    pub dark: &'a [f32],
    pub captures: [&'a [f32]; 12],
    pub saturation: [f64; 3],
}
#[derive(Default, Debug)]
pub(super) struct CalibrationMetrics {
    pub max_normalized_response: f64,
    pub max_normalized_uncertainty: f64,
    pub max_heldout_residual: [f64; 3],
    pub max_heldout_bound: [f64; 3],
    pub max_pair_superposition_residual: f64,
    pub max_pair_superposition_bound: f64,
    pub max_model_prediction_uncertainty: f64,
    pub exact_zero_response_channels: usize,
    pub validated_primary_channels: usize,
    pub calibration_terms: usize,
}
#[derive(Default, Debug)]
pub(super) struct TargetMetrics {
    pub active_pixels: usize,
    pub protected_pixels: usize,
    pub changed_rgb_pixels: usize,
    pub exact_zero_increment_pixels: usize,
    pub max_increment: f64,
    pub max_model_uncertainty: f64,
    pub max_output_uncertainty: f64,
    pub weighted_terms: usize,
}
fn round_bound(scale: f64) -> f64 {
    128. * f64::EPSILON * scale
}
fn half_ulp(x: f32) -> f64 {
    let a = x.abs();
    let b = f32::from_bits(a.to_bits() + 1);
    (f64::from(b) - f64::from(a)) * 0.5
}
fn validate_sat(s: [f64; 3]) -> Result<(), String> {
    if s.iter()
        .any(|x| !(*x > 0. && *x <= MAX_RAW && x.is_finite()))
    {
        return Err(
            "lens response requires positive finite bounded recorded detector saturation RGB"
                .into(),
        );
    }
    Ok(())
}
#[derive(Clone, Copy)]
struct Obs {
    value: f64,
    uncertainty: f64,
}
fn raw(raw: f32, saturation: f64) -> Result<(f64, f64), String> {
    let v = f64::from(raw);
    let e = half_ulp(raw);
    if !(-64. ..=MAX_RAW).contains(&v) || !e.is_finite() || v + e >= saturation {
        return Err("lens response actual calibration sample nonfinite, outside bounded raw domain or at/unresolved against saturation".into());
    }
    Ok((v, e))
}
fn difference(capture: f32, dark: f32, saturation: f64) -> Result<Obs, String> {
    let (v, ve) = raw(capture, saturation)?;
    let (d, de) = raw(dark, saturation)?;
    let x = v - d;
    if x < 0. || !x.is_finite() {
        return Err("lens response measured optical increment below independently recorded dark; no nonphysical negative response clamp".into());
    }
    Ok(Obs {
        value: x,
        uncertainty: ve + de + round_bound(v.abs() + d.abs() + x.abs()),
    })
}
fn opaque(p: &[f32]) -> bool {
    p[3] == 1. && p.iter().all(|x| x.is_finite())
}
fn accumulate(obs: [Obs; 12], mix: Mix) -> Result<Obs, String> {
    // Fixed small positive sum. Coefficients already include calibrated
    // input primary strength inverse; retain actual f64 raw differences.
    let mut v = 0.;
    let mut e = 0.;
    for i in 0..12 {
        let c = mix.coeff[i];
        let ce = mix.coeff_uncertainty[i];
        let o = obs[i];
        v += c * o.value;
        e += c * o.uncertainty + ce * (o.value + o.uncertainty);
    }
    e += round_bound(v.abs() + e);
    if !(0. ..=MAX_RAW).contains(&v) || !e.is_finite() || e < 0. {
        return Err("lens response predicted measured optical increment outside bounded finite physical domain".into());
    }
    Ok(Obs {
        value: v,
        uncertainty: e,
    })
}
fn predicted_domain(o: Obs, dark: f32, saturation: f64, gates: Gates) -> Result<(), String> {
    let (d, e) = raw(dark, saturation)?;
    if d + o.value + o.uncertainty + e + round_bound(d.abs() + o.value) >= saturation {
        return Err("lens response predicted combined detector increment exceeds reviewed unsaturated calibration range".into());
    }
    if o.uncertainty > gates.precision(o.value) {
        return Err(
            "lens response model exceeds reviewed calibrated FLOAT32 precision gate".into(),
        );
    }
    Ok(())
}
fn model_observations(atlas: Atlas<'_>, word: usize) -> Result<[Obs; 12], String> {
    let c = word % 4;
    let mut a = [Obs {
        value: 0.,
        uncertainty: 0.,
    }; 12];
    for (i, p) in atlas.captures.iter().enumerate() {
        a[i] = difference(p[word], atlas.dark[word], atlas.saturation[c])
            .map_err(|e| format!("corner {} primary {}: {e}", i / 3, i % 3))?;
    }
    Ok(a)
}
fn length(w: usize, h: usize) -> Result<usize, String> {
    w.checked_mul(h)
        .filter(|n| *n > 0)
        .and_then(|n| n.checked_mul(4))
        .ok_or("lens response registered raster extent overflow".into())
}
pub(super) fn validate_calibration(
    field: Field,
    atlas: Atlas<'_>,
    a: &[f32],
    b: &[f32],
    pair: &[f32],
    held: [Mix; 3],
    w: usize,
    h: usize,
    gates: Gates,
) -> Result<CalibrationMetrics, String> {
    gates.validate()?;
    validate_sat(atlas.saturation)?;
    let len = length(w, h)?;
    if atlas.dark.len() != len
        || atlas.captures.iter().any(|v| v.len() != len)
        || [a, b, pair].iter().any(|v| v.len() != len)
    {
        return Err("lens response exact registered static calibration raster mismatch".into());
    }
    // 12 actual primary observations, 3 model predictions + actual
    // heldouts and pair test per RGB channel; fixed bounded role visits.
    let terms = (len / 4)
        .checked_mul(3 * (12 + 36 + 3 + 1))
        .ok_or("lens response calibration term extent overflow")?;
    if terms > MAX_CALIBRATION_TERMS {
        return Err("lens response total static calibration term budget exceeded".into());
    }
    let mut m = CalibrationMetrics {
        calibration_terms: terms,
        ..Default::default()
    };
    for i in 0..len / 4 {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let k = 4 * i;
        if !opaque(&atlas.dark[k..k + 4])
            || atlas.captures.iter().any(|v| !opaque(&v[k..k + 4]))
            || [a, b, pair].iter().any(|v| !opaque(&v[k..k + 4]))
        {
            return Err(format!(
                "lens response actual static calibration must be finite exactly opaque at ({},{})",
                i % w,
                i / w
            ));
        }
        for c in 0..3 {
            (||->Result<(),String>{
                let d=atlas.dark[k+c];
                let o=model_observations(atlas,k+c)?;
                for (j,v) in o.iter().enumerate(){
                    let scale=field.strength[j/3][j%3];
                    let n=v.value/scale;let u=v.uncertainty/scale+round_bound(n);
                    if !(0. ..=MAX_RAW).contains(&n)||!u.is_finite()||u>gates.precision(n){
                        return Err(format!("normalized primary response exceeds reviewed precision at corner {} primary {}",j/3,j%3));
                    }
                    m.max_normalized_response=m.max_normalized_response.max(n);m.max_normalized_uncertainty=m.max_normalized_uncertainty.max(u);
                    m.validated_primary_channels+=1;if v.value==0.{m.exact_zero_response_channels+=1;}
                }
                let mut actual=[Obs{value:0.,uncertainty:0.};3];
                for j in 0..3{
                    let v=[a,b,pair][j][k+c];
                    actual[j]=difference(v,d,atlas.saturation[c]).map_err(|e|format!("heldout {j}: {e}"))?;
                    let predicted=accumulate(o,held[j])?;
                    predicted_domain(predicted,d,atlas.saturation[c],gates)?;
                    let r=(predicted.value-actual[j].value).abs();
                    let scale=predicted.value.max(actual[j].value);
                    let bound=r+predicted.uncertainty+actual[j].uncertainty+round_bound(scale);
                    if bound>gates.held(scale){return Err(format!("independent actual {} heldout residual exceeds reviewed gate",["single A","single B","simultaneous pair"][j]));}
                    m.max_heldout_residual[j]=m.max_heldout_residual[j].max(r);
                    m.max_heldout_bound[j]=m.max_heldout_bound[j].max(bound);
                    m.max_model_prediction_uncertainty=m.max_model_prediction_uncertainty.max(predicted.uncertainty);
                }
                // Independent actual superposition test, not simply
                // comparing the modeled sum of two modeled responses.
                let actual_sum=actual[0].value+actual[1].value;
                let r=(actual[2].value-actual_sum).abs();let scale=actual[2].value.max(actual_sum);
                let bound=r+actual.iter().map(|v|v.uncertainty).sum::<f64>()+round_bound(scale);
                if bound>gates.pair(scale){return Err("independent actual simultaneous pair fails measured optical superposition gate".into());}
                m.max_pair_superposition_residual=m.max_pair_superposition_residual.max(r);
                m.max_pair_superposition_bound=m.max_pair_superposition_bound.max(bound);
                Ok(())
            })().map_err(|e|format!("lens response calibration pixel ({},{}) RGB channel {c}: {e}",i%w,i/w))?;
        }
    }
    Ok(m)
}
pub(super) fn render(
    atlas: Atlas<'_>,
    mix: Mix,
    base: &[f32],
    region: &[f32],
    w: usize,
    h: usize,
    gates: Gates,
    budget: usize,
) -> Result<(Vec<f32>, TargetMetrics), String> {
    gates.validate()?;
    let len = length(w, h)?;
    if base.len() != len
        || region.len() != len
        || atlas.dark.len() != len
        || atlas.captures.iter().any(|v| v.len() != len)
    {
        return Err("lens response registered target raster extent mismatch".into());
    }
    let mut active = 0usize;
    for i in 0..len / 4 {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let k = 4 * i;
        let b = &base[k..k + 4];
        let r = &region[k..k + 4];
        if b.iter().any(|x| !x.is_finite()) || !(0. ..=1.).contains(&b[3]) {
            return Err(format!("lens response base requires finite signed/HDR straight RGB and physical alpha at ({},{})",i%w,i/w));
        }
        if r[3] != 1. || r[0] != r[1] || r[0] != r[2] || !(0. ..=1.).contains(&r[0]) {
            return Err(format!("lens response repair region must be canonical opaque scalar RGB in [0,1] at ({},{})",i%w,i/w));
        }
        if r[0] > 0. {
            if !mix.empty() && b[3] != 1. {
                return Err(format!(
                    "lens response active additive base must be exactly opaque at ({},{})",
                    i % w,
                    i / w
                ));
            }
            active += 1;
        }
    }
    let terms = (if mix.empty() {
        0
    } else {
        active
            .checked_mul(36)
            .ok_or("lens response target weighted extent overflow")?
    })
    .checked_add(len / 4 * 2)
    .ok_or("lens response target work overflow")?;
    if terms > budget.min(MAX_TARGET_TERMS) {
        return Err("lens response target weighted term budget exceeded".into());
    }
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|e| e.to_string())?;
    out.extend_from_slice(base);
    let mut m = TargetMetrics {
        active_pixels: active,
        protected_pixels: len / 4 - active,
        weighted_terms: terms,
        ..Default::default()
    };
    if mix.empty() {
        m.exact_zero_increment_pixels = active;
        return Ok((out, m));
    }
    for i in 0..len / 4 {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        let k = 4 * i;
        let weight = f64::from(region[k]);
        if weight == 0. {
            continue;
        }
        let mut any = false;
        for c in 0..3 {
            (|| -> Result<(), String> {
                let o = accumulate(model_observations(atlas, k + c)?, mix)?;
                predicted_domain(o, atlas.dark[k + c], atlas.saturation[c], gates)?;
                m.max_increment = m.max_increment.max(o.value);
                m.max_model_uncertainty = m.max_model_uncertainty.max(o.uncertainty);
                if o.value == 0. {
                    return Ok(());
                } // exact unchanged base RGB
                any = true;
                let base = f64::from(base[k + c]);
                let delta = weight * o.value;
                let value = base + delta;
                let word = value as f32;
                let uncertainty =
                    weight * o.uncertainty + round_bound(base.abs() + delta.abs()) + half_ulp(word);
                if !word.is_finite()
                    || !uncertainty.is_finite()
                    || uncertainty > gates.precision(o.value)
                {
                    return Err(
                        "lens response authored additive output exceeds reviewed FLOAT32 precision"
                            .into(),
                    );
                }
                m.max_output_uncertainty = m.max_output_uncertainty.max(uncertainty);
                out[k + c] = word;
                Ok(())
            })()
            .map_err(|e| {
                format!(
                    "lens response target pixel ({},{}) RGB channel {c}: {e}",
                    i % w,
                    i / w
                )
            })?;
        }
        if !any {
            m.exact_zero_increment_pixels += 1;
        }
        if out[k..k + 3]
            .iter()
            .zip(&base[k..k + 3])
            .any(|(a, b)| a.to_bits() != b.to_bits())
        {
            m.changed_rgb_pixels += 1;
        }
    }
    Ok((out, m))
}

#[cfg(test)]
mod tests {
    use super::*;
    const G: Gates = Gates {
        heldout_abs: 2e-6,
        pair_abs: 2e-6,
        residual_relative: 1e-5,
        precision_abs: 2e-6,
        precision_relative: 1e-5,
    };
    const SAT: [f64; 3] = [16.; 3];
    const STRENGTH: [[f64; 3]; 4] = [
        [0.75, 1., 0.5],
        [1., 0.75, 1.],
        [0.75, 0.5, 0.75],
        [0.5, 1., 1.],
    ];
    fn field() -> Field {
        Field::new([-1., -1.], [3., 3.], 2, 2, STRENGTH).unwrap()
    }
    fn dark(c: usize) -> f64 {
        [0.03125, -0.015625, 0.0625][c]
    }
    fn response(corner: usize, primary: usize, pixel: usize, c: usize) -> f64 {
        if (corner + primary + pixel + c) % 7 == 0 {
            0.
        } else {
            0.025 * (1 + corner + 2 * primary + c + pixel) as f64
                + if primary == c { 0.2 } else { 0.01 }
        }
    }
    fn known(e: Emitter, pixel: usize, c: usize) -> f64 {
        let u = (e.position[0] + 1.) / 4.;
        let v = (e.position[1] + 1.) / 4.;
        let w = [(1. - u) * (1. - v), u * (1. - v), (1. - u) * v, u * v];
        let mut a = 0.;
        for k in 0..4 {
            for j in 0..3 {
                a += w[k] * e.energy[j] * response(k, j, pixel, c);
            }
        }
        a
    }
    fn image(f: impl Fn(usize, usize) -> f64) -> Vec<f32> {
        (0..4)
            .flat_map(|i| [f(i, 0) as f32, f(i, 1) as f32, f(i, 2) as f32, 1.])
            .collect()
    }
    const A: Emitter = Emitter {
        position: [-0.2, 0.1],
        energy: [0.2, 0.4, 0.1],
    };
    const B: Emitter = Emitter {
        position: [2., 1.9],
        energy: [0.4, 0.15, 0.35],
    };
    const T: Emitter = Emitter {
        position: [1.3, 0.6],
        energy: [0.35, 0.25, 0.2],
    };
    struct Fixture {
        dark: Vec<f32>,
        captures: [Vec<f32>; 12],
        a: Vec<f32>,
        b: Vec<f32>,
        pair: Vec<f32>,
        base: Vec<f32>,
        region: Vec<f32>,
    }
    fn fixture() -> Fixture {
        Fixture {
            dark: image(|_, c| dark(c)),
            captures: std::array::from_fn(|i| {
                image(|p, c| dark(c) + STRENGTH[i / 3][i % 3] * response(i / 3, i % 3, p, c))
            }),
            a: image(|p, c| dark(c) + known(A, p, c)),
            b: image(|p, c| dark(c) + known(B, p, c)),
            pair: image(|p, c| dark(c) + known(A, p, c) + known(B, p, c)),
            base: vec![
                3., -2., 0.2, 1., 0.4, 0.2, -1., 1., -0., -99., 83., 0., 9., -7., 2., 0.25,
            ],
            region: vec![
                1., 1., 1., 1., 0.5, 0.5, 0.5, 1., 0., 0., 0., 1., 0., 0., 0., 1.,
            ],
        }
    }
    fn atlas(f: &Fixture) -> Atlas<'_> {
        Atlas {
            dark: &f.dark,
            captures: std::array::from_fn(|i| f.captures[i].as_slice()),
            saturation: SAT,
        }
    }
    fn validate(f: &Fixture, g: Gates) -> Result<CalibrationMetrics, String> {
        let field = field();
        let a = field.holdout_range(A, B).unwrap();
        let m = [
            field.mix(&[A], a).unwrap(),
            field.mix(&[B], a).unwrap(),
            field.mix(&[A, B], a).unwrap(),
        ];
        validate_calibration(field, atlas(f), &f.a, &f.b, &f.pair, m, 2, 2, g)
    }
    #[test]
    fn actual_mixed_color_pair_and_additive_output_known_truth() {
        let f = fixture();
        let q = validate(&f, G).unwrap();
        assert!(
            q.max_heldout_residual.iter().all(|v| *v < 2e-7)
                && q.max_pair_superposition_residual < 2e-7
        );
        assert_eq!(q.validated_primary_channels, 4 * 3 * 12);
        assert!(q.exact_zero_response_channels > 0);
        let field = field();
        let bounds = field.holdout_range(A, B).unwrap();
        let m = field.mix(&[T], bounds).unwrap();
        let (out, stats) =
            render(atlas(&f), m, &f.base, &f.region, 2, 2, G, MAX_TARGET_TERMS).unwrap();
        for i in 0..2 {
            for c in 0..3 {
                let t = f64::from(f.base[i * 4 + c]) + f64::from(f.region[i * 4]) * known(T, i, c);
                assert!((f64::from(out[i * 4 + c]) - t).abs() < 3e-7);
            }
            assert_eq!(out[i * 4 + 3], 1.);
        }
        assert_eq!(
            (
                stats.active_pixels,
                stats.protected_pixels,
                stats.changed_rgb_pixels
            ),
            (2, 2, 2)
        );
        assert_eq!(
            out[8..].iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            f.base[8..].iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
    }
    #[test]
    fn separate_actual_heldout_and_pair_superposition_refusal() {
        for j in 0..3 {
            let mut f = fixture();
            [&mut f.a, &mut f.b, &mut f.pair][j][0] += 0.01;
            assert!(validate(&f, G)
                .unwrap_err()
                .contains(["single A", "single B", "simultaneous pair"][j]));
        }
        // The small corrupted pair is individually inside the looser
        // heldout bound, but separately measured superposition fails.
        let mut f = fixture();
        f.pair[0] += 0.0001;
        let gate = Gates {
            heldout_abs: 0.001,
            pair_abs: 2e-6,
            ..G
        };
        assert!(validate(&f, gate)
            .unwrap_err()
            .contains("measured optical superposition"));
    }
    #[test]
    fn calibrated_domain_nonnegative_saturation_and_precision_refusals() {
        let mut f = fixture();
        f.captures[0][0] = (dark(0) - 0.001) as f32;
        assert!(validate(&f, G)
            .unwrap_err()
            .contains("below independently recorded dark"));
        f = fixture();
        f.captures[1][2] = SAT[2] as f32;
        assert!(validate(&f, G).unwrap_err().contains("saturation"));
        f = fixture();
        f.captures[4][3] = 0.5;
        assert!(validate(&f, G).unwrap_err().contains("exactly opaque"));
        f = fixture();
        let strict = Gates {
            precision_abs: 1e-9,
            precision_relative: 0.,
            ..G
        };
        assert!(validate(&f, strict).unwrap_err().contains("precision"));
        let field = field();
        let bounds = field.holdout_range(A, B).unwrap();
        let mix = field.mix(&[T], bounds).unwrap();
        f = fixture();
        f.base[3] = 0.5;
        assert!(render(
            atlas(&f),
            mix,
            &f.base,
            &f.region,
            2,
            2,
            G,
            MAX_TARGET_TERMS
        )
        .unwrap_err()
        .contains("exactly opaque"));
        f = fixture();
        f.base[0] = 1e20;
        assert!(render(
            atlas(&f),
            mix,
            &f.base,
            &f.region,
            2,
            2,
            G,
            MAX_TARGET_TERMS
        )
        .unwrap_err()
        .contains("output exceeds reviewed FLOAT32 precision"));
        f = fixture();
        f.region[1] = 0.;
        assert!(render(
            atlas(&f),
            mix,
            &f.base,
            &f.region,
            2,
            2,
            G,
            MAX_TARGET_TERMS
        )
        .unwrap_err()
        .contains("canonical opaque scalar"));
        assert!(predicted_domain(
            Obs {
                value: 16.,
                uncertainty: 1e-8
            },
            0.,
            16.,
            G
        )
        .unwrap_err()
        .contains("unsaturated calibration range"));
    }
    #[test]
    fn bounded_field_and_energy_no_extrapolation_and_exact_empty_response() {
        let field = field();
        let bounds = field.holdout_range(A, B).unwrap();
        assert!(field
            .mix(
                &[Emitter {
                    position: [4., 0.],
                    ..T
                }],
                bounds
            )
            .unwrap_err()
            .contains("outside reviewed calibrated field"));
        assert!(field
            .mix(
                &[Emitter {
                    energy: [0.6, 0.1, 0.1],
                    ..T
                }],
                bounds
            )
            .unwrap_err()
            .contains("individual primary"));
        assert!(field
            .mix(&[T, T], bounds)
            .unwrap_err()
            .contains("simultaneous-pair calibration range"));
        assert!(field
            .holdout_range(
                A,
                Emitter {
                    position: B.position,
                    energy: A.energy
                }
            )
            .unwrap_err()
            .contains("distinguishable RGB mixtures"));
        assert!(field
            .holdout_range(
                A,
                Emitter {
                    position: A.position,
                    energy: B.energy
                }
            )
            .is_err());
        let mut f = fixture();
        f.base[3] = 0.2;
        let mix = field.mix(&[], bounds).unwrap();
        let (o, m) = render(
            atlas(&f),
            mix,
            &f.base,
            &f.region,
            2,
            2,
            G,
            MAX_TARGET_TERMS,
        )
        .unwrap();
        assert_eq!(
            o.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            f.base.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
        );
        assert_eq!(m.changed_rgb_pixels, 0);
    }
}
