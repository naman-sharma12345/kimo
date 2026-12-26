//! Native rigid/TRS motion correspondence. The target is a continuous
//! visibility query over the same projected triangles as the beauty raster;
//! no color/optical-flow estimate and no nearest-pixel depth proxy.
use super::{CamView, Camera, Scene3D, Tri, V3};
use std::cmp::Ordering;

const MAX_PROJECTED_TRIANGLES: usize = 262_144;
const LEAF: usize = 8;
const BARY_EPS: f64 = 1e-9;
const MAX_VISIBILITY_WORK: usize = 200_000_000;
#[derive(Clone, Copy)]
struct Pose {
    r: [[f64; 3]; 3],
    p: V3,
    s: V3,
}
impl Pose {
    fn at(sc: &Scene3D, i: usize, t: f64) -> Self {
        let (r, p, s) = super::world(&sc.objects, i, t, 0);
        Self { r, p, s }
    }
    fn point(self, p: V3) -> V3 {
        super::world_point(self.r, self.p, self.s, p)
    }
    // Invert the exact geometry transform R·diag(S), not a guessed
    // image-space transform. Source and destination share native topology.
    fn local(self, p: V3) -> V3 {
        let d = super::sub(p, self.p);
        std::array::from_fn(|j| {
            (self.r[0][j] * d[0] + self.r[1][j] * d[1] + self.r[2][j] * d[2]) / self.s[j]
        })
    }
}
struct Correspondence {
    from: Pose,
    to: Pose,
    valid: bool,
}
#[derive(Clone, Copy)]
struct Bounds([f64; 4]); // x0,y0,x1,y1
impl Bounds {
    fn join(self, other: Self) -> Self {
        let (a, b) = (self.0, other.0);
        Self([
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ])
    }
    fn contains(self, x: f64, y: f64) -> bool {
        let b = self.0;
        x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3]
    }
}
struct Projected {
    p: [(f64, f64, f64); 3],
    iz: [f64; 3],
    area: f64,
    bounds: Bounds,
    object: usize,
    order: usize,
    holdout: bool,
}
impl Projected {
    fn new(
        cv: &CamView,
        t: &Tri,
        object: usize,
        order: usize,
        holdout: bool,
        eps: f64,
    ) -> Option<Self> {
        let p = [
            cv.project(t.p[0])?,
            cv.project(t.p[1])?,
            cv.project(t.p[2])?,
        ];
        let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
        if !area.is_finite() || area.abs() < 1e-9 {
            return None;
        }
        let mut b = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for &(x, y, z) in &p {
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                return None;
            }
            b[0] = b[0].min(x);
            b[1] = b[1].min(y);
            b[2] = b[2].max(x);
            b[3] = b[3].max(y);
        }
        // The native raster allows tiny barycentric boundary roundoff.
        // Widen the accelerator's box accordingly; exact coverage is tested below.
        let eps = eps.max((b[2] - b[0]).max(b[3] - b[1]) * BARY_EPS * 3.);
        let bounds = Bounds([b[0] - eps, b[1] - eps, b[2] + eps, b[3] + eps]);
        Some(Self {
            p,
            iz: p.map(|q| 1. / q.2),
            area,
            bounds,
            object,
            order,
            holdout,
        })
    }
    fn depth(&self, x: f64, y: f64) -> Option<f32> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        let p = &self.p;
        let w0 = ((p[1].0 - x) * (p[2].1 - y) - (p[2].0 - x) * (p[1].1 - y)) / self.area;
        let w1 = ((p[2].0 - x) * (p[0].1 - y) - (p[0].0 - x) * (p[2].1 - y)) / self.area;
        let w2 = 1. - w0 - w1;
        if w0 < -BARY_EPS || w1 < -BARY_EPS || w2 < -BARY_EPS {
            return None;
        }
        let z = (1. / (w0 * self.iz[0] + w1 * self.iz[1] + w2 * self.iz[2])) as f32;
        (z.is_finite() && z > 0.).then_some(z)
    }
}
enum Node {
    Leaves {
        bounds: Bounds,
        from: usize,
        to: usize,
    },
    Inner {
        bounds: Bounds,
        left: Box<Node>,
        right: Box<Node>,
    },
}
#[derive(Clone, Copy)]
struct Hit {
    z: f32,
    object: usize,
    order: usize,
    holdout: bool,
}
impl Node {
    fn build(tris: &mut [Projected], start: usize) -> Self {
        let bounds = tris
            .iter()
            .map(|t| t.bounds)
            .reduce(Bounds::join)
            .expect("nonempty projected node");
        if tris.len() <= LEAF {
            return Self::Leaves {
                bounds,
                from: start,
                to: start + tris.len(),
            };
        }
        crate::guard::check();
        let b = bounds.0;
        let axis = usize::from(b[3] - b[1] > b[2] - b[0]);
        tris.sort_unstable_by(|a, b| {
            let center = |p: &Projected| p.bounds.0[axis] * 0.5 + p.bounds.0[axis + 2] * 0.5;
            center(a).total_cmp(&center(b)).then(a.order.cmp(&b.order))
        });
        let mid = tris.len() / 2;
        let (a, b) = tris.split_at_mut(mid);
        Self::Inner {
            bounds,
            left: Box::new(Self::build(a, start)),
            right: Box::new(Self::build(b, start + mid)),
        }
    }
    fn query(&self, tris: &[Projected], x: f64, y: f64, best: &mut Option<Hit>, work: &mut usize) {
        if *work == 0 {
            return;
        }
        *work -= 1;
        if *work % 4096 == 0 {
            crate::guard::check();
        }
        match self {
            Self::Leaves { bounds, from, to } => {
                if !bounds.contains(x, y) {
                    return;
                }
                for t in &tris[*from..*to] {
                    if *work == 0 {
                        return;
                    }
                    *work -= 1;
                    if let Some(z) = t.depth(x, y) {
                        // Native z-buffer compares f32 depths, equal depth
                        // keeps the earlier draw (holdouts are drawn first).
                        if best.is_none_or(|b| z < b.z || (z == b.z && t.order < b.order)) {
                            *best = Some(Hit {
                                z,
                                object: t.object,
                                order: t.order,
                                holdout: t.holdout,
                            });
                        }
                    }
                }
            }
            Self::Inner {
                bounds,
                left,
                right,
            } => {
                if bounds.contains(x, y) {
                    left.query(tris, x, y, best, work);
                    right.query(tris, x, y, best, work);
                }
            }
        }
    }
}
struct Target {
    cam: CamView,
    moves: Vec<Correspondence>,
    triangles: Vec<Projected>,
    tree: Option<Node>,
    sw: usize,
    sh: usize,
}
impl Target {
    fn build(
        sc: &Scene3D,
        from: f64,
        to: f64,
        cam: &Camera,
        sw: usize,
        sh: usize,
        ss: usize,
    ) -> Result<Self, String> {
        // Bound entire topology before allocating any transformed geometry.
        // Near-plane clipping can split a triangle in two.
        let bound = sc
            .objects
            .iter()
            .map(super::holdout::triangle_bound)
            .fold(0usize, usize::saturating_add);
        if bound.saturating_mul(2) > MAX_PROJECTED_TRIANGLES {
            return Err("motion checkout exceeds the 262144 projected triangle limit".into());
        }
        let cv = if sc.look == "studio" || crate::quality::v10() {
            CamView::new_ss(sw, sh, cam, ss)
        } else {
            CamView::new(sw, sh, cam)
        };
        let eye = cv.eye();
        let moves = (0..sc.objects.len())
            .map(|i| {
                crate::guard::check();
                let from = Pose::at(sc, i, from);
                let to = Pose::at(sc, i, to);
                // An interpolated scale crossing zero has no continuous
                // nonsingular surface correspondence during this interval.
                let valid = from
                    .s
                    .iter()
                    .zip(to.s)
                    .all(|(a, b)| a.is_sign_positive() == b.is_sign_positive());
                Correspondence { from, to, valid }
            })
            .collect::<Vec<_>>();
        // Same native opaque/holdout priority, then stable object center
        // order. Triangle sequence within each draw is also retained.
        let mut sorted = (0..sc.objects.len())
            .filter(|&i| sc.objects[i].kind != "null")
            .collect::<Vec<_>>();
        sorted.sort_by(|&a, &b| {
            sc.objects[b]
                .holdout
                .cmp(&sc.objects[a].holdout)
                .then_with(|| {
                    (moves[b].to.p[2] - eye[2])
                        .partial_cmp(&(moves[a].to.p[2] - eye[2]))
                        .unwrap_or(Ordering::Equal)
                })
        });
        let mut triangles = Vec::new();
        for i in sorted {
            crate::guard::check();
            let o = &sc.objects[i];
            let pose = moves[i].to;
            let ts = super::mesh(o)
                .into_iter()
                .map(|t| Tri {
                    p: t.p.map(|p| pose.point(p)),
                    n: [[0.; 3]; 3],
                })
                .collect::<Vec<_>>();
            let ts = if sc.look == "studio" || crate::quality::v10() {
                super::clip_near(ts, &cv)
            } else {
                ts
            };
            for t in &ts {
                if let Some(p) = Projected::new(
                    &cv,
                    t,
                    i,
                    triangles.len(),
                    o.holdout,
                    sw.max(sh) as f64 * 1e-8,
                ) {
                    triangles.push(p);
                    if triangles.len() > MAX_PROJECTED_TRIANGLES {
                        return Err("motion checkout exceeds projected triangle limit".into());
                    }
                }
            }
        }
        let tree = (!triangles.is_empty()).then(|| Node::build(&mut triangles, 0));
        Ok(Self {
            cam: cv,
            moves,
            triangles,
            tree,
            sw,
            sh,
        })
    }
    fn vector(
        &self,
        object: usize,
        p: V3,
        x: f64,
        y: f64,
        ss: usize,
        work: &mut usize,
    ) -> Option<[f32; 2]> {
        let m = self.moves.get(object)?;
        if !m.valid {
            return None;
        }
        let p = m.to.point(m.from.local(p));
        let (tx, ty, tz) = self.cam.project(p)?;
        if !tx.is_finite()
            || !ty.is_finite()
            || !tz.is_finite()
            || tx < 0.
            || ty < 0.
            || tx >= self.sw as f64
            || ty >= self.sh as f64
        {
            return None;
        }
        let mut hit = None;
        self.tree
            .as_ref()?
            .query(&self.triangles, tx, ty, &mut hit, work);
        if *work == 0 {
            return None;
        }
        let hit = hit?;
        // Same authored object is not sufficient: a different face of the
        // same object can occlude the reprojected point. Verify actual depth
        // to bounded f32 raster roundoff at that exact projected coordinate.
        let tol = (tz.abs() * 3e-7).max(1e-6);
        if hit.holdout || hit.object != object || (hit.z as f64 - tz).abs() > tol {
            return None;
        }
        let difference = |a: f64, b: f64| {
            let d = a - b;
            // Remove only arithmetic roundoff when reprojecting the exact
            // same surface. Do not quantize real subpixel translations.
            if d.abs() <= 32. * f64::EPSILON * a.abs().max(b.abs()).max(1.) {
                0.
            } else {
                (d / ss as f64) as f32
            }
        };
        let d = [difference(tx, x), difference(ty, y)];
        d.iter().all(|x| x.is_finite()).then_some(d)
    }
}

/// The target is a projected-geometry index, not a second picture raster.
/// Charge overlapping generated/posed/clipped triangle storage, projected
/// BVH capacity and hierarchy transforms, but no fictitious target RGBA/AA
/// buffer. Source and current vector-plane admission is accounted separately.
pub(super) fn workspace_bytes(sc: &Scene3D) -> usize {
    let n = sc
        .objects
        .iter()
        .map(super::holdout::triangle_bound)
        .fold(0usize, usize::saturating_add);
    n.saturating_mul(
        8 * std::mem::size_of::<Tri>()
            + 4 * std::mem::size_of::<Projected>()
            + 4 * std::mem::size_of::<Node>(),
    )
    .saturating_add(sc.objects.len().saturating_mul(1024))
    .saturating_add(1 << 20)
}

pub(super) struct Capture {
    target: Option<Target>,
    sw: usize,
    ss: usize,
    work: usize,
    pub(super) planes: [Vec<f32>; 3], // signed X,Y displacement, verified target validity
}
impl Capture {
    pub(super) fn new(
        sc: &Scene3D,
        t: f64,
        target: Option<(f64, Camera)>,
        sw: usize,
        sh: usize,
        ss: usize,
    ) -> Result<Self, String> {
        let target = target
            .map(|(to, cam)| Target::build(sc, t, to, &cam, sw, sh, ss))
            .transpose()?;
        Ok(Self {
            target,
            sw,
            ss,
            work: MAX_VISIBILITY_WORK,
            planes: std::array::from_fn(|_| vec![0.; sw * sh]),
        })
    }
    pub(super) fn exhausted(&self) -> bool {
        self.work == 0
    }
    pub(super) fn clear(&mut self, i: usize) {
        for p in &mut self.planes {
            p[i] = 0.;
        }
    }
    pub(super) fn hit(&mut self, i: usize, object: usize, p: V3) {
        let x = (i % self.sw) as f64 + 0.5;
        let y = (i / self.sw) as f64 + 0.5;
        if let Some([u, v]) = self
            .target
            .as_ref()
            .and_then(|t| t.vector(object, p, x, y, self.ss, &mut self.work))
        {
            self.planes[0][i] = u;
            self.planes[1][i] = v;
            self.planes[2][i] = 1.;
        } else {
            self.clear(i);
        }
    }
}
