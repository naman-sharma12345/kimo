//! Motion-compensated temporal noise reduction from real adjacent source
//! frames, not same-position temporal averaging. Dense bidirectional
//! pyramidal LK proposes correspondences; roundtrip, alpha, linear-light
//! patch residual and ambiguous-displacement tests conservatively decide
//! whether to use each. No rebuilt occluded detail or guarantee of ground
//! truth optical flow. Untrusted pixels retain the current frame exactly.
use crate::{
    effects::{Frame, Params},
    model::{Clip, Effect, Project, Source, Track},
    render::Cache,
};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) const KIND: &str = "tracked_temporal_denoise";

#[derive(Clone, Copy, Debug)]
struct Settings {
    amount: f64,
    noise_floor: f64,
    relative_noise: f64,
    fb_tolerance: f64,
    max_motion: f64,
    alpha_tolerance: f64,
    quality: usize,
}
impl Settings {
    fn from_params(p: &Params, t: f64) -> Result<Self, String> {
        let get = |name: &str, default: f64, min: f64, max: f64| -> Result<f64, String> {
            let v = p.get(name).map_or(default, |v| v.at(t));
            if !v.is_finite() || !(min..=max).contains(&v) {
                Err(format!(
                    "tracked temporal denoise: {name} must be finite in {min}..{max}"
                ))
            } else {
                Ok(v)
            }
        };
        let quality = get("quality", 4., 4., 6.)?;
        if quality.fract() != 0. {
            return Err("tracked temporal denoise quality must be an integer 4..6".into());
        }
        Ok(Self {
            amount: get("amount", 0.8, 0., 1.)?,
            noise_floor: get("noise_floor", 0.01, 1e-6, 2.)?,
            relative_noise: get("relative_noise", 0.08, 0., 1.)?,
            fb_tolerance: get("fb_tolerance", 1.5, 0.1, 4.)?,
            max_motion: get("max_motion", 64., 1., 256.)?,
            alpha_tolerance: get("alpha_tolerance", 0.1, 0., 0.25)?,
            quality: quality as usize,
        })
    }
}
fn check_source(p: &Project, c: &Clip, historical: bool) -> Result<(), String> {
    let Source::Media { asset } = &c.source else {
        return Err("tracked temporal denoise requires direct video media with actual adjacent frames, not stills, generated layers or adjustment graphs".into());
    };
    let a = p
        .assets
        .get(asset)
        .ok_or("tracked temporal denoise source media is missing")?;
    if a.width == 0
        || a.height == 0
        || a.fps <= 0.
        || !a.fps.is_finite()
        || crate::render::is_still_path(&a.path)
        || a.path.to_ascii_lowercase().ends_with(".kimopx")
        || c.props
            .get("audio_only")
            .is_some_and(|v| v.base != 0. || !v.keys.is_empty() || !v.expr.is_empty())
    {
        return Err(
            "tracked temporal denoise requires actual video picture samples (no stills/audio-only)"
                .into(),
        );
    }
    if c.speed != 1.
        || c.speed_curve.is_some()
        || c.analytic_speed_curve.is_some()
        || c.time_remap.is_some()
        || !matches!(c.time_mode, crate::model::TimeMode::Normal)
        || c.posterize_fps != 0.
        || crate::reframe::active(c)
        || c.props
            .get("flow_blur")
            .is_some_and(|v| v.base != 0. || !v.keys.is_empty() || !v.expr.is_empty())
    {
        return Err("tracked temporal denoise requires normal source playback (no retime, posterize, reframe or flow blur); denoise the source before retiming".into());
    }
    // These properties are part of a decoded source's fixed geometry or
    // interpretation. Their native decoder reads a static base. Never
    // advertise temporal reprojection across animated/ignored declarations.
    for name in ["input_transfer", "input_gamut", "fit"] {
        if c.props
            .get(name)
            .is_some_and(|v| !v.base.is_finite() || !v.keys.is_empty() || !v.expr.is_empty())
        {
            return Err(format!(
                "tracked temporal denoise requires static source interpretation ({name})"
            ));
        }
    }
    let source_control = |name: &str| {
        matches!(
            name,
            "input_transfer"
                | "input_gamut"
                | "fit"
                | "flow_blur"
                | "audio_only"
                | "reframe_x"
                | "reframe_y"
        )
    };
    if !historical
        && (p
            .links
            .iter()
            .any(|l| l.clip_id == c.id && l.effect_id.is_none() && source_control(&l.property))
            || p.expr_scripts
                .iter()
                .any(|l| l.clip_id == c.id && l.effect_id.is_none() && source_control(&l.property)))
    {
        return Err("tracked temporal denoise source interpretation and temporal geometry cannot be linked or expression-script driven".into());
    }
    if !historical
        && (!p.v10()
            || !p.color_pipeline.enabled
            || p.color_pipeline.is_reference_display_master()
            || p.frame_blend_conform
            || p.adaptive_denoise
            || p.width < 16
            || p.height < 16)
    {
        return Err("tracked temporal denoise requires current managed scene-linear video (at least 16x16), without frame-blend conform or legacy adaptive denoise".into());
    }
    Ok(())
}
fn check_effect(
    p: &Project,
    c: &Clip,
    i: usize,
    e: &Effect,
    historical: bool,
) -> Result<(), String> {
    check_source(p, c, historical)?;
    if !e.strings.is_empty() {
        return Err("tracked temporal denoise uses an exact unmasked source effect; no layer bindings, masks or domain wrappers".into());
    }
    if c.effects[..i].iter().any(|x| {
        !matches!(x.kind.as_str(), "grade" | "color_wheels" | "hsl") || !x.strings.is_empty()
    }) {
        return Err("tracked temporal denoise must precede spatial, temporal and alpha-changing effects; a color-only unmasked prefix is supported".into());
    }
    // Workload is static and every base/key value is validated. Expressions
    // on these controls are intentionally refused; no runtime time surprise.
    const PARAMS: &[&str] = &[
        "amount",
        "noise_floor",
        "relative_noise",
        "fb_tolerance",
        "max_motion",
        "alpha_tolerance",
        "quality",
    ];
    if e.params.iter().any(|(k, v)| {
        !PARAMS.contains(&k.as_str())
            || !v.expr.is_empty()
            || (k == "quality" && !v.keys.is_empty())
    }) {
        return Err("tracked temporal denoise accepts only listed controls; expressions and animated quality are not supported".into());
    }
    Settings::from_params(&e.params, 0.)?;
    for (name, value) in &e.params {
        // Validate base even when keys would fully hide it and each authored
        // key independently, with all other controls at defaults.
        let validate = |v: f64| -> Result<(), String> {
            let one = BTreeMap::from([(name.clone(), crate::keyframe::Prop::new(v))]);
            Settings::from_params(&one, 0.).map(|_| ())
        };
        validate(value.base)?;
        for key in &value.keys {
            validate(key.v)?;
        }
    }
    if !historical
        && (p
            .links
            .iter()
            .any(|l| l.clip_id == c.id && l.effect_id.as_deref() == Some(e.id.as_str()))
            || p.expr_scripts
                .iter()
                .any(|l| l.clip_id == c.id && l.effect_id.as_deref() == Some(e.id.as_str())))
    {
        return Err(
            "tracked temporal denoise controls cannot be linked or expression-script driven".into(),
        );
    }
    Ok(())
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    fn walk(p: &Project, ts: &[Track], historical: bool) -> Result<(), String> {
        for c in ts.iter().flat_map(|t| &t.clips) {
            for (i, e) in c.effects.iter().enumerate().filter(|(_, e)| e.kind == KIND) {
                check_effect(p, c, i, e, historical)?;
            }
            if let Source::Precomp { tracks, .. } = &c.source {
                walk(p, tracks, historical)?;
            }
        }
        Ok(())
    }
    walk(p, &p.tracks, false)?;
    for seq in p.editorial.sequences.values() {
        walk(p, &seq.tracks, false)?;
    }
    for rev in p
        .editorial
        .sequence_versions
        .values()
        .flat_map(|v| v.values())
    {
        crate::guard::check();
        for seq in rev.sources.values() {
            walk(p, &seq.tracks, true)?;
        }
    }
    Ok(())
}
pub(crate) fn project_has_effect(p: &Project) -> bool {
    fn tracks(ts: &[Track]) -> bool {
        ts.iter().flat_map(|t| &t.clips).any(|c| {
            c.effects.iter().any(|e| e.kind == KIND)
                || matches!(&c.source,Source::Precomp{tracks:n,..} if tracks(n))
        })
    }
    fn declares(v: &Value) -> bool {
        match v {
            Value::String(s) => s == KIND,
            Value::Array(a) => a.iter().any(declares),
            Value::Object(m) => m.values().any(declares),
            _ => false,
        }
    }
    tracks(&p.tracks)
        || p.editorial.sequences.values().any(|s| tracks(&s.tracks))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .flat_map(|v| v.sources.values())
            .any(|s| tracks(&s.tracks))
        || p.templates.iter().any(|t| {
            t.ops.iter().any(declares)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(declares)
        })
        || p.hooks.values().flatten().any(|h| declares(&h.args))
}
fn check_frame(f: &Frame, w: usize, h: usize) -> Result<(), String> {
    if (f.w, f.h) != (w, h)
        || f.d.len()
            != w.checked_mul(h)
                .and_then(|n| n.checked_mul(4))
                .ok_or("denoise frame size overflow")?
    {
        return Err("tracked temporal denoise source raster mismatch".into());
    }
    for (i, p) in f.d.chunks_exact(4).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if !(0.0..=1.0).contains(&p[3]) || p[..3].iter().any(|v| !v.is_finite()) {
            return Err(format!(
                "tracked temporal denoise source nonfinite RGB or invalid alpha at pixel {i}"
            ));
        }
    }
    Ok(())
}
fn guide(f: &Frame, pw: usize, ph: usize, luma: [f64; 3]) -> Vec<f32> {
    let mut g = vec![0.; pw * ph];
    crate::par::rows_mut(&mut g, pw, |y, row| {
        crate::guard::check();
        let sy = y.min(f.h - 1);
        for (x, value) in row.iter_mut().enumerate() {
            let p = &f.d[(sy * f.w + x.min(f.w - 1)) * 4..];
            if p[3] == 0. {
                continue;
            }
            // Exposure-compress only the guide, never the delivered light.
            // Signed asinh is monotonic and retains dark contrast and HDR;
            // associated RGB excludes hidden zero-alpha colors.
            let lum = (0..3).map(|j| f64::from(p[j]) * luma[j]).sum::<f64>() * f64::from(p[3]);
            *value = (4. * lum).asinh() as f32;
        }
    });
    g
}
#[derive(Debug)]
struct Flow {
    dx: Vec<f32>,
    dy: Vec<f32>,
    w: usize,
    h: usize,
}
impl Flow {
    fn estimate(
        a: &[f32],
        b: &[f32],
        pw: usize,
        ph: usize,
        quality: usize,
    ) -> Result<Self, String> {
        let (dx, dy, w, h) = crate::flow::flow_gray(a, b, pw, ph, quality)?;
        if (w, h) != (pw / 2, ph / 2) || dx.len() != w * h || dy.len() != w * h {
            return Err("tracked temporal denoise flow raster mismatch".into());
        }
        Ok(Self { dx, dy, w, h })
    }
    fn at(&self, x: f64, y: f64) -> Option<[f64; 2]> {
        // The guide averages the exact full-res pair (2i,2i+1), whose
        // center is 2i+0.5 in pixel-index coordinates. Only the guide's
        // outer half cell is extended; picture sampling never clamps.
        let sx = ((x - 0.5) * 0.5).clamp(0., (self.w - 1) as f64);
        let sy = ((y - 0.5) * 0.5).clamp(0., (self.h - 1) as f64);
        let v = [
            2. * bil(&self.dx, self.w, self.h, sx, sy),
            2. * bil(&self.dy, self.w, self.h, sx, sy),
        ];
        v.iter().all(|v| v.is_finite()).then_some(v)
    }
}
fn bil(d: &[f32], w: usize, h: usize, x: f64, y: f64) -> f64 {
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (u, v) = (x - x0 as f64, y - y0 as f64);
    let a = f64::from(d[y0 * w + x0]);
    let b = f64::from(d[y0 * w + x1]);
    let c = f64::from(d[y1 * w + x0]);
    let e = f64::from(d[y1 * w + x1]);
    (1. - v) * ((1. - u) * a + u * b) + v * ((1. - u) * c + u * e)
}
fn sample(f: &Frame, x: f64, y: f64) -> Option<[f64; 4]> {
    if !x.is_finite()
        || !y.is_finite()
        || !(0.0..=(f.w - 1) as f64).contains(&x)
        || !(0.0..=(f.h - 1) as f64).contains(&y)
    {
        return None;
    }
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(f.w - 1), (y0 + 1).min(f.h - 1));
    let (u, v) = (x - x0 as f64, y - y0 as f64);
    let mut p = [0.; 4];
    for (xx, yy, k) in [
        (x0, y0, (1. - u) * (1. - v)),
        (x1, y0, u * (1. - v)),
        (x0, y1, (1. - u) * v),
        (x1, y1, u * v),
    ] {
        let at = (yy * f.w + xx) * 4;
        let a = f64::from(f.d[at + 3]) * k;
        if a == 0. {
            continue;
        }
        for j in 0..3 {
            p[j] += f64::from(f.d[at + j]) * a;
        }
        p[3] += a;
    }
    if p[3] > 0. {
        for j in 0..3 {
            p[j] /= p[3];
        }
    }
    Some(p)
}
fn pixel(f: &Frame, x: usize, y: usize) -> [f64; 4] {
    let i = (y * f.w + x) * 4;
    std::array::from_fn(|j| f64::from(f.d[i + j]))
}
fn alpha_ok(a: f64, b: f64, tol: f64) -> bool {
    (a == 0.) == (b == 0.) && (a - b).abs() <= tol * a.max(b)
}
fn residual(a: [f64; 4], b: [f64; 4], s: Settings) -> Option<f64> {
    if !alpha_ok(a[3], b[3], s.alpha_tolerance) {
        return None;
    }
    if a[3] == 0. {
        return Some(0.);
    }
    let sum = (0..3)
        .map(|j| {
            let sigma = s.noise_floor + s.relative_noise * a[j].abs().max(b[j].abs());
            ((a[j] - b[j]) / sigma).powi(2)
        })
        .sum::<f64>()
        / 3.;
    sum.is_finite().then_some(sum)
}
fn patch(
    cur: &Frame,
    nb: &Frame,
    x: usize,
    y: usize,
    d: [f64; 2],
    s: Settings,
) -> Option<(f64, [f64; 4])> {
    let a = pixel(cur, x, y);
    if a[3] == 0. {
        return None;
    }
    let b = sample(nb, x as f64 + d[0], y as f64 + d[1])?;
    let center = residual(a, b, s)?;
    if center > 9. {
        return None;
    }
    let mut sum = center;
    let mut n = 1;
    for (ox, oy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
        let (xx, yy) = (x as i64 + ox, y as i64 + oy);
        if xx < 0 || yy < 0 || xx >= cur.w as i64 || yy >= cur.h as i64 {
            continue;
        }
        let q = sample(nb, xx as f64 + d[0], yy as f64 + d[1])?;
        let p = pixel(cur, xx as usize, yy as usize);
        let z = residual(p, q, s)?;
        if z > 16. {
            return None;
        }
        if p[3] > 0. {
            sum += z;
            n += 1;
        }
    }
    if n < 3 {
        return None;
    }
    let score = sum / n as f64;
    (score <= 9.).then_some((score, b))
}
fn candidate(
    cur: &Frame,
    nb: &Frame,
    f: &Flow,
    b: &Flow,
    x: usize,
    y: usize,
    s: Settings,
) -> Option<([f64; 3], f64)> {
    let a = pixel(cur, x, y);
    if a[3] == 0. {
        return None;
    }
    let d = f.at(x as f64, y as f64)?;
    let (tx, ty) = (x as f64 + d[0], y as f64 + d[1]);
    let mag = d[0].hypot(d[1]);
    if mag > s.max_motion
        || !(0.0..=(cur.w - 1) as f64).contains(&tx)
        || !(0.0..=(cur.h - 1) as f64).contains(&ty)
    {
        return None;
    }
    let rev = b.at(tx, ty)?;
    let err = (d[0] + rev[0]).hypot(d[1] + rev[1]);
    if err >= s.fb_tolerance {
        return None;
    }
    let (score, q) = patch(cur, nb, x, y, d, s)?;
    // An observable displacement should improve local fit over a static
    // alternative. Repeated/flat patterns may be intrinsically ambiguous;
    // don't invent confident nonzero correspondence from regularization.
    if mag > 0.75 {
        if let Some((still, _)) = patch(cur, nb, x, y, [0., 0.], s) {
            if score > 0.9 * still {
                return None;
            }
        }
    }
    let conf =
        (1. - (err / s.fb_tolerance).powi(2)) * (-0.25 * score).exp() * (q[3] / a[3]).min(1.);
    let weight = s.amount * conf;
    if weight <= 0. || !weight.is_finite() {
        return None;
    }
    Some(([q[0], q[1], q[2]], weight))
}
fn contribute(
    cur: &Frame,
    nb: &Frame,
    f: &Flow,
    b: &Flow,
    acc: &mut [[f64; 4]],
    s: Settings,
) -> bool {
    // Require a meaningful share of visible same-frame support, preventing
    // isolated false correspondences across a global hard cut. This is a
    // conservative similarity refusal, not a perfect scene-cut classifier.
    let step = (cur.w.min(cur.h) / 32).max(1);
    let (mut visible, mut accepted) = (0usize, 0usize);
    for y in (0..cur.h).step_by(step) {
        crate::guard::check();
        for x in (0..cur.w).step_by(step) {
            if pixel(cur, x, y)[3] > 0. {
                visible += 1;
                if candidate(cur, nb, f, b, x, y, s).is_some() {
                    accepted += 1;
                }
            }
        }
    }
    if visible == 0 || accepted.saturating_mul(8) < visible {
        return false;
    }
    crate::par::rows_mut(acc, cur.w, |y, row| {
        crate::guard::check();
        for (x, v) in row.iter_mut().enumerate() {
            if let Some((q, w)) = candidate(cur, nb, f, b, x, y, s) {
                for j in 0..3 {
                    v[j] += w * q[j];
                }
                v[3] += w;
            }
        }
    });
    true
}
fn accumulate(
    cur: &Frame,
    nb: &Frame,
    guide_cur: &[f32],
    pw: usize,
    ph: usize,
    luma: [f64; 3],
    acc: &mut [[f64; 4]],
    s: Settings,
) -> Result<bool, String> {
    check_frame(nb, cur.w, cur.h)?;
    if nb.d == cur.d {
        return Ok(false);
    } // duplicate source/conform frame adds no independent observation
    let g = guide(nb, pw, ph, luma);
    let f = Flow::estimate(guide_cur, &g, pw, ph, s.quality)?;
    let b = Flow::estimate(&g, guide_cur, pw, ph, s.quality)?;
    drop(g);
    Ok(contribute(cur, nb, &f, &b, acc, s))
}
fn initial(f: &Frame) -> Vec<[f64; 4]> {
    f.d.chunks_exact(4)
        .map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2]), 1.])
        .collect()
}
fn finish(f: &mut Frame, acc: Vec<[f64; 4]>) {
    for (i, (p, v)) in f.d.chunks_exact_mut(4).zip(acc).enumerate() {
        if i % 65536 == 0 {
            crate::guard::check();
        }
        if v[3] > 1.0 {
            for j in 0..3 {
                p[j] = (v[j] / v[3]) as f32;
            }
        }
        // Alpha and all untouched/hidden pixels stay bit-identical.
    }
}
/// Neighbour times on the same clip-local project-rate sample phase.
/// The clip is half-open: its duration is never a neighbour sample.
/// Floating arithmetic (e.g. (4/24)+(1/24) < 5/24 by one ULP)
/// and subtraction of a distant placement must not request the
/// exclusive out-picture or lose the exact inclusive first picture.
fn neighbour_times(lt: f64, duration: f64, start: f64, fps: f64) -> [Option<f64>; 2] {
    let dt = 1. / fps;
    let roundoff = 8.
        * f64::EPSILON
        * lt.abs()
            .max(duration.abs())
            .max(start.abs())
            .max((start + lt).abs())
            .max((start + duration).abs())
            .max(1.);
    [lt - dt, lt + dt].map(|t| {
        let t = if t.abs() <= roundoff { 0. } else { t };
        (t >= 0. && t < duration - roundoff).then_some(t)
    })
}

pub(crate) fn apply(
    p: &Project,
    c: &Clip,
    index: usize,
    params: &Params,
    strings: &BTreeMap<String, String>,
    lt: f64,
    cache: &Cache,
    f: &mut Frame,
) -> Result<(), String> {
    if index >= c.effects.len() || c.effects[index].kind != KIND || !strings.is_empty() {
        return Err("tracked temporal denoise requires actual source effect identity".into());
    }
    check_effect(p, c, index, &c.effects[index], false)?;
    let s = Settings::from_params(params, lt)?;
    if s.amount == 0. {
        return Ok(());
    } // exact no-read identity
    check_frame(f, p.width as usize, p.height as usize)?;
    if !lt.is_finite() || !p.fps.is_finite() || p.fps <= 0. {
        return Err("invalid temporal denoise source clock".into());
    }
    let targets = neighbour_times(lt, c.duration, c.start, p.fps);
    if targets.iter().all(Option::is_none) {
        return Ok(());
    }
    let (pw, ph) = (f.w.div_ceil(2) * 2, f.h.div_ceil(2) * 2);
    let bytes = pw
        .checked_mul(ph)
        .and_then(|n| n.checked_mul(96))
        .ok_or("tracked temporal denoise workspace overflow")?;
    crate::resource_limits::reserve(bytes)?;
    let luma = crate::color::managed::luma_weights(p.color_pipeline.working_gamut as usize);
    let g = guide(f, pw, ph, luma);
    let mut acc = initial(f);
    for target in targets.into_iter().flatten() {
        crate::guard::check();
        // Real exact source/grade prefix at neighbouring composition
        // clock. Existing bounded temporal resolver pins the same actual
        // prepared media/proxy and respects original hash pinning.
        let nb = crate::render::render_effect_prefix(p, c, target, index, cache)?;
        accumulate(f, &nb, &g, pw, ph, luma, &mut acc, s)?;
    }
    finish(f, acc);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_half_open_neighbours_keep_real_first_and_never_read_out_point() {
        for fps in [24., 25., 24000. / 1001., 30000. / 1001., 60.] {
            let duration = 5. / fps;
            for start in [0., 1., 86_399.] {
                let first = (start + 1. / fps) - start;
                let last = (start + 4. / fps) - start;
                let first_adjacent = neighbour_times(first, duration, start, fps);
                assert_eq!(first_adjacent[0], Some(0.), "{fps}, {start}");
                assert!(first_adjacent[1].is_some());
                let last_adjacent = neighbour_times(last, duration, start, fps);
                assert!(last_adjacent[0].is_some());
                assert_eq!(last_adjacent[1], None, "{fps}, {start}");
                let sub = neighbour_times(1. / fps + 0.0003, duration, start, fps);
                assert!((sub[0].unwrap() - 0.0003).abs() < 1e-12);
            }
        }
    }
    fn settings() -> Settings {
        Settings {
            amount: 1.,
            noise_floor: 0.025,
            relative_noise: 0.08,
            fb_tolerance: 2.,
            max_motion: 16.,
            alpha_tolerance: 0.1,
            quality: 4,
        }
    }
    fn constant(w: usize, h: usize, x: f32, y: f32) -> Flow {
        Flow {
            dx: vec![x * 0.5; w / 2 * h / 2],
            dy: vec![y * 0.5; w / 2 * h / 2],
            w: w / 2,
            h: h / 2,
        }
    }
    fn texture(x: f64, y: f64) -> f64 {
        0.40 + 0.14 * (x * 0.27).sin()
            + 0.12 * (y * 0.31).cos()
            + 0.08 * (x * 0.22 + y * 0.17).sin()
    }
    fn noisy(w: usize, h: usize, shift: f64, seed: u32, amplitude: f64) -> Frame {
        let mut f = Frame::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let mut hsh = (i as u32).wrapping_mul(0x9e3779b9) ^ seed.wrapping_mul(0x85ebca6b);
                hsh ^= hsh >> 16;
                hsh = hsh.wrapping_mul(0x7feb352d);
                hsh ^= hsh >> 15;
                let n = (f64::from(hsh & 0xffff) / 65535. - 0.5) * 2. * amplitude;
                let v = texture(x as f64 - shift, y as f64) + n;
                f.d[i * 4..i * 4 + 4].copy_from_slice(&[
                    v as f32,
                    (v * 0.8) as f32,
                    (v * 1.3) as f32,
                    1.,
                ]);
            }
        }
        f
    }
    fn mse(f: &Frame) -> f64 {
        let mut error = 0.;
        let mut n = 0;
        for y in 8..f.h - 8 {
            for x in 10..f.w - 10 {
                let i = (y * f.w + x) * 4;
                error += (f64::from(f.d[i]) - texture(x as f64, y as f64)).powi(2);
                n += 1;
            }
        }
        error / n as f64
    }
    #[test]
    fn associated_subpixel_sampling_never_reads_hidden_transparent_rgb() {
        let f = Frame {
            w: 2,
            h: 2,
            d: vec![
                4., -2., 0., 1., 1e20, 1e20, 1e20, 0., 4., -2., 0., 1., -1e20, 1e20, 1e20, 0.,
            ],
        };
        assert_eq!(sample(&f, 0.5, 0.5), Some([4., -2., 0., 0.5]));
        assert!(sample(&f, -0.001, 0.).is_none());
    }
    #[test]
    fn true_signed_correspondence_and_roundtrip_occlusion_gate() {
        let c = noisy(64, 48, 0., 11, 0.);
        let mut n = noisy(64, 48, 2., 17, 0.);
        let fwd = constant(64, 48, 2., 0.);
        let back = constant(64, 48, -2., 0.);
        let s = settings();
        let (rgb, w) = candidate(&c, &n, &fwd, &back, 20, 20, s)
            .expect("analytic exact displacement must be accepted");
        let original = pixel(&c, 20, 20);
        assert!((rgb[0] - original[0]).abs() < 1e-7 && w > 0.99);
        assert!(
            candidate(&c, &n, &fwd, &constant(64, 48, 2., 0.), 20, 20, s).is_none(),
            "invalid roundtrip"
        );
        assert!(
            candidate(&c, &n, &fwd, &back, 62, 20, s).is_none(),
            "off-frame target"
        );
        let j = (20 * 64 + 22) * 4;
        n.d[j..j + 4].copy_from_slice(&[9., -2., 3., 1.]);
        assert!(
            candidate(&c, &n, &fwd, &back, 20, 20, s).is_none(),
            "photometric occlusion despite claimed vector"
        );
        n.d[j..j + 4].copy_from_slice(&[original[0] as f32, 0., 0., 0.]);
        assert!(
            candidate(&c, &n, &fwd, &back, 20, 20, s).is_none(),
            "alpha discontinuity"
        );
    }
    #[test]
    fn exact_reprojection_reduces_noise_but_does_not_change_rejected_pixels() {
        let mut c = noisy(64, 48, 0., 11, 0.025);
        let n = noisy(64, 48, 2., 17, 0.025);
        let s = settings();
        let mut acc = initial(&c);
        let baseline = mse(&c);
        let corner = pixel(&c, 63, 20);
        assert!(contribute(
            &c,
            &n,
            &constant(64, 48, 2., 0.),
            &constant(64, 48, -2., 0.),
            &mut acc,
            s
        ));
        finish(&mut c, acc);
        assert!(mse(&c) < 0.85 * baseline, "{} vs {baseline}", mse(&c));
        assert_eq!(pixel(&c, 63, 20), corner);
        assert!(c.d.chunks_exact(4).all(|p| p[3] == 1.));
    }
    #[test]
    fn actual_bidirectional_dense_solver_aligns_moving_textured_noisy_plate() {
        let (w, h) = (80, 64);
        let _quality = crate::quality::enter_frame(true, h, true, 0);
        let mut c = noisy(w, h, 0., 11, 0.018);
        let n = noisy(w, h, 2., 17, 0.018);
        let s = settings();
        let luma = crate::color::managed::luma_weights(0);
        let g = guide(&c, w, h, luma);
        let gn = guide(&n, w, h, luma);
        let f = Flow::estimate(&g, &gn, w, h, s.quality).unwrap();
        let b = Flow::estimate(&gn, &g, w, h, s.quality).unwrap();
        let mut xs = Vec::new();
        for y in 14..h - 14 {
            for x in 14..w - 14 {
                xs.push(f.at(x as f64, y as f64).unwrap()[0]);
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        assert!(
            (xs[xs.len() / 2] - 2.).abs() < 0.75,
            "median actual flow {}",
            xs[xs.len() / 2]
        );
        let baseline = mse(&c);
        let mut acc = initial(&c);
        assert!(
            contribute(&c, &n, &f, &b, &mut acc, s),
            "actual correspondences accepted"
        );
        finish(&mut c, acc);
        assert!(
            mse(&c) < 0.9 * baseline,
            "actual tracked noise {} vs {baseline}",
            mse(&c)
        );
    }
    #[test]
    fn unrelated_scene_and_hidden_emitter_never_turn_into_temporal_ghosts() {
        let mut c = noisy(64, 48, 0., 11, 0.);
        let mut n = Frame::new(64, 48);
        for p in n.d.chunks_exact_mut(4) {
            p.copy_from_slice(&[20., -5., 10., 1.]);
        }
        // Deliberately supply zero flow; photometric/global checks must
        // still reject the unrelated plate, not average it with current.
        let mut acc = initial(&c);
        let before = c.d.clone();
        assert!(!contribute(
            &c,
            &n,
            &constant(64, 48, 0., 0.),
            &constant(64, 48, 0., 0.),
            &mut acc,
            settings()
        ));
        finish(&mut c, acc);
        assert_eq!(c.d, before);
    }
    #[test]
    fn fractional_alpha_and_signed_hdr_survive_accepted_temporal_average() {
        let (w, h) = (32, 24);
        let mut c = Frame::new(w, h);
        let mut n = Frame::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let (a, b) = if x < 2 {
                    ([1e20, -2., 3., 0.], [-1e20, 20., 7., 0.])
                } else {
                    ([4., -1., 2., 0.5], [4.2, -1.04, 2.1, 0.5])
                };
                c.d[i..i + 4].copy_from_slice(&a);
                n.d[i..i + 4].copy_from_slice(&b);
            }
        }
        let hidden = c.d[..4].to_vec();
        let mut acc = initial(&c);
        assert!(contribute(
            &c,
            &n,
            &constant(w, h, 0., 0.),
            &constant(w, h, 0., 0.),
            &mut acc,
            settings()
        ));
        finish(&mut c, acc);
        let p = pixel(&c, 16, 12);
        assert!(p[0] > 4. && p[0] < 4.2 && p[1] < -1. && p[1] > -1.04 && p[2] > 2. && p[2] < 2.1);
        assert_eq!(p[3], 0.5);
        assert_eq!(c.d[..4], hidden);
    }
}
