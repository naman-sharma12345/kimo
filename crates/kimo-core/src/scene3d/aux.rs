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
}
impl Raster {
    pub(super) fn hit(&mut self, i: usize, o: &Obj) {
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
    let needs_id = match effect {
        "ec.3d.depthmatte" | "ec.3d.fog3d" | "ec.3d.depthoffield" => false,
        "ec.3d.idmatte" if params.e("auxChannel") == 0 => true,
        "ec.3d.identifier" if params.e("channelType") == 0 => true,
        "ec.3d.channelextract" if matches!(params.e("channel"),0|4) => false,
        "ec.3d.channelextract" if params.e("channel") == 1 => true,
        _ => return Err("native Scene3D supplies Z, ObjectID and Coverage only; the requested auxiliary channel is not available".into()),
    };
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
    let pass = rasterize(sc, lt, &cam, w, h, scale, needs_id)?;
    Ok(Some(pass))
}

/// One worker's conservative checkout admission, including the temporary
/// integer labels, retained float visibility planes and the geometry workspace.
/// Use worst-case object IDs in parallel worker planning (selectors can animate).
pub(crate) fn workspace_bytes(sc: &Scene3D, w: usize, h: usize, ids: bool) -> usize {
    let ss = if sc.ssaa == 0 {
        2
    } else {
        sc.ssaa.min(4) as usize
    };
    super::workspace_bytes(sc, w, h).saturating_add(
        w.saturating_mul(h)
            .saturating_mul(ss * ss)
            .saturating_mul(if ids { 14 } else { 10 }),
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
    crate::resource_limits::reserve(workspace_bytes(sc, w, h, ids))?;
    let mut raw = Raster {
        z: vec![],
        ids: vec![0; count],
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
