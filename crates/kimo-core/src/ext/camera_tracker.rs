//! 3D camera tracker finishing tools on top of a stored camera solve (After Effects 3D Camera Tracker class): set_ground_plane (orient and scale the
//! solved scene from tracked ground points), place_at_track (a 3D layer sitting on a solved point), export_st_map (16-bit ST map of the solved lens),
//! plus the non-destructive `lens_undistort` / `lens_redistort` effects. Lens model: Brown-Conrady k1, k2, p1, p2 (sfm::distort_norm, OpenCV order).
use super::camera_solve::{apply_keys, getrec, lens_plate_geometry, solve_intr, STORE};
use super::kit::*;
use super::track_diag::SourceBinding;
use crate::keyframe::Prop;
use crate::effects::{Frame, Params};
use crate::sfm;
use std::collections::BTreeMap;
#[path = "camera_tracker/verified_lens.rs"]
pub(crate) mod verified_lens;

/// Layer scale that makes a solid/text placed at point `pi` show at its nominal pixel size on the solve's first registered frame: the
/// layer sits at camera depth z = (R X + t)_z * scale_px px, where kimo's pinhole (focal f) draws it at f / z, so scale = z / f. 1 if the
/// point is not in front of that camera.
fn depth_scale(sol: &sfm::Solution, pi: usize, scale_px: f64) -> f64 {
    let z = sol.poses.iter().flatten().next().map(|p| p.apply(&sol.points[pi])[2] * scale_px).unwrap_or(0.0);
    if z.is_finite() && z > 0.0 && sol.intr.f > 0.0 { z / sol.intr.f } else { 1.0 }
}
fn set_scale(c: &mut crate::model::Clip, s: f64) { c.props.entry("scale".to_string()).or_insert(crate::keyframe::Prop::new(1.0)).base = s; }
/// Solved point (solver units) -> Kimo world pixels, the mapping apply_camera_solve's cam_* keys assume: world = X * scale_px + (0, 0, -f).
pub fn kimo_pos(x: &sfm::V3, f: f64, scale_px: f64) -> [f64; 3] { [x[0] * scale_px, x[1] * scale_px, x[2] * scale_px - f] }

// ---------- lens effects ----------
fn lens_check(kind: &str, k: &sfm::Intr) -> Result<(), String> {
    let ok = k.f.is_finite() && k.f >= 1.0 && k.cx.is_finite() && k.cy.is_finite() && [k.k1, k.k2].iter().all(|v| v.is_finite() && v.abs() <= 1.0) && [k.p1, k.p2].iter().all(|v| v.is_finite() && v.abs() <= 0.2);
    if ok { Ok(()) } else { Err(format!("{kind}: bad lens parameters (focal >= 1 px, |k1|,|k2| <= 1, |p1|,|p2| <= 0.2)")) }
}
// A persistent calibration uses ordinary editable lens parameters, but
// names the pixel grid where focal_px was measured. Do not silently stretch a
// square-pixel Brown-Conrady model onto a differently proportioned canvas.
const CAL_W: &str = "calibration_width";
const CAL_H: &str = "calibration_height";
const CAL_SHA: &str = "camera_lens_source_sha256";
fn calibration_size(kind: &str, params: &Params) -> Result<Option<(usize,usize)>,String> {
    if !params.contains_key(CAL_W) && !params.contains_key(CAL_H) { return Ok(None); }
    if [CAL_W,CAL_H].iter().all(|n|params.get(*n).is_some_and(|p|p.base==0.&&p.keys.is_empty()&&p.expr.is_empty())){return Ok(None);}
    let dim=|n:&str| -> Result<usize,String> {
        let p=params.get(n).ok_or_else(||format!("{kind}: both calibration_width and calibration_height are required"))?;
        if !p.keys.is_empty() || !p.expr.is_empty() || p.base.fract()!=0. || !(1.0..=16384.0).contains(&p.base) {
            return Err(format!("{kind}: {n} must be a constant whole dimension in 1..=16384"));
        }
        Ok(p.base as usize)
    };
    Ok(Some((dim(CAL_W)?,dim(CAL_H)?)))
}
fn calibrated_lens(kind: &str, params:&Params, strings:&BTreeMap<String,String>,w:usize,h:usize,t:f64) -> Result<Option<sfm::Intr>,String> {
    let Some((cw,ch))=calibration_size(kind,params)? else {
        if strings.contains_key(CAL_SHA){return Err(format!("{kind}: saved lens provenance requires its explicit calibration dimensions"));}
        return Ok(None);
    };
    if let Some(digest)=strings.get(CAL_SHA){
        if digest.len()!=64||!digest.bytes().all(|b|b.is_ascii_hexdigit()){return Err(format!("{kind}: malformed calibration source SHA-256"));}
    }
    if strings.contains_key("solve_id") {return Err(format!("{kind}: persistent calibration and session solve_id are mutually exclusive"));}
    if w==0 || h==0 || w as u128*ch as u128 != h as u128*cw as u128 {
        return Err(format!("{kind}: calibration aspect {cw}x{ch} does not match {w}x{h}; recalibrate the fitted plate instead of silently stretching its lens"));
    }
    let g=|n:&str,d:f64|params.get(n).map(|x|x.at(t)).unwrap_or(d);
    let f=g("focal_px",0.);
    if !f.is_finite()||f<1. {return Err(format!("{kind}: a persistent calibration requires explicit focal_px >= 1; no latest-solve fallback"));}
    let k=sfm::Intr { f:f*(h as f64/ch as f64), cx:g("cx",0.5)*w as f64,cy:g("cy",0.5)*h as f64,
        k1:g("k1",0.),k2:g("k2",0.),p1:g("p1",0.),p2:g("p2",0.) };
    lens_check(kind,&k)?;
    Ok(Some(k))
}
/// Lens model for a w x h frame. strings.solve_id: the whole model (focal, principal point, k1, k2, p1, p2) of that stored solve, scaled from the
/// solve's frame size. Otherwise explicit params; focal_px 0 takes the focal of the latest solve (an all-zero lens needs no focal at all).
fn lens_for_frame(kind: &str, params: &Params, strings: &BTreeMap<String, String>, w: usize, h: usize, t: f64) -> Result<sfm::Intr, String> {
    if let Some(k)=calibrated_lens(kind,params,strings,w,h,t)? {return Ok(k);}
    let g = |k: &str, d: f64| params.get(k).map(|x| x.at(t)).unwrap_or(d);
    if let Some(id) = strings.get("solve_id") {
        let (_, ki, sw, sh) = solve_intr(Some(id.as_str())).ok_or_else(|| format!("{kind}: no camera solve '{id}' in this session (solves are not saved with the project)"))?;
        let (sx, sy) = (w as f64 / sw.max(1) as f64, h as f64 / sh.max(1) as f64); let k = sfm::Intr { f: ki.f * sy, cx: ki.cx * sx, cy: ki.cy * sy, ..ki }; lens_check(kind, &k)?; return Ok(k);
    }
    let (k1, k2, p1, p2) = (g("k1", 0.0), g("k2", 0.0), g("p1", 0.0), g("p2", 0.0)); let mut f = g("focal_px", 0.0);
    if f <= 0.0 { f = match solve_intr(None) { Some((_, ki, _, sh)) => ki.f * h as f64 / sh.max(1) as f64, None if k1 == 0.0 && k2 == 0.0 && p1 == 0.0 && p2 == 0.0 => h.max(1) as f64, None => return Err(format!("{kind}: focal_px is 0 and no camera solve exists; set focal_px or strings.solve_id")) }; }
    let k = sfm::Intr { f, cx: g("cx", 0.5) * w as f64, cy: g("cy", 0.5) * h as f64, k1, k2, p1, p2 }; lens_check(kind, &k)?; Ok(k)
}
/// Alpha-weighted bilinear sample at continuous position (sx, sy) (pixel centres at +0.5). None when the position is outside the pixel-centre grid.
fn sample(src: &[f32], w: usize, h: usize, sx: f64, sy: f64) -> Option<[f32; 4]> {
    let (fx, fy) = (sx - 0.5, sy - 0.5); let e = 1e-6; let (mx, my) = ((w - 1) as f64, (h - 1) as f64);
    if !(fx >= -e && fy >= -e && fx <= mx + e && fy <= my + e) { return None; }
    let (fx, fy) = (fx.clamp(0.0, mx), fy.clamp(0.0, my)); let (x0, y0) = (fx.floor() as usize, fy.floor() as usize); let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (ax, ay) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32); let mut acc = [0f32; 4];
    for (xx, yy, wt) in [(x0, y0, (1.0 - ax) * (1.0 - ay)), (x1, y0, ax * (1.0 - ay)), (x0, y1, (1.0 - ax) * ay), (x1, y1, ax * ay)] {
        let i = (yy * w + xx) * 4; let a = src[i + 3] * wt; acc[0] += src[i] * a; acc[1] += src[i + 1] * a; acc[2] += src[i + 2] * a; acc[3] += a; }
    if acc[3] > 0.0 { Some([acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3], acc[3]]) } else { Some([0.0; 4]) }
}
/// `lens_undistort`: output pixel (ideal pinhole) samples the source at distort_px(ideal). `lens_redistort`: output pixel (distorted) samples the
/// source at undistort_px(distorted). Exact per-pixel inverse mapping, bilinear, positions outside the source stay transparent.
pub fn lens_effect(kind: &str, params: &Params, strings: &BTreeMap<String, String>, f: &mut Frame, t: f64) -> Result<(), String> {
    if f.w == 0 || f.h == 0 { return Ok(()); }
    let k = lens_for_frame(kind, params, strings, f.w, f.h, t)?; let undist = kind == "lens_undistort"; let src = f.d.clone(); let (w, h) = (f.w, f.h);
    for y in 0..h { crate::guard::check(); for x in 0..w { let o = (x as f64 + 0.5, y as f64 + 0.5); let s = if undist { sfm::distort_px(o, &k) } else { sfm::undistort_px(o, &k) };
        let i = (y * w + x) * 4; f.d[i..i + 4].copy_from_slice(&sample(&src, w, h, s.0, s.1).unwrap_or([0.0; 4])); } }
    Ok(())
}

// The exact static lens data written by attach_camera_lens. Keep the
// source-to-scene bridge on the same normalization and provenance contract.
fn saved_calibration_params(k: sfm::Intr, w: usize, h: usize) -> Params {
    [("focal_px", k.f), ("cx", k.cx / w as f64), ("cy", k.cy / h as f64),
        ("k1", k.k1), ("k2", k.k2), ("p1", k.p1), ("p2", k.p2),
        (CAL_W, w as f64), (CAL_H, h as f64)]
        .into_iter().map(|(n,v)| (n.to_string(), Prop::new(v))).collect()
}
/// Validate the actual single calibrated lens effect, not merely a caller
/// assertion that a plate has been corrected. No dependency reads here.
pub(super) fn matches_attached_lens(
    e: &crate::model::Effect, k: sfm::Intr, w: usize, h: usize, sha: &str,
) -> Result<(), String> {
    let expected = saved_calibration_params(k, w, h);
    if e.kind != "lens_undistort" || e.strings.len() != 1
        || e.strings.get(CAL_SHA).map(String::as_str) != Some(sha)
        || e.params.len() != expected.len()
        || expected.iter().any(|(n,p)| !e.params.get(n).is_some_and(|v|
            v.base == p.base && v.keys.is_empty() && v.expr.is_empty()))
    {
        return Err("plate must carry exactly the unchanged attached calibration from this solve".into());
    }
    calibrated_lens(&e.kind, &e.params, &e.strings, w, h, 0.)?
        .ok_or("attached lens lacks calibration dimensions")?;
    Ok(())
}

// ---------- Persist a bound solved lens as a non-destructive plate effect ----------
fn attach_camera_lens(ss:&mut Session,a:&Value)->Result<Value,String> {
    let args=a.as_object().ok_or("arguments must be an object")?;
    for k in args.keys(){if !["solve_id","clip_id","dry_run","expect_revision"].contains(&k.as_str()){return Err(format!("unknown argument '{k}'"));}}
    let id=str_arg(a,"solve_id")?;
    let cid=str_arg(a,"clip_id")?;
    if id.trim().is_empty()||cid.trim().is_empty(){return Err("solve_id and clip_id must be nonempty explicit IDs".into());}
    let dry=match a.get("dry_run"){None=>true,Some(v)=>v.as_bool().ok_or("dry_run must be boolean")?};
    let rev=crate::ext::batch::revision(ss);
    let expected=match a.get("expect_revision"){None=>None,Some(v)=>Some(v.as_str().ok_or("expect_revision must be a string")?)};
    if !dry&&expected.is_none(){return Err("dry_run:false requires expect_revision from rehearsal".into());}
    if expected.is_some_and(|v|v!=rev.as_str()){return Err("project_drift: changed since rehearsal; dry-run attach_camera_lens again".into());}
    // Never hash source media under the global solve lock. The lens and
    // binding are immutable for a solve (ground reorientation changes poses).
    let (binding,rw,rh,k,registered,rms,samples,first_frame,sample_fps)={
        let m=STORE.lock().unwrap_or_else(|e|e.into_inner());
        let r=m.get(id).ok_or("no such camera solve; run solve_camera on this plate")?;
        if r.clip_id!=cid{return Err("solve belongs to a different source clip; do not guess a lens from another plate".into());}
        (r.binding.clone(),r.w,r.h,r.sol.intr,r.sol.registered,r.sol.rms,r.sol.poses.len(),r.f0,r.fps)
    };
    let p=&ss.project;
    let c=p.find_clip(cid).ok_or("source clip no longer exists")?;
    lens_plate_geometry(p,c).map_err(|e|format!("camera lens requires raw decoded plate: {e}"))?;
    let track=p.tracks.iter().find(|tr|tr.clips.iter().any(|x|x.id==cid)).ok_or("source track missing")?;
    if track.locked{return Err("source track locked; unlock before attaching lens".into());}
    let bound=binding.as_ref().map_err(|e|format!("camera lens unbound: {e}; re-run solve_camera on an isolated raw plate"))?;
    bound.verify(p,c).map_err(|e|format!("camera_lens_source_drift: {e}; re-run solve_camera"))?;
    if rw!=p.width as usize||rh!=p.height as usize||rw==0||rh==0{return Err("source canvas changed since solve".into());}
    if registered<3||!rms.is_finite(){return Err("camera solve has insufficient finite registered-frame evidence".into());}
    lens_check("attach_camera_lens",&k)?;
    let params = saved_calibration_params(k, rw, rh);
    let proof=SourceBinding::summary(&binding);
    let sha=proof["file_sha256"].as_str().ok_or("missing bound source hash")?.to_string();
    let strings=BTreeMap::from([(CAL_SHA.to_string(),sha.clone())]);
    // Exercise exactly the renderer's new portable branch before mutation.
    let _=calibrated_lens("attach_camera_lens",&params,&strings,rw,rh,0.)?.ok_or("missing calibration")?;
    let mut out=json!({"ready":true,"dry_run":dry,"applied":false,"revision":rev,"clip_id":cid,"solve_id":id,
        "source_binding":proof,"calibration_size":[rw,rh],"lens":{"focal_px":k.f,"cx":k.cx,"cy":k.cy,"k1":k.k1,"k2":k.k2,"p1":k.p1,"p2":k.p2},
        "registered":registered,"solved_samples":samples,"first_source_clip_frame":first_frame,"sample_fps":sample_fps,"reprojection_rms_px":rms,
        "principal_offset_px":[k.cx-rw as f64/2.,k.cy-rh as f64/2.],
        "caveat":"Single fixed-lens model for the entire decoded plate; residuals are measurements, not physical truth. Recalibrate if lens zoom, crop, source, or fit changes. Off-axis principal point is preserved in the lens map, not in the centered project camera. Source hash checked now; no per-render file lock or continuing calibration guarantee."});
    if dry{out["no_history"]=json!(true);return Ok(out);}
    // Validation is complete. One project edit, one undo; no session solve reference.
    let eid=ss.project.gen_id("fx");
    ss.project.find_clip_mut(cid).ok_or("source clip vanished")?.effects.push(crate::model::Effect{id:eid.clone(),kind:"lens_undistort".into(),params,strings});
    out["applied"]=json!(true);out["effect_id"]=json!(eid);
    Ok(out)
}
/// Old engines silently ignore reference-grid lens parameters. The save
/// header must advertise the newer semantics for nested clips and literal
/// graph/template operations too; ordinary legacy numeric lenses remain v2.
pub fn project_uses_calibrated_lens(p:&crate::model::Project)->bool {
    fn lens(kind:&str)->bool{matches!(kind,"lens_undistort"|"lens_redistort")}
    fn has_literal(v:&Value)->bool{
        match v{
            Value::Object(o)=>{
                if o.get("tool").and_then(Value::as_str)==Some("attach_camera_lens"){return true;}
                let is_lens=o.get("kind").or_else(||o.get("effect_kind")).and_then(Value::as_str).is_some_and(lens);
                let dims=|v:&Value|v.get(CAL_W).is_some()||v.get(CAL_H).is_some();
                if is_lens&&(dims(v)||o.get("params").is_some_and(dims)){return true;}
                o.values().any(has_literal)
            },
            Value::Array(a)=>a.iter().any(has_literal),
            _=>false,
        }
    }
    fn tracks(ts:&[crate::model::Track])->bool{
        ts.iter().flat_map(|t|&t.clips).any(|c|{
            c.effects.iter().any(|e|{
                (lens(&e.kind)&&([CAL_W,CAL_H].iter().any(|n|e.params.get(*n).is_some_and(|p|p.base!=0.||!p.keys.is_empty()||!p.expr.is_empty()))||e.strings.contains_key(CAL_SHA)))||
                (e.kind=="vfx_graph"&&e.strings.get("graph").is_some_and(|s|{
                    (s.contains(CAL_W)||s.contains(CAL_H))&&serde_json::from_str::<Value>(s).is_ok_and(|v|has_literal(&v))
                }))
            })||c.transition_in.as_ref().and_then(|t|t.spec.as_ref()).and_then(|s|s.graph.as_ref()).is_some_and(has_literal)
                ||matches!(&c.source,crate::model::Source::Precomp{tracks:inner, ..} if tracks(inner))
        })
    }
    tracks(&p.tracks)||p.templates.iter().any(|t|t.ops.iter().any(has_literal)||t.params.iter().filter_map(|v|v.default.as_ref()).any(has_literal))||p.hooks.values().flatten().any(|h|has_literal(&h.args))
}

/// Feature-aware save/load/preflight validation. No source reads or session
/// registry lookups: all data needed to render these lens effects is local to
/// the serialized project. Per-frame animated values are still validated at
/// actual render times.
pub fn validate_calibrated_lens_project(p:&crate::model::Project)->Result<(),String>{
    fn visit(p:&crate::model::Project,ts:&[crate::model::Track])->Result<(),String>{
        for c in ts.iter().flat_map(|t|&t.clips){
            for e in &c.effects{
                if !matches!(e.kind.as_str(),"lens_undistort"|"lens_redistort"){continue;}
                let label=format!("{}:{} {}",c.id,e.id,e.kind);
                let dims=calibration_size(&label,&e.params)?;
                if dims.is_none()&&!e.strings.contains_key(CAL_SHA){continue;}
                let (w,h)=dims.ok_or_else(||format!("{label}: saved lens provenance requires its explicit calibration dimensions"))?;
                if p.links.iter().any(|l|l.clip_id==c.id&&l.effect_id.as_deref()==Some(e.id.as_str())&&[CAL_W,CAL_H].contains(&l.property.as_str()))
                    ||p.expr_scripts.iter().any(|l|l.clip_id==c.id&&l.effect_id.as_deref()==Some(e.id.as_str())&&[CAL_W,CAL_H].contains(&l.property.as_str())){
                    return Err(format!("{label}: reference-grid dimensions cannot be linked or scripted"));
                }
                calibrated_lens(&label,&e.params,&e.strings,w,h,0.)?;
                calibrated_lens(&label,&e.params,&e.strings,p.width as usize,p.height as usize,0.)?;
                // Validate authored key times too. Interpolated values are
                // checked by calibrated_lens on each actual rendered frame.
                for t in e.params.values().flat_map(|v|v.keys.iter().map(|k|k.t)){
                    if !t.is_finite()||t<0.{return Err(format!("{label}: invalid lens keyframe time"));}
                    calibrated_lens(&label,&e.params,&e.strings,w,h,t)?;
                }
            }
            if let crate::model::Source::Precomp{tracks, ..}=&c.source{visit(p,tracks)?;}
        }
        Ok(())
    }
    visit(p,&p.tracks)
}

fn attach_command()->Command {
    let mut schema=obj(vec![("solve_id",s("explicit bound solve_camera result; no implicit latest")),
        ("clip_id",s("same unwarped media clip and matching aspect used in the solve")),
        ("dry_run",json!({"type":"boolean","default":true,"description":"rehearse without history; false attaches one undoable lens_undistort effect"})),
        ("expect_revision",s("required for dry_run:false; revision from rehearsal"))],&["solve_id","clip_id"]);
    schema["additionalProperties"]=json!(false);
    Command{name:"attach_camera_lens",description:"Persist a source-bound camera solve lens as an editable lens_undistort effect that renders after save/reopen without a session solve. Dry-run by default; apply with reviewed revision. Focal in calibration-grid pixels, cx/cy normalized, radial/tangential terms retained. Use export_st_map with clip_id and effect_id for both maps from the saved lens. Only raw, unchanged media of the calibrated aspect; no full 3D pose persistence or off-axis camera guarantee.",mutates:true,schema,run:attach_camera_lens}
}

// ---------- ST map ----------
/// ST map of a lens (Nuke STMap convention): for output pixel (x, y) the source position p = distort_px (undistort map) or undistort_px (redistort map)
/// of the pixel centre, written as s = p.x / w, t = 1 - p.y / h (so an identity map is s = (x + 0.5) / w, t = 1 - (y + 0.5) / h, t = 0 at the bottom).
/// Returns per-pixel [s, t] (row 0 = top) and the number of pixels whose s or t fell outside 0..1 (clamped in the 16-bit file).
pub fn st_map(k: &sfm::Intr, w: usize, h: usize, undistort: bool) -> (Vec<[f64; 2]>, usize) {
    let mut out = Vec::with_capacity(w * h); let mut outside = 0;
    for y in 0..h { crate::guard::check(); for x in 0..w { let o = (x as f64 + 0.5, y as f64 + 0.5); let p = if undistort { sfm::distort_px(o, k) } else { sfm::undistort_px(o, k) };
        let st = [p.0 / w as f64, 1.0 - p.1 / h as f64]; if !(st[0] >= 0.0 && st[0] <= 1.0 && st[1] >= 0.0 && st[1] <= 1.0) { outside += 1; } out.push(st); } }
    (out, outside)
}
fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256]; for (i, e) in table.iter_mut().enumerate() { let mut c = i as u32; for _ in 0..8 { c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; } *e = c; }
    let mut crc = !0u32; for &b in data { crc = table[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8); } !crc
}
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) { out.extend_from_slice(&(data.len() as u32).to_be_bytes()); let start = out.len(); out.extend_from_slice(tag); out.extend_from_slice(data); let c = crc32(&out[start..]); out.extend_from_slice(&c.to_be_bytes()); }
/// 16-bit RGB PNG (filter 0, zlib stored blocks): deterministic and dependency-free.
pub fn png16_rgb(w: usize, h: usize, px: &[[u16; 3]]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(h * (1 + w * 6)); for y in 0..h { raw.push(0u8); for x in 0..w { for c in px[y * w + x].iter() { raw.extend_from_slice(&c.to_be_bytes()); } } }
    let mut z = vec![0x78u8, 0x01]; let n = raw.len().div_ceil(65535).max(1);
    for (i, block) in raw.chunks(65535).enumerate() { z.push(u8::from(i + 1 == n)); let len = block.len() as u16; z.extend_from_slice(&len.to_le_bytes()); z.extend_from_slice(&(!len).to_le_bytes()); z.extend_from_slice(block); }
    let (mut a, mut b) = (1u32, 0u32); for &v in &raw { a = (a + v as u32) % 65521; b = (b + a) % 65521; } z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec(); let mut hd = Vec::new(); hd.extend_from_slice(&(w as u32).to_be_bytes()); hd.extend_from_slice(&(h as u32).to_be_bytes()); hd.extend_from_slice(&[16, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &hd); chunk(&mut out, b"IDAT", &z); chunk(&mut out, b"IEND", &[]); out
}
fn lens_from_args(a: &Value, w: usize, h: usize) -> Result<(sfm::Intr, String), String> {
    let explicit = ["k1", "k2", "p1", "p2", "focal_px"].iter().any(|k| a.get(*k).map_or(false, |v| !v.is_null()));
    let k = if explicit { let f = a.get("focal_px").and_then(|v| v.as_f64()).ok_or("explicit lens coefficients need focal_px")?;
        (sfm::Intr { f, cx: opt_num(a, "cx", 0.5) * w as f64, cy: opt_num(a, "cy", 0.5) * h as f64, k1: opt_num(a, "k1", 0.0), k2: opt_num(a, "k2", 0.0), p1: opt_num(a, "p1", 0.0), p2: opt_num(a, "p2", 0.0) }, "explicit".to_string()) }
    else { let (id, ki, sw, sh) = solve_intr(a.get("solve_id").and_then(|v| v.as_str())).ok_or_else(|| match a.get("solve_id").and_then(|v| v.as_str()) { Some(s) => format!("no solve '{s}'"), None => "no camera solve found; run solve_camera or give k1..p2 + focal_px".to_string() })?;
        let (sx, sy) = (w as f64 / sw.max(1) as f64, h as f64 / sh.max(1) as f64); (sfm::Intr { f: ki.f * sy, cx: ki.cx * sx, cy: ki.cy * sy, ..ki }, id) };
    lens_check("export_st_map", &k.0)?; Ok(k)
}
fn export_st_map(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let dir = a.get("direction").and_then(|v| v.as_str()).unwrap_or("undistort"); if !matches!(dir, "undistort" | "redistort") { return Err(format!("direction must be undistort or redistort (got '{dir}')")); }
    let path = str_arg(a, "path")?.to_string();
    let dim = |k: &str, d: u32| -> Result<usize, String> { let v = opt_num(a, k, d as f64); if v.fract() != 0.0 || !(1.0..=16384.0).contains(&v) { return Err(format!("{k} must be a whole number of pixels in 1..=16384")); } Ok(v as usize) };
    let (w, h) = (dim("width", ss.project.width)?, dim("height", ss.project.height)?);
    let mut provenance=Value::Null;
    let (k,from)=if a.get("clip_id").is_some()||a.get("effect_id").is_some(){
        for name in a.as_object().ok_or("arguments must be an object")?.keys(){
            if !["clip_id","effect_id","width","height","direction","path","solve_id","k1","k2","p1","p2","focal_px","cx","cy"].contains(&name.as_str()){return Err(format!("export_st_map: unknown argument '{name}'"));}
        }
        for n in ["width","height"]{if a.get(n).is_some_and(|v|v.as_f64().is_none()){return Err(format!("export_st_map: {n} must be a whole pixel dimension"));}}
        if a.get("direction").is_some_and(|v|!matches!(v.as_str(),Some("undistort"|"redistort"))){return Err("direction must be undistort or redistort".into());}
        if ["solve_id","k1","k2","p1","p2","focal_px","cx","cy"].iter().any(|k|a.get(*k).is_some()){
            return Err("export_st_map: saved calibration and explicit/session lens arguments are mutually exclusive".into());
        }
        let cid=str_arg(a,"clip_id")?;let eid=str_arg(a,"effect_id")?;
        let clip=ss.project.find_clip(cid).ok_or("no calibration clip")?;
        let effect=clip.effects.iter().find(|e|e.id==eid).ok_or("no calibration effect on that clip")?;
        if !matches!(effect.kind.as_str(),"lens_undistort"|"lens_redistort")||calibration_size("export_st_map",&effect.params)?.is_none(){
            return Err("select a persistent calibrated lens effect; use attach_camera_lens".into());
        }
        if effect.params.values().any(|p|!p.keys.is_empty()||!p.expr.is_empty())||ss.project.links.iter().any(|l|l.clip_id==cid&&l.effect_id.as_deref()==Some(eid))
            ||ss.project.expr_scripts.iter().any(|l|l.clip_id==cid&&l.effect_id.as_deref()==Some(eid)){
            return Err("export_st_map: saved lens must be static (no animated parameters or live links)".into());
        }
        let k=calibrated_lens("export_st_map",&effect.params,&effect.strings,w,h,0.)?.ok_or("missing calibration")?;
        provenance=json!({"clip_id":cid,"effect_id":eid,"source_sha256_at_attachment":effect.strings.get(CAL_SHA),"source_reverified":false});
        (k,format!("{cid}:{eid}"))
    }else{lens_from_args(a,w,h)?};
    let pixels=w.checked_mul(h).ok_or("ST map pixel count overflow")?;
    if pixels as u64>crate::resource_limits::current().max_pixels{return Err("ST map exceeds session pixel limit".into());}
    let bytes=pixels.checked_mul(56).ok_or("ST map allocation overflow")?;
    crate::resource_limits::reserve(bytes)?;crate::guard::reserve(bytes);
    let (st, outside) = st_map(&k, w, h, dir == "undistort");
    let exr=std::path::Path::new(&path).extension().is_some_and(|v|v.eq_ignore_ascii_case("exr"));
    if exr {
        crate::ext::st_map::write_exr(&path,w,h,&st)?;
        return Ok(json!({"path":path,"width":w,"height":h,"direction":dir,"lens":{"focal_px":k.f,"cx":k.cx,"cy":k.cy,"k1":k.k1,"k2":k.k2,"p1":k.p1,"p2":k.p2,"from":from},
            "convention":"float32 raw EXR R=S=src_x/width, G=T=1-src_y/height (pixel centers), B=0 A=1. Out-of-range signed coordinates preserved; use attach_st_map.",
            "clamped_pixels":0,"outside_coordinates":outside,"saved_calibration":provenance}));
    }
    let q = |v: f64| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    let px: Vec<[u16; 3]> = st.iter().map(|p| [q(p[0]), q(p[1]), 0]).collect();
    std::fs::write(&path, png16_rgb(w, h, &px)).map_err(|e| format!("write {path}: {e}"))?;
    Ok(json!({"path": path, "width": w, "height": h, "direction": dir, "lens": {"focal_px": k.f, "cx": k.cx, "cy": k.cy, "k1": k.k1, "k2": k.k2, "p1": k.p1, "p2": k.p2, "from": from},
        "convention": "16-bit RGB PNG, Nuke STMap: R = s = src_x / width, G = t = 1 - src_y / height (identity: s = (x+0.5)/w, t = 1-(y+0.5)/h), B = 0. undistort map: src = distort(output); redistort map: src = undistort(output)",
        "clamped_pixels": outside, "saved_calibration":provenance}))
}

// ---------- set_ground_plane ----------
fn index_list(a: &Value, k: &str) -> Result<Vec<usize>, String> {
    let arr = a.get(k).and_then(|v| v.as_array()).ok_or_else(|| crate::errors::arg_err(a, k, "array"))?;
    arr.iter().map(|v| v.as_u64().map(|x| x as usize).ok_or_else(|| format!("{k} entries must be point indices (whole numbers >= 0), got {v}"))).collect()
}
fn set_ground_plane(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let up = a.get("up").and_then(|v| v.as_str()).unwrap_or("y"); if up != "y" { return Err(format!("up must be y (got '{up}'): Kimo's vertical axis is y, pointing down, so world up is -y")); }
    let ids = index_list(a, "track_ids")?; if ids.len() < 3 { return Err(format!("set_ground_plane needs at least 3 track_ids (point indices of the solve), got {}", ids.len())); }
    let scale_pair = match a.get("scale_tracks") { None | Some(Value::Null) => None, Some(_) => { let v = index_list(a, "scale_tracks")?; if v.len() != 2 { return Err("scale_tracks must be exactly two point indices [a, b]".into()); } Some((v[0], v[1])) } };
    let dist = a.get("scale_distance").and_then(|v| v.as_f64()); if scale_pair.is_some() != dist.is_some() { return Err("scale_tracks and scale_distance go together: give both or neither".into()); }
    if let Some(d) = dist { if !(d.is_finite() && d > 0.0) { return Err("scale_distance must be a positive finite number".into()); } }
    let (id, res, applied, moves) = {
        let mut m = STORE.lock().unwrap(); let id = getrec(&m, a)?.0; let r = m.get_mut(&id).ok_or(format!("no solve '{id}'"))?;
        if r.sol.mode != "full" { return Err(format!("set_ground_plane needs a full 3D solve; solve '{id}' is {} (its points are view directions, there is no ground to fit)", r.sol.mode)); }
        let np = r.sol.points.len(); let origin = match a.get("origin_track") { None | Some(Value::Null) => ids[0], Some(v) => v.as_u64().ok_or("origin_track must be a point index")? as usize };
        let mut check = ids.clone(); check.push(origin); if let Some((pa, pb)) = scale_pair { check.push(pa); check.push(pb); }
        for &i in &check { if i >= np { return Err(format!("no point {i} in solve '{id}' (it has {np} points; ids are indices into its point list)")); } }
        let s = match (scale_pair, dist) { (Some((pa, pb)), Some(d)) => { let (xa, xb) = (r.sol.points[pa], r.sol.points[pb]); let l = sfm::norm(&[xa[0] - xb[0], xa[1] - xb[1], xa[2] - xb[2]]); if !(l > 1e-12) { return Err("scale_tracks points coincide; pick two distinct points".into()); } d / l } _ => 1.0 };
        let pts: Vec<sfm::V3> = ids.iter().map(|&i| r.sol.points[i]).collect(); let cams: Vec<sfm::V3> = r.sol.poses.iter().flatten().map(|p| p.center()).collect();
        let gp = sfm::ground_plane(&pts, &cams, &r.sol.points[origin], s, &[0.0, -1.0, 0.0])?;
        sfm::apply_similarity(&mut r.sol, gp.s, &gp.r, &gp.t);
        let hs: Vec<f64> = r.sol.poses.iter().flatten().map(|p| -p.center()[1]).collect(); let height = if hs.is_empty() { f64::NAN } else { hs.iter().sum::<f64>() / hs.len() as f64 };
        r.sol.notes.push(format!("set_ground_plane: {} points, origin point {origin}, scale {s:.6}, plane fit rms {:.6} (units before scaling)", ids.len(), gp.residual_rms));
        let f = r.sol.intr.f; let moves: Vec<(String, [f64; 3], Option<f64>)> = r.placed.iter().filter(|p| p.1 < np).map(|(c, pi, sc, sized)| (c.clone(), kimo_pos(&r.sol.points[*pi], f, *sc), if *sized { Some(depth_scale(&r.sol, *pi, *sc)) } else { None })).collect();
        (id, json!({"normal_before": gp.normal_before, "centroid_before": gp.centroid_before, "residual_rms": gp.residual_rms, "residual_rms_scaled": gp.residual_rms * gp.s, "scale": gp.s, "origin_track": origin, "up": [0.0, -1.0, 0.0], "camera_height": height, "points_used": ids.len()}), r.applied, moves)
    };
    let mut out = res; out["solve_id"] = json!(id);
    match applied { Some((sc, fov)) => { let k = apply_keys(ss, &json!({"solve_id": id, "scale_px": sc, "fov": fov}))?; out["reapplied"] = json!(true); out["keys"] = k["keys"].clone(); }
        None => { out["reapplied"] = json!(false); out["note"] = json!("the solve was not applied yet: run apply_camera_solve to write the re-oriented camera"); } }
    let mut moved = vec![]; for (cid, p, dsc) in moves { if let Some(c) = ss.project.find_clip_mut(&cid) { set_pos(c, p); if let Some(s) = dsc { set_scale(c, s); } moved.push(cid); } } out["moved_layers"] = json!(moved);
    Ok(out)
}
fn set_pos(c: &mut crate::model::Clip, p: [f64; 3]) {
    // A camera-tracked point remains a 3D layer even on the world z=0 plane.
    crate::three_d::force_3d(c);
    for (k, v) in [("x", p[0]), ("y", p[1]), ("pos_z", p[2])] { c.props.entry(k.to_string()).or_insert(crate::keyframe::Prop::new(0.0)).base = v; }
}

// ---------- place_at_track ----------
fn place_at_track(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let kind = a.get("kind").and_then(|v| v.as_str()).unwrap_or("null"); if !matches!(kind, "null" | "solid" | "text") { return Err(format!("kind must be null, solid or text (got '{kind}')")); }
    let pi = a.get("track_id").and_then(|v| v.as_u64()).ok_or_else(|| crate::errors::arg_err(a, "track_id", "integer"))? as usize;
    let (id, pos, start, dur, sc, applied, dscale) = { let m = STORE.lock().unwrap(); let (id, r) = getrec(&m, a)?;
        if r.sol.mode != "full" { return Err(format!("place_at_track needs a full 3D solve; solve '{id}' is {} (no depth)", r.sol.mode)); }
        let np = r.sol.points.len(); if pi >= np { return Err(format!("no point {pi} in solve '{id}' (it has {np} points; track_id is an index into its point list)")); }
        let sc = a.get("scale_px").and_then(|v| v.as_f64()).or(r.applied.map(|x| x.0)).unwrap_or(1000.0); if !(sc.is_finite() && sc > 0.0) { return Err("scale_px must be a positive finite number".into()); }
        (id.clone(), kimo_pos(&r.sol.points[pi], r.sol.intr.f, sc), r.clip_start, r.sol.poses.len() as f64 / r.fps, sc, r.applied.is_some(), depth_scale(&r.sol, pi, sc)) };
    if let Some(lt) = a.get("layer_track").and_then(|v| v.as_str()) { if !ss.project.tracks.iter().any(|t| t.id == lt) { return Err(format!("no track '{lt}'")); } }
    let (tid, made_track) = match a.get("layer_track").and_then(|v| v.as_str()) { Some(t) => (t.to_string(), false), None => (crate::commands::dispatch_nested(ss, "add_track", &json!({}))?["track_id"].as_str().ok_or("add_track returned no track_id")?.to_string(), true) };
    let color = a.get("color").cloned().unwrap_or(json!([1.0, 0.35, 0.2]));
    let made = match kind {
        "null" => crate::commands::dispatch_nested(ss, "add_null", &json!({"track_id": tid, "start": start, "duration": dur})),
        "solid" => { let sz = opt_num(a, "size", 40.0); crate::commands::dispatch_nested(ss, "add_shape", &json!({"track_id": tid, "shape": "rect", "width": sz, "height": sz, "fill": color, "start": start, "duration": dur})) }
        _ => crate::commands::dispatch_nested(ss, "add_text", &json!({"track_id": tid, "text": a.get("text").and_then(|v| v.as_str()).unwrap_or("+"), "size": opt_num(a, "size", 48.0), "color": color, "start": start, "duration": dur})),
    };
    let cid = match made.and_then(|r| r["clip_id"].as_str().map(String::from).ok_or_else(|| "layer creation returned no clip_id".to_string())) { Ok(c) => c, Err(e) => { if made_track { ss.project.tracks.retain(|t| t.id != tid); } return Err(e); } };
    let sized = kind != "null";
    if let Some(c) = ss.project.find_clip_mut(&cid) { set_pos(c, pos); if sized { set_scale(c, dscale); } }
    if let Some(r) = STORE.lock().unwrap().get_mut(&id) { r.placed.push((cid.clone(), pi, sc, sized)); }
    let mut out = json!({"clip_id": cid, "kind": kind, "layer_track": tid, "solve_id": id, "track_id": pi, "position": pos, "scale_px": sc, "span": [start, start + dur],
        "mapping": "x, y, pos_z = X*scale_px, Y*scale_px, Z*scale_px - focal_px (the cam_* key convention)"});
    if sized { out["layer_scale"] = json!(dscale); }
    if !applied { out["note"] = json!("the solve is not applied yet: run apply_camera_solve (same scale_px) so the layer sits on the track"); }
    Ok(out)
}

pub fn commands() -> Vec<Command> { let mut list=vec![
    attach_command(),
    Command { name: "set_ground_plane", description: "Orient a camera solve from >=3 solved ground points: plane fit, normal to up (-y), origin, optional scale. Re-applies cam_* keys if applied.", mutates: true,
        schema: obj(vec![("solve_id", s("default: latest")), ("track_ids", json!({"type":"array","items":{"type":"integer"},"description":">=3 point indices of the solve (export_camera_solve points order)"})), ("origin_track", json!({"type":"integer","description":"point placed at the origin; default first id"})),
            ("scale_tracks", json!({"type":"array","items":{"type":"integer"},"description":"two point indices [a, b]"})), ("scale_distance", n("world units between scale_tracks")), ("up", json!({"type":"string","enum":["y"],"description":"vertical axis; Kimo y points down, so up = -y"}))], &["track_ids"]), run: set_ground_plane },
    Command { name: "place_at_track", description: "Add a 3D layer (null, solid or text) at a solved point of a camera solve, in the cam_* key world mapping, so it sits on the track.", mutates: true,
        schema: obj(vec![("solve_id", s("default: latest")), ("track_id", json!({"type":"integer","description":"point index of the solve"})), ("kind", json!({"type":"string","enum":["null","solid","text"],"description":"default null (invisible)"})), ("size", n("on-screen px at the first solved frame (layer scaled by depth/focal); solid default 40, text 48")),
            ("text", s("text for kind text, default +")), ("color", json!({"type":["array","string"],"description":"[r,g,b] 0..1 or hex"})), ("scale_px", n("default: the applied scale, else 1000")), ("layer_track", s("timeline track; default a new track"))], &["track_id"]), run: place_at_track },
    Command { name: "export_st_map", description: "Export a Brown-Conrady lens as a 16-bit PNG or unclamped float EXR ST map. Use a solved, explicit or saved lens, undistort or redistort; raw .exr uses Nuke STMap R=s,G=t. Select clip_id and effect_id for the persistent lens from attach_camera_lens after reopening the project.", mutates: false,
        schema: obj(vec![("clip_id",s("saved calibration clip; requires effect_id")),("effect_id",s("saved calibrated lens effect; requires clip_id; mutually exclusive with explicit coefficients or solve_id")),("solve_id", s("lens from this solve (default latest)")), ("k1", n("radial k1")), ("k2", n("radial k2")), ("p1", n("tangential p1")), ("p2", n("tangential p2")), ("focal_px", n("focal px, needed with explicit k/p")), ("cx", n("principal point x, fraction of width, default 0.5")), ("cy", n("principal point y, fraction, default 0.5")),
            ("width", n("px, default project width")), ("height", n("px, default project height")), ("direction", json!({"type":"string","enum":["undistort","redistort"],"description":"default undistort"})), ("path", s("output .png path"))], &["path"]), run: export_st_map },
]; list.extend(verified_lens::commands()); list.push(verified_lens::survey_command()); list }

#[cfg(test)]
mod persistent_calibration_tests {
    use super::*;
    use crate::{commands::dispatch, render};
    use super::super::camera_solve::Rec;
    use std::{io::Write, path::{Path,PathBuf},sync::atomic::{AtomicUsize,Ordering}};
    const W:usize=96; const H:usize=64;
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    struct Dir(PathBuf);
    impl Drop for Dir{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn call(s:&mut Session,n:&str,a:Value)->Value{dispatch(s,n,&a).unwrap_or_else(|e|panic!("{n}: {e}"))}
    fn fixture()->(Dir,Session,String,String,Vec<u8>){
        let f=Dir(std::env::temp_dir().join(format!("kimo-persistent-lens-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed))));
        std::fs::create_dir_all(&f.0).unwrap();
        // Lossless regular local source with an observable nontrivial distortion.
        let mut b=vec![0u8;54+3*W*H]; let size=b.len()as u32;
        b[..2].copy_from_slice(b"BM");b[2..6].copy_from_slice(&size.to_le_bytes());b[10..14].copy_from_slice(&54u32.to_le_bytes());b[14..18].copy_from_slice(&40u32.to_le_bytes());
        b[18..22].copy_from_slice(&(W as i32).to_le_bytes());b[22..26].copy_from_slice(&(H as i32).to_le_bytes());
        b[26..28].copy_from_slice(&1u16.to_le_bytes());b[28..30].copy_from_slice(&24u16.to_le_bytes());b[34..38].copy_from_slice(&((3*W*H)as u32).to_le_bytes());
        for y in 0..H{for x in 0..W{let i=54+3*(y*W+x);b[i]=(x*13+y*7)as u8;b[i+1]=if (x/7+y/9)%2==0{40}else{220};b[i+2]=(y*17+x*3)as u8;}}
        let path=f.0.join("plate.bmp");std::fs::write(&path,&b).unwrap();
        let mut s=Session::new();call(&mut s,"project_set",json!({"width":W,"height":H,"fps":24}));
        let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
        let asset=call(&mut s,"import_media",json!({"path":path}))["asset_id"].clone();
        let cid=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"media","asset_id":asset,"start":1.,"duration":1.,"fit":"stretch"}))["clip_id"].as_str().unwrap().to_string();
        let bind=SourceBinding::capture(&s.project,s.project.find_clip(&cid).unwrap()).unwrap();
        let k=sfm::Intr{f:90.,cx:41.25,cy:36.75,k1:-0.15,k2:0.02,p1:0.003,p2:-0.002};
        // Inject known lens truth only in this unit test. The separate MCP
        // script exercises solve_camera from actual lossless video frames.
        let sol=sfm::Solution{mode:"rotation_only",k1k2:[k.k1,k.k2],poses:vec![Some(sfm::Pose{r:sfm::ID3,t:[0.;3]});3],intr:k,
            points:vec![],point_track:vec![],rms:0.1,frame_rms:vec![0.1;3],registered:3,notes:vec![]};
        let id=format!("lens-fixture-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed));
        STORE.lock().unwrap().insert(id.clone(),Rec{binding:Ok(bind),clip_id:cid.clone(),f0:0,fps:24.,clip_start:1.,w:W,h:H,sol,ntracks:32,seconds:0.,tangential:true,applied:None,placed:vec![]});
        (f,s,cid,id,b)
    }
    fn frame(s:&mut Session)->Vec<u32>{
        render::prepare_at(&s.project,&mut s.cache,Some(1.1)).unwrap();
        render::render_frame(&s.project,1.1,&s.cache).unwrap().d.iter().map(|v|v.to_bits()).collect()
    }
    fn write_same_stamp(path:&Path,b:&[u8],stamp:std::time::SystemTime){
        let mut f=std::fs::OpenOptions::new().write(true).open(path).unwrap();
        f.write_all(b).unwrap();f.set_times(std::fs::FileTimes::new().set_modified(stamp)).unwrap();drop(f);
        assert_eq!(std::fs::metadata(path).unwrap().modified().unwrap(),stamp);
    }
    #[test]
    fn saved_lens_preserves_noncenter_tangential_remap_with_exact_undo(){
        let(f,mut s,cid,id,bytes)=fixture();let raw=frame(&mut s);
        let before=serde_json::to_vec(&s.project).unwrap();let undo=s.undo.len();
        let req=json!({"clip_id":cid,"solve_id":id});let dry=call(&mut s,"attach_camera_lens",req.clone());
        assert_eq!(dry["ready"],true);assert_eq!(dry["applied"],false);assert_eq!(dry["principal_offset_px"],json!([-6.75,4.75]));
        assert_eq!(s.undo.len(),undo);assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
        let mut go=req.clone();go["dry_run"]=json!(false);
        assert!(dispatch(&mut s,"attach_camera_lens",&go).unwrap_err().contains("expect_revision"));
        go["expect_revision"]=json!("stale");assert!(dispatch(&mut s,"attach_camera_lens",&go).unwrap_err().contains("project_drift"));
        go["expect_revision"]=dry["revision"].clone();
        // Same length and mtime must not bypass the content binding.
        let path=f.0.join("plate.bmp");let stamp=std::fs::metadata(&path).unwrap().modified().unwrap();let mut changed=bytes.clone();changed[80]^=1;
        write_same_stamp(&path,&changed,stamp);
        assert!(dispatch(&mut s,"attach_camera_lens",&go).unwrap_err().contains("camera_lens_source_drift"));
        assert_eq!(s.undo.len(),undo);assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);
        write_same_stamp(&path,&bytes,stamp);
        let session_maps:Vec<Vec<u8>>=["undistort","redistort"].into_iter().map(|dir|{
            let p=f.0.join(format!("session-{dir}.png"));
            call(&mut s,"export_st_map",json!({"solve_id":id,"path":p,"direction":dir}));
            std::fs::read(p).unwrap()
        }).collect();
        let applied=call(&mut s,"attach_camera_lens",go.clone());
        assert_eq!(applied["applied"],true);assert_eq!(s.undo.len(),undo+1);assert!(project_uses_calibrated_lens(&s.project));
        let e=&s.project.find_clip(&cid).unwrap().effects[0];assert!(!e.strings.contains_key("solve_id"));
        assert_eq!(e.params[CAL_W].base,W as f64);assert_eq!(e.params[CAL_H].base,H as f64);
        let corrected=frame(&mut s);assert!(raw.iter().zip(&corrected).filter(|(a,b)|a!=b).count()>100);
        call(&mut s,"undo",json!({}));assert_eq!(serde_json::to_vec(&s.project).unwrap(),before);assert_eq!(s.undo.len(),undo);
        let eid=call(&mut s,"attach_camera_lens",go)["effect_id"].clone();
        let path=f.0.join("calibrated.kimo");call(&mut s,"save_project",json!({"path":path}));
        let saved:Value=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["kimo"]["schema_version"],3,"older engines would ignore reference-grid semantics");
        // Make the live solve deliberately different: the saved effect must
        // neither read it nor require it. The native proof restarts process.
        {let mut m=STORE.lock().unwrap();let r=m.get_mut(&id).unwrap();r.sol.intr.f=140.;r.sol.intr.k1=0.3;}
        let mut reopened=Session::new();call(&mut reopened,"load_project",json!({"path":path}));
        assert_eq!(frame(&mut reopened),corrected);
        for (i,dir) in ["undistort","redistort"].into_iter().enumerate(){
            let p=f.0.join(format!("reopened-{dir}.png"));
            let m=call(&mut reopened,"export_st_map",json!({"clip_id":cid,"effect_id":eid,"path":p,"direction":dir}));
            assert_eq!(std::fs::read(&p).unwrap(),session_maps[i],"map {dir} changed");
            assert_eq!(m["saved_calibration"]["source_sha256_at_attachment"],dry["source_binding"]["file_sha256"]);
        }
        let p=f.0.join("small.png");
        let m=call(&mut reopened,"export_st_map",json!({"clip_id":cid,"effect_id":eid,"path":p,"width":48,"height":32}));
        assert_eq!(m["lens"]["focal_px"],45.);assert_eq!(m["lens"]["cx"],20.625);assert_eq!(m["lens"]["cy"],18.375);
        let p=f.0.join("invalid.png");
        for bad in [json!({"clip_id":cid,"effect_id":eid,"path":p,"width":48,"height":31}),json!({"clip_id":cid,"effect_id":eid,"path":p,"solve_id":id}),json!({"clip_id":cid,"effect_id":eid,"path":p,"width":"48"}),json!({"clip_id":cid,"effect_id":eid,"path":p,"direction":3})]{
            assert!(dispatch(&mut reopened,"export_st_map",&bad).is_err(),"{bad}");assert!(!p.exists());
        }
    }
    #[test]
    fn project_validator_checks_nested_reference_shape_and_legacy_zero_defaults(){
        let mut s=Session::new();call(&mut s,"project_set",json!({"width":W,"height":H,"fps":24}));
        let tr=call(&mut s,"add_track",json!({}))["track_id"].clone();
        let cid=call(&mut s,"add_clip",json!({"track_id":tr,"source_type":"solid","color":[0.,0.,0.],"start":0.,"duration":1.}))["clip_id"].as_str().unwrap().to_string();
        call(&mut s,"add_effect",json!({"clip_id":cid,"kind":"lens_undistort","params":{"calibration_width":0,"calibration_height":0,"focal_px":90.}}));
        assert!(!project_uses_calibrated_lens(&s.project));validate_calibrated_lens_project(&s.project).unwrap();
        let mut outer=s.project.tracks.clone();
        {let e=&mut s.project.find_clip_mut(&cid).unwrap().effects[0];e.params.insert(CAL_W.into(),Prop::new(W as f64));}
        assert!(project_uses_calibrated_lens(&s.project));assert!(validate_calibrated_lens_project(&s.project).is_err());
        {let e=&mut s.project.find_clip_mut(&cid).unwrap().effects[0];e.params.insert(CAL_H.into(),Prop::new(H as f64));}
        validate_calibrated_lens_project(&s.project).unwrap();
        // Move the calibrated layer into a nested composition and make its
        // grid aspect invalid; the outer clip itself has no lens effect.
        let inner=s.project.tracks.clone();
        let outer_clip=std::sync::Arc::make_mut(&mut outer[0].clips[0]);
        outer_clip.id="precomp-fixture".into();outer_clip.effects.clear();outer_clip.source=crate::model::Source::Precomp{tracks:inner, sequence_id: None, overrides: Default::default()};
        s.project.tracks=outer;
        assert!(project_uses_calibrated_lens(&s.project));validate_calibrated_lens_project(&s.project).unwrap();
        s.project.height=63;
        assert!(validate_calibrated_lens_project(&s.project).unwrap_err().contains("aspect"));
    }
    #[test]
    fn calibrated_aspect_and_focal_are_never_silently_guessed(){
        let mut p=Params::from([(CAL_W.into(),Prop::new(96.)),(CAL_H.into(),Prop::new(64.)),("focal_px".into(),Prop::new(90.))]);
        let s=BTreeMap::new();
        assert!(calibrated_lens("test",&p,&s,100,64,0.).is_err());
        assert!(calibrated_lens("test",&p,&BTreeMap::from([("solve_id".into(),"unknown".into())]),96,64,0.).is_err());
        p.remove("focal_px");assert!(calibrated_lens("test",&p,&s,96,64,0.).is_err());
        p.insert("focal_px".into(),Prop::new(90.));p.remove(CAL_H);
        assert!(calibrated_lens("test",&p,&s,96,64,0.).is_err());
        p.insert(CAL_H.into(),Prop::new(64.));p.get_mut(CAL_W).unwrap().set_key(0.,96.,crate::keyframe::Ease::Linear);
        assert!(calibrated_lens("test",&p,&s,96,64,0.).is_err());
    }
}
