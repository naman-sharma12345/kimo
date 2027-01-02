//! Reviewed rectified stereo: bounded *measured integer* disparity,
//! complete independent candidate support, local texture, actual
//! photometric cost and numerical uniqueness, exact reciprocal match.
//! Explicit unknowns, no interpolation/inferred depth/hole filling.
pub(super) const PROFILE: &str = "reviewed_rectified_integer_stereo_depth_v1";
pub(super) const MAX_PIXELS: usize = 2_097_152;
pub(super) const MAX_WORK: usize = 128_000_000;
pub(super) const CHANNELS: [&str; 6] = ["Z", "D", "VALID", "COST", "MARGIN", "MATTE"];
const MAX_RGB: f32 = 64.;
#[derive(Clone, Copy, Debug)]
pub(super) struct Params {
    pub focal_px: f64,
    pub baseline_m: f64,
    pub disparity_min: usize,
    pub disparity_max: usize,
    pub radius: usize,
    pub max_mean_abs_error: f64,
    pub min_horizontal_texture: f64,
    pub min_center_horizontal_texture: f64,
    pub min_uniqueness_margin: f64,
    pub uniqueness_ratio: f64,
    pub min_valid_fraction: f64,
    pub band_near_m: f64,
    pub band_far_m: f64,
}
impl Params {
    pub(super) fn validate(self, w: usize, h: usize) -> Result<(), String> {
        if !((1. ..=100_000.).contains(&self.focal_px) && (1e-5..=1000.).contains(&self.baseline_m))
        {
            return Err("stereo requires reviewed finite positive common focal pixel length and physical baseline meters".into());
        }
        if !(1..=128).contains(&self.disparity_min)
            || !(1..=128).contains(&self.disparity_max)
            || self.disparity_min >= self.disparity_max
            || self.disparity_max - self.disparity_min + 1 > 64
            || !(1..=5).contains(&self.radius)
        {
            return Err("stereo requires positive integer disparity range within 1..128, 2..64 candidates and radius 1..5".into());
        }
        if w.checked_mul(h).is_none_or(|n| n == 0 || n > MAX_PIXELS)
            || w <= 2 * self.radius + self.disparity_max
            || h <= 2 * self.radius
        {
            return Err(
                "stereo measured raster cannot admit the bounded complete disparity search window"
                    .into(),
            );
        }
        if !(1e-6..=0.05).contains(&self.max_mean_abs_error)
            || !(1e-5..=1.).contains(&self.min_horizontal_texture)
            || !(1e-5..=1.).contains(&self.min_center_horizontal_texture)
            || !(1e-6..=0.1).contains(&self.min_uniqueness_margin)
            || !(0.05..=0.9).contains(&self.uniqueness_ratio)
            || !(0. ..=1.).contains(&self.min_valid_fraction)
            || !self.band_near_m.is_finite()
            || !self.band_far_m.is_finite()
            || !(0. ..=1e8).contains(&self.band_near_m)
            || self.band_near_m >= self.band_far_m
            || self.band_far_m > 1e8
        {
            return Err("stereo bounded finite texture/residual/uniqueness/valid fraction/depth-band gates invalid".into());
        }
        let z = self.focal_px * self.baseline_m / self.disparity_min as f64;
        if !z.is_finite()
            || z > 1e8
            || !(self.focal_px * self.baseline_m / self.disparity_max as f64 > 0.)
        {
            return Err(
                "stereo derived camera-axis metric depth outside supported finite extent".into(),
            );
        }
        Ok(())
    }
}
#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    pub rgba: &'a [f32],
    pub validity: &'a [f32],
}
#[derive(Default, Debug)]
pub(super) struct Metrics {
    pub candidate_pixel_work: usize,
    pub valid_pixels: usize,
    pub unknown_pixels: usize,
    pub unknown_candidate_support: usize,
    pub unknown_texture: usize,
    pub unknown_center_texture: usize,
    pub unknown_residual: usize,
    pub unknown_uniqueness: usize,
    pub unknown_reciprocal: usize,
    pub right_qualified_pixels: usize,
    pub selected_band_pixels: usize,
    pub min_accepted_disparity: Option<usize>,
    pub max_accepted_disparity: Option<usize>,
    pub max_accepted_cost: f64,
    pub min_certified_margin: Option<f64>,
    pub min_certified_texture: Option<f64>,
    pub min_certified_center_texture: Option<f64>,
    pub max_integral_cost_uncertainty: f64,
    pub valid_fraction: f64,
}
pub(super) struct ResultFrame {
    pub data: Vec<[f32; 6]>,
    pub metrics: Metrics,
}
fn validate_view(v: View<'_>, w: usize, h: usize) -> Result<(), String> {
    let len = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or("stereo registered raster extent overflow")?;
    if v.rgba.len() != len || v.validity.len() != len {
        return Err("stereo exact registered picture/validity raster extent mismatch".into());
    }
    for i in 0..w * h {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let k = i * 4;
        let p = &v.rgba[k..k + 4];
        let a = &v.validity[k..k + 4];
        if p.iter().any(|x| !x.is_finite()) || !(0. ..=1.).contains(&p[3]) {
            return Err(format!(
                "stereo finite straight RGB and physical alpha required at ({},{})",
                i % w,
                i / w
            ));
        }
        if a[3] != 1. || a[0] != a[1] || a[0] != a[2] || (a[0] != 0. && a[0] != 1.) {
            return Err(format!("stereo actual source validity requires exact opaque canonical binary RGB at ({},{})",i%w,i/w));
        }
        if a[0] == 1. && (p[3] != 1. || p[..3].iter().any(|x| !(-MAX_RGB..=MAX_RGB).contains(x))) {
            return Err(format!("stereo reviewed valid source samples must be opaque and within bounded signed linear RGB [-64,64] at ({},{})",i%w,i/w));
        }
    }
    Ok(())
}
// Only nonnegative absolute RGB differences enter the integrals. A
// fixed row-prefix + column-prefix summation path has <=w+h+O(1)
// additions per corner; use a conservative arithmetic envelope for
// the four actual corner operands, not an invented epsilon tie break.
struct Integral {
    w: usize,
    h: usize,
    stride: usize,
    sum: Vec<f64>,
    count: Vec<u32>,
    nonzero: Vec<u32>,
    gamma: f64,
}
#[derive(Clone, Copy, Debug)]
struct Estimate {
    value: f64,
    error: f64,
}
impl Estimate {
    fn lower(self) -> f64 {
        (self.value - self.error).max(0.)
    }
    fn upper(self) -> f64 {
        self.value + self.error
    }
}
fn allocated<T: Clone>(n: usize, v: T) -> Result<Vec<T>, String> {
    let mut out = Vec::new();
    out.try_reserve_exact(n).map_err(|e| e.to_string())?;
    out.resize(n, v);
    Ok(out)
}
impl Integral {
    fn new(w: usize, h: usize) -> Result<Self, String> {
        let stride = w.checked_add(1).ok_or("stereo integral stride overflow")?;
        let n = stride
            .checked_mul(h.checked_add(1).ok_or("stereo integral height overflow")?)
            .ok_or("stereo integral extent overflow")?;
        crate::resource_limits::reserve(
            n.checked_mul(16).ok_or("stereo integral bytes overflow")?,
        )?;
        Ok(Self {
            w,
            h,
            stride,
            sum: allocated(n, 0.)?,
            count: allocated(n, 0)?,
            nonzero: allocated(n, 0)?,
            gamma: 8. * f64::EPSILON * (w + h + 12) as f64,
        })
    }
    fn fill(&mut self, mut f: impl FnMut(usize, usize) -> Option<f64>) -> Result<(), String> {
        for y in 0..self.h {
            crate::guard::check();
            let (mut s, mut n, mut z) = (0., 0u32, 0u32);
            for x in 0..self.w {
                if let Some(v) = f(x, y) {
                    if !v.is_finite() || v < 0. {
                        return Err("stereo nonnegative finite RGB integral input required".into());
                    }
                    s += v;
                    n += 1;
                    if v != 0. {
                        z += 1;
                    }
                }
                let k = (y + 1) * self.stride + x + 1;
                let above = k - self.stride;
                self.sum[k] = self.sum[above] + s;
                self.count[k] = self.count[above] + n;
                self.nonzero[k] = self.nonzero[above] + z;
            }
        }
        Ok(())
    }
    fn mean(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Result<Option<Estimate>, String> {
        let a = y0 * self.stride + x0;
        let b = y0 * self.stride + x1;
        let c = y1 * self.stride + x0;
        let d = y1 * self.stride + x1;
        let expect = (x1 - x0) * (y1 - y0);
        let cardinal = |q: &[u32]| (q[d] - q[b]) - (q[c] - q[a]);
        if cardinal(&self.count) as usize != expect {
            return Ok(None);
        }
        // All actual source differences zero: certify exact score zero,
        // not a small positive/negative prefix-cancellation artifact.
        if cardinal(&self.nonzero) == 0 {
            return Ok(Some(Estimate {
                value: 0.,
                error: 0.,
            }));
        }
        let sum = (self.sum[d] - self.sum[b]) - (self.sum[c] - self.sum[a]);
        let scale = self.sum[d] + self.sum[b] + self.sum[c] + self.sum[a];
        let e = self.gamma * scale;
        if !sum.is_finite() || !e.is_finite() || sum < -e {
            return Err("stereo nonnegative photometric integral precision unresolved".into());
        }
        let den = 3. * expect as f64;
        Ok(Some(Estimate {
            value: sum.max(0.) / den,
            error: e / den,
        }))
    }
}
fn difference(a: &[f32], b: &[f32]) -> f64 {
    (0..3)
        .map(|c| (f64::from(a[c]) - f64::from(b[c])).abs())
        .sum::<f64>()
}
#[derive(Clone, Copy)]
struct TextureEvidence {
    patch: f64,
    center: f64,
}
fn texture(
    view: View<'_>,
    w: usize,
    h: usize,
    r: usize,
    map: &mut Integral,
) -> Result<Vec<TextureEvidence>, String> {
    map.fill(|x, y| {
        if x == 0 {
            return None;
        }
        let l = (y * w + x - 1) * 4;
        let k = l + 4;
        if view.validity[l] != 1. || view.validity[k] != 1. {
            return None;
        }
        Some(difference(&view.rgba[l..l + 4], &view.rgba[k..k + 4]))
    })?;
    let mut out = allocated(w * h, TextureEvidence { patch: -1., center: -1. })?;
    for y in r..h - r {
        crate::guard::check();
        for x in r..w - r {
            // Every *horizontal* adjacent pair inside the source
            // patch. A truly vertical-only signal cannot establish
            // horizontal integer disparity; gradient texture gate.
            if let Some(e) = map.mean(x - r + 1, y - r, x + r + 1, y + r + 1)? {
                let i = (y * w + x) * 4;
                // Both immediate center-to-neighbor horizontal contrasts
                // must be measured. A strong edge anywhere in the patch
                // cannot rescue a flat center, nor can one adjacent edge
                // rescue the other flat side. Exact support in the patch
                // already guarantees all three actual samples are valid.
                // A direct difference/sum/divide path has <= 6 floating
                // operations; round its nonnegative mean conservatively.
                let side_a = difference(&view.rgba[i-4..i], &view.rgba[i..i+4]) / 3.;
                let side_b = difference(&view.rgba[i..i+4], &view.rgba[i+4..i+8]) / 3.;
                let center = side_a.min(side_b);
                out[y*w+x] = TextureEvidence { patch: e.lower(), center: (center * (1. - 16. * f64::EPSILON)).max(0.) };
            }
        }
    }
    Ok(out)
}
#[derive(Clone, Copy)]
struct Best {
    estimate: Estimate,
    disparity: usize,
    second_nominal: f64,
    other_lower: f64,
    supported: usize,
}
impl Default for Best {
    fn default() -> Self {
        Self {
            estimate: Estimate {
                value: f64::INFINITY,
                error: 0.,
            },
            disparity: 0,
            second_nominal: f64::INFINITY,
            other_lower: f64::INFINITY,
            supported: 0,
        }
    }
}
impl Best {
    fn add(&mut self, d: usize, e: Estimate) {
        self.supported += 1;
        if e.value < self.estimate.value {
            self.second_nominal = self.second_nominal.min(self.estimate.value);
            self.other_lower = self.other_lower.min(self.estimate.lower());
            self.estimate = e;
            self.disparity = d;
        } else {
            self.second_nominal = self.second_nominal.min(e.value);
            self.other_lower = self.other_lower.min(e.lower());
        }
    }
    fn margin(self) -> f64 {
        self.other_lower - self.estimate.upper()
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reject {
    Support,
    Texture,
    CenterTexture,
    Residual,
    Uniqueness,
    Good,
}
fn qualify(b: Best, t: TextureEvidence, p: Params) -> Reject {
    if b.supported != p.disparity_max - p.disparity_min + 1
        || b.disparity == 0
        || !b.second_nominal.is_finite()
    {
        return Reject::Support;
    }
    if t.patch < p.min_horizontal_texture {
        return Reject::Texture;
    }
    if t.center < p.min_center_horizontal_texture {
        return Reject::CenterTexture;
    }
    if b.estimate.upper() > p.max_mean_abs_error {
        return Reject::Residual;
    }
    // Against the minimum lower bound of ALL other actual candidates,
    // not merely the nominal runner-up (which might have smaller error).
    if b.margin() < p.min_uniqueness_margin
        || b.estimate.upper() > p.uniqueness_ratio * b.other_lower
    {
        return Reject::Uniqueness;
    }
    Reject::Good
}
pub(super) fn measure(
    left: View<'_>,
    right: View<'_>,
    w: usize,
    h: usize,
    p: Params,
    budget: usize,
) -> Result<ResultFrame, String> {
    p.validate(w, h)?;
    validate_view(left, w, h)?;
    validate_view(right, w, h)?;
    let pixels = w * h;
    let count = p.disparity_max - p.disparity_min + 1;
    let work = pixels
        .checked_mul(count + 4)
        .ok_or("stereo candidate-pixel work overflow")?;
    if work > budget.min(MAX_WORK) {
        return Err("stereo bounded streamed candidate-pixel work budget exceeded".into());
    }
    // One reused integral (incl exact support/nonzero counts), per-view
    // texture and two independent best/second candidate states. No cost
    // volume, no unbounded dense correspondence search.
    let reserve = pixels
        .checked_mul(2 * std::mem::size_of::<Best>() + 2 * std::mem::size_of::<TextureEvidence>() + 24)
        .ok_or("stereo retained candidate/output work memory overflow")?;
    let integral_bytes = (w + 1)
        .checked_mul(h + 1)
        .and_then(|n| n.checked_mul(16))
        .ok_or("stereo integral work memory overflow")?;
    crate::resource_limits::reserve(
        reserve
            .checked_add(integral_bytes)
            .ok_or("stereo aggregate candidate/integral memory overflow")?,
    )?;
    let mut map = Integral::new(w, h)?;
    let lt = texture(left, w, h, p.radius, &mut map)?;
    let rt = texture(right, w, h, p.radius, &mut map)?;
    let mut lb = allocated(pixels, Best::default())?;
    let mut rb = allocated(pixels, Best::default())?;
    let mut m = Metrics {
        candidate_pixel_work: work,
        ..Default::default()
    };
    let r = p.radius;
    for d in p.disparity_min..=p.disparity_max {
        crate::guard::check();
        // Symmetric actual aligned pair cost for a particular disparity.
        // Same mathematical window cost, independent alternative sets
        // and best/second state at left x and right x-d.
        map.fill(|x, y| {
            if x < d {
                return None;
            }
            let l = (y * w + x) * 4;
            let q = (y * w + x - d) * 4;
            if left.validity[l] != 1. || right.validity[q] != 1. {
                return None;
            }
            Some(difference(&left.rgba[l..l + 4], &right.rgba[q..q + 4]))
        })?;
        for y in r..h - r {
            crate::guard::check();
            for x in r + d..w - r {
                if let Some(e) = map.mean(x - r, y - r, x + r + 1, y + r + 1)? {
                    m.max_integral_cost_uncertainty = m.max_integral_cost_uncertainty.max(e.error);
                    lb[y * w + x].add(d, e);
                    rb[y * w + x - d].add(d, e);
                }
            }
        }
    }
    drop(map);
    let mut data = allocated(pixels, [0.; 6])?;
    for i in 0..pixels {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if qualify(rb[i], rt[i], p) == Reject::Good {
            m.right_qualified_pixels += 1;
        }
        let a = lb[i];
        match qualify(a, lt[i], p) {
            Reject::Support => {
                m.unknown_candidate_support += 1;
                continue;
            }
            Reject::Texture => {
                m.unknown_texture += 1;
                continue;
            }
            Reject::CenterTexture => {
                m.unknown_center_texture += 1;
                continue;
            }
            Reject::Residual => {
                m.unknown_residual += 1;
                continue;
            }
            Reject::Uniqueness => {
                m.unknown_uniqueness += 1;
                continue;
            }
            Reject::Good => {}
        }
        if i % w < a.disparity {
            return Err("stereo actual accepted candidate index outside right raster".into());
        }
        let j = i - a.disparity;
        let b = rb[j];
        if qualify(b, rt[j], p) != Reject::Good || b.disparity != a.disparity {
            m.unknown_reciprocal += 1;
            continue;
        }
        let depth = p.focal_px * p.baseline_m / a.disparity as f64;
        let z = depth as f32;
        let d = a.disparity as f32;
        let cost = a.estimate.value as f32;
        let margin = (a.second_nominal - a.estimate.value) as f32;
        if !z.is_finite() || z <= 0. || !cost.is_finite() || !margin.is_finite() || margin <= 0. {
            return Err("stereo accepted discrete hypothesis cannot encode finite positive metric depth and uniqueness evidence".into());
        }
        let band = if (p.band_near_m..=p.band_far_m).contains(&depth) {
            1.
        } else {
            0.
        };
        if band == 1. {
            m.selected_band_pixels += 1;
        }
        data[i] = [z, d, 1., cost, margin, band];
        m.valid_pixels += 1;
        m.min_accepted_disparity = Some(
            m.min_accepted_disparity
                .map_or(a.disparity, |v| v.min(a.disparity)),
        );
        m.max_accepted_disparity = Some(
            m.max_accepted_disparity
                .map_or(a.disparity, |v| v.max(a.disparity)),
        );
        m.max_accepted_cost = m
            .max_accepted_cost
            .max(a.estimate.value.max(b.estimate.value));
        let margin = a.margin().min(b.margin());
        let texture = lt[i].patch.min(rt[j].patch);
        let center_texture = lt[i].center.min(rt[j].center);
        m.min_certified_margin = Some(m.min_certified_margin.map_or(margin, |v| v.min(margin)));
        m.min_certified_texture = Some(m.min_certified_texture.map_or(texture, |v| v.min(texture)));
        m.min_certified_center_texture = Some(m.min_certified_center_texture.map_or(center_texture, |v| v.min(center_texture)));
    }
    m.unknown_pixels = pixels - m.valid_pixels;
    if m.unknown_pixels
        != m.unknown_candidate_support
            + m.unknown_texture
            + m.unknown_center_texture
            + m.unknown_residual
            + m.unknown_uniqueness
            + m.unknown_reciprocal
    {
        return Err("stereo deterministic unknown category accounting mismatch".into());
    }
    m.valid_fraction = m.valid_pixels as f64 / pixels as f64;
    if m.valid_fraction < p.min_valid_fraction {
        return Err(format!("stereo accepted discrete depth fraction {} below reviewed minimum {}; no unknown depth invented",m.valid_fraction,p.min_valid_fraction));
    }
    Ok(ResultFrame { data, metrics: m })
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 32;
    const H: usize = 12;
    fn params() -> Params {
        Params {
            focal_px: 100.,
            baseline_m: 0.12,
            disparity_min: 1,
            disparity_max: 5,
            radius: 1,
            max_mean_abs_error: 1e-5,
            min_horizontal_texture: 1e-3,
            min_center_horizontal_texture: 1e-3,
            min_uniqueness_margin: 1e-4,
            uniqueness_ratio: 0.5,
            min_valid_fraction: 0.,
            band_near_m: 3.9,
            band_far_m: 4.1,
        }
    }
    fn fixture(periodic: bool, flat: bool) -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>) {
        let mut l = Vec::new();
        for y in 0..H {
            for x in 0..W {
                let q = if flat {
                    0.4
                } else if periodic {
                    (x % 2) as f32 / 2.
                } else {
                    ((x * 73 + y * 29 + x * y * 17) % 101) as f32 / 101.
                };
                l.extend([q, q * 0.7, q * 1.25, 1.]);
            }
        }
        let mut r = vec![1.; W * H * 4];
        for y in 0..H {
            for x in 0..W - 3 {
                r[4 * (y * W + x)..4 * (y * W + x) + 4]
                    .copy_from_slice(&l[4 * (y * W + x + 3)..4 * (y * W + x + 3) + 4]);
            }
        }
        (l, r, vec![1.; W * H * 4], vec![1.; W * H * 4])
    }
    fn run(l: &[f32], r: &[f32], lv: &[f32], rv: &[f32], p: Params) -> Result<ResultFrame, String> {
        measure(
            View {
                rgba: l,
                validity: lv,
            },
            View {
                rgba: r,
                validity: rv,
            },
            W,
            H,
            p,
            MAX_WORK,
        )
    }
    #[test]
    fn exact_discrete_plane_depth_reciprocal_and_unknown_boundary() {
        let (l, r, lv, rv) = fixture(false, false);
        let q = run(&l, &r, &lv, &rv, params()).unwrap();
        assert!(q.metrics.valid_pixels > 100 && q.metrics.unknown_pixels > 0);
        assert_eq!(q.metrics.min_accepted_disparity, Some(3));
        assert_eq!(q.metrics.max_accepted_disparity, Some(3));
        assert_eq!(q.metrics.selected_band_pixels, q.metrics.valid_pixels);
        for p in q.data {
            if p[2] == 1. {
                assert_eq!(p[0], 4.);
                assert_eq!(p[1], 3.);
                assert_eq!(p[3], 0.);
                assert!(p[4] > 0.);
                assert_eq!(p[5], 1.);
            } else {
                assert!(p.iter().all(|v| v.to_bits() == 0));
            }
        }
    }
    #[test]
    fn depth_band_classifies_binary64_before_rounding_stored_depth() {
        let (l, r, lv, rv) = fixture(false, false);
        let p = Params {
            baseline_m: 0.1200000001,
            band_far_m: 4.,
            ..params()
        };
        assert!(p.focal_px*p.baseline_m/3. > 4.);
        assert_eq!((p.focal_px*p.baseline_m/3.) as f32,4.);
        let q=run(&l,&r,&lv,&rv,p).unwrap();
        assert!(q.metrics.valid_pixels>100);
        assert_eq!(q.metrics.selected_band_pixels,0);
        for z in q.data.iter().filter(|x| x[2]==1.) {
            assert_eq!(z[0],4.);
            assert_eq!(z[1],3.);
            assert_eq!(z[5],0.);
        }
    }
    #[test]
    fn flat_texture_and_repeating_ambiguous_patterns_are_not_depth() {
        let (l, r, lv, rv) = fixture(false, true);
        let q = run(&l, &r, &lv, &rv, params()).unwrap();
        assert_eq!(q.metrics.valid_pixels, 0);
        assert!(q.metrics.unknown_texture > 0);
        let (l, r, lv, rv) = fixture(true, false);
        let q = run(&l, &r, &lv, &rv, params()).unwrap();
        assert_eq!(q.metrics.valid_pixels, 0);
        assert!(q.metrics.unknown_uniqueness > 0);
    }
    #[test]
    fn local_center_cannot_borrow_texture_from_neighboring_edge() {
        let (mut l, mut r, lv, rv) = fixture(false, false);
        // Uniform center/one adjacent neighbor, next neighbor and
        // above/below patch remain varied. Exact correspondence exists
        // and surrounding patch is sufficiently textured/unique.
        let y = 6;
        let x = 16;
        for xx in x-1..=x {
            l[4*(y*W+xx)..4*(y*W+xx)+4].copy_from_slice(&[0.4,0.3,0.2,1.]);
        }
        for yy in 0..H {
            for xx in 0..W-3 {
                r[4*(yy*W+xx)..4*(yy*W+xx)+4].copy_from_slice(&l[4*(yy*W+xx+3)..4*(yy*W+xx+3)+4]);
            }
        }
        let q=run(&l,&r,&lv,&rv,params()).unwrap();
        assert_eq!(q.data[y*W+x],[0.;6]);
        assert!(q.metrics.unknown_center_texture>0 && q.metrics.valid_pixels>100);
    }
    #[test]
    fn actual_missing_support_alpha_and_required_coverage_refusal() {
        let (mut l, r, mut lv, rv) = fixture(false, false);
        let q = run(&l, &r, &lv, &rv, params()).unwrap();
        lv[4 * (6 * W + 16)..4 * (6 * W + 16) + 3].fill(0.);
        let z = run(&l, &r, &lv, &rv, params()).unwrap();
        assert_eq!(z.data[6 * W + 16][2], 0.);
        assert!(z.metrics.valid_pixels < q.metrics.valid_pixels);
        l[3] = 0.5;
        assert!(run(&l, &r, &lv, &rv, params())
            .err()
            .unwrap()
            .contains("opaque"));
        let (l, r, lv, rv) = fixture(false, true);
        let p = Params {
            min_valid_fraction: 0.1,
            ..params()
        };
        assert!(run(&l, &r, &lv, &rv, p)
            .err()
            .unwrap()
            .contains("below reviewed minimum"));
    }
    #[test]
    fn uniqueness_requires_all_candidate_lower_bounds_not_nominal_runner_up() {
        let mut b = Best::default();
        for (d, v, e) in [
            (1, 0.02, 0.0001),
            (2, 0.001, 0.0001),
            (3, 0.003, 0.0001),
            (4, 0.004, 0.0035),
            (5, 0.03, 0.001),
        ] {
            b.add(d, Estimate { value: v, error: e });
        }
        assert_eq!(b.disparity, 2);
        assert!(b.second_nominal > 0.002 && b.other_lower < 0.001);
        assert!(matches!(
            qualify(
                b,
                TextureEvidence { patch: 0.2, center: 0.2 },
                Params {
                    max_mean_abs_error: 0.01,
                    ..params()
                }
            ),
            Reject::Uniqueness
        ));
    }
}
