//! Strict, separate visibility KLT. The legacy unmasked detector/tracker
//! is deliberately not called or modified. No hidden sample can influence
//! a visible pyramid cell, corner score, or accepted LK iteration.
use crate::{guard, resource_limits};
use std::collections::BTreeMap;
type Pt = (f64, f64);
type Fpt = (f32, f32);
const MAX_PIXELS: usize = 8_388_608;
const MAX_DETECT_WORK: u64 = 240_000_000;
pub(super) const MAX_LK_WORK: u64 = 700_000_000;

struct Level {
    w: usize,
    h: usize,
    gray: Vec<f32>,
    visible: Vec<u8>,
    // Summed area of *invisible* pixels; padded zero top/left.
    miss: Vec<u32>,
}
impl Level {
    fn new(mut gray: Vec<f32>, visible: Vec<u8>, w: usize, h: usize) -> Result<Self, String> {
        let n = w
            .checked_mul(h)
            .ok_or("masked tracking level size overflow")?;
        if w < 2 || h < 2 || n > MAX_PIXELS || gray.len() != n || visible.len() != n {
            return Err("masked tracking level geometry mismatch".into());
        }
        for (i, (v, m)) in gray.iter_mut().zip(&visible).enumerate() {
            if i % 65536 == 0 {
                guard::check();
            }
            match *m {
                0 => *v = 0., // zero before gradients, resampling, thresholds
                1 if v.is_finite() && (0. ..=255.).contains(v) => (),
                _ => return Err(
                    "masked tracking needs binary visibility and finite visible gray in [0,255]"
                        .into(),
                ),
            }
        }
        let bytes = (w + 1)
            .checked_mul(h + 1)
            .and_then(|n| n.checked_mul(4))
            .ok_or("masked tracking integral overflow")?;
        resource_limits::reserve(bytes)?;
        let stride = w + 1;
        let mut miss = vec![0u32; stride * (h + 1)];
        for y in 0..h {
            guard::check();
            let mut row = 0u32;
            for x in 0..w {
                row += u32::from(visible[y * w + x] == 0);
                miss[(y + 1) * stride + x + 1] = miss[y * stride + x + 1] + row;
            }
        }
        Ok(Self {
            w,
            h,
            gray,
            visible,
            miss,
        })
    }
    fn full(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> bool {
        if x0 > x1 || y0 > y1 || x1 >= self.w || y1 >= self.h {
            return false;
        }
        let s = self.w + 1;
        let a = self.miss[(y1 + 1) * s + x1 + 1] as i64;
        let b = self.miss[y0 * s + x1 + 1] as i64;
        let c = self.miss[(y1 + 1) * s + x0] as i64;
        let d = self.miss[y0 * s + x0] as i64;
        a - b - c + d == 0
    }
    /// Bounding support of every sample pt+offset+g, every +/-1 template
    /// gradient tap, and all 2x2 bilinear neighborhoods. Use operation order
    /// of the sampler, including f32 rounding. Conservative square support
    /// can reject some unused corner taps but never admits a hidden one.
    fn support(&self, pt: Fpt, g: Fpt, win: i32, gradient: bool) -> bool {
        let r = win as f32;
        let e = if gradient { 1. } else { 0. };
        let x0 = (pt.0 - r + g.0 - e).floor();
        let x1 = (pt.0 + r + g.0 + e).floor() + 1.;
        let y0 = (pt.1 - r + g.1 - e).floor();
        let y1 = (pt.1 + r + g.1 + e).floor() + 1.;
        [x0, x1, y0, y1].iter().all(|x| x.is_finite())
            && x0 >= 0.
            && y0 >= 0.
            && x1 < self.w as f32
            && y1 < self.h as f32
            && self.full(x0 as usize, y0 as usize, x1 as usize, y1 as usize)
    }
    fn bil(&self, x: f32, y: f32) -> f32 {
        // The complete patch/support is checked before any sample. Unlike
        // the legacy sampler, there is no boundary clamp or implied fill.
        let (x0, y0) = (x as usize, y as usize);
        let (ax, ay) = (x - x0 as f32, y - y0 as f32);
        let i = y0 * self.w + x0;
        self.gray[i] * (1. - ax) * (1. - ay)
            + self.gray[i + 1] * ax * (1. - ay)
            + self.gray[i + self.w] * (1. - ax) * ay
            + self.gray[i + self.w + 1] * ax * ay
    }
}
pub(super) struct Pyramid {
    levels: Vec<Level>,
}
impl Pyramid {
    pub(super) fn new(
        gray: Vec<f32>,
        visible: Vec<u8>,
        w: usize,
        h: usize,
        n: usize,
    ) -> Result<Self, String> {
        if !(1..=5).contains(&n) || w < 16 || h < 16 {
            return Err("masked tracking needs at least 16x16 and 1..5 pyramid levels".into());
        }
        let mut levels = vec![Level::new(gray, visible, w, h)?];
        for _ in 1..n {
            let l = levels.last().unwrap();
            if l.w < 32 || l.h < 32 {
                break;
            }
            let (nw, nh) = (l.w / 2, l.h / 2);
            resource_limits::reserve(
                nw.checked_mul(nh)
                    .and_then(|n| n.checked_mul(5))
                    .ok_or("masked pyramid allocation overflow")?,
            )?;
            let mut g = vec![0.; nw * nh];
            let mut m = vec![0; nw * nh];
            for y in 0..nh {
                guard::check();
                for x in 0..nw {
                    let i = 2 * y * l.w + 2 * x;
                    let j = y * nw + x;
                    // Exact AND: any hidden native sample invalidates the
                    // whole downsampled cell (at every reduction level).
                    if l.visible[i] == 1
                        && l.visible[i + 1] == 1
                        && l.visible[i + l.w] == 1
                        && l.visible[i + l.w + 1] == 1
                    {
                        m[j] = 1;
                        g[j] = (l.gray[i] + l.gray[i + 1] + l.gray[i + l.w] + l.gray[i + l.w + 1])
                            * 0.25;
                    }
                }
            }
            levels.push(Level::new(g, m, nw, nh)?);
        }
        Ok(Self { levels })
    }
    fn supports_template(&self, p: Pt, win: i32) -> bool {
        self.levels.iter().enumerate().all(|(i, l)| {
            let s = (1u32 << i) as f32;
            l.support((p.0 as f32 / s, p.1 as f32 / s), (0., 0.), win, true)
        })
    }
    pub(super) fn visible_counts(&self) -> Vec<usize> {
        self.levels
            .iter()
            .map(|l| l.visible.iter().filter(|v| **v == 1).count())
            .collect()
    }
}
fn inside(q: &[Pt; 4], p: Pt) -> bool {
    (0..4).all(|i| {
        let a = q[i];
        let b = q[(i + 1) % 4];
        (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) >= 0.
    })
}
pub(super) fn detect(
    p: &Pyramid,
    q: &[Pt; 4],
    max: usize,
    min_dist: f32,
    win: i32,
) -> Result<Vec<Pt>, String> {
    let l = &p.levels[0];
    let (w, h) = (l.w, l.h);
    if !(8..=400).contains(&max)
        || !min_dist.is_finite()
        || min_dist < 2.
        || !(3..=15).contains(&win)
    {
        return Err("masked corner detector profile invalid".into());
    }
    resource_limits::reserve(w * h * 4)?;
    let mut score = vec![0f32; w * h];
    let mut peak = 0f32;
    let mut work = MAX_DETECT_WORK;
    let a = q.iter().map(|p| p.0.floor() as usize).min().unwrap().max(5);
    let b = q
        .iter()
        .map(|p| p.0.ceil() as usize)
        .max()
        .unwrap()
        .min(w - 6);
    let c = q.iter().map(|p| p.1.floor() as usize).min().unwrap().max(5);
    let d = q
        .iter()
        .map(|p| p.1.ceil() as usize)
        .max()
        .unwrap()
        .min(h - 6);
    for y in c..=d {
        guard::check();
        for x in a..=b {
            let pt = (x as f64, y as f64);
            if !inside(q, pt)
                || !l.full(x - 4, y - 4, x + 4, y + 4)
                || !p.supports_template(pt, win)
            {
                continue;
            }
            work = work
                .checked_sub(49)
                .ok_or("masked corner detection work exceeded; reduce ROI or canvas")?;
            // All 7x7 gradient centers and all their +/-1 samples are visible.
            let (mut xx, mut xy, mut yy) = (0f32, 0f32, 0f32);
            for j in y - 3..=y + 3 {
                for i in x - 3..=x + 3 {
                    let k = j * w + i;
                    let gx = (l.gray[k + 1] - l.gray[k - 1]) * 0.5;
                    let gy = (l.gray[k + w] - l.gray[k - w]) * 0.5;
                    xx += gx * gx;
                    xy += gx * gy;
                    yy += gy * gy;
                }
            }
            let tr = xx + yy;
            let det = xx * yy - xy * xy;
            let s = tr * 0.5 - (tr * tr * 0.25 - det).max(0.).sqrt();
            score[y * w + x] = s;
            peak = peak.max(s);
        }
    }
    let mut cand = Vec::<(f32, usize, usize)>::new();
    for y in c..=d {
        guard::check();
        for x in a..=b {
            let i = y * w + x;
            let v = score[i];
            if v > peak * 0.01
                && v >= score[i - 1]
                && v >= score[i + 1]
                && v >= score[i - w]
                && v >= score[i + w]
            {
                if cand.len() >= 1_048_576 {
                    return Err("masked detector candidate budget exceeded".into());
                }
                if cand.len() == cand.capacity() {
                    let step = cand.capacity().max(64).min(1_048_576 - cand.len());
                    resource_limits::reserve(step * std::mem::size_of::<(f32, usize, usize)>())?;
                    cand.try_reserve_exact(step).map_err(|e| e.to_string())?;
                }
                cand.push((v, x, y));
            }
        }
    }
    cand.sort_unstable_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.1.cmp(&b.1))
    });
    let mut grid = BTreeMap::<(i32, i32), Vec<(f32, f32)>>::new();
    let mut out = Vec::new();
    for (_, x, y) in cand {
        if out.len() == max {
            break;
        }
        let (x, y) = (x as f32, y as f32);
        let (gx, gy) = ((x / min_dist) as i32, (y / min_dist) as i32);
        let mut ok = true;
        for yy in gy - 1..=gy + 1 {
            for xx in gx - 1..=gx + 1 {
                if grid.get(&(xx, yy)).is_some_and(|g| {
                    g.iter()
                        .any(|&(u, v)| (u - x).powi(2) + (v - y).powi(2) < min_dist * min_dist)
                }) {
                    ok = false
                }
            }
        }
        if ok {
            out.push((x as f64, y as f64));
            grid.entry((gx, gy)).or_default().push((x, y));
        }
    }
    Ok(out)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Loss {
    TemplateSupport,
    SearchSupport,
    Singular,
    Motion,
    Photometric,
    RoundTrip,
    BackwardTemplateSupport,
    BackwardSearchSupport,
    BackwardSingular,
    BackwardMotion,
    BackwardPhotometric,
}
impl Loss {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::TemplateSupport => "template_visibility_or_border",
            Self::SearchSupport => "search_visibility_or_border",
            Self::Singular => "singular_texture",
            Self::Motion => "motion_or_nonfinite",
            Self::Photometric => "photometric_disagreement",
            Self::RoundTrip => "forward_backward_disagreement",
            Self::BackwardTemplateSupport => "backward_template_visibility_or_border",
            Self::BackwardSearchSupport => "backward_search_visibility_or_border",
            Self::BackwardSingular => "backward_singular_texture",
            Self::BackwardMotion => "backward_motion_or_nonfinite",
            Self::BackwardPhotometric => "backward_photometric_disagreement",
        }
    }
    fn backward(self) -> Self {
        match self {
            Self::TemplateSupport => Self::BackwardTemplateSupport,
            Self::SearchSupport => Self::BackwardSearchSupport,
            Self::Singular => Self::BackwardSingular,
            Self::Motion => Self::BackwardMotion,
            Self::Photometric => Self::BackwardPhotometric,
            x => x,
        }
    }
}
fn spend(work: &mut u64, n: u64) -> Result<(), String> {
    *work = work.checked_sub(n).ok_or(
        "masked tracking LK work budget exceeded; reduce duration, features, window or levels",
    )?;
    guard::check();
    Ok(())
}
fn level(
    a: &Level,
    b: &Level,
    pt: Fpt,
    mut g: Fpt,
    win: i32,
    work: &mut u64,
) -> Result<Result<(Fpt, f32), Loss>, String> {
    if !a.support(pt, (0., 0.), win, true) {
        return Ok(Err(Loss::TemplateSupport));
    }
    let count = ((2 * win + 1) * (2 * win + 1)) as usize;
    spend(work, (count * 5) as u64)?;
    let mut tx = Vec::with_capacity(count);
    let mut gx = Vec::with_capacity(count);
    let mut gy = Vec::with_capacity(count);
    let (mut hxx, mut hxy, mut hyy) = (0f32, 0f32, 0f32);
    for dy in -win..=win {
        for dx in -win..=win {
            let (x, y) = (pt.0 + dx as f32, pt.1 + dy as f32);
            let t = a.bil(x, y);
            let u = (a.bil(x + 1., y) - a.bil(x - 1., y)) * 0.5;
            let v = (a.bil(x, y + 1.) - a.bil(x, y - 1.)) * 0.5;
            tx.push(t);
            gx.push(u);
            gy.push(v);
            hxx += u * u;
            hxy += u * v;
            hyy += v * v;
        }
    }
    let det = hxx * hyy - hxy * hxy;
    if !det.is_finite() || det < 1e-3 * count as f32 {
        return Ok(Err(Loss::Singular));
    }
    for _ in 0..12 {
        if !b.support(pt, g, win, false) {
            return Ok(Err(Loss::SearchSupport));
        }
        spend(work, count as u64)?;
        let (mut ex, mut ey) = (0f32, 0f32);
        let mut i = 0;
        for dy in -win..=win {
            for dx in -win..=win {
                let d = b.bil(pt.0 + dx as f32 + g.0, pt.1 + dy as f32 + g.1) - tx[i];
                ex += d * gx[i];
                ey += d * gy[i];
                i += 1;
            }
        }
        let sx = -(hyy * ex - hxy * ey) / det;
        let sy = -(-hxy * ex + hxx * ey) / det;
        g.0 += sx;
        g.1 += sy;
        if !g.0.is_finite() || !g.1.is_finite() || g.0.abs() > 60. || g.1.abs() > 60. {
            return Ok(Err(Loss::Motion));
        }
        if sx * sx + sy * sy < 1e-4 {
            break;
        }
    }
    // Recheck the actual returned displacement (not just the previous
    // iteration). The reverse and next-frame template needs gradients.
    if !b.support(pt, g, win, true) {
        return Ok(Err(Loss::SearchSupport));
    }
    spend(work, count as u64)?;
    let mut err = 0.;
    let mut i = 0;
    for dy in -win..=win {
        for dx in -win..=win {
            err += (b.bil(pt.0 + dx as f32 + g.0, pt.1 + dy as f32 + g.1) - tx[i]).abs();
            i += 1;
        }
    }
    Ok(Ok((g, err / count as f32)))
}
fn one_way(
    a: &Pyramid,
    b: &Pyramid,
    p: Pt,
    win: i32,
    work: &mut u64,
) -> Result<Result<Pt, Loss>, String> {
    let n = a.levels.len();
    if n == 0 || n != b.levels.len() {
        return Err("masked tracking pyramid topology changed".into());
    }
    let mut g = (0., 0.);
    let mut error = 0.;
    for i in (0..n).rev() {
        let s = (1u32 << i) as f32;
        let prev = &a.levels[i];
        let cur = &b.levels[i];
        if prev.w != cur.w || prev.h != cur.h {
            return Err("masked tracking raster changed".into());
        }
        let (r, e) = match level(prev, cur, (p.0 as f32 / s, p.1 as f32 / s), g, win, work)? {
            Ok(v) => v,
            Err(loss) => return Ok(Err(loss)),
        };
        g = if i > 0 { (r.0 * 2., r.1 * 2.) } else { r };
        error = e;
    }
    if !error.is_finite() || error > 18. {
        return Ok(Err(Loss::Photometric));
    }
    let q = (p.0 + g.0 as f64, p.1 + g.1 as f64);
    if !b.supports_template(q, win) {
        return Ok(Err(Loss::SearchSupport));
    }
    Ok(Ok(q))
}
pub(super) fn track(
    a: &Pyramid,
    b: &Pyramid,
    p: Pt,
    win: i32,
    fb: f64,
    work: &mut u64,
) -> Result<Result<Pt, Loss>, String> {
    let q = match one_way(a, b, p, win, work)? {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let back = match one_way(b, a, q, win, work)? {
        Ok(v) => v,
        Err(e) => return Ok(Err(e.backward())),
    };
    if (back.0 - p.0).hypot(back.1 - p.1) >= fb {
        return Ok(Err(Loss::RoundTrip));
    }
    Ok(Ok(q))
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 256;
    const H: usize = 192;
    fn texture() -> Vec<f32> {
        let mut seed = 0x135791u64;
        let n: Vec<f32> = (0..W * H)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed & 255) as f32
            })
            .collect();
        let mut t = vec![0.; W * H];
        for y in 1..H - 1 {
            for x in 1..W - 1 {
                let mut s = 0.;
                for yy in y - 1..=y + 1 {
                    for xx in x - 1..=x + 1 {
                        s += n[yy * W + xx];
                    }
                }
                t[y * W + x] = (3. * s / 9. - 256.).clamp(0., 255.);
            }
        }
        t
    }
    fn make(frame: usize, variant: bool) -> Pyramid {
        let t = texture();
        let mut g = vec![0.; W * H];
        let mut m = vec![1u8; W * H];
        let dx = 2 * frame;
        let dy = frame;
        for y in 0..H {
            for x in 0..W {
                let i = y * W + x;
                let hidden = x < dx
                    || y < dy
                    || if frame == 1 {
                        (80..138).contains(&x) && (55..111).contains(&y)
                    } else {
                        (109..127).contains(&x) && (78..92).contains(&y)
                    };
                if hidden {
                    m[i] = 0;
                    g[i] = if variant { f32::NAN } else { (i % 256) as f32 };
                } else {
                    g[i] = t[(y - dy) * W + x - dx];
                }
            }
        }
        Pyramid::new(g, m, W, H, 2).unwrap()
    }
    #[test]
    fn hidden_content_variants_have_identical_detector_pyramids_tracks_and_permanent_losses() {
        let q = [
            (20., 20.),
            ((W - 20) as f64, 20.),
            ((W - 20) as f64, (H - 20) as f64),
            (20., (H - 20) as f64),
        ];
        let mut a = make(0, false);
        let mut b = make(0, true);
        let pa = detect(&a, &q, 180, 4., 5).unwrap();
        let pb = detect(&b, &q, 180, 4., 5).unwrap();
        assert_eq!(pa, pb);
        assert!(pa.len() > 90);
        let mut active = pa.clone();
        let mut alive = vec![true; pa.len()];
        let mut work = MAX_LK_WORK;
        let mut other_work = work;
        let mut lost = 0;
        let mut success = 0;
        for frame in 1..=3 {
            let aa = make(frame, false);
            let bb = make(frame, true);
            for (a, b) in aa.levels.iter().zip(&bb.levels) {
                assert_eq!(a.gray, b.gray);
                assert_eq!(a.visible, b.visible);
                assert_eq!(a.miss, b.miss);
            }
            for j in 0..pa.len() {
                if alive[j] {
                    let x = track(&a, &aa, active[j], 5, 0.12, &mut work).unwrap();
                    let y = track(&b, &bb, active[j], 5, 0.12, &mut other_work).unwrap();
                    assert_eq!(x, y);
                    match x {
                        Ok(v) => {
                            assert!(
                                (v.0 - pa[j].0 - 2. * frame as f64)
                                    .hypot(v.1 - pa[j].1 - frame as f64)
                                    < 0.08
                            );
                            active[j] = v;
                            success += 1;
                        }
                        Err(e) => {
                            assert!(!e.label().is_empty());
                            alive[j] = false;
                            lost += 1;
                        }
                    }
                }
            }
            a = aa;
            b = bb;
        }
        assert!(lost >= 4 && success > 100);
        assert_eq!(work, other_work);
    }
    #[test]
    fn quarter_hidden_child_and_even_zero_weight_bilinear_neighbor_refuse_entire_support() {
        let (w, h) = (32, 32);
        let mut visible = vec![1; w * h];
        visible[8 * w + 8] = 0;
        let p = Pyramid::new(vec![100.; w * h], visible, w, h, 2).unwrap();
        let hi = &p.levels[0];
        let lo = &p.levels[1];
        assert_eq!(hi.gray[8 * w + 8], 0.);
        assert_eq!(lo.visible[4 * lo.w + 4], 0);
        assert_eq!(lo.gray[4 * lo.w + 4], 0.);
        assert!(!hi.support((5., 5.), (0., 0.), 2, false));
        assert!(!hi.support((5., 5.), (0., 0.), 1, true));
        assert!(hi.support((4., 4.), (0., 0.), 1, false));
        assert!(!hi.support((0.5, 0.5), (0., 0.), 1, false));
    }
}
