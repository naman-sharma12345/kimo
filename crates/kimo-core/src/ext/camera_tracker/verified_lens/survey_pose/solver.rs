//! Fixed-metric, lens-aware camera resection. All computation takes place in
//! normalized survey coordinates. The held-out landmarks never participate
//! in DLT, RANSAC, refinement, model ranking or inlier selection.
use super::super::kernel::{self, Certificate, Lens};
use crate::{
    guard,
    sfm::{self, Pose, M3, V3},
};

type P = [f64; 2];
const MIN_SPREAD: f64 = 1e-4;
const MIN_POSE_RANK: f64 = 1e-6;
const DEPTH_MIN: f64 = 1e-6;

#[derive(Clone, Copy)]
pub(super) struct Observation {
    pub world: V3,
    pub pixel: P,
    pub heldout: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Gates {
    pub iterations: usize,
    pub threshold: f64,
    pub inlier_fraction: f64,
    pub train_rms: f64,
    pub heldout_max: f64,
    pub train_hull: f64,
    pub heldout_hull: f64,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Projected {
    pub xy: P,
    pub depth: f64,
    pub error: f64,
    pub accepted: bool,
}
#[derive(Debug)]
pub(super) struct ResultPose {
    pub pose: Pose,
    pub center: V3,
    pub projection: [[f64; 4]; 3],
    pub points: Vec<Projected>,
    pub train_inliers: usize,
    pub rank: f64,
    pub train_spread: f64,
    pub heldout_spread: f64,
    pub train_hull: f64,
    pub heldout_hull: f64,
    pub train_rms: f64,
    pub heldout_rms: f64,
    pub heldout_max: f64,
    pub max_world_projection_difference: f64,
}
#[derive(Clone, Copy)]
struct Sample {
    world: V3,
    pixel: P,
    ideal: P,
}
#[derive(Clone, Copy)]
struct Conditioning {
    mean: V3,
    scale: f64,
}
fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}
fn add(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] + b[i])
}
fn mul(a: V3, s: f64) -> V3 {
    a.map(|v| v * s)
}
fn len2(a: P) -> f64 {
    a[0].hypot(a[1])
}
fn diff(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn condition(xs: &[V3]) -> Option<Conditioning> {
    if xs.is_empty() {
        return None;
    }
    // Compute mean relative to an anchor (not sum large absolute world values).
    let anchor = xs[0];
    let mut mean = [0.; 3];
    for &x in xs {
        mean = add(mean, sub(x, anchor));
    }
    mean = add(anchor, mul(mean, 1. / xs.len() as f64));
    let scale = (xs
        .iter()
        .map(|&x| sfm::dot(&sub(x, mean), &sub(x, mean)))
        .sum::<f64>()
        / xs.len() as f64)
        .sqrt();
    if !scale.is_finite() || scale < 1e-8 || scale > 1e9 || sfm::norm(&mean) > 1e5 * scale {
        return None;
    }
    Some(Conditioning { mean, scale })
}
impl Conditioning {
    fn point(self, x: V3) -> V3 {
        mul(sub(x, self.mean), 1. / self.scale)
    }
}
fn ratio(matrix: &[Vec<f64>]) -> Option<f64> {
    if matrix.iter().flatten().any(|x| !x.is_finite()) {
        return None;
    }
    let max = matrix.iter().flatten().map(|x| x.abs()).fold(0., f64::max);
    if max <= 0. {
        return None;
    }
    let m: Vec<Vec<f64>> = matrix
        .iter()
        .map(|r| r.iter().map(|x| x / max).collect())
        .collect();
    let (v, _) = sfm::eig_sym(&m);
    let e = *v.last()?;
    if !e.is_finite() || e <= 0. {
        return None;
    }
    Some((v[0] / e).max(0.))
}
fn spread(xs: &[V3]) -> Option<f64> {
    let c = condition(xs)?;
    let mut m = vec![vec![0.; 3]; 3];
    for &x in xs {
        let q = c.point(x);
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += q[i] * q[j];
            }
        }
    }
    ratio(&m)
}
fn hull(points: &[P], w: usize, h: usize) -> f64 {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    fn cross(a: P, b: P, c: P) -> f64 {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    }
    fn chain<'a>(it: impl Iterator<Item = &'a P>) -> Vec<P> {
        let mut q = Vec::new();
        for &x in it {
            while q.len() >= 2 && cross(q[q.len() - 2], q[q.len() - 1], x) <= 0. {
                q.pop();
            }
            q.push(x);
        }
        q.pop();
        q
    }
    let mut q = chain(p.iter());
    q.extend(chain(p.iter().rev()));
    if q.len() < 3 {
        return 0.;
    }
    (0..q.len())
        .map(|i| q[i][0] * q[(i + 1) % q.len()][1] - q[i][1] * q[(i + 1) % q.len()][0])
        .sum::<f64>()
        .abs()
        / (2. * w as f64 * h as f64)
}
fn proper(r: &M3) -> bool {
    let m = sfm::mm(r, &sfm::tp(r));
    r.iter().flatten().all(|x| x.is_finite())
        && (sfm::det3(r) - 1.).abs() < 1e-8
        && (0..3).all(|i| (0..3).all(|j| (m[i][j] - if i == j { 1. } else { 0. }).abs() < 1e-8))
}

/// Normalize both 3D and 2D coordinates for each sampled DLT. The homogeneous
/// null space must be one-dimensional and the sample non-coplanar. The
/// calibrated linear camera's 3x3 block is projected onto proper SO(3).
fn dlt(s: &[Sample]) -> Option<Pose> {
    let xs: Vec<_> = s.iter().map(|v| v.world).collect();
    if spread(&xs)? < MIN_SPREAD {
        return None;
    }
    let c = condition(&xs)?;
    let n = s.len() as f64;
    let mean = s.iter().fold([0.; 2], |a, v| {
        [a[0] + v.ideal[0] / n, a[1] + v.ideal[1] / n]
    });
    let var = s
        .iter()
        .map(|v| {
            let d = diff(v.ideal, mean);
            d[0] * d[0] + d[1] * d[1]
        })
        .sum::<f64>()
        / n;
    if var < 1e-12 || !var.is_finite() {
        return None;
    }
    let is = (2. / var).sqrt();
    let mut ata = vec![vec![0.; 12]; 12];
    for v in s {
        let q = c.point(v.world);
        let x = [q[0], q[1], q[2], 1.];
        let uv = diff(v.ideal, mean).map(|v| v * is);
        for j in 0..2 {
            let mut row = [0.; 12];
            row[j * 4..j * 4 + 4].copy_from_slice(&x);
            for k in 0..4 {
                row[8 + k] = -uv[j] * x[k];
            }
            for a in 0..12 {
                for b in 0..12 {
                    ata[a][b] += row[a] * row[b];
                }
            }
        }
    }
    let mmax = ata.iter().flatten().map(|x| x.abs()).fold(0., f64::max);
    if mmax <= 0. || !mmax.is_finite() {
        return None;
    }
    for x in ata.iter_mut().flatten() {
        *x /= mmax;
    }
    let (eval, evec) = sfm::eig_sym(&ata);
    if eval[1] < eval[11] * 1e-8 || eval[0].abs() > 0.1 * eval[1] {
        return None;
    }
    let p = &evec[0];
    // Undo the ideal-image normalization. Offset/scale on the world axis
    // is undone after the projection onto SO(3), so the translation has the
    // same units as the input normalized survey.
    let mut a: [[f64; 4]; 3] = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            if i == 2 {
                p[8 + j]
            } else {
                p[4 * i + j] / is + mean[i] * p[8 + j]
            }
        })
    });
    let mut m: M3 = std::array::from_fn(|i| std::array::from_fn(|j| a[i][j]));
    if sfm::det3(&m) < 0. {
        for x in a.iter_mut().flatten() {
            *x = -*x;
        }
        for x in m.iter_mut().flatten() {
            *x = -*x;
        }
    }
    let mag = m.iter().flatten().map(|x| x.abs()).fold(0., f64::max);
    if mag < 1e-12 {
        return None;
    }
    let ms = m.map(|r| r.map(|x| x / mag));
    let (mut u, sv, v) = sfm::svd3(&ms)?;
    if sv[2] < sv[0] * 0.5 {
        return None;
    }
    if sfm::det3(&sfm::mm(&u, &sfm::tp(&v))) < 0. {
        for row in &mut u {
            row[2] = -row[2];
        }
    }
    let r = sfm::mm(&u, &sfm::tp(&v));
    if !proper(&r) {
        return None;
    }
    // Least-squares positive scale of the original DLT block relative to R.
    let sc = (0..3).map(|i| sfm::dot(&m[i], &r[i])).sum::<f64>() / 3.;
    if sc < 1e-12 || !sc.is_finite() {
        return None;
    }
    let t = sub(
        mul([a[0][3], a[1][3], a[2][3]], c.scale / sc),
        sfm::mv(&r, &c.mean),
    );
    if t.iter().any(|v| !v.is_finite() || v.abs() > 1e6) {
        return None;
    }
    Some(Pose { r, t })
}

/// Actual distorted projection and analytic Jacobian w.r.t left rigid pose
/// perturbation (delta rotation acts on R AND t). No out-of-domain or behind
/// camera observations are silently dropped from a refinement step.
fn project(p: Pose, x: V3, l: Lens, c: Certificate) -> Option<(P, V3, [[f64; 6]; 2])> {
    let q = p.apply(&x);
    if q[2] <= DEPTH_MIN || q.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let a = [q[0] / q[2], q[1] / q[2]];
    if len2(a) >= c.radius * (1. - 1e-10) {
        return None;
    }
    let (f, j) = l.geom(a);
    let xy = [l.cx + l.focal * f[0], l.cy + l.focal * f[1]];
    let iz = 1. / q[2];
    let jx: [[f64; 3]; 2] = std::array::from_fn(|i| {
        [
            l.focal * j[i][0] * iz,
            l.focal * j[i][1] * iz,
            -l.focal * (j[i][0] * a[0] + j[i][1] * a[1]) * iz,
        ]
    });
    let jac = std::array::from_fn(|i| {
        let u = jx[i];
        let rot = sfm::cross(&q, &u);
        [rot[0], rot[1], rot[2], u[0], u[1], u[2]]
    });
    if xy
        .iter()
        .chain(jac.iter().flatten())
        .any(|v| !v.is_finite())
    {
        return None;
    }
    Some((xy, q, jac))
}
fn residual(p: Pose, s: &Sample, l: Lens, c: Certificate) -> f64 {
    project(p, s.world, l, c).map_or(f64::INFINITY, |(xy, _, _)| len2(diff(xy, s.pixel)))
}
fn score(p: Pose, s: &[Sample], l: Lens, c: Certificate, threshold: f64) -> (usize, f64) {
    let mut n = 0;
    let mut cost = 0.;
    for v in s {
        let e = residual(p, v, l, c);
        if e <= threshold {
            n += 1;
        }
        cost += e.min(threshold).powi(2);
    }
    (n, cost)
}
fn inliers(p: Pose, s: &[Sample], l: Lens, c: Certificate, threshold: f64) -> Vec<usize> {
    s.iter()
        .enumerate()
        .filter_map(|(i, v)| (residual(p, v, l, c) <= threshold).then_some(i))
        .collect()
}
fn normal(
    p: Pose,
    s: &[Sample],
    indices: &[usize],
    l: Lens,
    c: Certificate,
) -> Option<(f64, [f64; 36], [f64; 6])> {
    let mut h = [0.; 36];
    let mut g = [0.; 6];
    let mut cost = 0.;
    for &i in indices {
        let v = &s[i];
        let (xy, _, jac) = project(p, v.world, l, c)?;
        let e = diff(xy, v.pixel);
        cost += e[0] * e[0] + e[1] * e[1];
        for r in 0..2 {
            for a in 0..6 {
                g[a] -= jac[r][a] * e[r];
                for b in 0..6 {
                    h[a * 6 + b] += jac[r][a] * jac[r][b];
                }
            }
        }
    }
    if !cost.is_finite() || h.iter().chain(g.iter()).any(|v| !v.is_finite()) {
        None
    } else {
        Some((cost, h, g))
    }
}
fn step(p: Pose, d: &[f64; 6]) -> Pose {
    let r = sfm::exp_so3(&[d[0], d[1], d[2]]);
    Pose {
        r: sfm::mm(&r, &p.r),
        t: add(sfm::mv(&r, &p.t), [d[3], d[4], d[5]]),
    }
}
fn refine(mut p: Pose, s: &[Sample], ix: &[usize], l: Lens, c: Certificate) -> Option<Pose> {
    if ix.len() < 8 {
        return None;
    }
    let mut damping = 1e-4;
    for _ in 0..40 {
        guard::check();
        let (cost, h, g) = normal(p, s, ix, l, c)?;
        let stationary =
            (0..6).all(|i| g[i].abs() / (1. + h[i * 6 + i]).sqrt() <= 1e-7 * (1. + cost.sqrt()));
        if stationary {
            return Some(p);
        }
        let mut accepted = false;
        for _ in 0..16 {
            let mut a = h;
            let mut b = g;
            for i in 0..6 {
                a[i * 6 + i] += damping * (h[i * 6 + i] + 1.);
            }
            if sfm::solve_spd(&mut a, &mut b, 6) && b.iter().all(|x| x.is_finite()) {
                let d = b.iter().map(|x| x * x).sum::<f64>().sqrt();
                // A tiny *damped* step alone does not demonstrate a
                // stationary solution; excessive damping must not pass.
                if d < 1e-12 {
                    return None;
                }
                let q = step(p, &b);
                if let Some((v, _, _)) = normal(q, s, ix, l, c) {
                    if v < cost {
                        p = q;
                        damping = (damping * 0.2).max(1e-12);
                        accepted = true;
                        break;
                    }
                }
            }
            damping *= 10.;
        }
        if !accepted {
            return None;
        }
    }
    None
}

/// The sole fit entry point receives separate training and heldout samples.
/// Normalize on training only, not heldout values: even scaling and the
/// deterministic RANSAC seed cannot be influenced by heldout geometry.
pub(super) fn solve(
    observations: &[Observation],
    l: Lens,
    c: Certificate,
    w: usize,
    h: usize,
    g: Gates,
) -> Result<ResultPose, String> {
    let train: Vec<_> = observations.iter().filter(|x| !x.heldout).collect();
    let held: Vec<_> = observations.iter().filter(|x| x.heldout).collect();
    if train.len() < 12 || held.len() < 6 {
        return Err("survey pose needs at least 12 independent training and 6 held-out observations per frame".into());
    }
    let train_world: Vec<_> = train.iter().map(|x| x.world).collect();
    let condition =
        condition(&train_world).ok_or("survey world coordinates are too narrow or ill-scaled")?;
    let spread0 = spread(&train_world).ok_or("survey training geometry rank unavailable")?;
    if spread0 < MIN_SPREAD {
        return Err(
            "survey training world landmarks are coplanar or volumetrically degenerate".into(),
        );
    }
    for (i, a) in observations.iter().enumerate() {
        if a.world.iter().any(|v| !v.is_finite() || v.abs() > 1e9)
            || a.pixel.iter().any(|v| !v.is_finite())
            || a.pixel[0] < 0.5
            || a.pixel[0] > w as f64 - 0.5
            || a.pixel[1] < 0.5
            || a.pixel[1] > h as f64 - 0.5
        {
            return Err("survey observation must be a finite registered pixel center and bounded world position".into());
        }
        if observations[..i].iter().any(|b| {
            sfm::norm(&sub(a.world, b.world)) < condition.scale * 1e-4
                || len2(diff(a.pixel, b.pixel)) < 0.25
        }) {
            return Err("survey duplicated/near-duplicate landmark or pixel undermines independent coverage".into());
        }
    }
    let mut work = 1_000_000;
    let mut s = Vec::with_capacity(train.len());
    for x in &train {
        let (ideal, _) = kernel::inverse(l, c, x.pixel, 1e-6, &mut work)?;
        s.push(Sample {
            world: condition.point(x.world),
            pixel: x.pixel,
            ideal: [(ideal[0] - l.cx) / l.focal, (ideal[1] - l.cy) / l.focal],
        });
    }
    let nmin = 12usize.max((g.inlier_fraction * s.len() as f64).ceil() as usize);
    let mut rng = sfm::Rng(0x69c8a4459b203d7f);
    let mut best: Option<(usize, f64, Pose)> = None;
    let mut local_improvements = 0;
    for i in 0..=g.iterations {
        guard::check();
        let subset: Vec<_> = if i == 0 {
            s.clone()
        } else {
            rng.pick(s.len(), 6).iter().map(|&j| s[j]).collect()
        };
        let Some(p) = dlt(&subset) else {
            continue;
        };
        let (n, cost) = score(p, &s, l, c, g.threshold);
        if best
            .as_ref()
            .is_none_or(|(bn, bc, _)| n > *bn || (n == *bn && cost < *bc))
        {
            best = Some((n, cost, p));
            // Bounded training-only local optimization can expand a noisy
            // DLT consensus; it never consults heldout and never displaces
            // the best candidate with worse consensus/capped cost.
            if n >= 8 && local_improvements < 16 {
                local_improvements += 1;
                let ix = inliers(p, &s, l, c, g.threshold);
                if let Some(q) = refine(p, &s, &ix, l, c) {
                    let (qn, qc) = score(q, &s, l, c, g.threshold);
                    if qn > n || (qn == n && qc < cost) {
                        best = Some((qn, qc, q));
                    }
                }
            }
        }
    }
    let (_, _, mut p) = best.ok_or("survey pose no nondegenerate rigid DLT hypothesis")?;
    let mut ix = inliers(p, &s, l, c, g.threshold);
    if ix.len() < nmin {
        return Err(format!(
            "survey pose insufficient training consensus {}/{} (need {nmin})",
            ix.len(),
            s.len()
        ));
    }
    let mut stable = false;
    for _ in 0..5 {
        p = refine(p, &s, &ix, l, c)
            .ok_or("survey rigid refinement did not converge within bounded iterations")?;
        let next = inliers(p, &s, l, c, g.threshold);
        if next == ix {
            stable = true;
            break;
        }
        if next.len() < nmin {
            return Err("survey pose lost required training consensus during refinement".into());
        }
        ix = next;
    }
    if !stable || !proper(&p.r) {
        return Err("survey pose did not reach stable proper-rotation consensus".into());
    }
    let (cost, hess, _) = normal(p, &s, &ix, l, c).ok_or("survey final normal equation invalid")?;
    let rank = ratio(&hess.chunks_exact(6).map(|r| r.to_vec()).collect::<Vec<_>>())
        .ok_or("survey pose normal rank unavailable")?;
    if rank < MIN_POSE_RANK {
        return Err(format!("survey camera pose locally ill-conditioned: normal eigenvalue ratio {rank:.9} < {MIN_POSE_RANK}"));
    }
    let train_spread = spread(&ix.iter().map(|&i| s[i].world).collect::<Vec<_>>()).unwrap_or(0.);
    let heldout_spread = spread(
        &held
            .iter()
            .map(|x| condition.point(x.world))
            .collect::<Vec<_>>(),
    )
    .unwrap_or(0.);
    if train_spread < MIN_SPREAD || heldout_spread < MIN_SPREAD {
        return Err(
            "survey fitted or held-out landmarks lack independent volumetric geometry".into(),
        );
    }
    let train_hull = hull(&ix.iter().map(|&i| s[i].pixel).collect::<Vec<_>>(), w, h);
    let heldout_hull = hull(&held.iter().map(|x| x.pixel).collect::<Vec<_>>(), w, h);
    if train_hull < g.train_hull || heldout_hull < g.heldout_hull {
        return Err(format!("survey training or held-out image hull coverage insufficient ({train_hull:.6}, {heldout_hull:.6})"));
    }
    let train_rms = (cost / ix.len() as f64).sqrt();
    if train_rms > g.train_rms {
        return Err(format!(
            "survey training RMS {train_rms:.6}px exceeds reviewed bound {}",
            g.train_rms
        ));
    }
    // Convert normalized pose back to full survey units. The explicit ideal
    // projection matrix includes the off-axis principal point. Distorted
    // pixels additionally require the separate certified lens polynomial.
    let pose = Pose {
        r: p.r,
        t: sub(mul(p.t, condition.scale), sfm::mv(&p.r, &condition.mean)),
    };
    let center = pose.center();
    let rt: [[f64; 4]; 3] =
        std::array::from_fn(|i| [pose.r[i][0], pose.r[i][1], pose.r[i][2], pose.t[i]]);
    let projection = std::array::from_fn(|i| {
        std::array::from_fn(|j| match i {
            0 => l.focal * rt[0][j] + l.cx * rt[2][j],
            1 => l.focal * rt[1][j] + l.cy * rt[2][j],
            _ => rt[2][j],
        })
    });
    let mut points = Vec::with_capacity(observations.len());
    let mut train_i = 0;
    let mut hm: f64 = 0.;
    let mut hs = 0.;
    let mut world_error: f64 = 0.;
    for o in observations {
        let (xy, q, _) = project(p, condition.point(o.world), l, c)
            .ok_or("survey landmark behind camera or outside declared calibrated ray domain")?;
        let error = len2(diff(xy, o.pixel));
        let accepted = if o.heldout {
            hm = hm.max(error);
            hs += error * error;
            true
        } else {
            let ok = ix.binary_search(&train_i).is_ok();
            train_i += 1;
            ok
        };
        let camera = pose.apply(&o.world);
        if camera[2] <= 0. || camera.iter().any(|v| !v.is_finite()) {
            return Err("survey full-world output loses positive-depth registration".into());
        }
        let ideal = [
            l.cx + l.focal * camera[0] / camera[2],
            l.cy + l.focal * camera[1] / camera[2],
        ];
        let hpoint = [o.world[0], o.world[1], o.world[2], 1.];
        let hp: [f64; 3] = projection.map(|row| row.iter().zip(hpoint).map(|(a, b)| a * b).sum());
        if hp[2] <= 0. || hp.iter().any(|v| !v.is_finite()) {
            return Err("survey ideal projection matrix loses positive-depth registration".into());
        }
        let mxy = [hp[0] / hp[2], hp[1] / hp[2]];
        let forward = l.forward(ideal);
        if ideal
            .iter()
            .chain(mxy.iter())
            .chain(forward.iter())
            .any(|x| !x.is_finite())
        {
            return Err("survey full-world projection produced nonfinite coordinates".into());
        }
        world_error = world_error
            .max(len2(diff(forward, xy)))
            .max(len2(diff(mxy, ideal)));
        points.push(Projected {
            xy,
            depth: q[2] * condition.scale,
            error,
            accepted,
        });
    }
    if !world_error.is_finite() || world_error > 1e-5 {
        return Err(
            "survey full-world matrix projected coordinates lose numerical registration".into(),
        );
    }
    // Deliberately only now gate heldout, and require *every* held-out point.
    if hm > g.heldout_max {
        return Err(format!(
            "survey held-out maximum residual {hm:.6}px exceeds reviewed bound {}",
            g.heldout_max
        ));
    }
    Ok(ResultPose {
        pose,
        center,
        projection,
        points,
        train_inliers: ix.len(),
        rank,
        train_spread,
        heldout_spread,
        train_hull,
        heldout_hull,
        train_rms,
        heldout_rms: (hs / held.len() as f64).sqrt(),
        heldout_max: hm,
        max_world_projection_difference: world_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 960;
    const H: usize = 540;
    const L: Lens = Lens {
        focal: 620.,
        cx: 471.2,
        cy: 266.4,
        k1: -0.16,
        k2: 0.05,
        p1: 0.008,
        p2: -0.011,
    };
    fn gates() -> Gates {
        Gates {
            iterations: 192,
            threshold: 0.8,
            inlier_fraction: 0.75,
            train_rms: 0.15,
            heldout_max: 0.20,
            train_hull: 0.06,
            heldout_hull: 0.03,
        }
    }
    // Independent Euler projection and Brown polynomial in Cartesian pixels,
    // not a call through the solver's project or Rodrigues derivative.
    fn fixture(noise: bool) -> (Pose, Vec<Observation>) {
        let (sx, cx) = 0.045f64.sin_cos();
        let (sy, cy) = (-0.09f64).sin_cos();
        let (sz, cz) = 0.025f64.sin_cos();
        let r = [
            [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
            [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
            [-sy, cy * sx, cy * cx],
        ];
        let offset = [10000., -8000., 1500.];
        let t = [0.20, -0.17, 1.1];
        let mut obs = Vec::new();
        for j in 0..5 {
            for i in 0..8 {
                let k = j * 8 + i;
                let x = [
                    (i as f64 - 3.5) * 0.63,
                    (j as f64 - 2.) * 0.55,
                    4.0 + ((k * 13 + 7) % 9) as f64 * 0.33,
                ];
                let c: V3 = std::array::from_fn(|i| {
                    r[i][0] * x[0] + r[i][1] * x[1] + r[i][2] * x[2] + t[i]
                });
                let a = c[0] / c[2];
                let b = c[1] / c[2];
                let u = a * a + b * b;
                let d = 1. - 0.16 * u + 0.05 * u * u;
                let mut pixel = [
                    620. * (a * d + 0.016 * a * b - 0.011 * (3. * a * a + b * b)) + 471.2,
                    620. * (b * d + 0.008 * (a * a + 3. * b * b) - 0.022 * a * b) + 266.4,
                ];
                let heldout = k % 4 == 0 || k == 39;
                if noise {
                    pixel[0] += 0.025 * (k as f64 * 1.3).sin();
                    pixel[1] += 0.025 * (k as f64 * 0.7).cos();
                }
                if !heldout && [3, 9, 17, 25, 33].contains(&k) {
                    pixel[0] += 22.;
                    pixel[1] -= 18.;
                }
                obs.push(Observation {
                    world: add(x, offset),
                    pixel,
                    heldout,
                });
            }
        }
        (
            Pose {
                r,
                t: sub(t, sfm::mv(&r, &offset)),
            },
            obs,
        )
    }
    #[test]
    fn robust_metric_pose_and_heldout_independence() {
        let cert = kernel::certify(L, W, H, 1.4).unwrap();
        let (truth, data) = fixture(false);
        let q = solve(&data, L, cert, W, H, gates()).unwrap();
        assert_eq!(q.train_inliers, 24);
        assert_eq!(q.points.iter().filter(|v| !v.accepted).count(), 5);
        assert!(q.heldout_max < 1e-6);
        assert!(q.train_rms < 1e-6);
        let rot = q
            .pose
            .r
            .iter()
            .flatten()
            .zip(truth.r.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0., f64::max);
        let ctr = sfm::norm(&sub(q.center, truth.center()));
        assert!(rot < 1e-8 && ctr < 1e-7, "rot {rot} center {ctr} {q:?}");
        let mut other = data.clone();
        for v in other.iter_mut().filter(|v| v.heldout) {
            v.pixel[0] += 0.01;
            v.pixel[1] -= 0.01;
        }
        let b = solve(&other, L, cert, W, H, gates()).unwrap();
        assert_eq!(
            q.pose.r.map(|a| a.map(f64::to_bits)),
            b.pose.r.map(|a| a.map(f64::to_bits))
        );
        assert_eq!(q.pose.t.map(f64::to_bits), b.pose.t.map(f64::to_bits));
        println!("known metric rotation max {rot:.12}; center {ctr:.12}; heldout {:.12}; normal rank {:.9}; hull {:.6}/{:.6}",q.heldout_max,q.rank,q.train_hull,q.heldout_hull);
    }
    #[test]
    fn noisy_fit_and_fail_closed_geometry() {
        let cert = kernel::certify(L, W, H, 1.4).unwrap();
        let (truth, data) = fixture(true);
        let q = solve(&data, L, cert, W, H, gates()).unwrap();
        assert_eq!(q.train_inliers, 24);
        assert!(q.train_rms < 0.04 && q.heldout_max < 0.06, "{q:?}");
        assert!(sfm::norm(&sub(q.center, truth.center())) < 0.004);
        let mut bad = data.clone();
        bad.iter_mut().find(|v| v.heldout).unwrap().pixel[0] += 3.;
        assert!(solve(&bad, L, cert, W, H, gates())
            .unwrap_err()
            .contains("held-out maximum"));
        let mut flat = data.clone();
        for o in &mut flat {
            o.world[2] = 1502.;
        }
        assert!(solve(&flat, L, cert, W, H, gates())
            .unwrap_err()
            .contains("coplanar"));
        let mut dup = data.clone();
        dup[1].world = dup[0].world;
        assert!(solve(&dup, L, cert, W, H, gates())
            .unwrap_err()
            .contains("duplicate"));
        println!(
            "noisy train {:.9}px heldout {:.9}px center {:.9}",
            q.train_rms,
            q.heldout_max,
            sfm::norm(&sub(q.center, truth.center()))
        );
    }
}
