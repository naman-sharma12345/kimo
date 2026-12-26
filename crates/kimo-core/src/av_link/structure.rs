//! Linked structural edit plans share the original integer clocks and common
//! history transaction. All children are checked before any live commit.
use super::*;
use std::sync::Arc;

fn args(s: &Session, a: &Value) -> Result<(Group, Clock, String, bool), String> {
    validate(&s.project)?;
    let id = str_arg(a, "group_id")?;
    let original = s
        .project
        .editorial
        .av_links
        .get(id)
        .ok_or("no such linked group")?
        .clone();
    let k = original.clock(&s.project)?;
    let rev = crate::ext::batch::revision(s);
    if a.get("expect_revision")
        .is_some_and(|v| v.as_str() != Some(&rev))
    {
        return Err("stale linked edit revision; preview again".into());
    }
    let dry = a
        .get("dry_run")
        .map(|v| v.as_bool().ok_or("dry_run must be boolean"))
        .transpose()?
        .unwrap_or(false);
    Ok((original, k, rev, dry))
}
fn assign(c: &mut Clip, m: &Member, k: Clock) -> Result<(), String> {
    (c.start, c.duration, c.in_point) = m.projected(k)?;
    Ok(())
}
fn location(p: &Project, m: &Member) -> Result<(usize, usize), String> {
    let t = p
        .tracks
        .iter()
        .position(|t| t.id == m.track_id)
        .ok_or("linked track missing")?;
    let c = p.tracks[t]
        .clips
        .iter()
        .position(|c| c.id == m.clip_id)
        .ok_or("linked clip missing")?;
    Ok((t, c))
}
fn split_supported(p: &Project, c: &Clip) -> Result<(), String> {
    // Existing slicer rebases local properties and active fades. Do not
    // promise cut-through equivalence for processors that may sample across
    // a cut or project-owned animated grades.
    if c.echo.is_some()
        || c.posterize_fps > 0.
        || c.motion_path.is_some()
        || c.motion_blur > 0.
        || c.corners.is_some()
        || c.text_fx.is_some()
        || (!c.audio.mute
            && (c.audio.highpass != 0.
                || c.audio.lowpass != 0.
                || c.audio.denoise != 0.
                || c.audio.compress
                || c.audio.speech_level != 0.))
        || p.grade_scopes.clip_has_grade(&c.id)
        || (p.auto_motion_blur > 0.
            && ["x", "y", "scale", "rotation"].iter().any(|k| {
                c.props
                    .get(*k)
                    .is_some_and(|v| !v.keys.is_empty() || !v.expr.is_empty())
            }))
        || c.effects.iter().any(|e| {
            !matches!(
                e.kind.as_str(),
                "exposure"
                    | "primaries"
                    | "contrast"
                    | "saturation"
                    | "brightness"
                    | "blur"
                    | "sharpen"
                    | "gaussian_blur"
            )
        })
    {
        return Err(format!("linked split on '{}' requires local frame-only appearance; temporal or externally shared effects must be printed first",c.id));
    }
    Ok(())
}
fn split(s: &mut Session, a: &Value) -> Result<Value, String> {
    let (original, k, rev, dry) = args(s, a)?;
    let id = str_arg(a, "group_id")?;
    let cut_frame = a["cut_frame"]
        .as_i64()
        .filter(|n| *n >= 0)
        .ok_or("cut_frame must be a nonnegative integer")?;
    let cut = Clock::checked(k.delta(cut_frame)?)?;
    let by = index(&s.project)?;
    let mut left = original.clone();
    let mut right = original.clone();
    // A group with J/L-style independent sound extents can still be
    // split whenever every member actually covers the requested cut.
    for ((old, l), r) in original
        .members
        .iter()
        .zip(&mut left.members)
        .zip(&mut right.members)
    {
        lock_and_check(&s.project, &by, old, k)?;
        let (_, clip) = by[old.clip_id.as_str()];
        split_supported(&s.project, clip)?;
        if cut <= old.start || cut >= old.end {
            return Err(format!(
                "linked split does not cross both sides of member '{}'",
                old.clip_id
            ));
        }
        l.end = cut;
        r.change("trim_head", cut - old.start, k)?;
        // This catches a sound interval whose two tick edges project to the
        // same sample, even if positive in ideal rational time.
        media_check(&s.project, clip, l, k)?;
        media_check(&s.project, clip, r, k)?;
    }
    let mut candidate = s.project.clone();
    let right_id = candidate.gen_id("avlink");
    let mut maps = vec![];
    for (l, r) in left.members.iter().zip(&mut right.members) {
        let (ti, ci) = location(&candidate, l)?;
        let rid = candidate.gen_id("clip");
        r.clip_id = rid.clone();
        let at = r.projected(k)?.0;
        let (lc, mut rc) = {
            let mut lc = (*candidate.tracks[ti].clips[ci]).clone();
            let rc = crate::edit::cut_linked_member(&mut lc, at, rid.clone());
            (lc, rc)
        };
        let mut lc = lc;
        assign(&mut lc, l, k)?;
        assign(&mut rc, r, k)?;
        // A copied display name would create an ambiguous @name selector.
        // The original keeps its name; roles/tags travel with both pieces.
        rc.name = None;
        let t = &mut candidate.tracks[ti];
        t.clips[ci] = Arc::new(lc);
        t.clips.insert(ci + 1, Arc::new(rc));
        candidate.grade_scopes.copy_binding(&l.clip_id, &r.clip_id);
        maps.push(
            json!({"left_clip_id":l.clip_id,"right_clip_id":r.clip_id,"track_id":l.track_id}),
        );
    }
    candidate.editorial.av_links.insert(id.into(), left.clone());
    candidate
        .editorial
        .av_links
        .insert(right_id.clone(), right.clone());
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    if !dry {
        s.project = candidate;
    }
    Ok(
        json!({"left_group_id":id,"right_group_id":right_id,"cut_frame":cut_frame,"left":left,"right":right,"clips":maps,"revision":rev,"dry_run":dry,"no_history":dry}),
    )
}
fn duplicate(s: &mut Session, a: &Value) -> Result<Value, String> {
    let (original, k, rev, dry) = args(s, a)?;
    let d = k.delta(
        a["delta_frames"]
            .as_i64()
            .ok_or("delta_frames must be a signed integer")?,
    )?;
    let by = index(&s.project)?;
    let mut copy = original.clone();
    let sound_members = s
        .project
        .editorial
        .av_links
        .values()
        .flat_map(|g| &g.members)
        .filter(|m| !m.picture)
        .map(|m| m.clip_id.as_str())
        .collect::<HashSet<_>>();
    for m in &mut copy.members {
        m.change("move", d, k)?;
        lock_and_check(&s.project, &by, m, k)?;
        let (track, _) = by[m.clip_id.as_str()];
        let next = occupancy::Occupied::member(m, k)?;
        for c in &track.clips {
            let old = occupancy::Occupied::clip(
                &s.project,
                c,
                sound_members.contains(c.id.as_str()),
                !m.picture,
            )?;
            if next.picture_overlap(old) {
                return Err(format!(
                    "linked duplicate overlaps existing material on '{}'",
                    track.id
                ));
            }
            if next.sound_overlap(old) {
                return Err(format!(
                    "linked duplicate overlaps existing audible samples on '{}'",
                    track.id
                ));
            }
        }
    }
    let mut candidate = s.project.clone();
    let id = candidate.gen_id("avlink");
    let mut map = vec![];
    for m in &mut copy.members {
        let (ti, ci) = location(&candidate, m)?;
        let old = m.clip_id.clone();
        let fresh = candidate.gen_id("clip");
        m.clip_id = fresh.clone();
        let mut c = (*candidate.tracks[ti].clips[ci]).clone();
        c.id = fresh;
        c.name = None;
        assign(&mut c, m, k)?;
        candidate.tracks[ti].clips.push(Arc::new(c));
        candidate.grade_scopes.copy_binding(&old, &m.clip_id);
        map.push(json!({"source_clip_id":old,"clip_id":m.clip_id,"track_id":m.track_id}));
    }
    candidate
        .editorial
        .av_links
        .insert(id.clone(), copy.clone());
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    if !dry {
        s.project = candidate;
    }
    Ok(
        json!({"group_id":id,"group":copy,"clips":map,"revision":rev,"dry_run":dry,"no_history":dry}),
    )
}
fn delete(s: &mut Session, a: &Value) -> Result<Value, String> {
    let (original, k, rev, dry) = args(s, a)?;
    let id = str_arg(a, "group_id")?;
    let by = index(&s.project)?;
    let mut removed = vec![];
    for m in &original.members {
        lock_and_check(&s.project, &by, m, k)?;
        removed.push(m.clip_id.clone());
    }
    let mut candidate = s.project.clone();
    for t in &mut candidate.tracks {
        t.clips.retain(|c| !removed.contains(&c.id));
    }
    candidate.editorial.av_links.remove(id);
    // Grade membership is owned by the project. Clear it in the candidate
    // without touching process-global tracker state during dry runs.
    candidate.grade_scopes.remove_clips(&removed);
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    if !dry {
        s.project = candidate;
    }
    Ok(
        json!({"group_id":id,"removed_clip_ids":removed,"revision":rev,"dry_run":dry,"no_history":dry}),
    )
}
pub fn commands() -> Vec<Command> {
    let common = || {
        vec![
            ("group_id", s("linked group")),
            ("dry_run", json!({"type":"boolean"})),
            ("expect_revision", s("optimistic revision from preview")),
        ]
    };
    let mut split_args = common();
    split_args.push(("cut_frame", json!({"type":"integer","minimum":0})));
    let mut duplicate_args = common();
    duplicate_args.push(("delta_frames", json!({"type":"integer"})));
    vec![
        Command{name:"split_linked_av",description:"Razor-cut a complete A/V link group at an exact timeline frame with preserved source samples and stable left IDs. Every member must cover the cut; creates new right clips and group together. Rejects temporal appearance and unsupported shared bindings.",mutates:true,schema:obj(split_args,&["group_id","cut_frame"]),run:split},
        Command{name:"duplicate_linked_av",description:"Copy an entire linked A/V group by a signed frame displacement, preserving its independent source offsets. Returns a new group and new clip IDs; refuses locked or occupied destination ranges.",mutates:true,schema:obj(duplicate_args,&["group_id","delta_frames"]),run:duplicate},
        Command{name:"delete_linked_av",description:"Lift every clip in a persistent A/V group atomically, leaving timeline gaps and unrelated clips in place. Refuses locked or unsupported live bindings; supports dry-run and revision guards.",mutates:true,schema:obj(common(),&["group_id"]),run:delete},
    ]
}
