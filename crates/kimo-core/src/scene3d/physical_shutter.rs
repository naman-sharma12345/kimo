//! Full geometry temporal exposure. Every quadrature sample sees its own
//! z-buffer, shadows and source pose; a motion field cannot reveal a surface
//! that was hidden at the center of the exposure.
use super::{holdout, l2s, render_studio, tonemap, Scene3D};
use crate::{
    effects::Frame,
    model::{Clip, Project, Source, Track},
    three_d::Camera,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    #[default]
    Box,
    Triangle,
    Gaussian,
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    #[default]
    Display,
    Radiance,
}

/// The angle and sample count come from the existing scene fields. Phase is
/// the shutter OPEN in degrees relative to the output frame's sample time.
/// Missing phase centers the shutter. Radiance is unassociated linear Rec709
/// (the host converts primaries, never a transfer function or tone map).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhysicalShutter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_degrees: Option<f64>,
    #[serde(default)]
    pub curve: Curve,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
    #[serde(default)]
    pub output: Output,
}

impl PhysicalShutter {
    fn validate(&self) -> Result<(), String> {
        if self
            .phase_degrees
            .is_some_and(|v| !v.is_finite() || !(-720. ..=720.).contains(&v))
        {
            return Err("physical_shutter.phase_degrees must be finite in -720..720".into());
        }
        if self.curve == Curve::Custom {
            if !(2..=64).contains(&self.points.len())
                || self.points[0][0] != 0.
                || self.points.last().unwrap()[0] != 1.
                || self.points.windows(2).any(|p| p[0][0] >= p[1][0])
                || self.points.iter().any(|p| {
                    !p[0].is_finite()
                        || !(0. ..=1.).contains(&p[0])
                        || !p[1].is_finite()
                        || !(0. ..=1e6).contains(&p[1])
                })
                || !self.points.iter().any(|p| p[1] > 0.)
            {
                return Err("physical_shutter.points must be 2..64 strictly ordered [position,weight] points, from 0 to 1, finite weights 0..1e6 and some positive area".into());
            }
        } else if !self.points.is_empty() {
            return Err("physical_shutter.points requires curve=custom".into());
        }
        Ok(())
    }

    /// Exact area and first moment of a piecewise-linear exposure over one
    /// stratum. In particular a narrow custom pulse between nominal midpoint
    /// times is not silently replaced by a box exposure. Sample the mass
    /// centroid, avoiding a bias when the efficiency changes across a bin.
    fn linear_bin(points: &[[f64; 2]], a: f64, b: f64) -> (f64, f64) {
        let (mut m, mut mu) = (0., 0.);
        for q in points.windows(2) {
            let (lo, hi) = (a.max(q[0][0]), b.min(q[1][0]));
            if hi <= lo {
                continue;
            }
            let d = q[1][0] - q[0][0];
            let w = |t: f64| {
                let u = ((t - q[0][0]) / d).clamp(0., 1.);
                q[0][1] * (1. - u) + q[1][1] * u
            };
            let (wl, wh) = (w(lo), w(hi));
            let width = hi - lo;
            let area = width * (wl + wh) * 0.5;
            m += area;
            mu += (lo - a) * area + width * width * (wl + 2. * wh) / 6.;
        }
        (m, if m > 0. { a + mu / m } else { (a + b) * 0.5 })
    }

    fn taps(&self, deg: f64, count: usize, fps: f64) -> Result<Vec<(f64, f64)>, String> {
        self.validate()?;
        if !fps.is_finite()
            || fps <= 0.
            || !deg.is_finite()
            || !(0. < deg && deg <= 720.)
            || !(2..=64).contains(&count)
        {
            return Err(
                "physical shutter needs positive fps, angle (0,720] and 2..64 samples".into(),
            );
        }
        let len = deg / 360. / fps;
        let open = self.phase_degrees.unwrap_or(-deg * 0.5) / 360. / fps;
        let mut taps = Vec::with_capacity(count);
        let normalized;
        let pts: &[[f64; 2]] = match self.curve {
            Curve::Box => &[[0., 1.], [1., 1.]],
            Curve::Triangle => &[[0., 0.], [0.5, 1.], [1., 0.]],
            Curve::Custom => {
                let peak = self.points.iter().map(|p| p[1]).fold(0., f64::max);
                normalized = self
                    .points
                    .iter()
                    .map(|p| [p[0], p[1] / peak])
                    .collect::<Vec<_>>();
                &normalized
            }
            Curve::Gaussian => &[],
        };
        for k in 0..count {
            let (a, b) = (k as f64 / count as f64, (k + 1) as f64 / count as f64);
            let (mass, t) = if self.curve == Curve::Gaussian {
                // Smooth Gaussian, sigma 1/6 shutter. Midpoint quadrature.
                let t = (a + b) * 0.5;
                ((-0.5 * ((t - 0.5) * 6.).powi(2)).exp() * (b - a), t)
            } else {
                Self::linear_bin(pts, a, b)
            };
            if mass > 0. {
                taps.push((open + len * t, mass));
            }
        }
        let sum = taps.iter().map(|p| p.1).sum::<f64>();
        if !sum.is_finite() || sum <= 0. || taps.iter().any(|p| !p.0.is_finite()) {
            return Err(
                "physical shutter has no representable exposure mass or time window".into(),
            );
        }
        for p in &mut taps {
            p.1 /= sum;
        }
        Ok(taps)
    }
}

fn sample_count(sc: &Scene3D) -> usize {
    if sc.blur_samples == 0 {
        8
    } else {
        sc.blur_samples as usize
    }
}

/// Strict opt-in subset. Ray-traced transmission and DOF are not simulated by
/// screen-space approximations in a physical visibility exposure.
pub(super) fn validate_scene(sc: &Scene3D) -> Result<(), String> {
    let Some(sh) = &sc.physical_shutter else {
        return Ok(());
    };
    sh.taps(sc.shutter_deg, sample_count(sc), 24.)?;
    if sc.look != "studio"
        || sc.ao != 0.
        || sc.dof != 0.
        || sc
            .objects
            .iter()
            .any(|o| o.kind != "null" && (o.opacity != 1. || o.catcher))
    {
        return Err("physical shutter requires studio look, ao=dof=0, opaque geometry or depth-only holdouts (no translucent objects or catchers)".into());
    }
    if !matches!(sc.tonemap.as_str(), "" | "neutral" | "aces" | "none")
        || (sh.output == Output::Radiance && sc.tonemap != "none")
    {
        return Err("physical shutter radiance requires tonemap=none (unclipped output); display allows neutral, aces or none".into());
    }
    if !(-8. ..=8.).contains(&sc.exposure)
        || !(0. ..=1e6).contains(&sc.env)
        || !(0. ..=1e6).contains(&sc.shadow_soft)
        || !sc.ambient.iter().all(|v| (0. ..=64.).contains(v))
        || sc.lights.iter().any(|l| {
            !matches!(l.kind.as_str(), "directional" | "point")
                || !l
                    .dir
                    .iter()
                    .chain(l.pos.iter())
                    .all(|v| v.is_finite() && v.abs() <= 1e6)
                || (l.kind == "directional" && l.dir.iter().map(|v| v * v).sum::<f64>() < 1e-24)
                || !(0. ..=1e6).contains(&l.intensity)
                || !l.color.iter().all(|v| (0. ..=64.).contains(v))
        })
        || sc.objects.iter().any(|o| {
            !o.color
                .iter()
                .chain(o.emissive.iter())
                .all(|v| (0. ..=64.).contains(v))
                || !(0. ..=1.).contains(&o.rough)
                || !(0. ..=1.).contains(&o.metal)
        })
    {
        return Err("physical shutter requires finite bounded nonnegative materials/lights, exposure -8..8 and roughness/metal 0..1".into());
    }
    holdout::validate(sc)
}

pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    fn walk(p: &Project, tracks: &[Track]) -> Result<(), String> {
        for c in tracks.iter().flat_map(|t| &t.clips) {
            match &c.source {
                Source::Scene3D(sc) if sc.physical_shutter.is_some() => {
                    validate_scene(sc).map_err(|e| format!("clip {}: {e}", c.id))?;
                    if c.effects
                        .iter()
                        .any(|e| crate::ec_bridge::reads_aux(&e.kind))
                    {
                        return Err(format!("clip {}: single-time native auxiliary channels cannot label physical shutter-integrated geometry; render separate sharp passes",c.id));
                    }
                    let sh = sc.physical_shutter.as_ref().unwrap();
                    sh.taps(sc.shutter_deg, sample_count(sc), p.fps)?;
                    if sh.output == Output::Radiance
                        && (!p.color_pipeline.enabled
                            || p.color_pipeline.is_reference_display_master())
                    {
                        return Err(format!("clip {}: physical shutter radiance requires managed working-linear color, not a direct reference-display master",c.id));
                    }
                    if c.posterize_fps != 0.
                        || c.time_remap.is_some()
                        || c.speed_curve.is_some()
                        || c.analytic_speed_curve.is_some()
                        || c.speed != 1.
                        || c.in_point != 0.
                    {
                        return Err(format!("clip {}: physical shutter supports native normal/reverse/freeze clocks, not posterize or media-time conform",c.id));
                    }
                    if !c.start.is_finite() || !c.duration.is_finite() || c.duration <= 0. {
                        return Err(format!(
                            "clip {}: physical shutter requires finite active interval",
                            c.id
                        ));
                    }
                    if let crate::model::TimeMode::Freeze { at } = &c.time_mode {
                        if !at.is_finite() || *at < 0. {
                            return Err(format!(
                                "clip {}: invalid physical shutter freeze clock",
                                c.id
                            ));
                        }
                    }
                }
                Source::Precomp { tracks, .. } => walk(p, tracks)?,
                _ => {}
            }
        }
        Ok(())
    }
    walk(p, &p.tracks)?;
    for seq in p.editorial.sequences.values() {
        walk(p, &seq.tracks)?;
    }
    Ok(())
}

pub(crate) fn project_has_physical_shutter(p: &Project) -> bool {
    fn tracks_have(tracks: &[Track]) -> bool {
        tracks
            .iter()
            .flat_map(|t| &t.clips)
            .any(|c| match &c.source {
                Source::Scene3D(sc) => sc.physical_shutter.is_some(),
                Source::Precomp { tracks, .. } => tracks_have(tracks),
                _ => false,
            })
    }
    fn declaration(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                m.get("physical_shutter").is_some_and(|v| !v.is_null())
                    || m.values().any(declaration)
            }
            serde_json::Value::Array(a) => a.iter().any(declaration),
            _ => false,
        }
    }
    tracks_have(&p.tracks)
        || p.editorial
            .sequences
            .values()
            .any(|s| tracks_have(&s.tracks))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(declaration)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(declaration)
        })
        || p.hooks.values().flatten().any(|h| declaration(&h.args))
}

/// Sequentially re-rasterize each shutter sample. Samples outside a clip are
/// transparent, *not* clamped and not renormalized. Use premultiplied radiance
/// from the actual visibility raster (including SSAA), no sRGB or per-fragment
/// nonlinear mapping before integration. F64 accumulation also bounds drift
/// on bright HDR emitters; one sample Frame exists at a time.
pub(super) fn render(
    sc: &Scene3D,
    f: &mut Frame,
    fps: f64,
    pose_at: impl Fn(f64) -> Option<(f64, Camera)>,
) -> Result<(), String> {
    validate_scene(sc)?;
    let sh = sc
        .physical_shutter
        .as_ref()
        .ok_or("missing physical shutter")?;
    let taps = sh.taps(sc.shutter_deg, sample_count(sc), fps)?;
    crate::guard::reserve(super::workspace_bytes(sc, f.w, f.h));
    let mut acc = vec![0f64; f.d.len()];
    let mut sample = Frame::new(f.w, f.h);
    for (off, w) in taps {
        crate::guard::check();
        let Some((t, cam)) = pose_at(off) else {
            continue;
        };
        holdout::validate_camera_time(t, &cam)?;
        crate::guard::reserve(holdout::sample_workspace_bytes(sc, f.w, f.h));
        sample.d.fill(0.);
        render_studio(sc, &mut sample, t, &cam, None, true);
        for (i, (a, b)) in acc.iter_mut().zip(&sample.d).enumerate() {
            if i % 262144 == 0 {
                crate::guard::check();
            }
            if !b.is_finite() {
                return Err("nonfinite physical shutter raster radiance".into());
            }
            *a += w * (*b as f64);
        }
    }
    for (i, (dst, src)) in f.d.chunks_exact_mut(4).zip(acc.chunks_exact(4)).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        dst.fill(0.);
        let a = src[3];
        if a <= 0. {
            continue;
        }
        let rgb = [src[0] / a, src[1] / a, src[2] / a];
        let rgb = match sh.output {
            Output::Radiance => rgb.map(|v| v as f32),
            Output::Display => tonemap(&sc.tonemap, rgb).map(|v| l2s(v as f32)),
        };
        if !rgb.iter().all(|v| v.is_finite()) {
            return Err("nonfinite physical shutter resolved radiance".into());
        }
        dst[..3].copy_from_slice(&rgb);
        dst[3] = a.min(1.) as f32;
    }
    Ok(())
}

pub(crate) fn render_timeline(
    p: &Project,
    c: &Clip,
    sc: &Scene3D,
    f: &mut Frame,
    lt: f64,
) -> Result<bool, String> {
    let sh = sc
        .physical_shutter
        .as_ref()
        .ok_or("missing physical shutter")?;
    render(sc, f, p.fps, |off| {
        let local = lt + off;
        if !(0. ..c.duration).contains(&local) {
            return None;
        }
        // Re-evaluate the procedural source clock whereas the virtual
        // camera stays on composition time (including a frozen object).
        Some((
            c.display_time_at_fps(local, p.fps),
            Camera::from_props(&p.camera, c.start + local),
        ))
    })?;
    Ok(sh.output == Output::Radiance)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_pulse_between_grid_midpoints_is_not_lost() {
        let sh = PhysicalShutter {
            curve: Curve::Custom,
            points: vec![[0., 0.], [0.04, 0.], [0.05, 1.], [0.06, 0.], [1., 0.]],
            phase_degrees: Some(0.),
            output: Output::Display,
        };
        let t = sh.taps(360., 2, 1.).unwrap();
        assert_eq!(t.len(), 1);
        assert!((t[0].0 - 0.05).abs() < 1e-14 && (t[0].1 - 1.).abs() < 1e-14);
    }
    #[test]
    fn triangle_subdivision_centroid_and_relative_exposure() {
        let sh = PhysicalShutter {
            curve: Curve::Triangle,
            phase_degrees: Some(0.),
            ..Default::default()
        };
        let taps = sh.taps(360., 2, 1.).unwrap();
        assert!((taps[0].0 - 1. / 3.).abs() < 1e-14);
        assert!((taps[1].0 - 2. / 3.).abs() < 1e-14);
        assert!((taps[0].1 - 0.5).abs() < 1e-14 && (taps[1].1 - 0.5).abs() < 1e-14);
    }
}
