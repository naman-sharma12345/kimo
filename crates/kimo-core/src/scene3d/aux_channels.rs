//! Raw, registered visibility samples from the same triangle raster as the
//! source beauty. No color encoding, alpha unassociation or filtered IDs.
use super::{Camera, Frame, Obj, Scene3D};
use crate::model::{Clip, Project, Source};
use kimo_ec::{AuxChannels, Params};
use std::sync::Arc;

pub(super) struct Raster {
    pub z: Vec<f32>,
    // Zero is background or an invisible holdout; labels never run through RGB.
    ids: Vec<u16>,
    normals: Option<[Vec<f32>; 3]>,
    motion: Option<super::motion::Capture>,
}
impl Raster {
    pub(super) fn needs_motion(&self) -> bool {
        self.motion.is_some()
    }
    pub(super) fn hit_motion(&mut self, i: usize, o: &Obj, object: usize, p: [f64; 3]) {
        self.ids[i] = o.object_id.unwrap_or(1);
        if let Some(m) = &mut self.motion {
            m.hit(i, object, p);
        }
    }
    pub(super) fn needs_normals(&self) -> bool {
        self.normals.is_some()
    }
    pub(super) fn hit(&mut self, i: usize, o: &Obj, normal: [f64; 3]) {
        if let Some(planes) = &mut self.normals {
            for j in 0..3 {
                planes[j][i] = if o.holdout { 0.0 } else { normal[j] as f32 };
            }
        }
        if let Some(m) = &mut self.motion {
            m.clear(i);
        }
        self.ids[i] = if o.holdout {
            0
        } else {
            o.object_id.unwrap_or(1)
        };
    }
}

pub(crate) struct Pass {
    pub data: Arc<AuxChannels>,
    pub ss: u8,
}

pub(crate) fn checkout(
    p: &Project,
    c: &Clip,
    source_local: f64,
    index: Option<usize>,
    effect: &str,
    params: &Params,
    scale: f64,
    frame_size: (usize, usize),
) -> Result<Option<Pass>, String> {
    if !kimo_ec::channel3d::reads_aux(effect) {
        return Ok(None);
    }
    let Source::Scene3D(sc) = &c.source else {
        return Err("no registered auxiliary passes: this effect requires a native Scene3D source (flat EXR/deep auxiliary checkout is not implemented)".into());
    };
    let (needs_id, needs_normals, needs_motion) = match effect {
        "ec.3d.depthmatte" | "ec.3d.fog3d" | "ec.3d.depthoffield" => (false,false,false),
        "ec.3d.idmatte" if params.e("auxChannel") == 0 => (true,false,false),
        "ec.3d.identifier" if params.e("channelType") == 0 => (true,false,false),
        "ec.3d.channelextract" if matches!(params.e("channel"),0|4) => (false,false,false),
        "ec.3d.channelextract" if params.e("channel") == 1 => (true,false,false),
        "ec.3d.channelextract" if params.e("channel") == 3 => (false,true,false),
        "kimo.3d.normal_direction_matte" => (false,true,false),
        "kimo.3d.motion_vector_extract" | "kimo.3d.motion_speed_matte" => (false,false,true),
        _ => return Err("native Scene3D supplies Z, ObjectID, Coverage, camera-space Normal and verified Motion only; the requested auxiliary channel is not available".into()),
    };
    if effect == "kimo.3d.normal_direction_matte" {
        for (name, lo, hi) in [
            ("polar", 0., 180.),
            ("azimuth", -1e6, 1e6),
            ("coneAngle", 0., 180.),
            ("angularFeather", 0., 180.),
        ] {
            let v = params.f(name);
            if !v.is_finite() || !(lo..=hi).contains(&v) {
                return Err(format!(
                    "normal direction matte: {name} must be finite and in {lo}..{hi}"
                ));
            }
        }
    }
    if needs_motion {
        let off = params.f("frameOffset");
        if !off.is_finite()
            || off == 0.
            || !(-8.0..=8.0).contains(&off)
            || !p.fps.is_finite()
            || p.fps <= 0.
        {
            return Err("native motion vector offset must be finite, nonzero and within ±8 timeline frames at a positive frame rate".into());
        }
        if c.posterize_fps > 0. {
            return Err("motion vectors on a posterized source clock require precomposing an explicit new source timeline".into());
        }
        if effect == "kimo.3d.motion_speed_matte" {
            for key in ["speed", "feather"] {
                let v = params.f(key);
                if !v.is_finite() || !(0.0..=1e7).contains(&v) {
                    return Err(format!("motion speed matte: invalid {key}"));
                }
            }
        } else {
            if params.e("display") > 1 {
                return Err("motion vector display must be raw (0) or false color (1)".into());
            }
            if params.e("display") == 0 && !p.color_pipeline.enabled {
                return Err("raw signed motion vectors require a managed working-float project; choose false-color display for legacy pixels".into());
            }
            let v = params.f("displayScale");
            if !v.is_finite() || !(1e-6..=1e7).contains(&v) {
                return Err("invalid motion vector display scale".into());
            }
        }
    }
    let i = index.ok_or("scene auxiliary checkout requires an actual timeline effect instance, not a generic graph node")?;
    if c.effects[..i].iter().any(|e| {
        !matches!(
            e.kind.as_str(),
            "grade" | "color_wheels" | "hsl" | "color_managed"
        )
    }) {
        return Err("place the 3D channel effect before image-space or temporal effects so its geometric samples stay registered".into());
    }
    let (w, h) = frame_size;
    if (w, h) != (p.width as usize, p.height as usize) {
        return Err("3D channel checkout requires the full, pre-transform source canvas".into());
    }
    if sc.shutter_deg != 0.
        || sc.dof != 0.
        || sc
            .objects
            .iter()
            .filter(|o| o.kind != "null")
            .any(|o| o.opacity != 1. || o.catcher)
    {
        return Err("a flat visibility pass cannot represent scene shutter blur, depth of field, translucent objects or shadow catchers; render separate opaque passes".into());
    }
    if sc.objects.iter().any(|o| o.object_id == Some(0)) {
        return Err("object_id 0 is reserved for background; use labels in 1..65535".into());
    }
    if needs_id
        && sc
            .objects
            .iter()
            .filter(|o| o.kind != "null" && !o.holdout)
            .any(|o| !matches!(o.object_id, Some(1..)))
    {
        return Err("ObjectID requires an authored integer object_id in 1..65535 on every visible Scene3D object".into());
    }
    let lt = c.display_time_at_fps(source_local, p.fps);
    let cam = Camera::from_props(&p.camera, c.start + lt);
    if needs_normals || needs_motion {
        validate_normal_source(sc, lt, &cam)?;
    }
    if needs_motion {
        validate_motion_source(sc, lt, &cam)?;
    }
    // Outer Some marks a requested motion pass, inner None is an absent
    // temporal reference (e.g. first frame with a negative offset).
    let motion_target = if needs_motion {
        let target_local = source_local + params.f("frameOffset") / p.fps;
        let eps = 8. * f64::EPSILON * source_local.abs().max(c.duration.abs()).max(1.);
        let target_local = if target_local.abs() <= eps {
            0.
        } else {
            target_local
        };
        let target = if target_local >= 0. && target_local < c.duration - eps {
            let to = c.display_time_at_fps(target_local, p.fps);
            let target_cam = Camera::from_props(&p.camera, c.start + to);
            validate_normal_source(sc, to, &target_cam)?;
            validate_motion_source(sc, to, &target_cam)?;
            Some((to, target_cam))
        } else {
            None
        };
        Some(target)
    } else {
        None
    };
    let pass = rasterize(
        sc,
        lt,
        &cam,
        w,
        h,
        scale,
        needs_id,
        needs_normals,
        motion_target,
    )?;
    Ok(Some(pass))
}

fn validate_normal_source(sc: &Scene3D, t: f64, cam: &Camera) -> Result<(), String> {
    if !t.is_finite()
        || !cam
            .pos
            .iter()
            .chain([cam.pan, cam.tilt, cam.roll, cam.fov].iter())
            .all(|v| v.is_finite())
    {
        return Err("camera and source clock must be finite for normal checkout".into());
    }
    for (i, o) in sc.objects.iter().enumerate() {
        crate::guard::check();
        if !matches!(
            o.kind.as_str(),
            "mesh" | "box" | "rbox" | "cylinder" | "capsule" | "sphere" | "plane" | "null"
        ) {
            return Err(format!(
                "unsupported native Scene3D object type '{}'",
                o.kind
            ));
        }
        let mut parent = o.parent;
        let mut seen = vec![i];
        while let Some(j) = parent {
            if seen.len() > 8 || seen.contains(&j) || j >= sc.objects.len() {
                return Err(format!(
                    "Scene3D object[{i}] has invalid/cyclic parent hierarchy or exceeds 8 parent links"
                ));
            }
            seen.push(j);
            parent = sc.objects[j].parent;
        }
        let (r, p, s) = super::world(&sc.objects, i, t, 0);
        if r.iter()
            .flatten()
            .chain(p.iter())
            .chain(s.iter())
            .any(|v| !v.is_finite())
            || s.iter().any(|v| v.abs() < 1e-6)
        {
            return Err(format!(
                "Scene3D object[{i}] normal transform is singular or non-finite"
            ));
        }
    }
    Ok(())
}

fn validate_motion_source(sc: &Scene3D, t: f64, cam: &Camera) -> Result<(), String> {
    // A nonfinite/degenerate projected target cannot silently disappear
    // and make an occluded foreground correspondence look valid.
    if cam.pos.iter().any(|v| v.abs() > 1e12) {
        return Err("motion camera outside finite scene envelope".into());
    }
    for (i, o) in sc.objects.iter().enumerate() {
        let radius = super::holdout::geometry(o, &format!("motion object[{i}]"))?;
        let (_, p, s) = super::world(&sc.objects, i, t, 0);
        let largest = s.iter().map(|v| v.abs()).fold(0., f64::max);
        let origin = p.iter().map(|v| v.abs()).fold(0., f64::max);
        if origin + 1.733 * largest * radius > 1e12 {
            return Err("motion source outside finite scene envelope".into());
        }
    }
    Ok(())
}

/// Conservative export admission: an animated channel selector can ask for
/// normals at any point. A static depth-only checkout should not pay for them.
pub(crate) fn may_request_normals(e: &crate::model::Effect) -> bool {
    if e.kind == "normal_direction_matte" {
        return true;
    }
    e.kind == "3d_channel_extract"
        && e.params
            .get("channel")
            .is_some_and(|p| !p.keys.is_empty() || !p.expr.is_empty() || p.base.round() == 3.0)
}

pub(crate) fn may_request_motion(e: &crate::model::Effect) -> bool {
    matches!(
        e.kind.as_str(),
        "motion_vector_extract" | "motion_speed_matte"
    )
}

/// One worker's conservative checkout admission, including the temporary
/// integer labels, retained float visibility planes and the geometry workspace.
/// Use worst-case object IDs in parallel worker planning (selectors can animate).
pub(crate) fn workspace_bytes(
    sc: &Scene3D,
    w: usize,
    h: usize,
    ids: bool,
    normals: bool,
    motion: bool,
) -> usize {
    let ss = if sc.ssaa == 0 {
        2
    } else {
        sc.ssaa.min(4) as usize
    };
    let source = super::workspace_bytes(sc, w, h);
    let target = if motion {
        super::motion::workspace_bytes(sc)
    } else {
        0
    };
    source.saturating_add(target).saturating_add(
        w.saturating_mul(h).saturating_mul(ss * ss).saturating_mul(
            (if ids { 14 } else { 10 })
                + if normals { 12 } else { 0 }
                + if motion { 12 } else { 0 },
        ),
    )
}

fn rasterize(
    sc: &Scene3D,
    t: f64,
    cam: &Camera,
    w: usize,
    h: usize,
    scale: f64,
    ids: bool,
    normals: bool,
    motion_target: Option<Option<(f64, Camera)>>,
) -> Result<Pass, String> {
    super::holdout::validate_sample(sc, t, cam)?;
    let ss = if sc.ssaa == 0 {
        2
    } else {
        sc.ssaa.min(4) as usize
    };
    let (sw, sh) = (
        w.checked_mul(ss).ok_or("aux width overflow")?,
        h.checked_mul(ss).ok_or("aux height overflow")?,
    );
    let count = sw.checked_mul(sh).ok_or("aux grid overflow")?;
    if u64::try_from(count).is_err() || count as u64 > crate::resource_limits::current().max_pixels
    {
        return Err(
            "native auxiliary supersample grid exceeds max_pixels; reduce SSAA or resolution"
                .into(),
        );
    }
    crate::resource_limits::reserve(workspace_bytes(
        sc,
        w,
        h,
        ids,
        normals,
        motion_target.is_some(),
    ))?;
    let mut raw = Raster {
        z: vec![],
        ids: vec![0; count],
        normals: normals.then(|| std::array::from_fn(|_| vec![0.; count])),
        motion: motion_target
            .map(|target| super::motion::Capture::new(sc, t, target, sw, sh, ss))
            .transpose()?,
    };
    // Geometry-only invocation: both looks reuse their real projection, near
    // clip, subpixel coverage, ordering, interpolation and tie-breaks. The
    // color buffer, shadow maps, BRDF and post-processing are not evaluated.
    let mut shape = Frame { w, h, d: vec![] };
    super::raster(sc, &mut shape, t, cam, Some(&mut raw));
    let mut a = AuxChannels::new(
        sw.try_into().map_err(|_| "aux width")?,
        sh.try_into().map_err(|_| "aux height")?,
        scale * ss as f64,
    );
    let mut cov = Vec::with_capacity(count);
    let mut object = if ids {
        Vec::with_capacity(count)
    } else {
        Vec::new()
    };
    for (n, (&id, z)) in raw.ids.iter().zip(raw.z.iter_mut()).enumerate() {
        if n % 65536 == 0 {
            crate::guard::check();
        }
        if id == 0 {
            *z = kimo_ec::raster::channels3d::BACKGROUND_DEPTH;
        } else if !z.is_finite() || *z <= 0. || *z >= kimo_ec::raster::channels3d::BACKGROUND_DEPTH
        {
            return Err("scene depth outside the finite 3D-channel range".into());
        }
        if let Some(planes) = &raw.normals {
            if id != 0 {
                let xyz = [planes[0][n], planes[1][n], planes[2][n]];
                let l2 = xyz.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
                if !l2.is_finite() || (l2 - 1.).abs() > 1e-4 {
                    return Err(
                        "scene contains a visible undefined or non-unit shading normal".into(),
                    );
                }
            }
        }
        cov.push(if id == 0 { 0. } else { 1. });
        if ids {
            object.push(f32::from(id));
        }
    }
    a.channels.push(("Z".into(), raw.z));
    a.channels.push(("Coverage".into(), cov));
    if ids {
        a.channels.push(("ObjectID".into(), object));
    }
    if let Some(m) = raw.motion {
        if m.exhausted() {
            return Err("motion visibility query work limit exceeded; reduce geometry complexity or supersampling".into());
        }
        let [x, y, v] = m.planes;
        a.channels.extend([
            ("Motion.X".into(), x),
            ("Motion.Y".into(), y),
            ("Motion.Valid".into(), v),
        ]);
    }
    if let Some([x, y, z]) = raw.normals {
        a.channels
            .extend([("N.X".into(), x), ("N.Y".into(), y), ("N.Z".into(), z)]);
    }
    Ok(Pass {
        data: Arc::new(a),
        ss: ss as u8,
    })
}

/// Native labels and the registered auxiliary effects cannot be recovered by
/// schema-2/3 readers. Nested projections and authored templates/hooks count
/// even when no current beauty pixel uses the label.
pub(crate) fn project_has_aux_features(project: &Project) -> bool {
    use crate::model::Track;
    fn walk(tracks: &[Track]) -> bool {
        tracks.iter().flat_map(|t| &t.clips).any(|c| {
            c.effects
                .iter()
                .any(|e| crate::ec_bridge::reads_aux(&e.kind))
                || match &c.source {
                    Source::Scene3D(scene) => scene.objects.iter().any(|o| o.object_id.is_some()),
                    Source::Precomp { tracks, .. } => walk(tracks),
                    _ => false,
                }
        })
    }
    fn declaration(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                m.get("object_id").is_some_and(|o| !o.is_null())
                    || m.get("kind")
                        .and_then(|v| v.as_str())
                        .is_some_and(crate::ec_bridge::reads_aux)
                    || m.values().any(declaration)
            }
            serde_json::Value::Array(a) => a.iter().any(declaration),
            _ => false,
        }
    }
    walk(&project.tracks)
        || project.templates.iter().any(|t| {
            t.ops.iter().any(declaration)
                || t.params
                    .iter()
                    .filter_map(|p| p.default.as_ref())
                    .any(|v| declaration(v) || v.as_str().is_some_and(crate::ec_bridge::reads_aux))
        })
        || project
            .hooks
            .values()
            .flatten()
            .any(|h| declaration(&h.args))
}

/// Schema four introduced Z/ID/Coverage. Readers of schemas four through
/// six may *not* know the later normal and motion signatures, even though
/// they know the original effect registry. Explicitly gate these additions
/// at schema seven; avoid bumping ordinary depth/ID-only projects.
pub(crate) fn project_has_advanced_aux_features(project: &Project) -> bool {
    fn new_kind(kind: &str) -> bool {
        matches!(
            kind,
            "normal_direction_matte"
                | "motion_vector_extract"
                | "motion_speed_matte"
                | "kimo.3d.normal_direction_matte"
                | "kimo.3d.motion_vector_extract"
                | "kimo.3d.motion_speed_matte"
        )
    }
    fn extractor(kind: &str) -> bool {
        matches!(kind, "3d_channel_extract" | "ec.3d.channelextract")
    }
    fn normal_selector(v: f64) -> bool {
        // The bridge converts Enum parameters by rounding. A corrupt or
        // animated selector is conservatively gated, not interpreted as Z.
        !v.is_finite() || v.round() == 3.
    }
    fn tracks_have(tracks: &[crate::model::Track]) -> bool {
        tracks.iter().flat_map(|tr| &tr.clips).any(|c| {
            c.effects.iter().any(|e| {
                new_kind(&e.kind)
                    || (extractor(&e.kind)
                        && e.params.get("channel").is_some_and(|ch| {
                            normal_selector(ch.base)
                                || !ch.keys.is_empty()
                                || !ch.expr.is_empty()
                        }))
            }) || match &c.source {
                Source::Precomp { tracks, .. } => tracks_have(tracks),
                _ => false,
            }
        })
    }
    // Unmaterialized template operations and hook arguments are saved
    // capabilities too, not just currently visible effects. Numeric
    // literal selectors stay selective. A parameterized selector can
    // resolve to Normal at invocation; gate that declaration rather than
    // guessing a default Z selection. A kind passed as an argument or
    // default is conservatively an unknown selector for the extractor.
    fn declaration(v: &serde_json::Value, argument: bool) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(k) = m.get("kind").and_then(|v| v.as_str()) {
                    if new_kind(k) {
                        return true;
                    }
                    if extractor(k) {
                        if argument {
                            return true;
                        }
                        if let Some(params) = m.get("params") {
                            if !params.is_object() {
                                return true;
                            }
                            if params.get("channel").is_some_and(|x| {
                                x.as_f64().map_or(true, normal_selector)
                            }) {
                                return true;
                            }
                        }
                        if m.get("channel").is_some_and(|x| {
                            x.as_f64().map_or(true, normal_selector)
                        }) {
                            return true;
                        }
                    }
                }
                m.iter().any(|(k, v)| k != "kind" && declaration(v, argument))
            }
            serde_json::Value::Array(a) => a.iter().any(|v| declaration(v, argument)),
            serde_json::Value::String(k) => new_kind(k) || extractor(k),
            _ => false,
        }
    }
    tracks_have(&project.tracks)
        || project.editorial.sequences.values().any(|seq| tracks_have(&seq.tracks))
        || project.templates.iter().any(|t| {
            t.ops.iter().any(|v| declaration(v, false))
                || t.params.iter().filter_map(|p| p.default.as_ref())
                    .any(|v| declaration(v, true))
        })
        || project.hooks.values().flatten()
            .any(|h| declaration(&h.args, true))
}
