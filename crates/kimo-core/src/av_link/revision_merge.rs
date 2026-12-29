//! Reviewed three-way root editorial merge. A linked group and every member
//! across all branches form one edit unit; a managed multicam recipe and its
//! generated track likewise form a unit. Never sort tracks by record time,
//! synthesize missing clocks, or merge unreviewed project-wide state.
use super::*;
use crate::{
    editorial::Multicam,
    model::{Marker, Track},
    sequence,
};
use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

#[path = "revision_merge/sealed_sources.rs"]
pub(super) mod sealed_sources;

const MAX_FILE: usize = 16 << 20;
const MAX_NODES: usize = 32768;
const MAX_PAIRS: usize = 2_000_000;
const MAX_ORIGINALS: usize = 64;

// A strict reviewed revision is not an unbounded generic file import. Bind
// the exact bytes of a regular saved project (and reject duplicate JSON keys).
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{self, MapAccess, SeqAccess, Visitor};
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("unambiguous JSON value")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Unique, E> {
                serde_json::Number::from_f64(v)
                    .map(|v| Unique(Value::Number(v)))
                    .ok_or_else(|| E::custom("nonfinite project number"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(json!(v)))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Unique, E> {
                Ok(Unique(Value::String(v)))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_none<E: de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut v = Vec::new();
                while let Some(Unique(e)) = a.next_element()? {
                    if v.len() >= MAX_NODES {
                        return Err(de::Error::custom("revision JSON array exceeds item bound"));
                    }
                    v.push(e);
                }
                Ok(Unique(Value::Array(v)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut m = serde_json::Map::new();
                while let Some(k) = a.next_key::<String>()? {
                    if m.len() >= MAX_NODES || m.contains_key(&k) {
                        return Err(de::Error::custom(
                            "duplicate or oversized revision JSON object",
                        ));
                    }
                    m.insert(k, a.next_value::<Unique>()?.0);
                }
                Ok(Unique(Value::Object(m)))
            }
        }
        d.deserialize_any(V)
    }
}
fn regular(m: &fs::Metadata) -> bool {
    if !m.file_type().is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}
fn read_file(path: &Path) -> Result<(Vec<u8>, String), String> {
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("kimo") || e.eq_ignore_ascii_case("json"))
    {
        return Err(
            "verified merge revision file must be explicit absolute local .kimo/.json".into(),
        );
    }
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !regular(&meta) || meta.len() == 0 || meta.len() > MAX_FILE as u64 {
        return Err("verified merge requires bounded regular revision file".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let mut f = options.open(path).map_err(|e| e.to_string())?;
    let before = f.metadata().map_err(|e| e.to_string())?;
    if !regular(&before)
        || before.len() != meta.len()
        || before.modified().ok() != meta.modified().ok()
    {
        return Err("reviewed revision changed while opening".into());
    }
    let need = usize::try_from(before.len()).map_err(|_| "revision length overflow")?;
    crate::resource_limits::reserve(
        need.checked_mul(8)
            .ok_or("revision parse reserve overflow")?,
    )?;
    let mut bytes = Vec::with_capacity(need);
    let mut block = vec![0u8; 64 << 10];
    loop {
        crate::guard::check();
        let n = f.read(&mut block).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if bytes.len().checked_add(n).is_none_or(|v| v > MAX_FILE) {
            return Err("revision grew beyond bounded file size".into());
        }
        bytes.extend_from_slice(&block[..n]);
    }
    let after = f.metadata().map_err(|e| e.to_string())?;
    if bytes.len() != need
        || !regular(&after)
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
    {
        return Err("reviewed revision changed during read".into());
    }
    let sha = crate::deps::sha256_hex(&bytes);
    Ok((bytes, sha))
}
struct Reviewed {
    p: Project,
    sha: String,
    file: Option<PathBuf>,
}
fn read_revision(s: &Session, spec: &str) -> Result<Reviewed, String> {
    if let Some(path) = spec.strip_prefix("file:") {
        let path = PathBuf::from(path);
        let (bytes, sha) = read_file(&path)?;
        let Unique(mut raw) = serde_json::from_slice::<Unique>(&bytes)
            .map_err(|e| format!("invalid reviewed revision JSON: {e}"))?;
        let ver = raw
            .get("kimo")
            .and_then(|v| v.get("schema_version"))
            .and_then(Value::as_u64)
            .unwrap_or(1);
        if ver == 0 || ver > crate::buildinfo::SCHEMA_VERSION as u64 {
            return Err("unsupported reviewed revision project schema".into());
        }
        // Strictly accept the actual native project object, not a silently
        // normalized subset of a foreign document or unknown metadata.
        raw.as_object_mut()
            .ok_or("reviewed revision must be a project object")?
            .remove("kimo");
        let mut p: Project = serde_json::from_value(raw.clone())
            .map_err(|e| format!("invalid reviewed revision project: {e}"))?;
        if serde_json::to_value(&p).map_err(|e| e.to_string())? != raw {
            return Err("reviewed revision is not an exact native project snapshot; unsupported or noncanonical project metadata must be conformed first".into());
        }
        p.base_dir = Some(
            path.parent()
                .ok_or("revision parent missing")?
                .canonicalize()
                .map_err(|e| e.to_string())?,
        );
        crate::buildinfo::validate_project_schema(&p, ver as u32)?;
        Ok(Reviewed {
            p,
            sha,
            file: Some(path),
        })
    } else {
        if !spec.starts_with("checkpoint:") && !spec.starts_with("undo:") {
            return Err("verified merge requires explicit reviewed base and incoming file/checkpoint/undo snapshots".into());
        }
        let p = crate::ext::project_diff::resolve_rev(s, spec)?;
        let sha = sequence::plan_state::digest(&p, &(), b"kimo-reviewed-editorial-snapshot-v1")?;
        Ok(Reviewed { p, sha, file: None })
    }
}
fn assert_still_reviewed(s: &Reviewed) -> Result<(), String> {
    if let Some(path) = &s.file {
        if read_file(path)?.1 != s.sha {
            return Err("reviewed revision file changed before publication".into());
        }
    }
    Ok(())
}
fn bytes<T: Serialize>(v: &T) -> Result<Vec<u8>, String> {
    serde_json::to_vec(v).map_err(|e| e.to_string())
}
fn fixed_digest(p: &Project) -> Result<String, String> {
    let mut fixed = p.clone();
    fixed.tracks.clear();
    fixed.markers.clear();
    fixed.editorial.av_links.clear();
    fixed.editorial.multicams.clear();
    // Ignore runtime allocation/history path, not any authored asset/dep,
    // canonical source, color, mix, tracker, caption or project setting.
    fixed.next_id = 0;
    fixed.base_dir = None;
    sequence::plan_state::digest(&fixed, &(), b"kimo-project-editorial-fixed-scope-v1")
}
fn same<T: Serialize>(a: &T, b: &T) -> Result<bool, String> {
    Ok(bytes(a)? == bytes(b)?)
}

#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
enum Node {
    Clip(String),
    Group(String),
    Multicam(String),
}
type Graph = BTreeMap<Node, BTreeSet<Node>>;
type ClipMap = BTreeMap<String, (String, Arc<Clip>)>;
fn clip_map(p: &Project) -> Result<ClipMap, String> {
    let mut out = BTreeMap::new();
    let mut ts = BTreeSet::new();
    for t in &p.tracks {
        if t.id.is_empty() || !ts.insert(t.id.as_str()) {
            return Err("ambiguous root track identity in revision".into());
        }
        for c in &t.clips {
            crate::guard::check();
            if c.id.is_empty()
                || out
                    .insert(c.id.clone(), (t.id.clone(), c.clone()))
                    .is_some()
            {
                return Err("ambiguous root clip identity in revision".into());
            }
        }
    }
    Ok(out)
}
fn edge(g: &mut Graph, a: Node, b: Node) {
    g.entry(a.clone()).or_default().insert(b.clone());
    g.entry(b).or_default().insert(a);
}
fn components(ps: [&Project; 3], maps: [&ClipMap; 3]) -> Result<Vec<BTreeSet<Node>>, String> {
    let mut graph = Graph::new();
    for (p, clips) in ps.into_iter().zip(maps) {
        for id in clips.keys() {
            graph.entry(Node::Clip(id.clone())).or_default();
        }
        for (gid, g) in &p.editorial.av_links {
            for m in &g.members {
                edge(
                    &mut graph,
                    Node::Group(gid.clone()),
                    Node::Clip(m.clip_id.clone()),
                );
            }
        }
        for (id, g) in &p.editorial.multicams {
            let t = p
                .tracks
                .iter()
                .find(|t| t.id == g.track_id)
                .ok_or("managed multicam lacks track")?;
            for c in &t.clips {
                edge(
                    &mut graph,
                    Node::Multicam(id.clone()),
                    Node::Clip(c.id.clone()),
                );
            }
        }
        if graph.len() > MAX_NODES {
            return Err("editorial merge unit identity count exceeds bound".into());
        }
    }
    let mut seen = BTreeSet::new();
    let mut result = vec![];
    for n in graph.keys() {
        if seen.contains(n) {
            continue;
        }
        let mut todo = VecDeque::from([n.clone()]);
        let mut set = BTreeSet::new();
        while let Some(n) = todo.pop_front() {
            crate::guard::check();
            if !seen.insert(n.clone()) {
                continue;
            }
            set.insert(n.clone());
            todo.extend(graph[&n].iter().filter(|v| !seen.contains(*v)).cloned());
        }
        if set.iter().any(|n| matches!(n, Node::Multicam(_)))
            && set.iter().any(|n| matches!(n, Node::Group(_)))
        {
            return Err(
                "a managed multicam track cannot share linked-group ownership across revisions"
                    .into(),
            );
        }
        result.push(set);
    }
    Ok(result)
}
#[derive(Clone, Default, Serialize)]
struct Unit {
    clips: ClipMap,
    groups: Bin,
    multicams: BTreeMap<String, Multicam>,
}
fn unit(p: &Project, clips: &ClipMap, nodes: &BTreeSet<Node>) -> Unit {
    let mut out = Unit::default();
    for n in nodes {
        match n {
            Node::Clip(id) => {
                if let Some(v) = clips.get(id) {
                    out.clips.insert(id.clone(), v.clone());
                }
            }
            Node::Group(id) => {
                if let Some(v) = p.editorial.av_links.get(id) {
                    out.groups.insert(id.clone(), v.clone());
                }
            }
            Node::Multicam(id) => {
                if let Some(v) = p.editorial.multicams.get(id) {
                    out.multicams.insert(id.clone(), v.clone());
                }
            }
        }
    }
    out
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Current,
    Incoming,
    Both,
}
fn choose<T: PartialEq>(b: &T, o: &T, t: &T, label: &str) -> Result<Pick, String> {
    if o == t {
        Ok(Pick::Both)
    } else if o == b {
        Ok(Pick::Incoming)
    } else if t == b {
        Ok(Pick::Current)
    } else {
        Err(format!(
            "verified editorial merge conflict: {label} differs in both branches"
        ))
    }
}
fn append(out: &mut Unit, u: Unit) -> Result<(), String> {
    for (id, v) in u.clips {
        if out.clips.insert(id, v).is_some() {
            return Err("merged clip ID collision".into());
        }
    }
    for (id, v) in u.groups {
        if out.groups.insert(id, v).is_some() {
            return Err("merged linked group ID collision".into());
        }
    }
    for (id, v) in u.multicams {
        if out.multicams.insert(id, v).is_some() {
            return Err("merged multicam recipe ID collision".into());
        }
    }
    Ok(())
}
fn order(t: &crate::model::Track) -> Vec<String> {
    t.clips.iter().map(|c| c.id.clone()).collect()
}
fn orders<T: Clone + PartialEq>(
    b: &Vec<T>,
    o: &Vec<T>,
    t: &Vec<T>,
    label: &str,
) -> Result<Vec<T>, String> {
    Ok(match choose(b, o, t, label)? {
        Pick::Incoming => t.clone(),
        _ => o.clone(),
    })
}
fn headers(p: &Project) -> Vec<(&str, &str, bool, bool, bool)> {
    p.tracks
        .iter()
        .map(|t| (t.id.as_str(), t.name.as_str(), t.locked, t.muted, t.solo))
        .collect()
}
fn marker_map(p: &Project) -> Result<BTreeMap<String, Marker>, String> {
    let mut m = BTreeMap::new();
    for v in &p.markers {
        if v.id.is_empty() || m.insert(v.id.clone(), v.clone()).is_some() {
            return Err("ambiguous marker identity".into());
        }
    }
    Ok(m)
}
fn markers(b: &Project, o: &Project, t: &Project) -> Result<Vec<Marker>, String> {
    let bm = marker_map(b)?;
    let om = marker_map(o)?;
    let tm = marker_map(t)?;
    let mut all = BTreeMap::new();
    let ids = bm
        .keys()
        .chain(om.keys())
        .chain(tm.keys())
        .collect::<BTreeSet<_>>();
    for id in ids {
        let old = bm.get(id);
        let cur = om.get(id);
        let inc = tm.get(id);
        let pick = choose(
            &bytes(&old)?,
            &bytes(&cur)?,
            &bytes(&inc)?,
            &format!("marker '{id}'"),
        )?;
        if let Some(v) = if pick == Pick::Incoming { inc } else { cur } {
            all.insert(id.clone(), v.clone());
        }
    }
    let morder = |p: &Project| p.markers.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
    let ordered = orders(&morder(b), &morder(o), &morder(t), "authored marker order")?;
    let mut out = vec![];
    for id in ordered {
        out.push(
            all.remove(&id)
                .ok_or("merged marker order refers to an absent or duplicated identity")?,
        );
    }
    if !all.is_empty() {
        return Err("merged marker order omits a retained identity".into());
    }
    Ok(out)
}

fn ext_add(
    dst: &mut BTreeMap<source_patch::ProofKey, i64>,
    src: BTreeMap<source_patch::ProofKey, i64>,
) {
    for (key, n) in src {
        let e = dst.entry(key).or_default();
        *e = (*e).max(n);
    }
}
fn recipe_fixed(g: &Multicam) -> Result<Vec<u8>, String> {
    let mut q = g.clone();
    q.switches.clear();
    q.generated_ids.clear();
    q.generated_digest = None;
    bytes(&q)
}
fn multicam_review(
    ps: [&Project; 3],
    k: Clock,
    ext: &mut BTreeMap<source_patch::ProofKey, i64>,
    native: &mut sealed_sources::NativeExtents,
) -> Result<(), String> {
    let base = ps[0];
    for p in ps {
        if base
            .editorial
            .multicams
            .keys()
            .ne(p.editorial.multicams.keys())
        {
            return Err("verified editorial merge cannot create/remove a multicam recipe; revise its existing picture range instead".into());
        }
        for (id, g) in &p.editorial.multicams {
            if recipe_fixed(g)? != recipe_fixed(&base.editorial.multicams[id])? {
                return Err("verified editorial merge cannot change a multicam angle inventory or fixed audio recipe".into());
            }
            let proven = multicam_range::verify_committed(p, id, k)?;
            ext_add(ext, proven.packet);
            for (asset, extent) in proven.native {
                sealed_sources::add_native(native, asset, extent)?;
            }
            for (key, _) in multicam_range::audio_keys(g)? {
                let fixed_id = g
                    .generated_ids
                    .get(&key)
                    .ok_or("missing fixed multicam audio")?;
                let orig_id = base.editorial.multicams[id]
                    .generated_ids
                    .get(&key)
                    .ok_or("missing base multicam audio")?;
                if fixed_id != orig_id
                    || !same(
                        &p.find_clip(fixed_id)
                            .ok_or("missing fixed multicam strip")?,
                        &base
                            .find_clip(orig_id)
                            .ok_or("missing base multicam strip")?,
                    )?
                {
                    return Err(
                        "fixed multicam audio must be unchanged across editorial revisions".into(),
                    );
                }
            }
        }
    }
    Ok(())
}
fn static_clip(p: &Project, c: &Clip) -> Result<(), String> {
    source_patch::static_appearance(p, c)?;
    if c.speed != 1.
        || c.retimed()
        || !matches!(c.time_mode, TimeMode::Normal)
        || c.audio.reverse
        || c.audio.lead != 0.
        || c.audio.tail != 0.
        || c.transition_in.is_some()
        || c.parent.is_some()
        || !crate::model::clip_refs(c).is_empty()
        || p.editorial
            .captions
            .values()
            .any(|g| g.clips.contains(&c.id))
        || p.editorial.cue_words.contains_key(&c.id)
        || p.editorial
            .group_origins
            .iter()
            .any(|(id, g)| id == &c.id || g.before.iter().any(|(a, b)| a == &c.id || b == &c.id))
    {
        return Err(format!(
            "verified editorial merge needs source-local static unity-rate affected clip '{}'; remove live/temporal bindings first",
            c.id
        ));
    }
    Ok(())
}
fn ordinary_extent(
    p: &Project,
    c: &Clip,
    tr: &str,
    k: Clock,
    ext: &mut BTreeMap<source_patch::ProofKey, i64>,
) -> Result<(), String> {
    match &c.source {
        Source::Media { asset } => {
            let a = p
                .assets
                .get(asset)
                .ok_or("unknown original asset in merge")?;
            let picture = a.width > 0
                && a.height > 0
                && c.props.get("audio_only").is_none_or(|v| v.base < 0.5);
            let grid = if picture { k.frame } else { k.sample };
            let m = Member {
                clip_id: c.id.clone(),
                track_id: tr.to_owned(),
                asset_id: asset.clone(),
                picture,
                start: k.admit(c.start, grid)?,
                end: k.admit(c.start + c.duration, grid)?,
                source_in: k.admit(c.in_point, grid)?,
            };
            media_check(p, c, &m, k)?;
            source_patch::extend_extent(ext, &m, k)
        }
        Source::Solid { .. } | Source::Gradient { .. } | Source::Shape { .. } => {
            k.admit(c.start, k.frame)?;
            k.admit(c.start + c.duration, k.frame)?;
            Ok(())
        }
        _ => Err(format!(
            "verified editorial merge refuses affected nonlocal/procedural source '{}'; conform canonical or printed sources separately",
            c.id
        )),
    }
}
fn audit(
    p: &Project,
    affected: &BTreeSet<String>,
    k: Clock,
    ext: &mut BTreeMap<source_patch::ProofKey, i64>,
) -> Result<(), String> {
    let by = index(p)?;
    if affected.is_empty() {
        return Ok(());
    }
    if !p.hooks.is_empty() {
        return Err("verified editorial merge refuses opaque project hooks".into());
    }
    let mut members = vec![];
    for id in affected {
        let Some((track, c)) = by.get(id.as_str()) else {
            continue;
        };
        crate::guard::check();
        if track.locked {
            return Err(format!(
                "verified editorial merge affects locked track '{}'",
                track.id
            ));
        }
        if track.clips.iter().any(|c| c.transition_in.is_some()) {
            return Err("verified editorial merge affects a track with authored transitions; print/conform first".into());
        }
        static_clip(p, c)?;
        if !sound_member(p, id)
            && !is_member(p, id)
            && !p
                .editorial
                .multicams
                .values()
                .any(|g| g.track_id == track.id)
        {
            ordinary_extent(p, c, &track.id, k, ext)?;
        }
        members.push(Member {
            clip_id: id.clone(),
            track_id: track.id.clone(),
            asset_id: String::new(),
            picture: true,
            start: 0,
            end: k.frame,
            source_in: 0,
        });
    }
    for g in p.editorial.av_links.values() {
        if g.members.iter().any(|m| affected.contains(&m.clip_id)) {
            for m in &g.members {
                lock_and_check(p, &by, m, k)?;
                let (_, c) = by[m.clip_id.as_str()];
                media_check(p, c, m, k)?;
                source_patch::extend_extent(ext, m, k)?;
            }
        }
    }
    // Managed projections are verified as complete recipe/track units above,
    // so exempt their owner check only for this read-only binding audit.
    let mut scope = p.clone();
    scope.editorial.multicams.clear();
    let mut clone = scope.clone();
    range_extract::audit_member_scope(&scope, members.iter(), &mut clone)
}

type Occ = BTreeMap<String, (String, occupancy::Occupied)>;
fn occupancy(p: &Project) -> Result<Occ, String> {
    let mut out = BTreeMap::new();
    for t in &p.tracks {
        for c in &t.clips {
            out.insert(
                c.id.clone(),
                (
                    t.id.clone(),
                    occupancy::Occupied::clip(p, c, sound_member(p, &c.id), true)?,
                ),
            );
        }
    }
    Ok(out)
}
fn prev_overlap(map: &Occ, a: &str, b: &str, sound: bool) -> bool {
    map.get(a)
        .zip(map.get(b))
        .is_some_and(|((ta, x), (tb, y))| {
            ta == tb
                && if sound {
                    x.sound_overlap(*y)
                } else {
                    x.picture_overlap(*y)
                }
        })
}
fn new_overlap(ours: &Project, theirs: &Project, candidate: &Project) -> Result<(), String> {
    let o = occupancy(ours)?;
    let i = occupancy(theirs)?;
    let c = occupancy(candidate)?;
    let mut pairs = 0usize;
    for t in &candidate.tracks {
        if candidate
            .editorial
            .multicams
            .values()
            .any(|g| g.track_id == t.id)
        {
            continue;
        }
        for (j, a) in t.clips.iter().enumerate() {
            for b in t.clips.iter().take(j) {
                pairs = pairs
                    .checked_add(1)
                    .filter(|n| *n <= MAX_PAIRS)
                    .ok_or("editorial merge overlap pair budget exceeded")?;
                if pairs % 1024 == 0 {
                    crate::guard::check();
                }
                let (_, x) = c[&a.id];
                let (_, y) = c[&b.id];
                for (sound, overlap) in [(false, x.picture_overlap(y)), (true, x.sound_overlap(y))]
                {
                    if overlap
                        && !prev_overlap(&o, &a.id, &b.id, sound)
                        && !prev_overlap(&i, &a.id, &b.id, sound)
                    {
                        return Err(format!(
                            "verified editorial merge would create new same-track {} overlap between '{}' and '{}' on '{}'",
                            if sound {
                                "audible sample"
                            } else {
                                "record interval"
                            },
                            a.id,
                            b.id,
                            t.id
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}
fn used(
    ts: &[crate::model::Track],
    ids: &mut BTreeSet<String>,
    depth: usize,
) -> Result<(), String> {
    if depth > 32 {
        return Err("used original asset nesting exceeds merge bound".into());
    }
    for c in ts.iter().flat_map(|t| &t.clips) {
        crate::guard::check();
        match &c.source {
            Source::Media { asset } => {
                ids.insert(asset.clone());
            }
            Source::Precomp { tracks, .. } => used(tracks, ids, depth + 1)?,
            _ => {}
        }
    }
    Ok(())
}
fn pins(ps: [&Project; 3]) -> Result<BTreeSet<String>, String> {
    let mut ids = BTreeSet::new();
    for p in ps {
        used(&p.tracks, &mut ids, 0)?;
        for g in p.editorial.multicams.values() {
            for c in &g.angles {
                if let Source::Media { asset } = &c.source {
                    ids.insert(asset.clone());
                }
            }
        }
    }
    if ids.len() > MAX_ORIGINALS {
        return Err("verified editorial merge exceeds 64 used originals; divide into separate reel projects".into());
    }
    Ok(ids)
}
fn max_counter(p: &Project, c: &ClipMap) -> Result<u64, String> {
    let mut n = p.max_id_suffix();
    // The generic suffix scanner deliberately ignores very long digit
    // strings. Guard actual generated identities with checked arithmetic.
    for id in c
        .keys()
        .map(String::as_str)
        .chain(p.editorial.av_links.keys().map(String::as_str))
        .chain(p.markers.iter().map(|m| m.id.as_str()))
    {
        for prefix in ["clip", "avlink", "marker"] {
            if let Some(x) = id.strip_prefix(prefix) {
                if !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()) {
                    n = n.max(
                        x.parse::<u64>()
                            .map_err(|_| "editorial ID suffix overflow")?,
                    );
                }
            }
        }
    }
    n.checked_add(1)
        .ok_or("editorial ID counter overflow".into())
}

fn build(
    b: &Project,
    o: &Project,
    t: &Project,
) -> Result<(Project, Value, bool, Option<sealed_sources::BoundOriginals>), String> {
    let k = Clock::from_fps(o.fps)?;
    for p in [b, o, t] {
        validate(p)?;
        sequence::validate_snapshot(p)?;
        crate::guard::check_project(p, crate::guard::limits())?;
        if Clock::from_fps(p.fps)? != k {
            return Err("verified editorial merge requires same exact frame rate".into());
        }
    }
    let fixed = fixed_digest(b)?;
    if fixed_digest(o)? != fixed || fixed_digest(t)? != fixed {
        return Err("verified editorial merge refuses differing noncovered project settings, media/pins/dependencies or canonical source revisions; conform explicitly first".into());
    }
    if headers(b) != headers(o) || headers(b) != headers(t) {
        return Err("verified editorial merge requires identical root track IDs, stacking order and track metadata".into());
    }
    let mb = clip_map(b)?;
    let mo = clip_map(o)?;
    let mt = clip_map(t)?;
    let mut ext = BTreeMap::new();
    let mut native = sealed_sources::NativeExtents::new();
    multicam_review([b, o, t], k, &mut ext, &mut native)?;
    let parts = components([b, o, t], [&mb, &mo, &mt])?;
    let mut merged = Unit::default();
    let mut affected = BTreeSet::new();
    let mut rows = vec![];
    let mut changed = false;
    for nodes in &parts {
        let bu = unit(b, &mb, nodes);
        let ou = unit(o, &mo, nodes);
        let tu = unit(t, &mt, nodes);
        let (bv, ov, tv) = (bytes(&bu)?, bytes(&ou)?, bytes(&tu)?);
        let label = serde_json::to_string(nodes).map_err(|e| e.to_string())?;
        let pick = choose(&bv, &ov, &tv, &format!("coherent unit {label}"))?;
        if ov != bv || tv != bv {
            for n in nodes {
                if let Node::Clip(id) = n {
                    affected.insert(id.clone());
                }
            }
            rows.push(json!({"unit":nodes,"selected":match pick{Pick::Incoming=>"incoming",Pick::Current=>"current",Pick::Both=>"identical_both"}}));
        }
        changed |= pick == Pick::Incoming;
        append(&mut merged, if pick == Pick::Incoming { tu } else { ou })?;
    }
    let mut candidate = o.clone();
    let mut orders_changed = vec![];
    let mut clip_counter_map = ClipMap::new();
    for ((base, current), incoming) in b.tracks.iter().zip(&o.tracks).zip(&t.tracks) {
        let (bl, ol, tl) = (order(base), order(current), order(incoming));
        let ids = orders(
            &bl,
            &ol,
            &tl,
            &format!("authored clip order on track '{}'", base.id),
        )?;
        // An insertion/removal alone doesn't change the paint order of
        // common survivors. Audit their ordering explicitly only if a
        // branch actually reordered pre-existing identities.
        for branch in [&ol, &tl] {
            let shared = bl
                .iter()
                .filter(|id| branch.contains(id))
                .cloned()
                .collect::<Vec<_>>();
            let ordered = branch
                .iter()
                .filter(|id| bl.contains(id))
                .cloned()
                .collect::<Vec<_>>();
            if shared != ordered {
                affected.extend(shared);
            }
        }
        if ids != ol {
            if current.locked {
                return Err(format!(
                    "verified editorial merge changes locked track order '{}'",
                    current.id
                ));
            }
            orders_changed.push(current.id.clone());
            changed = true;
        }
        let dst = candidate
            .tracks
            .iter_mut()
            .find(|v| v.id == base.id)
            .ok_or("missing merged track")?;
        let mut clips = vec![];
        for id in ids {
            let (track, c) = merged.clips.remove(&id).ok_or_else(|| {
                format!("merged track order refers to absent/duplicated clip '{id}'")
            })?;
            if track != base.id {
                return Err(format!(
                    "merged clip '{id}' owner conflicts with its authored track order"
                ));
            }
            clip_counter_map.insert(id, (track, c.clone()));
            clips.push(c);
        }
        dst.clips = clips;
    }
    if !merged.clips.is_empty() {
        return Err("merged track order omits a retained clip identity".into());
    }
    candidate.editorial.av_links = merged.groups;
    candidate.editorial.multicams = merged.multicams;
    candidate.markers = markers(b, o, t)?;
    changed |= !same(&candidate.markers, &o.markers)?;
    if !changed {
        return Ok((
            candidate,
            json!({"units":rows,"changed_order_tracks":orders_changed,"note":"nothing to merge"}),
            false,
            None,
        ));
    }
    // Stable IDs newly imported from the incoming branch must also be absent
    // from canonical/historical definitions and existing multicam recipes.
    let fresh = clip_counter_map
        .keys()
        .filter(|id| !mo.contains_key(*id))
        .cloned()
        .collect::<HashSet<_>>();
    if !fresh.is_empty() {
        source_patch::preflight_clip_names(o, &fresh)?;
    }
    for p in [b, o, t] {
        audit(p, &affected, k, &mut ext)?;
    }
    let originals = pins([b, o, t])?;
    let role_count = ext
        .len()
        .checked_add(native.len())
        .ok_or("native proof role count overflow")?;
    if role_count > MAX_ORIGINALS {
        return Err("verified editorial merge exceeds 64 native source-role extents".into());
    }
    let source_proof =
        sealed_sources::BoundOriginals::capture_with_native(o, &originals, &ext, &native, k)?;
    validate(&candidate)?;
    new_overlap(o, t, &candidate)?;
    sequence::reconcile(o, &mut candidate, "verified_editorial_project_merge")?;
    sequence::revisions::check_discarded_bindings(o, &candidate)?;
    let removed = mo
        .keys()
        .filter(|id| !clip_counter_map.contains_key(*id))
        .map(String::as_str)
        .collect::<HashSet<_>>();
    if candidate
        .dangling_refs()
        .iter()
        .any(|r| removed.contains(r.removed_id.as_str()))
    {
        return Err("verified editorial merge would discard an external clip binding".into());
    }
    candidate.next_id = o
        .next_id
        .max(b.next_id)
        .max(t.next_id)
        .max(max_counter(&candidate, &clip_counter_map)?);
    if candidate.next_id == u64::MAX {
        return Err("editorial merge ID counter exhausted".into());
    }
    validate(&candidate)?;
    sequence::validate_snapshot(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    // Reconciliation may update materialized linked views, but no project
    // field outside the explicitly admitted merge scope may change.
    if fixed_digest(&candidate)? != fixed {
        return Err("verified editorial merge would modify an unreviewed project field".into());
    }
    Ok((
        candidate,
        json!({"units":rows,"changed_order_tracks":orders_changed,
        "created_clip_ids":fresh.iter().collect::<BTreeSet<_>>(),"removed_clip_ids":removed.iter().collect::<BTreeSet<_>>(),
        "verified_original_asset_ids":originals,"native_source_roles":role_count,"track_stacking_order_preserved":true,
        "coherent_linked_groups":true,"verified_managed_multicam":true,
        "native_source_proof":"private_sha256_snapshot_v1","verified_original_bytes":source_proof.total_bytes}),
        true,
        Some(source_proof),
    ))
}

pub(crate) fn run(s: &mut Session, a: &Value) -> Result<Value, String> {
    let preview = a
        .get("dry_run")
        .map(|v| v.as_bool().ok_or("dry_run must be boolean"))
        .transpose()?
        .unwrap_or(false);
    if a.get("on_conflict")
        .is_some_and(|v| v.as_str() != Some("fail"))
    {
        return Err(
            "verified editorial merge refuses all conflicts; resolve the coherent unit explicitly"
                .into(),
        );
    }
    let base = str_arg(a, "base")?;
    let incoming = str_arg(a, "theirs")?;
    let b = read_revision(s, base)?;
    let t = read_revision(s, incoming)?;
    if [&b.p, &t.p, &s.project].into_iter().any(crate::ext::aaf_tools::verified_external_edit::has_project) {
        return Err("verified editorial merge cannot transfer reviewed foreign AAF admission state; use coherent portable project delivery".into());
    }
    if [&b.p, &t.p, &s.project].into_iter().any(crate::ext::verified_op1a_source::has_picture_dissolves) {
        return Err("verified editorial merge cannot transfer reviewed native picture dissolve state; clear it explicitly first".into());
    }
    if [&b.p, &t.p, &s.project]
        .into_iter()
        .any(crate::av_link::managed_recorder_crossfade_has)
    {
        return Err("verified editorial merge cannot transfer managed recorder crossfade state; clear or print the source transition explicitly".into());
    }
    let digest = sequence::plan_state::digest(
        &s.project,
        &(base, incoming, &b.sha, &t.sha),
        b"kimo-verified-editorial-project-merge-v1",
    )?;
    if !preview && str_arg(a, "expected_plan_sha256")? != digest {
        return Err("stale verified editorial merge plan; review again".into());
    }
    let mut response = json!({"ok":true,"admissible":true,"applied":false,"dry_run":preview,"no_history":true,"merge_profile":"verified_editorial",
        "plan_sha256":digest,"base_snapshot_sha256":b.sha,"incoming_snapshot_sha256":t.sha,"blocker":Value::Null,"conflicts":[]});
    match build(&b.p, &s.project, &t.p) {
        Ok((candidate, report, changed, source_proof)) => {
            assert_still_reviewed(&b)?;
            assert_still_reviewed(&t)?;
            if let Some(proof) = source_proof {
                proof.verify_live(&s.project)?;
            }
            crate::guard::check();
            response["changes"] = report;
            if !preview && changed {
                s.project = candidate;
                s.cache = crate::render::Cache::new();
                s.fcache.clear();
                s.audio_decode_cache.clear();
                response["applied"] = json!(true);
                response["no_history"] = json!(false);
            }
            Ok(response)
        }
        Err(e) if preview => {
            response["ok"] = json!(false);
            response["admissible"] = json!(false);
            response["blocker"] = json!(e);
            response["conflicts"] = json!([{"kind":"verified_editorial_conflict","reason":e}]);
            Ok(response)
        }
        Err(e) => Err(e),
    }
}
