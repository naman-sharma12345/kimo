//! Studio localization from reviewed, premixed, co-timed FLOAT32 native
//! reels. This is a stem remix, never inferred separation or a claim that
//! arbitrary bus taps reconstruct an already mastered programme.
//!
//! A real stored M&E is the common source for every language version.
use super::*;
#[path="bed_shared_master.rs"]
mod shared_master;
pub(super) fn shared_master_command()->Command{shared_master::command()}

const ENC: Encoding = Encoding::Float32;
const BLOCK_FRAMES: u64 = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    dest_dir: String,
    music: CueSpec,
    effects: CueSpec,
    dialogue: CueSpec,
    #[serde(default)]
    dub_dialogue: Option<CueSpec>,
    #[serde(default)]
    original_reference: Option<CueSpec>,
    #[serde(default)]
    container: Container,
    #[serde(default = "default_mib")]
    max_output_mib: u64,
    #[serde(default)]
    me_requirements: Vec<Rule>,
    #[serde(default)]
    original_requirements: Vec<Rule>,
    #[serde(default)]
    dub_requirements: Vec<Rule>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
struct Clock {
    record_start_sample: u64,
    record_end_exclusive: u64,
    record_zero_bwf_time_reference: u64,
    bwf_time_reference: u64,
    sample_frames: u64,
}

#[derive(Deserialize)]
struct CueLineage {
    cue_index: usize,
    manifest_schema: String,
    expected_manifest_sha256: String,
    record_start_sample: u64,
    record_end_exclusive: u64,
    reel_start_sample: u64,
    bwf_time_reference: u64,
    sample_frames: u64,
    outputs: Vec<LineageMember>,
}
#[derive(Deserialize)]
struct LineageMember {
    layout: String,
    file_sha256: String,
    data_sha256: String,
}

#[derive(Deserialize)]
struct ManifestV1 {
    schema: String,
    container: String,
    encoding: Encoding,
    sample_rate: u64,
    #[serde(flatten)]
    clock: Clock,
    cues: Vec<CueLineage>,
    outputs: Vec<Value>,
    loudness_certified: bool,
    source_project_replayed: bool,
    routing_inferred: bool,
}

#[derive(Clone, Deserialize, Serialize)]
struct Member {
    layout: String,
    file: String,
    file_bytes: u64,
    data_bytes: u64,
    file_sha256: String,
    header_sha256: String,
    data_sha256: String,
}

struct Reviewed {
    root: PathBuf,
    manifest_bytes: u64,
    manifest_sha256: String,
    clock: Clock,
    rf64: bool,
    members: Vec<Member>,
}

// Validate the real reviewed W32 reel profile, including chronology and
// output identity, rather than accepting arbitrary files named stereo.wav.
fn reviewed(spec: &CueSpec, dst: &Path, roots: &mut BTreeSet<PathBuf>) -> Result<Reviewed, String> {
    if !digest(&spec.expected_manifest_sha256) {
        return Err(
            "localization requires complete reviewed lowercase reel manifest SHA256".into(),
        );
    }
    let root = directory(&spec.directory)?;
    if !roots.insert(root.clone()) || dst.starts_with(&root) || root.starts_with(dst) {
        return Err(
            "duplicate localization role directory or destination overlaps reviewed input".into(),
        );
    }
    let path = root.join("manifest.json");
    let stat = stamp(&fs::symlink_metadata(&path).map_err(io)?)?;
    let raw = read_metadata(&path, stat.0 as usize)?;
    if sha256_hex(&raw) != spec.expected_manifest_sha256 {
        return Err("reviewed localization reel manifest SHA256 mismatch".into());
    }
    let m: ManifestV1 = serde_json::from_slice(&raw)
        .map_err(|e| format!("invalid reviewed native reel manifest: {e}"))?;
    let rf64 = match m.container.as_str() {
        "RIFF" => false,
        "RF64" => true,
        _ => return Err("localization requires native RIFF or RF64 reel".into()),
    };
    let t = m.clock;
    if m.schema != "kimo.native-production-bed-reel.1"
        || m.encoding != ENC
        || m.sample_rate != RATE
        || m.loudness_certified
        || m.source_project_replayed
        || m.routing_inferred
        || t.sample_frames == 0
        || t.record_start_sample.checked_add(t.sample_frames) != Some(t.record_end_exclusive)
        || t.record_zero_bwf_time_reference
            .checked_add(t.record_start_sample)
            != Some(t.bwf_time_reference)
        || t.bwf_time_reference
            .checked_add(t.sample_frames)
            .is_none_or(|end| end > DAY)
        || !(2..=MAX_CUES).contains(&m.cues.len())
        || m.outputs.len() != 3
    {
        return Err(
            "localization requires native FLOAT32 reel v1 and exact same-day record/BWF clock"
                .into(),
        );
    }
    let mut covered = 0u64;
    for (i, c) in m.cues.iter().enumerate() {
        if c.cue_index != i
            || !matches!(
                c.manifest_schema.as_str(),
                "kimo.native-production-bed.1" | "kimo.native-production-bed.2"
            )
            || !digest(&c.expected_manifest_sha256)
            || c.reel_start_sample != covered
            || t.record_start_sample.checked_add(covered) != Some(c.record_start_sample)
            || t.bwf_time_reference.checked_add(covered) != Some(c.bwf_time_reference)
            || !(1..=MAX_COUNT).contains(&c.sample_frames)
            || c.record_start_sample.checked_add(c.sample_frames) != Some(c.record_end_exclusive)
            || c.outputs.len() != 3
            || !c.outputs.iter().zip(LAYOUTS).all(|(o, (l, _, _))| {
                o.layout == l && digest(&o.file_sha256) && digest(&o.data_sha256)
            })
        {
            return Err("localization reviewed reel has contradictory native cue lineage".into());
        }
        covered = covered
            .checked_add(c.sample_frames)
            .ok_or("localization cue extent overflow")?;
    }
    if covered != t.sample_frames {
        return Err("localization reviewed cue lineage does not fill reel".into());
    }
    let mut members = Vec::with_capacity(3);
    for (idx, row) in m.outputs.into_iter().enumerate() {
        let (layout, names, mask) = LAYOUTS[idx];
        let member: Member = serde_json::from_value(row.clone())
            .map_err(|e| format!("invalid reviewed reel member identity: {e}"))?;
        let data = data_size(t.sample_frames, names.len(), ENC)?;
        if member.layout != layout
            || member.file != format!("{layout}.wav")
            || row["encoding"] != json!("float32")
            || row["container"] != json!(m.container)
            || row["channel_mask"] != json!(mask)
            || row["sample_rate"] != json!(RATE)
            || row["sample_frames"] != json!(t.sample_frames)
            || row["bwf_time_reference"] != json!(t.bwf_time_reference)
            || !row["speakers"].as_array().is_some_and(|v| {
                v.len() == names.len()
                    && v.iter()
                        .zip(names)
                        .all(|(s, n)| s["speaker"].as_str() == Some(*n))
            })
            || member.data_bytes != data
            || member.file_bytes != data + head_len(ENC, rf64)
            || !digest(&member.file_sha256)
            || !digest(&member.header_sha256)
            || !digest(&member.data_sha256)
        {
            return Err("reviewed localization reel member contradicts FLOAT32 layout, clock, sample extent or identity".into());
        }
        members.push(member);
    }
    Ok(Reviewed {
        root,
        manifest_bytes: stat.0,
        manifest_sha256: spec.expected_manifest_sha256.clone(),
        clock: t,
        rf64,
        members,
    })
}

fn rehash(r: &Reviewed) -> Result<(), String> {
    for m in &r.members {
        hash_reel(&r.root.join(&m.file), m.file_bytes, &m.file_sha256)
            .map_err(|e| format!("reviewed localization source changed: {e}"))?;
    }
    copy_hash(
        &r.root.join("manifest.json"),
        None,
        &r.manifest_sha256,
        Some(r.manifest_bytes),
    )?;
    if directory(
        r.root
            .to_str()
            .ok_or("invalid reviewed localization path")?,
    )? != r.root
    {
        return Err("reviewed localization source directory changed".into());
    }
    Ok(())
}

fn from_actual(o: &Output) -> Member {
    Member {
        layout: o.layout.clone(),
        file: o.file.clone(),
        file_bytes: o.file_bytes,
        data_bytes: o.data_bytes,
        file_sha256: o.file_sha256.clone(),
        header_sha256: o.header_sha256.clone(),
        data_sha256: o.data_sha256.clone(),
    }
}

/// Independently validate every byte actually read for mixing. The same
/// reader is used for the private M&E to ensure every language really uses
/// the same stored native words, not separately rounded versions.
struct Input<'a> {
    path: PathBuf,
    f: File,
    stamp: (u64, SystemTime),
    member: &'a Member,
    left: u64,
    full: Sha256,
    data: Sha256,
}
impl<'a> Input<'a> {
    fn open(
        root: &Path,
        member: &'a Member,
        idx: usize,
        t: Clock,
        rf64: bool,
    ) -> Result<Self, String> {
        let path = root.join(&member.file);
        let (mut f, stamp) = open_reel(&path, member.file_bytes)?;
        let mut h = vec![0; head_len(ENC, rf64) as usize];
        f.read_exact(&mut h).map_err(io)?;
        check_header(&h, idx, t.sample_frames, t.bwf_time_reference, ENC, rf64)?;
        if sha256_hex(&h) != member.header_sha256 {
            return Err("actual localization input header SHA256 differs".into());
        }
        let mut full = Sha256::new();
        full.update(&h);
        Ok(Self {
            path,
            f,
            stamp,
            member,
            left: member.data_bytes,
            full,
            data: Sha256::new(),
        })
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<(), String> {
        if buf.len() as u64 > self.left || !buf.len().is_multiple_of(4) {
            return Err("localization input read exceeds admitted sample extent".into());
        }
        self.f.read_exact(buf).map_err(io)?;
        self.left -= buf.len() as u64;
        self.full.update(buf);
        self.data.update(buf);
        if buf
            .chunks_exact(4)
            .any(|b| !f32::from_le_bytes(b.try_into().unwrap()).is_finite())
        {
            return Err("nonfinite actual FLOAT32 localization input word".into());
        }
        Ok(())
    }
    fn finish(mut self) -> Result<(), String> {
        if self.left != 0
            || self.f.read(&mut [0]).map_err(io)? != 0
            || !reel_unchanged(&self.f, &self.path, self.stamp)?
            || self.full.finish_hex() != self.member.file_sha256
            || self.data.finish_hex() != self.member.data_sha256
        {
            return Err("actual localization input full/payload SHA256 or identity differs".into());
        }
        Ok(())
    }
}

/// The sum of two finite binary32 words, accumulated in binary64 and
/// rounded once to binary32, RN-even. This explicitly defines the two
/// staged quantization boundaries for M&E and each dialogue version.
fn add_word(a: f32, b: f32) -> Result<f32, String> {
    let value = (a as f64 + b as f64) as f32;
    if !a.is_finite() || !b.is_finite() || !value.is_finite() {
        return Err("localization sum exceeds finite FLOAT32; no clipping or implicit gain".into());
    }
    Ok(value)
}

fn mix_pair(
    root: &Path,
    idx: usize,
    t: Clock,
    rf64: bool,
    mut a: Input<'_>,
    mut b: Input<'_>,
    rule: Option<&Rule>,
    mut reference: Option<Input<'_>>,
) -> Result<Actual, String> {
    let (name, names, _) = LAYOUTS[idx];
    let path = root.join(format!("{name}.wav"));
    let header = reel_header(idx, t.sample_frames, t.bwf_time_reference, ENC, rf64)?;
    let hsha = sha256_hex(&header);
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(io)?;
    out.write_all(&header).map_err(io)?;
    let align = names.len() * 4;
    let len = BLOCK_FRAMES as usize * align;
    crate::audio::reserve_audio(len * (2 + usize::from(reference.is_some())))
        .map_err(|e| e.to_string())?;
    let mut aa = vec![0; len];
    let mut bb = vec![0; len];
    let mut cc = vec![0; if reference.is_some() { len } else { 0 }];
    let mut left = t.sample_frames;
    let mut data = Sha256::new();
    let mut mismatch = false;
    while left > 0 {
        crate::guard::check();
        let frames = left.min(BLOCK_FRAMES);
        let n = frames as usize * align;
        a.read(&mut aa[..n])?;
        b.read(&mut bb[..n])?;
        for (x, y) in aa[..n].chunks_exact_mut(4).zip(bb[..n].chunks_exact(4)) {
            let sum = add_word(
                f32::from_le_bytes((&*x).try_into().unwrap()),
                f32::from_le_bytes(y.try_into().unwrap()),
            )?;
            x.copy_from_slice(&sum.to_le_bytes());
        }
        if let Some(r) = reference.as_mut() {
            r.read(&mut cc[..n])?;
            mismatch |= aa[..n] != cc[..n];
        }
        data.update(&aa[..n]);
        out.write_all(&aa[..n]).map_err(io)?;
        left -= frames;
    }
    a.finish()?;
    b.finish()?;
    if let Some(r) = reference {
        r.finish()?;
        if mismatch {
            return Err(format!(
                "{name} reviewed original printmaster differs from exact stored M&E plus original dialogue"
            ));
        }
    }
    out.sync_all().map_err(io)?;
    drop(out);
    reopen(
        &path,
        idx,
        t.sample_frames,
        t.bwf_time_reference,
        ENC,
        rf64,
        &data.finish_hex(),
        &hsha,
        rule,
    )
}

fn open_role(r: &Reviewed, idx: usize) -> Result<Input<'_>, String> {
    Input::open(&r.root, &r.members[idx], idx, r.clock, r.rf64)
}
fn run(_s: &mut Session, v: &Value) -> Result<Value, String> {
    let req: Request = serde_json::from_value(v.clone())
        .map_err(|e| format!("invalid native localization request: {e}"))?;
    if !(16..=MAX_OUTPUT_MIB).contains(&req.max_output_mib)
        || req.dub_dialogue.is_none() && !req.dub_requirements.is_empty()
    {
        return Err("localization requires max_output_mib 16..32768 and dub requirements only with explicit dub dialogue".into());
    }
    let me_rules = validate_rules(&req.me_requirements)?;
    let original_rules = validate_rules(&req.original_requirements)?;
    let dub_rules = validate_rules(&req.dub_requirements)?;
    let dst = publish::destination(&req.dest_dir)?;
    let mut seen = BTreeSet::new();
    let music = reviewed(&req.music, &dst, &mut seen)?;
    let effects = reviewed(&req.effects, &dst, &mut seen)?;
    let dialogue = reviewed(&req.dialogue, &dst, &mut seen)?;
    let dub = req
        .dub_dialogue
        .as_ref()
        .map(|r| reviewed(r, &dst, &mut seen))
        .transpose()?;
    let reference = req
        .original_reference
        .as_ref()
        .map(|r| reviewed(r, &dst, &mut seen))
        .transpose()?;
    let t = music.clock;
    let inputs = [
        Some(&music),
        Some(&effects),
        Some(&dialogue),
        dub.as_ref(),
        reference.as_ref(),
    ];
    if inputs.iter().flatten().any(|r| r.clock != t) {
        return Err("all reviewed localization role reels require the identical exact record and BWF clock/extent".into());
    }
    let versions = 2 + u64::from(dub.is_some());
    if t.sample_frames
        .checked_mul(WIDTH as u64 * versions)
        .is_none_or(|n| n > crate::guard::effective_limits().max_samples)
    {
        return Err("localization exceeds active aggregate sample budget".into());
    }
    let rf64 = choose_container(t.sample_frames, ENC, req.container)?;
    let file_total = t
        .sample_frames
        .checked_mul(WIDTH as u64 * 4)
        .and_then(|n| n.checked_add(3 * head_len(ENC, rf64)))
        .and_then(|n| n.checked_mul(versions))
        .ok_or("localization output byte extent overflow")?;
    let limit = req.max_output_mib * 1024 * 1024;
    if file_total
        .checked_add(METADATA_RESERVE)
        .is_none_or(|n| n > limit)
    {
        return Err("localization exceeds explicit max_output_mib bound".into());
    }
    let mut stage = Stage::new(
        dst.parent()
            .ok_or("localization destination parent missing")?,
    )?;
    let me_dir = stage.0.join("me");
    let original_dir = stage.0.join("original");
    let dub_dir = stage.0.join("dub");
    fs::create_dir(&me_dir).map_err(io)?;
    fs::create_dir(&original_dir).map_err(io)?;
    if dub.is_some() {
        fs::create_dir(&dub_dir).map_err(io)?;
    }
    let mut me = Vec::new();
    let mut originals = Vec::new();
    let mut dubs = Vec::new();
    for (idx, (layout, _, _)) in LAYOUTS.into_iter().enumerate() {
        crate::guard::check();
        let neutral = mix_pair(
            &me_dir,
            idx,
            t,
            rf64,
            open_role(&music, idx)?,
            open_role(&effects, idx)?,
            me_rules.get(layout).copied(),
            None,
        )?;
        let member = from_actual(&neutral.meta);
        originals.push(mix_pair(
            &original_dir,
            idx,
            t,
            rf64,
            Input::open(&me_dir, &member, idx, t, rf64)?,
            open_role(&dialogue, idx)?,
            original_rules.get(layout).copied(),
            reference.as_ref().map(|r| open_role(r, idx)).transpose()?,
        )?);
        if let Some(d) = &dub {
            dubs.push(mix_pair(
                &dub_dir,
                idx,
                t,
                rf64,
                Input::open(&me_dir, &member, idx, t, rf64)?,
                open_role(d, idx)?,
                dub_rules.get(layout).copied(),
                None,
            )?);
        }
        me.push(neutral);
    }
    let groups = [
        ("me", &me_dir, &me),
        ("original", &original_dir, &originals),
        ("dub", &dub_dir, &dubs),
    ];
    let roles = [
        "music",
        "effects",
        "dialogue",
        "dub_dialogue",
        "original_reference",
    ];
    let sources:Vec<_>=roles.into_iter().zip(inputs).filter_map(|(role,r)|r.map(|r|
        json!({"role":role,"manifest_sha256":r.manifest_sha256,"container":if r.rf64{"RF64"}else{"RIFF"},"members":r.members}))).collect();
    let outputs: Vec<_> = groups
        .iter()
        .filter(|(_, _, files)| !files.is_empty())
        .map(|(role, _, files)| {
            let reports: Vec<_> = files.iter().map(|a| &a.report).collect();
            let basis: Option<Vec<_>> = (*role != "me").then(|| {
                me.iter()
                    .map(|a| json!({"layout":a.meta.layout,"data_sha256":a.meta.data_sha256}))
                    .collect()
            });
            json!({"role":role,"directory":role,"me_payloads":basis,"outputs":reports})
        })
        .collect();
    let manifest = json!({"schema":"kimo.native-production-bed-localization.1","encoding":"float32","sample_rate":RATE,
        "clock":t,"container":if rf64{"RF64"}else{"RIFF"},"sources":sources,"versions":outputs,
        "arithmetic":"M&E = binary32(binary64(M)+binary64(E)); version = binary32(binary64(actual stored M&E)+binary64(D)); RN-even, finite only; no normalization",
        "shared_me_verified":true,"original_reference_matched":reference.is_some(),"source_project_replayed":false,
        "dialogue_separation_inferred":false,"loudness_certified":false,"peak_profile":"ITU-R BS.1770 Annex 2 example 4x FIR estimator plus sample peaks over actual whole versions"});
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    if file_total
        .checked_add(bytes.len() as u64)
        .is_none_or(|n| n > limit)
    {
        return Err("localization with manifest exceeds explicit max_output_mib bound".into());
    }
    let sha = write_exact(&stage.0.join("manifest.json"), &bytes)?;
    for (_, dir, files) in groups {
        for a in files {
            hash_reel(
                &dir.join(&a.meta.file),
                a.meta.file_bytes,
                &a.meta.file_sha256,
            )?;
        }
        if !files.is_empty() {
            publish::sync_dir(dir)?;
        }
    }
    for (spec, r) in [
        Some(&req.music),
        Some(&req.effects),
        Some(&req.dialogue),
        req.dub_dialogue.as_ref(),
        req.original_reference.as_ref(),
    ]
    .into_iter()
    .zip(inputs)
    {
        if let (Some(spec), Some(r)) = (spec, r) {
            rehash(r)?;
            if directory(&spec.directory)? != r.root {
                return Err(
                    "reviewed localization role directory changed before publication".into(),
                );
            }
        }
    }
    copy_hash(
        &stage.0.join("manifest.json"),
        None,
        &sha,
        Some(bytes.len() as u64),
    )?;
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dst)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dst,"manifest":dst.join("manifest.json"),"manifest_sha256":sha,
        "sample_frames":t.sample_frames,"versions":outputs,"shared_me_verified":true,"original_reference_matched":reference.is_some(),
        "all_sources_reverified":true,"project_changed":false,"loudness_certified":false}),
    ))
}

pub(super) fn command() -> Command {
    let reel = json!({"type":"object","additionalProperties":false,"required":["directory","expected_manifest_sha256"],"properties":{
        "directory":{"type":"string"},"expected_manifest_sha256":{"type":"string","pattern":"^[a-f0-9]{64}$"}}});
    let rules = json!({"type":"array","maxItems":3,"items":{"type":"object","additionalProperties":false,"required":["layout"],"properties":{
        "layout":{"enum":["stereo","surround51","surround71"]},"max_true_peak_dbtp":{"type":"number","minimum":-120,"maximum":24},
        "required_silent":{"type":"array","maxItems":8,"items":{"type":"string"}},"required_signal":{"type":"array","maxItems":8,"items":{"type":"string"}}}}});
    let mut schema = obj(
        vec![
            ("dest_dir", s("new absolute localization package directory")),
            ("music", reel.clone()),
            ("effects", reel.clone()),
            ("dialogue", reel.clone()),
            ("dub_dialogue", reel.clone()),
            ("original_reference", reel),
            (
                "container",
                json!({"enum":["auto","riff","rf64"],"default":"auto"}),
            ),
            (
                "max_output_mib",
                json!({"type":"integer","minimum":16,"maximum":MAX_OUTPUT_MIB,"default":1024}),
            ),
            ("me_requirements", rules.clone()),
            ("original_requirements", rules.clone()),
            ("dub_requirements", rules),
        ],
        &["dest_dir", "music", "effects", "dialogue"],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "assemble_verified_native_sound_localization",
        description: "Assemble a language-neutral Music & Effects reel and original/optional dub printmasters. Inputs are explicitly reviewed co-timed native FLOAT32 stereo/5.1(side)/7.1 role reels. Exact staged binary32 sums with actual stored M&E reused across versions, optional byte-exact original reference reconciliation, genuine RIFF/RF64 BWF clocks, independent actual whole-version peak gates and complete source/output rehash before create-only publication. No dialogue inference, source replay, gain/clipping or loudness certification.",
        mutates: false,
        schema,
        run,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_rounding_is_rn_even_and_never_clips() {
        let tiny = 2f32.powi(-24);
        assert_eq!(add_word(1., tiny).unwrap().to_bits(), 1f32.to_bits());
        let next = f32::from_bits(1f32.to_bits() + 1);
        assert_eq!(add_word(next, tiny).unwrap().to_bits(), next.to_bits() + 1);
        assert_eq!(add_word(1.25, 0.5).unwrap().to_bits(), 1.75f32.to_bits());
        assert_eq!(add_word(1., -1.).unwrap().to_bits(), 0);
        assert!(add_word(f32::MAX, f32::MAX).is_err());
        assert!(add_word(f32::NAN, 0.).is_err());
        let me = add_word(1., tiny).unwrap();
        assert_eq!(add_word(me, -1.).unwrap(), 0.);
        assert_ne!(add_word(add_word(1., -1.).unwrap(), tiny).unwrap(), 0.);
    }
}
