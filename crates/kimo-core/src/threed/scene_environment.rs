//! Direct spherical environment integration for opaque scene-linear beauty.
//! Input pixels are finite-area angular cells, not point samples or a
//! seam-duplicated OpenEXR LATLONG projection. The two conventions differ.
use super::shadow_catcher::Beam;
use serde::{Deserialize, Serialize};
use std::{
    f64::consts::{PI, TAU},
    path::Path,
};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Projection {
    CellLatlongYUp,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub source_path: String,
    pub projection: Projection,
    /// Right-handed world +Y rotation (unrotated center faces -Z).
    pub rotation_degrees: f64,
    /// Integration grid is 2*r azimuth cells by r polar cells.
    pub polar_bins: usize,
}
pub struct Prepared {
    pub(super) beams: Vec<Beam>,
    pub size: [usize; 2],
    pub polar_bins: usize,
    escape: Option<Escape>,
}
/// Retain the original precision map only for explicitly enabled ideal
/// escape rays. The W18 quadrature path does not retain decoded pixels.
struct Escape {
    pixels: Vec<[f32; 4]>,
    rotation_radians: f64,
    max_radiance: [f64; 3],
}
impl Prepared {
    pub fn load(env: &Environment, gamut: usize, white: f64) -> Result<Self, String> {
        Self::load_for_mirror(env, gamut, white, false)
    }
    pub fn load_for_mirror(
        env: &Environment,
        gamut: usize,
        white: f64,
        retain_source: bool,
    ) -> Result<Self, String> {
        Self::load_profile(env, gamut, white, retain_source, false)
    }
    pub(crate) fn load_reviewed(
        env: &Environment,
        gamut: usize,
        white: f64,
    ) -> Result<Self, String> {
        Self::load_profile(env, gamut, white, false, true)
    }
    pub(crate) fn load_reviewed_escape(env:&Environment,gamut:usize,white:f64)->Result<Self,String>{
        Self::load_profile(env,gamut,white,true,true)
    }
    fn load_profile(
        env: &Environment,
        gamut: usize,
        white: f64,
        retain_source: bool,
        reviewed: bool,
    ) -> Result<Self, String> {
        if !matches!(env.polar_bins, 4 | 8 | 16 | 32 | 64 | 128)
            || !env.rotation_degrees.is_finite()
            || env.rotation_degrees.abs() > 360.
            || gamut > 7
            || !white.is_finite()
            || !(1. ..=10000.).contains(&white)
        {
            return Err("invalid_environment: polar_bins 4/8/16/32/64/128, rotation_degrees -360..360, matching working gamut and white required".into());
        }
        let (w, h, pixels) = crate::color::exr_channels::environment_cells(
            Path::new(&env.source_path),
            gamut,
            white,
            reviewed,
        )?;
        let beams = integrate(w, h, &pixels, env.polar_bins, env.rotation_degrees)?;
        Ok(Self {
            beams,
            size: [w, h],
            polar_bins: env.polar_bins,
            escape: if retain_source {
                let mut max_radiance = [0f64; 3];
                for (i, p) in pixels.iter().enumerate() {
                    if i % 65536 == 0 {
                        crate::guard::check();
                    }
                    for j in 0..3 {
                        max_radiance[j] = max_radiance[j].max(f64::from(p[j]));
                    }
                }
                Some(Escape {
                    pixels,
                    rotation_radians: env.rotation_degrees.rem_euclid(360.).to_radians(),
                    max_radiance,
                })
            } else {
                None
            },
        })
    }
    pub(crate) fn active_directions(&self) -> usize {
        self.beams.len()
    }
    pub(crate) fn spherical_integral(&self) -> [f64; 3] {
        let mut total = [0.; 3];
        for beam in &self.beams {
            if let Beam::Directional { irradiance, .. } = beam {
                for j in 0..3 {
                    total[j] += irradiance[j];
                }
            }
        }
        total
    }
    pub(super) fn max_escape_radiance(&self) -> Result<[f64; 3], String> {
        self.escape.as_ref().map(|e| e.max_radiance).ok_or_else(|| {
            "invalid_environment: bounded dielectric requires retained original radiance cells"
                .into()
        })
    }
    pub(super) fn escape_radiance(&self, dir: [f64; 3]) -> Result<[f64; 3], String> {
        let e = self
            .escape
            .as_ref()
            .ok_or("invalid_environment: ideal mirror requires retained original radiance cells")?;
        let [w, h] = self.size;
        // Inverse of the direct dome's positive Y rotation. At the exact
        // pole longitude is undefined: canonical column zero, independent
        // of rotation. Else periodic azimuth, never clamp across the seam.
        let u = if dir[0] == 0. && dir[2] == 0. {
            0.
        } else {
            ((dir[0].atan2(-dir[2]) + e.rotation_radians) / TAU + 0.5).rem_euclid(1.)
        };
        let v = dir[1].clamp(-1., 1.).acos() / PI;
        let x = ((w as f64 * u).floor() as usize).min(w - 1);
        let y = ((h as f64 * v).floor() as usize).min(h - 1);
        let c = e.pixels[y * w + x];
        Ok([f64::from(c[0]), f64::from(c[1]), f64::from(c[2])])
    }
}

// Every overlap uses its actual solid angle, not a nearest bright texel or a
// planar average. Splitting a source cell among bins conserves integrated RGB
// even for non-divisible grids, polar lights and sub-bin HDR sparks.
// Directional visibility and the BRDF are evaluated at each bin's midpoint
// in azimuth and cos(theta). Increasing polar_bins converges angular detail.
fn integrate(
    w: usize,
    h: usize,
    pixels: &[[f32; 4]],
    r: usize,
    rotation: f64,
) -> Result<Vec<Beam>, String> {
    let (cols, rows) = (r * 2, r);
    // At most (input + output - 1) overlaps per axis. Check work before
    // reserving the light list. Loader dimensions and allowed bin sizes bound
    // every product even on 32-bit hosts.
    let limits = crate::resource_limits::current();
    if (w + cols) as u64 * (h + rows) as u64 > limits.max_samples {
        return Err(
            "limit_exceeded: spherical environment integration work exceeds max_samples".into(),
        );
    }
    let new_bytes = rows * cols * std::mem::size_of::<Beam>();
    if (pixels.len() * 16 + new_bytes) as u64 > limits.memory_bytes {
        return Err("limit_exceeded: environment map plus integration directions exceed session memory_bytes".into());
    }
    // The decoded pixels already count toward LIVE. Reserve only the
    // incremental persistent directions against the allocator's current use.
    crate::resource_limits::reserve(new_bytes)?;
    let mut beams = Vec::new();
    beams
        .try_reserve_exact(rows * cols)
        .map_err(|e| e.to_string())?;
    let rotation = rotation.to_radians();
    for by in 0..rows {
        crate::guard::check();
        let t0 = PI * by as f64 / rows as f64;
        let t1 = PI * (by + 1) as f64 / rows as f64;
        let mu = 0.5 * (t0.cos() + t1.cos());
        let rho = (1. - mu * mu).sqrt();
        for bx in 0..cols {
            crate::guard::check();
            let mut li = [0.; 3];
            for y in by * h / rows..((by + 1) * h).div_ceil(rows) {
                // Integer endpoints in a common denominator make every boundary exact.
                let a = PI * (y * rows).max(by * h) as f64 / (h * rows) as f64;
                let b = PI * ((y + 1) * rows).min((by + 1) * h) as f64 / (h * rows) as f64;
                let dmu = 2. * ((a + b) * 0.5).sin() * ((b - a) * 0.5).sin();
                for x in bx * w / cols..((bx + 1) * w).div_ceil(cols) {
                    let x0 = (bx * w).max(x * cols);
                    let x1 = ((bx + 1) * w).min((x + 1) * cols);
                    let omega = TAU * (x1 - x0) as f64 / (w * cols) as f64 * dmu;
                    let p = pixels[y * w + x];
                    if p[3] != 1. || p[..3].iter().any(|v| !v.is_finite() || *v < 0.) {
                        return Err("invalid_environment: every pixel must be opaque finite nonnegative scene-linear radiance".into());
                    }
                    for j in 0..3 {
                        li[j] += f64::from(p[j]) * omega;
                    }
                }
            }
            if li != [0.; 3] {
                let phi = TAU * ((bx as f64 + 0.5) / cols as f64 - 0.5) - rotation;
                let (s, c) = phi.sin_cos();
                beams.push(Beam::Directional {
                    dir: [rho * s, mu, -rho * c],
                    irradiance: li,
                });
            }
        }
    }
    Ok(beams)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_cell_escape_wraps_exact_seam_and_uses_canonical_poles() {
        let env = |rotation_radians: f64| Prepared {
            beams: Vec::new(),
            size: [4, 2],
            polar_bins: 4,
            escape: Some(Escape {
                pixels: (0..8).map(|i| [i as f32, 16. + i as f32, 0., 1.]).collect(),
                rotation_radians,
                max_radiance: [7., 23., 0.],
            }),
        };
        let a = env(0.);
        assert_eq!(a.escape_radiance([0., 0., 1.]).unwrap(), [4., 20., 0.]);
        assert_eq!(a.escape_radiance([-0., 0., 1.]).unwrap(), [4., 20., 0.]);
        // Exact poles have no longitude; avoid sign-zero and rotation-dependent samples.
        for e in [a, env(PI)] {
            assert_eq!(e.escape_radiance([0., 1., -0.]).unwrap(), [0., 16., 0.]);
            assert_eq!(e.escape_radiance([-0., -1., 0.]).unwrap(), [4., 20., 0.]);
        }
        let a = env(PI);
        assert_eq!(a.escape_radiance([0., 0., -1.]).unwrap(), [4., 20., 0.]);
    }
    #[test]
    fn nondivisible_radiance_cells_preserve_rgb_spherical_energy_including_tiny_hot_poles() {
        let (w, h) = (38, 19);
        let mut src = vec![[0., 0., 0., 1.]; w * h];
        for y in 0..h {
            for x in 0..w {
                src[y * w + x] = [
                    ((x * 13 + y * 7) % 29) as f32 * 0.03,
                    ((x * 3 + y * 11) % 17) as f32,
                    0.,
                    1.,
                ];
            }
        }
        src[0][2] = 123456.;
        src[w * h - 1][2] = 654321.;
        // One analytic exact solid angle per *original* finite-area pixel.
        let mut exact = [0.; 3];
        for (y, row) in src.chunks(w).enumerate() {
            let omega = TAU / w as f64
                * ((PI * y as f64 / h as f64).cos() - (PI * (y + 1) as f64 / h as f64).cos());
            for p in row {
                for j in 0..3 {
                    exact[j] += omega * f64::from(p[j]);
                }
            }
        }
        for r in [4, 16, 64] {
            let beams = integrate(w, h, &src, r, 53.).unwrap();
            let mut got = [0.; 3];
            for beam in beams {
                let Beam::Directional { dir, irradiance } = beam else {
                    panic!("not directional")
                };
                assert!((dir.iter().map(|x| x * x).sum::<f64>() - 1.).abs() < 1e-14);
                for j in 0..3 {
                    got[j] += irradiance[j];
                }
            }
            for j in 0..3 {
                assert!(
                    (got[j] / exact[j] - 1.).abs() < 1e-12,
                    "{got:?} vs {exact:?}"
                );
            }
        }
    }
}
