//! Strict artist visibility-aware planar measurement. Masking affects
//! corner detection, all pyramid cells and every actual KLT sample, not
//! just what gets selected from already contaminated tracks.
use super::donor_plate::{check_native_clock, mask_schema, read_mask, MaskRef};
use super::*;
use crate::model::Source;
#[path = "masked_tracking/kernel.rs"]
mod kernel;
#[path = "masked_tracking/sealed.rs"]
mod sealed;
use kernel::Pyramid;
pub(super) use sealed::command as sealed_command;

const MAX_PREFIX: usize = 512;
const MAX_FRAMES: usize = 120;
const MAX_PIXELS: usize = 8_388_608;
const MAX_MASK_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct FrameMask {
    frame: usize,
    visibility: MaskRef,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    clip_id: String,
    expect_source_sha256: String,
    start: usize,
    end: usize,
    roi: [f64; 8],
    masks: Vec<FrameMask>,
    max_features: usize,
    min_distance: f32,
    window: i32,
    levels: usize,
    fb_threshold_px: f64,
    holdout_every: usize,
    min_train: usize,
    min_heldout: usize,
    min_train_hull_fraction: f64,
    min_heldout_hull_fraction: f64,
    max_heldout_p95_px: f64,
}
#[derive(serde::Serialize)]
struct Audit {
    frame: usize,
    visible_pyramid_samples: Vec<usize>,
    train: usize,
    heldout: usize,
    train_reference_hull_fraction: f64,
    heldout_reference_hull_fraction: f64,
    admitted: bool,
}
#[derive(serde::Serialize)]
struct LossEvent {
    feature: usize,
    frame: usize,
    reason: &'static str,
}

/// Session-only evidence. Baked graph/pin stores concrete reviewed fit
/// geometry; it never implicitly references mutable mask files afterwards.
pub(super) struct Profile {
    masks: Vec<FrameMask>,
    mask_digest: String,
    rows: Vec<Audit>,
    losses: Vec<LossEvent>,
    min_train: usize,
    min_heldout: usize,
    min_train_hull_fraction: f64,
    min_heldout_hull_fraction: f64,
    max_heldout_p95_px: f64,
    sealed: Option<sealed::Evidence>,
}
impl Profile {
    pub(super) fn sealed_measurement(&self) -> Option<&sealed::Evidence> {
        self.sealed.as_ref()
    }
    pub(super) fn verify_masks(&self, w: usize, h: usize) -> Result<(), String> {
        for r in &self.masks {
            crate::guard::check();
            read_mask(&r.visibility, w, h).map_err(|e| {
                format!(
                    "masked tracking visibility frame {} is stale or invalid: {e}",
                    r.frame
                )
            })?;
        }
        Ok(())
    }
    pub(super) fn info(&self) -> Value {
        let mut out = json!({"algorithm":"strict_visibility_klt_v1","mask_binding_sha256":self.mask_digest,
            "mask_frames":self.masks.len(),"ready_for_fit":self.rows.iter().all(|r|r.admitted),
            "minimum_train":self.min_train,"minimum_heldout":self.min_heldout,
            "minimum_train_reference_hull_fraction":self.min_train_hull_fraction,
            "minimum_heldout_reference_hull_fraction":self.min_heldout_hull_fraction,
            "max_heldout_p95_px":self.max_heldout_p95_px,
            "rows":self.rows,"permanent_losses":self.losses});
        if let Some(e) = &self.sealed {
            out["measurement_source"] = json!(e);
        }
        out
    }
    pub(super) fn loss_reason(&self, j: usize) -> Option<&'static str> {
        self.losses
            .iter()
            .find(|e| e.feature == j)
            .map(|e| e.reason)
    }
    pub(super) fn fit_preflight(
        &self,
        ss: &Session,
        ts: &TrackSet,
        carry: bool,
    ) -> Result<(), String> {
        if carry {
            return Err("masked tracking fit cannot carry earlier measurements; every frame requires current visible support".into());
        }
        if let Some(r) = self.rows.iter().find(|r| !r.admitted) {
            return Err(format!("masked tracking frame {} has insufficient live train/held-out counts or reference convex-hull coverage (train {}, heldout {}, hull {:.6}/{:.6}); no fit admitted",r.frame,r.train,r.heldout,r.train_reference_hull_fraction,r.heldout_reference_hull_fraction));
        }
        let c = media_clip(ss, &ts.clip_id)?;
        source_geometry(&ss.project, &c)?;
        if self.sealed.is_some() && ss.project.adaptive_denoise {
            return Err("sealed tracking source decode controls changed; remeasure".into());
        }
        ts.binding
            .as_ref()
            .map_err(|e| format!("masked tracking source unbound: {e}"))?
            .verify(&ss.project, &c)?;
        self.verify_masks(ts.w, ts.h)
    }
    pub(super) fn fit_min_train(&self) -> usize {
        self.min_train
    }
    pub(super) fn fit_validate(
        &self,
        ts: &TrackSet,
        hs: &[H3],
        corners: &[P; 4],
    ) -> Result<(), String> {
        if !corners.iter().all(|p| in_quad(&ts.roi, *p)) {
            return Err("masked tracking fit corners outside the measured reference ROI".into());
        }
        for (i, h) in hs.iter().enumerate() {
            crate::guard::check();
            let r = heldout_res(ts, h, i);
            if r.n < self.min_heldout || !r.p95.is_finite() || r.p95 > self.max_heldout_p95_px {
                return Err(format!("masked tracking measured fit frame {} fails held-out admission: {} samples, p95 {} > allowed {}",ts.first+i,r.n,r.p95,self.max_heldout_p95_px));
            }
            apply_fit::safe_quad(h, &ts.roi, ts.w, ts.h).map_err(|e| {
                format!("masked tracking measured plane frame {}: {e}", ts.first + i)
            })?;
            apply_fit::safe_quad(h, corners, ts.w, ts.h)
                .map_err(|e| format!("masked tracking fitted quad frame {}: {e}", ts.first + i))?;
        }
        Ok(())
    }
    pub(super) fn hide_visualization(
        &self,
        gray: &mut [f32],
        i: usize,
        w: usize,
        h: usize,
    ) -> Result<(), String> {
        let mask = read_mask(
            &self
                .masks
                .get(i)
                .ok_or("missing masked track visualization visibility")?
                .visibility,
            w,
            h,
        )?;
        if gray.len() != mask.len() {
            return Err("masked visualization raster mismatch".into());
        }
        for (g, m) in gray.iter_mut().zip(mask) {
            if m == 0 {
                *g = 0.;
            }
        }
        Ok(())
    }
}
fn interval(v: f64, a: f64, b: f64) -> bool {
    v.is_finite() && (a..=b).contains(&v)
}
fn cross(a: P, b: P, c: P) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}
fn hull_area(mut p: Vec<P>) -> f64 {
    if p.len() < 3 {
        return 0.;
    }
    p.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    p.dedup();
    if p.len() < 3 {
        return 0.;
    }
    let mut h = Vec::new();
    for &q in &p {
        while h.len() >= 2 && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0. {
            h.pop();
        }
        h.push(q);
    }
    let n = h.len();
    for &q in p[..p.len() - 1].iter().rev() {
        while h.len() > n && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0. {
            h.pop();
        }
        h.push(q);
    }
    if h.len() < 4 {
        return 0.;
    }
    h.pop();
    (0..h.len())
        .map(|i| {
            let a = h[i];
            let b = h[(i + 1) % h.len()];
            a.0 * b.1 - a.1 * b.0
        })
        .sum::<f64>()
        .abs()
        * 0.5
}
fn audit(
    r: &Request,
    p: &[P],
    alive: &[bool],
    frame: usize,
    roi_area: f64,
    pyr: &Pyramid,
) -> Audit {
    let mut train = Vec::new();
    let mut held = Vec::new();
    for (i, (&p, &a)) in p.iter().zip(alive).enumerate() {
        if a {
            if i % r.holdout_every == 0 {
                held.push(p)
            } else {
                train.push(p)
            }
        }
    }
    let (nt, nh) = (train.len(), held.len());
    let ta = hull_area(train) / roi_area;
    let ha = hull_area(held) / roi_area;
    Audit {
        frame,
        visible_pyramid_samples: pyr.visible_counts(),
        train: nt,
        heldout: nh,
        train_reference_hull_fraction: ta,
        heldout_reference_hull_fraction: ha,
        admitted: nt >= r.min_train
            && nh >= r.min_heldout
            && ta >= r.min_train_hull_fraction
            && ha >= r.min_heldout_hull_fraction,
    }
}
// Refuse source encodings whose chroma reconstruction or display transform
// could mix a hidden original pixel into a visible pixel before masking.
// Matroska FFV1 is lossless but can still store subsampled YUV.
pub(super) fn check_masked_format(path: &str) -> Result<(), String> {
    check_masked_format_inner(path, false)
}
pub(super) fn check_masked_format_strict(path: &str) -> Result<(), String> {
    check_masked_format_inner(path, true)
}
fn check_masked_format_inner(path: &str, strict: bool) -> Result<(), String> {
    let mut cmd = std::process::Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file,pipe",
        "-format_whitelist",
        "matroska",
        "-show_streams",
        "-show_entries",
        "stream=pix_fmt,sample_aspect_ratio,field_order:stream_side_data=side_data_type,rotation",
        "-of",
        "json",
    ])
    .arg(path);
    let bytes = if strict {
        crate::color::process::capture_strict(
            &mut cmd,
            1 << 20,
            std::time::Duration::from_secs(30),
        )?
    } else {
        crate::color::process::decode_capture(
            &mut cmd,
            1 << 20,
            std::time::Duration::from_secs(30),
        )?
    };
    let v: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("masked tracking native source format JSON: {e}"))?;
    let ss = v["streams"]
        .as_array()
        .filter(|s| s.len() == 1)
        .ok_or("masked tracking source format requires one native video stream")?;
    let s = &ss[0];
    let fmt = s["pix_fmt"].as_str().unwrap_or("");
    let full = matches!(
        fmt,
        "gray"
            | "gray8"
            | "gbrp"
            | "gbrap"
            | "rgb24"
            | "bgr24"
            | "rgb0"
            | "bgr0"
            | "rgba"
            | "bgra"
            | "argb"
            | "abgr"
    ) || ["gray", "gbrp", "gbrap"].iter().any(|prefix| {
        fmt.strip_prefix(prefix).is_some_and(|tail| {
            matches!(
                tail,
                "9le"
                    | "9be"
                    | "10le"
                    | "10be"
                    | "12le"
                    | "12be"
                    | "14le"
                    | "14be"
                    | "16le"
                    | "16be"
            )
        })
    }) || matches!(
        fmt,
        "rgb48le"
            | "rgb48be"
            | "bgr48le"
            | "bgr48be"
            | "rgba64le"
            | "rgba64be"
            | "bgra64le"
            | "bgra64be"
    );
    if !full {
        return Err(format!("masked tracking requires full-resolution native RGB or gray samples; subsampled/encoded chroma can bleed hidden pixels into visible pixels before masking (got {fmt})"));
    }
    if s["sample_aspect_ratio"]
        .as_str()
        .is_some_and(|v| !matches!(v, "1:1" | "N/A"))
        || s["field_order"]
            .as_str()
            .is_some_and(|v| !matches!(v, "progressive" | "unknown"))
        || s["side_data_list"].as_array().is_some_and(|a| {
            a.iter().any(|v| {
                v.get("rotation").is_some()
                    || v["side_data_type"]
                        .as_str()
                        .is_some_and(|t| t.to_ascii_lowercase().contains("display matrix"))
            })
        })
    {
        return Err("masked tracking requires native square-pixel progressive registered pictures without display rotation/matrix".into());
    }
    Ok(())
}
pub(super) fn command() -> Command {
    let mut schema = obj(
        vec![
            (
                "clip_id",
                s("isolated untrimmed forward native-raster FFV1 source clip"),
            ),
            (
                "expect_source_sha256",
                s("reviewed full local original SHA256"),
            ),
            ("start", json!({"type":"integer","minimum":0,"maximum":510})),
            (
                "end",
                json!({"type":"integer","minimum":1,"maximum":511,"description":"inclusive clip-local frame; at most 120 consecutive frames"}),
            ),
            (
                "roi",
                json!({"type":"array","minItems":8,"maxItems":8,"items":{"type":"number","minimum":0,"maximum":1},"description":"positive convex TL TR BR BL reference plane in normalized canvas coordinates"}),
            ),
            (
                "masks",
                json!({"type":"array","minItems":2,"maxItems":120,"items":{"type":"object","additionalProperties":false,"required":["frame","visibility"],"properties":{"frame":{"type":"integer","minimum":0,"maximum":511},"visibility":mask_schema()}}}),
            ),
            (
                "max_features",
                json!({"type":"integer","minimum":8,"maximum":400}),
            ),
            ("min_distance", n("2..100 px")),
            ("window", json!({"type":"integer","minimum":3,"maximum":15})),
            ("levels", json!({"type":"integer","minimum":1,"maximum":5})),
            (
                "fb_threshold_px",
                n("strict forward-backward threshold .01..1 px"),
            ),
            (
                "holdout_every",
                json!({"type":"integer","minimum":2,"maximum":8}),
            ),
            (
                "min_train",
                json!({"type":"integer","minimum":8,"maximum":399}),
            ),
            (
                "min_heldout",
                json!({"type":"integer","minimum":4,"maximum":200}),
            ),
            (
                "min_train_hull_fraction",
                n("minimum surviving reference convex hull / declared ROI area .01..1"),
            ),
            (
                "min_heldout_hull_fraction",
                n("minimum held-out reference convex hull / declared ROI area .01..1"),
            ),
            (
                "max_heldout_p95_px",
                n("later measured fit must pass this p95 threshold .01..2"),
            ),
        ],
        &[
            "clip_id",
            "expect_source_sha256",
            "start",
            "end",
            "roi",
            "masks",
            "max_features",
            "min_distance",
            "window",
            "levels",
            "fb_threshold_px",
            "holdout_every",
            "min_train",
            "min_heldout",
            "min_train_hull_fraction",
            "min_heldout_hull_fraction",
            "max_heldout_p95_px",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command{name:"track_features_masked",description:"Measure planar features while excluding explicitly hidden pixels from every KLT operation. Exact SHA-bound original native CFR FFV1 plate and one reviewed binary KIMOPX01 visibility mask per consecutive frame. Hidden pixels zeroed before AND-reduced pyramids; full gradient and bilinear footprint required at each LK iteration, no clamping or renormalizing hidden samples. Permanent loss reasons and reference train/held-out hull admission; later fitting refuses inadequate coverage, carried rows, stale masks and excessive held-out residual. Fits are measured, not physical ground truth. No project edits.",mutates:false,schema,run}
}
fn parse_request(a: &Value) -> Result<Request, String> {
    if a.get("masks")
        .and_then(Value::as_array)
        .is_none_or(|m| !(2..=MAX_FRAMES).contains(&m.len()))
    {
        return Err(
            "masked tracking needs 2..120 explicit consecutive SHA-bound mask entries".into(),
        );
    }
    let r: Request =
        serde_json::from_value(a.clone()).map_err(|e| format!("masked tracking request: {e}"))?;
    Ok(r)
}
struct Prepared {
    clip: crate::model::Clip,
    original: String,
    roi: [P; 4],
    area: f64,
    w: usize,
    h: usize,
    n: usize,
}
fn prepare_request(ss: &Session, r: &Request) -> Result<Prepared, String> {
    if r.start >= r.end
        || r.end >= MAX_PREFIX
        || r.end - r.start + 1 != r.masks.len()
        || r.masks
            .iter()
            .enumerate()
            .any(|(i, m)| m.frame != r.start + i)
        || !(8..=400).contains(&r.max_features)
        || !(3..=15).contains(&r.window)
        || !(1..=5).contains(&r.levels)
        || !(2..=8).contains(&r.holdout_every)
        || r.min_train < 8
        || r.min_heldout < 4
        || r.min_train
            .checked_add(r.min_heldout)
            .is_none_or(|n| n > r.max_features)
        || !interval(r.min_distance as f64, 2., 100.)
        || !interval(r.fb_threshold_px, 0.01, 1.)
        || !interval(r.min_train_hull_fraction, 0.01, 1.)
        || !interval(r.min_heldout_hull_fraction, 0.01, 1.)
        || !interval(r.max_heldout_p95_px, 0.01, 2.)
    {
        return Err("invalid masked tracking profile: exact consecutive mask frames, explicit bounded KLT/fit coverage thresholds required".into());
    }
    let p = &ss.project;
    let (w, h) = (p.width as usize, p.height as usize);
    let n = w.checked_mul(h).ok_or("masked tracking canvas overflow")?;
    if w < 16
        || h < 16
        || n > MAX_PIXELS
        || n as u64 > crate::resource_limits::current().max_pixels
        || !p.fps.is_finite()
        || p.fps <= 0.
        || !p.v10()
        || !p.color_pipeline.enabled
        || p.color_pipeline.is_reference_display_master()
        || p.hdr_tonemap
        || p.color_tag_sanity
        || p.frame_blend_conform
    {
        return Err("masked tracking needs bounded current managed native canvas/clock; disable hdr_tonemap, color_tag_sanity and frame_blend_conform".into());
    }
    p.color_pipeline.validate()?;
    let mask_total = ((n as u64) * 16 + 16) * r.masks.len() as u64;
    if mask_total > MAX_MASK_BYTES {
        return Err("masked tracking aggregate mask byte budget exceeds 4GiB".into());
    }
    if p.tracks.iter().map(|t| t.clips.len()).sum::<usize>() != 1 {
        return Err("masked tracking requires an isolated single source clip to prevent unrelated or nested media decode".into());
    }
    let c = media_clip(ss, &r.clip_id)?;
    source_geometry(p, &c)?;
    if c.in_point != 0.
        || c.speed != 1.
        || c.reverse_picture.is_some()
        || c.grade_graph.is_some()
        || c.motion_blur != 0.
        || p.expr_scripts.iter().any(|s| s.clip_id == c.id)
        || c.props
            .get("audio_only")
            .is_some_and(|q| q.base != 0. || !q.keys.is_empty() || !q.expr.is_empty())
        || !c.start.is_finite()
        || c.start < 0.
        || ((c.start * p.fps).round() - c.start * p.fps).abs() > 1e-6
        || !c.duration.is_finite()
        || r.end as f64 / p.fps + 1e-4 >= c.duration
    {
        return Err("masked tracking needs untrimmed forward unit-speed source with exact aligned start; no drivers or effects".into());
    }
    let Source::Media { asset } = &c.source else {
        return Err("masked tracking source must be media".into());
    };
    let asset = p
        .assets
        .get(asset)
        .ok_or("masked tracking source asset missing")?;
    let original = p.resolve(&asset.path);
    if asset.width as usize != w
        || asset.height as usize != h
        || asset.fps != p.fps
        || !original.to_ascii_lowercase().ends_with(".mkv")
    {
        return Err("masked tracking source must be native-size/rate FFV1 Matroska; conform explicitly first".into());
    }
    if r.roi.iter().any(|x| !interval(*x, 0., 1.)) {
        return Err("masked tracking ROI must lie on the registered canvas".into());
    }
    let q = std::array::from_fn(|i| (r.roi[2 * i] * w as f64, r.roi[2 * i + 1] * h as f64));
    let area = convex_area(&q)
        .filter(|a| *a >= 100.)
        .ok_or("masked tracking ROI is not convex or has insufficient area")?;
    if (0..4).any(|i| cross(q[i], q[(i + 1) % 4], q[(i + 2) % 4]) <= 0.) {
        return Err("masked tracking ROI must have positive TL/TR/BR/BL order".into());
    }
    Ok(Prepared {
        clip: c,
        original,
        roi: q,
        area,
        w,
        h,
        n,
    })
}
fn pyramid_from(
    mask: Vec<u8>,
    b: &[u8],
    float: Option<&[f32]>,
    w: usize,
    h: usize,
    n: usize,
    i: usize,
    levels: usize,
) -> Result<Pyramid, String> {
    if b.len() != n * 4 || mask.len() != n {
        return Err("masked tracking registered decode size mismatch".into());
    }
    crate::resource_limits::reserve(n * 4)?;
    let mut gray = vec![0.; n];
    for (j, m) in mask.iter().enumerate() {
        if j % 65536 == 0 {
            crate::guard::check()
        }
        if *m == 1 {
            let k = j * 4;
            // Do not track invisible RGB under an allegedly visible
            // transparent pixel, or accept alpha rounded up in RGBA8.
            if float.map_or(b[k + 3] != 255, |v| v.len() != n * 4 || v[k + 3] != 1.0) {
                return Err(format!(
                    "masked tracking visible pixel {j} at frame {i} is not exactly opaque"
                ));
            }
            gray[j] = (0.299 * b[k] as f32 + 0.587 * b[k + 1] as f32 + 0.114 * b[k + 2] as f32)
                .clamp(0., 255.);
        }
    }
    Pyramid::new(gray, mask, w, h, levels)
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let t0 = Instant::now();
    let r = parse_request(a)?;
    let Prepared {
        clip: c,
        original,
        roi: q,
        area,
        w,
        h,
        n,
    } = prepare_request(ss, &r)?;
    let p = &ss.project;
    let binding = apply_fit::SourceBinding::capture(p, &c)?;
    let summary = apply_fit::SourceBinding::summary(&Ok(binding.clone()));
    if summary["file_sha256"].as_str() != Some(r.expect_source_sha256.as_str()) {
        return Err("masked tracking source SHA256 differs from reviewed file".into());
    }
    check_native_clock(&original, w, h, p.fps, r.end + 1)?;
    check_masked_format(&original)?;
    let mut cache = crate::render::Cache::new();
    let mut load = |i: usize| -> Result<Pyramid, String> {
        let mask = read_mask(&r.masks[i - r.start].visibility, w, h)?;
        let t = c.start + i as f64 / p.fps + 1e-4;
        crate::render::prepare_range(p, &mut cache, t, t)?;
        let f = cache
            .frames_of(&c.id)
            .filter(|f| !f.still && f.covers(i, i))
            .ok_or("masked tracking exact original frame missing; no nearest substitute")?;
        let b = f
            .get(i)
            .filter(|b| b.len() == n * 4)
            .ok_or("masked tracking registered decode size mismatch")?;
        pyramid_from(mask, b, f.get_float(i), w, h, n, i, r.levels)
    };
    let mut prev = load(r.start)?;
    let p0 = kernel::detect(&prev, &q, r.max_features, r.min_distance, r.window)?;
    if p0.len() < 8 {
        return Err("masked tracking lacks at least eight fully visible first-frame features in the reviewed plane".into());
    }
    let mut current = p0.clone();
    let mut current_alive = vec![true; p0.len()];
    let mut tr = vec![p0.clone()];
    let mut alive = vec![current_alive.clone()];
    let mut losses = Vec::new();
    let mut rows = vec![audit(&r, &p0, &current_alive, r.start, area, &prev)];
    let mut work = kernel::MAX_LK_WORK;
    for i in r.start + 1..=r.end {
        crate::guard::check();
        let cur = load(i)?;
        for j in 0..current.len() {
            if !current_alive[j] {
                continue;
            }
            match kernel::track(
                &prev,
                &cur,
                current[j],
                r.window,
                r.fb_threshold_px,
                &mut work,
            )? {
                Ok(v) => current[j] = v,
                Err(e) => {
                    current_alive[j] = false;
                    losses.push(LossEvent {
                        feature: j,
                        frame: i,
                        reason: e.label(),
                    });
                }
            }
        }
        rows.push(audit(&r, &p0, &current_alive, i, area, &cur));
        tr.push(current.clone());
        alive.push(current_alive.clone());
        prev = cur;
    }
    drop(prev);
    drop(load);
    drop(cache);
    binding.verify(p, &c)?;
    let mask_digest =
        crate::deps::sha256_hex(&serde_json::to_vec(&r.masks).map_err(|e| e.to_string())?);
    let profile = Profile {
        masks: r.masks,
        mask_digest,
        rows,
        losses,
        min_train: r.min_train,
        min_heldout: r.min_heldout,
        min_train_hull_fraction: r.min_train_hull_fraction,
        min_heldout_hull_fraction: r.min_heldout_hull_fraction,
        max_heldout_p95_px: r.max_heldout_p95_px,
        sealed: None,
    };
    profile.verify_masks(w, h)?;
    let seconds = t0.elapsed().as_secs_f64();
    let mut m = lock_t();
    let id = format!("tracks{}", m.len() + 1);
    let out = json!({"track_id":id,"clip_id":r.clip_id,"first_frame":r.start,"frames":r.end-r.start+1,"features":p0.len(),"alive_last":current_alive.iter().filter(|x|**x).count(),"source_binding":summary,"visibility":profile.info(),"seconds":seconds,"caveat":CAVEAT_HELDOUT});
    m.insert(
        id,
        TrackSet {
            binding: Ok(binding),
            clip_id: r.clip_id,
            first: r.start,
            fps: p.fps,
            w,
            h,
            roi: q,
            p0,
            tr,
            alive,
            hold_every: r.holdout_every,
            seconds,
            masked: Some(profile),
        },
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_hulls_reject_collinear_and_measure_known_rectangle() {
        assert_eq!(hull_area(vec![(0., 0.), (1., 0.), (2., 0.), (3., 0.)]), 0.);
        assert_eq!(
            hull_area(vec![
                (3., 3.),
                (7., 3.),
                (5., 4.),
                (7., 8.),
                (3., 8.),
                (3., 3.)
            ]),
            20.
        );
    }
}
