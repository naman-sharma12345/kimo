//! Scene Edit Detection's non-destructive razor. Only ordinary 1x picture
//! occurrences whose complete native clock is on the project lattice can be
//! split here. A plan is a commitment to source bytes, clip geometry and the
//! detector's hard-cut evidence, never a guessed asset or rounded timestamp.
use super::{analyse, Clock, MAX_ANALYSED};
use crate::{
    ext::kit::*,
    model::{Clip, Project, Source, TimeMode},
};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const CONTEXT: usize = 120; // native edges needed by the longest gradual search
const MAX_CUTS: usize = 512;
#[derive(Clone, Copy)]
struct Grid {
    num: i64,
    den: i64,
}
impl Grid {
    fn new(fps: f64) -> Result<Self, String> {
        for (num, den) in [
            (24000, 1001),
            (24, 1),
            (25, 1),
            (30000, 1001),
            (30, 1),
            (50, 1),
            (60000, 1001),
            (60, 1),
        ] {
            if fps == num as f64 / den as f64 {
                return Ok(Self { num, den });
            }
        }
        Err("scene razor requires an exact standard integer or NTSC picture clock, not a rounded label".into())
    }
    fn seconds(self, f: i64) -> f64 {
        f as f64 * self.den as f64 / self.num as f64
    }
    fn frame(self, t: f64, label: &str) -> Result<i64, String> {
        let raw = t * self.num as f64 / self.den as f64;
        let f = raw.round();
        if !raw.is_finite()
            || f < 0.
            || f > i32::MAX as f64
            || (raw - f).abs() > (16. * f64::EPSILON * raw.abs().max(1.)).min(1e-5)
        {
            return Err(format!("{label} is off the exact project picture lattice"));
        }
        Ok(f as i64)
    }
    fn numerator(self, pts: i64, c: &Clock) -> i128 {
        i128::from(pts - c.pts[0]) * i128::from(c.num) * i128::from(self.num)
    }
    fn denominator(self, c: &Clock) -> i128 {
        i128::from(c.den) * i128::from(self.den)
    }
    fn seekable(self, f: i64) -> bool {
        // FFmpeg's seconds seek is a microsecond clock. An exact native
        // picture on a fractional-microsecond boundary could otherwise be
        // silently skipped by the right piece's independently seeking decoder.
        i128::from(f) * i128::from(self.den) * 1_000_000 % i128::from(self.num) == 0
    }
    fn duration(self, a: i64, b: i64) -> Result<f64, String> {
        let (x, y) = (self.seconds(a), self.seconds(b));
        let d = y - x;
        if d <= 0. || x + d != y {
            return Err("scene razor endpoints cannot be projected without changing a represented record edge".into());
        }
        Ok(d)
    }
}
#[derive(Clone, Debug)]
struct Cut {
    source_ordinal: usize,
    pts: i64,
    source_frame: i64,
    record_frame: i64,
}

fn reference(v: &Value, id: &str, name: Option<&str>) -> bool {
    let contains = |s: &str| {
        s.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .any(|x| x == id)
            || name.is_some_and(|n| !n.is_empty() && s.contains(&format!("@{n}")))
    };
    match v {
        Value::String(s) => contains(s),
        Value::Array(a) => a.iter().any(|x| reference(x, id, name)),
        Value::Object(o) => o.iter().any(|(k, x)| contains(k) || reference(x, id, name)),
        _ => false,
    }
}
fn referenced<T: serde::Serialize>(v: &T, c: &Clip) -> Result<bool, String> {
    Ok(reference(
        &serde_json::to_value(v).map_err(|e| e.to_string())?,
        &c.id,
        c.name.as_deref(),
    ))
}
fn validate_occurrence(p: &Project, tid: &str, c: &Clip) -> Result<String, String> {
    let Source::Media { asset } = &c.source else {
        return Err("scene razor requires a direct top-level original picture media clip".into());
    };
    if c.speed != 1.
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || !c.speed_blend.is_off()
        || c.transition_in.is_some()
        || c.posterize_fps != 0.
        || !c.effects.is_empty()
        || c.grade_graph.is_some()
        || c.mask.is_some()
        || c.corners.is_some()
        || c.echo.is_some()
        || c.motion_path.is_some()
        || c.motion_blur != 0.
        || c.parent.is_some()
        || c.text_fx.is_some()
        || c.blend != "normal"
        || !c.inherit.is_default()
    {
        return Err("scene razor is a strict cut-only occurrence operation: retime, transition, transformed, temporal or effect-bearing clips must be flattened/conformed first".into());
    }
    let defaults = crate::model::default_props();
    for (k, v) in &c.props {
        let allowed = if k == "fit" {
            matches!(v.base, 0. | 1. | 2.)
        } else {
            defaults.get(k).map(|p| p.base) == Some(v.base)
        };
        if !allowed || !v.keys.is_empty() || !v.expr.is_empty() {
            return Err(format!(
                "scene razor cannot preserve transformed/animated property {k}; flatten first"
            ));
        }
    }
    // Even muted sound must not carry split edits or filter history that
    // would reset on independent clip pieces when a user later unmutes them.
    let mut sound = c.audio.clone();
    sound.mute = false;
    if serde_json::to_value(sound).map_err(|e| e.to_string())?
        != serde_json::to_value(crate::model::Audio::default()).map_err(|e| e.to_string())?
    {
        return Err("scene razor does not slice clip audio processing, gain automation or J/L edits; separate sound first".into());
    }
    if p.frame_blend_conform
        || p.adaptive_denoise
        || p.comp3d.is_some()
        || !p.expr_scripts.is_empty()
        || !p.hooks.is_empty()
        || !p.grade_scopes.timeline.is_empty()
    {
        return Err("scene razor requires direct picture evaluation without project temporal interpolation, adaptive denoise, scene/script hooks or timeline grade".into());
    }
    if p.proxies.enabled && p.proxies.entries.contains_key(asset) {
        return Err("disable the occurrence's proxy for scene razor; detection and exact cuts use the original source clock".into());
    }
    if p.grade_scopes.clip_has_grade(&c.id)
        || referenced(&p.grade_scopes, c)?
        || referenced(&p.links, c)?
        || referenced(&p.occluders, c)?
        || referenced(&p.editorial.av_links, c)?
        || referenced(&p.editorial.captions, c)?
        || referenced(&p.editorial.cue_words, c)?
        || referenced(&p.editorial.group_origins, c)?
        || p.editorial.multicams.values().any(|m| m.track_id == tid)
        || referenced(&p.editorial.multicams, c)?
    {
        return Err("scene razor refuses linked, graded, multicam, caption-bound, grouped-origin or otherwise referenced occurrences; use the owning editorial operation".into());
    }
    // Check direct and nested layer inputs, parents and generic string
    // references. Potential unknown inputs are refused instead of quietly
    // redirecting only the left scene to a former full-duration donor.
    for other in p.tracks.iter().flat_map(|t| &t.clips) {
        crate::guard::check();
        if other.id != c.id
            && other.transition_in.as_ref().is_some_and(|tr| {
                other.start < c.start + c.duration && other.start + tr.duration > c.start
            })
        {
            return Err(format!("scene razor intersects another clip {}'s transition; flatten or move that transition first",other.id));
        }
        if other.id != c.id && referenced(other.as_ref(), c)? {
            return Err(format!("scene razor target is referenced by clip {}; flatten or remove the dependency first",other.id));
        }
    }
    Ok(asset.clone())
}

struct Plan {
    token: String,
    report: Value,
    ti: usize,
    ci: usize,
    clip: Clip,
    grid: Grid,
    record_in: i64,
    record_out: i64,
    source_in: i64,
    cuts: Vec<Cut>,
    path: PathBuf,
    fingerprint: crate::proxy::Fingerprint,
}
fn build(p: &Project, a: &Value) -> Result<Plan, String> {
    let id = str_arg(a, "clip_id")?;
    let positions: Vec<_> = p
        .tracks
        .iter()
        .enumerate()
        .flat_map(|(ti, t)| {
            t.clips
                .iter()
                .enumerate()
                .filter_map(move |(ci, c)| (c.id == id).then_some((ti, ci)))
        })
        .collect();
    if positions.len() != 1 {
        return Err("scene razor needs one unambiguous top-level clip ID".into());
    }
    let (ti, ci) = positions[0];
    let track = &p.tracks[ti];
    if p.tracks.iter().filter(|t| t.id == track.id).count() != 1 {
        return Err("scene razor target track identity is ambiguous".into());
    }
    if track.locked {
        return Err("scene razor target track is locked".into());
    }
    let clip = track.clips[ci].as_ref().clone();
    let asset_id = validate_occurrence(p, &track.id, &clip)?;
    let grid = Grid::new(p.fps)?;
    let record_in = grid.frame(clip.start, "record in")?;
    let record_len = grid.frame(clip.duration, "record duration")?;
    let record_out = record_in
        .checked_add(record_len)
        .filter(|x| *x <= i64::from(i32::MAX))
        .ok_or("record extent overflow")?;
    let source_in = grid.frame(clip.in_point, "source in")?;
    let source_out = source_in
        .checked_add(record_len)
        .filter(|x| *x <= i64::from(i32::MAX))
        .ok_or("source extent overflow")?;
    if record_len < 2
        || clip.start != grid.seconds(record_in)
        || clip.in_point != grid.seconds(source_in)
        || clip.start + clip.duration != grid.seconds(record_out)
    {
        return Err("scene razor requires canonical represented frame endpoints and at least two project pictures; snap the occurrence to exact frame boundaries first".into());
    }
    if !grid.seekable(source_in) {
        return Err("source in is not exactly seekable on FFmpeg's microsecond input clock; conform the source first".into());
    }
    let orig = p
        .assets
        .get(&asset_id)
        .ok_or("scene razor source asset missing")?;
    let path = PathBuf::from(p.resolve(&orig.path));
    if crate::render::is_still_path(&orig.path) || orig.path.ends_with(".kimopx") {
        return Err(
            "scene razor requires original timed video, not a still or proxy pixel file".into(),
        );
    }
    let fp = crate::proxy::fingerprint(&path)?;
    crate::media_pins::verify_fingerprint(p,&asset_id,&fp)?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().export_timeout_s))
        .ok_or("scene razor deadline overflow")?;
    let clock = Clock::index(&path, deadline)?;
    if orig.width as usize != clock.w
        || orig.height as usize != clock.h
        || !orig.duration.is_finite()
        || orig.duration + 1e-9 < grid.seconds(source_out)
    {
        return Err("imported asset geometry or source duration no longer agrees with the native picture extent; re-import the verified original".into());
    }
    if !clock.zero_origin {
        return Err("scene razor requires the native first picture and container seek origin to agree at zero; conform the original first".into());
    }
    if clock.has_audio && !clip.audio.mute {
        return Err("scene razor accepts audio-free or explicitly muted embedded audio only; separate/unlink sound first for sample-continuous audio".into());
    }
    let den = grid.denominator(&clock);
    let src0 = i128::from(source_in) * den;
    let src1 = i128::from(source_out) * den;
    let native0 = clock
        .pts
        .partition_point(|t| grid.numerator(*t, &clock) < src0);
    let native1 = clock
        .pts
        .partition_point(|t| grid.numerator(*t, &clock) < src1);
    if native0 >= native1
        || clock
            .pts
            .get(native0)
            .is_none_or(|t| grid.numerator(*t, &clock) != src0)
        || clock
            .end
            .is_none_or(|end| grid.numerator(end, &clock) < src1)
    {
        return Err("scene razor source in must start on an actual decoded native picture and out must be inside the proved native picture extent".into());
    }
    for (i, t) in clock.pts.iter().enumerate().take(native1).skip(native0) {
        if grid.numerator(*t, &clock) % den != 0 {
            return Err(format!("native picture {i} (PTS {t}) falls between project frame ticks; losslessly conform the original before exact scene razor"));
        }
    }
    let first = native0.saturating_sub(CONTEXT);
    let out = native1.saturating_add(CONTEXT).min(clock.pts.len());
    if out - first < 2 || out - first > MAX_ANALYSED {
        return Err("scene razor occurrence plus detector context exceeds the native range limit; use shorter occurrences".into());
    }
    let mut args = a.clone();
    let obj = args
        .as_object_mut()
        .ok_or("scene razor arguments must be an object")?;
    obj.insert("first_ordinal".into(), json!(first));
    obj.insert("out_ordinal".into(), json!(out));
    let detection = analyse(&asset_id, &path, &fp.stamp, &clock, &args, deadline)?;
    let final_fp = crate::proxy::fingerprint(&path)?;
    if fp.sha256 != final_fp.sha256 || fp.stamp != final_fp.stamp {
        return Err("original source bytes changed during scene razor planning".into());
    }
    let mut cuts = Vec::new();
    let mut candidates = Vec::new();
    let mut excluded = Vec::new();
    for item in detection["events"]
        .as_array()
        .ok_or("internal native detection events missing")?
    {
        let i = item["source_ordinal"]
            .as_u64()
            .and_then(|x| usize::try_from(x).ok())
            .ok_or("internal native scene ordinal missing")?;
        if i <= native0 || i >= native1 {
            continue;
        }
        if item["kind"] != "hard_cut" {
            excluded.push(item.clone());
            continue;
        }
        let pts = *clock
            .pts
            .get(i)
            .ok_or("native scene ordinal out of range")?;
        let n = grid.numerator(pts, &clock);
        if n % den != 0 {
            return Err("detected cut is between project frame ticks; conform before razor".into());
        }
        let source_frame = i64::try_from(n / den).map_err(|_| "source frame overflow")?;
        let record_frame = record_in + source_frame - source_in;
        if !(record_in < record_frame && record_frame < record_out) {
            return Err("native hard-cut occurrence mapping left its record span".into());
        }
        // Keep even an exact but non-seekable boundary visible in the plan;
        // it cannot be selected for application.
        let mut evidence = item.clone();
        evidence["source_grid_frame"] = json!(source_frame);
        evidence["timeline_frame"] = json!(record_frame);
        evidence["timeline_seconds"] = json!(grid.seconds(record_frame));
        if grid.seekable(source_frame) {
            evidence["eligible"] = json!(true);
            cuts.push(Cut {
                source_ordinal: i,
                pts,
                source_frame,
                record_frame,
            });
        } else {
            evidence["eligible"] = json!(false);
            evidence["reason"]=json!("exact source PTS is not representable on FFmpeg's microsecond seek clock; conform before applying this cut");
        }
        candidates.push(evidence);
    }
    if candidates.len() > MAX_CUTS {
        return Err(format!(
            "scene razor has more than {MAX_CUTS} hard-cut candidates; use smaller occurrences"
        ));
    }
    if cuts
        .windows(2)
        .any(|w| w[0].record_frame >= w[1].record_frame)
    {
        return Err("nonmonotone scene-cut evidence".into());
    }
    let token_object = json!({
        "version":1,"asset":asset_id,"source_sha256":fp.sha256,"source_stamp":fp.stamp,
        "resolved_path":path.to_string_lossy(),"asset_record":orig,"track_id":track.id,"clip":clip,
        "project_rate":{"num":grid.num,"den":grid.den},"native_clock":detection["native_time_base"],
        "analyzer_parameters":detection["parameters"],
        "candidates":candidates.iter().map(|v|json!([v["source_ordinal"],v["source_pts"],v["timeline_frame"],v["eligible"]])).collect::<Vec<_>>()
    });
    let token =
        crate::deps::sha256_hex(&serde_json::to_vec(&token_object).map_err(|e| e.to_string())?);
    let report = json!({
        "plan_id":token,"clip_id":id,"asset_id":asset_id,"track_id":track.id,
        "source_sha256":fp.sha256,"source_bytes":fp.stamp.bytes,
        "native_time_base":detection["native_time_base"],"source_frame_count":clock.pts.len(),
        "source_native_range":{"first_ordinal":native0,"out_exclusive_ordinal":native1},
        "analysis_range":detection["range"],"project_rate":{"num":grid.num,"den":grid.den},
        "occurrence":{"record_in_frame":record_in,"record_out_exclusive_frame":record_out,"source_in_grid_frame":source_in,"source_out_exclusive_grid_frame":source_out},
        "hard_cut_candidates":candidates,"applicable_cut_count":cuts.len(),"non_cut_events_not_applied":excluded,
        "analyzer_parameters":detection["parameters"],"project_changed":false,
        "note":"Only exact-grid, microsecond-seekable source hard cuts strictly inside this occurrence are eligible; fades/flashes/dissolves are advisory. Apply recomputes evidence and checks source SHA-256 and occurrence identity. The original clip ID/name remains on the first piece; new cuts get unique clip IDs while copying role/tags."
    });
    Ok(Plan {
        token,
        report,
        ti,
        ci,
        clip,
        grid,
        record_in,
        record_out,
        source_in,
        cuts,
        path,
        fingerprint: fp,
    })
}
fn plan(ss: &mut Session, a: &Value) -> Result<Value, String> {
    Ok(build(&ss.project, a)?.report)
}
fn selection(p: &Plan, a: &Value) -> Result<Vec<Cut>, String> {
    let eligible: BTreeSet<_> = p.cuts.iter().map(|x| x.source_ordinal).collect();
    let want = match a.get("source_ordinals") {
        None => {
            if p.report["hard_cut_candidates"]
                .as_array()
                .map_or(0, |v| v.len())
                != eligible.len()
            {
                return Err("one or more native cuts are not exactly seekable; explicitly select eligible source_ordinals or conform before applying all".into());
            }
            eligible
        }
        Some(v) => {
            let arr = v
                .as_array()
                .ok_or("source_ordinals must be an array of eligible native source ordinals")?;
            if arr.len() > MAX_CUTS {
                return Err("too many scene razor selections".into());
            }
            let mut out = BTreeSet::new();
            for x in arr {
                let i = x
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("invalid source ordinal")?;
                if !eligible.contains(&i) || !out.insert(i) {
                    return Err(
                        "source_ordinals contains unknown, ineligible or duplicate native cut"
                            .into(),
                    );
                }
            }
            out
        }
    };
    if want.is_empty() {
        return Err("no applicable hard cuts selected".into());
    }
    Ok(p.cuts
        .iter()
        .filter(|c| want.contains(&c.source_ordinal))
        .cloned()
        .collect())
}
fn apply(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let expected = str_arg(a, "plan_id")?;
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("plan_id must be the SHA-256 returned by plan_source_scene_razor".into());
    }
    let p = build(&ss.project, a)?;
    if p.token != expected {
        return Err("scene razor plan is stale or does not match current original bytes, occurrence, rate or analysis parameters; replan".into());
    }
    let cuts = selection(&p, a)?;
    let mut candidate = ss.project.clone();
    let bounds = std::iter::once(p.record_in)
        .chain(cuts.iter().map(|c| c.record_frame))
        .chain(std::iter::once(p.record_out))
        .collect::<Vec<_>>();
    fn ids(tracks: &[crate::model::Track], out: &mut BTreeSet<String>) {
        for c in tracks.iter().flat_map(|t| &t.clips) {
            out.insert(c.id.clone());
            if let Source::Precomp { tracks, .. } = &c.source {
                ids(tracks, out);
            }
        }
    }
    let mut used = BTreeSet::new();
    ids(&candidate.tracks, &mut used);
    let mut pieces = Vec::new();
    let mut segments = Vec::new();
    for (i, w) in bounds.windows(2).enumerate() {
        crate::guard::check();
        let mut c = p.clip.clone();
        if i > 0 {
            c.id = candidate.gen_id("clip");
            if !used.insert(c.id.clone()) {
                return Err("scene razor generated ID collides with an existing clip; repair project identity".into());
            }
            c.name = None;
        }
        c.start = p.grid.seconds(w[0]);
        c.duration = p.grid.duration(w[0], w[1])?;
        c.in_point = p.grid.seconds(p.source_in + w[0] - p.record_in);
        segments.push(json!({"clip_id":c.id,"timeline_in_frame":w[0],"timeline_out_exclusive_frame":w[1],"source_in_grid_frame":p.source_in+w[0]-p.record_in,"source_out_exclusive_grid_frame":p.source_in+w[1]-p.record_in}));
        pieces.push(Arc::new(c));
    }
    // Replace only this paint position. IDs before/after this occurrence,
    // every unrelated edit, original assets and all source bytes remain.
    candidate.tracks[p.ti].clips.splice(p.ci..p.ci + 1, pieces);
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    let now = crate::proxy::fingerprint(&p.path)?;
    if now.sha256 != p.fingerprint.sha256 || now.stamp != p.fingerprint.stamp {
        return Err("scene razor source changed before atomic commit".into());
    }
    let chosen=cuts.iter().map(|c|json!({"source_ordinal":c.source_ordinal,"source_pts":c.pts,"source_grid_frame":c.source_frame,"timeline_frame":c.record_frame})).collect::<Vec<_>>();
    ss.project = candidate;
    Ok(
        json!({"plan_id":p.token,"cuts":chosen,"segments":segments,"split_count":cuts.len(),"project_changed":true,"original_clip_id":p.clip.id,"record_duration_preserved":true,"source_identity_preserved":true}),
    )
}
fn params() -> Vec<(&'static str, Value)> {
    vec![
        (
            "clip_id",
            s("one direct cut-only original picture occurrence"),
        ),
        (
            "analysis_side",
            json!({"type":"integer","minimum":32,"maximum":96,"default":80}),
        ),
        (
            "translation_radius",
            json!({"type":"integer","minimum":0,"maximum":12,"default":6}),
        ),
        ("sensitivity", n("0..1; same as detect_source_scenes")),
        (
            "threshold",
            n("normalized compensated cut threshold 0.08..0.5"),
        ),
        (
            "max_flash_s",
            n("short exposure return bound 0.03..0.5 seconds"),
        ),
        ("max_gradual_s", n("convex gradual search 0.1..4s")),
    ]
}
pub(super) fn commands() -> Vec<Command> {
    let mut confirmed = params();
    confirmed.extend([("plan_id",s("SHA-256 from plan_source_scene_razor with same options")),("source_ordinals",json!({"type":"array","items":{"type":"integer","minimum":1},"description":"optional exact eligible native cut ordinals; omitted means all, refused if any hard cut is ineligible"}))]);
    vec![Command{name:"plan_source_scene_razor",description:"Plan nondestructive picture cuts from native hard-cut evidence, mapping exact source PTS into a selected timeline occurrence. Strict 1x, grid-aligned, microsecond-seekable audio-free/muted direct picture only; no project mutation.",mutates:false,schema:obj(params(),&["clip_id"]),run:plan},
        Command{name:"apply_source_scene_razor",description:"Apply confirmed exact native hard-cut scene razor plan atomically to one picture occurrence. Reanalyzes original SHA-256 and geometry; preserves track order, outer span and source offsets; refuses stale or ineligible cuts; one undo.",mutates:true,schema:obj(confirmed,&["clip_id","plan_id"]),run:apply}]
}
