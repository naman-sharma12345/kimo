//! Reviewed scene insertion from an immutable pre-edit timeline donor.
//! Retained original and explicit copy projections are separate. Nothing
//! reads partially shifted donor material or publishes temporary placements.
use super::section_permutation as geom;
use super::*;
use geom::{Piece, Section};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const MAX_PIECES: usize = 8192;
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum MarkerMode {
    Preserve,
    RippleCopy,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_in_frame: i64,
    source_out_frame: i64,
    destination_record_frame: i64,
    sync_track_ids: Vec<String>,
    marker_mode: MarkerMode,
    managed_multicam_overlap_track_ids: Vec<String>,
}
struct Geometry {
    source_lo: i64,
    source_hi: i64,
    dest: i64,
    len: i64,
    delta: i64,
    copy_delta: i64,
    k: Clock,
    sections: Vec<Section>,
    last: i64,
}
impl Geometry {
    fn new(p: &Project, k: Clock, r: &Request) -> Result<Self, String> {
        let last = k.admit(p.duration(), k.frame)? / k.frame;
        let (source_lo, source_hi, dest) = (
            r.source_in_frame,
            r.source_out_frame,
            r.destination_record_frame,
        );
        if source_lo < 0 || source_hi <= source_lo || source_hi > last || dest < 0 || dest > last {
            return Err("scene insert needs a nonempty donor within the original program and an absolute destination frame".into());
        }
        let len = source_hi - source_lo;
        let delta = k.delta(len)?;
        let copy_delta = k.delta(dest - source_lo)?;
        if delta % k.sample != 0 || copy_delta % k.sample != 0 {
            return Err("scene insert requires donor placement and ripple on the exact common picture/48 kHz sample lattice".into());
        }
        let end = last
            .checked_add(len)
            .ok_or("scene insert duration overflow")?;
        if k.seconds(Clock::checked(k.delta(end)?)?) > crate::guard::limits().max_duration_s {
            return Err("scene insert exceeds supported program duration".into());
        }
        let mut sections = vec![];
        if dest > 0 {
            sections.push(Section {
                a: 0,
                b: dest,
                shift: 0,
            });
        }
        if dest < last {
            sections.push(Section {
                a: dest,
                b: last,
                shift: delta,
            });
        }
        // The whole native audio section boundary maps exactly at both ends.
        let (a, b) = multicam_range::audio_bounds(k, source_lo, source_hi)?;
        let (x, y) = multicam_range::audio_bounds(k, dest, dest + len)?;
        if (x - a, y - b) != (copy_delta, copy_delta) {
            return Err(
                "scene insert donor rounded record edges do not preserve sample phase".into(),
            );
        }
        Ok(Self {
            source_lo,
            source_hi,
            dest,
            len,
            delta,
            copy_delta,
            k,
            sections,
            last,
        })
    }
    fn record_edge(&self, f: i64, picture: bool) -> Result<i64, String> {
        let t = self.k.delta(f)?;
        Ok(if picture {
            t
        } else {
            self.k.nearest_sample(t) * self.k.sample
        })
    }
    fn donor(&self, a: i64, b: i64, picture: bool) -> Result<Option<Piece>, String> {
        let lo = a.max(self.record_edge(self.source_lo, picture)?);
        let hi = b.min(self.record_edge(self.source_hi, picture)?);
        if lo >= hi {
            return Ok(None);
        }
        Clock::add(lo, self.copy_delta)?;
        Clock::add(hi, self.copy_delta)?;
        Ok(Some(Piece {
            section: 0,
            a: lo,
            b: hi,
            d: self.copy_delta,
        }))
    }
    fn member(&self, m: &Member) -> Result<(Vec<Piece>, Option<Piece>), String> {
        let (a, b, _) = geom::actual(self.k, m);
        Ok((
            geom::pieces(self.k, &self.sections, a, b, m.picture)?,
            self.donor(a, b, m.picture)?,
        ))
    }
    fn managed(&self, a: i64, b: i64) -> Result<Vec<(i64, i64, i64)>, String> {
        Ok(geom::pieces(
            self.k,
            &self.sections,
            self.k.delta(a)?,
            self.k.delta(b)?,
            true,
        )?
        .into_iter()
        .map(|s| (s.a / self.k.frame, s.b / self.k.frame, s.d))
        .collect())
    }
    fn managed_donor(&self, a: i64, b: i64) -> Result<Vec<(i64, i64, i64)>, String> {
        Ok(self
            .donor(self.k.delta(a)?, self.k.delta(b)?, true)?
            .into_iter()
            .map(|s| (s.a / self.k.frame, s.b / self.k.frame, s.d))
            .collect())
    }
}
fn marker_map(
    p: &Project,
    candidate: &mut Project,
    g: &Geometry,
    r: &Request,
    used: &mut HashSet<String>,
) -> Result<Vec<Value>, String> {
    if matches!(r.marker_mode, MarkerMode::Preserve) {
        return Ok(vec![]);
    }
    let k = g.k;
    let dest = k.delta(g.dest)?;
    let lo = k.delta(g.source_lo)?;
    let hi = k.delta(g.source_hi)?;
    let mut rows = vec![];
    let mut markers = vec![];
    used.extend(p.markers.iter().map(|m| m.id.clone()));
    for m in &p.markers {
        crate::guard::check();
        let a = k.admit(m.time, k.frame)?;
        let b = k.admit(m.time + m.duration, k.frame)?;
        if b < a {
            return Err("scene insert invalid marker extent".into());
        }
        let point = a == b;
        if !point && a < dest && b > dest {
            return Err("scene insert duration marker crosses insertion boundary".into());
        }
        let shift = if a >= dest { g.delta } else { 0 };
        let mut existing = m.clone();
        if shift != 0 {
            existing.time = k.seconds(Clock::add(a, shift)?);
            Clock::add(b, shift)?;
            rows.push(json!({"marker_id":m.id,"old_frame":a/k.frame,"record_frame":(a+shift)/k.frame,"donor_copy":false}));
        }
        markers.push(existing);
        let intersects = if point {
            a >= lo && a < hi
        } else {
            a < hi && b > lo
        };
        if intersects {
            if a < lo || b > hi {
                return Err("scene insert duration marker crosses donor range boundary".into());
            }
            let mut copy = m.clone();
            copy.id = multicam_assembly::id(candidate, used, "marker")?;
            copy.time = k.seconds(Clock::add(a, g.copy_delta)?);
            Clock::add(b, g.copy_delta)?;
            rows.push(
                json!({"old_marker_id":m.id,"marker_id":copy.id,"old_frame":a/k.frame,
                "record_frame":(a+g.copy_delta)/k.frame,"donor_copy":true}),
            );
            markers.push(copy);
        }
    }
    candidate.markers = markers;
    Ok(rows)
}

fn build(p: &Project, k: Clock, r: &Request) -> Result<(Project, Value), String> {
    validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    crate::media_pins::validate(p)?;
    let g = Geometry::new(p, k, r)?;
    let selected = geom::ids(p, &r.sync_track_ids, true)?;
    let allowed = geom::ids(p, &r.managed_multicam_overlap_track_ids, false)?;
    let managed_tracks = p
        .editorial
        .multicams
        .values()
        .map(|m| m.track_id.as_str())
        .collect::<HashSet<_>>();
    if allowed.iter().any(|x| managed_tracks.contains(x.as_str())) {
        return Err("ordinary overlap authorization cannot name managed owners".into());
    }
    if !p.hooks.is_empty() || p.surround_mix.is_some() || p.master_speech_level != 0. {
        return Err("scene insert refuses hooks and surround/master processing".into());
    }
    let by = index(p)?;
    let mut candidate = p.clone();
    let mut used = multicam_range::reserve_ids(p)?;
    let mut assets = BTreeSet::new();
    let mut ext = BTreeMap::new();
    let mut projected: BTreeMap<String, Vec<Arc<Clip>>> = BTreeMap::new();
    let mut rows = vec![];
    let mut groups = vec![];
    let mut donor_count = 0usize;
    for (gid, group) in &p.editorial.av_links {
        crate::guard::check();
        let parts = group
            .members
            .iter()
            .map(|m| g.member(m))
            .collect::<Result<Vec<_>, _>>()?;
        let touched = group.members.iter().zip(&parts).any(|(m, (v, donor))| {
            selected.contains(&m.track_id) && (v.len() != 1 || v[0].d != 0 || donor.is_some())
        });
        if !touched {
            continue;
        }
        if group.clock(p)? != k
            || group
                .members
                .iter()
                .any(|m| !selected.contains(&m.track_id))
        {
            return Err("scene insert linked group crosses explicit sync track scope".into());
        }
        let (pic, copy) = &parts[0];
        if parts.iter().any(|(v, c)| {
            v.len() != pic.len()
                || v.iter().zip(pic).any(|(a, b)| a.section != b.section)
                || c.is_some() != copy.is_some()
        }) {
            return Err("scene insert would create an orphan linked J/L member at donor or destination boundary".into());
        }
        candidate.editorial.av_links.remove(gid);
        let mut ids = vec![];
        for n in 0..pic.len() + usize::from(copy.is_some()) {
            crate::guard::check();
            let is_copy = n >= pic.len();
            let id = if n == 0 {
                gid.clone()
            } else {
                multicam_assembly::id(&mut candidate, &mut used, "avlink")?
            };
            let mut next = group.clone();
            for (i, m) in group.members.iter().enumerate() {
                let (t, c) = by[m.clip_id.as_str()];
                geom::static_profile(p, t, c)?;
                geom::remember(p, c, m, k, &mut assets, &mut ext)?;
                let fresh = if n == 0 {
                    m.clip_id.clone()
                } else {
                    multicam_range::allocate(&mut candidate, &mut used)?
                };
                let s = if is_copy {
                    parts[i].1.ok_or("missing donor group member")?
                } else {
                    parts[i].0[n]
                };
                let q = geom::project_member(k, m, s, fresh)?;
                let (old_a, old_b, _) = geom::actual(k, m);
                let piece = if !is_copy
                    && q.clip_id == m.clip_id
                    && s.d == 0
                    && (s.a, s.b) == (old_a, old_b)
                {
                    t.clips
                        .iter()
                        .find(|x| x.id == m.clip_id)
                        .ok_or("missing incumbent linked clip")?
                        .clone()
                } else {
                    geom::clip_piece(c, &q, k)?
                };
                geom::remember(p, &piece, &q, k, &mut assets, &mut ext)?;
                let mut receipt = geom::row(m, &q, k, Some(&id));
                receipt["donor_copy"] = json!(is_copy);
                rows.push(receipt);
                projected.entry(m.clip_id.clone()).or_default().push(piece);
                next.members[i] = q;
                if is_copy {
                    donor_count += 1;
                }
                if rows.len() > MAX_PIECES {
                    return Err("scene insert piece budget exceeded".into());
                }
            }
            candidate.editorial.av_links.insert(id.clone(), next);
            ids.push(json!({"group_id":id,"donor_copy":is_copy}));
        }
        groups.push(json!({"old_group_id":gid,"output_groups":ids}));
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
            let v = geom::pieces(k, &g.sections, a, b, picture)?;
            let donor = g.donor(a, b, picture)?;
            if v.len() == 1 && v[0].d == 0 && donor.is_none() {
                continue;
            }
            geom::static_profile(p, t, c)?;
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
            geom::remember(p, c, &m, k, &mut assets, &mut ext)?;
            let n = v.len();
            for (i, s) in v.into_iter().chain(donor).enumerate() {
                let is_copy = i >= n;
                let fresh = if i == 0 {
                    c.id.clone()
                } else {
                    multicam_range::allocate(&mut candidate, &mut used)?
                };
                let q = geom::project_member(k, &m, s, fresh)?;
                let piece =
                    if !is_copy && q.clip_id == m.clip_id && s.d == 0 && (s.a, s.b) == (a, b) {
                        c.clone()
                    } else {
                        geom::clip_piece(c, &q, k)?
                    };
                geom::remember(p, &piece, &q, k, &mut assets, &mut ext)?;
                let mut receipt = geom::row(&m, &q, k, None);
                receipt["donor_copy"] = json!(is_copy);
                rows.push(receipt);
                projected.entry(c.id.clone()).or_default().push(piece);
                if is_copy {
                    donor_count += 1;
                }
                if rows.len() > MAX_PIECES {
                    return Err("scene insert piece budget exceeded".into());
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
    for m in p.editorial.multicams.values() {
        let a = multicam_range::af(k, m.start)?;
        let b = multicam_range::af(k, m.start + m.duration)?;
        if !selected.contains(&m.track_id)
            && (g.managed(a, b)? != [(a, b, 0)] || !g.managed_donor(a, b)?.is_empty())
        {
            return Err(
                "scene insert crosses an unselected managed reel; explicitly select its owner"
                    .into(),
            );
        }
    }
    let managed = multicam_extract::transform_with_copies(
        p,
        &mut candidate,
        k,
        &selected,
        &allowed,
        |a, b| g.managed(a, b),
        |a, b| g.managed_donor(a, b),
    )?;
    let copied_reels = managed
        .rows
        .iter()
        .flat_map(|r| r["surviving_reels"].as_array().into_iter().flatten())
        .filter(|r| r["donor_copy"] == true)
        .count();
    if donor_count == 0 && copied_reels == 0 {
        return Err(
            "scene insert donor contains no selected material; use explicit gap workflow instead"
                .into(),
        );
    }
    used.extend(multicam_range::reserve_ids(&candidate)?);
    let markers = marker_map(p, &mut candidate, &g, r, &mut used)?;
    let reviewed = serde_json::to_vec(&candidate).map_err(|e| e.to_string())?;
    crate::sequence::reconcile(p, &mut candidate, "reviewed_scene_insert")?;
    crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
    if reviewed != serde_json::to_vec(&candidate).map_err(|e| e.to_string())? {
        return Err("scene insert would reconcile unreviewed state".into());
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
        return Err("scene insert would change unselected track state".into());
    }
    if k.admit(candidate.duration(), k.frame)? != k.delta(g.last + g.len)? {
        return Err("scene insert would not extend complete program duration exactly; include explicit endpoint material in sync scope".into());
    }
    validate(&candidate)?;
    crate::sequence::validate_snapshot(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    managed.verify_originals(p, k, &assets, &ext)?;
    Ok((
        candidate,
        json!({"original_program_frames":g.last,"new_program_frames":g.last+g.len,
        "donor_original_frames":[g.source_lo,g.source_hi],"inserted_record_frames":[g.dest,g.dest+g.len],
        "ripple_record_samples":g.delta/k.sample,"donor_record_sample_delta":g.copy_delta/k.sample,
        "ordinary_and_linked_pieces":rows,"linked_groups":groups,"managed_reels":managed.rows,"copied_managed_reels":copied_reels,
        "copied_ordinary_and_linked_clips":donor_count,"added_managed_tracks":managed.added_tracks,
        "final_ordinary_overlaps":managed.overlaps,"markers":markers,"immutable_pre_edit_donor":true}),
    ))
}
fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let mut q = a.clone();
    if apply {
        q.as_object_mut()
            .ok_or("scene insert requires object")?
            .remove("expected_plan_sha256");
    }
    let r: Request = serde_json::from_value(q).map_err(|e| format!("invalid scene insert: {e}"))?;
    let p = &s.project;
    let k = Clock::from_fps(p.fps)?;
    let h = crate::sequence::plan_state::digest(p, &r, b"kimo-reviewed-live-scene-insert-v1")?;
    if apply && str_arg(a, "expected_plan_sha256")? != h {
        return Err("stale reviewed scene insert plan; preview again".into());
    }
    match build(p, k, &r) {
        Ok((candidate, changes)) => {
            if apply {
                s.project = candidate;
                s.cache = crate::render::Cache::new();
                s.fcache.clear();
                s.audio_decode_cache.clear();
            }
            Ok(
                json!({"admissible":true,"plan_sha256":h,"changes":changes,"applied":apply,"no_history":!apply}),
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
            ("source_in_frame", json!({"type":"integer","minimum":0})),
            (
                "source_out_frame",
                json!({"type":"integer","minimum":1,"description":"exclusive donor end in immutable original program"}),
            ),
            (
                "destination_record_frame",
                json!({"type":"integer","minimum":0,"description":"absolute record insertion frame in original program"}),
            ),
            (
                "sync_track_ids",
                json!({"type":"array","minItems":1,"maxItems":64,"uniqueItems":true,"items":{"type":"string"},"description":"explicit complete donor and destination sync track scope"}),
            ),
            (
                "marker_mode",
                json!({"type":"string","enum":["preserve","ripple_copy"],"description":"leave markers fixed or ripple surviving originals and copy contained donor markers"}),
            ),
            (
                "managed_multicam_overlap_track_ids",
                json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string"},"description":"exact union of ordinary tracks overlapping affected original and copied live reels in final layout"}),
            ),
        ]
    };
    let names = [
        "source_in_frame",
        "source_out_frame",
        "destination_record_frame",
        "sync_track_ids",
        "marker_mode",
        "managed_multicam_overlap_track_ids",
    ];
    let mut commit = fields();
    commit.push((
        "expected_plan_sha256",
        s("exact reviewed scene insert digest"),
    ));
    vec![
        Command {
            name: "plan_live_scene_insert",
            description: "Plan a reviewed whole-scene ripple copy from the unchanged pre-edit timeline, preserving editable native multicam and linked recorder ownership.",
            mutates: false,
            schema: obj(fields(), &names),
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_live_scene_insert",
            description: "Apply a reviewed immutable donor scene ripple insertion atomically. Assign distinct copied owners and preserve exact original source frame and sample windows.",
            mutates: true,
            schema: obj(
                commit,
                &[
                    "source_in_frame",
                    "source_out_frame",
                    "destination_record_frame",
                    "sync_track_ids",
                    "marker_mode",
                    "managed_multicam_overlap_track_ids",
                    "expected_plan_sha256",
                ],
            ),
            run: |s, a| run(s, a, true),
        },
    ]
}
