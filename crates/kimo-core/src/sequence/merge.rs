//! Conservative three-way source revision merge. Logical DAG correspondence
//! uses stable authored linked layer sites, not freshly materialized IDs.
use crate::model::{Clip, Project, Source, Track};
use crate::sequence::{
    self,
    controls::Definitions,
    revisions::{self, SavedRevision},
    Bin, Sequence, MAX_NODES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    sync::Arc,
};

const MAX_PAYLOAD: usize = 16 << 20;
const MAX_AGGREGATE: usize = 64 << 20;
const MAX_CONFLICTS: usize = 128;
const MAX_MERGE_DEPTH: usize = 64;
const MAX_OVERLAP_CHECKS: usize = 1_000_000;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Conflict {
    pub path: String,
    pub reason: String,
    pub base: Value,
    pub current: Value,
    pub incoming: Value,
}
#[derive(Default)]
struct Conflicts {
    rows: Vec<Conflict>,
    total: usize,
}
fn brief(v: Option<&Value>) -> Value {
    match v {
        None => json!({"absent":true}),
        Some(Value::String(s)) if s.len() > 160 => {
            json!({"prefix":s.chars().take(160).collect::<String>(),"bytes":s.len()})
        }
        Some(Value::Array(a)) => json!({"array_items":a.len()}),
        Some(Value::Object(o)) => json!({"object_fields":o.len()}),
        Some(v) => v.clone(),
    }
}
impl Conflicts {
    fn add(
        &mut self,
        path: &str,
        reason: &str,
        b: Option<&Value>,
        o: Option<&Value>,
        t: Option<&Value>,
    ) {
        self.total = self.total.saturating_add(1);
        if self.rows.len() < MAX_CONFLICTS {
            self.rows.push(Conflict {
                path: path.into(),
                reason: reason.into(),
                base: brief(b),
                current: brief(o),
                incoming: brief(t),
            })
        }
    }
    fn simple(&mut self, path: &str, reason: &str) {
        self.add(path, reason, None, None, None)
    }
}
fn part(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}
type Sites = BTreeMap<Vec<String>, String>;
fn linked_sites(
    ts: &[Track],
    prefix: &mut Vec<String>,
    out: &mut Sites,
    budget: &mut usize,
) -> Result<(), String> {
    for c in ts.iter().flat_map(|t| &t.clips) {
        sequence::charge(1, budget)?;
        match &c.source {
            Source::Precomp {
                sequence_id: Some(id),
                ..
            } => {
                prefix.push(c.id.clone());
                if out.insert(prefix.clone(), id.clone()).is_some() {
                    return Err("ambiguous linked layer site".into());
                }
                prefix.pop();
            }
            Source::Precomp {
                sequence_id: None,
                tracks,
                ..
            } => {
                prefix.push(c.id.clone());
                linked_sites(tracks, prefix, out, budget)?;
                prefix.pop();
            }
            _ => {}
        }
    }
    Ok(())
}
/// Map each base logical source to one corresponding branch source, including
/// old descendants forked by version restore (their local track/layer IDs are
/// preserved). New/removed/ambiguous linked sites are outside this profile.
fn alignment(base: &Bin, other: &Bin, root: &str) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    let mut reverse = BTreeMap::new();
    let mut todo = vec![(root.to_owned(), root.to_owned())];
    let mut budget = MAX_NODES * 2;
    while let Some((a, b)) = todo.pop() {
        if let Some(old) = map.get(&a) {
            if old != &b {
                return Err(format!(
                    "logical source '{a}' maps to multiple branch sources"
                ));
            }
            continue;
        }
        if reverse.contains_key(&b) {
            return Err(format!(
                "branch source '{b}' collapses distinct base identities"
            ));
        }
        let x = base.get(&a).ok_or("base dependency missing")?;
        let y = other.get(&b).ok_or("branch dependency missing")?;
        if (x.width, x.height, x.fps) != (y.width, y.height, y.fps) {
            return Err(format!("source '{a}' authored canvas/cadence differs from branch '{b}'; conform explicitly before merging"));
        }
        if a != b {
            let xt: BTreeSet<_> = x.tracks.iter().map(|t| &t.id).collect();
            let yt: BTreeSet<_> = y.tracks.iter().map(|t| &t.id).collect();
            if xt != yt {
                return Err(format!("source '{a}' → '{b}' lacks stable historical track correspondence; conform explicitly first"));
            }
        }
        let (mut sx, mut sy) = (BTreeMap::new(), BTreeMap::new());
        linked_sites(&x.tracks, &mut vec![], &mut sx, &mut budget)?;
        linked_sites(&y.tracks, &mut vec![], &mut sy, &mut budget)?;
        if sx.keys().ne(sy.keys()) {
            return Err(format!("linked reference topology changed in source '{a}'; conform explicitly before merging"));
        }
        map.insert(a.clone(), b.clone());
        reverse.insert(b, a);
        for (site, id) in sx {
            todo.push((id, sy[&site].clone()));
        }
    }
    if map.len() != base.len() || reverse.len() != other.len() {
        return Err("branch source closure differs from the explicit base".into());
    }
    Ok(map)
}
#[derive(Serialize, Deserialize)]
struct Payload {
    name: String,
    tracks: Vec<Track>,
    controls: Definitions,
}
struct Limited {
    bytes: Vec<u8>,
    cap: usize,
}
impl Write for Limited {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.bytes.len().saturating_add(b.len()) > self.cap {
            return Err(io::Error::other(
                "source merge encoded payload exceeds bounded budget",
            ));
        }
        if self.bytes.len() / (1 << 20) != (self.bytes.len() + b.len()) / (1 << 20) {
            crate::guard::check()
        }
        self.bytes.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn payload(
    q: &Sequence,
    reverse: &BTreeMap<String, String>,
    budget: &mut usize,
) -> Result<(Value, Vec<Track>), String> {
    let tracks = revisions::remap_refs(&q.tracks, reverse)?;
    let p = Payload {
        name: q.name.clone(),
        tracks: tracks.clone(),
        controls: q.controls.clone(),
    };
    let mut w = Limited {
        bytes: vec![],
        cap: MAX_PAYLOAD.min(*budget),
    };
    serde_json::to_writer(&mut w, &p).map_err(|e| e.to_string())?;
    *budget = budget
        .checked_sub(w.bytes.len())
        .ok_or("source merge aggregate byte budget exhausted")?;
    let v = serde_json::from_slice(&w.bytes).map_err(|e| e.to_string())?;
    Ok((v, tracks))
}
fn keyed(a: &[Value]) -> Option<(Vec<String>, BTreeMap<String, &Value>)> {
    let mut order = vec![];
    let mut out = BTreeMap::new();
    for v in a {
        let id = v.get("id")?.as_str()?.to_owned();
        if out.insert(id.clone(), v).is_some() {
            return None;
        }
        order.push(id);
    }
    Some((order, out))
}
fn media(o: &Map<String, Value>) -> Option<&Value> {
    let s = o.get("source")?;
    (s.get("type").and_then(Value::as_str) == Some("media"))
        .then(|| s.get("asset"))
        .flatten()
}
fn timing_changed(base: &Map<String, Value>, other: &Map<String, Value>) -> bool {
    [
        "start",
        "duration",
        "in_point",
        "speed",
        "speed_curve",
        "analytic_speed_curve",
        "time_remap",
        "speed_blend",
        "time_mode",
        "posterize_fps",
        "corners",
    ]
    .iter()
    .any(|k| base.get(*k) != other.get(*k))
        || ["lead", "tail"].iter().any(|k| {
            base.get("audio").and_then(|v| v.get(*k)) != other.get("audio").and_then(|v| v.get(*k))
        })
        || ["fit", "input_transfer", "input_gamut"].iter().any(|k| {
            base.get("props").and_then(|v| v.get(*k)) != other.get("props").and_then(|v| v.get(*k))
        })
}
fn merge_value(
    c: &mut Conflicts,
    path: &str,
    b: Option<&Value>,
    o: Option<&Value>,
    t: Option<&Value>,
    depth: usize,
) -> Option<Value> {
    crate::guard::check();
    if o == t {
        return o.cloned();
    }
    if o == b {
        return t.cloned();
    }
    if t == b {
        return o.cloned();
    }
    if depth > MAX_MERGE_DEPTH {
        c.add(path, "merge structure exceeds depth budget", b, o, t);
        return o.cloned();
    }
    let (Some(bv), Some(ov), Some(tv)) = (b, o, t) else {
        c.add(
            path,
            "same stable item independently added, removed or edited",
            b,
            o,
            t,
        );
        return o.cloned();
    };
    match (bv, ov, tv) {
        (Value::Object(bm), Value::Object(om), Value::Object(tm)) => {
            // A Prop's base, keyed curve and expression are one coupled
            // evaluation contract. An authored base can become invisible
            // when another branch introduces keys or an expression.
            if bm.contains_key("base") && bm.contains_key("keys") && bm.contains_key("expr") {
                let mixed = ["keys", "expr"]
                    .iter()
                    .any(|k| om.get(*k) != bm.get(*k) || tm.get(*k) != bm.get(*k));
                if mixed {
                    c.add(
                        path,
                        "both branches changed a coupled animation property (base/keys/expression)",
                        b,
                        o,
                        t,
                    );
                    return Some(ov.clone());
                }
            }

            // An effect/source variant replacement cannot absorb independent
            // edits to the previous variant; likewise source-time edits cannot
            // be automatically transplanted to newly replaced media.
            for tag in ["type", "kind"] {
                if bm.contains_key(tag)
                    && om.get(tag) != tm.get(tag)
                    && (bm.get(tag) != om.get(tag) || bm.get(tag) != tm.get(tag))
                {
                    c.add(
                        &part(path, tag),
                        "structural variant replacement conflicts with another edit",
                        bm.get(tag),
                        om.get(tag),
                        tm.get(tag),
                    );
                    return Some(ov.clone());
                }
            }
            if bm.contains_key("source") && bm.contains_key("in_point") {
                // Do not compose a newly authored clock/rate/remap from one
                // version with another version's trim of the former clock.
                let retime_changed = |x: &Map<String, Value>| {
                    [
                        "speed",
                        "speed_curve",
                        "analytic_speed_curve",
                        "time_remap",
                        "speed_blend",
                        "time_mode",
                        "posterize_fps",
                    ]
                    .iter()
                    .any(|k| x.get(*k) != bm.get(*k))
                };
                let trim_changed = |x: &Map<String, Value>| {
                    ["in_point", "duration"]
                        .iter()
                        .any(|k| x.get(*k) != bm.get(*k))
                        || ["lead", "tail"].iter().any(|k| {
                            x.get("audio").and_then(|v| v.get(*k))
                                != bm.get("audio").and_then(|v| v.get(*k))
                        })
                };
                if (retime_changed(om) && trim_changed(tm))
                    || (retime_changed(tm) && trim_changed(om))
                {
                    c.add(
                        path,
                        "source clock retime conflicts with independent trim or split edit",
                        b,
                        o,
                        t,
                    );
                    return Some(ov.clone());
                }
                let (base, ours, theirs) = (media(bm), media(om), media(tm));
                if ours != theirs
                    && ((ours != base && timing_changed(bm, tm))
                        || (theirs != base && timing_changed(bm, om)))
                {
                    c.add(
                        path,
                        "media replacement conflicts with independent source-time/framing edits",
                        b,
                        o,
                        t,
                    );
                    return Some(ov.clone());
                }
            }
            let keys: BTreeSet<_> = bm.keys().chain(om.keys()).chain(tm.keys()).collect();
            let mut out = Map::new();
            for k in keys {
                if let Some(v) = merge_value(
                    c,
                    &part(path, k),
                    bm.get(k),
                    om.get(k),
                    tm.get(k),
                    depth + 1,
                ) {
                    out.insert(k.clone(), v);
                }
            }
            Some(Value::Object(out))
        }
        (Value::Array(ba), Value::Array(oa), Value::Array(ta)) => {
            if let (Some((bo, bm)), Some((oo, om)), Some((to, tm))) =
                (keyed(ba), keyed(oa), keyed(ta))
            {
                let order = if oo == to {
                    oo
                } else if oo == bo {
                    to
                } else if to == bo {
                    oo
                } else {
                    c.add(&part(path,"@order"),"both variants changed the same ordered stable-ID collection; choose its order explicitly",b,o,t);
                    oo
                };
                let keys: BTreeSet<_> = bm.keys().chain(om.keys()).chain(tm.keys()).collect();
                let mut result = BTreeMap::new();
                for k in keys {
                    if let Some(v) = merge_value(
                        c,
                        &part(path, &format!("@{k}")),
                        bm.get(k).copied(),
                        om.get(k).copied(),
                        tm.get(k).copied(),
                        depth + 1,
                    ) {
                        result.insert(k.clone(), v);
                    }
                }
                Some(Value::Array(
                    order.iter().filter_map(|id| result.remove(id)).collect(),
                ))
            } else {
                c.add(
                    path,
                    "both variants changed the same unkeyed value/curve/list",
                    b,
                    o,
                    t,
                );
                Some(ov.clone())
            }
        }
        _ => {
            c.add(
                path,
                "both variants changed the same authored value",
                b,
                o,
                t,
            );
            Some(ov.clone())
        }
    }
}
fn overlap(a: (f64, f64), b: (f64, f64), epsilon: f64) -> bool {
    a.0 < b.1 - epsilon && b.0 < a.1 - epsilon
}
fn potential_audio(p: &Project, c: &Clip) -> bool {
    if c.audio.mute
        || c.duration <= 0.
        || (c.time_remap.is_none() && matches!(c.time_mode, crate::model::TimeMode::Freeze { .. }))
    {
        return false;
    }
    match &c.source {
        Source::Media { asset } => p.assets.get(asset).is_some_and(|a| {
            !crate::render::is_still_path(&a.path) && !a.path.ends_with(".kimopx")
        }),
        // A reusable source can contain audio even when its local picture
        // layer is transparent. Treat its effective window conservatively.
        Source::Precomp { .. } => true,
        _ => false,
    }
}
/// Canonical media and precomp audio is rendered at depth > 0, using the
/// exact half-open integer 48 kHz placement in audio::nested. Continuous
/// seconds with a picture epsilon can miss a single doubled sample where
/// two independently displaced edges straddle a sample by tiny fractions.
fn audio_span(p: &Project, c: &Clip) -> Result<Option<(f64, f64)>, String> {
    if !potential_audio(p, c) {
        return Ok(None);
    }
    let (v, _) = crate::audio::audio_view(c);
    let sr = crate::audio::SR as f64;
    let snap = crate::audio::nested::snap;
    let start = snap(v.start * sr);
    let first = start.ceil();
    let last = snap(start + v.duration * sr).ceil();
    if !first.is_finite()
        || !last.is_finite()
        || first < 0.
        || last < first
        || last >= 9007199254740992.
        || last >= usize::MAX as f64 / 16.
    {
        return Err(format!(
            "merged audio '{}' is outside the exact addressable sample range",
            c.id
        ));
    }
    Ok((first < last).then_some((first, last)))
}
fn intervals<'a>(
    p: &Project,
    t: Option<&'a Track>,
    audio: bool,
) -> Result<BTreeMap<&'a str, (f64, f64)>, String> {
    let mut out = BTreeMap::new();
    for c in t.into_iter().flat_map(|t| &t.clips) {
        let span = if audio {
            audio_span(p, c)?
        } else {
            Some((c.start, c.start + c.duration))
        };
        if let Some(v) = span {
            out.insert(c.id.as_str(), v);
        }
    }
    Ok(out)
}
fn prior_overlap(m: &BTreeMap<&str, (f64, f64)>, a: &str, b: &str, epsilon: f64) -> bool {
    m.get(a)
        .zip(m.get(b))
        .is_some_and(|(a, b)| overlap(*a, *b, epsilon))
}
fn child_scope<'a>(ts: &'a [Track], id: &str) -> &'a [Track] {
    ts.iter()
        .flat_map(|t| &t.clips)
        .find_map(|c| {
            if c.id == id {
                match &c.source {
                    Source::Precomp {
                        sequence_id: None,
                        tracks,
                        ..
                    } => Some(tracks.as_slice()),
                    _ => None,
                }
            } else {
                None
            }
        })
        .unwrap_or(&[])
}
fn overlap_conflicts(
    p: &Project,
    c: &mut Conflicts,
    path: &str,
    merged: &[Track],
    ours: &[Track],
    theirs: &[Track],
    budget: &mut usize,
) -> Result<(), String> {
    for t in merged {
        for audio in [false, true] {
            let epsilon = if audio { 0. } else { 1e-9 };
            let o = intervals(p, ours.iter().find(|x| x.id == t.id), audio)?;
            let i = intervals(p, theirs.iter().find(|x| x.id == t.id), audio)?;
            let mut order = intervals(p, Some(t), audio)?
                .into_iter()
                .collect::<Vec<_>>();
            order.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0).then(a.0.cmp(b.0)));
            let mut active: Vec<(&str, (f64, f64))> = vec![];
            for (id, span) in order {
                active.retain(|(_, old)| old.1 > span.0 + epsilon);
                let previous = *budget;
                *budget = budget
                    .checked_sub(active.len())
                    .ok_or("same-track overlap merge comparison exceeds bounded pair budget")?;
                if previous / 8192 != *budget / 8192 {
                    crate::guard::check();
                }
                for (other, old) in &active {
                    if overlap(span, *old, epsilon)
                        && !prior_overlap(&o, id, other, epsilon)
                        && !prior_overlap(&i, id, other, epsilon)
                    {
                        let kind = if audio {
                            "potential same-track audible overlap"
                        } else {
                            "same-track overlap"
                        };
                        c.simple(&part(path,&t.id),&format!("merged placement introduces {kind} between '{other}' and '{id}' absent in both variants"));
                    }
                }
                active.push((id, span));
            }
        }
        for cl in &t.clips {
            if let Source::Precomp {
                sequence_id: None,
                tracks,
                ..
            } = &cl.source
            {
                overlap_conflicts(
                    p,
                    c,
                    &part(path, &cl.id),
                    tracks,
                    child_scope(ours, &cl.id),
                    child_scope(theirs, &cl.id),
                    budget,
                )?;
            }
        }
    }
    Ok(())
}
fn bounds_check(p: &Project, bin: &Bin, ts: &[Track]) -> Result<(), String> {
    for c in ts.iter().flat_map(|t| &t.clips) {
        if potential_audio(p, c) {
            let (_, lead) = crate::audio::audio_view(c);
            if c.duration + lead + c.audio.tail <= 0. {
                return Err(format!(
                    "merged split edits would erase the audio interval of '{}'",
                    c.id
                ));
            }
        }
        match &c.source {
            Source::Precomp {
                sequence_id: Some(id),
                ..
            } => {
                let source = bin.get(id).ok_or("merged linked child missing")?;
                let end = sequence::source_duration(&source.tracks);
                let clock = crate::nested_clock::ForwardClock::from_clip(c)?;
                let (audio, _) = crate::audio::audio_view(c);
                if clock.source_at(c.duration) > end + 1e-9
                    || audio.in_point + audio.duration * audio.speed > end + 1e-9
                {
                    return Err(format!(
                        "merged link '{}' exceeds source picture/audio bounds",
                        c.id
                    ));
                }
            }
            Source::Precomp {
                sequence_id: None,
                tracks,
                ..
            } => bounds_check(p, bin, tracks)?,
            Source::Media { asset } => {
                let a = p.assets.get(asset).ok_or("merged media asset missing")?;
                // Dated ordinary source windows have a known bound. Stills
                // and authored nonlinear clocks retain their prior engine
                // semantics; they are not inferred by the merger.
                if a.duration > 0.
                    && !crate::render::is_still_path(&a.path)
                    && !a.path.ends_with(".kimopx")
                    && !c.retimed()
                    && matches!(c.time_mode, crate::model::TimeMode::Normal)
                    && c.speed > 0.
                {
                    let (audio, _) = crate::audio::audio_view(c);
                    if c.in_point + c.duration * c.speed > a.duration + 1e-7
                        || audio.in_point + audio.duration * audio.speed > a.duration + 1e-7
                    {
                        return Err(format!(
                            "merged media clip '{}' exceeds its known original duration",
                            c.id
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}
pub(crate) struct Analysis {
    pub conflicts: Vec<Conflict>,
    pub total_conflicts: usize,
    pub changed_sources: Vec<String>,
    pub snapshot: Option<SavedRevision>,
}
fn result(c: Conflicts, changed: Vec<String>, snapshot: Option<SavedRevision>) -> Analysis {
    Analysis {
        conflicts: c.rows,
        total_conflicts: c.total,
        changed_sources: changed,
        snapshot,
    }
}
pub(crate) fn analyze(
    p: &Project,
    root: &str,
    base: &SavedRevision,
    incoming: &SavedRevision,
) -> Result<Analysis, String> {
    let ours = revisions::capture(p, root)?;
    let mut conflicts = Conflicts::default();
    let om = match alignment(&base.sources, &ours.sources, root) {
        Ok(v) => v,
        Err(e) => {
            conflicts.simple("/current/linked_source_topology", &e);
            return Ok(result(conflicts, vec![], None));
        }
    };
    let tm = match alignment(&base.sources, &incoming.sources, root) {
        Ok(v) => v,
        Err(e) => {
            conflicts.simple("/incoming/linked_source_topology", &e);
            return Ok(result(conflicts, vec![], None));
        }
    };
    let br: BTreeMap<_, _> = base
        .sources
        .keys()
        .map(|id| (id.clone(), id.clone()))
        .collect();
    let or: BTreeMap<_, _> = om.iter().map(|(a, b)| (b.clone(), a.clone())).collect();
    let tr: BTreeMap<_, _> = tm.iter().map(|(a, b)| (b.clone(), a.clone())).collect();
    let mut budget = MAX_AGGREGATE;
    let mut pairs = MAX_OVERLAP_CHECKS;
    let mut merged = BTreeMap::new();
    let mut changed = vec![];
    for (id, b) in &base.sources {
        crate::guard::check();
        let path = part("/sources", id);
        let o = &ours.sources[&om[id]];
        let t = &incoming.sources[&tm[id]];
        let (bv, _) = payload(b, &br, &mut budget)?;
        let (ov, ot) = payload(o, &or, &mut budget)?;
        let (tv, tt) = payload(t, &tr, &mut budget)?;
        let before_conflicts = conflicts.total;
        let Some(value) = merge_value(&mut conflicts, &path, Some(&bv), Some(&ov), Some(&tv), 0)
        else {
            return Err("merged source payload missing".into());
        };
        if conflicts.total != before_conflicts {
            continue;
        }
        let dirty = value != ov;
        let assembled: Payload = match serde_json::from_value(value) {
            Ok(v) => v,
            Err(e) => {
                conflicts.simple(
                    &path,
                    &format!("combined authored fields violate source schema: {e}"),
                );
                continue;
            }
        };
        overlap_conflicts(
            p,
            &mut conflicts,
            &path,
            &assembled.tracks,
            &ot,
            &tt,
            &mut pairs,
        )?;
        if dirty {
            changed.push(id.clone());
        }
        merged.insert(
            id.clone(),
            Arc::new(Sequence {
                name: assembled.name,
                revision: o.revision,
                width: o.width,
                height: o.height,
                fps: o.fps,
                tracks: assembled.tracks,
                controls: assembled.controls,
            }),
        );
    }
    if conflicts.total != 0 {
        return Ok(result(conflicts, changed, None));
    }
    if let Err(e) = sequence::validate_definitions(p, &merged) {
        conflicts.simple("/candidate", &e);
        return Ok(result(conflicts, changed, None));
    }
    for (id, q) in &merged {
        if let Err(e) = bounds_check(p, &merged, &q.tracks) {
            conflicts.simple(&part("/sources", id), &e)
        }
    }
    if conflicts.total != 0 {
        return Ok(result(conflicts, changed, None));
    }
    Ok(result(
        conflicts,
        changed,
        Some(SavedRevision { sources: merged }),
    ))
}
