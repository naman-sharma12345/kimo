//! Reviewed assembly of a staggered multicamera dailies edit from explicit
//! native frame/sample anchors. No inferred LTC phase or camera sync;
//! a calibrated/editor-reviewed source mapping is an explicit input.
use super::*;
use crate::{
    editorial::Multicam,
    keyframe::Prop,
    model::{Audio, Track},
};
use std::sync::Arc;

const MAX_SEGMENTS: usize = 4096;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Camera {
    role: String,
    asset_id: String,
    record_in_frame: i64,
    record_out_frame: i64,
    source_in_frame: i64,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RecorderClock {
    LegacyPcm48,
    NativeWave,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recorder {
    role: String,
    asset_id: String,
    source_in_sample: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_clock: Option<RecorderClock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_rate_hz: Option<u32>,
}
impl Recorder {
    fn native_rate(&self) -> Result<Option<u32>, String> {
        match (self.source_clock,self.source_rate_hz) {
            (None|Some(RecorderClock::LegacyPcm48),None)=>Ok(None),
            (Some(RecorderClock::NativeWave),Some(rate @ (48000|96000)))=>Ok(Some(rate)),
            _=>Err("native_wave recorder needs explicit source_rate_hz 48000 or 96000; legacy_pcm48 has no alternate source rate".into()),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    angle: usize,
    record_in_frame: i64,
    record_out_frame: i64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    record_in_frame: i64,
    record_out_frame: i64,
    cameras: Vec<Camera>,
    sound: Vec<Recorder>,
    picture_segments: Vec<Segment>,
}
fn role_valid(r: &str) -> bool {
    !r.is_empty()
        && r.len() <= 64
        && r.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}
fn request(a: &Value, apply: bool) -> Result<Request, String> {
    let mut raw = a.clone();
    if apply {
        raw.as_object_mut()
            .ok_or("native multicam request must be an object")?
            .remove("expected_plan_sha256");
    }
    let r: Request = serde_json::from_value(raw)
        .map_err(|e| format!("invalid native multicam assembly request: {e}"))?;
    if r.record_in_frame < 0
        || r.record_out_frame <= r.record_in_frame
        || !(2..=8).contains(&r.cameras.len())
        || !(1..=4).contains(&r.sound.len())
        || !(1..=MAX_SEGMENTS).contains(&r.picture_segments.len())
    {
        return Err("native multicam needs a positive half-open group, 2..8 camera takes, 1..4 fixed recorders and 1..4096 explicit picture segments".into());
    }
    let mut roles = HashSet::new();
    for role in r
        .cameras
        .iter()
        .map(|c| &c.role)
        .chain(r.sound.iter().map(|c| &c.role))
    {
        if !role_valid(role) || !roles.insert(role) {
            return Err(
                "native multicam needs distinct 1..64 safe ASCII camera/recorder roles".into(),
            );
        }
    }
    for c in &r.cameras {
        if c.record_in_frame < 0
            || c.record_out_frame <= c.record_in_frame
            || c.record_in_frame >= r.record_out_frame
            || c.record_out_frame <= r.record_in_frame
            || c.source_in_frame < 0
            || c.asset_id.is_empty()
        {
            return Err("camera availability needs an exact positive frame range overlapping the group and nonnegative native source origin".into());
        }
    }
    if r.sound
        .iter()
        .any(|c| c.source_in_sample < 0 || c.asset_id.is_empty())
    {
        return Err("recorder needs nonnegative reviewed native sample origin".into());
    }
    for c in &r.sound {
        c.native_rate()?;
    }
    let mut at = r.record_in_frame;
    let mut previous = None;
    for s in &r.picture_segments {
        let angle = r
            .cameras
            .get(s.angle)
            .ok_or("picture segment selects an unknown camera take")?;
        if s.record_in_frame != at
            || s.record_out_frame <= at
            || s.record_out_frame > r.record_out_frame
            || previous == Some(s.angle)
        {
            return Err("native multicam picture segments must be contiguous ordered full group coverage without redundant same-angle cuts".into());
        }
        if s.record_in_frame < angle.record_in_frame || s.record_out_frame > angle.record_out_frame
        {
            return Err(format!(
                "picture segment exceeds camera '{}' available native frame range",
                angle.role
            ));
        }
        at = s.record_out_frame;
        previous = Some(s.angle);
    }
    if at != r.record_out_frame {
        return Err(
            "native multicam picture coverage does not reach the exclusive group end".into(),
        );
    }
    Ok(r)
}

pub(super) fn id(p: &mut Project, used: &mut HashSet<String>, prefix: &str) -> Result<String, String> {
    let n = p.next_id;
    let id = format!("{prefix}{n}");
    if !used.insert(id.clone()) {
        return Err(format!("native multicam identity collision: {id}"));
    }
    p.next_id = n
        .checked_add(1)
        .ok_or("native multicam identity counter exhausted")?;
    Ok(id)
}
fn clip(
    id: String,
    asset: &str,
    role: &str,
    start: f64,
    duration: f64,
    source: f64,
    picture: bool,
) -> Clip {
    // Same explicit, unprocessed media defaults as a normal new clip. The
    // hidden angle recipe retains its reviewed source role; live projected
    // clips have independent stable IDs and no ambiguous named alias.
    let mut props = crate::model::default_props();
    let mut audio = Audio::default();
    audio.mute = picture;
    if !picture {
        props.insert("audio_only".into(), Prop::new(1.));
        props.insert("opacity".into(), Prop::new(0.));
    }
    Clip {
        id,
        source: Source::Media {
            asset: asset.into(),
        },
        start,
        duration,
        in_point: source,
        speed: 1.,
        speed_curve: None,
        analytic_speed_curve: None,
        time_remap: None,
        speed_blend: Default::default(),
        props,
        effects: vec![],
        grade_graph: None,
        blend: "normal".into(),
        mask: None,
        time_mode: TimeMode::Normal,
        reverse_picture: None, native_vfr_timewarp: None,
        corners: None,
        audio,
        motion_blur: 0.,
        echo: None,
        motion_path: None,
        posterize_fps: 0.,
        text_fx: None,
        transition_in: None,
        parent: None,
        inherit: Default::default(),
        name: Some(role.into()),
        role: None,
        tags: vec![],
    }
}
fn record_asset<'a>(p: &'a Project, id: &str) -> Result<&'a crate::model::Asset, String> {
    let a = p.assets.get(id).ok_or("unknown original multicam asset")?;
    if !p.editorial.pinned_media.contains_key(id) {
        return Err(format!(
            "native multicam original '{id}' needs its reviewed full pin"
        ));
    }
    Ok(a)
}
fn frame_tick(k: Clock, f: i64) -> Result<i64, String> {
    Clock::checked(k.delta(f)?)
}
fn sample_tick(k: Clock, s: i64) -> Result<i64, String> {
    Clock::checked(
        s.checked_mul(k.sample)
            .ok_or("native sample coordinate overflow")?,
    )
}
fn check_extent(a: &crate::model::Asset, end: f64) -> Result<(), String> {
    if !a.duration.is_finite() || a.duration <= 0. || end > a.duration + 1e-6 {
        return Err(format!(
            "native multicam original '{}' has insufficient declared source handles",
            a.id
        ));
    }
    Ok(())
}

fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let r = request(a, apply)?;
    let p = &s.project;
    validate(p)?;
    sequence_guard(p)?;
    if !p.hooks.is_empty() || p.tracks.iter().any(|t| t.solo) || p.surround_mix.is_some() {
        return Err("native multicam assembly needs no live hooks, active solo or existing surround routing; review ordinary stereo dailies first".into());
    }
    let k = Clock::from_fps(p.fps)?;
    let plan = crate::sequence::plan_state::digest(p, &r, b"kimo-native-multicam-assembly-v1")?;
    if apply && str_arg(a, "expected_plan_sha256")? != plan {
        return Err("stale native multicam assembly plan; review again".into());
    }
    let start = frame_tick(k, r.record_in_frame)?;
    let end = frame_tick(k, r.record_out_frame)?;
    let (audio_in, audio_out) =
        multicam_range::audio_bounds(k, r.record_in_frame, r.record_out_frame)?;
    let audio_count = (audio_out - audio_in) / k.sample;
    let mut candidate = p.clone();
    let mut used = multicam_range::reserve_ids(p)?;
    let gid = id(&mut candidate, &mut used, "multicam")?;
    let tid = id(&mut candidate, &mut used, "track")?;
    let mut angles = vec![];
    let mut ext = multicam_range::VerifiedExtents::default();
    let mut camera_rows = vec![];
    for c in &r.cameras {
        crate::guard::check();
        let a = record_asset(p, &c.asset_id)?;
        if crate::render::original_vfr::has_binding(p, &c.asset_id) {
            return Err("native multicam assembly needs CFR picture; conform registered native VFR original explicitly".into());
        }
        if a.width == 0 || a.height == 0 || (a.fps - p.fps).abs() > 1e-10 {
            return Err("native multicam camera original must have matching native CFR picture rate; conform mixed rates first".into());
        }
        let ci = frame_tick(k, c.record_in_frame)?;
        let co = frame_tick(k, c.record_out_frame)?;
        let src = frame_tick(k, c.source_in_frame)?;
        let stop = Clock::add(src, co - ci)?;
        check_extent(a, k.seconds(stop))?;
        let e = ext.packet.entry((c.asset_id.clone(), true)).or_default();
        *e = (*e).max(stop / k.frame);
        let cid = id(&mut candidate, &mut used, "clip")?;
        angles.push(clip(
            cid.clone(),
            &c.asset_id,
            &c.role,
            k.seconds(ci),
            k.seconds(co - ci),
            k.seconds(src),
            true,
        ));
        camera_rows.push(json!({"role":c.role,"angle":angles.len()-1,"recipe_clip_id":cid,"asset_id":c.asset_id,
            "record_in_frame":c.record_in_frame,"record_out_frame":c.record_out_frame,"source_in_frame":c.source_in_frame,
            "source_out_frame":stop/k.frame}));
    }
    let first_sound = angles.len();
    let mut sound_rows = vec![];
    for c in &r.sound {
        crate::guard::check();
        let a = record_asset(p, &c.asset_id)?;
        if a.width != 0 || a.height != 0 || a.fps != 0. {
            return Err(
                "fixed native recorder must be a separate audio-only original asset".into(),
            );
        }
        let rate = c.native_rate()?;
        let (source_seconds, source_out) = if let Some(rate) = rate {
            let first =
                u64::try_from(c.source_in_sample).map_err(|_| "negative native source sample")?;
            let count = u64::try_from(audio_count)
                .map_err(|_| "negative record sound count")?
                .checked_mul(u64::from(rate) / 48000)
                .ok_or("native recorder extent overflow")?;
            let stop = first
                .checked_add(count)
                .ok_or("native recorder extent overflow")?;
            check_extent(a, stop as f64 / f64::from(rate))?;
            revision_merge::sealed_sources::add_native(
                &mut ext.native,
                c.asset_id.clone(),
                revision_merge::sealed_sources::NativeExtent {
                    rate,
                    first,
                    exclusive: stop,
                    expected: None,
                },
            )?;
            (first as f64 / f64::from(rate), stop)
        } else {
            let src = sample_tick(k, c.source_in_sample)?;
            let stop = Clock::add(src, audio_out - audio_in)?;
            check_extent(a, k.seconds(stop))?;
            let e = ext.packet.entry((c.asset_id.clone(), false)).or_default();
            *e = (*e).max(stop / k.sample);
            (
                k.seconds(src),
                u64::try_from(stop / k.sample).map_err(|_| "negative recorder sample")?,
            )
        };
        let cid = id(&mut candidate, &mut used, "clip")?;
        angles.push(clip(
            cid.clone(),
            &c.asset_id,
            &c.role,
            k.seconds(audio_in),
            k.seconds(audio_out - audio_in),
            source_seconds,
            false,
        ));
        let mut row = json!({"role":c.role,"angle":angles.len()-1,"recipe_clip_id":cid,"asset_id":c.asset_id,
            "record_in_sample":audio_in/k.sample,"record_out_sample":audio_out/k.sample,
            "source_in_sample":c.source_in_sample,"source_out_sample":source_out});
        if let Some(rate) = rate {
            row["source_clock"] = json!("native_wave");
            row["source_rate_hz"] = json!(rate);
        }
        sound_rows.push(row);
    }
    // One immutable strict proof for all planned source roles, including the
    // certificate of each explicitly requested native recorder. The actual
    // generated recipe below must reproduce these exact extents before apply.
    let proof = multicam_range::prove_native_extents(p, &ext, k)?;
    for (i, c) in r.sound.iter().enumerate() {
        if c.native_rate()?.is_some() {
            let clock = proof
                .native_clocks
                .get(&c.asset_id)
                .ok_or("missing reviewed native recorder certificate")?
                .clone();
            angles[first_sound + i].audio.native_pcm_clock = Some(clock.clone());
            ext.native
                .get_mut(&c.asset_id)
                .ok_or("missing reviewed native recorder extent")?
                .expected = Some(clock.clone());
            sound_rows[i]["native_pcm_clock"] = json!(clock);
        }
    }
    let mut g = Multicam {
        grid_fps: Some(p.fps),
        generated_ids: Default::default(),
        generated_digest: None,
        track_id: tid.clone(),
        native_audio_angles: (first_sound..angles.len()).collect(),
        retained_camera_availability: false,
        angles,
        switches: vec![],
        audio_angle: first_sound,
        start: k.seconds(start),
        duration: k.seconds(end - start),
    };
    let mut clips = vec![];
    let mut picture_rows = vec![];
    for q in &r.picture_segments {
        crate::guard::check();
        let cid = id(&mut candidate, &mut used, "clip")?;
        let relative = k.seconds(frame_tick(k, q.record_in_frame)? - start);
        let (c, _) = multicam_range::picture_clip(
            p,
            &g,
            k,
            q.angle,
            &cid,
            q.record_in_frame,
            q.record_out_frame,
        )?;
        let src = multicam_range::af(k, c.in_point)?;
        g.switches.push((relative, q.angle));
        g.generated_ids
            .insert(multicam_range::key(relative, q.angle), cid.clone());
        picture_rows.push(json!({"clip_id":cid,"angle":q.angle,"role":r.cameras[q.angle].role,
            "record_in_frame":q.record_in_frame,"record_out_frame":q.record_out_frame,"source_in_frame":src}));
        clips.push(Arc::new(c));
    }
    for (i, (key, angle)) in multicam_range::audio_keys(&g)?.into_iter().enumerate() {
        let cid = id(&mut candidate, &mut used, "clip")?;
        let mut c = g.angles[angle].clone();
        c.id = cid.clone();
        c.name = None;
        g.generated_ids.insert(key, cid.clone());
        sound_rows[i]["clip_id"] = json!(cid);
        clips.push(Arc::new(c));
    }
    g.generated_digest = Some(multicam_range::digest(&clips)?);
    candidate.tracks.push(Track {
        id: tid.clone(),
        clips,
        locked: false,
        muted: false,
        solo: false,
        name: gid.clone(),
    });
    candidate.editorial.multicams.insert(gid.clone(), g);
    // The exact authored recipe, all currently available camera handles
    // and independently clocked recorder windows must reproduce the proof.
    let committed = multicam_range::verify_committed(&candidate, &gid, k)?;
    if committed.packet != ext.packet || committed.native != ext.native {
        return Err(
            "native multicam committed projection differs from immutable source proof".into(),
        );
    }
    validate(&candidate)?;
    crate::sequence::reconcile(p, &mut candidate, "apply_native_multicam_assembly")?;
    crate::sequence::revisions::check_discarded_bindings(p, &candidate)?;
    sequence_guard(&candidate)?;
    if candidate.tracks.len() != p.tracks.len() + 1
        || candidate.tracks.iter().zip(&p.tracks).any(|(a, b)| {
            !serde_json::to_vec(a)
                .ok()
                .zip(serde_json::to_vec(b).ok())
                .is_some_and(|(a, b)| a == b)
        })
    {
        return Err("native multicam assembly altered an unrelated track".into());
    }
    proof.verify_live(p)?;
    let report = json!({"applied":apply,"no_history":!apply,"plan_sha256":plan,"multicam_id":gid,"track_id":tid,
        "rate_num":k.num,"rate_den":k.den,"record_in_frame":r.record_in_frame,"record_out_frame":r.record_out_frame,
        "record_in_sample":audio_in/k.sample,"record_out_sample":audio_out/k.sample,"sound_samples":audio_count,
        "camera_availability":camera_rows,"picture_segments":picture_rows,"fixed_audio_clips":sound_rows,
        "native_source_proof":"private_sha256_snapshot_v1","verified_original_bytes":proof.total_bytes,
        "alignment_basis":"explicit_reviewed_frame_and_sample_anchors","automatic_sync_inferred":false,
        "unrelated_tracks_unchanged":true});
    crate::guard::check();
    if apply {
        s.project = candidate;
        s.cache = crate::render::Cache::new();
        s.fcache.clear();
        s.audio_decode_cache.clear();
    }
    Ok(report)
}
fn sequence_guard(p: &Project) -> Result<(), String> {
    crate::sequence::validate_snapshot(p)?;
    crate::guard::check_project(p, crate::guard::limits())
}
fn fields() -> Vec<(&'static str, Value)> {
    let frame = json!({"type":"integer","minimum":0});
    let role = json!({"type":"string","minLength":1,"maxLength":64});
    let camera = json!({"type":"object","additionalProperties":false,"required":["role","asset_id","record_in_frame","record_out_frame","source_in_frame"],"properties":{
        "role":role,"asset_id":s("pinned original native camera asset"),"record_in_frame":frame,"record_out_frame":frame,"source_in_frame":frame}});
    let sound = json!({"type":"object","additionalProperties":false,"required":["role","asset_id","source_in_sample"],"properties":{
         "role":role,"asset_id":s("pinned separate mono/stereo original PCM recorder"),"source_in_sample":json!({"type":"integer","minimum":0,"description":"native source sample at nearest record-in picture edge"}),
        "source_clock":json!({"type":"string","enum":["legacy_pcm48","native_wave"],"default":"legacy_pcm48","description":"native_wave explicitly requests content-bound original WAVE native PCM playback certificate"}),
        "source_rate_hz":json!({"type":"integer","enum":[48000,96000],"description":"required only for native_wave and verified against actual native sample rate"})}});
    let segment = json!({"type":"object","additionalProperties":false,"required":["angle","record_in_frame","record_out_frame"],"properties":{
        "angle":json!({"type":"integer","minimum":0,"maximum":7}),"record_in_frame":frame,"record_out_frame":frame}});
    vec![
        ("record_in_frame", frame.clone()),
        ("record_out_frame", frame),
        (
            "cameras",
            json!({"type":"array","minItems":2,"maxItems":8,"items":camera}),
        ),
        (
            "sound",
            json!({"type":"array","minItems":1,"maxItems":4,"items":sound}),
        ),
        (
            "picture_segments",
            json!({"type":"array","minItems":1,"maxItems":MAX_SEGMENTS,"items":segment}),
        ),
    ]
}
pub(super) fn commands() -> Vec<Command> {
    let required = [
        "record_in_frame",
        "record_out_frame",
        "cameras",
        "sound",
        "picture_segments",
    ];
    let mut p = obj(fields(), &required);
    p["additionalProperties"] = json!(false);
    let mut args = fields();
    args.push(("expected_plan_sha256", s("exact reviewed assembly digest")));
    let mut req = required.to_vec();
    req.push("expected_plan_sha256");
    let mut a = obj(args, &req);
    a["additionalProperties"] = json!(false);
    vec![
        Command {
            name: "plan_native_multicam_assembly",
            description: "Preview a managed dailies reel with staggered camera availability and independent fixed PCM recorder strips. Explicit exact native frame/sample anchors and complete reviewed picture switch coverage; no sync or genlock inference. Checks all pinned native source extents via private SHA snapshots and rounds absolute NTSC sound edges once on 48k grid; explicit native_wave admits actual 48/96k PCM WAVE with exact source phase and real 96k FIR handles. No mutation.",
            mutates: false,
            schema: p,
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_native_multicam_assembly",
            description: "Apply exact reviewed native multicam assembly plan in one undo. Adds one managed track preserving all existing tracks and independent fixed recorder source sample offsets. Re-angle via reviewed multicam picture range, not legacy switch rebuild.",
            mutates: true,
            schema: a,
            run: |s, a| run(s, a, true),
        },
    ]
}
