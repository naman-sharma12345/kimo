//! Reusable same-format editorial sequences. Mutations below are pure project
//! changes; the common command transaction propagates/validates the graph.
use super::kit::*;
use crate::model::{Project, Source, Track};
use crate::sequence::{source_duration, Sequence};
use std::sync::Arc;

fn num(a: &Value, k: &str, default: f64) -> Result<f64, String> {
    match a.get(k) {
        None => Ok(default),
        Some(x) => x
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("{k} must be finite")),
    }
}
fn capture(
    p: &Project,
    src: &[Track],
    depth: usize,
    budget: &mut usize,
) -> Result<Vec<Track>, String> {
    if depth > crate::sequence::DEPTH {
        return Err("embedded group exceeds linked sequence depth limit".into());
    }
    crate::sequence::charge(src.len(), budget)?;
    for t in src {
        crate::sequence::charge(t.clips.len(), budget)?;
    }
    let mut out = src.to_vec();
    for t in &mut out {
        if p.track_mix
            .get(&t.id)
            .is_some_and(|v| v.gain_db != 0. || v.pan != 0. || !v.effects.is_empty())
        {
            return Err(format!(
                "source track '{}' has a mixer strip; print it or clear its strip first",
                t.id
            ));
        }
        for cl in &mut t.clips {
            if p.grade_scopes.clip_bindings.contains_key(&cl.id)
                || p.grade_scopes
                    .groups
                    .iter()
                    .any(|g| g.clips.contains(&cl.id))
                || p.occluders.contains_key(&cl.id)
                || p.occluders.values().any(|spec| spec.src == cl.id)
                || p.links
                    .iter()
                    .any(|l| l.clip_id == cl.id || l.driver_clip_id == cl.id)
                || p.editorial
                    .captions
                    .values()
                    .any(|g| g.clips.contains(&cl.id))
                || p.editorial.cue_words.contains_key(&cl.id)
            {
                return Err(format!("'{}' has project-local grade/tracker/caption bindings that cannot be re-scoped",cl.id));
            }
            let c = Arc::make_mut(cl);
            if let Source::Precomp {
                tracks,
                sequence_id,
                overrides,
            } = &mut c.source
            {
                if sequence_id.is_some() {
                    if !overrides.is_empty() {
                        return Err("detach or reset template overrides before publishing a containing source".into());
                    }
                    tracks.clear();
                } else {
                    *tracks = capture(p, tracks, depth + 1, budget)?;
                }
            }
        }
    }
    Ok(out)
}
fn publish(s: &mut Session, a: &Value) -> Result<Value, String> {
    let gid = str_arg(a, "clip_id")?;
    let name = str_arg(a, "name")?.trim();
    if name.is_empty() || name.len() > 256 {
        return Err("sequence name must be 1–256 bytes".into());
    }
    let g = s.project.find_clip(gid).ok_or("no such group")?;
    let Source::Precomp {
        tracks,
        sequence_id: None,
        ..
    } = &g.source
    else {
        return Err("publish requires an ordinary, unlinked embedded group".into());
    };
    let mut budget = crate::sequence::MAX_NODES;
    let tracks = capture(&s.project, tracks, 0, &mut budget)?;
    if tracks.iter().all(|t| t.clips.is_empty()) {
        return Err("cannot publish an empty sequence".into());
    }
    let id = s.project.gen_id("sequence");
    let seq = Sequence {
        name: name.into(),
        revision: 1,
        width: s.project.width,
        height: s.project.height,
        fps: s.project.fps,
        tracks,
        controls: Default::default(),
    };
    let duration = source_duration(&seq.tracks);
    s.project
        .editorial
        .sequences
        .insert(id.clone(), Arc::new(seq));
    if let Source::Precomp { sequence_id, .. } = &mut s.project.find_clip_mut(gid).unwrap().source {
        *sequence_id = Some(id.clone());
    }
    Ok(json!({"sequence_id":id,"clip_id":gid,"duration":duration,"revision":1}))
}
fn place(s: &mut Session, a: &Value) -> Result<Value, String> {
    let seq = str_arg(a, "sequence_id")?;
    let src = s
        .project
        .editorial
        .sequences
        .get(seq)
        .ok_or("no such source sequence")?;
    let overrides: crate::sequence::controls::Overrides = match a.get("overrides") {
        None => Default::default(),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| format!("invalid template overrides: {e}"))?,
    };
    crate::sequence::controls::validate_overrides(src, &overrides)?;
    if !overrides.is_empty() && a.get("parent_sequence_id").is_some() {
        return Err("template overrides are supported on top-level instances only".into());
    }
    let end = source_duration(&src.tracks);
    let speed = num(a, "speed", 1.)?;
    let start = num(a, "start", 0.)?;
    let offset = num(a, "source_in", 0.)?;
    let duration = num(a, "duration", (end - offset) / speed)?;
    if start < 0.
        || offset < 0.
        || !(1. / 16. ..=8.).contains(&speed)
        || !duration.is_finite()
        || duration <= 0.
        || offset + duration * speed > end + 1e-9
    {
        return Err("sequence placement needs a nonnegative start and an in-bounds source interval at 1/16..8x".into());
    }
    let tr = str_arg(a, "track_id")?;
    let c = crate::ext::svg_tools::new_clip(
        s,
        Source::Precomp {
            tracks: vec![],
            sequence_id: Some(seq.into()),
            overrides,
        },
        start,
        duration,
    );
    let id = c.id.clone();
    let mut c = c;
    c.in_point = offset;
    c.speed = speed;
    if let Some(parent) = a
        .get("parent_sequence_id")
        .map(|v| v.as_str().ok_or("parent_sequence_id must be a string"))
        .transpose()?
    {
        let p = s
            .project
            .editorial
            .sequences
            .get_mut(parent)
            .ok_or("no such parent source sequence")?;
        check_rev(a, p.revision)?;
        let p = Arc::make_mut(p);
        let t = p
            .tracks
            .iter_mut()
            .find(|t| t.id == tr)
            .ok_or("no such canonical parent track")?;
        if t.locked {
            return Err("canonical destination track is locked".into());
        }
        t.clips.push(Arc::new(c));
        p.revision = p
            .revision
            .checked_add(1)
            .ok_or("source revision exhausted")?;
        Ok(
            json!({"clip_id":id,"sequence_id":seq,"parent_sequence_id":parent,"parent_revision":p.revision}),
        )
    } else {
        let t = s
            .project
            .tracks
            .iter_mut()
            .find(|t| t.id == tr)
            .ok_or("no such destination track")?;
        if t.locked {
            return Err("destination track is locked".into());
        }
        t.clips.push(Arc::new(c));
        Ok(
            json!({"clip_id":id,"sequence_id":seq,"start":start,"source_in":offset,"duration":duration,"speed":speed}),
        )
    }
}
fn check_rev(a: &Value, revision: u64) -> Result<(), String> {
    if let Some(expect) = a.get("expected_revision") {
        if expect.as_u64() != Some(revision) {
            return Err(format!("stale sequence revision: current is {revision}"));
        }
    }
    Ok(())
}
fn edit(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "sequence_id")?;
    let def = s
        .project
        .editorial
        .sequences
        .get(id)
        .ok_or("no such sequence")?;
    check_rev(a, def.revision)?;
    let ops = a["edits"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 128)
        .ok_or("edits must contain 1..128 source edit operations")?;
    // Deliberately no arbitrary command delegation: source edits must remain
    // in-memory and have no untracked asset, filesystem, history or bus side effects.
    const TOOLS: &[&str] = &[
        "add_clip",
        // Audio-only source placement is the same pure local Project edit as
        // add_clip; no new asset, external decode, bus or history side effect.
        "add_audio_clip",
        "add_track",
        "add_shape",
        "add_text",
        "set_text",
        "set_shape_size",
        "replace_clip_media",
        "set_effect_param",
        "move_clip",
        "trim_clip",
        "set_speed",
        "set_property",
        "set_keyframe",
        "set_audio",
        "set_audio_volume_key",
        "set_audio_pan_key",
        "set_split_edit",
        "set_track",
        "set_track_matte",
        "remove_track_matte",
        "delete_clip",
    ];
    let mut local = Session::new();
    local.canonical_edit_scope = true;
    local.project = Project {
        width: def.width,
        height: def.height,
        fps: def.fps,
        tracks: def.tracks.clone(),
        assets: s.project.assets.clone(),
        next_id: s.project.next_id,
        base_dir: s.project.base_dir.clone(),
        // Canonical edit staging must use precisely the inherited picture
        // context of nested_project. Otherwise a valid managed EXR/scene-linear
        // binding is spuriously rejected by the local guard on an ordinary edit.
        // Do not import unrelated tracks, buses, hooks, history, live links,
        // final delivery transforms or project-local clip bindings.
        color_pipeline: s.project.color_pipeline.clone(),
        render_quality: s.project.render_quality,
        linear_blend: s.project.linear_blend,
        auto_motion_blur: s.project.auto_motion_blur,
        color_tag_sanity: s.project.color_tag_sanity,
        frame_blend_conform: s.project.frame_blend_conform,
        adaptive_denoise: s.project.adaptive_denoise,
        hdr_tonemap: s.project.hdr_tonemap,
        camera: s.project.camera.clone(),
        lights: s.project.lights.clone(),
        materials: s.project.materials.clone(),
        comp3d: s.project.comp3d.clone(),
        ..Default::default()
    };
    let mut results = vec![];
    for op in ops {
        let tool = str_arg(op, "tool")?;
        if !TOOLS.contains(&tool) {
            return Err(format!(
                "'{tool}' is not a supported in-memory sequence source edit"
            ));
        }
        let args = op
            .get("args")
            .filter(|v| v.is_object())
            .ok_or("a sequence edit needs an args object")?;
        // Existing canonical linked children have empty compatibility
        // projections by design; this is an edit of the stored source tree.
        results.push(crate::commands::dispatch_nested(&mut local, tool, args)?);
    }
    let ver = def
        .revision
        .checked_add(1)
        .ok_or("source revision exhausted")?;
    let def = Arc::make_mut(s.project.editorial.sequences.get_mut(id).unwrap());
    def.revision = ver;
    def.tracks = local.project.tracks;
    s.project.next_id = local.project.next_id;
    Ok(
        json!({"sequence_id":id,"revision":ver,"duration":source_duration(&def.tracks),"results":results}),
    )
}
fn inspect(s: &mut Session, a: &Value) -> Result<Value, String> {
    let bin = &s.project.editorial.sequences;
    if let Some(id) = a.get("sequence_id") {
        let id = id.as_str().ok_or("sequence_id must be a string")?;
        let q = bin.get(id).ok_or("no such sequence")?;
        Ok(
            json!({"sequence_id":id,"name":q.name,"revision":q.revision,"duration":source_duration(&q.tracks),"tracks":q.tracks,"fps":q.fps,"width":q.width,"height":q.height}),
        )
    } else {
        Ok(
            json!({"sources":bin.iter().map(|(id,q)|json!({"sequence_id":id,"name":q.name,"revision":q.revision,"duration":source_duration(&q.tracks)})).collect::<Vec<_>>() }),
        )
    }
}
fn detach(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "clip_id")?;
    crate::sequence::rate::detach_safe(&s.project, s.project.find_clip(id).ok_or("no such clip")?)?;
    let c = s.project.find_clip_mut(id).ok_or("no such clip")?;
    let Source::Precomp {
        sequence_id,
        tracks,
        overrides,
    } = &mut c.source
    else {
        return Err("not a linked instance".into());
    };
    let source = sequence_id.take().ok_or("not a linked instance")?;
    overrides.clear();
    // A detach is a true snapshot, including source-to-source descendants.
    fn clear(ts: &mut [Track]) {
        for h in ts.iter_mut().flat_map(|t| &mut t.clips) {
            if let Source::Precomp {
                tracks,
                sequence_id,
                overrides,
            } = &mut Arc::make_mut(h).source
            {
                *sequence_id = None;
                overrides.clear();
                clear(tracks);
            }
        }
    }
    clear(tracks);
    Ok(json!({"clip_id":id,"detached_source":source}))
}
pub fn commands() -> Vec<Command> {
    let rev = || json!({"type":"integer","minimum":1});
    vec![
        Command{name:"publish_sequence_source",description:"Promote a top-level embedded group to a reusable same-format source sequence and link the existing instance. The source owns its tracks; instance times and appearance remain independent.",mutates:true,schema:obj(vec![("clip_id",s("unlinked group")),("name",s("source bin name"))],&["clip_id","name"]),run:publish},
        Command{name:"place_sequence_instance",description:"Place a trimmed instance of a reusable source on the main timeline or into another canonical source. Source references are cycle-checked and each instance gets distinct layer identities.",mutates:true,schema:obj(vec![("sequence_id",s("source")),("track_id",s("destination track in project or parent source")),("start",n("destination seconds")),("source_in",n("source seconds")),("duration",n("displayed seconds")),("speed",n("positive instance rate")),("parent_sequence_id",s("optional canonical parent source")),("overrides",json!({"type":"object","description":"optional authored top-level template control values"})),("expected_revision",rev())],&["sequence_id","track_id","start"]),run:place},
        Command{name:"edit_sequence_source",description:"Edit a reusable sequence and update every dependent instance atomically. Accepts up to 128 supported in-memory edits; instance trims stay unchanged. inspect_sequence_sources returns source-local track and clip IDs.",mutates:true,schema:obj(vec![("sequence_id",s("source")),("expected_revision",rev()),("edits",json!({"type":"array","items":{"type":"object","properties":{"tool":{"type":"string"},"args":{"type":"object"}},"required":["tool","args"]}}))],&["sequence_id","edits"]),run:edit},
        Command{name:"inspect_sequence_sources",description:"List reusable canonical source sequences or inspect one source's local tracks, IDs and revision.",mutates:false,schema:obj(vec![("sequence_id",s("optional source"))],&[]),run:inspect},
        Command{name:"detach_sequence_instance",description:"Turn a linked top-level instance into an independent embedded snapshot; later source changes no longer affect it.",mutates:true,schema:obj(vec![("clip_id",s("instance"))],&["clip_id"]),run:detach},
    ]
}
