//! Reviewed rectified integer-disparity surface cards and exact rational
//! intermediate-camera coverage. Every nearer plane needs actual
//! presence or free-space evidence; an unobserved nearer plane stops the
//! ray. No guessing from a farther source, crossfade, flow, or hole fill.
pub(super) const PROFILE: &str = "reviewed_rectified_stereo_intermediate_camera_v1";
pub(super) const MAX_PIXELS: usize = 2_097_152;
pub(super) const MAX_WORK: usize = 128_000_000;
pub(super) const MAX_PLANES: usize = 8;
const MAX_RGB: f32 = 64.;

#[derive(Clone, Debug)]
pub(super) struct Params {
    pub disparities: Vec<u16>, // strictly descending: near to far
    pub target_num: u32,
    pub target_den: u32,
    pub focal_px: f64,
    pub baseline_m: f64,
    pub max_pair_rgb_disagreement: f64,
    pub min_known_fraction: f64,
}
fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}
impl Params {
    pub(super) fn validate(&self, w: usize, h: usize) -> Result<(), String> {
        if !(2..=MAX_PLANES).contains(&self.disparities.len())
            || self.disparities.iter().any(|d| !(1..=128).contains(d))
            || self.disparities.windows(2).any(|q| q[0] <= q[1])
        {
            return Err("stereo view requires 2..8 distinct reviewed positive integer disparities 128..1 in strict near-to-far order".into());
        }
        if !(2..=4096).contains(&self.target_den)
            || self.target_num == 0
            || self.target_num >= self.target_den
            || gcd(self.target_num, self.target_den) != 1
        {
            return Err("stereo view requires canonical strict interior rational target camera fraction with denominator 2..4096".into());
        }
        if !((1. ..=100_000.).contains(&self.focal_px) && (1e-5..=1000.).contains(&self.baseline_m))
            || !(0. ..=0.05).contains(&self.max_pair_rgb_disagreement)
            || !(0. ..=1.).contains(&self.min_known_fraction)
        {
            return Err("stereo view requires finite reviewed physical focal/baseline and bounded RGB-agreement/known-coverage gates".into());
        }
        if w.checked_mul(h).is_none_or(|n| n == 0 || n > MAX_PIXELS)
            || w <= usize::from(self.disparities[0])
        {
            return Err(
                "stereo view bounded full camera raster too small for reviewed disparity extent"
                    .into(),
            );
        }
        Ok(())
    }
    pub(super) fn breaks(&self) -> Vec<u32> {
        // Left inverse x_L=x_T+p*d/q. Right inverse
        // x_R=x_T-(q-p)*d/q. Because d is an integer endpoint
        // disparity, both source-cell boundary grids have identical
        // residues modulo q. Every plane contributes at most one
        // internal division per target pixel, independent of raster x.
        let q = self.target_den;
        let mut b = vec![0, q];
        for &d in &self.disparities {
            let residue = self.target_num * u32::from(d) % q;
            if residue != 0 {
                b.push(q - residue);
            }
        }
        b.sort_unstable();
        b.dedup();
        b
    }
    pub(super) fn work_per_frame(&self, w: usize, h: usize) -> Result<usize, String> {
        self.validate(w, h)?;
        let intervals = self.breaks().len() - 1;
        w.checked_mul(h)
            .and_then(|n| n.checked_mul(intervals * self.disparities.len()))
            .filter(|n| *n <= MAX_WORK)
            .ok_or_else(|| {
                "stereo view bounded per-frame exact rational plane test work exceeded".into()
            })
    }
    pub(super) fn channels(&self) -> Vec<String> {
        let mut v = vec![
            "KNOWN".to_owned(),
            "EMPTY".to_owned(),
            "UNKNOWN".to_owned(),
            "SURFACE".to_owned(),
        ];
        v.extend(self.disparities.iter().map(|d| format!("COV_D{d:03}")));
        v
    }
}
#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    pub rgba: &'a [f32],
    pub labels: &'a [f32],
}
// Zero disparity with A=1 means reviewed empty through all declared
// planes. Unknown is a separate code, not a far depth or absence.
const UNKNOWN: u16 = u16::MAX;
fn allocate<T: Clone>(n: usize, value: T) -> Result<Vec<T>, String> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|e| e.to_string())?;
    v.resize(n, value);
    Ok(v)
}
fn decode_labels(view: View<'_>, w: usize, h: usize, p: &Params) -> Result<Vec<u16>, String> {
    let n = w * h;
    if view.rgba.len() != 4 * n || view.labels.len() != 4 * n {
        return Err(
            "stereo view exact registered source picture/label raster extent differs".into(),
        );
    }
    let mut out = allocate(n, UNKNOWN)?;
    for i in 0..n {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        let v = &view.rgba[4 * i..4 * i + 4];
        let l = &view.labels[4 * i..4 * i + 4];
        if v.iter().any(|x| !x.is_finite()) || !(0. ..=1.).contains(&v[3]) {
            return Err(format!(
                "stereo view original physical straight picture alpha or finite RGB invalid at ({},{})",
                i % w,
                i / w
            ));
        }
        if l.iter().all(|x| x.to_bits() == 0) {
            continue;
        }
        if l[3] != 1. || l[0].to_bits() != l[1].to_bits() || l[0].to_bits() != l[2].to_bits() {
            return Err(format!(
                "stereo view reviewed labels require exact canonical RGB disparity and binary known alpha at ({},{})",
                i % w,
                i / w
            ));
        }
        if l[0].to_bits() == 0 {
            if v[3] != 0. {
                return Err(format!(
                    "stereo view reviewed empty ray requires actual zero picture alpha at ({},{})",
                    i % w,
                    i / w
                ));
            }
            out[i] = 0;
            continue;
        }
        let d=p.disparities.iter().copied().find(|&d|f32::from(d)==l[0])
            .ok_or_else(||format!("stereo view original visible label not in reviewed disparity planes at ({},{})",i%w,i/w))?;
        if v[3] != 1. || v[..3].iter().any(|x| !(-MAX_RGB..=MAX_RGB).contains(x)) {
            return Err(format!(
                "stereo view reviewed visible surface must have actual opaque bounded signed HDR RGB [-64,64] at ({},{})",
                i % w,
                i / w
            ));
        }
        out[i] = d;
    }
    Ok(out)
}
#[derive(Clone, Copy)]
enum Evidence {
    Present([f32; 3]),
    Absent,
    Unknown,
}
fn evidence(
    view: View<'_>,
    labels: &[u16],
    w: usize,
    y: usize,
    source_x2: i64,
    q: i64,
    d: u16,
) -> Evidence {
    // Midpoint in units of 1/(2q) lies strictly inside every relevant
    // source cell due exact rational partition. No clamping, extrapolation.
    let x = source_x2.div_euclid(2 * q);
    if x < 0 || x >= w as i64 {
        return Evidence::Unknown;
    }
    let i = y * w + x as usize;
    let s = labels[i];
    if s == UNKNOWN || s > d {
        Evidence::Unknown // no source visibility of this more distant plane
    } else if s < d {
        Evidence::Absent // actual farther or reviewed empty ray proves free space
    } else {
        let v = &view.rgba[4 * i..4 * i + 4];
        Evidence::Present([v[0], v[1], v[2]])
    }
}
#[derive(Clone, Copy)]
enum Hit {
    Unknown,
    Empty,
    Surface {
        index: usize,
        left: Option<[f32; 3]>,
        right: Option<[f32; 3]>,
    },
}
#[derive(Default, Debug)]
pub(super) struct Metrics {
    pub plane_tests: usize,
    pub target_intervals: u64,
    pub total_units: u64,
    pub surface_units: u64,
    pub empty_units: u64,
    pub unknown_units: u64,
    pub single_left_surface_units: u64,
    pub single_right_surface_units: u64,
    pub dual_surface_units: u64,
    pub plane_units: [u64; MAX_PLANES],
    pub max_actual_pair_rgb_disagreement: f64,
    pub fully_unknown_pixels: u64,
    pub fully_known_pixels: u64,
    pub exact_constant_straight_pixels: u64,
    pub known_fraction: f64,
}
pub(super) struct ResultFrame {
    pub straight: Vec<f32>,
    pub raw: Vec<Vec<f32>>,
    pub metrics: Metrics,
}
// Exact small floating expansion. Every actual native F32 multiplied
// by its integer area/camera weight (<=q²<=2^24) is exactly representable
// in f64 (<=48 significant bits); no floating resampling coefficient.
// Sum terms with error-free FastTwoSum and compare exact expansion to
// f32 neighboring midpoint * integer denominator before rounding once.
#[derive(Clone, Copy)]
struct Expansion {
    parts: [f64; 32],
    n: usize,
}
impl Default for Expansion {
    fn default() -> Self {
        Self {
            parts: [0.; 32],
            n: 0,
        }
    }
}
impl Expansion {
    fn add(&mut self, mut x: f64) -> Result<(), String> {
        if x == 0. {
            return Ok(());
        }
        let mut n = 0;
        for i in 0..self.n {
            let mut y = self.parts[i];
            if x.abs() < y.abs() {
                std::mem::swap(&mut x, &mut y);
            }
            let hi = x + y;
            let lo = y - (hi - x);
            if lo != 0. {
                self.parts[n] = lo;
                n += 1;
            }
            x = hi;
        }
        if x != 0. {
            if n >= self.parts.len() {
                return Err("stereo view exact radiance expansion bound".into());
            }
            self.parts[n] = x;
            n += 1;
        }
        self.n = n;
        Ok(())
    }
    fn sign(&self) -> std::cmp::Ordering {
        let v = if self.n == 0 {
            0.
        } else {
            self.parts[self.n - 1]
        };
        v.partial_cmp(&0.).unwrap()
    }
    fn compare(&self, threshold: f64) -> Result<std::cmp::Ordering, String> {
        let mut e = *self;
        e.add(-threshold)?;
        Ok(e.sign())
    }
    fn estimate(&self) -> f64 {
        self.parts[..self.n].iter().sum()
    }
}
// Compare exact signed difference of two actual native F32 words
// with the supplied finite F64 tolerance, not a rounded displayed
// magnitude. A tiny signed subnormal on the other side of an exact
// threshold must not disappear through f64 subtraction.
fn pair_within(a: f32, b: f32, threshold: f64) -> Result<bool, String> {
    use std::cmp::Ordering::{Greater, Less};
    let mut e = Expansion::default();
    e.add(f64::from(a))?;
    e.add(-f64::from(b))?;
    Ok(e.compare(threshold)? != Greater && e.compare(-threshold)? != Less)
}
// Known units and total units are bounded exact integers in binary64.
// Error-free multiply residual plus exact expansion comparison ensures
// the reported quotient's F64 rounding cannot accidentally satisfy a
// slightly higher reviewed gate.
fn known_fraction_meets(known: u64, total: u64, threshold: f64) -> Result<bool, String> {
    let total = total as f64;
    let product = threshold * total;
    let residual = threshold.mul_add(total, -product);
    let mut e = Expansion::default();
    e.add(known as f64)?;
    e.add(-product)?;
    e.add(-residual)?;
    Ok(e.sign() != std::cmp::Ordering::Less)
}
fn next_up(x: f32) -> f32 {
    if x == 0. {
        f32::from_bits(1)
    } else if x > 0. {
        f32::from_bits(x.to_bits() + 1)
    } else {
        f32::from_bits(x.to_bits() - 1)
    }
}
fn next_down(x: f32) -> f32 {
    if x == 0. {
        -f32::from_bits(1)
    } else if x > 0. {
        f32::from_bits(x.to_bits() - 1)
    } else {
        f32::from_bits(x.to_bits() + 1)
    }
}
fn round(e: &Expansion, den: u32) -> Result<f32, String> {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let sign = e.sign();
    if sign == Equal {
        return Ok(0.);
    }
    let den = f64::from(den);
    let mut c = (e.estimate() / den) as f32;
    for _ in 0..4 {
        if !c.is_finite() || c.abs() > MAX_RGB {
            return Err("stereo view derived radiance outside bounded finite range".into());
        }
        let lo = next_down(c);
        let hi = next_up(c);
        let lower = (f64::from(lo) + f64::from(c)) * 0.5 * den;
        let upper = (f64::from(c) + f64::from(hi)) * 0.5 * den;
        let even = c.to_bits() & 1 == 0;
        let a = e.compare(lower)?;
        let b = e.compare(upper)?;
        if a == Less || a == Equal && !even {
            c = lo;
            continue;
        }
        if b == Greater || b == Equal && !even {
            c = hi;
            continue;
        }
        return Ok(if c == 0. && sign == Less { -0. } else { c });
    }
    Err("stereo view exact bounded FLOAT32 radiance rounding unresolved".into())
}
#[derive(Default)]
struct Pixel {
    sums: [Expansion; 3],
    constant_bits: [u32; 3],
    same: [bool; 3],
    have: bool,
    surface: u32,
    empty: u32,
    unknown: u32,
    planes: [u32; MAX_PLANES],
}
impl Pixel {
    fn color(&mut self, rgb: [f32; 3], weight: u32) -> Result<(), String> {
        for (i, v) in rgb.into_iter().enumerate() {
            if !self.have {
                self.constant_bits[i] = v.to_bits();
                self.same[i] = true;
            } else if self.constant_bits[i] != v.to_bits() {
                self.same[i] = false;
            }
            self.sums[i].add(f64::from(v) * f64::from(weight))?;
        }
        self.have = true;
        Ok(())
    }
    fn finish(&self, q: u32) -> Result<([f32; 4], bool), String> {
        if self.surface + self.empty + self.unknown != q
            || self.planes.iter().sum::<u32>() != self.surface
        {
            return Err("stereo view exact positive rational coverage accounting differs".into());
        }
        if self.surface == 0 {
            return Ok(([0.; 4], false));
        }
        let mut out = [0.; 4];
        out[3] = ratio(self.surface, q);
        for i in 0..3 {
            out[i] = if self.same[i] {
                f32::from_bits(self.constant_bits[i])
            } else {
                round(&self.sums[i], self.surface * q)?
            };
        }
        Ok((out, self.same.iter().all(|x| *x)))
    }
}
fn ratio(n: u32, q: u32) -> f32 {
    (f64::from(n) / f64::from(q)) as f32
}
pub(super) fn synthesize(
    left: View<'_>,
    right: View<'_>,
    w: usize,
    h: usize,
    p: &Params,
    budget: usize,
) -> Result<ResultFrame, String> {
    let work = p.work_per_frame(w, h)?;
    if work > budget {
        return Err("stereo view aggregate plane test work budget exceeded".into());
    }
    let n = w * h;
    let channels = 4 + p.disparities.len();
    crate::resource_limits::reserve(
        n.checked_mul(4 + 16 + 4 * channels)
            .ok_or("stereo view retained working output extent overflow")?,
    )?;
    let l = decode_labels(left, w, h, p)?;
    let r = decode_labels(right, w, h, p)?;
    let mut straight = allocate(n * 4, 0.)?;
    let mut raw = Vec::with_capacity(channels);
    for _ in 0..channels {
        raw.push(allocate(n, 0.)?);
    }
    let breaks = p.breaks();
    let q = p.target_den;
    let t = p.target_num;
    let mut m = Metrics {
        plane_tests: work,
        ..Default::default()
    };
    for y in 0..h {
        crate::guard::check();
        for x in 0..w {
            if x % 128 == 0 {
                crate::guard::check();
            }
            let mut pixel = Pixel::default();
            for b in breaks.windows(2) {
                let width = b[1] - b[0];
                let mid2 = 2 * (x as i64) * i64::from(q) + i64::from(b[0] + b[1]);
                let mut hit = None;
                // Sweep every declared plane, also checking observed
                // contradictions behind the selected target plane.
                for (j, &d) in p.disparities.iter().enumerate() {
                    let dl = 2 * i64::from(t) * i64::from(d);
                    let dr = 2 * i64::from(q - t) * i64::from(d);
                    let a = evidence(left, &l, w, y, mid2 + dl, i64::from(q), d);
                    let b = evidence(right, &r, w, y, mid2 - dr, i64::from(q), d);
                    let (l, r, unknown) = match (a, b) {
                        (Evidence::Present(_), Evidence::Absent)
                        | (Evidence::Absent, Evidence::Present(_)) => {
                            return Err(format!(
                                "stereo view actual presence/free-space contradiction at target ({x},{y}) plane disparity {d}"
                            ));
                        }
                        (Evidence::Present(a), Evidence::Present(b)) => {
                            for k in 0..3 {
                                let e = (f64::from(a[k]) - f64::from(b[k])).abs();
                                if !pair_within(a[k], b[k], p.max_pair_rgb_disagreement)? {
                                    return Err(format!(
                                        "stereo view actual dual visible radiance disagreement at target ({x},{y}) disparity {d} channel {k}: {e}"
                                    ));
                                }
                                m.max_actual_pair_rgb_disagreement =
                                    m.max_actual_pair_rgb_disagreement.max(e);
                            }
                            (Some(a), Some(b), false)
                        }
                        (Evidence::Present(a), Evidence::Unknown) => (Some(a), None, false),
                        (Evidence::Unknown, Evidence::Present(b)) => (None, Some(b), false),
                        (Evidence::Unknown, Evidence::Unknown) => (None, None, true),
                        _ => (None, None, false), // at least one measured absence, no presence
                    };
                    if hit.is_none() {
                        if unknown {
                            hit = Some(Hit::Unknown);
                        } else if l.is_some() || r.is_some() {
                            hit = Some(Hit::Surface {
                                index: j,
                                left: l,
                                right: r,
                            });
                        }
                    }
                }
                match hit.unwrap_or(Hit::Empty) {
                    Hit::Unknown => {
                        pixel.unknown += width;
                        m.unknown_units += u64::from(width);
                    }
                    Hit::Empty => {
                        pixel.empty += width;
                        m.empty_units += u64::from(width);
                    }
                    Hit::Surface { index, left, right } => {
                        match (left, right) {
                            (Some(a), Some(b)) => {
                                pixel.color(a, (q - t) * width)?;
                                pixel.color(b, t * width)?;
                                m.dual_surface_units += u64::from(width);
                            }
                            (Some(a), None) => {
                                pixel.color(a, q * width)?;
                                m.single_left_surface_units += u64::from(width);
                            }
                            (None, Some(b)) => {
                                pixel.color(b, q * width)?;
                                m.single_right_surface_units += u64::from(width);
                            }
                            _ => {
                                return Err(
                                    "stereo view accepted surface missing actual radiance witness"
                                        .into(),
                                );
                            }
                        }
                        pixel.surface += width;
                        pixel.planes[index] += width;
                        m.surface_units += u64::from(width);
                        m.plane_units[index] += u64::from(width);
                    }
                }
                m.target_intervals += 1;
            }
            let (rgba, exact) = pixel.finish(q)?;
            if exact {
                m.exact_constant_straight_pixels += 1;
            }
            if pixel.unknown == q {
                m.fully_unknown_pixels += 1;
            }
            if pixel.unknown == 0 {
                m.fully_known_pixels += 1;
            }
            let i = y * w + x;
            straight[4 * i..4 * i + 4].copy_from_slice(&rgba);
            raw[0][i] = ratio(q - pixel.unknown, q);
            raw[1][i] = ratio(pixel.empty, q);
            raw[2][i] = ratio(pixel.unknown, q);
            raw[3][i] = ratio(pixel.surface, q);
            for j in 0..p.disparities.len() {
                raw[4 + j][i] = ratio(pixel.planes[j], q);
            }
        }
    }
    m.total_units = n as u64 * u64::from(q);
    if m.empty_units + m.surface_units + m.unknown_units != m.total_units
        || m.single_left_surface_units + m.single_right_surface_units + m.dual_surface_units
            != m.surface_units
        || m.plane_units.iter().sum::<u64>() != m.surface_units
        || m.target_intervals != n as u64 * (breaks.len() - 1) as u64
    {
        return Err("stereo view total exact rational evidence accounting differs".into());
    }
    m.known_fraction = (m.total_units - m.unknown_units) as f64 / m.total_units as f64;
    if !known_fraction_meets(
        m.total_units - m.unknown_units,
        m.total_units,
        p.min_known_fraction,
    )? {
        return Err(format!(
            "stereo view actual known coverage {} below reviewed minimum {}; no unknown rays invented",
            m.known_fraction, p.min_known_fraction
        ));
    }
    Ok(ResultFrame {
        straight,
        raw,
        metrics: m,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn params() -> Params {
        Params {
            disparities: vec![3, 1],
            target_num: 1,
            target_den: 2,
            focal_px: 100.,
            baseline_m: 0.1,
            max_pair_rgb_disagreement: 0.,
            min_known_fraction: 0.,
        }
    }
    fn view<'a>(rgba: &'a [f32], labels: &'a [f32]) -> View<'a> {
        View { rgba, labels }
    }
    fn known_row(w: usize) -> (Vec<f32>, Vec<f32>) {
        let mut rgba = vec![];
        let mut labels = vec![];
        for x in 0..w {
            rgba.extend([x as f32 / 16., -0., 2., 1.]);
            labels.extend([1., 1., 1., 1.]);
        }
        (rgba, labels)
    }
    #[test]
    fn half_pixel_rational_visibility_and_signed_constant_rgb() {
        let w = 12;
        let (l, ll) = known_row(w);
        let (mut r, rl) = known_row(w);
        for x in 0..w {
            r[4 * x] = (x + 1) as f32 / 16.;
        }
        let o = synthesize(view(&l, &ll), view(&r, &rl), w, 1, &params(), MAX_WORK).unwrap();
        // Interior target x combines half of each adjacent known
        // source cell in the two physical cameras, not a screen crossfade.
        let i = 5;
        assert_eq!(o.raw[0][i], 1.);
        assert_eq!(o.raw[5][i], 1.);
        assert_eq!(o.raw[4][i], 0.);
        assert_eq!(o.straight[4 * i], 5.5 / 16.);
        assert_eq!(o.straight[4 * i + 1].to_bits(), (-0f32).to_bits());
        assert_eq!(o.straight[4 * i + 2], 2.);
        assert_eq!(o.straight[4 * i + 3], 1.);
    }
    #[test]
    fn unknown_nearer_blocks_known_farther_and_actual_contradiction_refuses() {
        let w = 12;
        let (l, mut ll) = known_row(w);
        let (mut r, mut rl) = known_row(w);
        for x in 0..w {
            r[4 * x] = (x + 1) as f32 / 16.;
        }
        // At x=5, near plane samples x_L=6..7, x_R=3..4.
        // Both reviewed unknown there, but the far plane has actual
        // present neighbors. Refuse to infer absence of nearer object.
        for x in [6, 7] {
            ll[4 * x..4 * x + 4].fill(0.);
        }
        for x in [3, 4] {
            rl[4 * x..4 * x + 4].fill(0.);
        }
        let o = synthesize(view(&l, &ll), view(&r, &rl), w, 1, &params(), MAX_WORK).unwrap();
        assert_eq!(o.raw[2][5], 1.);
        assert_eq!(&o.straight[20..24], &[0.; 4]);
        let (l, mut ll) = known_row(w);
        let (mut r, rl) = known_row(w);
        for x in 0..w {
            r[4 * x] = (x + 1) as f32 / 16.;
        }
        ll[4 * 7..4 * 7 + 4].copy_from_slice(&[3., 3., 3., 1.]);
        assert!(
            synthesize(view(&l, &ll), view(&r, &rl), w, 1, &params(), MAX_WORK)
                .err()
                .unwrap()
                .contains("contradiction")
        );
    }
    #[test]
    fn exact_thresholds_do_not_accept_rounded_up_coverage_or_subnormal_difference() {
        assert!(pair_within(0.03125, 0., 0.03125).unwrap());
        assert!(!pair_within(0.03125, -f32::from_bits(1), 0.03125).unwrap());
        assert!(!pair_within(-0.03125, f32::from_bits(1), 0.03125).unwrap());
        assert_eq!(1f64 / 10., 0.1);
        assert!(!known_fraction_meets(1, 10, 0.1).unwrap());
        assert!(known_fraction_meets(1, 10, f64::from_bits(0.1f64.to_bits() - 1)).unwrap());
        assert!(known_fraction_meets(1, 8, 0.125).unwrap());
        assert!(known_fraction_meets(0, 10, 0.).unwrap());
        assert!(!known_fraction_meets(0, 10, f64::from_bits(1)).unwrap());
    }
    #[test]
    fn exact_rounding_retains_small_signed_term_after_hdr_cancellation() {
        let p = 13;
        let mut e = Expansion::default();
        e.add(64. * f64::from(p)).unwrap();
        e.add(f64::from(f32::from_bits(1)) * f64::from(p)).unwrap();
        e.add(-64. * f64::from(p)).unwrap();
        assert_eq!(round(&e, p).unwrap().to_bits(), 1);
        let mut e = Expansion::default();
        e.add(f64::from(1f32)).unwrap();
        e.add(f64::from(next_up(1.))).unwrap();
        assert_eq!(round(&e, 2).unwrap().to_bits(), 1f32.to_bits()); // nearest even
    }
}
