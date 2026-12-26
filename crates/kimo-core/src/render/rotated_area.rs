//! Exact box filtering for a rotated minification. In source coordinates each
//! destination pixel is a rotated square; weighting by an axis-aligned square
//! instead gives small bright details different energy as the layer rotates.
use super::{
    composite::{decode, encode},
    Frame,
};

/// One directed footprint edge, stored from left to right. Vertical edges
/// contribute nothing to the -y dx area integral.
#[derive(Clone, Copy)]
struct Edge {
    left: f64,
    right: f64,
    y_left: f64,
    slope: f64,
    sign: f64,
}

impl Edge {
    fn new(a: [f64; 2], b: [f64; 2]) -> Self {
        let (l, r, sign) = if a[0] < b[0] { (a, b, -1.) } else { (b, a, 1.) };
        let dx = r[0] - l[0];
        Self {
            left: l[0],
            right: r[0],
            y_left: l[1],
            slope: if dx == 0. { 0. } else { (r[1] - l[1]) / dx },
            sign,
        }
    }

    #[inline]
    fn integral(self, x0: f64, y0: f64) -> f64 {
        let lo = x0.max(self.left);
        let hi = (x0 + 1.).min(self.right);
        if hi <= lo {
            return 0.;
        }
        let y = self.y_left - y0;
        let a = y + (lo - self.left) * self.slope;
        let b = y + (hi - self.left) * self.slope;
        let low = a.min(b);
        let high = a.max(b);
        // Mean height of a linear edge clamped to the texel's vertical [0,1]
        // interval. Evaluate constant and purely linear cases separately to
        // avoid cancellation on almost-horizontal and far-away edges.
        let height = if high <= 0. {
            0.
        } else if low >= 1. {
            1.
        } else if low >= 0. && high <= 1. {
            0.5 * (low + high)
        } else {
            let u = low.max(0.);
            let v = high.min(1.);
            ((v - u) * (v + u) * 0.5 + (high - 1.).max(0.)) / (high - low)
        };
        self.sign * (hi - lo) * height
    }
}

pub(super) struct Footprint {
    half: f64,
    extent: f64,
    inner: f64,
    outer: f64,
    cos: f64,
    sin: f64,
    edges: [Edge; 4],
}

impl Footprint {
    /// Axis vectors of the inverse map are (cos,-sin) and (sin,cos).
    pub(super) fn new(width: f64, cos: f64, sin: f64) -> Self {
        let half = width * 0.5;
        let radius = 0.5 * (cos.abs() + sin.abs());
        let (a, b) = (cos * half, sin * half);
        let v = [
            [-a - b, b - a],
            [a - b, -b - a],
            [a + b, -b + a],
            [-a + b, b + a],
        ];
        Self {
            half,
            extent: radius * width,
            inner: half - radius,
            outer: half + radius,
            cos,
            sin,
            edges: std::array::from_fn(|i| Edge::new(v[i], v[(i + 1) % 4])),
        }
    }

    #[inline]
    fn weight(&self, x: f64, y: f64) -> f64 {
        // Classify cells in footprint axes. The caller already intersects the
        // axis-aligned bounding box; only partial edge texels need integration.
        let d = (self.cos * x - self.sin * y)
            .abs()
            .max((self.sin * x + self.cos * y).abs());
        if d <= self.inner {
            return 1.;
        }
        if d >= self.outer {
            return 0.;
        }
        self.edges
            .iter()
            .map(|e| e.integral(x - 0.5, y - 0.5))
            .sum::<f64>()
            .clamp(0., 1.)
    }

    pub(super) fn sample(&self, src: &Frame, sx: f64, sy: f64, encoded: bool) -> [f32; 4] {
        // Source texel i covers [i-0.5, i+0.5]. Outside is transparent;
        // normalize coverage by the *whole* square, not the in-bounds part.
        let range = |center: f64, n: usize| {
            let c = center + 0.5;
            ((c - self.extent).floor() as usize).min(n)..((c + self.extent).ceil() as usize).min(n)
        };
        let xs = range(sx, src.w);
        let mut sum = [0f64; 4];
        let ys = range(sy, src.h);
        let large_footprint = xs.len().saturating_mul(ys.len()) > 65536;
        for y in ys {
            if large_footprint && y % 16 == 0 {
                crate::guard::check();
            }
            for x in xs.clone() {
                let i = (y * src.w + x) * 4;
                let p = &src.d[i..i + 4];
                if p[3] <= 0. {
                    continue;
                }
                let a = self.weight(x as f64 - sx, y as f64 - sy) * f64::from(p[3]);
                if a <= 0. {
                    continue;
                }
                for j in 0..3 {
                    sum[j] += a * f64::from(decode(p[j], encoded));
                }
                sum[3] += a;
            }
        }
        if sum[3] == 0. {
            return [0.; 4];
        }
        [
            encode((sum[0] / sum[3]) as f32, encoded),
            encode((sum[1] / sum[3]) as f32, encoded),
            encode((sum[2] / sum[3]) as f32, encoded),
            (sum[3] / (4. * self.half * self.half)).min(1.) as f32,
        ]
    }
}
