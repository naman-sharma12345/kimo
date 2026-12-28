//! Bounded measured neutral-flat noise profile. Affine RGB covariance plus
//! separable short-range correlation, validated by independent captures.
//! This is not recovery of arbitrary acquired grain or camera electronics.
pub(super) type V = [f64; 3];
pub(super) type M = [[f64; 3]; 3];
pub(super) const LAGS: [(isize, isize); 8] = [
    (1, 0),
    (0, 1),
    (1, 1),
    (-1, 1),
    (2, 0),
    (0, 2),
    (3, 0),
    (0, 3),
];
pub(super) const PROFILE: &str = "reviewed_flat_calibrated_rgb_camera_noise_v1";
const MIN_SAMPLES: usize = 32768;
const MAX_RESIDUAL: f64 = 4.;

#[derive(Clone, Copy, Debug)]
pub(super) struct Gates {
    pub max_frame_mean: f64,
    pub max_covariance_error: f64,
    pub max_spatial_error: f64,
    pub max_temporal_error: f64,
    pub max_fixed_pattern_error: f64,
    pub max_stationarity_error: f64,
    pub max_kurtosis_error: f64,
}
impl Gates {
    pub(super) fn validate(self) -> Result<(), String> {
        if !(1e-6..=0.1).contains(&self.max_frame_mean)
            || [
                self.max_covariance_error,
                self.max_spatial_error,
                self.max_temporal_error,
            ]
            .iter()
            .any(|v| !(0.005..=0.25).contains(v))
            || !(0.02..=0.5).contains(&self.max_fixed_pattern_error)
            || !(0.025..=0.4).contains(&self.max_stationarity_error)
            || !(0.05..=1.).contains(&self.max_kurtosis_error)
        {
            return Err("camera grain invalid reviewed statistical gates".into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Levels {
    pub low: f64,
    pub high: f64,
    pub heldout: f64,
}
impl Levels {
    pub(super) fn validate(self) -> Result<(), String> {
        let span = self.high - self.low;
        if !(0. ..=16.).contains(&self.low)
            || !(0. ..=16.).contains(&self.high)
            || span < 0.05
            || !(self.low + 0.1 * span..=self.high - 0.1 * span).contains(&self.heldout)
        {
            return Err("camera grain requires nonnegative distinct neutral levels and independent interior heldout level".into());
        }
        Ok(())
    }
}
#[derive(Default)]
struct Pair {
    acc: M,
    left: V,
    right: V,
    n: usize,
}
impl Pair {
    fn add(&mut self, a: V, b: V) {
        self.n += 1;
        for i in 0..3 {
            self.left[i] += a[i];
            self.right[i] += b[i];
            for j in 0..3 {
                self.acc[i][j] += a[i] * b[j];
            }
        }
    }
    fn covariance(&self) -> Result<M, String> {
        if self.n == 0 {
            return Err("camera grain empty lag measurement".into());
        }
        let n = self.n as f64;
        Ok(std::array::from_fn(|i| {
            std::array::from_fn(|j| self.acc[i][j] / n - (self.left[i] / n) * (self.right[j] / n))
        }))
    }
}
#[derive(Clone, Debug)]
pub(super) struct Stats {
    pub covariance: M,
    pub spatial: [M; LAGS.len()],
    pub temporal: [M; 2],
    pub static_scaled_covariance: M,
    pub mean: V,
    pub max_frame_mean: f64,
    pub frame_mean_rgb: Vec<V>,
    pub frame_covariances: Vec<M>,
    pub quadrant_covariances: [M; 4],
    pub kurtosis: V,
    pub frames: usize,
    pub samples: usize,
}
pub(super) struct Accumulator {
    w: usize,
    h: usize,
    level: f64,
    frames: usize,
    global: Pair,
    quadrant: [Pair; 4],
    frame_mean_rgb: Vec<V>,
    frame_covariances: Vec<M>,
    spatial: [Pair; LAGS.len()],
    temporal: [Pair; 2],
    sum3: V,
    sum4: V,
    max_frame_mean: f64,
    pixel_sum: Vec<V>,
    prev1: Vec<V>,
    prev2: Vec<V>,
}
fn allocate(n: usize) -> Result<Vec<V>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|e| e.to_string())?;
    v.resize(n, [0.; 3]);
    Ok(v)
}
pub(super) fn validate_picture(p: &[f32], w: usize, h: usize) -> Result<(), String> {
    if w < 16
        || h < 16
        || w > 4096
        || h > 4096
        || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(p.len())
    {
        return Err("camera grain requires registered opaque picture raster 16..4096".into());
    }
    for (i, v) in p.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if v[3].to_bits() != 1f32.to_bits()
            || v[..3].iter().any(|x| !x.is_finite() || x.abs() > 1e6)
        {
            return Err(format!(
                "camera grain requires bounded finite opaque RGB at pixel {i}"
            ));
        }
    }
    Ok(())
}
impl Accumulator {
    pub(super) fn new(w: usize, h: usize, level: f64) -> Result<Self, String> {
        let n = w
            .checked_mul(h)
            .ok_or("camera grain calibration raster overflow")?;
        if !(16..=4096).contains(&w) || !(16..=4096).contains(&h) || !(0. ..=16.).contains(&level) {
            return Err("camera grain invalid neutral calibration raster or level".into());
        }
        Ok(Self {
            w,
            h,
            level,
            frames: 0,
            global: Pair::default(),
            quadrant: std::array::from_fn(|_| Pair::default()),
            frame_mean_rgb: Vec::with_capacity(16),
            frame_covariances: Vec::with_capacity(16),
            spatial: std::array::from_fn(|_| Pair::default()),
            temporal: std::array::from_fn(|_| Pair::default()),
            sum3: [0.; 3],
            sum4: [0.; 3],
            max_frame_mean: 0.,
            pixel_sum: allocate(n)?,
            prev1: Vec::new(),
            prev2: Vec::new(),
        })
    }
    pub(super) fn add(&mut self, p: &[f32]) -> Result<(), String> {
        validate_picture(p, self.w, self.h)?;
        if self.frames == 16 {
            return Err("camera grain calibration frame limit exceeded".into());
        }
        let n = self.w * self.h;
        // Reuse the two-frame-old buffer. All noise statistics are on
        // independently observed residuals from the *declared* flat level.
        let mut cur = std::mem::take(&mut self.prev2);
        if cur.len() != n {
            cur = allocate(n)?;
        }
        let mut frame_pair = Pair::default();
        for (i, v) in p.chunks_exact(4).enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            let r = std::array::from_fn(|j| f64::from(v[j]) - self.level);
            if r.iter().any(|x| x.abs() > MAX_RESIDUAL) {
                return Err(format!(
                    "camera grain flat residual outside bounded profile at pixel {i}"
                ));
            }
            if self.frames >= 2 {
                self.temporal[1].add(cur[i], r);
            }
            if self.frames >= 1 {
                self.temporal[0].add(self.prev1[i], r);
            }
            cur[i] = r;
            self.global.add(r, r);
            frame_pair.add(r, r);
            let quadrant =
                usize::from(i % self.w >= self.w / 2) + 2 * usize::from(i / self.w >= self.h / 2);
            self.quadrant[quadrant].add(r, r);
            for j in 0..3 {
                self.pixel_sum[i][j] += r[j];

                let a = r[j] * r[j];
                self.sum3[j] += a * r[j];
                self.sum4[j] += a * a;
            }
        }
        let frame_mean = frame_pair.left.map(|v| v / n as f64);
        self.max_frame_mean = self
            .max_frame_mean
            .max(frame_mean.into_iter().map(f64::abs).fold(0., f64::max));
        self.frame_mean_rgb.push(frame_mean);
        self.frame_covariances.push(frame_pair.covariance()?);
        for (k, (dx, dy)) in LAGS.into_iter().enumerate() {
            let xmin = 0isize.max(-dx) as usize;
            let xmax = (self.w as isize).min(self.w as isize - dx) as usize;
            let ymin = 0isize.max(-dy) as usize;
            let ymax = (self.h as isize).min(self.h as isize - dy) as usize;
            for y in ymin..ymax {
                crate::guard::check();
                let yy = (y as isize + dy) as usize;
                for x in xmin..xmax {
                    self.spatial[k].add(
                        cur[y * self.w + x],
                        cur[yy * self.w + (x as isize + dx) as usize],
                    );
                }
            }
        }
        self.prev2 = std::mem::replace(&mut self.prev1, cur);
        self.frames += 1;
        Ok(())
    }
    pub(super) fn finish(self) -> Result<Stats, String> {
        if self.frames < 8 || self.global.n < MIN_SAMPLES {
            return Err("camera grain needs 8..16 independent flat frames and at least 32768 observed samples per role".into());
        }
        let n = self.global.n as f64;
        let covariance = self.global.covariance()?;
        let mean = self.global.left.map(|v| v / n);
        let kurtosis = std::array::from_fn(|j| {
            let u = mean[j];
            let second = self.global.acc[j][j] / n;
            let fourth = self.sum4[j] / n - 4. * u * self.sum3[j] / n + 6. * u * u * second
                - 3. * u * u * u * u;
            fourth / (covariance[j][j] * covariance[j][j])
        });
        let mut fixed = Pair::default();
        for (i, p) in self.pixel_sum.into_iter().enumerate() {
            if i % 65536 == 0 {
                crate::guard::check();
            }
            let v = p.map(|x| x / self.frames as f64);
            fixed.add(v, v);
        }
        let mut spatial = [[[0.; 3]; 3]; LAGS.len()];
        for (out, raw) in spatial.iter_mut().zip(self.spatial.iter()) {
            *out = raw.covariance()?;
        }
        let temporal = [
            self.temporal[0].covariance()?,
            self.temporal[1].covariance()?,
        ];
        let quadrant_covariances = [
            self.quadrant[0].covariance()?,
            self.quadrant[1].covariance()?,
            self.quadrant[2].covariance()?,
            self.quadrant[3].covariance()?,
        ];
        Ok(Stats {
            covariance,
            quadrant_covariances,
            frame_mean_rgb: self.frame_mean_rgb,
            frame_covariances: self.frame_covariances,
            spatial,
            temporal,
            static_scaled_covariance: mul(fixed.covariance()?, self.frames as f64),
            mean,
            max_frame_mean: self.max_frame_mean,
            kurtosis,
            frames: self.frames,
            samples: self.global.n,
        })
    }
}
fn add(a: M, b: M) -> M {
    std::array::from_fn(|i| std::array::from_fn(|j| a[i][j] + b[i][j]))
}
fn sub(a: M, b: M) -> M {
    std::array::from_fn(|i| std::array::from_fn(|j| a[i][j] - b[i][j]))
}
fn mul(a: M, s: f64) -> M {
    a.map(|r| r.map(|v| v * s))
}
fn scale(a: M, i: usize, j: usize) -> f64 {
    (a[i][i] * a[j][j]).sqrt()
}
fn norm_error(a: M, b: M, c: M) -> f64 {
    let mut error = 0f64;
    for i in 0..3 {
        for j in 0..3 {
            let z = (a[i][j] - b[i][j]).abs() / scale(c, i, j);
            if !z.is_finite() {
                return f64::INFINITY;
            }
            error = error.max(z);
        }
    }
    error
}
fn cholesky(a: M) -> Result<M, String> {
    let m = (0..3).map(|i| a[i][i].abs()).fold(0., f64::max);
    if !m.is_finite() || m <= 0. || a.iter().flatten().any(|v| !v.is_finite()) {
        return Err("camera grain covariance nonfinite or not positive definite".into());
    }
    let mut l = [[0.; 3]; 3];
    for i in 0..3 {
        for j in 0..=i {
            if (a[i][j] - a[j][i]).abs() > 1e-12 * m {
                return Err("camera grain covariance not symmetric".into());
            }
            let residual = a[i][j] - (0..j).map(|k| l[i][k] * l[j][k]).sum::<f64>();
            if i == j {
                if residual <= 1e-12 * m.max(1e-8) {
                    return Err("camera grain covariance PSD not strictly resolved".into());
                }
                l[i][i] = residual.sqrt();
            } else {
                l[i][j] = residual / l[j][j];
            }
        }
    }
    Ok(l)
}
fn sample_checks(s: &Stats, g: Gates, role: &str) -> Result<(), String> {
    cholesky(s.covariance).map_err(|e| format!("{role}: {e}"))?;
    if (0..3).any(|i| !(1e-10..=1.).contains(&s.covariance[i][i])) {
        return Err(format!(
            "camera grain {role} measured variance outside supported range"
        ));
    }
    if !s.max_frame_mean.is_finite() || s.max_frame_mean > g.max_frame_mean {
        return Err(format!(
            "camera grain {role} flat mean drift/level discrepancy {}",
            s.max_frame_mean
        ));
    }
    // Do not use a global average to hide spatially heterogeneous or
    // alternating frame variance. Also resolve the declared neutral mean
    // relative to the measured noise scale, not only absolute RGB units.
    for (i, mean) in s.frame_mean_rgb.iter().enumerate() {
        let normalized = (0..3)
            .map(|j| mean[j].abs() / s.covariance[j][j].sqrt())
            .fold(0., f64::max);
        if normalized > 0.15 {
            return Err(format!(
                "camera grain {role} frame {i} normalized neutral-mean discrepancy {normalized}"
            ));
        }
    }
    for (i, cov) in s.frame_covariances.iter().enumerate() {
        let error = norm_error(*cov, s.covariance, s.covariance);
        if error > g.max_stationarity_error {
            return Err(format!(
                "camera grain {role} nonstationary frame {i} covariance {error}"
            ));
        }
    }
    for (i, cov) in s.quadrant_covariances.iter().enumerate() {
        let error = norm_error(*cov, s.covariance, s.covariance);
        if error > g.max_stationarity_error {
            return Err(format!(
                "camera grain {role} nonstationary quadrant {i} covariance {error}"
            ));
        }
    }
    if s.kurtosis
        .iter()
        .any(|v| !v.is_finite() || (v - 3.).abs() > g.max_kurtosis_error)
    {
        return Err(format!(
            "camera grain {role} marginal kurtosis outside Gaussian-like profile {:?}",
            s.kurtosis
        ));
    }
    let fixed = norm_error(s.static_scaled_covariance, s.covariance, s.covariance);
    if fixed > g.max_fixed_pattern_error {
        return Err(format!(
            "camera grain {role} fixed-pattern/temporal-mean covariance mismatch {fixed}"
        ));
    }
    for (i, lag) in s.temporal.iter().enumerate() {
        let err = norm_error(*lag, [[0.; 3]; 3], s.covariance);
        if err > g.max_temporal_error {
            return Err(format!(
                "camera grain {role} temporal lag {} correlation {err}",
                i + 1
            ));
        }
    }
    Ok(())
}
fn fitted_rho(s: &[&Stats], lag: usize) -> f64 {
    let mut a = 0.;
    let mut b = 0.;
    for r in s {
        for i in 0..3 {
            for j in 0..3 {
                let d = scale(r.covariance, i, j);
                let m = r.covariance[i][j] / d;
                a += m * (r.spatial[lag][i][j] / d);
                b += m * m;
            }
        }
    }
    a / b
}
fn expected_lag(r: [f64; 2], k: usize) -> f64 {
    match k {
        0 => r[0],
        1 => r[1],
        2 | 3 => r[0] * r[1],
        _ => 0.,
    }
}
fn spatial_checks(s: &Stats, c: M, r: [f64; 2], g: Gates, role: &str) -> Result<f64, String> {
    let mut worst = 0f64;
    for k in 0..LAGS.len() {
        let error = norm_error(s.spatial[k], mul(c, expected_lag(r, k)), c);
        if error > g.max_spatial_error {
            return Err(format!(
                "camera grain {role} unsupported spatial lag {:?} normalized error {error}",
                LAGS[k]
            ));
        }
        worst = worst.max(error);
    }
    Ok(worst)
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Model {
    pub read_covariance: M,
    pub shot_covariance_per_unit: M,
    pub rho: [f64; 2],
    pub heldout_covariance_error: f64,
    pub max_verified_spatial_error: f64,
}
impl Model {
    fn covariance(self, s: f64) -> M {
        add(self.read_covariance, mul(self.shot_covariance_per_unit, s))
    }
}
pub(super) fn calibrate(
    low: &Stats,
    high: &Stats,
    heldout: &Stats,
    levels: Levels,
    g: Gates,
) -> Result<Model, String> {
    levels.validate()?;
    g.validate()?;
    // Neither heldout statistics nor the target can choose coefficients.
    sample_checks(low, g, "low")?;
    sample_checks(high, g, "high")?;
    let shot = mul(
        sub(high.covariance, low.covariance),
        1. / (levels.high - levels.low),
    );
    let read = sub(low.covariance, mul(shot, levels.low));
    cholesky(read).map_err(|e| format!("camera grain read {e}"))?;
    cholesky(shot).map_err(|e| format!("camera grain signal-dependent shot {e}"))?;
    let rho = [fitted_rho(&[low, high], 0), fitted_rho(&[low, high], 1)];
    if rho.iter().any(|v| !(-0.49..=0.49).contains(v)) {
        return Err(
            "camera grain short-range correlation outside supported separable two-tap model".into(),
        );
    }
    let e0 = spatial_checks(low, low.covariance, rho, g, "low")?;
    let e1 = spatial_checks(high, high.covariance, rho, g, "high")?;
    let mut model = Model {
        read_covariance: read,
        shot_covariance_per_unit: shot,
        rho,
        heldout_covariance_error: 0.,
        max_verified_spatial_error: e0.max(e1),
    };
    sample_checks(heldout, g, "heldout")?;
    let expected = model.covariance(levels.heldout);
    let discrepancy = norm_error(heldout.covariance, expected, expected);
    if discrepancy > g.max_covariance_error {
        return Err(format!(
            "camera grain heldout signal-dependent covariance mismatch {discrepancy}"
        ));
    }
    let e = spatial_checks(heldout, expected, rho, g, "heldout")?;
    model.heldout_covariance_error = discrepancy;
    model.max_verified_spatial_error = model.max_verified_spatial_error.max(e);
    Ok(model)
}
fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}
fn innovation(seed: u64, frame: i64, x: isize, y: isize, ch: usize) -> f64 {
    let key = splitmix(
        seed ^ splitmix((frame as u64) ^ 0x243f6a8885a308d3)
            ^ splitmix((x as i64 as u64).wrapping_mul(0x9e3779b185ebca87) ^ 0x13198a2e03707344)
            ^ splitmix((y as i64 as u64).wrapping_mul(0xc2b2ae3d27d4eb4f) ^ 0xa4093822299f31d0)
            ^ splitmix((ch as u64).wrapping_mul(0x165667b19e3779f9) ^ 0x082efa98ec4e6c89),
    );
    // Twelve independent 24-bit midpoint uniforms: bounded, symmetric,
    // near-Gaussian with explicit variance and ~2.9 innovation kurtosis.
    // No platform-dependent random state, logarithm, or trigonometric RNG.
    let mut sum = 0i64;
    for i in 0..12 {
        sum += ((splitmix(key.wrapping_add(i * 0x100000001b3)) >> 40) as i64) * 2 + 1 - (1 << 24);
    }
    sum as f64 / (2. * (((1u64 << 48) - 1) as f64).sqrt())
}
fn coefficients(r: f64) -> [f64; 2] {
    let a = ((1. + (1. - 4. * r * r).sqrt()) * 0.5).sqrt();
    [a, r / a]
}
fn random_row(dst: &mut [V], seed: u64, frame: i64, y: isize) {
    for (x, p) in dst.iter_mut().enumerate() {
        if x % 1024 == 0 {
            crate::guard::check();
        }
        *p = std::array::from_fn(|ch| innovation(seed, frame, x as isize - 1, y, ch));
    }
}
pub(super) fn validate_mask(m: &[f32], w: usize, h: usize) -> Result<(), String> {
    validate_picture(m, w, h)?;
    for (i, p) in m.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if !(0. ..=1.).contains(&p[0])
            || p[1].to_bits() != p[0].to_bits()
            || p[2].to_bits() != p[0].to_bits()
        {
            return Err(format!(
                "camera grain amplitude mask requires exact grayscale in [0,1] at pixel {i}"
            ));
        }
    }
    Ok(())
}
#[derive(Default, Debug)]
pub(super) struct RenderMetrics {
    pub unchanged_pixels: usize,
    pub active_pixels: usize,
    pub max_abs_added_noise: f64,
    pub sum_added_noise: V,
}
pub(super) fn render(
    target: &[f32],
    mask: &[f32],
    w: usize,
    h: usize,
    seed: u64,
    frame: i64,
    levels: Levels,
    model: Model,
) -> Result<(Vec<f32>, RenderMetrics), String> {
    validate_picture(target, w, h)?;
    validate_mask(mask, w, h)?;
    levels.validate()?;
    let ax = coefficients(model.rho[0]);
    let ay = coefficients(model.rho[1]);
    let mut prev = allocate(w + 1)?;
    let mut cur = allocate(w + 1)?;
    random_row(&mut prev, seed, frame, -1);
    let mut result = Vec::new();
    result
        .try_reserve_exact(target.len())
        .map_err(|e| e.to_string())?;
    let mut metrics = RenderMetrics::default();
    for y in 0..h {
        crate::guard::check();
        random_row(&mut cur, seed, frame, y as isize);
        for x in 0..w {
            let i = 4 * (y * w + x);
            let p = &target[i..][..4];
            let m = f64::from(mask[i]);
            if m == 0. {
                result.extend_from_slice(p);
                metrics.unchanged_pixels += 1;
                continue;
            }
            let v = std::array::from_fn::<_, 3, _>(|j| f64::from(p[j]));
            let s = 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
            if !(levels.low..=levels.high).contains(&s) {
                return Err(format!("camera grain active target luminance {s} outside measured calibration range at ({x},{y})"));
            }
            let l = cholesky(model.covariance(s))?;
            let z: V = std::array::from_fn(|j| {
                ay[0] * (ax[0] * cur[x + 1][j] + ax[1] * cur[x][j])
                    + ay[1] * (ax[0] * prev[x + 1][j] + ax[1] * prev[x][j])
            });
            for j in 0..3 {
                let delta = m * (0..=j).map(|k| l[j][k] * z[k]).sum::<f64>();
                let v = (v[j] + delta) as f32;
                if !v.is_finite() {
                    return Err("camera grain output not representable as finite FLOAT32".into());
                }
                let actual = f64::from(v) - f64::from(p[j]);
                metrics.max_abs_added_noise = metrics.max_abs_added_noise.max(actual.abs());
                metrics.sum_added_noise[j] += actual;
                result.push(v);
            }
            result.push(p[3]);
            metrics.active_pixels += 1;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    Ok((result, metrics))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn g() -> Gates {
        Gates {
            max_frame_mean: 0.01,
            max_covariance_error: 0.05,
            max_spatial_error: 0.05,
            max_temporal_error: 0.05,
            max_fixed_pattern_error: 0.10,
            max_stationarity_error: 0.12,
            max_kurtosis_error: 0.2,
        }
    }
    fn levels() -> Levels {
        Levels {
            low: 0.,
            high: 2.,
            heldout: 0.75,
        }
    }
    fn diag(x: f64) -> M {
        [[x, 0., 0.], [0., x * 1.2, 0.], [0., 0., x * 0.8]]
    }
    fn stats(c: M, r: [f64; 2]) -> Stats {
        Stats {
            covariance: c,
            spatial: std::array::from_fn(|i| mul(c, expected_lag(r, i))),
            temporal: [[[0.; 3]; 3]; 2],
            static_scaled_covariance: c,
            mean: [0.; 3],
            max_frame_mean: 0.,
            frame_mean_rgb: vec![[0.; 3]; 8],
            frame_covariances: vec![c; 8],
            quadrant_covariances: [c; 4],
            kurtosis: [3.; 3],
            frames: 8,
            samples: 32768,
        }
    }
    #[test]
    fn calibrates_psd_affine_rgb_and_refuses_mismatched_heldout_or_lag() {
        let r = [0.21, -0.17];
        let read = diag(0.0004);
        let shot = diag(0.0008);
        let l = levels();
        let lo = stats(read, r);
        let hi = stats(add(read, mul(shot, l.high)), r);
        let h = stats(add(read, mul(shot, l.heldout)), r);
        let m = calibrate(&lo, &hi, &h, l, g()).unwrap();
        assert!(
            norm_error(m.read_covariance, read, read) < 1e-12
                && norm_error(m.shot_covariance_per_unit, shot, shot) < 1e-12
        );
        assert!((m.rho[0] - r[0]).abs() < 1e-12 && (m.rho[1] - r[1]).abs() < 1e-12);
        let bad = stats(mul(h.covariance, 1.2), r);
        assert!(calibrate(&lo, &hi, &bad, l, g())
            .unwrap_err()
            .contains("heldout"));
        let mut bad = hi.clone();
        bad.spatial[4] = mul(hi.covariance, 0.2);
        assert!(calibrate(&lo, &bad, &h, l, g())
            .unwrap_err()
            .contains("spatial"));
        let mut bad = h.clone();
        bad.static_scaled_covariance = mul(h.covariance, 2.);
        assert!(calibrate(&lo, &hi, &bad, l, g())
            .unwrap_err()
            .contains("fixed-pattern"));
        let mut bad = h.clone();
        bad.temporal[1] = mul(h.covariance, 0.2);
        assert!(calibrate(&lo, &hi, &bad, l, g())
            .unwrap_err()
            .contains("temporal"));
        assert!(calibrate(&hi, &lo, &h, l, g()).is_err());
    }
    #[test]
    fn deterministic_seeded_noise_preserves_masked_signed_words() {
        let l = levels();
        let c = diag(0.002);
        let model = Model {
            read_covariance: c,
            shot_covariance_per_unit: c,
            rho: [0.25, -0.15],
            heldout_covariance_error: 0.,
            max_verified_spatial_error: 0.,
        };
        let mut t = [0.5, 0.3, 0.4, 1.].repeat(16 * 16);
        t[0] = -0.;
        t[1] = 5.;
        t[2] = -9.;
        let mut mask = [1.; 4].repeat(16 * 16);
        mask[..4].copy_from_slice(&[0., 0., 0., 1.]);
        let (a, m) = render(&t, &mask, 16, 16, 5, 10, l, model).unwrap();
        assert_eq!(
            a[..4].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            t[..4].iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
        assert_eq!(m.unchanged_pixels, 1);
        assert_eq!(a, render(&t, &mask, 16, 16, 5, 10, l, model).unwrap().0);
        assert_ne!(a, render(&t, &mask, 16, 16, 6, 10, l, model).unwrap().0);
        assert_ne!(a, render(&t, &mask, 16, 16, 5, 11, l, model).unwrap().0);
        t[4] = 100.;
        assert!(render(&t, &mask, 16, 16, 5, 10, l, model)
            .unwrap_err()
            .contains("outside"));
    }
    #[test]
    fn measured_statistics_and_innovation_variance_are_nontrivial() {
        let (w, h) = (64, 64);
        let l = levels();
        let model = Model {
            read_covariance: diag(0.0001),
            shot_covariance_per_unit: diag(0.0001),
            rho: [0.2, -0.15],
            heldout_covariance_error: 0.,
            max_verified_spatial_error: 0.,
        };
        let mut a = Accumulator::new(w, h, 0.75).unwrap();
        let target = [0.75, 0.75, 0.75, 1.].repeat(w * h);
        let mask = [1.; 4].repeat(w * h);
        for f in 0..8 {
            let (r, _) = render(&target, &mask, w, h, 0xaced, f, l, model).unwrap();
            a.add(&r).unwrap();
        }
        let observed = a.finish().unwrap();
        let expected = model.covariance(0.75);
        assert!(norm_error(observed.covariance, expected, expected) < 0.03);
        assert!(spatial_checks(&observed, expected, model.rho, g(), "test").is_ok());
        assert!(sample_checks(&observed, g(), "test").is_ok());
    }
}
