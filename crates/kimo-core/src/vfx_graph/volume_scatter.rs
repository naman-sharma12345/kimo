//! A camera-ray, single-scattering homogeneous/exponential-height medium.
//! It is a screen-space compositor, not a volume renderer with hidden
//! geometry: the registered depth plate defines the visible ray endpoint.
use super::{composite, luma, num, value_to_prop, Frame, GNode, Value};
use crate::keyframe::{Ease, Prop};
use crate::par::rows_mut;

#[derive(Clone, Copy)]
enum Channel {
    Red,
    Green,
    Blue,
    Alpha,
    Luma,
}
impl Channel {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "red" => Ok(Self::Red),
            "green" => Ok(Self::Green),
            "blue" => Ok(Self::Blue),
            "alpha" => Ok(Self::Alpha),
            "luma" => Ok(Self::Luma),
            _ => Err("channel must be red, green, blue, alpha or luma".into()),
        }
    }
    fn get(self, p: &[f32]) -> Option<f64> {
        if !matches!(self, Self::Alpha) && !(p[3] > 0.) {
            return None;
        }
        let v = match self {
            Self::Red => p[0],
            Self::Green => p[1],
            Self::Blue => p[2],
            Self::Alpha => p[3],
            Self::Luma => luma(p),
        };
        v.is_finite().then_some(v as f64)
    }
}
#[derive(Clone, Copy)]
enum Missing {
    Far,
    Near,
    Skip,
}
#[derive(Clone, Copy)]
enum Output {
    Composite,
    Fog,
    Transmittance,
}
#[derive(Clone, Copy)]
struct Light {
    position: [f64; 3],
    color: [f64; 3],
    intensity: f64,
    radius: f64,
    range: f64,
    g: f64,
    samples: usize,
}
struct Settings {
    channel: Channel,
    density_channel: Channel,
    near_dark: bool,
    literal_z: bool,
    missing: Missing,
    z_near: f64,
    z_far: f64,
    fov_tangent: f64,
    density: f64,
    height_falloff: f64,
    fog: [f64; 3],
    light: Option<Light>,
    output: Output,
}
fn known(p: &Value, keys: &[&str], where_: &str) -> Result<(), String> {
    let o = p
        .as_object()
        .ok_or_else(|| format!("{where_} must be an object"))?;
    if let Some(k) = o.keys().find(|k| !keys.contains(&k.as_str())) {
        return Err(format!("unknown {where_} parameter '{k}'"));
    }
    Ok(())
}
fn string<'a>(p: &'a Value, k: &str, default: &'a str) -> Result<&'a str, String> {
    p.get(k)
        .map(|v| v.as_str().ok_or_else(|| format!("{k} must be a string")))
        .unwrap_or(Ok(default))
}
fn finite_range(v: f64, k: &str, lo: f64, hi: f64) -> Result<f64, String> {
    if v.is_finite() && (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{k} must be finite and in {lo}..={hi}"))
    }
}
/// The generic Prop deserializer stays backwards compatible for existing graph
/// nodes. For a new volumetric node, reject ignored fields, unordered keys and
/// authored values outside the physical domain before attaching the graph.
/// Expressions are deliberately unsupported here; explicit animation curves
/// are inspectable and runtime bounds are checked again after interpolation.
fn authored_property(v: &Value, name: &str, lo: f64, hi: f64) -> Result<Prop, String> {
    if v.is_object() {
        known(v, &["base", "keys", "expr"], name)?;
        let base = v
            .get("base")
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("{name}.base must be numeric"))?;
        finite_range(base, name, lo, hi)?;
        if let Some(expr) = v.get("expr") {
            if !expr.as_array().is_some_and(|a| a.is_empty()) {
                return Err(format!(
                    "{name} supports explicit keyframes, not expression ops"
                ));
            }
        }
        if let Some(keys) = v.get("keys") {
            let keys = keys
                .as_array()
                .ok_or_else(|| format!("{name}.keys must be an array"))?;
            let mut previous: Option<f64> = None;
            for (i, key) in keys.iter().enumerate() {
                let path = format!("{name}.keys[{i}]");
                known(key, &["t", "v", "ease", "bez", "out", "in"], &path)?;
                let t = key
                    .get("t")
                    .and_then(Value::as_f64)
                    .filter(|t| t.is_finite())
                    .ok_or_else(|| format!("{path}.t must be finite"))?;
                if previous.is_some_and(|p| t <= p) {
                    return Err(format!("{name}.keys times must be strictly increasing"));
                }
                previous = Some(t);
                let value = key
                    .get("v")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| format!("{path}.v must be numeric"))?;
                finite_range(value, &path, lo, hi)?;
                if let Some(ease) = key.get("ease") {
                    if ease.as_str().and_then(Ease::parse).is_none() {
                        return Err(format!("{path}.ease is not a known easing"));
                    }
                }
                if let Some(bez) = key.get("bez").filter(|v| !v.is_null()) {
                    let b = bez
                        .as_array()
                        .filter(|b| b.len() == 4)
                        .ok_or_else(|| format!("{path}.bez must have four numbers"))?;
                    for (j, n) in b.iter().enumerate() {
                        let n = n
                            .as_f64()
                            .filter(|n| n.is_finite())
                            .ok_or_else(|| format!("{path}.bez must contain finite numbers"))?;
                        if j % 2 == 0 && !(0.0..=1.0).contains(&n) {
                            return Err(format!("{path}.bez time controls must be in 0..1"));
                        }
                    }
                }
                for handle in ["out", "in"] {
                    if let Some(v) = key.get(handle).filter(|v| !v.is_null()) {
                        let hp = format!("{path}.{handle}");
                        known(v, &["dt", "dv"], &hp)?;
                        if !v
                            .get("dt")
                            .and_then(Value::as_f64)
                            .is_some_and(|x| x.is_finite() && x >= 0.)
                            || !v
                                .get("dv")
                                .and_then(Value::as_f64)
                                .is_some_and(|x| x.is_finite())
                        {
                            return Err(format!("{hp} requires finite dt >= 0 and finite dv"));
                        }
                    }
                }
            }
        }
    }
    let prop = value_to_prop(v).map_err(|e| format!("{name}: {e}"))?;
    finite_range(prop.base, name, lo, hi)?;
    Ok(prop)
}
fn authored_scalar(p: &Value, k: &str, d: f64, lo: f64, hi: f64) -> Result<Prop, String> {
    match p.get(k) {
        Some(v) => authored_property(v, k, lo, hi),
        None => Ok(Prop::new(d)),
    }
}
fn authored_vector(p: &Value, k: &str, lo: f64, hi: f64) -> Result<(), String> {
    if let Some(v) = p.get(k) {
        let a = v
            .as_array()
            .filter(|a| a.len() == 3)
            .ok_or_else(|| format!("{k} must be an array of three numbers or keyframe Props"))?;
        for (i, v) in a.iter().enumerate() {
            authored_property(v, &format!("{k}[{i}]"), lo, hi)?;
        }
    }
    Ok(())
}
/// Look at every authored boundary of either curve, not just frame zero. Their
/// handles/easing can still overshoot between keys, so retain the runtime check.
fn authored_order(low: &Prop, high: &Prop, label: &str) -> Result<(), String> {
    for t in std::iter::once(0.)
        .chain(low.keys.iter().map(|k| k.t))
        .chain(high.keys.iter().map(|k| k.t))
    {
        let a = low.at(t);
        let b = high.at(t);
        if !a.is_finite() || !b.is_finite() || b <= a {
            return Err(format!("{label} at authored time {t}"));
        }
    }
    Ok(())
}
fn validate_authored(p: &Value) -> Result<(), String> {
    let near = authored_scalar(p, "z_near", 0.1, 0., 1e4)?;
    let far = authored_scalar(p, "z_far", 30., 0., 1e4)?;
    authored_order(&near, &far, "z_far must exceed z_near")?;
    authored_scalar(p, "fov_y", 45., 1., 175.)?;
    authored_scalar(p, "density", 0.06, 0., 1e3)?;
    authored_scalar(p, "height_falloff", 0., 0., 100.)?;
    authored_vector(p, "fog_color", 0., 64.)?;
    if let Some(light) = p.get("light") {
        let radius = authored_scalar(light, "radius", 0.25, 0.001, 1e4)?;
        let range = authored_scalar(light, "range", 4., 0.001, 1e4)?;
        authored_order(&radius, &range, "light.range must exceed light.radius")?;
        authored_scalar(light, "intensity", 1., 0., 1e4)?;
        authored_scalar(light, "anisotropy", 0., -0.95, 0.95)?;
        authored_vector(light, "position", -1e4, 1e4)?;
        authored_vector(light, "color", 0., 64.)?;
    }
    Ok(())
}
fn bounded(p: &Value, k: &str, d: f64, t: f64, lo: f64, hi: f64) -> Result<f64, String> {
    // Null is not an authored numeric property.
    if p.get(k).is_some_and(Value::is_null) {
        return Err(format!("{k} must be numeric or a keyframe Prop"));
    }
    finite_range(num(p, k, d, t)?, k, lo, hi)
}
fn vector(p: &Value, k: &str, d: [f64; 3], t: f64, lo: f64, hi: f64) -> Result<[f64; 3], String> {
    let Some(v) = p.get(k) else { return Ok(d) };
    let a = v
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or_else(|| format!("{k} must be an array of three numbers or keyframe Props"))?;
    let mut r = [0.; 3];
    for i in 0..3 {
        r[i] = finite_range(value_to_prop(&a[i])?.at(t), k, lo, hi)?
    }
    Ok(r)
}
impl Light {
    fn read(p: &Value, t: f64) -> Result<Self, String> {
        known(
            p,
            &[
                "position",
                "color",
                "intensity",
                "radius",
                "range",
                "anisotropy",
                "samples",
            ],
            "volume_scatter light",
        )?;
        let radius = bounded(p, "radius", 0.25, t, 0.001, 1e4)?;
        let range = bounded(p, "range", 4., t, 0.001, 1e4)?;
        if range <= radius {
            return Err("light.range must exceed light.radius".into());
        }
        let samples = match p.get("samples") {
            None => 16.,
            Some(v) => v
                .as_f64()
                .filter(|v| v.is_finite() && (4. ..=32.).contains(v) && v.fract() == 0.)
                .ok_or("light.samples must be a static integer in 4..=32")?,
        };
        Ok(Self {
            position: vector(p, "position", [0., 0., 4.], t, -1e4, 1e4)?,
            color: vector(p, "color", [1.; 3], t, 0., 64.)?,
            intensity: bounded(p, "intensity", 1., t, 0., 1e4)?,
            radius,
            range,
            g: bounded(p, "anisotropy", 0., t, -0.95, 0.95)?,
            samples: samples as usize,
        })
    }
}
impl Settings {
    fn read(p: &Value, t: f64) -> Result<Self, String> {
        known(
            p,
            &[
                "channel",
                "density_channel",
                "near",
                "depth_units",
                "missing_depth",
                "z_near",
                "z_far",
                "fov_y",
                "density",
                "height_falloff",
                "fog_color",
                "light",
                "output",
            ],
            "volume_scatter",
        )?;
        let near_dark = match string(p, "near", "dark")? {
            "dark" => true,
            "bright" => false,
            _ => return Err("near must be dark or bright".into()),
        };
        let literal_z = match string(p, "depth_units", "normalized")? {
            "normalized" => false,
            "camera_z" => true,
            _ => return Err("depth_units must be normalized or camera_z".into()),
        };
        if literal_z && !near_dark {
            return Err("near:bright requires depth_units:normalized; camera_z always increases away from the camera".into());
        }
        let missing = match string(p, "missing_depth", "far")? {
            "far" => Missing::Far,
            "near" => Missing::Near,
            "skip" => Missing::Skip,
            _ => return Err("missing_depth must be far, near or skip".into()),
        };
        let z_near = bounded(p, "z_near", 0.1, t, 0., 1e4)?;
        let z_far = bounded(p, "z_far", 30., t, 0., 1e4)?;
        if z_far <= z_near {
            return Err("z_far must exceed z_near".into());
        }
        let output = match string(p, "output", "composite")? {
            "composite" => Output::Composite,
            "fog" => Output::Fog,
            "transmittance" => Output::Transmittance,
            _ => return Err("output must be composite, fog or transmittance".into()),
        };
        let light = match p.get("light") {
            Some(v) => Some(Light::read(v, t)?),
            None => None,
        };
        Ok(Self {
            channel: Channel::parse(string(p, "channel", "red")?)?,
            density_channel: Channel::parse(string(p, "density_channel", "red")?)?,
            near_dark,
            literal_z,
            missing,
            z_near,
            z_far,
            fov_tangent: (bounded(p, "fov_y", 45., t, 1., 175.)?.to_radians() * 0.5).tan(),
            density: bounded(p, "density", 0.06, t, 0., 1e3)?,
            height_falloff: bounded(p, "height_falloff", 0., t, 0., 100.)?,
            fog: vector(p, "fog_color", [0.08, 0.10, 0.13], t, 0., 64.)?,
            light,
            output,
        })
    }
    fn depth(&self, p: &[f32]) -> Option<f64> {
        match self.channel.get(p) {
            Some(z) if self.literal_z => Some(z.clamp(self.z_near, self.z_far)),
            Some(z) => {
                let z = z.clamp(0., 1.);
                let u = if self.near_dark { z } else { 1. - z };
                Some(self.z_near + u * (self.z_far - self.z_near))
            }
            None => match self.missing {
                Missing::Far => Some(self.z_far),
                Missing::Near => Some(self.z_near),
                Missing::Skip => None,
            },
        }
    }
}
#[inline]
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Integral of sigma0 exp(-falloff * y) over a straight segment of
/// length d starting at y0 and direction slope dir_y. Work in log
/// space only for extreme height profiles; optical depth > 80 is opaque
/// at float precision. expm1 avoids cancellation as falloff approaches 0.
#[inline]
fn tau(sigma0: f64, falloff: f64, y0: f64, dir_y: f64, d: f64) -> f64 {
    if sigma0 <= 0. || d <= 0. {
        return 0.;
    }
    if falloff == 0. {
        return (sigma0 * d).min(80.);
    }
    let x = -falloff * dir_y * d;
    let base = -falloff * y0;
    if x.abs() < 40. && base.abs() < 40. {
        let ratio = if x.abs() < 1e-8 {
            1. + x * 0.5 + x * x / 6.
        } else {
            x.exp_m1() / x
        };
        return (sigma0 * d * base.exp() * ratio).min(80.);
    }
    let log_ratio = if x >= 40. {
        x - x.ln()
    } else if x <= -40. {
        -(-x).ln()
    } else if x.abs() < 1e-8 {
        x * 0.5
    } else {
        (x.exp_m1() / x).ln()
    };
    (sigma0.ln() + d.ln() + base + log_ratio)
        .min(80f64.ln())
        .exp()
}

impl Light {
    /// Integrate a bounded soft point emitter over the *visible* section of
    /// a ray. Analytic sphere/ray intersection concentrates a fixed sample
    /// budget in the illuminated region. The interval's scattering weights
    /// are exact transmittance differences, even at very high density.
    fn scatter(self, dir: [f64; 3], end: f64, sigma: f64, k: f64) -> [f64; 3] {
        if sigma <= 0. || end <= 0. || self.intensity == 0. {
            return [0.; 3];
        }
        let projection = dot(self.position, dir);
        // Avoid subtracting two large squared lengths when a tiny emitter is
        // almost on the ray: compute its perpendicular vector directly.
        let perpendicular = std::array::from_fn(|j| self.position[j] - dir[j] * projection);
        let perp = dot(perpendicular, perpendicular);
        let r2 = self.range * self.range;
        if perp >= r2 {
            return [0.; 3];
        }
        let half = (r2 - perp).sqrt();
        let start = (projection - half).max(0.);
        let stop = (projection + half).min(end);
        if stop <= start {
            return [0.; 3];
        }
        // Concentrate a fixed number of samples around the narrow soft
        // inverse-square peak, without missing the rest of the visible sphere.
        // Uniform distance intervals can overestimate or miss a tiny emitter.
        // asinh has a near-linear core and logarithmic tails; transform both
        // boundaries and midpoint back to distance, then use exact camera
        // transmittance mass on each nonuniform interval.
        let scale = (perp + self.radius * self.radius).sqrt();
        let u0 = ((start - projection) / scale).asinh();
        let u1 = ((stop - projection) / scale).asinh();
        let map_distance = |fraction: f64| {
            if u1 > u0 {
                (projection + scale * (u0 + (u1 - u0) * fraction).sinh()).clamp(start, stop)
            } else {
                start + (stop - start) * fraction
            }
        };
        let n = self.samples;
        let mut previous = start;
        let mut tau0 = tau(sigma, k, 0., dir[1], start);
        let mut light = 0.;
        for i in 0..n {
            let next = if i + 1 == n {
                stop
            } else {
                map_distance((i + 1) as f64 / n as f64).max(previous)
            };
            let mid = map_distance((i as f64 + 0.5) / n as f64).clamp(previous, next);
            let tau1 = tau(sigma, k, 0., dir[1], next);
            // expm1 preserves the mass of optically thin intervals. Do not
            // discard a potentially bright authored light just because T is
            // small: the total sample count is already bounded at 32.
            let weight = (-tau0).exp() * -(-(tau1 - tau0).max(0.)).exp_m1();
            previous = next;
            tau0 = tau1;
            if weight == 0. {
                continue;
            }
            let delta = std::array::from_fn(|j| dir[j] * mid - self.position[j]);
            let dist2 = dot(delta, delta);
            let dist = dist2.sqrt();
            let range_f = (1. - dist2 / r2).clamp(0., 1.);
            // Incoming direction is emitter -> sample; outgoing ray is
            // sample -> camera. HG normalized relative to isotropic phase.
            let cos_theta = if dist > 1e-10 {
                (-dot(delta, dir) / dist).clamp(-1., 1.)
            } else {
                0.
            };
            let phase =
                (1. - self.g * self.g) / (1. + self.g * self.g - 2. * self.g * cos_theta).powf(1.5);
            let incoming_y = if dist > 1e-10 { delta[1] / dist } else { 0. };
            let light_t = (-tau(sigma, k, self.position[1], incoming_y, dist)).exp();
            light += weight * light_t * phase * range_f * range_f * self.intensity
                / (dist2 + self.radius * self.radius);
        }
        self.color.map(|c| c * light)
    }
}
pub(super) fn validate(n: &GNode) -> Result<(), String> {
    for k in n.inputs.keys() {
        if !matches!(k.as_str(), "source" | "depth" | "density") {
            return Err(format!("unexpected input '{k}'"));
        }
    }
    validate_authored(&n.params)?;
    Settings::read(&n.params, 0.).map(|_| ())
}
pub(super) fn apply(
    source: &Frame,
    depth: &Frame,
    density_map: Option<&Frame>,
    p: &Value,
    t: f64,
) -> Result<Frame, String> {
    if (source.w, source.h) != (depth.w, depth.h)
        || density_map.is_some_and(|m| (m.w, m.h) != (source.w, source.h))
    {
        return Err(
            "volume_scatter needs matching source, depth and density map dimensions".into(),
        );
    }
    let len = source
        .w
        .checked_mul(source.h)
        .and_then(|n| n.checked_mul(4))
        .ok_or("volume_scatter frame dimensions overflow")?;
    if source.d.len() != len
        || depth.d.len() != len
        || density_map.is_some_and(|m| m.d.len() != len)
    {
        return Err("volume_scatter needs valid RGBA buffers for all inputs".into());
    }
    let s = Settings::read(p, t)?;
    let encoded = crate::quality::encoded();
    let (w, h) = (source.w, source.h);
    let mut out = Frame::new(w, h);
    if w == 0 || h == 0 {
        return Ok(out);
    }
    let tan_x = s.fov_tangent * w as f64 / h as f64;
    rows_mut(&mut out.d, w * 4, |y, row| {
        if y % 8 == 0 {
            crate::guard::check();
        }
        let sy = (1. - 2. * (y as f64 + 0.5) / h as f64) * s.fov_tangent;
        for (x, q) in row.chunks_exact_mut(4).enumerate() {
            let i = (y * w + x) * 4;
            let src = &source.d[i..i + 4];
            let z = s.depth(&depth.d[i..i + 4]);
            let multiplier = density_map.map_or(1., |m| {
                s.density_channel
                    .get(&m.d[i..i + 4])
                    .map_or(0., |v| v.clamp(0., 1.))
            });
            let sigma = s.density * multiplier;
            let sx = (2. * (x as f64 + 0.5) / w as f64 - 1.) * tan_x;
            let norm = (1. + sx * sx + sy * sy).sqrt();
            let ray = [sx / norm, sy / norm, 1. / norm];
            let d = z.unwrap_or(0.) * norm;
            let ot = tau(sigma, s.height_falloff, 0., ray[1], d);
            let tr = (-ot).exp();
            let coverage = -(-ot).exp_m1();
            if matches!(s.output, Output::Transmittance) {
                let tr = tr as f32;
                q.copy_from_slice(&[tr, tr, tr, 1.]);
                continue;
            }
            if coverage == 0. {
                if matches!(s.output, Output::Composite) {
                    q.copy_from_slice(src)
                } else {
                    q.fill(0.)
                }
                continue;
            }
            let local = s
                .light
                .map_or([0.; 3], |l| l.scatter(ray, d, sigma, s.height_falloff));
            match s.output {
                Output::Fog => {
                    for c in 0..3 {
                        q[c] = composite::encode((s.fog[c] + local[c] / coverage) as f32, encoded);
                    }
                    q[3] = coverage as f32;
                }
                Output::Composite => {
                    // A single depth surface cannot reconstruct a hidden
                    // backdrop of a transparent plate. Preserve its alpha,
                    // and don't leak hidden RGB outside that coverage.
                    if !(src[3] > 0.) {
                        q.fill(0.);
                        continue;
                    }
                    for c in 0..3 {
                        q[c] = composite::encode(
                            (composite::decode(src[c], encoded) as f64 * tr
                                + s.fog[c] * coverage
                                + local[c]) as f32,
                            encoded,
                        );
                    }
                    q[3] = src[3];
                }
                Output::Transmittance => unreachable!(),
            }
        }
    });
    Ok(out)
}
