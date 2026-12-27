//! Compact-support destination-space feather of a validated compound region.
//! Classify the region once via parity across all disjoint boundaries. Applying
//! a blur or multiplying independently feathered contour alphas is not equivalent.
use super::Feather;
use super::{geometry::CompoundContour, Point};
impl Feather {
    pub(super) fn check(self) -> Result<(), String> {
        if !(0.0..=256.).contains(&self.inner_px)
            || !(0.0..=256.).contains(&self.outer_px)
            || self.inner_px + self.outer_px < 1.
            || !matches!(self.samples_per_axis, 4 | 8 | 16 | 32)
        {
            return Err("projective roto feather needs inner_px,outer_px in [0,256], total width at least 1 destination pixel, samples_per_axis in {4,8,16,32}".into());
        }
        Ok(())
    }
    fn value(self, signed: f64) -> f64 {
        let t = ((signed + self.outer_px) / (self.outer_px + self.inner_px)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    }
    // Signed distance to the boundary of a valid set is 1-Lipschitz,
    // including across the boundary. Every point in a cell therefore lies in
    // [center-radius, center+radius]; plateau shortcuts are actual 0/1.
    fn plateau(self, signed: f64, radius: f64) -> Option<f64> {
        if signed >= self.inner_px + radius {
            Some(1.)
        } else if signed <= -(self.outer_px + radius) {
            Some(0.)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    a: Point,
    b: Point,
    d: Point,
    inv_len2: f64,
}
impl Edge {
    fn new(a: Point, b: Point) -> Result<Self, String> {
        let d = [b[0] - a[0], b[1] - a[1]];
        let len2 = d[0] * d[0] + d[1] * d[1];
        if !(len2 > 0. && len2.is_finite()) {
            return Err("projective roto feather degenerate edge".into());
        }
        Ok(Self {
            a,
            b,
            d,
            inv_len2: len2.recip(),
        })
    }
    fn dist2(self, p: Point) -> f64 {
        let u = (((p[0] - self.a[0]) * self.d[0] + (p[1] - self.a[1]) * self.d[1]) * self.inv_len2)
            .clamp(0., 1.);
        (p[0] - (self.a[0] + u * self.d[0])).powi(2) + (p[1] - (self.a[1] + u * self.d[1])).powi(2)
    }
    fn crosses(self, p: Point) -> bool {
        // Half-open scanline convention counts a shared vertex only once.
        (self.a[1] > p[1]) != (self.b[1] > p[1])
            && p[0] < self.a[0] + self.d[0] * ((p[1] - self.a[1]) / self.d[1])
    }
}
#[derive(Clone, Copy)]
struct Node {
    lo: Point,
    hi: Point,
    begin: usize,
    end: usize,
    children: Option<(usize, usize)>,
}
impl Node {
    fn lower2(self, p: Point) -> f64 {
        let dx = (self.lo[0] - p[0]).max(0.).max(p[0] - self.hi[0]);
        let dy = (self.lo[1] - p[1]).max(0.).max(p[1] - self.hi[1]);
        dx * dx + dy * dy
    }
}
struct Tree {
    edges: Vec<Edge>,
    nodes: Vec<Node>,
}
const MAX_VISITS: u64 = 320_000_000;
fn spend(work: &mut u64, n: u64) -> Result<(), String> {
    let after = work.checked_sub(n).ok_or(
        "projective roto feather work budget exceeded; reduce sampling or simplify geometry",
    )?;
    // A pathological ray can cross a great many contours within one pixel.
    // Honor cancellation inside the tree traversal, not just between tiles.
    if *work >> 15 != after >> 15 {
        crate::guard::check();
    }
    *work = after;
    Ok(())
}
impl Tree {
    fn build(contours: &[CompoundContour]) -> Result<Self, String> {
        let n = contours.iter().map(|c| c.polygon.len()).sum::<usize>();
        if !(3..=super::geometry::MAX_VERTICES).contains(&n) {
            return Err("projective roto feather edge budget".into());
        }
        let nodes = n
            .checked_mul(2)
            .ok_or("projective roto feather index overflow")?;
        crate::resource_limits::reserve(
            n * std::mem::size_of::<Edge>() + nodes * std::mem::size_of::<Node>(),
        )?;
        let mut me = Self {
            edges: Vec::new(),
            nodes: Vec::new(),
        };
        me.edges
            .try_reserve_exact(n)
            .map_err(|e| format!("feather edge allocation: {e}"))?;
        me.nodes
            .try_reserve_exact(nodes)
            .map_err(|e| format!("feather index allocation: {e}"))?;
        for c in contours {
            for (i, a) in c.polygon.iter().enumerate() {
                me.edges
                    .push(Edge::new(*a, c.polygon[(i + 1) % c.polygon.len()])?);
            }
        }
        me.split(0, n);
        Ok(me)
    }
    fn split(&mut self, begin: usize, end: usize) -> usize {
        crate::guard::check();
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for e in &self.edges[begin..end] {
            for j in 0..2 {
                lo[j] = lo[j].min(e.a[j]).min(e.b[j]);
                hi[j] = hi[j].max(e.a[j]).max(e.b[j]);
            }
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            lo,
            hi,
            begin,
            end,
            children: None,
        });
        if end - begin > 6 {
            let axis = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
            let mid = begin + (end - begin) / 2;
            self.edges[begin..end].select_nth_unstable_by(mid - begin, |a, b| {
                (a.a[axis] + a.b[axis]).total_cmp(&(b.a[axis] + b.b[axis]))
            });
            let left = self.split(begin, mid);
            let right = self.split(mid, end);
            self.nodes[id].children = Some((left, right));
        }
        id
    }
    fn visit(
        &self,
        id: usize,
        p: Point,
        best: &mut f64,
        inside: &mut bool,
        work: &mut u64,
    ) -> Result<(), String> {
        let n = self.nodes[id];
        let parity = n.hi[0] > p[0] && n.lo[1] <= p[1] && p[1] < n.hi[1];
        let near = n.lower2(p) <= *best;
        spend(work, 1)?;
        if !near && !parity {
            return Ok(());
        }
        if let Some((a, b)) = n.children {
            self.visit(a, p, best, inside, work)?;
            self.visit(b, p, best, inside, work)?;
        } else {
            spend(work, (n.end - n.begin) as u64)?;
            for e in &self.edges[n.begin..n.end] {
                if near {
                    *best = best.min(e.dist2(p))
                }
                if parity && e.crosses(p) {
                    *inside = !*inside;
                }
            }
        }
        Ok(())
    }
    fn signed(&self, p: Point, cap: f64, work: &mut u64) -> Result<f64, String> {
        let mut best = cap * cap;
        let mut inside = false;
        self.visit(0, p, &mut best, &mut inside, work)?;
        let d = best.sqrt();
        Ok(if inside { d } else { -d })
    }
}
pub(super) fn raster(
    cs: &[CompoundContour],
    w: usize,
    h: usize,
    f: Feather,
) -> Result<Vec<f64>, String> {
    f.check()?;
    // The BVH must already be live when checking the output plane budget.
    let tree = Tree::build(cs)?;
    let n = w.checked_mul(h).ok_or("feather raster overflow")?;
    crate::resource_limits::reserve(
        n.checked_mul(8)
            .ok_or("feather raster allocation overflow")?,
    )?;
    let mut out = Vec::new();
    out.try_reserve_exact(n)
        .map_err(|e| format!("feather raster allocation: {e}"))?;
    out.resize(n, 0.);
    let mut work = MAX_VISITS;
    let r = f.inner_px.max(f.outer_px);
    let s = f.samples_per_axis;
    for y0 in (0..h).step_by(8) {
        for x0 in (0..w).step_by(8) {
            crate::guard::check();
            let x1 = (x0 + 8).min(w);
            let y1 = (y0 + 8).min(h);
            let rr = ((x1 - x0) as f64).hypot((y1 - y0) as f64) * 0.5;
            let center = [(x1 + x0) as f64 * 0.5, (y1 + y0) as f64 * 0.5];
            if let Some(v) = f.plateau(tree.signed(center, r + rr + 1., &mut work)?, rr) {
                for y in y0..y1 {
                    out[y * w + x0..y * w + x1].fill(v);
                }
                continue;
            }
            for y in y0..y1 {
                crate::guard::check();
                for x in x0..x1 {
                    let center = [x as f64 + 0.5, y as f64 + 0.5];
                    let v = if let Some(v) = f.plateau(
                        tree.signed(center, r + 2., &mut work)?,
                        std::f64::consts::FRAC_1_SQRT_2,
                    ) {
                        v
                    } else {
                        let mut sum = 0.;
                        for j in 0..s {
                            let yy = y as f64 + (j as f64 + 0.5) / s as f64;
                            for i in 0..s {
                                let xx = x as f64 + (i as f64 + 0.5) / s as f64;
                                sum += f.value(tree.signed([xx, yy], r + 1., &mut work)?);
                            }
                        }
                        sum / (s * s) as f64
                    };
                    out[y * w + x] = v;
                }
            }
        }
    }
    Ok(out)
}
