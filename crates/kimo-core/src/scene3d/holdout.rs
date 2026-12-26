//! Validation and allocation envelope for Scene3D. A holdout is real,
//! fully opaque depth-only geometry inside ONE Scene3D draw, never a matte
//! painted into its image and never a shadow/reflection proxy.
use super::{cross, dotv, sub, Obj, Scene3D, Tri};
use crate::model::{Project, Source, Track};

pub(super) fn has(sc: &Scene3D) -> bool {
    sc.objects.iter().any(|o| o.holdout)
}

// Keep an explicit numeric envelope for authored and loaded configurations.
// It is far beyond production pixel-unit scenes; avoids unbounded coordinates
// (and resulting invalid f32 depths) from products of nested scales.
const MAX_LOCAL: f64 = 1e8;
const MAX_WORLD: f64 = 1e12;
const MIN_SCALE: f64 = 1e-6;
fn bounded(v: f64) -> bool { v.is_finite() && v.abs() <= MAX_LOCAL }
fn bounded3(v: &[f64; 3]) -> bool { v.iter().copied().all(bounded) }
fn span(v: [f64; 3]) -> f64 { v.iter().map(|x| x.abs()).fold(0.0, f64::max) }

pub(super) fn geometry(o: &Obj, at: &str) -> Result<f64, String> {
    let positive = |v: f64| bounded(v) && v > 0.;
    let radius = match o.kind.as_str() {
        "null" if !o.holdout => 0.,
        "box" | "rbox" if o.size.iter().copied().all(positive) && bounded(o.round) && o.round >= 0. => span(o.size),
        "sphere" if positive(o.size[0]) => o.size[0],
        "cylinder" | "capsule" if positive(o.size[0]) && positive(o.size[1]) => span([o.size[0], o.size[1], 0.]),
        "plane" if positive(o.size[0]) && positive(o.size[2]) => span(o.size),
        "mesh" if !o.tris.is_empty() => {
            let mut radius: f64 = 0.;
            for (j, tri) in o.tris.iter().enumerate() {
                if j % 1024 == 0 { crate::guard::check(); }
                if !tri.iter().copied().all(bounded) {
                    return Err(format!("{at}.tris[{j}] must contain finite bounded coordinates"));
                }
                let a = [tri[0], tri[1], tri[2]];
                let b = [tri[3], tri[4], tri[5]];
                let c = [tri[6], tri[7], tri[8]];
                let (ab, ac) = (sub(b, a), sub(c, a));
                let n = cross(ab, ac);
                let longest2 = dotv(ab, ab).max(dotv(ac, ac)).max(dotv(sub(c, b), sub(c, b)));
                if longest2 <= 0. || dotv(n, n) <= longest2 * longest2 * 1e-24 {
                    return Err(format!("{at}.tris[{j}] is a degenerate triangle"));
                }
                radius = radius.max(span(a)).max(span(b)).max(span(c));
            }
            radius
        }
        _ => return Err(format!("{at}.kind/size/tris: a holdout scene requires valid nondegenerate geometry (no null holdouts)")),
    };
    if !o.tris.is_empty() && o.kind != "mesh" {
        return Err(format!("{at}.tris requires kind mesh"));
    }
    Ok(radius)
}

fn bounds(o: &Obj, at: &str) -> Result<(f64, f64), String> {
    if !bounded3(&o.pos) || !bounded3(&o.rot) || !bounded3(&o.scale)
        || o.scale.iter().any(|v| v.abs() < MIN_SCALE) {
        return Err(format!("{at}: finite bounded transforms and nonzero scale required in a holdout scene"));
    }
    let mut pos = span(o.pos);
    let mut scale = span(o.scale);
    // Same signs throughout each interpolated scale channel prevent an
    // invisible singular proxy halfway between two authored keys.
    for k in &o.keys {
        if !bounded(k.t) || k.t < 0.
            || k.pos.is_some_and(|p| !bounded3(&p))
            || k.rot.is_some_and(|r| !bounded3(&r))
            || k.scale.is_some_and(|s| !bounded3(&s) || s.iter().zip(o.scale).any(|(v, b)| v.abs() < MIN_SCALE || v.signum() != b.signum())) {
            return Err(format!("{at}.keys: finite nonnegative times, bounded transforms and nonsingular same-sign scale required"));
        }
        if let Some(p) = k.pos { pos = pos.max(span(p)); }
        if let Some(s) = k.scale { scale = scale.max(span(s)); }
    }
    // Reject ambiguous keys only when they set the same channel at the
    // same time. Separate pos+rot records at one time are legal.
    crate::guard::reserve(o.keys.len().saturating_mul(std::mem::size_of::<(f64, u8)>()));
    let mut times: Vec<_> = o.keys.iter().map(|k| (k.t, u8::from(k.pos.is_some()) | (u8::from(k.rot.is_some()) << 1) | (u8::from(k.scale.is_some()) << 2))).collect();
    times.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut previous = None;
    let mut flags = 0;
    for (time, mask) in times {
        if previous != Some(time) { flags = 0; previous = Some(time); }
        if flags & mask != 0 { return Err(format!("{at}.keys: duplicate property at time {time}")); }
        flags |= mask;
    }
    Ok((pos, scale))
}

/// Validate all geometry/transforms participating in a holdout scene.
/// Legacy scenes with no holdouts remain untouched.
pub(crate) fn validate(sc: &Scene3D) -> Result<(), String> {
    if !has(sc) && sc.physical_shutter.is_none() { return Ok(()); }
    if sc.ao != 0. || sc.dof != 0. {
        return Err("Scene3D holdouts require ao=0 and dof=0 (screen-space AO/DOF cannot respect geometry holdout coverage)".into());
    }
    let max_samples=if sc.physical_shutter.is_some(){64}else{32};
    if !matches!(sc.look.as_str(), "" | "basic" | "studio") || sc.ssaa > 4
        || !sc.shutter_deg.is_finite() || !(0. ..=720.).contains(&sc.shutter_deg)
        || (sc.blur_samples != 0 && !(2..=max_samples).contains(&sc.blur_samples)) {
        return Err(format!("Scene3D holdouts/physical shutter require a supported look, ssaa 0..4, shutter_deg 0..720 and blur_samples 0 or 2..{max_samples}"));
    }
    if sc.objects.len() > 500 || sc.lights.len() > 16 {
        return Err("Scene3D holdouts support at most 500 objects and 16 lights".into());
    }
    let mut radii = Vec::with_capacity(sc.objects.len());
    let mut transforms = Vec::with_capacity(sc.objects.len());
    for (i, o) in sc.objects.iter().enumerate() {
        crate::guard::check();
        let at = format!("Scene3D objects[{i}]");
        if o.holdout && (o.catcher || o.opacity != 1.) {
            return Err(format!("{at}.holdout requires opacity=1 and catcher=false"));
        }
        if sc.look != "studio" && o.catcher {
            return Err(format!("{at}.catcher requires the studio look in a holdout scene"));
        }
        radii.push(geometry(o, &at)?);
        transforms.push(bounds(o, &at)?);
    }
    // Match the existing renderer's maximum eight parent links; never
    // silently truncate a malformed, cyclic or too-deep proxy hierarchy.
    for (i, o) in sc.objects.iter().enumerate() {
        let (mut p, mut s) = transforms[i];
        let mut seen = [usize::MAX; 9];
        seen[0] = i;
        let mut parent = o.parent;
        let mut depth = 0;
        while let Some(j) = parent {
            if j >= sc.objects.len() || seen.contains(&j) || depth == 8 {
                return Err(format!("Scene3D objects[{i}].parent: invalid, cyclic or deeper than 8 links"));
            }
            // Rotation's infinity norm <= sqrt(3) for a unit orthogonal matrix.
            // The existing hierarchy stores rotation and component scales;
            // account for their product conservatively, rather than changing it.
            let (pp, ps) = transforms[j];
            p = pp + 1.733 * ps * p;
            s *= ps;
            depth += 1;
            seen[depth] = j;
            parent = sc.objects[j].parent;
        }
        if p + 1.733 * s * radii[i] > MAX_WORLD {
            return Err(format!("Scene3D objects[{i}]: transformed geometry exceeds {MAX_WORLD:e} pixel-unit envelope"));
        }
    }
    Ok(())
}

pub(crate) fn validate_project(project: &Project) -> Result<(), String> {
    fn walk(tracks: &[Track], current: bool) -> Result<(), String> {
        for c in tracks.iter().flat_map(|t| &t.clips) {
            match &c.source {
                Source::Scene3D(sc) if has(sc) => {
                    validate(sc).map_err(|e| format!("clip {}: {e}", c.id))?;
                    if !current && sc.look != "studio" {
                        return Err(format!("clip {}: basic Scene3D holdouts require render_quality=current (legacy basic uses a different supersampled camera)", c.id));
                    }
                }
                Source::Precomp { tracks, .. } => walk(tracks, current)?,
                _ => {}
            }
        }
        Ok(())
    }
    walk(&project.tracks, project.v10())
}

/// Feature-specific persisted schema requirement, including nested
/// compositions and literal/parameterized holdout declarations in templates.
pub(crate) fn project_has_holdouts(project: &Project) -> bool {
    fn walk(tracks: &[Track]) -> bool {
        tracks.iter().flat_map(|t| &t.clips).any(|c| match &c.source {
            Source::Scene3D(sc) => has(sc),
            Source::Precomp { tracks, .. } => walk(tracks),
            _ => false,
        })
    }
    fn contains_holdout(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => m.get("holdout").is_some_and(|x| x.as_bool() != Some(false))
                || m.values().any(contains_holdout),
            serde_json::Value::Array(a) => a.iter().any(contains_holdout),
            _ => false,
        }
    }
    walk(&project.tracks) || project.templates.iter().any(|template|
        template.ops.iter().any(contains_holdout) ||
        template.params.iter().filter_map(|p| p.default.as_ref()).any(contains_holdout))
        || project.hooks.values().flatten().any(|h| contains_holdout(&h.args))
}

pub(super) fn validate_sample(sc: &Scene3D, t: f64, cam: &crate::three_d::Camera) -> Result<(), String> {
    validate(sc)?;
    if !has(sc) { return Ok(()); }
    if sc.look != "studio" && !crate::quality::v10() {
        return Err("basic Scene3D holdouts require render_quality=current".into());
    }
    validate_camera_time(t,cam)
}

pub(super) fn validate_camera_time(t:f64,cam:&crate::three_d::Camera)->Result<(),String>{
    if !t.is_finite() || !bounded3(&cam.pos) || !bounded(cam.pan) || !bounded(cam.tilt)
        || !bounded(cam.roll) || !(5. ..=170.).contains(&cam.fov) {
        return Err("Scene3D holdouts require a finite, bounded centered pinhole camera".into());
    }
    Ok(())
}

/// A conservative upper bound for extra memory during a scene sample,
/// excluding the caller's existing Frame, including all raw SSAA buffers,
/// post buffers, shadow maps and transient geometry vectors. Vec geometrical
/// growth and near clipping can retain both old and larger allocations.
pub(super) fn sample_workspace_bytes(sc: &Scene3D, w: usize, h: usize) -> usize {
    let ss = if sc.ssaa == 0 { 2 } else { sc.ssaa.min(4) as usize };
    let pixels = w.saturating_mul(h);
    let raw = pixels.saturating_mul(20).saturating_mul(ss * ss);
    let post = pixels.saturating_mul(20 + if sc.ao > 0. || sc.dof > 0. { 16 } else { 0 });
    let triangles = sc.objects.iter().map(triangle_bound).fold(0usize, usize::saturating_add);
    // mesh + transformed geometry + duplicate world triangles + up to 2x
    // clipped geometry + Vec growth/reallocation slack.
    let geom = triangles.saturating_mul(8 * std::mem::size_of::<Tri>() + 2*std::mem::size_of::<&Tri>());
    let keys = sc.objects.iter().map(|o| o.keys.len()).fold(0usize, usize::saturating_add).saturating_mul(128);
    let overhead = sc.objects.len().saturating_mul(1024).saturating_add(sc.lights.len().saturating_mul(256)).saturating_add(64 * 1024);
    let has_casters = sc.objects.iter().any(|o| o.kind != "null" && !o.holdout && o.opacity >= 0.999 && (sc.look != "studio" || (!o.catcher && o.kind != "plane")));
    let shadow_count = if sc.shadows && (has_casters || (!has(sc) && sc.look != "studio")) { sc.lights.iter().filter(|l| l.kind != "point").count() } else { 0 };
    let shadow_maps = shadow_count.saturating_mul(1536 * 1536 * 4);
    raw.saturating_add(post).saturating_add(geom).saturating_add(keys).saturating_add(overhead).saturating_add(shadow_maps)
}

pub(super) fn triangle_bound(o: &Obj) -> usize {
    match o.kind.as_str() {
        "null" => 0,
        "mesh" => o.tris.len(),
        "plane" => 2,
        "sphere" => 48 * 24 * 2,
        "cylinder" | "capsule" => 40 * 40 * 2,
        "rbox" => 6 * 10 * 10 * 2,
        _ => 12,
    }
}
