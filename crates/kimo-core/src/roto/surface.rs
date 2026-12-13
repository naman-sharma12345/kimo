//! Reference-relative patch tracking. An occluder is never promoted into a
//! new template. All transforms map the original anchor to pixel centres.
use crate::{
    mask_track,
    masks::PathPt,
    robust_est::{self, Model},
    trackmath::{self, H3, IDENT, P},
};

const R: i32 = 4;
mod contour;
const SIDE: usize = (2 * R + 1) as usize;
const N: usize = SIDE * SIDE;

struct Plane {
    w: usize,
    h: usize,
    px: Vec<f32>,
}
impl Plane {
    fn sample(&self, (x, y): P) -> Option<f32> {
        let (x, y) = (x - 0.5, y - 0.5);
        if !(x >= 0. && y >= 0. && x < (self.w - 1) as f64 && y < (self.h - 1) as f64) {
            return None;
        }
        let i = y as usize * self.w + x as usize;
        let (u, v) = (x.fract() as f32, y.fract() as f32);
        let line = |k| self.px[k] * (1. - u) + self.px[k + 1] * u;
        Some(line(i) * (1. - v) + line(i + self.w) * v)
    }

    // Resample the anchor once in the target orientation, then use contiguous
    // scanlines for every search candidate. ZNCC rejects brightness changes.
    fn patch(&self, inv: &H3, q: P) -> Option<[f32; N]> {
        let mut patch = [0.; N];
        let mut sum = 0.;
        for (k, val) in patch.iter_mut().enumerate() {
            let x = q.0 + (k % SIDE) as f64 - R as f64;
            let y = q.1 + (k / SIDE) as f64 - R as f64;
            *val = self.sample(trackmath::apply(inv, (x, y))?)?;
            sum += *val;
        }
        let avg = sum / N as f32;
        let mut energy = 0.;
        for v in &mut patch {
            *v -= avg;
            energy += *v * *v;
        }
        if energy < 4. * N as f32 {
            return None;
        }
        let inv = 1. / energy.sqrt();
        for v in &mut patch {
            *v *= inv;
        }
        Some(patch)
    }

    fn score(&self, tpl: &[f32; N], x: i32, y: i32) -> f32 {
        if x < R || y < R || x >= self.w as i32 - R || y >= self.h as i32 - R {
            return -2.;
        }
        let mut sum = 0.;
        let mut sq = 0.;
        let mut product = 0.;
        for j in 0..SIDE {
            let k = ((y - R) as usize + j) * self.w + (x - R) as usize;
            let row = &self.px[k..k + SIDE];
            for i in 0..SIDE {
                let v = row[i];
                sum += v;
                sq += v * v;
                product += tpl[j * SIDE + i] * v;
            }
        }
        let var = sq - sum * sum / N as f32;
        if var <= N as f32 {
            return -2.;
        }
        (product / var.sqrt()).clamp(-1., 1.)
    }

    fn locate(&self, tpl: &[f32; N], q: P, r: i32) -> Option<(P, f64)> {
        let (cx, cy) = (q.0.floor() as i32, q.1.floor() as i32);
        if cx < -r || cy < -r || cx > self.w as i32 + r || cy > self.h as i32 + r {
            return None;
        }
        let (mut x, mut y, mut best, mut second) = (cx, cy, -2f32, -2f32);
        for j in cy - r..=cy + r {
            for i in cx - r..=cx + r {
                let s = self.score(tpl, i, j);
                let distinct = (i - x).abs() > 2 || (j - y).abs() > 2;
                if s > best {
                    if distinct {
                        second = best;
                    }
                    (x, y, best) = (i, j, s);
                } else if distinct {
                    second = second.max(s);
                }
            }
        }
        if best < 0.55 || best - second < 0.028 {
            return None;
        }
        let refine = |a: f32, b: f32| {
            if a < -1. || b < -1. {
                0.
            } else {
                (0.5 * (b - a) / (2. * best - a - b).max(1e-6)).clamp(-0.5, 0.5) as f64
            }
        };
        let dx = refine(self.score(tpl, x - 1, y), self.score(tpl, x + 1, y));
        let dy = refine(self.score(tpl, x, y - 1), self.score(tpl, x, y + 1));
        Some(((x as f64 + 0.5 + dx, y as f64 + 0.5 + dy), best as f64))
    }
}

pub(super) struct Image(Vec<Plane>);
impl Image {
    pub fn new(gray: Vec<f32>, w: usize, h: usize) -> Result<Self, String> {
        if w < 12
            || h < 12
            || w.checked_mul(h) != Some(gray.len())
            || gray.iter().any(|v| !v.is_finite())
        {
            return Err("roto needs finite gray frames of matching size, at least 12x12".into());
        }
        let mut levels = vec![Plane { px: gray, w, h }];
        while levels.len() < 4 {
            let p = levels.last().unwrap();
            if p.w.min(p.h) < 48 {
                break;
            }
            let (px, w, h) = super::half(&p.px, p.w, p.h);
            levels.push(Plane { px, w, h });
        }
        Ok(Self(levels))
    }
}

#[derive(Clone)]
struct Hit {
    from: P,
    to: P,
    score: f64,
}
struct Estimate {
    pose: H3,
    hits: Vec<Hit>,
    confidence: f64,
    inliers: usize,
    rms: f64,
}
pub(super) struct Observation {
    pub points: Vec<PathPt>,
    pub confidence: f64,
    pub inliers: usize,
    pub rms: f64,
    pub features: usize,
    pub recovered: bool,
    pub measured: bool,
}

pub(super) struct Tracker {
    edges: Vec<contour::Edge>,
    reference: Image,
    points: Vec<PathPt>,
    sites: Vec<P>,
    model: Model,
    pose: H3,
    velocity: P,
    lost: usize,
    span: f64,
    center: P,
}

fn scale_pose(mut h: H3, scale: f64) -> H3 {
    for k in 0..2 {
        h[k][2] /= scale;
        h[2][k] *= scale;
    }
    h
}

impl Tracker {
    pub fn new(reference: Image, points: Vec<PathPt>, model: Model, features: usize) -> Self {
        let img = &reference.0[0];
        let (w, h) = (img.w, img.h);
        let poly: Vec<P> = crate::masks::flatten_pub(&points, true, w, h)
            .into_iter()
            .map(|p| (p.0, p.1))
            .collect();
        let mut lo = (w as f64, h as f64);
        let mut hi = (0f64, 0f64);
        for &(x, y) in &poly {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(8.);
        let center = ((lo.0 + hi.0) * 0.5, (lo.1 + hi.1) * 0.5);
        // Stratify across the subject. A high-contrast logo in one corner
        // should not consume all the available tracking sites.
        let step = (((hi.0 - lo.0) * (hi.1 - lo.1)).max(1.) / features as f64)
            .sqrt()
            .max(5.);
        let mut sites = Vec::new();
        let mut y = lo.1.max(4.) + step * 0.5;
        while y < hi.1.min(h as f64 - 4.) {
            let mut x = lo.0.max(4.) + step * 0.5;
            while x < hi.0.min(w as f64 - 4.) {
                let p = (x.floor() + 0.5, y.floor() + 0.5);
                if mask_track::signed_dist(&poly, p.0, p.1) < -2. && img.patch(&IDENT, p).is_some()
                {
                    sites.push(p);
                }
                x += step;
            }
            y += step;
        }
        let edges = contour::anchors(&poly, img);
        Self {
            reference,
            points,
            sites,
            edges,
            model,
            pose: IDENT,
            velocity: (0., 0.),
            lost: 0,
            span,
            center,
        }
    }

    fn match_level(
        &self,
        img: &Image,
        level: usize,
        pose: &H3,
        radius: i32,
        probe: bool,
    ) -> Vec<Hit> {
        let scale = (1usize << level) as f64;
        let h = scale_pose(*pose, scale);
        let Some(inv) = trackmath::inv3(&h) else {
            return vec![];
        };
        let src = &self.reference.0[level];
        let dst = &img.0[level];
        let stride = if probe {
            self.sites.len().div_ceil(18).max(1)
        } else {
            1
        };
        let mut hits = Vec::new();
        for (k, &p) in self.sites.iter().step_by(stride).enumerate() {
            if k % 16 == 0 {
                crate::guard::check();
            }
            let Some(q) = trackmath::apply(&h, (p.0 / scale, p.1 / scale)) else {
                continue;
            };
            let Some(patch) = src.patch(&inv, q) else {
                continue;
            };
            let Some((to, score)) = dst.locate(&patch, q, radius) else {
                continue;
            };
            hits.push(Hit {
                from: p,
                to: (to.0 * scale, to.1 * scale),
                score,
            });
        }
        hits
    }

    fn fit(&self, hits: Vec<Hit>, model: Model, threshold: f64) -> Option<Estimate> {
        let min = (model.min_points() + 1).max(3);
        if hits.len() < min {
            return None;
        }
        let a: Vec<_> = hits.iter().map(|p| p.from).collect();
        let b: Vec<_> = hits.iter().map(|p| p.to).collect();
        let fit = robust_est::ransac(model, &a, &b, threshold, 0.995, 256, 0x5eed5679)?;
        if fit.n_inliers < min {
            return None;
        }
        let mut energy = 0.;
        let mut score = 0.;
        for (k, p) in hits.iter().enumerate() {
            if fit.inliers[k] {
                energy += robust_est::sq_err(&fit.model, p.from, p.to);
                score += p.score;
            }
        }
        let count = fit.n_inliers as f64;
        let rms = (energy / count).sqrt();
        let support = (count / self.sites.len().max(1) as f64).sqrt();
        let consensus = count / hits.len() as f64;
        let confidence =
            (score / count * support * consensus.sqrt() / (1. + 0.2 * rms)).clamp(0., 1.);
        let pose = fit.model;
        let img = &self.reference.0[0];
        let points = mask_track::apply_to_path(&self.points, &pose, img.w, img.h);
        if !valid(&self.points, &points, img.w, img.h) {
            return None;
        }
        Some(Estimate {
            pose,
            hits,
            confidence,
            inliers: fit.n_inliers,
            rms,
        })
    }

    fn recover(&self, img: &Image, pred: H3, search: usize) -> Option<H3> {
        // Re-lock by translation consensus first. At coarse scales the
        // sample footprint grows, so small objects use a finer fallback.
        let top = (img.0.len() - 1).min((self.span / 28.).max(1.).log2().floor() as usize);
        let mut pose = pred;
        let mut found = false;
        for level in (0..=top).rev() {
            let radius = if found {
                3
            } else {
                search.div_ceil(1 << level).min(32) as i32
            };
            let hits = self.match_level(img, level, &pose, radius, true);
            let mut votes = Vec::new();
            for p in &hits {
                let q = trackmath::apply(&pose, p.from)?;
                votes.push(Hit {
                    from: q,
                    to: p.to,
                    score: p.score,
                });
            }
            if let Some(f) = self.fit(votes, Model::Translation, 2. * (1 << level) as f64) {
                pose = trackmath::mul(&f.pose, &pose);
                found = true;
            }
        }
        found.then_some(pose)
    }

    pub fn advance(&mut self, img: &Image, search: usize, flex: f64) -> Observation {
        let base = &img.0[0];
        let (w, h) = (base.w, base.h);
        let mut pred = self.pose;
        let ahead = (self.lost + 1).min(4) as f64;
        for k in 0..3 {
            pred[0][k] += self.velocity.0 * ahead * pred[2][k];
            pred[1][k] += self.velocity.1 * ahead * pred[2][k];
        }
        let solve =
            |guess: &H3, r| self.fit(self.match_level(img, 0, guess, r, false), self.model, 1.8);
        let mut fit = solve(&pred, 5);
        let mut recovery = false;
        if fit.as_ref().map_or(true, |f| f.confidence < 0.36) && !self.sites.is_empty() {
            if let Some(seed) = self.recover(img, pred, search) {
                if let Some(candidate) = solve(&seed, 4) {
                    if candidate.confidence > fit.as_ref().map_or(0., |f| f.confidence) {
                        fit = Some(candidate);
                        recovery = true;
                    }
                }
            }
        }
        if fit.as_ref().map_or(true, |f| f.confidence < 0.32) {
            if let Some(edge_fit) = self.contours(base, pred, search) {
                if edge_fit.confidence > fit.as_ref().map_or(0., |f| f.confidence) {
                    fit = Some(edge_fit);
                }
            }
        }
        let Some(mut fit) = fit.filter(|f| f.confidence >= 0.18) else {
            self.lost += 1;
            return Observation {
                points: mask_track::apply_to_path(&self.points, &pred, w, h),
                confidence: 0.,
                features: self.sites.len(),
                inliers: 0,
                rms: 0.,
                measured: false,
                recovered: false,
            };
        };
        if self.model != Model::Translation && !fit.hits.is_empty() {
            if let Some(refined) = solve(&fit.pose, 2) {
                if refined.confidence >= fit.confidence * 0.95 {
                    fit = refined;
                }
            }
        }
        let center = |hp: &H3| trackmath::apply(hp, self.center).unwrap_or(self.center);
        let (a, b) = (center(&self.pose), center(&fit.pose));
        let steps = (self.lost + 1) as f64;
        self.velocity = ((b.0 - a.0) / steps, (b.1 - a.1) / steps);
        self.pose = fit.pose;
        let recovered = self.lost > 0 || recovery;
        self.lost = 0;
        let mut points = mask_track::apply_to_path(&self.points, &fit.pose, w, h);
        if flex > 0. && !fit.hits.is_empty() {
            let deformed = self.deform(&fit, &points, flex, w, h);
            if valid(&points, &deformed, w, h) {
                points = deformed;
            }
        }
        let features = if fit.hits.is_empty() {
            self.edges.len()
        } else {
            self.sites.len()
        };
        Observation {
            points,
            confidence: fit.confidence,
            inliers: fit.inliers,
            rms: fit.rms,
            features,
            measured: true,
            recovered,
        }
    }

    fn deform(
        &self,
        fit: &Estimate,
        points: &[PathPt],
        flex: f64,
        w: usize,
        h: usize,
    ) -> Vec<PathPt> {
        let radius = (self.span * 0.22).max(10.);
        let residuals: Vec<_> = fit
            .hits
            .iter()
            .filter_map(|hit| {
                let q = trackmath::apply(&fit.pose, hit.from)?;
                let r = (hit.to.0 - q.0, hit.to.1 - q.1);
                (r.0.hypot(r.1) < radius * 0.45).then_some((hit.from, r, hit.score))
            })
            .collect();
        let offset = |x: f64, y: f64| {
            let (mut sx, mut sy, mut sw) = (0., 0., 0.5);
            for &(p, r, score) in &residuals {
                let d = ((x - p.0).powi(2) + (y - p.1).powi(2)) / (radius * radius);
                let k = score * score * (-d * 2.).exp();
                sx += r.0 * k;
                sy += r.1 * k;
                sw += k;
            }
            (flex * sx / sw / w as f64, flex * sy / sw / h as f64)
        };
        let mut out = points.to_vec();
        for (p, orig) in out.iter_mut().zip(&self.points) {
            let delta = |x, y| offset(x * w as f64, y * h as f64);
            let (dx, dy) = delta(orig.x, orig.y);
            let (ix, iy) = delta(orig.x + orig.ix, orig.y + orig.iy);
            let (ox, oy) = delta(orig.x + orig.ox, orig.y + orig.oy);
            p.x += dx;
            p.y += dy;
            p.ix += ix - dx;
            p.iy += iy - dy;
            p.ox += ox - dx;
            p.oy += oy - dy;
        }
        out
    }
}

pub(super) fn valid(a: &[PathPt], b: &[PathPt], w: usize, h: usize) -> bool {
    if b.iter().any(|p| {
        ![p.x, p.y, p.ix, p.iy, p.ox, p.oy, p.f, p.fi, p.fo]
            .iter()
            .all(|x| x.is_finite() && x.abs() < 1e6)
    }) {
        return false;
    }
    let mut area = [0.; 2];
    for i in 0..a.len() {
        let j = (i + 1) % a.len();
        let len = |p: &[PathPt]| ((p[i].x - p[j].x) * w as f64).hypot((p[i].y - p[j].y) * h as f64);
        if len(a) > 2. && !(0.12..8.).contains(&(len(b) / len(a))) {
            return false;
        }
        for (k, p) in [a, b].iter().enumerate() {
            area[k] += p[i].x * p[j].y - p[i].y * p[j].x;
        }
    }
    area[0].abs() < 1e-10 || (0.03..32.).contains(&(area[1] / area[0]))
}
