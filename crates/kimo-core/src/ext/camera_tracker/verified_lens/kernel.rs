//! Continuous Brown-Conrady map certification and bounded inverse. Unlike
//! the legacy camera solver's fixed iteration, every inverse has a global
//! uniqueness certificate and a residual-derived spatial error bound.
use crate::{guard, resource_limits};
type P = [f64; 2];
pub(crate) const MAX_PIXELS: usize = 8_388_608;
pub(crate) const MAX_EVALS: u64 = 240_000_000;
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lens {
    pub focal: f64,
    pub cx: f64,
    pub cy: f64,
    pub k1: f64,
    pub k2: f64,
    pub p1: f64,
    pub p2: f64,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Certificate {
    pub radius: f64,
    pub min_eigenvalue: f64,
    pub min_outward_margin_px: f64,
    pub corner_radius: f64,
}
#[derive(Clone, Copy)]
pub(super) enum Direction {
    Undistort,
    Redistort,
}
#[derive(Debug, Clone, Copy)]
pub(super) struct Stats {
    pub valid: usize,
    pub invalid: usize,
    pub max_st_quantization_px: f64,
    pub max_inverse_error_bound_px: f64,
    pub max_encoded_roundtrip_bound_px: f64,
}
pub(super) struct Grid {
    pub samples: Vec<[f32; 3]>,
    pub stats: Stats,
}

fn length(p: P) -> f64 {
    p[0].hypot(p[1])
}
fn diff(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
// Uniform fp64 residual/evaluation allowance over the bounded disk.
// Positive term magnitudes cover polynomial/J evaluation, q conversion
// and subtraction; 128 eps is deliberately wider than the operation count.
fn eval_allowance(l: Lens, r: f64) -> f64 {
    let u = r * r;
    128. * f64::EPSILON
        * (1. + 2. * r + l.k1.abs() * r * u + l.k2.abs() * r * u * u + 4. * u * l.p1.hypot(l.p2))
}
fn pixel_allowance(l: Lens, r: f64) -> f64 {
    32. * f64::EPSILON * (1. + l.cx.abs() + l.cy.abs() + l.focal * r)
}
impl Lens {
    fn normalized(self, p: P) -> P {
        [(p[0] - self.cx) / self.focal, (p[1] - self.cy) / self.focal]
    }
    fn pixel(self, p: P) -> P {
        [self.cx + p[0] * self.focal, self.cy + p[1] * self.focal]
    }
    fn identity(self) -> bool {
        [self.k1, self.k2, self.p1, self.p2]
            .iter()
            .all(|v| *v == 0.)
    }
    pub(crate) fn geom(self, p: P) -> (P, [[f64; 2]; 2]) {
        let [x, y] = p;
        let u = x * x + y * y;
        let s = 1. + self.k1 * u + self.k2 * u * u;
        let d = 2. * self.k1 + 4. * self.k2 * u;
        // OpenCV Brown-Conrady. Tangential part is grad(r² * (p2*x+p1*y)).
        let xy = d * x * y + 2. * self.p1 * x + 2. * self.p2 * y;
        let f = [
            x * s + 2. * self.p1 * x * y + self.p2 * (u + 2. * x * x),
            y * s + self.p1 * (u + 2. * y * y) + 2. * self.p2 * x * y,
        ];
        let j = [
            [s + d * x * x + 2. * self.p1 * y + 6. * self.p2 * x, xy],
            [xy, s + d * y * y + 6. * self.p1 * y + 2. * self.p2 * x],
        ];
        (f, j)
    }
    pub(super) fn forward(self, p: P) -> P {
        if self.identity() {
            p
        } else {
            self.pixel(self.geom(self.normalized(p)).0)
        }
    }
}
/// Min of 1 + a*u + b*u² over the closed radius-squared interval.
fn quadratic_min(a: f64, b: f64, hi: f64) -> f64 {
    let mut v = 1f64.min(1. + a * hi + b * hi * hi);
    if b > 0. {
        let u = -a / (2. * b);
        if u >= 0. && u <= hi {
            v = v.min(1. + a * u + b * u * u);
        }
    }
    v
}
pub(crate) fn certify(l: Lens, w: usize, h: usize, r: f64) -> Result<Certificate, String> {
    if w == 0
        || h == 0
        || w > 16384
        || h > 16384
        || !(1. ..=1_000_000.).contains(&l.focal)
        || !(-(w as f64)..=2. * w as f64).contains(&l.cx)
        || !(-(h as f64)..=2. * h as f64).contains(&l.cy)
        || [l.k1, l.k2].iter().any(|x| !x.is_finite() || x.abs() > 1.)
        || [l.p1, l.p2].iter().any(|x| !x.is_finite() || x.abs() > 0.2)
        || !(0.01..=8.).contains(&r)
    {
        return Err("verified lens requires bounded explicit calibration, focal, principal point and declared normalized disk radius".into());
    }
    // Rectangle is convex; farthest radius occurs at one of four corners.
    let corner = [
        [0., 0.],
        [w as f64, 0.],
        [w as f64, h as f64],
        [0., h as f64],
    ]
    .into_iter()
    .map(|p| length(l.normalized(p)))
    .fold(0., f64::max);
    let u = r * r;
    let p = l.p1.hypot(l.p2);
    // Radial Jacobian eigenvalues are s and s+2r² ds/du.
    // Tangential Hessian spectral norm <=6*r*norm((p2,p1)).
    // Subtract a conservative fp64 round-off allowance from the bound.
    let radial = quadratic_min(l.k1, l.k2, u).min(quadratic_min(3. * l.k1, 5. * l.k2, u));
    let tangential = 6. * r * p;
    let margin =
        128. * f64::EPSILON * (1. + l.k1.abs() * u * 3. + l.k2.abs() * u * u * 5. + tangential);
    let lower = radial - tangential - margin;
    if !lower.is_finite() || lower < 0.05 {
        return Err(format!("verified lens fold or insufficient positive Jacobian bound over declared disk: {lower:.9} < 0.05"));
    }
    if r <= corner + 1e-9 {
        return Err(
            "verified lens certified disk does not contain its entire registered ideal canvas"
                .into(),
        );
    }
    // Minimum outward radial component of F on radius r. For every
    // distorted target q in the canvas this exceeds |q|; hence the unique
    // minimum of convex potential Φ(x)-q·x is strictly interior. This
    // proves existence as well as injectivity for every required inverse.
    let outward = r * (1. + l.k1 * u + l.k2 * u * u) - 3. * u * p;
    let px =
        (outward - corner - margin * r - eval_allowance(l, r)) * l.focal - pixel_allowance(l, r);
    if !px.is_finite() || px <= 0.01 {
        return Err(format!("verified lens certified disk cannot enclose inverse of full distorted canvas (outward margin {px:.9} px); declare a larger genuinely calibrated nonfolding domain"));
    }
    Ok(Certificate {
        radius: r,
        min_eigenvalue: lower,
        min_outward_margin_px: px,
        corner_radius: corner,
    })
}
fn eval(l: Lens, p: P, work: &mut u64) -> Result<(P, [[f64; 2]; 2]), String> {
    *work = work
        .checked_sub(1)
        .ok_or("verified lens inverse evaluation budget exhausted")?;
    if *work % 4096 == 0 {
        guard::check();
    }
    Ok(l.geom(p))
}
/// Unique safeguarded inverse. For strongly monotone F, ||x-x*|| <=
/// ||F(x)-q||/lambda. The returned error is in source pixels.
#[inline(never)]
pub(crate) fn inverse(
    l: Lens,
    c: Certificate,
    p: P,
    tol: f64,
    work: &mut u64,
) -> Result<(P, f64), String> {
    if l.identity() {
        return Ok((p, 0.));
    }
    let q = l.normalized(p);
    if length(q) > c.corner_radius + 1e-9 {
        return Err("verified lens inverse target outside its certified registered raster".into());
    }
    let mut z = q;
    for _ in 0..48 {
        let (f, j) = eval(l, z, work)?;
        let r = diff(f, q);
        let rn = length(r);
        let bound = (rn + eval_allowance(l, c.radius)) * l.focal / c.min_eigenvalue
            + pixel_allowance(l, c.radius);
        if bound <= tol {
            return Ok((l.pixel(z), bound));
        }
        let d = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        if !d.is_finite() || d <= 0. {
            return Err(
                "verified lens inverse encountered invalid Jacobian despite profile certificate"
                    .into(),
            );
        }
        let step = [
            (j[1][1] * r[0] - j[0][1] * r[1]) / d,
            (-j[1][0] * r[0] + j[0][0] * r[1]) / d,
        ];
        let mut t = 1.;
        let mut accepted = false;
        for _ in 0..32 {
            let next = [z[0] - t * step[0], z[1] - t * step[1]];
            if next.iter().all(|v| v.is_finite()) && length(next) < c.radius {
                let (nf, _) = eval(l, next, work)?;
                if length(diff(nf, q)) < rn {
                    z = next;
                    accepted = true;
                    break;
                }
            }
            t *= 0.5;
        }
        if !accepted {
            return Err(
                "verified lens inverse line search could not reduce certified residual".into(),
            );
        }
    }
    Err("verified lens inverse did not meet the per-pixel residual bound".into())
}
fn in_support(p: P, w: usize, h: usize) -> bool {
    p.iter().all(|v| v.is_finite())
        && (0.5..=w as f64 - 0.5).contains(&p[0])
        && (0.5..=h as f64 - 0.5).contains(&p[1])
}
fn decode_st(s: f32, t: f32, w: usize, h: usize) -> P {
    // Actual center conversion used by native attach_st_map. Preserve
    // exact authored center snapping on arbitrary non-power-of-two grids.
    [
        crate::ext::st_map::center(s, w, false) + 0.5,
        crate::ext::st_map::center(t, h, true) + 0.5,
    ]
}
pub(super) fn generate(
    l: Lens,
    c: Certificate,
    w: usize,
    h: usize,
    d: Direction,
    limit: f64,
) -> Result<Grid, String> {
    let n = w
        .checked_mul(h)
        .filter(|n| *n > 0 && *n <= MAX_PIXELS)
        .ok_or("verified lens map exceeds 8388608 pixel bound")?;
    if !limit.is_finite() || !(0.0001..=0.1).contains(&limit) {
        return Err("verified lens max_roundtrip_px must be in .0001..0.1".into());
    }
    resource_limits::reserve(n.checked_mul(12).ok_or("lens map allocation overflow")?)?;
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(n)
        .map_err(|e| format!("verified lens sample allocation: {e}"))?;
    let mut stats = Stats {
        valid: 0,
        invalid: 0,
        max_st_quantization_px: 0.,
        max_inverse_error_bound_px: 0.,
        max_encoded_roundtrip_bound_px: 0.,
    };
    let mut work = MAX_EVALS;
    let tol = (limit * 0.01).min(0.000001);
    for y in 0..h {
        guard::check();
        for x in 0..w {
            let p = [x as f64 + 0.5, y as f64 + 0.5];
            let (q, b) = match d {
                Direction::Undistort => (l.forward(p), 0.),
                Direction::Redistort => inverse(l, c, p, tol, &mut work)?,
            };
            let (s, t) = ((q[0] / w as f64) as f32, (1. - q[1] / h as f64) as f32);
            if !s.is_finite() || !t.is_finite() {
                return Err(
                    "verified lens coordinate not representable as finite FLOAT32 ST".into(),
                );
            }
            let dec = decode_st(s, t, w, h);
            let valid = in_support(q, w, h)
                && in_support(dec, w, h)
                && (0. ..=1.).contains(&s)
                && (0. ..=1.).contains(&t);
            stats.max_inverse_error_bound_px = stats.max_inverse_error_bound_px.max(b);
            stats.max_st_quantization_px = stats.max_st_quantization_px.max(length(diff(q, dec)));
            if valid {
                let (back, ib) = match d {
                    Direction::Undistort => inverse(l, c, dec, tol, &mut work)?,
                    Direction::Redistort => (
                        l.forward(dec),
                        if l.identity() {
                            0.
                        } else {
                            eval_allowance(l, c.radius) * l.focal + pixel_allowance(l, c.radius)
                        },
                    ),
                };
                stats.max_inverse_error_bound_px = stats.max_inverse_error_bound_px.max(ib);
                let e = length(diff(back, p)) + ib;
                if !e.is_finite() || e > limit {
                    return Err(format!("verified lens FLOAT32 roundtrip bound at ({x},{y}) = {e:.9}px exceeds {limit:.9}px"));
                }
                stats.max_encoded_roundtrip_bound_px = stats.max_encoded_roundtrip_bound_px.max(e);
                stats.valid += 1;
            } else {
                stats.invalid += 1;
            }
            samples.push([s, t, if valid { 1. } else { 0. }]);
        }
    }
    if stats.valid == 0 {
        return Err("verified lens map has no fully supported valid source pixels".into());
    }
    Ok(Grid { samples, stats })
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 101;
    const H: usize = 67;
    fn baseline() -> Lens {
        Lens {
            focal: 95.,
            cx: 47.2,
            cy: 35.1,
            k1: 0.12,
            k2: 0.025,
            p1: 0.015,
            p2: -0.011,
        }
    }
    fn oracle(l: Lens, p: P) -> P {
        let x = (p[0] - l.cx) / l.focal;
        let y = (p[1] - l.cy) / l.focal;
        let r = x.hypot(y);
        let sc = 1. + l.k1 * r.powi(2) + l.k2 * r.powi(4);
        let a = x * sc + 2. * l.p1 * x * y + l.p2 * (3. * x * x + y * y);
        let b = y * sc + l.p1 * (x * x + 3. * y * y) + 2. * l.p2 * x * y;
        [a * l.focal + l.cx, b * l.focal + l.cy]
    }
    fn independent_radial_inverse(l: Lens, q: P, radius: f64) -> P {
        let p = [(q[0] - l.cx) / l.focal, (q[1] - l.cy) / l.focal];
        let qd = p[0].hypot(p[1]);
        if qd == 0. {
            return [l.cx, l.cy];
        }
        let (mut lo, mut hi) = (0., radius);
        for _ in 0..100 {
            let r = (lo + hi) * 0.5;
            if r * (1. + l.k1 * r * r + l.k2 * r.powi(4)) < qd {
                lo = r
            } else {
                hi = r
            }
        }
        let r = (lo + hi) * 0.5;
        [
            l.cx + l.focal * r * p[0] / qd,
            l.cy + l.focal * r * p[1] / qd,
        ]
    }
    fn independent_newton(l: Lens, q: P) -> P {
        // Numerical central difference of the separate pixel-domain formula.
        let mut p = q;
        for _ in 0..35 {
            let error = diff(oracle(l, p), q);
            if length(error) < 1e-11 {
                return p;
            }
            let e = 1e-4;
            let a = oracle(l, [p[0] + e, p[1]]);
            let b = oracle(l, [p[0] - e, p[1]]);
            let c = oracle(l, [p[0], p[1] + e]);
            let d = oracle(l, [p[0], p[1] - e]);
            let j00 = (a[0] - b[0]) / (2. * e);
            let j10 = (a[1] - b[1]) / (2. * e);
            let j01 = (c[0] - d[0]) / (2. * e);
            let j11 = (c[1] - d[1]) / (2. * e);
            let det = j00 * j11 - j01 * j10;
            p[0] -= (j11 * error[0] - j01 * error[1]) / det;
            p[1] -= (-j10 * error[0] + j00 * error[1]) / det;
        }
        assert!(length(diff(oracle(l, p), q)) < 1e-9);
        p
    }
    #[test]
    fn identity_grid_centers_are_bit_exact_even_at_non_power_of_two_edges() {
        let l = Lens {
            k1: 0.,
            k2: 0.,
            p1: 0.,
            p2: 0.,
            ..baseline()
        };
        let c = certify(l, W, H, 1.5).unwrap();
        for d in [Direction::Undistort, Direction::Redistort] {
            let g = generate(l, c, W, H, d, 0.001).unwrap();
            assert_eq!(g.stats.valid, W * H);
            for (i, [s, t, valid]) in g.samples.into_iter().enumerate() {
                assert_eq!(valid, 1.);
                assert_eq!(
                    decode_st(s, t, W, H),
                    [(i % W) as f64 + 0.5, (i / W) as f64 + 0.5]
                );
            }
            assert_eq!(g.stats.max_encoded_roundtrip_bound_px, 0.);
        }
    }
    #[test]
    fn all_encoded_radial_and_tangential_map_pixels_agree_with_independent_inverse_oracles() {
        for (l, radial) in [
            (
                Lens {
                    k1: -0.14,
                    k2: 0.028,
                    p1: 0.,
                    p2: 0.,
                    ..baseline()
                },
                true,
            ),
            (baseline(), false),
        ] {
            let cert = certify(l, W, H, 1.5).unwrap();
            let mut worst = 0f64;
            for d in [Direction::Undistort, Direction::Redistort] {
                let g = generate(l, cert, W, H, d, 0.001).unwrap();
                for (i, [s, t, a]) in g.samples.iter().copied().enumerate() {
                    let p = [(i % W) as f64 + 0.5, (i / W) as f64 + 0.5];
                    let q = match d {
                        Direction::Undistort => oracle(l, p),
                        Direction::Redistort => {
                            if radial {
                                independent_radial_inverse(l, p, 1.5)
                            } else {
                                independent_newton(l, p)
                            }
                        }
                    };
                    let raw = [f64::from(s) * W as f64, (1. - f64::from(t)) * H as f64];
                    let err = length(diff(raw, q));
                    worst = worst.max(err);
                    assert!(err < 0.00002, "{i} {err}");
                    assert_eq!(
                        a,
                        if in_support(q, W, H) && in_support(decode_st(s, t, W, H), W, H) {
                            1.
                        } else {
                            0.
                        }
                    );
                }
                assert!(
                    g.stats.max_inverse_error_bound_px < 0.0000011
                        && g.stats.max_encoded_roundtrip_bound_px < 0.001
                        && g.stats.valid > 0
                );
            }
            println!("independent {:?} inverse/raw FLOAT ST oracle max {:.10}px across {} coordinate pairs",if radial{"radial bisection"}else{"tangential finite-difference Newton"},worst,W*H*2);
        }
    }
    #[test]
    fn folded_and_too_small_inverse_domains_refuse_before_sampling() {
        assert!(certify(
            Lens {
                k1: -1.,
                k2: 0.,
                p1: 0.,
                p2: 0.,
                ..baseline()
            },
            W,
            H,
            1.5
        )
        .unwrap_err()
        .contains("Jacobian"));
        assert!(certify(baseline(), W, H, 0.1)
            .unwrap_err()
            .contains("entire"));
        // Positive Jacobian, disk covers ideal corners, but radial barrel
        // compression does NOT supply an inverse for outer distorted pixels.
        let l = Lens {
            k1: -0.14,
            k2: 0.,
            p1: 0.,
            p2: 0.,
            ..baseline()
        };
        let r = length(l.normalized([W as f64, H as f64]))
            .max(length(l.normalized([W as f64, 0.])))
            .max(length(l.normalized([0., H as f64])))
            + 0.001;
        assert!(certify(l, W, H, r)
            .unwrap_err()
            .contains("cannot enclose inverse"));
    }
}
