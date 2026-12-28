//! Explicit still-distorted plate rays. Reuse the same continuous disk
//! certificate and safeguarded inverse as the verified Brown-Conrady STMap
//! exporter, without resampling or quantizing the photographed pixels.
use crate::{
    camera_projection::Camera,
    ext::camera_tracker::verified_lens::kernel::{self, Certificate, Lens},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CalibratedLens {
    pub width: usize,
    pub height: usize,
    pub focal_px: f64,
    pub cx_px: f64,
    pub cy_px: f64,
    pub k1: f64,
    pub k2: f64,
    pub p1: f64,
    pub p2: f64,
    pub certified_radius: f64,
}
impl CalibratedLens {
    pub(super) fn forward_photo(self,xy:[f64;2])->Result<[f64;2],String>{
        if xy.iter().any(|v|!v.is_finite())||xy[0].hypot(xy[1])>=self.certified_radius {
            return Err("invalid_photographic_glass: projection outside certified ideal lens disk".into());
        }
        let (distorted,_)=self.native().geom(xy);
        let pixel=[self.cx_px+self.focal_px*distorted[0],self.cy_px+self.focal_px*distorted[1]];
        if pixel.iter().any(|v|!v.is_finite()){return Err("invalid_photographic_glass: nonfinite forward lens projection".into());}
        Ok(pixel)
    }
    fn native(self) -> Lens {
        Lens {
            focal: self.focal_px,
            cx: self.cx_px,
            cy: self.cy_px,
            k1: self.k1,
            k2: self.k2,
            p1: self.p1,
            p2: self.p2,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CalibratedSample {
    /// Camera-local ideal ray with z=1 (same near-plane convention as
    /// pinhole), not a direction normalized to unit length.
    pub xy: [f64; 2],
    /// Columns d(ideal normalized ray)/d(distorted pixel coordinate).
    pub differential: [[f64; 2]; 2],
}
#[derive(Debug, Serialize)]
pub(crate) struct LensStats {
    pub subpixel_samples: usize,
    pub stored_samples: usize,
    pub geometry_evaluations: u64,
    pub max_inverse_error_bound_px: f64,
    pub min_certified_jacobian_eigenvalue: f64,
    pub outer_boundary_margin_px: f64,
    pub max_inverse_jacobian_column_norm_normalized: f64,
    pub exact_centered_neutral_legacy_rays: bool,
}
pub(crate) struct CalibratedGrid {
    descriptor: CalibratedLens,
    grid: usize,
    samples: Vec<CalibratedSample>,
    stats: LensStats,
}
const MAX_INVERSE_ERROR_PX: f64 = 1e-7;

fn sample(
    lens: Lens,
    c: Certificate,
    p: [f64; 2],
    work: &mut u64,
) -> Result<(CalibratedSample, f64, f64), String> {
    let (ideal, b) = kernel::inverse(lens, c, p, MAX_INVERSE_ERROR_PX, work)?;
    let xy = [
        (ideal[0] - lens.cx) / lens.focal,
        (ideal[1] - lens.cy) / lens.focal,
    ];
    if xy.iter().any(|v| !v.is_finite())
        || xy[0].hypot(xy[1]) >= c.radius
        || !b.is_finite()
        || b > MAX_INVERSE_ERROR_PX
    {
        return Err(
            "invalid_calibrated_lens: solved ray outside certified disk or inverse error limit"
                .into(),
        );
    }
    // J at the actual ideal point: d distorted_normalized / d ideal_normalized.
    // Differentiate the inverse implicit equation, then divide by focal pixels.
    *work = work
        .checked_sub(1)
        .ok_or("limit_exceeded: calibrated native ray Jacobian evaluation work")?;
    if *work % 4096 == 0 {
        crate::guard::check();
    }
    let (_, j) = lens.geom(xy);
    let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
    if !det.is_finite() || det <= 0. || j[0][0] <= 0. || j[1][1] <= 0. {
        return Err(
            "invalid_calibrated_lens: actual inverse ray Jacobian is not positive definite".into(),
        );
    }
    let inverse = [
        [j[1][1] / det, -j[1][0] / det],
        [-j[0][1] / det, j[0][0] / det],
    ];
    let norm = inverse[0][0]
        .hypot(inverse[0][1])
        .max(inverse[1][0].hypot(inverse[1][1]));
    if !norm.is_finite() || norm > 1.000001 / c.min_eigenvalue {
        return Err(
            "invalid_calibrated_lens: inverse ray derivative exceeds continuous certificate".into(),
        );
    }
    let differential = inverse.map(|v| v.map(|x| x / lens.focal));
    Ok((CalibratedSample { xy, differential }, b, norm))
}
impl CalibratedGrid {
    /// One static calibration matches the exact reviewed original raster.
    /// The native camera supplies center-time pose and matching focal scale.
    pub(crate) fn prepare(
        desc: CalibratedLens,
        camera: &Camera,
        w: usize,
        h: usize,
        grid: usize,
    ) -> Result<Self, String> {
        if w != desc.width || h != desc.height || !matches!(grid, 1 | 2 | 4) {
            return Err("invalid_calibrated_lens: calibration raster must exactly match the original plate and spatial grid must be 1,2,4".into());
        }
        camera.validate()?;
        let native_focal = h as f64 * (camera.focal_length / camera.sensor_height);
        if !native_focal.is_finite()
            || !desc.focal_px.is_finite()
            || (native_focal - desc.focal_px).abs()
                > 1e-10 * native_focal.abs().max(desc.focal_px.abs()).max(1.)
        {
            return Err("invalid_calibrated_lens: camera-v2 focal_length/sensor_height does not match calibrated focal pixels on this raster".into());
        }
        let n=w.checked_mul(h).and_then(|n|n.checked_mul(grid*grid))
            .filter(|n|*n>0&&*n<=kernel::MAX_PIXELS&&*n as u64<=crate::resource_limits::current().max_samples)
            .ok_or("limit_exceeded: calibrated ray lattice exceeds 8388608 subpixel samples or session limit")?;
        let lens = desc.native();
        let c = kernel::certify(lens, w, h, desc.certified_radius)?;
        // Exactly centered identity with bit-identical focal length uses
        // the old ray expression and derivative, not an arithmetic rewrite.
        let identity_legacy = [desc.k1, desc.k2, desc.p1, desc.p2]
            .iter()
            .all(|v| *v == 0.)
            && desc.cx_px == w as f64 / 2.
            && desc.cy_px == h as f64 / 2.
            && desc.focal_px == native_focal;
        let mut stats = LensStats {
            subpixel_samples: n,
            stored_samples: 0,
            geometry_evaluations: 0,
            max_inverse_error_bound_px: 0.,
            min_certified_jacobian_eigenvalue: c.min_eigenvalue,
            outer_boundary_margin_px: c.min_outward_margin_px,
            max_inverse_jacobian_column_norm_normalized: 1.,
            exact_centered_neutral_legacy_rays: identity_legacy,
        };
        let mut samples = Vec::new();
        if !identity_legacy {
            crate::resource_limits::reserve(
                n.checked_mul(std::mem::size_of::<CalibratedSample>())
                    .ok_or("limit_exceeded: calibrated native ray lattice memory")?,
            )?;
            samples
                .try_reserve_exact(n)
                .map_err(|e| format!("calibrated native ray lattice allocation: {e}"))?;
            // The evaluation budget is shared by every unique inverse and
            // analytic Jacobian evaluation, once per fixed image raster.
            let budget = kernel::MAX_EVALS.min(
                crate::resource_limits::current()
                    .max_samples
                    .saturating_mul(32),
            );
            let mut work = budget;
            stats.max_inverse_jacobian_column_norm_normalized = 0.;
            let off = |i: usize| (i as f64 + 0.5) / grid as f64;
            for y in 0..h {
                crate::guard::check();
                for x in 0..w {
                    for v in 0..grid {
                        for u in 0..grid {
                            let (s, err, deriv) =
                                sample(lens, c, [x as f64 + off(u), y as f64 + off(v)], &mut work)?;
                            stats.max_inverse_error_bound_px =
                                stats.max_inverse_error_bound_px.max(err);
                            stats.max_inverse_jacobian_column_norm_normalized =
                                stats.max_inverse_jacobian_column_norm_normalized.max(deriv);
                            samples.push(s);
                        }
                    }
                }
            }
            stats.geometry_evaluations = budget - work;
            stats.stored_samples = samples.len();
            if stats.stored_samples != n {
                return Err("internal: calibrated lattice sample count differs from plan".into());
            }
        }
        Ok(Self {
            descriptor: desc,
            grid,
            samples,
            stats,
        })
    }
    pub(crate) fn descriptor(&self) -> CalibratedLens {
        self.descriptor
    }
    pub(crate) fn stats(&self) -> &LensStats {
        &self.stats
    }
    pub(super) fn at(&self, x: usize, y: usize, u: usize, v: usize) -> Option<CalibratedSample> {
        if self.stats.exact_centered_neutral_legacy_rays {
            return None;
        }
        Some(
            self.samples
                [(y * self.descriptor.width + x) * self.grid * self.grid + v * self.grid + u],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> CalibratedLens {
        CalibratedLens {
            width: 21,
            height: 15,
            focal_px: 22.5,
            cx_px: 10.1,
            cy_px: 6.9,
            k1: 0.17,
            k2: 0.03,
            p1: 0.013,
            p2: -0.019,
            certified_radius: 1.35,
        }
    }
    #[test]
    fn analytic_inverse_ray_jacobian_matches_independent_numeric_derivative() {
        let l = model().native();
        let c = kernel::certify(l, 21, 15, 1.35).unwrap();
        for p in [
            [0.125, 0.375],
            [19.875, 13.625],
            [10.125, 6.875],
            [14.25, 3.75],
        ] {
            let (s, err, _) = sample(l, c, p, &mut 100000).unwrap();
            assert!(err <= MAX_INVERSE_ERROR_PX);
            // Independent numerical derivative of the explicit polynomial,
            // not a finite difference of the native analytic Jacobian.
            let map = |[x, y]: [f64; 2]| {
                let r = x * x + y * y;
                let a = 1. + l.k1 * r + l.k2 * r * r;
                [
                    l.cx + l.focal * (x * a + 2. * l.p1 * x * y + l.p2 * (3. * x * x + y * y)),
                    l.cy + l.focal * (y * a + 2. * l.p2 * x * y + l.p1 * (x * x + 3. * y * y)),
                ]
            };
            let q = map(s.xy);
            assert!((q[0] - p[0]).hypot(q[1] - p[1]) < 1e-7);
            let e = 1e-5;
            for j in 0..2 {
                let mut a = s.xy;
                let mut b = s.xy;
                for k in 0..2 {
                    a[k] += s.differential[j][k] * e;
                    b[k] -= s.differential[j][k] * e;
                }
                let aa = map(a);
                let bb = map(b);
                for k in 0..2 {
                    assert!(((aa[k] - bb[k]) / (2. * e) - f64::from(j == k)).abs() < 1e-7);
                }
            }
        }
    }
    #[test]
    fn every_subpixel_is_admitted_and_neutral_keeps_legacy_without_allocation() {
        let mut d = model();
        let cam = Camera {
            eye: [0.; 3],
            pan: 0.,
            tilt: 0.,
            roll: 0.,
            sensor_height: 1.,
            focal_length: 1.5,
            near: 0.1,
        };
        let g = CalibratedGrid::prepare(d, &cam, 21, 15, 4).unwrap();
        assert_eq!(g.stats.stored_samples, 21 * 15 * 16);
        assert!(g.at(20, 14, 3, 3).is_some());
        assert!(CalibratedGrid::prepare(d, &cam, 20, 15, 4).is_err());
        d.k1 = 0.;
        d.k2 = 0.;
        d.p1 = 0.;
        d.p2 = 0.;
        d.cx_px = 10.5;
        d.cy_px = 7.5;
        let g = CalibratedGrid::prepare(d, &cam, 21, 15, 4).unwrap();
        assert!(g.stats.exact_centered_neutral_legacy_rays && g.at(20, 14, 3, 3).is_none());
        d.k1 = -1.;
        assert!(CalibratedGrid::prepare(d, &cam, 21, 15, 4).is_err());
    }
}
