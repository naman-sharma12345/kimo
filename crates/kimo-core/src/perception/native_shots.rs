//! Deterministic native-frame scene evidence. Global translation, short
//! exposure returns and convex cross-dissolve models are limited visual
//! explanations, not semantic scene recognition or calibrated confidence.
#[derive(Clone)]
pub(crate) struct Image {
    pub w: usize,
    pub h: usize,
    rgb: Vec<u8>,
    luma: Vec<u8>,
    edge: Vec<u8>,
    hist: [u32; 64],
    pub mean_y: f64,
    pub std_y: f64,
}
impl Image {
    pub fn new(w: usize, h: usize, rgb: Vec<u8>) -> Result<Self, String> {
        let n = w.checked_mul(h).ok_or("analysis dimensions overflow")?;
        if w < 4 || h < 4 || rgb.len() != n.checked_mul(3).ok_or("analysis frame overflow")? {
            return Err("incomplete RGB analysis picture".into());
        }
        let mut luma = Vec::with_capacity(n);
        let mut hist = [0u32; 64];
        let mut sum = 0u64;
        let mut sum2 = 0u64;
        for p in rgb.chunks_exact(3) {
            let y = ((54u32 * p[0] as u32 + 183u32 * p[1] as u32 + 19u32 * p[2] as u32 + 128) >> 8)
                as u8;
            luma.push(y);
            sum += y as u64;
            sum2 += y as u64 * y as u64;
            let k = (p[0] as usize / 64) * 16 + (p[1] as usize / 64) * 4 + p[2] as usize / 64;
            hist[k] += 1;
        }
        let mut edge = vec![0; n];
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                edge[i] = (u16::from(luma[i - 1].abs_diff(luma[i + 1]))
                    + u16::from(luma[i - w].abs_diff(luma[i + w])))
                .min(255) as u8;
            }
        }
        Ok(Self {
            w,
            h,
            rgb,
            luma,
            edge,
            hist,
            mean_y: sum as f64 / (n as f64 * 255.),
            std_y: ((sum2 as f64 / n as f64) - (sum as f64 / n as f64).powi(2))
                .max(0.)
                .sqrt()
                / 255.,
        })
    }
    /// A compact box-average picture retains enough spatial structure for
    /// non-adjacent return/dissolve evidence while full-size analysis frames
    /// are streamed two at a time.
    pub fn compact(&self, side: usize) -> Result<Self, String> {
        let (w, h) = compact_dimensions(self.w, self.h, side);
        if (w, h) == (self.w, self.h) {
            return Ok(self.clone());
        }
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            let y0 = y * self.h / h;
            let y1 = ((y + 1) * self.h / h).max(y0 + 1);
            for x in 0..w {
                let x0 = x * self.w / w;
                let x1 = ((x + 1) * self.w / w).max(x0 + 1);
                let mut s = [0u64; 3];
                let n = ((x1 - x0) * (y1 - y0)) as u64;
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let k = (sy * self.w + sx) * 3;
                        for c in 0..3 {
                            s[c] += self.rgb[k + c] as u64;
                        }
                    }
                }
                for v in s {
                    rgb.push(((v + n / 2) / n) as u8);
                }
            }
        }
        Self::new(w, h, rgb)
    }
}
pub(crate) fn compact_dimensions(w: usize, h: usize, side: usize) -> (usize, usize) {
    let m = w.max(h);
    if m <= side {
        (w, h)
    } else {
        ((w * side / m).max(4), (h * side / m).max(4))
    }
}
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Score {
    pub raw: f64,
    pub compensated: f64,
    pub color: f64,
    pub edge: f64,
    pub histogram: f64,
    pub luma_delta: f64,
    pub shift_x: i32,
    pub shift_y: i32,
    pub structure_correlation: Option<f64>,
}
#[derive(Clone, Copy)]
struct Cost {
    score: f64,
    color: f64,
    edge: f64,
    corr: Option<f64>,
}
/// Compare exactly the same central support for every translation candidate.
/// Otherwise an unrelated image could win simply by dropping difficult
/// border pixels. RGB residual and edge contrast remain real photometric
/// changes; brightness normalization is evidence for flashes, not used to
/// hide exposure shifts in the cut score.
fn cost(a: &Image, b: &Image, dx: i32, dy: i32, margin: usize, stride: usize) -> Cost {
    let mut rgb = 0u64;
    let mut edge = 0u64;
    let mut n = 0u64;
    let (mut sa, mut sb, mut aa, mut bb, mut ab) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for y in (margin..a.h - margin).step_by(stride) {
        for x in (margin..a.w - margin).step_by(stride) {
            let i = y * a.w + x;
            let j = ((y as i32 + dy) as usize) * b.w + (x as i32 + dx) as usize;
            let off = i * 3;
            let other = j * 3;
            for c in 0..3 {
                rgb += a.rgb[off + c].abs_diff(b.rgb[other + c]) as u64;
            }
            edge += a.edge[i].abs_diff(b.edge[j]) as u64;
            let p = a.luma[i] as u64;
            let q = b.luma[j] as u64;
            sa += p;
            sb += q;
            aa += p * p;
            bb += q * q;
            ab += p * q;
            n += 1;
        }
    }
    let nf = n as f64;
    let rgb = rgb as f64 / (nf * 3. * 255.);
    let edge = edge as f64 / (nf * 255.);
    let va = (aa as f64 - sa as f64 * sa as f64 / nf).max(0.);
    let vb = (bb as f64 - sb as f64 * sb as f64 / nf).max(0.);
    let corr = if va / nf >= 4. && vb / nf >= 4. {
        Some(((ab as f64 - sa as f64 * sb as f64 / nf) / (va * vb).sqrt()).clamp(-1., 1.))
    } else {
        None
    };
    Cost {
        score: rgb.max(0.70 * edge),
        color: rgb,
        edge,
        corr,
    }
}
fn hist(a: &Image, b: &Image) -> f64 {
    let n = a.w * a.h;
    a.hist
        .iter()
        .zip(b.hist)
        .map(|(a, b)| a.abs_diff(b) as u64)
        .sum::<u64>() as f64
        / (2. * n as f64)
}
fn radius_for(a: &Image, wanted: i32) -> i32 {
    wanted
        .min(((a.w.min(a.h).saturating_sub(8)) / 2) as i32)
        .max(0)
}
/// Bounded coarse/fine search on fixed thumbnail pixels. A cheap
/// near-identical path avoids searching static frames. The deterministic
/// displacement penalty prevents a repetitive pattern choosing a useless
/// large shift; report the real (unpenalized) residual.
pub(crate) fn compare(a: &Image, b: &Image, radius: i32) -> Score {
    debug_assert_eq!((a.w, a.h), (b.w, b.h));
    let r = radius_for(a, radius);
    let margin = r as usize + 1;
    let stride = if a.w.max(a.h) > 48 { 3 } else { 1 };
    let raw = cost(a, b, 0, 0, margin, stride);
    let mut best = (0, 0, raw);
    let penalized = |x: i32, y: i32, c: Cost| c.score + 0.00045 * (x.abs() + y.abs()) as f64;
    if raw.score > 0.025 && r > 0 {
        // Compare coarse candidates on their own common grid, retaining the
        // winning cost so every trial is evaluated just once.
        best = (0, 0, cost(a, b, 0, 0, margin, stride + 1));
        for y in (-r..=r).step_by(2) {
            for x in (-r..=r).step_by(2) {
                let c = cost(a, b, x, y, margin, stride + 1);
                if penalized(x, y, c) < penalized(best.0, best.1, best.2) {
                    best = (x, y, c);
                }
            }
        }
        let (cx, cy) = (best.0, best.1);
        best = (cx, cy, cost(a, b, cx, cy, margin, stride));
        for y in (cy - 1).max(-r)..=(cy + 1).min(r) {
            for x in (cx - 1).max(-r)..=(cx + 1).min(r) {
                let c = cost(a, b, x, y, margin, stride);
                if penalized(x, y, c) < penalized(best.0, best.1, best.2) {
                    best = (x, y, c);
                }
            }
        }
        if penalized(best.0, best.1, best.2) > raw.score {
            best = (0, 0, raw);
        }
    }
    Score {
        raw: raw.score,
        compensated: best.2.score,
        color: best.2.color,
        edge: best.2.edge,
        histogram: hist(a, b),
        luma_delta: b.mean_y - a.mean_y,
        shift_x: best.0,
        shift_y: best.1,
        structure_correlation: best.2.corr,
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Event {
    pub kind: &'static str,
    pub first: usize,
    pub out: Option<usize>,
    pub peak: f64,
    pub return_error: Option<f64>,
    pub blend_error: Option<f64>,
    pub dip: Option<usize>,
}
#[derive(Clone, Copy)]
pub(crate) struct Options {
    pub threshold: f64,
    pub max_flash_s: f64,
    pub max_gradual_s: f64,
}
fn endpoint_rgb(a: &Image, b: &Image) -> f64 {
    a.rgb
        .iter()
        .zip(&b.rgb)
        .map(|(a, b)| a.abs_diff(*b) as u64)
        .sum::<u64>() as f64
        / (a.rgb.len() as f64 * 255.)
}
// A dissolve hypothesis must explain actual intermediate spatial color
// samples as a smoothly increasing convex combination of the two endpoint
// pictures. A sustained pan or unrelated succession of cuts does not get
// called a dissolve merely because mean luma happens to drift.
fn blend(frames: &[Image], a: usize, b: usize, threshold: f64) -> Option<f64> {
    if b < a + 3 {
        return None;
    }
    let x = &frames[a].rgb;
    let y = &frames[b].rgb;
    let dist = endpoint_rgb(&frames[a], &frames[b]);
    if dist < threshold * 0.78 {
        return None;
    }
    let denom = x
        .iter()
        .zip(y)
        .map(|(u, v)| {
            let d = *v as f64 - *u as f64;
            d * d
        })
        .sum::<f64>();
    if denom <= 1. {
        return None;
    }
    let mut prev = 0.;
    let mut peak = 0f64;
    for f in &frames[a + 1..b] {
        let draw = &f.rgb;
        let alpha = draw
            .iter()
            .zip(x)
            .zip(y)
            .map(|((z, u), v)| (*z as f64 - *u as f64) * (*v as f64 - *u as f64))
            .sum::<f64>()
            / denom;
        if alpha < -0.05 || alpha > 1.05 || alpha < prev - 0.035 || alpha - prev > 0.60 {
            return None;
        }
        let t = alpha.clamp(0., 1.);
        let err = draw
            .iter()
            .zip(x)
            .zip(y)
            .map(|((z, u), v)| (*z as f64 - (*u as f64 + (*v as f64 - *u as f64) * t)).abs())
            .sum::<f64>()
            / (255. * x.len() as f64);
        if err > 0.028 + 0.14 * dist {
            return None;
        }
        peak = peak.max(err);
        prev = t;
    }
    if 1. - prev > 0.60 {
        return None;
    }
    Some(peak)
}
fn peak(scores: &[Score], lo: usize, hi: usize) -> f64 {
    scores[lo..=hi]
        .iter()
        .map(|v| v.compensated)
        .fold(0., f64::max)
}
fn elapsed(pts: &[i64], a: usize, b: usize, tick_seconds: f64) -> f64 {
    (pts[b] - pts[a]) as f64 * tick_seconds
}
fn baseline(scores: &[Score], used: &[bool], i: usize) -> f64 {
    let lo = i.saturating_sub(4).max(1);
    let hi = (i + 5).min(scores.len());
    let mut s: Vec<_> = (lo..hi)
        .filter(|&j| i != j && !used[j])
        .map(|j| scores[j].compensated)
        .collect();
    if s.is_empty() {
        return 0.;
    }
    s.sort_by(f64::total_cmp);
    s[s.len() / 2]
}
pub(crate) fn classify(
    compact: &[Image],
    scores: &[Score],
    pts: &[i64],
    tick_seconds: f64,
    opts: Options,
) -> Vec<Event> {
    let n = scores.len();
    debug_assert_eq!(n, compact.len());
    debug_assert_eq!(n, pts.len());
    let mut used = vec![false; n];
    let mut events = vec![];
    // First remove a bright short excursion whose *scene structure* really
    // returns, not simply an unrelated picture with the same histogram.
    let mut i = 1;
    while i < n {
        crate::guard::check();
        if scores[i].compensated >= opts.threshold * 0.75 || scores[i].luma_delta.abs() >= 0.10 {
            let flash = &compact[i];
            // A short different shot can return to the prior scene too.
            // Only use a flash label with actual photometric evidence
            // (structure retained under color/exposure change, or a nearly
            // uniform extreme exposure). A brighter unrelated picture
            // remains eligible for hard cuts.
            let extreme = (flash.mean_y > 0.88 || flash.mean_y < 0.07) && flash.std_y < 0.055;
            let retained = scores[i].structure_correlation.is_some_and(|r| r >= 0.78)
                && (scores[i].luma_delta.abs() >= 0.11 || scores[i].color >= 0.15);
            if !extreme && !retained {
                i += 1;
                continue;
            }
            let mut returned = None;
            for j in i + 1..=(i + 12).min(n - 1) {
                if elapsed(pts, i, j, tick_seconds) > opts.max_flash_s {
                    break;
                }
                let excursion = compact[i..j]
                    .iter()
                    .map(|f| (f.mean_y - compact[i - 1].mean_y).abs())
                    .fold(0., f64::max);
                if excursion < 0.12 && !retained {
                    continue;
                }
                let r = compare(&compact[i - 1], &compact[j], 3);
                if r.compensated < 0.065
                    && (compact[j].mean_y - compact[i - 1].mean_y).abs() < 0.065
                {
                    returned = Some((j, r.compensated));
                    break;
                }
            }
            if let Some((j, error)) = returned {
                events.push(Event {
                    kind: "flash",
                    first: i,
                    out: Some(j),
                    peak: peak(scores, i, j),
                    return_error: Some(error),
                    blend_error: None,
                    dip: None,
                });
                used[i..=j].fill(true);
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    // Moderate sustained compensated changes are only a transition if their
    // spatial endpoints explain the actual intermediate RGB pictures.
    let eligible = |i: usize, used: &[bool]| {
        !used[i] && scores[i].compensated >= 0.006 && scores[i].compensated < opts.threshold
    };
    let mut i = 1;
    while i < n {
        crate::guard::check();
        if !eligible(i, &used) {
            i += 1;
            continue;
        }
        let lo = i;
        let mut j = i + 1;
        while j < n && eligible(j, &used) {
            j += 1;
        }
        let b = j - 1;
        // Do not perform unbounded endpoint searches inside long motion;
        // typical scene transitions here must fit the explicit interval.
        if b >= lo + 2
            && b - lo < 120
            && elapsed(pts, lo - 1, b, tick_seconds) <= opts.max_gradual_s
        {
            let black = |f: &Image| f.mean_y < 0.065;
            let mut model = blend(compact, lo - 1, b, opts.threshold).map(|err| {
                let kind = if black(&compact[lo - 1]) && !black(&compact[b]) {
                    "fade_in"
                } else if !black(&compact[lo - 1]) && black(&compact[b]) {
                    "fade_out"
                } else {
                    "dissolve"
                };
                (kind, err, None)
            });
            if model.is_none() && b >= lo + 5 && !black(&compact[lo - 1]) && !black(&compact[b]) {
                // A dip without a stationary black hold is one continuous
                // run. Require separate verified endpoint blend models on
                // both sides of its darkest actual native picture.
                let m = (lo + 2..=b - 3)
                    .min_by(|&a, &b| compact[a].mean_y.total_cmp(&compact[b].mean_y));
                if let Some(m) = m.filter(|&m| black(&compact[m])) {
                    if let (Some(a), Some(b)) = (
                        blend(compact, lo - 1, m, opts.threshold),
                        blend(compact, m, b, opts.threshold),
                    ) {
                        model = Some(("dip_to_black", a.max(b), Some(m)));
                    }
                }
            }
            if let Some((kind, err, dip)) = model {
                events.push(Event {
                    kind,
                    first: lo,
                    out: Some(b),
                    peak: peak(scores, lo, b),
                    return_error: None,
                    blend_error: Some(err),
                    dip,
                });
                used[lo..=b].fill(true);
            }
        }
        i = j;
    }
    for i in 1..n {
        crate::guard::check();
        if used[i] {
            continue;
        }
        let s = scores[i].compensated;
        let base = baseline(scores, &used, i);
        if s >= opts.threshold && (s >= base * 2.2 + 0.035 || s >= opts.threshold + 0.15) {
            events.push(Event {
                kind: "hard_cut",
                first: i,
                out: None,
                peak: s,
                return_error: None,
                blend_error: None,
                dip: None,
            });
        }
    }
    events.sort_by_key(|e| e.first);
    events
}
