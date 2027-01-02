//! Exact reviewed whole-program section permutation for explicit sync tracks.
//! Every retained source window is mapped once on the shared frame/sample
//! lattice; managed and linked owners stay live.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const MAX_SECTIONS: usize = 128;
const MAX_PIECES: usize = 8192;
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum MarkerMode {
    Preserve,
    Permute,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    ranges: Vec<[i64; 2]>,
    track_ids: Vec<String>,
    marker_mode: MarkerMode,
    managed_multicam_overlap_track_ids: Vec<String>,
}
#[derive(Clone, Copy)]
pub(super) struct Section {
    pub(super) a: i64,
    pub(super) b: i64,
    pub(super) shift: i64,
}
#[derive(Clone, Copy)]
pub(super) struct Piece {
    pub(super) section: usize,
    pub(super) a: i64,
    pub(super) b: i64,
    pub(super) d: i64,
}

pub(super) fn ids(
    p: &Project,
    rows: &[String],
    nonempty: bool,
) -> Result<BTreeSet<String>, String> {
    let set = rows.iter().cloned().collect::<BTreeSet<_>>();
    if rows.len() > 64
        || (nonempty && rows.is_empty())
        || set.len() != rows.len()
        || rows
            .iter()
            .any(|id| id.is_empty() || !p.tracks.iter().any(|t| &t.id == id))
    {
        return Err(
            "section permutation requires unique explicit existing track IDs (max 64)".into(),
        );
    }
    Ok(set)
}
fn sections(k: Clock, last: i64, r: &Request) -> Result<Vec<Section>, String> {
    if r.ranges.is_empty() || r.ranges.len() > MAX_SECTIONS {
        return Err("section permutation requires 1..128 complete partition ranges".into());
    }
    let mut raw = vec![];
    let mut dest = 0_i64;
    for [a, b] in &r.ranges {
        if *a < 0 || *b <= *a || *b > last {
            return Err("section ranges must be nonempty within the original program".into());
        }
        let shift = k.delta(dest - *a)?;
        if shift % k.sample != 0 {
            return Err("section permutation needs every translation on the common picture/48 kHz sample lattice".into());
        }
        raw.push(Section {
            a: *a,
            b: *b,
            shift,
        });
        dest = dest
            .checked_add(b - a)
            .ok_or("section permutation length overflow")?;
        if dest > last {
            return Err("section ranges must partition the program exactly".into());
        }
    }
    raw.sort_by_key(|s| s.a);
    let mut cursor = 0;
    let mut merged: Vec<Section> = vec![];
    for s in raw {
        if s.a != cursor {
            return Err("section ranges must partition the program without gap or overlap".into());
        }
        cursor = s.b;
        if let Some(prev) = merged.last_mut() {
            if prev.shift == s.shift && prev.b == s.a {
                prev.b = s.b;
                continue;
            }
        }
        merged.push(s);
    }
    if cursor != last || dest != last {
        return Err("section ranges must partition the program exactly".into());
    }
    Ok(merged)
}
pub(super) fn pieces(
    k: Clock,
    sections: &[Section],
    a: i64,
    b: i64,
    picture: bool,
) -> Result<Vec<Piece>, String> {
    let boundary = |f: i64| -> Result<i64, String> {
        let tick = k.delta(f)?;
        Ok(if picture {
            tick
        } else {
            k.nearest_sample(tick) * k.sample
        })
    };
    if b <= a {
        return Err("section permutation material span must be nonempty".into());
    }
    let mut out = vec![];
    let mut cursor = a;
    for (i, s) in sections.iter().enumerate() {
        let sa = boundary(s.a)?;
        let sb = boundary(s.b)?;
        let l = a.max(sa);
        let h = b.min(sb);
        if l >= h {
            continue;
        }
        if l != cursor {
            return Err("section permutation would omit an original material interval".into());
        }
        // Verify rounded absolute edges, not just interval length.
        let (da, db) = (
            boundary(s.a + s.shift / k.frame)?,
            boundary(s.b + s.shift / k.frame)?,
        );
        if (da - sa, db - sb) != (s.shift, s.shift) {
            return Err("section permutation record boundary phase changed".into());
        }
        Clock::add(l, s.shift)?;
        Clock::add(h, s.shift)?;
        out.push(Piece {
            section: i,
            a: l,
            b: h,
            d: s.shift,
        });
        cursor = h;
    }
    if cursor != b {
        return Err("section permutation material extends beyond complete partition".into());
    }
    Ok(out)
}
pub(super) fn actual(k: Clock, m: &Member) -> (i64, i64, i64) {
    let tick = |v| {
        if m.picture {
            v
        } else {
            k.nearest_sample(v) * k.sample
        }
    };
    (tick(m.start), tick(m.end), tick(m.source_in))
}
pub(super) fn project_member(
    k: Clock,
    m: &Member,
    s: Piece,
    new_id: String,
) -> Result<Member, String> {
    let (a, b, src) = actual(k, m);
    let mut next = m.clone();
    next.clip_id = new_id;
    next.start = Clock::add(if s.a == a { m.start } else { s.a }, s.d)?;
    next.end = Clock::add(if s.b == b { m.end } else { s.b }, s.d)?;
    next.source_in = if s.a == a {
        m.source_in
    } else {
        Clock::add(src, s.a - a)?
    };
    let (na, nb, ns) = actual(k, &next);
    if (na, nb, ns) != (s.a + s.d, s.b + s.d, src + s.a - a) {
        return Err("section permutation would change original member sample/frame mapping".into());
    }
    next.projected(k)?;
    Ok(next)
}
pub(super) fn clip_piece(c: &Clip, m: &Member, k: Clock) -> Result<Arc<Clip>, String> {
    let (start, duration, in_point) = m.projected(k)?;
    let mut q = c.clone();
    q.id = m.clip_id.clone();
    q.start = start;
    q.duration = duration;
    q.in_point = in_point;
    if q.id != c.id {
        q.name = None;
    }
    Ok(Arc::new(q))
}
pub(super) fn row(old: &Member, next: &Member, k: Clock, gid: Option<&str>) -> Value {
    let (a, b, src) = actual(k, next);
    let step = if next.picture { k.frame } else { k.sample };
    json!({"old_clip_id":old.clip_id,"clip_id":next.clip_id,"track_id":old.track_id,"group_id":gid,
        "clock":if old.picture{"picture_frame"}else{"record_sample"},"record_in":a/step,"record_out":b/step,"source_in":src/step})
}
pub(super) fn static_profile(p: &Project, t: &crate::model::Track, c: &Clip) -> Result<(), String> {
    if t.locked || p.track_mix.contains_key(&t.id) {
        return Err("section permutation refuses locked or processed selected tracks".into());
    }
    range_extract::static_permutation_clip(p, c)?;
    if c.audio
        .native_pcm_clock
        .as_ref()
        .is_some_and(|cert| cert.rate != 48000)
    {
        return Err("section permutation ordinary/linked sound requires 48 kHz source clock; use reviewed native multicam for 96 kHz".into());
    }
    if p.editorial.captions.values().any(|g| g.track_id == t.id)
        || p.editorial
            .group_origins
            .values()
            .any(|g| g.track_id == t.id)
    {
        return Err("section permutation refuses track-level caption or ungroup anchors".into());
    }
    Ok(())
}
pub(super) fn remember(
    p: &Project,
    c: &Clip,
    m: &Member,
    k: Clock,
    assets: &mut BTreeSet<String>,
    ext: &mut BTreeMap<source_patch::ProofKey, i64>,
) -> Result<(), String> {
    if matches!(c.source, Source::Media { .. }) {
        media_check(p, c, m, k)?;
        if m.picture && crate::render::original_vfr::has_binding(p, &m.asset_id) {
            return Err("section permutation needs matching-rate original CFR media".into());
        }
        assets.insert(m.asset_id.clone());
        source_patch::extend_extent(ext, m, k)?;
    } else if !m.picture
        || !matches!(
            c.source,
            Source::Solid { .. } | Source::Gradient { .. } | Source::Shape { .. }
        )
    {
        return Err("section permutation needs static graphic or original-only media".into());
    }
    Ok(())
}
fn markers(
    p: &Project,
    next: &mut Project,
    k: Clock,
    sections: &[Section],
    last: i64,
    r: &Request,
) -> Result<Vec<Value>, String> {
    if matches!(r.marker_mode, MarkerMode::Preserve) {
        return Ok(vec![]);
    }
    let mut rows = vec![];
    for m in &mut next.markers {
        crate::guard::check();
        let a = k.admit(m.time, k.frame)?;
        let b = k.admit(m.time + m.duration, k.frame)?;
        if a >= k.delta(last)? {
            continue;
        }
        let s = sections
            .iter()
            .find(|s| k.delta(s.a).is_ok_and(|v| v <= a) && k.delta(s.b).is_ok_and(|v| a < v))
            .ok_or("section permutation marker outside program")?;
        if b < a || b > k.delta(s.b)? {
            return Err(format!(
                "section permutation marker '{}' crosses a permutation discontinuity; choose preserve or split marker explicitly",
                m.id
            ));
        }
        let na = Clock::add(a, s.shift)?;
        let nb = Clock::add(b, s.shift)?;
        m.time = k.seconds(na);
        m.duration = k.seconds(nb - na);
        if s.shift != 0 {
            rows.push(json!({"id":m.id,"old_record_in":a/k.frame,"new_record_in":na/k.frame,"old_record_out":b/k.frame,"new_record_out":nb/k.frame}));
        }
    }
    let _ = p;
    Ok(rows)
}

fn build(p: &Project, k: Clock, r: &Request) -> Result<(Project, Value, bool), String> {
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    let last = k.admit(p.duration(), k.frame)? / k.frame;
    if last <= 0 {
        return Err(
            "section permutation requires nonempty program with exact frame duration".into(),
        );
    }
    let sections = sections(k, last, r)?;
    let selected = ids(p, &r.track_ids, true)?;
    let allowed = ids(p, &r.managed_multicam_overlap_track_ids, false)?;
    let managed_tracks = p
        .editorial
        .multicams
        .values()
        .map(|g| g.track_id.as_str())
        .collect::<HashSet<_>>();
    if allowed.iter().any(|x| managed_tracks.contains(x.as_str())) {
        return Err("ordinary overlap authorization cannot name managed owners".into());
    }
    if !p.hooks.is_empty() || p.surround_mix.is_some() || p.master_speech_level != 0. {
        return Err("section permutation refuses hooks and surround/master processing".into());
    }
    crate::media_pins::validate(p)?;
    let mut candidate = p.clone();
    let mut used = multicam_range::reserve_ids(p)?;
    let by = index(p)?;
    let mut assets = BTreeSet::new();
    let mut ext = BTreeMap::new();
    let mut projected: BTreeMap<String, Vec<Arc<Clip>>> = BTreeMap::new();
    let mut rows = vec![];
    let mut group_rows = vec![];
    for (gid, g) in &p.editorial.av_links {
        crate::guard::check();
        let member_pieces = g
            .members
            .iter()
            .map(|m| {
                let (a, b, _) = actual(k, m);
                pieces(k, &sections, a, b, m.picture)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let touched = g
            .members
            .iter()
            .zip(&member_pieces)
            .any(|(m, v)| selected.contains(&m.track_id) && (v.len() != 1 || v[0].d != 0));
        if !touched {
            continue;
        }
        if g.clock(p)? != k || g.members.iter().any(|m| !selected.contains(&m.track_id)) {
            return Err(
                "section permutation linked group crosses explicit sync track scope".into(),
            );
        }
        let pic = &member_pieces[0];
        if member_pieces
            .iter()
            .any(|v| v.len() != pic.len() || v.iter().zip(pic).any(|(a, b)| a.section != b.section))
        {
            return Err(
                "section permutation would create an orphan linked J/L member at a scene boundary"
                    .into(),
            );
        }
        candidate.editorial.av_links.remove(gid);
        let mut new_ids = vec![];
        for n in 0..pic.len() {
            crate::guard::check();
            let id = if n == 0 {
                gid.clone()
            } else {
                multicam_assembly::id(&mut candidate, &mut used, "avlink")?
            };
            let mut next = g.clone();
            for (i, m) in g.members.iter().enumerate() {
                let (t, c) = by[m.clip_id.as_str()];
                static_profile(p, t, c)?;
                remember(p, c, m, k, &mut assets, &mut ext)?;
                let fresh = if n == 0 {
                    m.clip_id.clone()
                } else {
                    multicam_range::allocate(&mut candidate, &mut used)?
                };
                let q = project_member(k, m, member_pieces[i][n], fresh)?;
                let clip = clip_piece(c, &q, k)?;
                remember(p, &clip, &q, k, &mut assets, &mut ext)?;
                rows.push(row(m, &q, k, Some(&id)));
                projected.entry(m.clip_id.clone()).or_default().push(clip);
                next.members[i] = q;
                if rows.len() > MAX_PIECES {
                    return Err("section permutation piece budget exceeded".into());
                }
            }
            candidate.editorial.av_links.insert(id.clone(), next);
            new_ids.push(id);
        }
        group_rows.push(json!({"old_group_id":gid,"retained_group_ids":new_ids}));
    }
    let linked = ids_value(&p.editorial.av_links);
    for t in &p.tracks {
        if !selected.contains(&t.id) || managed_tracks.contains(t.id.as_str()) {
            continue;
        }
        for c in &t.clips {
            crate::guard::check();
            if linked.contains(c.id.as_str()) {
                continue;
            }
            let picture = range_extract::picture_or_audio(p, c)?;
            let step = if picture { k.frame } else { k.sample };
            let a = k.admit(c.start, step)?;
            let b = k.admit(c.start + c.duration, step)?;
            let v = pieces(k, &sections, a, b, picture)?;
            if v.len() == 1 && v[0].d == 0 {
                continue;
            }
            static_profile(p, t, c)?;
            let asset_id = if let Source::Media { asset } = &c.source {
                asset.clone()
            } else {
                String::new()
            };
            let m = Member {
                clip_id: c.id.clone(),
                track_id: t.id.clone(),
                asset_id,
                picture,
                start: a,
                end: b,
                source_in: k.admit(c.in_point, step)?,
            };
            remember(p, c, &m, k, &mut assets, &mut ext)?;
            for (i, s) in v.into_iter().enumerate() {
                let fresh = if i == 0 {
                    c.id.clone()
                } else {
                    multicam_range::allocate(&mut candidate, &mut used)?
                };
                let q = project_member(k, &m, s, fresh)?;
                let piece = clip_piece(c, &q, k)?;
                remember(p, &piece, &q, k, &mut assets, &mut ext)?;
                rows.push(row(&m, &q, k, None));
                projected.entry(c.id.clone()).or_default().push(piece);
                if rows.len() > MAX_PIECES {
                    return Err("section permutation piece budget exceeded".into());
                }
            }
        }
    }
    range_extract::audit_clip_ids(p, projected.keys().map(String::as_str), &mut candidate)?;
    for t in &mut candidate.tracks {
        let mut out = vec![];
        for c in &t.clips {
            if let Some(v) = projected.get(&c.id) {
                out.extend(v.iter().cloned());
            } else {
                out.push(c.clone());
            }
        }
        t.clips = out;
    }
    let managed_map = |a: i64, b: i64| -> Result<Vec<(i64, i64, i64)>, String> {
        let v = pieces(k, &sections, k.delta(a)?, k.delta(b)?, true)?;
        Ok(v.iter()
            .map(|s| (s.a / k.frame, s.b / k.frame, s.d))
            .collect())
    };
    // A managed reel that is left outside the scope cannot be implicitly
    // interpreted as a moved scene; reject rather than guess its ownership.
    for g in p.editorial.multicams.values() {
        let a = multicam_range::af(k, g.start)?;
        let b = multicam_range::af(k, g.start + g.duration)?;
        if !selected.contains(&g.track_id) && managed_map(a, b)? != [(a, b, 0)] {
            return Err("section permutation crosses unselected managed reel; explicitly select its owner track".into());
        }
    }
    let managed =
        multicam_extract::transform(p, &mut candidate, k, &selected, &allowed, managed_map)?;
    let marker_rows = markers(p, &mut candidate, k, &sections, last, r)?;
    let expected = serde_json::to_vec(&candidate).map_err(|e| e.to_string())?;
    crate::sequence::reconcile(p, &mut candidate, "section_permutation")?;
    crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
    if expected != serde_json::to_vec(&candidate).map_err(|e| e.to_string())? {
        return Err("section permutation would reconcile unreviewed state".into());
    }
    let existing = candidate
        .tracks
        .iter()
        .filter(|t| !managed.added_tracks.contains(&t.id))
        .collect::<Vec<_>>();
    if existing.len() != p.tracks.len()
        || candidate.tracks.len() != existing.len() + managed.added_tracks.len()
        || p.tracks.iter().zip(existing).any(|(a, b)| {
            a.id != b.id
                || (!selected.contains(&a.id)
                    && (serde_json::to_vec(a).ok() != serde_json::to_vec(b).ok()
                        || !a.clips.iter().zip(&b.clips).all(|(x, y)| Arc::ptr_eq(x, y))))
        })
    {
        return Err("section permutation would change unselected track state".into());
    }
    if k.admit(candidate.duration(), k.frame)? != k.delta(last)? {
        return Err("section permutation would change whole-program duration; preserve explicit endpoint material".into());
    }
    validate(&candidate)?;
    crate::sequence::validate_snapshot(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    managed.verify_originals(p, k, &assets, &ext)?;
    let changed = !rows.is_empty() || !managed.rows.is_empty() || !marker_rows.is_empty();
    Ok((
        candidate,
        json!({"duration_frames":last,"sections":sections.iter().map(|s|json!({"source":[s.a,s.b],"output":[s.a+s.shift/k.frame,s.b+s.shift/k.frame],"delta_samples":s.shift/k.sample})).collect::<Vec<_>>(),
        "clip_pieces":rows,"linked_groups":group_rows,"managed_reels":managed.rows,
        "final_ordinary_overlaps":managed.overlaps,"added_managed_tracks":managed.added_tracks,"markers":marker_rows}),
        changed,
    ))
}
fn run(s: &mut Session, args: &Value, apply: bool) -> Result<Value, String> {
    let mut q = args.clone();
    if apply {
        q.as_object_mut()
            .ok_or("section permutation requires object")?
            .remove("expected_plan_sha256");
    }
    let r: Request =
        serde_json::from_value(q).map_err(|e| format!("invalid section permutation: {e}"))?;
    let p = &s.project;
    let k = Clock::from_fps(p.fps)?;
    let h = crate::sequence::plan_state::digest(p, &r, b"kimo-reviewed-section-permutation-v1")?;
    if apply && str_arg(args, "expected_plan_sha256")? != h {
        return Err("stale reviewed section permutation plan; preview again".into());
    }
    match build(p, k, &r) {
        Ok((candidate, changes, changed)) => {
            if apply && changed {
                s.project = candidate;
                s.cache = crate::render::Cache::new();
                s.fcache.clear();
                s.audio_decode_cache.clear();
            }
            Ok(
                json!({"admissible":true,"plan_sha256":h,"changes":changes,"applied":apply&&changed,"no_history":!apply||!changed}),
            )
        }
        Err(e) if !apply => {
            Ok(json!({"admissible":false,"plan_sha256":h,"blocker":e,"changes":Value::Null}))
        }
        Err(e) => Err(e),
    }
}
pub(super) fn commands() -> Vec<Command> {
    let fields = || {
        vec![
            (
                "ranges",
                json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":0}},"description":"complete partition of original program in desired output order; exact half-open frame pairs"}),
            ),
            (
                "track_ids",
                json!({"type":"array","minItems":1,"maxItems":64,"uniqueItems":true,"items":{"type":"string"},"description":"complete selected sync track scope"}),
            ),
            (
                "marker_mode",
                json!({"type":"string","enum":["preserve","permute"],"description":"preserve all markers or move contained frame-aligned markers with each section"}),
            ),
            (
                "managed_multicam_overlap_track_ids",
                json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string"},"description":"exact union of ordinary track IDs overlapping affected retained managed reels in final layout"}),
            ),
        ]
    };
    let names = [
        "ranges",
        "track_ids",
        "marker_mode",
        "managed_multicam_overlap_track_ids",
    ];
    let mut commit = fields();
    commit.push((
        "expected_plan_sha256",
        s("exact reviewed section permutation digest"),
    ));
    vec![
        Command {
            name: "plan_sync_section_permutation",
            description: "Plan a complete exact-frame sequence permutation of selected sync tracks while retaining live native multicam and linked recorder ownership. No mutation.",
            mutates: false,
            schema: obj(fields(), &names),
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_sync_section_permutation",
            description: "Apply the reviewed whole-program sync-track section permutation atomically, preserving native source windows and editable reel recipes. Requires exact plan digest.",
            mutates: true,
            schema: obj(
                commit,
                &[
                    "ranges",
                    "track_ids",
                    "marker_mode",
                    "managed_multicam_overlap_track_ids",
                    "expected_plan_sha256",
                ],
            ),
            run: |s, a| run(s, a, true),
        },
    ]
}
