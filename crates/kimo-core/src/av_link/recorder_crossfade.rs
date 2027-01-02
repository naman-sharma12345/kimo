//! Exact source-handle crossfade for adjacent reviewed native managed reels.
//! Persist the transition independently of both committed recipes. Rendering
//! creates a straight native source view only, with a record-sample envelope;
//! neither picture timing nor native source origins on the real clips change.
use super::multicam_range as mc;
use super::*;
use std::collections::BTreeSet;

const MAX_TRANSITIONS: usize = 32;
const MAX_SAMPLES: u64 = 96_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Law {
    Linear,
    EqualPower,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RolePair {
    left_role: String,
    right_role: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    left_multicam_id: String,
    right_multicam_id: String,
    before_samples: u64,
    after_samples: u64,
    law: Law,
    role_pairs: Vec<RolePair>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    left_clip_id: String,
    right_clip_id: String,
    left_clip_sha256: String,
    right_clip_sha256: String,
    left_source_rate: u32,
    right_source_rate: u32,
    left_native_source_in: u64,
    left_native_source_out: u64,
    right_native_source_in: u64,
    right_native_source_out: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeRecorderCrossfade {
    request: Request,
    left_track_id: String,
    right_track_id: String,
    cut_sample: u64,
    pairs: Vec<Pair>,
}
#[derive(Clone, Copy)]
pub(crate) struct Envelope {
    lo: u64,
    hi: u64,
    law: Law,
    incoming: bool,
}
impl Envelope {
    pub(crate) fn gain(self, sample: usize) -> f32 {
        let sample = sample as u64;
        if sample < self.lo || sample >= self.hi {
            return 1.;
        }
        let u = (sample - self.lo) as f64 / (self.hi - self.lo) as f64;
        match (self.law, self.incoming) {
            (Law::Linear, true) => u as f32,
            (Law::Linear, false) => (1. - u) as f32,
            (Law::EqualPower, true) => (std::f64::consts::FRAC_PI_2 * u).sin() as f32,
            (Law::EqualPower, false) => (std::f64::consts::FRAC_PI_2 * u).cos() as f32,
        }
    }
}
impl NativeRecorderCrossfade {
    fn window(&self) -> Result<(u64, u64), String> {
        Ok((
            self.cut_sample
                .checked_sub(self.request.before_samples)
                .ok_or("crossfade before record zero")?,
            self.cut_sample
                .checked_add(self.request.after_samples)
                .ok_or("crossfade record window overflow")?,
        ))
    }
}
fn digest(c: &Clip) -> Result<String, String> {
    Ok(crate::deps::sha256_hex(
        &serde_json::to_vec(c).map_err(|e| e.to_string())?,
    ))
}
fn source(c: &Clip) -> Result<&str, String> {
    match &c.source {
        Source::Media { asset } => Ok(asset),
        _ => Err("managed recorder crossfade requires original media".into()),
    }
}
fn native_count(c: &Clip) -> Result<(u64, u64, u32), String> {
    let cert = c
        .audio
        .native_pcm_clock
        .as_ref()
        .ok_or("managed recorder crossfade requires native WAVE certificate")?;
    let first =
        crate::audio::native_pcm::samples(c.in_point, cert.rate).map_err(|e| e.to_string())?;
    let count = crate::audio::native_pcm::samples(c.duration, 48000)
        .map_err(|e| e.to_string())?
        .checked_mul(u64::from(cert.rate) / 48000)
        .ok_or("crossfade source count overflow")?;
    Ok((
        first,
        first
            .checked_add(count)
            .ok_or("crossfade native end overflow")?,
        cert.rate,
    ))
}
fn effective(c: &Clip, before: u64, after: u64, incoming: bool) -> Result<Clip, String> {
    let (first, exclusive, rate) = native_count(c)?;
    let count = crate::audio::native_pcm::samples(c.duration, 48000).map_err(|e| e.to_string())?;
    let start = crate::audio::native_pcm::samples(c.start, 48000).map_err(|e| e.to_string())?;
    let extra = if incoming { before } else { after };
    let new_start = if incoming {
        start
            .checked_sub(before)
            .ok_or("crossfade incoming precedes program zero")?
    } else {
        start
    };
    let delta = extra
        .checked_mul(u64::from(rate) / 48000)
        .ok_or("crossfade native handle overflow")?;
    let new_first = if incoming {
        first
            .checked_sub(delta)
            .ok_or("crossfade needs actual leading native source handle")?
    } else {
        first
    };
    let new_exclusive = if incoming {
        exclusive
    } else {
        exclusive
            .checked_add(delta)
            .ok_or("crossfade outgoing handle overflow")?
    };
    let cert = c.audio.native_pcm_clock.as_ref().unwrap();
    revision_merge::sealed_sources::NativeExtent {
        rate,
        first: new_first,
        exclusive: new_exclusive,
        expected: Some(cert.clone()),
    }
    .check_clock(cert)?;
    let mut q = c.clone();
    q.start = new_start as f64 / 48000.;
    q.duration = count
        .checked_add(extra)
        .ok_or("crossfade record length overflow")? as f64
        / 48000.;
    q.in_point = new_first as f64 / f64::from(rate);
    if native_count(&q)? != (new_first, new_exclusive, rate)
        || crate::audio::native_pcm::samples(q.start, 48000).map_err(|e| e.to_string())?
            != new_start
    {
        return Err("crossfade could not project exact native view".into());
    }
    Ok(q)
}
fn extend(ext: &mut mc::VerifiedExtents, c: &Clip) -> Result<(), String> {
    let (first, exclusive, rate) = native_count(c)?;
    revision_merge::sealed_sources::add_native(
        &mut ext.native,
        source(c)?.to_owned(),
        revision_merge::sealed_sources::NativeExtent {
            rate,
            first,
            exclusive,
            expected: c.audio.native_pcm_clock.clone(),
        },
    )
}
fn merge_extents(to: &mut mc::VerifiedExtents, from: mc::VerifiedExtents) -> Result<(), String> {
    for (key, end) in from.packet {
        let e = to.packet.entry(key).or_default();
        *e = (*e).max(end);
    }
    for (asset, e) in from.native {
        revision_merge::sealed_sources::add_native(&mut to.native, asset, e)?;
    }
    Ok(())
}
fn profile(
    p: &Project,
    r: &Request,
) -> Result<(NativeRecorderCrossfade, mc::VerifiedExtents), String> {
    let total = r
        .before_samples
        .checked_add(r.after_samples)
        .ok_or("crossfade length overflow")?;
    if total < 2 || total > MAX_SAMPLES || r.left_multicam_id == r.right_multicam_id {
        return Err(
            "managed recorder crossfade needs two distinct reels and 2..96000 record samples"
                .into(),
        );
    }
    if !p.hooks.is_empty()
        || p.surround_mix.is_some()
        || p.master_speech_level != 0.
        || p.tracks.iter().any(|t| t.solo)
    {
        return Err("managed recorder crossfade refuses live hooks, solo, surround or master speech processing".into());
    }
    let k = Clock::from_fps(p.fps)?;
    let left = mc::inspect_committed(p, &r.left_multicam_id, k)?;
    let right = mc::inspect_committed(p, &r.right_multicam_id, k)?;
    if left.end != right.start || left.index + 1 != right.index {
        return Err("managed recorder crossfade requires adjacent butt-cut live reels in adjacent track-order slots".into());
    }
    let lt = &p.tracks[left.index];
    let rt = &p.tracks[right.index];
    if [lt, rt]
        .into_iter()
        .any(|t| t.locked || t.muted || p.track_mix.contains_key(&t.id))
    {
        return Err(
            "managed recorder crossfade requires unlocked unmuted unprocessed reel tracks".into(),
        );
    }
    let (la, cut) = mc::audio_bounds(k, left.start, left.end)?;
    let (rcut, rb) = mc::audio_bounds(k, right.start, right.end)?;
    if cut != rcut {
        return Err("managed recorder crossfade record sample seam disagreement".into());
    }
    let cut = u64::try_from(cut / k.sample).map_err(|_| "negative crossfade seam")?;
    if r.before_samples > cut - (la / k.sample) as u64
        || r.after_samples > (rb / k.sample) as u64 - cut
    {
        return Err(
            "managed recorder crossfade window must fit inside the two original reel spans".into(),
        );
    }
    if left.audio.is_empty()
        || r.role_pairs.len() != left.audio.len()
        || r.role_pairs.len() != right.audio.len()
    {
        return Err(
            "managed recorder crossfade must explicitly pair every recorder role exactly once"
                .into(),
        );
    }
    let roles = |x: &mc::Existing<'_>| -> Result<BTreeMap<String, Arc<Clip>>, String> {
        let mut roles = BTreeMap::new();
        for ((_, c), (_, angle)) in x.audio.iter().zip(mc::audio_keys(x.g)?) {
            let name = x.g.angles[angle]
                .name
                .clone()
                .ok_or("missing native recorder role")?;
            if c.audio.native_pcm_clock.is_none() || roles.insert(name, Arc::clone(c)).is_some() {
                return Err(
                    "managed recorder crossfade requires unique native certified roles".into(),
                );
            }
        }
        Ok(roles)
    };
    use std::sync::Arc;
    let left_roles = roles(&left)?;
    let right_roles = roles(&right)?;
    let mut seen_l = BTreeSet::new();
    let mut seen_r = BTreeSet::new();
    let mut pairs = vec![];
    let mut ext = left.extents;
    merge_extents(&mut ext, right.extents)?;
    for pair in &r.role_pairs {
        crate::guard::check();
        if !seen_l.insert(&pair.left_role) || !seen_r.insert(&pair.right_role) {
            return Err("managed recorder crossfade duplicate role pairing".into());
        }
        let l = left_roles
            .get(&pair.left_role)
            .ok_or("unknown left recorder role")?;
        let rr = right_roles
            .get(&pair.right_role)
            .ok_or("unknown right recorder role")?;
        let mut scope = p.clone();
        mc::audit_clips(p, &r.left_multicam_id, &[l.as_ref()], &mut scope)?;
        mc::audit_clips(p, &r.right_multicam_id, &[rr.as_ref()], &mut scope)?;
        source_patch::static_appearance(p, l)?;
        source_patch::static_appearance(p, rr)?;
        if l.audio.fade_in_offset != 0.
            || l.audio.fade_out_offset != 0.
            || rr.audio.fade_in_offset != 0.
            || rr.audio.fade_out_offset != 0.
        {
            return Err("managed recorder crossfade refuses preexisting fade offsets".into());
        }
        let lc = l.audio.native_pcm_clock.as_ref().unwrap();
        let rc = rr.audio.native_pcm_clock.as_ref().unwrap();
        if lc.channels != rc.channels {
            return Err(
                "managed recorder crossfade needs matching native recorder channel layouts".into(),
            );
        }
        let lv = effective(l, r.before_samples, r.after_samples, false)?;
        let rv = effective(rr, r.before_samples, r.after_samples, true)?;
        extend(&mut ext, &lv)?;
        extend(&mut ext, &rv)?;
        let (li, le, lr) = native_count(&lv)?;
        let (ri, re, rrate) = native_count(&rv)?;
        pairs.push(Pair {
            left_clip_id: l.id.clone(),
            right_clip_id: rr.id.clone(),
            left_clip_sha256: digest(l)?,
            right_clip_sha256: digest(rr)?,
            left_source_rate: lr,
            right_source_rate: rrate,
            left_native_source_in: li,
            left_native_source_out: le,
            right_native_source_in: ri,
            right_native_source_out: re,
        });
    }
    let record = NativeRecorderCrossfade {
        request: r.clone(),
        left_track_id: lt.id.clone(),
        right_track_id: rt.id.clone(),
        cut_sample: cut,
        pairs,
    };
    let (lo, hi) = record.window()?;
    for (id, other) in &p.editorial.multicams {
        if id == &r.left_multicam_id || id == &r.right_multicam_id {
            continue;
        }
        if other.start < (hi as f64 / 48000.) && other.start + other.duration > (lo as f64 / 48000.)
        {
            // A legacy owned reel is not silently treated as harmless.
            if let (Ok(a), Ok(b)) = (
                mc::af(k, other.start),
                mc::af(k, other.start + other.duration),
            ) {
                let (a, b) = mc::audio_bounds(k, a, b)?;
                if b / k.sample <= lo as i64 || a / k.sample >= hi as i64 {
                    continue;
                }
            }
            return Err("managed recorder crossfade overlaps another managed reel".into());
        }
    }
    Ok((record, ext))
}
pub(crate) fn has(p: &Project) -> bool {
    !p.editorial.managed_recorder_crossfades.is_empty()
}
pub(crate) fn validate(p: &Project) -> Result<(), String> {
    if !has(p) {
        return Ok(());
    }
    if p.editorial.managed_recorder_crossfades.len() > MAX_TRANSITIONS {
        return Err("managed recorder crossfade count limit".into());
    }
    let mut reels = BTreeSet::new();
    let mut windows = vec![];
    for (id, x) in &p.editorial.managed_recorder_crossfades {
        crate::guard::check();
        if id.is_empty()
            || !reels.insert(&x.request.left_multicam_id)
            || !reels.insert(&x.request.right_multicam_id)
        {
            return Err("managed recorder crossfade requires disjoint reel owners; clear existing transition first".into());
        }
        let (expected, _) = profile(p, &x.request).map_err(|e| {
            format!("managed recorder crossfade '{id}' is stale or unsafe; clear/review first: {e}")
        })?;
        if &expected != x {
            return Err(format!(
                "managed recorder crossfade '{id}' source or owner state changed; clear/review first"
            ));
        }
        let (lo, hi) = x.window()?;
        if windows.iter().any(|&(a, b)| a < hi && b > lo) {
            return Err("managed recorder crossfade transition intervals overlap".into());
        }
        windows.push((lo, hi));
    }
    Ok(())
}
pub(crate) fn view(p: &Project, c: &Clip) -> Result<Option<(Clip, Envelope)>, String> {
    for x in p.editorial.managed_recorder_crossfades.values() {
        for pair in &x.pairs {
            let incoming = c.id == pair.right_clip_id;
            if incoming || c.id == pair.left_clip_id {
                let d = if incoming {
                    &pair.right_clip_sha256
                } else {
                    &pair.left_clip_sha256
                };
                if &digest(c)? != d {
                    return Err("managed recorder crossfade clip source state is stale".into());
                }
                let (lo, hi) = x.window()?;
                return Ok(Some((
                    effective(
                        c,
                        x.request.before_samples,
                        x.request.after_samples,
                        incoming,
                    )?,
                    Envelope {
                        lo,
                        hi,
                        law: x.request.law,
                        incoming,
                    },
                )));
            }
        }
    }
    Ok(None)
}

fn run(s: &mut Session, a: &Value, apply: bool) -> Result<Value, String> {
    let mut q = a.clone();
    if apply {
        q.as_object_mut()
            .ok_or("crossfade request object required")?
            .remove("expected_plan_sha256");
    }
    let r: Request = serde_json::from_value(q)
        .map_err(|e| format!("invalid managed recorder crossfade: {e}"))?;
    let p = &s.project;
    super::validate(p)?;
    crate::media_pins::validate(p)?;
    let hash = crate::sequence::plan_state::digest(p, &r, b"kimo-managed-recorder-crossfade-v1")?;
    if apply && str_arg(a, "expected_plan_sha256")? != hash {
        return Err("stale managed recorder crossfade plan; preview again".into());
    }
    let (record, ext) = profile(p, &r)?;
    let mut candidate = p.clone();
    let mut used = mc::reserve_ids(p)?;
    used.extend(p.editorial.managed_recorder_crossfades.keys().cloned());
    let id = multicam_assembly::id(&mut candidate, &mut used, "recorderxfade")?;
    candidate
        .editorial
        .managed_recorder_crossfades
        .insert(id.clone(), record.clone());
    super::validate(&candidate)?;
    crate::sequence::validate_snapshot(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    let proof = mc::prove_native_extents(p, &ext, Clock::from_fps(p.fps)?)?;
    proof.verify_live(p)?;
    let (lo, hi) = record.window()?;
    if apply {
        s.project = candidate;
        s.audio_decode_cache.clear();
    }
    Ok(
        json!({"applied":apply,"no_history":!apply,"plan_sha256":hash,"crossfade_id":id,
        "cut_sample":record.cut_sample,"record_in_sample":lo,"record_out_sample":hi,
        "transition":record,"verified_original_bytes":proof.total_bytes,
        "picture_and_committed_recipe_unchanged":true,"envelope":"half_open_integer_record_samples_v1"}),
    )
}
fn clear(s: &mut Session, a: &Value) -> Result<Value, String> {
    let id = str_arg(a, "crossfade_id")?;
    let mut p = s.project.clone();
    p.editorial
        .managed_recorder_crossfades
        .remove(id)
        .ok_or("unknown managed recorder crossfade")?;
    super::validate(&p)?;
    crate::sequence::validate_snapshot(&p)?;
    s.project = p;
    s.audio_decode_cache.clear();
    Ok(json!({"cleared":id,"picture_and_committed_recipe_unchanged":true}))
}
pub(super) fn commands() -> Vec<Command> {
    let fields = || {
        vec![
            (
                "left_multicam_id",
                s("existing outgoing adjacent native managed reel"),
            ),
            (
                "right_multicam_id",
                s("existing incoming adjacent native managed reel"),
            ),
            (
                "before_samples",
                json!({"type":"integer","minimum":0,"maximum":96000}),
            ),
            (
                "after_samples",
                json!({"type":"integer","minimum":0,"maximum":96000}),
            ),
            (
                "law",
                json!({"type":"string","enum":["linear","equal_power"]}),
            ),
            (
                "role_pairs",
                json!({"type":"array","minItems":1,"maxItems":16,"items":{"type":"object","additionalProperties":false,"required":["left_role","right_role"],"properties":{"left_role":{"type":"string"},"right_role":{"type":"string"}}}}),
            ),
        ]
    };
    let names = [
        "left_multicam_id",
        "right_multicam_id",
        "before_samples",
        "after_samples",
        "law",
        "role_pairs",
    ];
    let mut commit = fields();
    commit.push((
        "expected_plan_sha256",
        s("exact reviewed transition plan digest"),
    ));
    vec![
        Command {
            name: "plan_managed_recorder_crossfade",
            description: "Plan a true native source-handle sound crossfade between adjacent live managed reels, with picture and fixed original recorder geometry unchanged.",
            mutates: false,
            schema: obj(fields(), &names),
            run: |s, a| run(s, a, false),
        },
        Command {
            name: "apply_managed_recorder_crossfade",
            description: "Apply the reviewed native recorder source-handle crossfade, preserving committed reel geometry and exact independent recorder source sample phase.",
            mutates: true,
            schema: obj(
                commit,
                &[
                    "left_multicam_id",
                    "right_multicam_id",
                    "before_samples",
                    "after_samples",
                    "law",
                    "role_pairs",
                    "expected_plan_sha256",
                ],
            ),
            run: |s, a| run(s, a, true),
        },
        Command {
            name: "clear_managed_recorder_crossfade",
            description: "Clear one managed recorder crossfade and restore the original hard-cut sound without moving either committed reel.",
            mutates: true,
            schema: obj(
                vec![(
                    "crossfade_id",
                    s("existing native recorder crossfade identity"),
                )],
                &["crossfade_id"],
            ),
            run: clear,
        },
    ]
}
