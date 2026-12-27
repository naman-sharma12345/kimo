//! Canonical source-bin lifecycle. A transfer copies definitions, not a stale
//! materialization or one instance's project-local grade/routing. Every fork
//! owns a fresh DAG and local layer identities; original media stays on disk.
use super::kit::*;
use crate::model::{Asset, Clip, Project, Source, Track};
use crate::sequence::{self, Sequence};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn name(a: &Value, fallback: &str) -> Result<String, String> {
    let n = match a.get("name") {
        None => fallback,
        Some(v) => v.as_str().ok_or("name must be a string")?.trim(),
    };
    if n.is_empty() || n.len() > 256 {
        return Err("sequence name must be 1–256 bytes".into());
    }
    Ok(n.to_owned())
}
fn checked_revision(a: &Value, q: &Sequence) -> Result<(), String> {
    if a.get("expected_revision")
        .is_some_and(|v| v.as_u64() != Some(q.revision))
    {
        return Err(format!(
            "stale sequence revision: current is {}",
            q.revision
        ));
    }
    Ok(())
}
fn create(s: &mut Session, a: &Value) -> Result<Value, String> {
    let title = name(a, "")?;
    let n = match a.get("track_count") {
        None => 1,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=32).contains(n))
            .ok_or("track_count must be 1..32")?,
    };
    let fps = match a.get("fps") {
        None => s.project.fps,
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x > 0.)
            .ok_or("sequence fps must be finite and positive")?,
    };
    if fps != s.project.fps {
        sequence::rate::rational(s.project.fps)?;
        sequence::rate::rational(fps)?;
    }
    let p = &mut s.project;
    let id = p.gen_id("sequence");
    let tracks = (0..n)
        .map(|i| Track {
            id: p.gen_id("track"),
            name: format!("Track {}", i + 1),
            clips: vec![],
            locked: false,
            muted: false,
            solo: false,
        })
        .collect();
    let q = Sequence {
        name: title,
        revision: 1,
        width: p.width,
        height: p.height,
        fps,
        tracks,
        controls: Default::default(),
    };
    let mut result = json!({"sequence_id":id,"revision":1,"track_ids":q.tracks.iter().map(|t|&t.id).collect::<Vec<_>>()});
    if a.get("fps").is_some() {
        result["fps"] = json!(fps);
    }
    p.editorial.sequences.insert(id, Arc::new(q));
    Ok(result)
}

/// A canonical scope contains either embedded tracks or a reference, never
/// both. Visit only the authored scope, once per source in the reachable DAG.
fn walk(ts: &[Track], f: &mut impl FnMut(&Clip) -> Result<(), String>) -> Result<(), String> {
    for c in ts.iter().flat_map(|t| &t.clips) {
        f(c)?;
        if let Source::Precomp {
            sequence_id: None,
            tracks,
            ..
        } = &c.source
        {
            walk(tracks, f)?;
        }
    }
    Ok(())
}
fn closure(p: &Project, root: &str) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    sequence::validate_snapshot(p)?;
    let mut found = BTreeSet::new();
    let mut assets = BTreeSet::new();
    let mut pending = vec![root.to_owned()];
    while let Some(id) = pending.pop() {
        if !found.insert(id.clone()) {
            continue;
        }
        let q = p
            .editorial
            .sequences
            .get(&id)
            .ok_or_else(|| format!("no such sequence '{id}'"))?;
        walk(&q.tracks, &mut |c| {
            match &c.source {
                Source::Precomp {
                    sequence_id: Some(k),
                    ..
                } => pending.push(k.clone()),
                Source::Media { asset } => {
                    assets.insert(asset.clone());
                }
                _ => {}
            }
            Ok(())
        })?;
    }
    Ok((found, assets))
}

/// Only known layer references are rekeyed. Catch unregistered identity-like
/// string bindings rather than quietly retaining a reference to the old tree.
fn check_strings(c: &Clip, local: &HashMap<String, String>) -> Result<(), String> {
    let suspicious = |v: &str| {
        local.contains_key(v)
            || v.starts_with("seqscope@")
            || v.strip_prefix("clip")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    for e in &c.effects {
        for (k, v) in &e.strings {
            let binding = crate::layerfx::source_key(&e.kind) == Some(k.as_str())
                || k == "ref_clip"
                || (e.kind == "vfx_graph" && k.starts_with("input:"))
                || (e.kind == "lens_flare" && k == "occluder")
                || crate::ec_bridge::bound_inputs(e).any(|(key, _)| key == k);
            if binding && !v.is_empty() && !local.contains_key(v) {
                return Err(format!(
                    "layer reference '{}.{}.{k}' leaves its canonical scope",
                    c.id, e.id
                ));
            }
            if !binding && suspicious(v) {
                return Err(format!(
                    "unregistered layer reference '{}.{}.{k}' cannot be transferred",
                    c.id, e.id
                ));
            }
        }
    }
    if let Some(m) = &c.mask {
        for l in &m.layers {
            for (k, v) in &l.strings {
                if k != "ref_clip" && suspicious(v) {
                    return Err(format!(
                        "unregistered mask reference '{}.{}.{k}' cannot be transferred",
                        c.id, l.id
                    ));
                }
            }
        }
    }
    Ok(())
}
fn rekey(
    p: &mut Project,
    ts: &[Track],
    sources: &BTreeMap<String, String>,
    assets: &BTreeMap<String, String>,
) -> Result<Vec<Track>, String> {
    let mut ids = HashMap::new();
    for c in ts.iter().flat_map(|t| &t.clips) {
        ids.insert(c.id.clone(), p.gen_id("clip"));
    }
    let mut out = Vec::with_capacity(ts.len());
    for t in ts {
        let mut tr = t.clone();
        tr.id = p.gen_id("track");
        tr.clips.clear();
        for h in &t.clips {
            check_strings(h, &ids)?;
            let mut c = (**h).clone();
            c.id = ids[&h.id].clone();
            sequence::rebind_local(&mut c, &ids);
            match &mut c.source {
                Source::Precomp {
                    sequence_id: Some(id),
                    tracks,
                    ..
                } => {
                    *id = sources
                        .get(id)
                        .ok_or("incomplete sequence closure")?
                        .clone();
                    tracks.clear();
                }
                Source::Precomp {
                    sequence_id: None,
                    tracks,
                    ..
                } => *tracks = rekey(p, tracks, sources, assets)?,
                Source::Media { asset } => {
                    *asset = assets.get(asset).ok_or("incomplete media closure")?.clone()
                }
                _ => {}
            }
            tr.clips.push(Arc::new(c));
        }
        out.push(tr);
    }
    Ok(out)
}
fn fork_tree(
    p: &mut Project,
    source: &Project,
    root: &str,
    title: String,
    found: BTreeSet<String>,
    media: &BTreeMap<String, String>,
) -> Result<Value, String> {
    if p.editorial.sequences.len().saturating_add(found.len()) > 256 {
        return Err("transfer exceeds 256-source bin limit".into());
    }
    let sources: BTreeMap<_, _> = found
        .iter()
        .map(|id| (id.clone(), p.gen_id("sequence")))
        .collect();
    for id in found {
        let def = &source.editorial.sequences[&id];
        let tracks = rekey(p, &def.tracks, &sources, media)?;
        let ids = def
            .tracks
            .iter()
            .zip(&tracks)
            .flat_map(|(a, b)| a.clips.iter().zip(&b.clips))
            .map(|(a, b)| (a.id.clone(), b.id.clone()))
            .collect();
        let mut controls = def.controls.clone();
        for control in controls.values_mut() {
            control.target.remap(&ids)?;
        }

        p.editorial.sequences.insert(
            sources[&id].clone(),
            Arc::new(Sequence {
                name: if id == root {
                    title.clone()
                } else {
                    def.name.clone()
                },
                revision: 1,
                width: def.width,
                height: def.height,
                fps: def.fps,
                tracks,
                controls,
            }),
        );
    }
    Ok(json!({"sequence_id":sources[root],"revision":1,"source_map":sources,"asset_map":media}))
}
fn clone_source(s: &mut Session, a: &Value) -> Result<Value, String> {
    let root = str_arg(a, "sequence_id")?;
    let source = s.project.clone();
    let q = source
        .editorial
        .sequences
        .get(root)
        .ok_or("no such sequence")?;
    checked_revision(a, q)?;
    let title = name(a, &q.name)?;
    let (found, assets) = closure(&source, root)?;
    let media = assets.into_iter().map(|id| (id.clone(), id)).collect();
    fork_tree(&mut s.project, &source, root, title, found, &media)
}

fn read_source(path: &str) -> Result<Project, String> {
    use std::io::Read;
    const MAX: u64 = 64 << 20;
    let m = std::fs::metadata(path).map_err(|e| format!("cannot stat source project: {e}"))?;
    if !m.is_file() || m.len() > MAX {
        return Err("source project must be a regular file no larger than 64 MiB".into());
    }
    let file = std::fs::File::open(path).map_err(|e| format!("cannot open source project: {e}"))?;
    let m = file.metadata().map_err(|e| e.to_string())?;
    if !m.is_file() || m.len() > MAX {
        return Err("source project must be a regular file no larger than 64 MiB".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX {
        return Err("source project exceeds 64 MiB".into());
    }
    let raw: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid source project JSON: {e}"))?;
    let schema = raw
        .get("kimo")
        .and_then(|v| v.get("schema_version"))
        .and_then(Value::as_u64)
        .unwrap_or(1);
    if schema > u64::from(crate::buildinfo::SCHEMA_VERSION) {
        return Err("source project requires a newer engine schema".into());
    }
    let mut p: Project =
        serde_json::from_value(raw).map_err(|e| format!("invalid source project: {e}"))?;
    p.base_dir = Some(crate::deps::dir_of(path).ok_or("cannot resolve source project directory")?);
    crate::buildinfo::validate_project_schema(&p, schema as u32)?;
    Ok(p)
}

/// A canonical copy never inherits the source session's instance overrides.
/// Require identical settings actually inherited by nested_project. External
/// fonts, LUTs etc. are rejected until transfer can pin their dependencies.
fn compatible(a: &Project, b: &Project, cross_rate: bool) -> Result<(), String> {
    if (a.width, a.height) != (b.width, b.height) {
        return Err("source and destination need the same canvas and frame rate unless an independent source rate is explicitly selected (same canvas always required)".into());
    }
    if a.fps != b.fps {
        if !cross_rate {
            return Err("source and destination need the same canvas and frame rate unless allow_cross_rate=true".into());
        }
        sequence::rate::rational(a.fps)?;
        sequence::rate::rational(b.fps)?;
    }
    for (field, x, y) in [
        (
            "color_pipeline",
            json!(a.color_pipeline),
            json!(b.color_pipeline),
        ),
        ("linear_blend", json!(a.linear_blend), json!(b.linear_blend)),
        (
            "render_quality",
            json!(a.render_quality),
            json!(b.render_quality),
        ),
        (
            "auto_motion_blur",
            json!(a.auto_motion_blur),
            json!(b.auto_motion_blur),
        ),
        (
            "color_tag_sanity",
            json!(a.color_tag_sanity),
            json!(b.color_tag_sanity),
        ),
        (
            "frame_blend_conform",
            json!(a.frame_blend_conform),
            json!(b.frame_blend_conform),
        ),
        ("hdr_tonemap", json!(a.hdr_tonemap), json!(b.hdr_tonemap)),
        ("camera", json!(a.camera), json!(b.camera)),
        ("lights", json!(a.lights), json!(b.lights)),
        ("materials", json!(a.materials), json!(b.materials)),
        ("comp3d", json!(a.comp3d), json!(b.comp3d)),
    ] {
        if x != y {
            return Err(format!(
                "source/destination nested render setting '{field}' differs"
            ));
        }
    }
    Ok(())
}
fn metadata(a: &Asset) -> (u32, u32, f64, f64) {
    (a.width, a.height, a.duration, a.fps)
}
fn original_path(p: &Project, a: &Asset) -> Result<PathBuf, String> {
    let x = crate::deps::resolve_path(p.base_dir.as_deref(), &a.path);
    if x.how == crate::deps::How::WindowsStyle || crate::deps::seq_frame(&a.path, 0).is_some() {
        return Err(format!(
            "asset '{}' needs an available native single-file original",
            a.id
        ));
    }
    let path = x
        .path
        .canonicalize()
        .map_err(|e| format!("asset '{}' original '{}': {e}", a.id, x.path.display()))?;
    // Self-contained direct media only; playlists, concat manifests, remote
    // URLs and multi-file reference containers cannot be proven by one hash.
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ![
        "wav", "wave", "aif", "aiff", "flac", "mp3", "aac", "m4a", "ogg", "opus", "mp4", "m4v",
        "mov", "mxf", "mkv", "webm", "avi", "nut", "mpg", "mpeg", "mts", "m2ts", "ts", "png",
        "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "exr", "kimopx",
    ]
    .contains(&ext.as_str())
    {
        return Err(format!(
            "asset '{}' has an unsupported transfer container '.{ext}'",
            a.id
        ));
    }
    Ok(path)
}
fn exact_media(
    p: &Project,
    a: &Asset,
    path: &Path,
) -> Result<(crate::proxy::Fingerprint, bool), String> {
    let x = crate::proxy::fingerprint(path)?;
    crate::media_pins::verify_fingerprint(p, &a.id, &x)?;
    let native = path.to_str().ok_or("media path is not valid UTF-8")?;
    if crate::render::probe(native)? != metadata(a) {
        return Err(format!(
            "asset '{}' original metadata differs from the source project",
            a.id
        ));
    }
    crate::render::check_importable(native)?;
    if crate::proxy::stamp(path)? != x.stamp {
        return Err(format!("asset '{}' changed during verification", a.id));
    }
    let dep = p
        .deps
        .as_ref()
        .and_then(|t| t.get(&a.path))
        .filter(|d| d.hash_mode == "full" && !d.sha256.is_empty());
    let proxy = p.proxies.entries.get(&a.id);
    if dep.is_some_and(|d| d.sha256 != x.sha256 || d.size != x.stamp.bytes)
        || proxy
            .is_some_and(|r| r.source.sha256 != x.sha256 || r.source.stamp.bytes != x.stamp.bytes)
    {
        return Err(format!(
            "asset '{}' original has changed since its recorded content identity",
            a.id
        ));
    }
    Ok((
        x,
        dep.is_some() || proxy.is_some() || p.editorial.pinned_media.contains_key(&a.id),
    ))
}
/// Generic graph effect parameters can contain hidden path/binding strings
/// that the flat external_refs locator does not enumerate. Only explicitly
/// scoped graph inputs and self-contained effect nodes may cross projects.
fn strict_effects(c: &Clip) -> Result<(), String> {
    for e in &c.effects {
        if e.strings.keys().any(|k| {
            matches!(k.as_str(), "path" | "config_path" | "aux_path" | "dir")
                && !(e.kind == "lut" && k == "path")
        }) {
            return Err(format!(
                "clip '{}' has an unsupported external effect dependency",
                c.id
            ));
        }
        if e.kind == "vfx_graph" {
            let graph: Value =
                serde_json::from_str(e.strings.get("graph").ok_or("missing VFX graph JSON")?)
                    .map_err(|e| e.to_string())?;
            for node in crate::vfx_graph::parse_graph(&graph)?.nodes {
                if node.kind == "effect" {
                    let kind = node.params["effect_kind"]
                        .as_str()
                        .ok_or("missing generic graph effect kind")?;
                    if node.params.as_object().is_some_and(|m| {
                        m.iter().any(|(k, v)| {
                            v.is_string()
                                && (matches!(
                                    k.as_str(),
                                    "path"
                                        | "config_path"
                                        | "aux_path"
                                        | "dir"
                                        | "ref_clip"
                                        | "occluder"
                                ) || crate::layerfx::source_key(kind) == Some(k.as_str())
                                    || k.starts_with("input:"))
                        })
                    }) {
                        return Err(format!(
                            "graph node '{}' has an unscoped layer/file dependency",
                            node.id
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}
/// Rebind explicit file inputs in their authored scopes, not by globally
/// searching for clip IDs (the same local ID can exist in different sources).
struct Inputs<'a> {
    source: &'a Project,
    dest: &'a mut Project,
    observed: BTreeMap<String, crate::sequence::pins::Pin>,
    proof: Vec<Value>,
}
impl Inputs<'_> {
    fn bind(
        &mut self,
        stored: &mut String,
        kind: crate::sequence::pins::Kind,
        field: &str,
    ) -> Result<(), String> {
        use crate::sequence::pins::{self, Kind};
        if kind == Kind::Font && !crate::deps::font_is_path(stored) {
            return Err(format!("external dependency '{field}' is a font family; save an explicit resolved font file before transfer"));
        }
        let path = crate::deps::resolve_path(self.source.base_dir.as_deref(), stored);
        if path.how == crate::deps::How::WindowsStyle || crate::deps::seq_frame(stored, 0).is_some()
        {
            return Err(format!(
                "external dependency '{field}' requires an available native file"
            ));
        }
        let path = path
            .path
            .canonicalize()
            .map_err(|e| format!("external dependency '{field}' original '{stored}': {e}"))?;
        let absolute = path
            .to_str()
            .ok_or("dependency path is not valid UTF-8")?
            .to_owned();
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !(match kind {
            Kind::Font => matches!(ext.as_str(), "ttf" | "otf" | "ttc"),
            Kind::Lut => ext == "cube",
        }) {
            return Err(format!(
                "external dependency '{field}' has unsupported font/LUT file extension"
            ));
        }
        let historical = self
            .source
            .editorial
            .pinned_sequence_inputs
            .get(stored)
            .or_else(|| self.source.editorial.pinned_sequence_inputs.get(&absolute));
        let record = self
            .source
            .deps
            .as_ref()
            .and_then(|t| t.get(stored).or_else(|| t.get(&absolute)))
            .filter(|r| r.hash_mode == "full" && !r.sha256.is_empty());
        let pin = if let Some(p) = self.observed.get(&absolute) {
            p.clone()
        } else {
            pins::observe(&absolute, kind, historical)?
        };
        if pin.kind != kind
            || historical.is_some_and(|x| x != &pin)
            || record.is_some_and(|r| r.size != pin.bytes || r.sha256 != pin.sha256)
        {
            return Err(format!(
                "external dependency '{field}' no longer matches its recorded content identity"
            ));
        }
        if self
            .dest
            .editorial
            .pinned_sequence_inputs
            .get(&absolute)
            .is_some_and(|x| x != &pin)
        {
            return Err(format!(
                "destination already pins different content at '{absolute}'"
            ));
        }
        let deps = self.dest.deps.get_or_insert_with(BTreeMap::new);
        if deps.get(&absolute).is_some_and(|d| {
            d.hash_mode == "full"
                && !d.sha256.is_empty()
                && (d.sha256 != pin.sha256 || d.size != pin.bytes)
        }) {
            return Err(format!(
                "destination already records different content at '{absolute}'"
            ));
        }
        deps.insert(
            absolute.clone(),
            crate::deps::DepRecord {
                kind: match kind {
                    Kind::Font => "font",
                    Kind::Lut => "lut",
                }
                .into(),
                rel_path: absolute.clone(),
                abs_hint: absolute.clone(),
                size: pin.bytes,
                sha256: pin.sha256.clone(),
                hash_mode: "full".into(),
                status: "ok".into(),
                ..Default::default()
            },
        );
        self.dest
            .editorial
            .pinned_sequence_inputs
            .insert(absolute.clone(), pin.clone());
        pins::validate(self.dest)?;
        self.proof.push(json!({"field":field,"kind":kind,"source_path":stored,"path":absolute,"sha256":pin.sha256,"bytes":pin.bytes,"matches_recorded_identity":historical.is_some()||record.is_some(),"font_face_index":if kind==Kind::Font{Some(0)}else{None}}));
        self.observed.insert(absolute.clone(), pin);
        *stored = absolute;
        Ok(())
    }
    fn effect(&mut self, e: &mut crate::model::Effect, field: &str) -> Result<(), String> {
        if e.kind == "lut" {
            if e.strings.contains_key("cube_text") && e.strings.contains_key("path") {
                return Err(format!("'{field}' has both path and inline cube_text"));
            }
            if let Some(path) = e.strings.get_mut("path") {
                self.bind(path, crate::sequence::pins::Kind::Lut, field)?;
            }
        }
        Ok(())
    }
    fn tracks(&mut self, ts: &mut [Track], scope: &str) -> Result<(), String> {
        for t in ts {
            for c in &mut t.clips {
                let c = Arc::make_mut(c);
                let owner = format!("{scope}/{}", c.id);
                if let Source::Text { font, .. } = &mut c.source {
                    self.bind(
                        font,
                        crate::sequence::pins::Kind::Font,
                        &format!("{owner}/font"),
                    )?;
                }
                for e in &mut c.effects {
                    let field = format!("{owner}/effect/{}", e.id);
                    self.effect(e, &field)?;
                }
                if let Some(g) = &mut c.grade_graph {
                    for (id, n) in &mut g.nodes {
                        if let Some(e) = &mut n.effect {
                            self.effect(e, &format!("{owner}/grade_node/{id}"))?;
                        }
                    }
                }
                if let Source::Precomp {
                    sequence_id: None,
                    tracks,
                    ..
                } = &mut c.source
                {
                    self.tracks(tracks, &owner)?;
                }
            }
        }
        Ok(())
    }
}
fn import_source(s: &mut Session, a: &Value) -> Result<Value, String> {
    let root = str_arg(a, "sequence_id")?;
    let source = read_source(str_arg(a, "path")?)?;
    let cross_rate = a
        .get("allow_cross_rate")
        .map(|v| v.as_bool().ok_or("allow_cross_rate must be boolean"))
        .transpose()?
        .unwrap_or(false);
    compatible(&source, &s.project, cross_rate)?;
    let q = source
        .editorial
        .sequences
        .get(root)
        .ok_or("no such sequence")?;
    checked_revision(a, q)?;
    let title = name(a, &q.name)?;
    let (found, assets) = closure(&source, root)?;
    if found
        .iter()
        .any(|id| source.editorial.sequences[id].fps != s.project.fps)
    {
        if !cross_rate {
            return Err("source DAG requires explicit allow_cross_rate=true for its authored native cadence".into());
        }
        sequence::rate::rational(s.project.fps)?;
        for id in &found {
            sequence::rate::rational(source.editorial.sequences[id].fps)?;
        }
    }
    let mut copied_source = source.clone();
    let external_proof = {
        let mut inputs = Inputs {
            source: &source,
            dest: &mut s.project,
            observed: BTreeMap::new(),
            proof: vec![],
        };
        for id in &found {
            let q = &source.editorial.sequences[id];
            let local = Project {
                tracks: q.tracks.clone(),
                ..Default::default()
            };
            walk(&q.tracks, &mut strict_effects)?;
            if let Some(r) = local.external_refs().into_iter().find(|r| {
                r.family
                    || !matches!(
                        r.kind,
                        crate::deps::RefKind::Font | crate::deps::RefKind::Lut
                    )
            }) {
                return Err(format!("source '{id}' requires external dependency '{}' that this strict transfer profile cannot rebind",r.field));
            }
            let q = Arc::make_mut(copied_source.editorial.sequences.get_mut(id).unwrap());
            inputs.tracks(&mut q.tracks, id)?;
        }
        inputs.proof
    };
    // Different project counters can happen to agree numerically. Allocate
    // above both namespaces, not merely above the destination's current IDs.
    s.project.next_id = s.project.next_id.max(source.max_id_suffix() + 1);
    let mut remap = BTreeMap::new();
    let mut proof = vec![];
    let mut checked = vec![];
    for id in assets {
        let a = &source.assets[&id];
        let path = original_path(&source, a)?;
        let (fp, historical) = exact_media(&source, a, &path)?;
        let new_id = s.project.gen_id("asset");
        let mut b = a.clone();
        b.id = new_id.clone();
        b.path = path.to_str().ok_or("media path is not valid UTF-8")?.into();
        b.bin = None;
        proof.push(json!({"source_asset_id":id,"asset_id":new_id,"path":b.path,"sha256":fp.sha256,"bytes":fp.stamp.bytes,"matches_recorded_identity":historical}));
        let deps = s.project.deps.get_or_insert_with(BTreeMap::new);
        if deps.get(&b.path).is_some_and(|d| {
            d.hash_mode == "full"
                && !d.sha256.is_empty()
                && (d.sha256 != fp.sha256 || d.size != fp.stamp.bytes)
        }) {
            return Err(format!(
                "destination already records a different identity for '{}'",
                b.path
            ));
        }
        deps.insert(
            b.path.clone(),
            crate::deps::DepRecord {
                kind: "media".into(),
                rel_path: b.path.clone(),
                abs_hint: b.path.clone(),
                size: fp.stamp.bytes,
                sha256: fp.sha256.clone(),
                hash_mode: "full".into(),
                status: "ok".into(),
                ..Default::default()
            },
        );
        if let Some(pin) = source.editorial.pinned_media.get(&id) {
            if s.project
                .editorial
                .pinned_media
                .insert(new_id.clone(), pin.clone())
                .is_some()
            {
                return Err("imported original pin asset ID collision".into());
            }
        }
        remap.insert(id, new_id.clone());
        s.project.assets.insert(new_id, b);
        checked.push((path, fp.stamp));
    }
    // The command's ordinary transaction restores the whole project (including
    // next_id) on any failure. Recheck stamps after planning all originals.
    for (path, stamp) in checked {
        if crate::proxy::stamp(&path)? != stamp {
            return Err(format!(
                "original '{}' changed during transfer",
                path.display()
            ));
        }
    }
    let mut result = fork_tree(&mut s.project, &copied_source, root, title, found, &remap)?;
    result["media"] = json!(proof);
    result["pinned_inputs"] = json!(external_proof);
    Ok(result)
}
fn delete(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "sequence_id")?;
    let q = s
        .project
        .editorial
        .sequences
        .get(id)
        .ok_or("no such sequence")?;
    checked_revision(a, q)?;
    if s.project
        .editorial
        .sequence_versions
        .get(id)
        .is_some_and(|v| !v.is_empty())
    {
        return Err(
            "sequence has named saved revisions; delete them explicitly before deleting the source"
                .into(),
        );
    }
    let mut reject = |c: &Clip| {
        if sequence::link(c) == Some(id) {
            Err(format!(
                "sequence '{id}' is still referenced by clip '{}'",
                c.id
            ))
        } else {
            Ok(())
        }
    };
    walk(&s.project.tracks, &mut reject)?;
    for q in s.project.editorial.sequences.values() {
        walk(&q.tracks, &mut reject)?;
    }
    s.project.editorial.sequences.remove(id);
    Ok(json!({"deleted_sequence_id":id}))
}
fn mentions(v: &Value, ids: &HashSet<String>) -> bool {
    match v {
        Value::String(s) => ids.contains(s),
        Value::Array(a) => a.iter().any(|v| mentions(v, ids)),
        Value::Object(m) => m.iter().any(|(k, v)| ids.contains(k) || mentions(v, ids)),
        _ => false,
    }
}
fn projected_ids(ts: &[Track], ids: &mut HashSet<String>) {
    for t in ts {
        ids.insert(t.id.clone());
        for c in &t.clips {
            ids.insert(c.id.clone());
            if let Source::Precomp { tracks, .. } = &c.source {
                projected_ids(tracks, ids)
            }
        }
    }
}
fn replace(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "clip_id")?;
    let root = str_arg(a, "sequence_id")?;
    let q = s
        .project
        .editorial
        .sequences
        .get(root)
        .ok_or("no such sequence")?;
    checked_revision(a, q)?;
    let end = sequence::source_duration(&q.tracks);
    let t = s
        .project
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.id == id))
        .ok_or("no such top-level clip")?;
    if t.locked {
        return Err("destination track is locked".into());
    }
    let c = s.project.find_clip(id).unwrap();
    let Source::Precomp {
        sequence_id: Some(old),
        tracks,
        ..
    } = &c.source
    else {
        return Err("replacement requires a linked instance".into());
    };
    if old == root {
        return Err("instance already uses that source".into());
    }
    let old = old.clone();
    let old_fps = s
        .project
        .editorial
        .sequences
        .get(&old)
        .ok_or("missing old sequence")?
        .fps;
    let new_fps = q.fps;
    let cross_rate = a
        .get("allow_cross_rate")
        .map(|v| v.as_bool().ok_or("allow_cross_rate must be boolean"))
        .transpose()?
        .unwrap_or(false);
    if old_fps != new_fps && !cross_rate {
        return Err(
            "replacement changes authored source cadence; explicit allow_cross_rate=true required"
                .into(),
        );
    }
    let clk = crate::nested_clock::ForwardClock::from_clip(c)?;
    let (aud, _) = crate::audio::audio_view(c);
    if clk.source_at(c.duration) > end + 1e-9
        || aud.in_point < 0.
        || aud.in_point + aud.duration * aud.speed > end + 1e-9
    {
        return Err(
            "replacement source is too short for the existing picture/audio interval".into(),
        );
    }
    let mut ids = HashSet::new();
    projected_ids(tracks, &mut ids);
    if let Source::Precomp {
        sequence_id,
        tracks,
        ..
    } = &mut s.project.find_clip_mut(id).unwrap().source
    {
        *sequence_id = Some(root.into());
        tracks.clear();
    }
    // Any binding outside the discarded projection must be explicitly removed
    // first. Never silently orphan other layers or project-scoped metadata.
    if mentions(
        &serde_json::to_value(&s.project).map_err(|e| e.to_string())?,
        &ids,
    ) {
        return Err(
            "instance projection has external bindings; remove them before replacing the source"
                .into(),
        );
    }
    let mut result = json!({"clip_id":id,"previous_sequence_id":old,"sequence_id":root,"preserved_instance_geometry":true});
    if old_fps != new_fps {
        result["old_source_fps"] = json!(old_fps);
        result["new_source_fps"] = json!(new_fps);
    }
    Ok(result)
}

pub fn commands() -> Vec<Command> {
    let rev = || json!({"type":"integer","minimum":1});
    vec![
        Command{name:"create_sequence_source",description:"Create an empty reusable same-canvas source in the sequence bin, with optional explicit independent integer or NTSC FPS.",mutates:true,schema:obj(vec![("name",s("source bin name")),("track_count",json!({"type":"integer","minimum":1,"maximum":32})),("fps",n("optional authored rational source FPS; defaults to project"))],&["name"]),run:create},
        Command{name:"clone_sequence_source",description:"Fork a source and its reachable nested-source DAG with new canonical identities. Local media stays shared; future source edits are independent.",mutates:true,schema:obj(vec![("sequence_id",s("source")),("name",s("optional new name")),("expected_revision",rev())],&["sequence_id"]),run:clone_source},
        Command{name:"import_sequence_source",description:"Import one canonical source DAG from another same-canvas project with remapped identities and verified original media. Explicit font files and .cube LUTs are content-pinned; unresolved families, other external dependencies and differing inherited render settings fail closed. Instance overrides and proxies are not imported.",mutates:true,schema:obj(vec![("path",s("source .kimo project path")),("sequence_id",s("canonical source ID in that project")),("name",s("optional new name")),("expected_revision",rev()),("allow_cross_rate",json!({"type":"boolean","description":"explicit independent source presentation cadence"}))],&["path","sequence_id"]),run:import_source},
        Command{name:"delete_sequence_source",description:"Delete an unused canonical sequence without deleting its media or dependency sources. Refuses sources still referenced by a timeline or another source.",mutates:true,schema:obj(vec![("sequence_id",s("source")),("expected_revision",rev())],&["sequence_id"]),run:delete},
        Command{name:"replace_sequence_instance",description:"Replace a linked timeline instance's source while keeping its edit geometry, effects and identity. Requires sufficient source bounds and no discarded inner-layer bindings.",mutates:true,schema:obj(vec![("clip_id",s("top-level linked instance")),("sequence_id",s("replacement source")),("expected_revision",rev()),("allow_cross_rate",json!({"type":"boolean","description":"explicitly permit changing source picture cadence"}))],&["clip_id","sequence_id"]),run:replace},
    ]
}
