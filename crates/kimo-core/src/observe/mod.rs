//! Observe: changed clips/spans and optionally sampled before/after images and measurements.
//! Per-call modes: off, numbers (no renders), fast and full; KIMO_OBSERVE_MS limits sampling.
use crate::commands::{Media, Session};
mod picture;
use crate::model::Project;
use serde_json::{json, Value};

pub mod expect;

/// Initialize instructions for AI editing clients.
pub const AGENT_GUIDE: &str = "Kimo returns edit evidence, not creative ratings. Mutating calls can return touched clips and time ranges; fast/full observation includes sampled before/after frames and pixel measurements when available. With observe: numbers, skip rendering; off disables the report. Use render_frame, contact_sheet or watch to inspect specific moments. Optional expect predicates (visible, hidden, inside, luma and sampled no_black_frames) check your explicit constraints and roll back a failing edit unless on_fail is keep. Use validate_timeline for structural checks and review_export to inspect an encoded file. On long edits, use timeline_summary with track/time_range/limit or find with limit; pass next_offset and revision as expect_revision for more. Use that revision on batch to guard against stale shot selection; foreach find requires all matches, never an implicit page.";

pub(crate) fn r3(v: f64) -> f64 { (v * 1000.0).round() / 1000.0 }
fn frame(p: &Project) -> f64 { 1.0 / if p.fps > 0.0 { p.fps } else { 30.0 } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { Off, Numbers, Fast, Full }

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> { match s { "off" | "none" | "false" => Some(Mode::Off), "numbers" => Some(Mode::Numbers), "fast" | "on" | "true" => Some(Mode::Fast), "full" => Some(Mode::Full), _ => None } }
    fn name(self) -> &'static str { match self { Mode::Off => "off", Mode::Numbers => "numbers", Mode::Fast => "fast", Mode::Full => "full" } }
    fn probes(self) -> usize { match self { Mode::Full => 8, Mode::Fast => 4, _ => 0 } }
    fn tile_px(self) -> usize { if self == Mode::Full { 480 } else { 320 } }
    fn budget_ms(self) -> u128 {
        let d = if self == Mode::Full { 6000 } else { 1500 };
        std::env::var("KIMO_OBSERVE_MS").ok().and_then(|v| v.parse::<u128>().ok()).map(|v| if self == Mode::Full { v.max(d) } else { v }).unwrap_or(d)
    }
}

/// The observe/expect arguments of one call, taken off the arguments the tool sees.
#[derive(Clone, Debug)]
pub struct Meta { pub mode: Mode, pub expect: Option<Value>, pub keep_on_fail: bool }

pub fn default_mode() -> Mode { std::env::var("KIMO_OBSERVE").ok().and_then(|v| Mode::parse(v.trim())).unwrap_or(Mode::Fast) }

/// Split `observe`, `expect` and `on_fail` off a call's arguments (top level, and inside a group call's `args`).
pub fn split_meta(args: &Value) -> (Value, Meta) {
    let mut a = args.clone();
    let mut meta = Meta { mode: default_mode(), expect: None, keep_on_fail: false };
    let mut take = |o: &mut serde_json::Map<String, Value>| {
        if let Some(v) = o.remove("observe") { if let Some(m) = v.as_str().and_then(Mode::parse).or_else(|| v.as_bool().map(|b| if b { Mode::Fast } else { Mode::Off })) { meta.mode = m; } }
        if let Some(v) = o.remove("expect") { if !v.is_null() { meta.expect = Some(if v.is_array() { v } else { json!([v]) }); } }
        if let Some(v) = o.remove("on_fail") { meta.keep_on_fail = v.as_str() == Some("keep"); }
    };
    if let Some(o) = a.as_object_mut() {
        take(o);
        if let Some(inner) = o.get_mut("args").and_then(|x| x.as_object_mut()) { take(inner); }
    }
    (a, meta)
}

/// Time spans the edit touched: every clip added, removed or changed (its old and new extent), and whether something
/// global changed (canvas, grade, colour pipeline, markers...).
pub fn spans(before: &Project, after: &Project) -> (Vec<[f64; 2]>, bool, Vec<String>) {
    use std::{collections::BTreeMap, sync::Arc};
    // Compare cheap project snapshots by shared clip identity first. Most edits replace a single
    // Arc, so serializing every untouched clip twice makes an otherwise local edit timeline-sized.
    struct Entry<'a> {
        clip: &'a Arc<crate::model::Clip>,
        track: &'a str,
        layer: usize,
        muted: bool,
    }
    fn index(p: &Project) -> BTreeMap<&str, Entry<'_>> {
        let mut result = BTreeMap::new();
        let solo = p.tracks.iter().any(|t| t.solo);
        for (layer, track) in p.tracks.iter().filter(|t| !t.clips.is_empty()).enumerate() {
            let muted = if solo { !track.solo } else { track.muted };
            for c in &track.clips {
                result.insert(c.id.as_str(), Entry { clip: c, track: &track.id, layer, muted });
            }
        }
        result
    }
    let (a, b) = (index(before), index(after));
    let mut sp = vec![]; let mut ids = vec![];
    for (id, old) in &a {
        let c = old.clip;
        if let Some(new) = b.get(id) {
            let d = new.clip;
            if old.track == new.track && old.layer == new.layer && old.muted == new.muted
                && (Arc::ptr_eq(c, d) || serde_json::to_value(c.as_ref()).ok() == serde_json::to_value(d.as_ref()).ok()) {
                continue;
            }
            sp.push([c.start.min(d.start), (c.start + c.duration).max(d.start + d.duration)]);
        } else {
            sp.push([c.start, c.start + c.duration]);
        }
        ids.push((*id).to_owned());
    }
    for (id, added) in &b {
        if !a.contains_key(id) {
            let c = added.clip;
            sp.push([c.start, c.start + c.duration]);
            ids.push((*id).to_owned());
        }
    }
    // Keep the complete global field set (including fields added in future releases). Remove
    // cheap shared clip references *before* serialization rather than materializing whole clips.
    let globals = |p: &Project| {
        let header = Project { tracks: Default::default(), assets: Default::default(), ..p.clone() };
        serde_json::to_value(&header).ok()
    };
    let global = globals(before) != globals(after);
    sp.sort_by(|x, y| x[0].partial_cmp(&y[0]).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<[f64; 2]> = vec![];
    for s in sp { if let Some(l) = merged.last_mut() { if s[0] <= l[1] + 0.05 { l[1] = l[1].max(s[1]); continue; } } merged.push(s); }
    (merged, global, ids)
}

/// The moments to look at: each touched span's middle, then its first and last frames, then transition middles and
/// key times inside it; evenly cut down to `max`. A global change looks at the start, middle and end of the timeline.
pub fn probes(after: &Project, spans: &[[f64; 2]], global: bool, max: usize) -> Vec<f64> {
    let fr = frame(after);
    let end = crate::ext::export_manifest::project_end(after);
    if end <= 0.0 || max == 0 { return vec![]; }
    let clampt = |t: f64| t.clamp(0.0, (end - fr).max(0.0));
    let mut first: Vec<f64> = vec![]; let mut more: Vec<f64> = vec![];
    for s in spans { let (a, b) = (s[0].max(0.0), s[1].min(end)); if b < a { continue; } first.push(clampt((a + b) / 2.0)); if b - a > 4.0 * fr { more.push(clampt(a + fr)); more.push(clampt(b - fr)); } }
    for t in &after.tracks { for c in &t.clips {
        let inside = |x: f64| spans.iter().any(|s| x >= s[0] - 1e-6 && x <= s[1] + 1e-6);
        if let Some(tx) = &c.transition_in { let m = c.start + tx.duration.min(c.duration) / 2.0; if inside(m) { more.push(clampt(m)); } }
        for pr in c.props.values() { for k in &pr.keys { let x = c.start + k.t; if inside(x) { more.push(clampt(x)); } } }
    } }
    if global || first.is_empty() { first.extend([clampt(end * 0.1), clampt(end * 0.5), clampt(end * 0.9)]); }
    let mut all = first; all.extend(more);
    let mut out: Vec<f64> = vec![];
    for t in all { if !out.iter().any(|o: &f64| (o - t).abs() < fr * 2.0) { out.push(r3(t)); } if out.len() >= max { break; } }
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// A draft render: decode through the analysis proxies, composite, box-downscale so the long side is `px`.
pub fn draft(p: &Project, cache: &mut crate::render::Cache, t: f64, px: usize) -> Result<(Vec<u8>, usize, usize), String> {
    let prepared=crate::color::display_finish::prepare_evidence(p)?;
    draft_prepared(p,cache,t,px,prepared.as_ref())
}

pub(crate) fn draft_prepared(p:&Project,cache:&mut crate::render::Cache,t:f64,px:usize,prepared:Option<&crate::color::display_finish::Prepared>)->Result<(Vec<u8>,usize,usize),String>{
    draft_with_stamp(p,cache,t,px,project_stamp(p)?,prepared)
}
// Evidence images are downscaled *after* compositing. Admit the actual
// canvas working set, not the little contact-sheet tile we will return.
fn admit_draft(p: &Project) -> Result<(), String> {
    let m = crate::guard::MemProfile::host();
    if m.budget == usize::MAX { return Ok(()); }
    let frame = (p.width as usize).saturating_mul(p.height as usize).saturating_mul(16);
    let need = frame.saturating_mul(crate::render::frame_buffers(p));
    let available = m.budget.saturating_sub(m.live).min(m.available.unwrap_or(usize::MAX));
    if need > available {
        return Err(format!("draft evidence needs about {} MiB of frame workspace; {} MiB available within memory budget", need >> 20, available >> 20));
    }
    Ok(())
}

fn draft_with_stamp(p: &Project, cache: &mut crate::render::Cache, t: f64, px: usize, stamp: u64, prepared:Option<&crate::color::display_finish::Prepared>) -> Result<(Vec<u8>, usize, usize), String> {
    let key = (stamp, t.to_bits(), px);
    if let Some(hit) = DRAFTS.lock().unwrap_or_else(|e| e.into_inner()).get(&key) { return Ok(hit.clone()); }
    admit_draft(p)?;
    let _nb = crate::analysis_proxy::NonBlocking::new();
    crate::render::prepare_draft_at(p, cache, t)?;
    // Decoded media is now resident; re-check before allocating frame scratch.
    admit_draft(p)?;
    let mut f = crate::render::render_frame(p, t, cache)?;
    crate::color::display_finish::evidence_output(p,&mut f,t,prepared)?;
    let (fw, fh) = (f.w, f.h);
    let rgba = crate::render::to_rgba8(&f);
    drop(f);
    let s = (px as f64 / fw.max(fh) as f64).min(1.0);
    let (tw, th) = (((fw as f64 * s).round() as usize).max(1), ((fh as f64 * s).round() as usize).max(1));
    let out = (crate::ext::contact_sheet::box_downscale(&rgba, fw, fh, tw, th), tw, th);
    let mut d = DRAFTS.lock().unwrap_or_else(|e| e.into_inner());
    if d.len() >= 96 { if let Some(k) = d.keys().next().cloned() { d.remove(&k); } }
    d.insert(key, out.clone());
    Ok(out)
}

/// Draft frames by (project content, time, size): the "before" of an edit is usually a frame the previous edit already
/// rendered as its "after", so most observations render only half their frames.
static DRAFTS: std::sync::LazyLock<std::sync::Mutex<std::collections::BTreeMap<(u64, u64, usize), (Vec<u8>, usize, usize)>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::BTreeMap::new()));
// Hash once per snapshot (not once per sample). Feed the serializer into the hasher, avoiding
// a second full-project string. Use exact time bits in the key to avoid sub-ms sample aliasing.
fn project_stamp(p: &Project) -> Result<u64, String> {
    use std::{hash::Hasher, io};
    #[derive(Default)]
    struct Sink(std::collections::hash_map::DefaultHasher);
    impl io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.write(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    let mut sink = Sink::default();
    serde_json::to_writer(&mut sink, p).map_err(|err| err.to_string())?;
    Ok(sink.0.finish())
}

struct Probe { t: f64, before: Option<(Vec<u8>, picture::Stats)>, after: (Vec<u8>, picture::Stats), w: usize, h: usize }

/// What an edit did. Called after a call that pushed an undo step (`ss.undo.last()` is the project before it).
pub fn after_edit(ss: &mut Session, label: &str, mode: Mode) -> Value {
    let t0 = std::time::Instant::now();
    if mode == Mode::Off { return Value::Null; }
    let Some(before) = ss.undo.last().cloned() else { return Value::Null };
    let (sp, global, ids) = spans(&before, &ss.project);
    if sp.is_empty() && !global { return Value::Null; } // e.g. import_media: nothing on the timeline changed
    let times = probes(&ss.project, &sp, global, mode.probes());
    let budget = mode.budget_ms();
    let mut shots: Vec<Probe> = vec![];
    let mut skipped = 0usize;
    let mut render_err: Option<String> = None;
    let mut comparison_err: Option<String> = None;
    if mode != Mode::Numbers {
        let px = mode.tile_px();
        let before_stamp = project_stamp(&before);
        let after_stamp = project_stamp(&ss.project);
        let before_prepared=crate::color::display_finish::prepare_evidence(&before);
        let after_prepared=crate::color::display_finish::prepare_evidence(&ss.project);
        for &t in &times {
            if t0.elapsed().as_millis() > budget { skipped += 1; continue; }
            let after = { let Session { project, cache, .. } = &mut *ss; after_stamp.as_ref().map_err(Clone::clone).and_then(|stamp|after_prepared.as_ref().map_err(Clone::clone).and_then(|prep|draft_with_stamp(project,cache,t,px,*stamp,prep.as_ref()))) };
            let (a_rgba, w, h) = match after { Ok(x) => x, Err(e) => { render_err.get_or_insert(e); continue; } };
            let b = { let Session { cache, .. } = &mut *ss; before_stamp.as_ref().map_err(Clone::clone).and_then(|stamp|before_prepared.as_ref().map_err(Clone::clone).and_then(|prep|draft_with_stamp(&before,cache,t,px,*stamp,prep.as_ref()))) };
            let b=match b{Ok(x)=>Some(x),Err(e)=>{comparison_err.get_or_insert(e);None}};
            let a_st = picture::stats(&a_rgba);
            let b_pair = b.filter(|(_, bw, bh)| *bw == w && *bh == h).map(|(rgba, _, _)| { let st = picture::stats(&rgba); (rgba, st) });
            shots.push(Probe { t, before: b_pair, after: (a_rgba, a_st), w, h });
        }
    }
    let mut out = json!({
        "mode": mode.name(), "edit": label, "touched": {"spans": sp, "clips": ids, "global": global},
        "pixel_domain":{"before":crate::color::display_finish::evidence_domain(&before),"after":crate::color::display_finish::evidence_domain(&ss.project)},
    });
    if !shots.is_empty() {
        let mut probes_json = vec![]; let mut boxes = vec![];
        for s in &shots {
            let (bx, share) = s.before.as_ref().map(|(b, _)| {let (bx,share)=picture::changed_box(b,&s.after.0,s.w,s.h,16);(bx,Some(r3(share)))}).unwrap_or((None,None));
            let scale = ss.project.width as f64 / s.w as f64;
            let canvas_box = bx.map(|b| [b[0] as f64 * scale, b[1] as f64 * scale, (b[2] + 1) as f64 * scale, (b[3] + 1) as f64 * scale].map(r3));
            probes_json.push(json!({"t": s.t, "after": s.after.1, "before": s.before.as_ref().map(|x| x.1), "changed_share": share, "changed_box": canvas_box}));
            boxes.push(bx);
        }
        out["probes"] = json!(probes_json);
        match write_strip(ss, &shots, &boxes) {
            Ok(path) => out["image"] = json!({"path": path, "layout": "top row = before the edit (grey frame), bottom row = after (green frame); one column per probe time, labelled t=seconds; red box = pixels this edit changed"}),
            Err(e) => out["image_error"] = json!(e),
        }
    }
    if skipped > 0 { out["note"] = json!(format!("{skipped} of {} probe(s) not rendered: over the {budget} ms observe budget (KIMO_OBSERVE_MS); call look or render_frame for those times", times.len())); out["unrendered"] = json!(times[times.len() - skipped..].to_vec()); }
    if let Some(e) = render_err { out["render_error"] = json!(e); }
    if let Some(e)=comparison_err{out["comparison_error"]=json!(e);}
    out["ms"] = json!(t0.elapsed().as_millis() as u64);
    out
}

/// One image: before row over after row, one column per probe; red box on the after tile where pixels changed.
fn write_strip(ss: &mut Session, shots: &[Probe], boxes: &[Option<[usize; 4]>]) -> Result<String, String> {
    let (tw, th) = (shots.iter().map(|s| s.w).max().unwrap_or(1), shots.iter().map(|s| s.h).max().unwrap_or(1));
    let (gap, pad) = (6usize, 3usize);
    let cols = shots.len();
    let (sw, sh) = (gap + cols * (tw + 2 * pad + gap), gap + 2 * (th + 2 * pad + gap));
    let mut img = vec![0u8; sw * sh * 4];
    for px in img.chunks_mut(4) { px.copy_from_slice(&[22, 22, 24, 255]); }
    let fill = |img: &mut [u8], x0: usize, y0: usize, w: usize, h: usize, c: [u8; 4]| { for y in y0..(y0 + h).min(sh) { for x in x0..(x0 + w).min(sw) { let i = (y * sw + x) * 4; img[i..i + 4].copy_from_slice(&c); } } };
    let blit = |img: &mut [u8], src: &[u8], w: usize, h: usize, x0: usize, y0: usize| { for y in 0..h { let d = ((y0 + y) * sw + x0) * 4; img[d..d + w * 4].copy_from_slice(&src[y * w * 4..(y + 1) * w * 4]); } };
    for (i, s) in shots.iter().enumerate() {
        let x = gap + i * (tw + 2 * pad + gap);
        let (yb, ya) = (gap, gap + th + 2 * pad + gap);
        fill(&mut img, x, yb, s.w + 2 * pad, s.h + 2 * pad, [110, 110, 116, 255]);
        fill(&mut img, x, ya, s.w + 2 * pad, s.h + 2 * pad, [40, 190, 110, 255]);
        match &s.before { Some((b, _)) => blit(&mut img, b, s.w, s.h, x + pad, yb + pad), None => fill(&mut img, x + pad, yb + pad, s.w, s.h, [0, 0, 0, 255]) }
        blit(&mut img, &s.after.0, s.w, s.h, x + pad, ya + pad);
        if let Some(b) = boxes[i] {
            let (bx0, by0, bx1, by1) = (x + pad + b[0], ya + pad + b[1], x + pad + b[2], ya + pad + b[3]);
            let red = [255, 60, 40, 255];
            fill(&mut img, bx0, by0, bx1 - bx0 + 1, 2, red); fill(&mut img, bx0, by1.saturating_sub(1), bx1 - bx0 + 1, 2, red);
            fill(&mut img, bx0, by0, 2, by1 - by0 + 1, red); fill(&mut img, bx1.saturating_sub(1), by0, 2, by1 - by0 + 1, red);
        }
        crate::ext::contact_sheet::draw_label(&mut img, sw, sh, x + pad + 3, ya + pad + 3, &format!("t={:.2}s", s.t), 2);
    }
    let dir = std::env::temp_dir().join("kimo-observe");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 32;
    let path = dir.join(format!("observe-{}-{n:02}.png", std::process::id())).to_string_lossy().replace('\\', "/");
    let mut fr = crate::effects::Frame::new(sw, sh);
    for (o, px) in fr.d.iter_mut().zip(img.iter()) { *o = *px as f32 / 255.0; }
    crate::render::write_image(&fr, &path)?;
    ss.media.push(Media { path: path.clone(), w: sw as u32, h: sh as u32, mime: "image/png" });
    Ok(path)
}

/// A postcondition guards the entire edit transaction, not just its project
/// pixels. Preserve the pre-call persistent state, including redo and the
/// allocator. A journal must never publish the tentative edit in between
/// dispatch and the expectation verdict.
struct Before{
    project:Project, undo:Vec<Project>, redo:Vec<Project>,
    undo_labels:Vec<String>, redo_labels:Vec<String>,
    checkpoints:Vec<(String,Project,usize)>,
    source_marks:std::collections::BTreeMap<String,(Option<f64>,Option<f64>)>,
    created_with:Option<Value>, snap_sz:usize, snap_n:u32, snap_clips:usize,
}
impl Before{
    fn capture(ss:&Session)->Result<Self,String>{
        // Cloning rollback shells shares Arc clips, but potentially many
        // asset/metadata maps remain owned. Count the actual JSON footprint
        // without allocating another serialization, then admit a conservative
        // copy budget before cloning. Reject resource-heavy transactions.
        let host=crate::guard::MemProfile::host();
        let available=host.budget.saturating_sub(host.live).min(host.available.unwrap_or(usize::MAX)).min(ss.resource_limits.memory_bytes.min(usize::MAX as u64) as usize);
        let limit=(available/4).min(128<<20);
        struct Counter{left:usize}
        impl std::io::Write for Counter{
            fn write(&mut self,b:&[u8])->std::io::Result<usize>{self.left=self.left.checked_sub(b.len()).ok_or_else(||std::io::Error::other("expectation rollback snapshot exceeds memory budget"))?;Ok(b.len())}
            fn flush(&mut self)->std::io::Result<()>{Ok(())}
        }
        let mut count=Counter{left:limit};
        for p in std::iter::once(&ss.project).chain(&ss.undo).chain(&ss.redo).chain(ss.checkpoints.iter().map(|c|&c.1)){
            serde_json::to_writer(&mut count,p).map_err(|e|format!("expectation admission failed before editing: {e}"))?;
        }
        Ok(Self{project:ss.project.clone(),undo:ss.undo.clone(),redo:ss.redo.clone(),undo_labels:ss.undo_labels.clone(),redo_labels:ss.redo_labels.clone(),checkpoints:ss.checkpoints.clone(),source_marks:ss.source_marks.clone(),created_with:ss.created_with.clone(),snap_sz:ss.snap_sz,snap_n:ss.snap_n,snap_clips:ss.snap_clips})
    }
    fn restore(self,ss:&mut Session){
        ss.project=self.project;ss.undo=self.undo;ss.redo=self.redo;
        ss.undo_labels=self.undo_labels;ss.redo_labels=self.redo_labels;ss.checkpoints=self.checkpoints;
        ss.source_marks=self.source_marks;ss.created_with=self.created_with;ss.snap_sz=self.snap_sz;ss.snap_n=self.snap_n;ss.snap_clips=self.snap_clips;
        crate::deps::set_base_dir(ss.project.base_dir.clone());
        ss.cache=crate::render::Cache::new();ss.fcache.clear();ss.audio_decode_cache.clear();ss.media.clear();
    }
}
pub(crate) struct Boundary{before:Option<Before>,pending_autosave:Option<String>}
/// Start a split dispatch/observe call (also used by the guarded MCP worker).
pub fn begin(ss:&mut Session,meta:&Meta)->Result<u32,String>{
    // Recover a stale boundary if a client previously abandoned it.
    abort(ss);
    if meta.expect.is_some(){
        ss.observe_txn=Some(Boundary{before:(!meta.keep_on_fail).then(||Before::capture(ss)).transpose()?,pending_autosave:None});
    }
    Ok(ss.snap_n)
}
pub fn abort(ss:&mut Session){
    if let Some(b)=ss.observe_txn.take(){if let Some(before)=b.before{before.restore(ss);}}
}
pub(crate) fn defer_autosave(ss:&mut Session,tool:&str)->bool{
    if let Some(b)=ss.observe_txn.as_mut(){b.pending_autosave=Some(tool.to_owned());true}else{false}
}
/// Wrap one tool call, including the transaction's postcondition and its
/// final durability status.
pub fn wrap(ss: &mut Session, args: &Value, run: impl FnOnce(&mut Session, &Value) -> Result<Value, String>) -> Result<Value, String> {
    let (clean,meta)=split_meta(args);
    let edits_before=begin(ss,&meta)?;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||run(ss,&clean))){
        Ok(Ok(v))=>finish(ss,edits_before,&meta,v),
        Ok(Err(e))=>{abort(ss);Err(e)}
        Err(e)=>{abort(ss);std::panic::resume_unwind(e)}
    }
}
/// Finalize the transaction after the guarded worker returns. A failed
/// expectation restores the pre-call state and publishes no new journal
/// generation. A kept or passed edit gets exactly one durability result.
pub fn finish(ss:&mut Session,edits_before:u32,meta:&Meta,v:Value)->Result<Value,String>{
    let b=ss.observe_txn.take();
    let (before,pending)=b.map(|b|(b.before,b.pending_autosave)).unwrap_or_default();
    let mut result=finish_inner(ss,edits_before,meta,v,before);
    if let (Ok(v),Some(tool))=(&mut result,pending){crate::ext::autosave::after(ss,&tool,v);}
    result
}
fn finish_inner(ss: &mut Session, edits_before: u32, meta: &Meta, mut v: Value, before:Option<Before>) -> Result<Value, String> {
    if ss.snap_n == edits_before || ss.undo.is_empty() { return Ok(v); }
    let label = ss.undo_labels.last().cloned().unwrap_or_default();
    let media_before = ss.media.len();
    // MCP's post-tool observation runs outside the guarded edit worker.
    // A resource panic here must never kill the session or turn a successful
    // edit into an ambiguous transport failure. Drop preview/cache scratch.
    let panic_text = |e: Box<dyn std::any::Any + Send>| {
        e.downcast_ref::<String>().cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "unknown evidence panic".into())
    };
    let obs = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| after_edit(ss, &label, meta.mode))) {
        Ok(v) => v,
        Err(e) => {
            ss.media.truncate(media_before);
            ss.cache = crate::render::Cache::new();
            json!({"mode":meta.mode.name(),"edit":label,"render_error":format!("observation aborted: {}",panic_text(e)),
                "note":"The edit completed; optional evidence is unavailable. Use observe:numbers or inspect a lower-cost range."})
        }
    };
    if let Some(ex) = &meta.expect {
        // A failed or aborted evidence read cannot certify an expectation.
        // Use the existing explicit keep/rollback behavior.
        let fails = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| expect::check(ss, ex))) {
            Ok(v) => v,
            Err(e) => {
                ss.media.truncate(media_before);
                ss.cache = crate::render::Cache::new();
                vec![json!({"expect":ex,"failed":[format!("expectation evidence aborted: {}",panic_text(e))]})]
            }
        };
        if !fails.is_empty() {
            if meta.keep_on_fail {
                if let Some(o) = v.as_object_mut() { o.insert("expect_failed".into(), json!(fails)); o.insert("observe".into(), obs); }
                return Ok(v);
            }
            if let Some(before)=before {before.restore(ss);}
            else {
                // Compatibility for direct legacy callers of finish that
                // did not begin an observation transaction.
                let _=crate::commands::dispatch(ss,"undo",&json!({}));ss.media.truncate(media_before);
            }
            return Err(format!("expectation failed, so the edit was rolled back: {}. What the edit did: {}",
                serde_json::to_string(&fails).unwrap_or_default(), serde_json::to_string(&obs).unwrap_or_default()));
        }
        if let Some(o) = v.as_object_mut() { o.insert("expect_passed".into(), json!(ex.as_array().map(|a| a.len()).unwrap_or(1))); }
    }
    if !obs.is_null() {
        if let Some(o) = v.as_object_mut() { o.insert("observe".into(), obs); } else { v = json!({"result": v, "observe": obs}); }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observe::testkit::*;
    #[test]
    fn meta_is_split_off_top_level_and_group_args() {
        let (a, m) = split_meta(&json!({"action": "add_clip", "args": {"x": 1, "observe": "full", "expect": {"visible": "c1", "at": 1}}}));
        assert_eq!(a, json!({"action": "add_clip", "args": {"x": 1}}));
        assert_eq!(m.mode, Mode::Full);
        assert!(m.expect.unwrap().is_array());
        let (_, m) = split_meta(&json!({"observe": false}));
        assert_eq!(m.mode, Mode::Off);
    }
    #[test]
    fn spans_cover_old_and_new_extent() {
        let mut ss = session();
        let t = track(&mut ss);
        let c = solid(&mut ss, &t, 1.0, 2.0);
        let before = ss.project.clone();
        call(&mut ss, "move_clip", json!({"clip_id": c, "start": 5.0}));
        let (sp, global, ids) = spans(&before, &ss.project);
        assert!(!global);
        assert_eq!(ids, vec![c]);
        assert_eq!(sp, vec![[1.0, 7.0]], "from the old start to the new end");
        let p = probes(&ss.project, &sp, false, 4);
        assert!(!p.is_empty() && p.len() <= 4);
    }
    #[test]
    fn wrap_observes_edits_and_not_reads() {
        let mut ss = session();
        let t = track(&mut ss);
        let r = wrap(&mut ss, &json!({"track_id": t, "source_type": "solid", "color": [1, 0, 0], "start": 0, "duration": 2, "observe": "numbers"}), |ss, a| crate::commands::dispatch(ss, "add_clip", a)).unwrap();
        assert_eq!(r["observe"]["mode"], "numbers");
        assert_eq!(r["observe"]["touched"]["spans"][0], json!([0.0, 2.0]));
        assert!(r["observe"].get("findings").is_none());
        assert!(r["observe"].get("counts").is_none());
        let r2 = wrap(&mut ss, &json!({}), |ss, a| crate::commands::dispatch(ss, "timeline_summary", a)).unwrap();
        assert!(r2.get("observe").is_none(), "a read is not observed");
    }
    #[test]
    fn a_failed_expectation_rolls_the_edit_back() {
        let mut ss = session();
        let t = track(&mut ss);
        solid(&mut ss, &t, 0.0, 2.0);
        let before = serde_json::to_string(&ss.project).unwrap();
        // Only the explicitly requested missing clip fails, not the intentional two-frame flash.
        let e = wrap(&mut ss, &json!({"track_id": t, "source_type": "solid", "color": [1, 1, 1], "start": 2.0, "duration": 0.066, "observe": "numbers", "expect": {"visible": "@missing", "at": 2.0}}), |ss, a| crate::commands::dispatch(ss, "add_clip", a)).unwrap_err();
        assert!(e.contains("rolled back") && e.contains("@missing"), "{e}");
        assert_eq!(serde_json::to_string(&ss.project).unwrap(), before, "the project is exactly as before the edit");
        // the same edit with on_fail keep stays, and says what failed
        let ok = wrap(&mut ss, &json!({"track_id": t, "source_type": "solid", "color": [1, 1, 1], "start": 2.0, "duration": 0.066, "observe": "numbers", "expect": {"visible": "@missing", "at": 2.0}, "on_fail": "keep"}), |ss, a| crate::commands::dispatch(ss, "add_clip", a)).unwrap();
        assert!(ok["expect_failed"].is_array());
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    //! Real sessions built through the engine's own tools (no media decoded: solid colour and text clips), so the
    //! checks use projects exactly as agents make them.
    use crate::commands::{dispatch, Session};
    use serde_json::{json, Value};
    pub fn session() -> Session {
        let mut ss = Session::new();
        dispatch(&mut ss, "project_set", &json!({"width": 1920, "height": 1080, "fps": 30})).unwrap();
        ss
    }
    pub fn call(ss: &mut Session, name: &str, args: Value) -> Value { dispatch(ss, name, &args).unwrap_or_else(|e| panic!("{name}: {e}")) }
    pub fn track(ss: &mut Session) -> String { call(ss, "add_track", json!({}))["track_id"].as_str().unwrap().to_string() }
    pub fn solid(ss: &mut Session, track: &str, start: f64, dur: f64) -> String {
        call(ss, "add_clip", json!({"track_id": track, "source_type": "solid", "color": [0.2, 0.3, 0.4], "start": start, "duration": dur}))["clip_id"].as_str().unwrap().to_string()
    }
    pub fn text(ss: &mut Session, track: &str, t: &str, start: f64, dur: f64) -> String {
        call(ss, "add_text", json!({"track_id": track, "text": t, "start": start, "duration": dur}))["clip_id"].as_str().unwrap().to_string()
    }
}
