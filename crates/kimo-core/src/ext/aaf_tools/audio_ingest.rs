//! Atomic, portable sound-post project from an independently reviewed embedded
//! native-48 kHz AAF. No external locator resolution, conversion, or mutation
//! of the caller's live editing project. Source names are labels, never paths.
use super::super::kit::*;
use crate::{
    deps::{DepRecord, sha256_hex},
    keyframe::{Ease, Key, Prop},
    media_pins::Pin,
    model::{Asset, Audio, Clip, Project, Source, TimeMode, Track},
};
use craft_aaf::aaf::verified_embedded::{self, EmbeddedGain, EmbeddedSound, EmbeddedSource};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
const RATE: f64 = 48_000.;
const MAX_JSON: usize = 32 << 20;
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Stage(PathBuf, bool);
impl Stage {
    fn new(parent: &Path) -> Result<Self, String> {
        for _ in 0..64 {
            let p = parent.join(format!(
                ".kimo-embedded-sound-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut b = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                b.mode(0o700);
            }
            match b.create(&p) {
                Ok(()) => return Ok(Self(p, false)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("cannot reserve private AAF sound ingestion directory".into())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.1 {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn lower_hash(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
// Match the native certified-seek regular handle contract: the path's
// metadata alone cannot admit a swapped Windows reparse point or Unix FIFO.
pub(super) fn regular_stamp(
    meta: &fs::Metadata,
    cap: usize,
) -> Result<(u64, std::time::SystemTime), String> {
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("AAF source must be a regular non-symlink file".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("AAF source refuses reparse-point input".into());
        }
    }
    if meta.len() == 0 || meta.len() > cap as u64 {
        return Err("input file empty or exceeds bounded byte limit".into());
    }
    Ok((meta.len(), meta.modified().map_err(|e| e.to_string())?))
}
pub(super) fn input(
    path: &Path,
    cap: usize,
) -> Result<(File, (u64, std::time::SystemTime)), String> {
    let before = regular_stamp(&fs::symlink_metadata(path).map_err(|e| e.to_string())?, cap)?;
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
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let f = options.open(path).map_err(|e| e.to_string())?;
    if regular_stamp(&f.metadata().map_err(|e| e.to_string())?, cap)? != before {
        return Err("AAF regular input changed while opening".into());
    }
    Ok((f, before))
}
fn read(path: &Path, cap: usize) -> Result<Vec<u8>, String> {
    let (mut f, stamp) = input(path, cap)?;
    let size = stamp.0 as usize;
    let mut result = Vec::with_capacity(size);
    let mut block = vec![0; 64 << 10];
    loop {
        crate::guard::check();
        // Read at most the admitted extent plus one byte, even if a regular
        // file grows while this reviewed-domain stream is open.
        let want = (size + 1 - result.len()).min(block.len());
        let n = f.read(&mut block[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if result.len().checked_add(n).is_none_or(|n| n > size) {
            return Err("input grew beyond admitted byte extent".into());
        }
        result.extend_from_slice(&block[..n]);
    }
    if result.len() != size
        || regular_stamp(&f.metadata().map_err(|e| e.to_string())?, cap)? != stamp
    {
        return Err("input byte count or regular handle changed during verification".into());
    }
    Ok(result)
}
fn write(path: &Path, data: &[u8]) -> Result<String, String> {
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    for b in data.chunks(64 << 10) {
        crate::guard::check();
        f.write_all(b).map_err(|e| e.to_string())?;
    }
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    let actual = read(path, data.len())?;
    if actual != data {
        return Err("staged AAF sound package member differs from exact intended bytes".into());
    }
    Ok(sha256_hex(&actual))
}
fn wav(s: &EmbeddedSource) -> Result<Vec<u8>, String> {
    let frames = usize::try_from(s.frames).map_err(|_| "invalid embedded PCM count")?;
    let block = s.channels as usize * (s.bits as usize / 8);
    let bytes = frames
        .checked_mul(block)
        .ok_or("embedded PCM extent overflow")?;
    if bytes != s.pcm.len() || bytes == 0 || bytes > 16 << 20 {
        return Err("invalid embedded PCM byte count".into());
    }
    let len = u32::try_from(bytes).map_err(|_| "RIFF size overflow")?;
    let mut out = Vec::with_capacity(bytes + 45);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + len + (len & 1)).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(s.channels as u16).to_le_bytes());
    out.extend_from_slice(&s.rate.to_le_bytes());
    out.extend_from_slice(&(s.rate * block as u32).to_le_bytes());
    out.extend_from_slice(&(block as u16).to_le_bytes());
    out.extend_from_slice(&s.bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&s.pcm);
    if len & 1 == 1 {
        out.push(0);
    }
    Ok(out)
}
fn sec(n: i64) -> f64 {
    n as f64 / RATE
}
fn clock(v: f64) -> Result<i64, String> {
    let n = v * RATE;
    if !n.is_finite()
        || n < 0.
        || n > 86_400. * RATE
        || (n - n.round()).abs() > 4. * f64::EPSILON * n.abs().max(1.)
    {
        return Err("reopened AAF project address no longer on exact 48k sample clock".into());
    }
    Ok(n.round() as i64)
}
fn hex(v: &[u8]) -> String {
    v.iter().map(|b| format!("{b:02x}")).collect()
}
fn volume(g: &Option<EmbeddedGain>) -> Prop {
    match g {
        None => Prop::new(1.),
        Some(EmbeddedGain::Constant(v)) => Prop::new(*v),
        Some(EmbeddedGain::Curve { linear, points }) => {
            let mut p = Prop::new(points[0].1);
            p.keys = points
                .iter()
                .map(|(n, v)| Key {
                    t: sec(*n),
                    v: *v,
                    ease: if *linear { Ease::Linear } else { Ease::Hold },
                    bez: None,
                    out: None,
                    inn: None,
                })
                .collect();
            p
        }
    }
}
fn clip(
    p: &mut Project,
    source: Source,
    start: i64,
    len: i64,
    src: i64,
    source_rate: u32,
    g: &Option<EmbeddedGain>,
    name: String,
    extent: bool,
) -> Clip {
    let mut props = crate::model::default_props();
    props.insert("audio_only".into(), Prop::new(1.));
    props.insert("opacity".into(), Prop::new(0.));
    let mut audio = Audio::default();
    audio.volume = volume(g);
    audio.mute = extent;
    Clip {
        id: p.gen_id("clip"),
        source,
        start: sec(start),
        duration: sec(len),
        in_point: src as f64 / f64::from(source_rate),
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
        parent: None,
        inherit: Default::default(),
        name: Some(name),
        role: Some(
            if extent {
                "aaf_record_extent"
            } else {
                "sound_post"
            }
            .into(),
        ),
        tags: vec![],
        transition_in: None,
    }
}
fn extract(
    p: &mut Project,
    doc: &EmbeddedSound,
    root: &Path,
) -> Result<(Vec<String>, Vec<Value>), String> {
    let mut ids = Vec::new();
    let mut manifest = Vec::new();
    for (i, s) in doc.sources.iter().enumerate() {
        crate::guard::check();
        let rel = format!("media/source-{:04}.wav", i + 1);
        let path = root.join(&rel);
        let bytes = wav(s)?;
        let digest = write(&path, &bytes)?;
        let pcm_digest = sha256_hex(&s.pcm);
        // The actual reopened staged RIFF payload is byte-identical, including
        // a possible final 24-bit mono pad. Probe native rate/channels without
        // using rounded ffprobe duration as source address authority.
        let actual = read(&path, bytes.len())?;
        if actual.get(44..44 + s.pcm.len()) != Some(s.pcm.as_slice())
            || sha256_hex(&actual[44..44 + s.pcm.len()]) != pcm_digest
        {
            return Err("extracted native PCM payload differs from embedded EssenceData".into());
        }
        let info = crate::audio::source_info(path.to_str().ok_or("extracted WAV path not UTF8")?)
            .map_err(|e| e.to_string())?;
        if info["native_rate"] != s.rate
            || info["native_channels"] != s.channels
            || info["time_base"] != format!("1/{}", s.rate)
        {
            return Err("extracted WAV native format probe changed".into());
        }
        let id = p.gen_id("asset");
        let dur = s.frames as f64 / f64::from(s.rate);
        p.assets.insert(
            id.clone(),
            Asset {
                id: id.clone(),
                path: rel.clone(),
                width: 0,
                height: 0,
                duration: dur,
                fps: 0.,
                origin: None,
                hash: None,
                kind: None,
                bin: None,
            },
        );
        p.editorial.pinned_media.insert(
            id.clone(),
            Pin {
                sha256: digest.clone(),
                bytes: bytes.len() as u64,
                extension: "wav".into(),
                width: 0,
                height: 0,
                duration: dur,
                fps: 0.,
            },
        );
        p.deps.get_or_insert_with(Default::default).insert(
            rel.clone(),
            DepRecord {
                kind: "audio".into(),
                rel_path: rel.clone(),
                size: bytes.len() as u64,
                sha256: digest.clone(),
                hash_mode: "full".into(),
                status: "ok".into(),
                ..Default::default()
            },
        );
        ids.push(id.clone());
        manifest.push(json!({"embedded_source":i,"file_mob_id":hex(&s.file_mob_id),"file_slot_id":s.file_slot_id,"aaf_name":s.name,"asset_id":id,"wav":rel,"wav_bytes":bytes.len(),"wav_sha256":digest,"encoding":format!("pcm{}",s.bits),"native_rate":s.rate,"channels":s.channels,"sample_frames":s.frames,"pcm_bytes":s.pcm.len(),"pcm_sha256":pcm_digest}));
    }
    Ok((ids, manifest))
}
fn place(
    p: &mut Project,
    doc: &EmbeddedSound,
    ids: &[String],
    native_phase: bool,
) -> Result<(Vec<Value>, Vec<Value>, Option<String>), String> {
    let mut rows = Vec::new();
    let mut lanes = Vec::new();
    let clocks = if native_phase {
        ids.iter()
            .map(|id| {
                let a = p.assets.get(id).ok_or("missing extracted source")?;
                let pin = p
                    .editorial
                    .pinned_media
                    .get(id)
                    .ok_or("missing extracted source pin")?;
                crate::audio::native_pcm::inspect_source(
                    Path::new(&p.resolve(&a.path)),
                    pin.bytes,
                    &pin.sha256,
                )
            })
            .collect::<Result<Vec<_>, String>>()?
    } else {
        Vec::new()
    };
    for l in &doc.lanes {
        let tid = p.gen_id("track");
        let mut clips = Vec::new();
        for e in &l.edits {
            let id = ids.get(e.source).ok_or("AAF native source index")?.clone();
            let name = format!("aaf_{}_{}", l.physical_track, e.item_index);
            let source = &doc.sources[e.source];
            let mut c = clip(
                p,
                Source::Media { asset: id.clone() },
                e.record_start,
                e.length,
                e.source_start,
                source.rate,
                &e.gain,
                name,
                false,
            );
            if native_phase {
                c.audio.native_pcm_clock = Some(clocks[e.source].clone());
            }
            let mut row = json!({"clip_id":c.id,"track_id":tid,"aaf_slot_id":l.slot_id,"aaf_physical_track":l.physical_track,"aaf_item_index":e.item_index,"aaf_clip_name":e.name,"master_mob_id":hex(&e.master_mob_id),"master_slot_id":e.master_slot_id,"embedded_source":e.source,"asset_id":id,"record_start_sample":e.record_start,"record_out_exclusive_sample":e.record_start+e.length,"source_in_sample":e.source_start,"source_out_exclusive_sample":e.source_start+e.length*i64::from(source.rate/48000),"gain":match &e.gain{None=>json!(null),Some(EmbeddedGain::Constant(v))=>json!({"constant":v}),Some(EmbeddedGain::Curve{linear,points})=>json!({"linear":linear, "sample_gain_points":points})}});
            if native_phase {
                row["source_rate"] = json!(source.rate);
            }
            rows.push(row);
            clips.push(Arc::new(c));
        }
        p.tracks.push(Track {
            id: tid.clone(),
            name: l.name.clone(),
            clips,
            locked: false,
            muted: false,
            solo: false,
        });
        lanes.push(json!({"track_id":tid,"aaf_slot_id":l.slot_id,"aaf_physical_track":l.physical_track,"name":l.name,"channels":l.channels,"record_out_exclusive_sample":l.record_end}));
    }
    // Real AAF terminal filler extends the edit even if no audio plays.
    // Kimo duration is determined by clip geometry. Preserve it explicitly
    // with an invisible, audio-only muted extent carrier: no audio
    // samples or picture are invented; it is not an imported source clip.
    // Keep the structural track unlocked so save/open/new-project and normal
    // editing do not hit the engine's locked-track replacement guard.
    let extent = if doc.sequence_end > doc.sound_end {
        let tid = p.gen_id("track");
        let c = clip(
            p,
            Source::Solid {
                color: [0., 0., 0.],
            },
            doc.sound_end,
            doc.sequence_end - doc.sound_end,
            0,
            48000,
            &None,
            "aaf_record_extent".into(),
            true,
        );
        let id = c.id.clone();
        p.tracks.push(Track {
            id: tid,
            name: "AAF record extent (silent)".into(),
            clips: vec![Arc::new(c)],
            locked: false,
            muted: true,
            solo: false,
        });
        Some(id)
    } else {
        None
    };
    Ok((rows, lanes, extent))
}
fn verify_project(
    p: &Project,
    doc: &EmbeddedSound,
    rows: &[Value],
    ids: &[String],
    extent: &Option<String>,
    schema: u32,
    native_phase: bool,
) -> Result<(), String> {
    crate::guard::check_project(p, crate::guard::limits())?;
    crate::buildinfo::validate_project_schema(p, schema)?;
    if p.fps != doc.picture_rate.as_f64() || clock(p.duration())? != doc.sequence_end {
        return Err("reopened AAF project extent or rate changed".into());
    }
    for id in ids {
        crate::media_pins::verify_asset(p, id)?;
    }
    if p.tracks.len() != doc.lanes.len() + usize::from(extent.is_some())
        || p.assets.len() != ids.len()
    {
        return Err("reopened AAF project lane/source scope changed".into());
    }
    let mut row = 0;
    for (l, t) in doc.lanes.iter().zip(&p.tracks) {
        if t.muted || t.solo || t.locked || t.name != l.name || t.clips.len() != l.edits.len() {
            return Err("reopened sound lane metadata changed".into());
        }
        for (e, c) in l.edits.iter().zip(&t.clips) {
            let id = ids.get(e.source).ok_or("invalid source index")?;
            if c.id != rows[row]["clip_id"].as_str().ok_or("manifest edit ID")?
                || !matches!(&c.source,Source::Media{asset}if asset==id)
                || c.audio.mute
                || c.speed != 1.
                || clock(c.start)? != e.record_start
                || clock(c.duration)? != e.length
                || crate::audio::native_pcm::samples(c.in_point, doc.sources[e.source].rate)
                    .map_err(|e| e.to_string())?
                    != e.source_start as u64
                || (native_phase
                    && !c.audio.native_pcm_clock.as_ref().is_some_and(|clk| {
                        clk.rate == doc.sources[e.source].rate
                            && clk.frames == doc.sources[e.source].frames as u64
                    }))
                || (!native_phase && c.audio.native_pcm_clock.is_some())
                || serde_json::to_value(&c.audio.volume).map_err(|e| e.to_string())?
                    != serde_json::to_value(volume(&e.gain)).map_err(|e| e.to_string())?
            {
                return Err("reopened AAF edit/source clock/gain changed".into());
            }
            row += 1;
        }
    }
    if let Some(id) = extent {
        let t = p.tracks.last().ok_or("record extent track missing")?;
        let c = t.clips.first().ok_or("record extent carrier missing")?;
        if t.locked
            || !t.muted
            || t.clips.len() != 1
            || &c.id != id
            || !c.audio.mute
            || !matches!(c.source, Source::Solid { .. })
            || c.props.get("opacity").map(|p| p.base) != Some(0.) // xform-lint: ok: validate authored invisible record-extent carrier, not rendering.
            || c.props.get("audio_only").map(|p| p.base) != Some(1.)
            || clock(c.start)? != doc.sound_end
            || clock(c.duration)? != doc.sequence_end - doc.sound_end
        {
            return Err("reopened non-audible record extent carrier changed".into());
        }
    }
    Ok(())
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    use crate::ext::verified_project_package as publish;
    let args = a
        .as_object()
        .ok_or("embedded sound import arguments must be object")?;
    if args.keys().any(|k| {
        !matches!(
            k.as_str(),
            "path"
                | "expected_sha256"
                | "dest_dir"
                | "canvas_width"
                | "canvas_height"
                | "native_phase"
        )
    }) {
        return Err("unknown embedded sound import argument; output is create-only".into());
    }
    let input_path = Path::new(str_arg(a, "path")?);
    if !input_path.is_absolute()
        || !input_path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("aaf"))
    {
        return Err("explicit absolute local .aaf input required".into());
    }
    let expected = str_arg(a, "expected_sha256")?;
    if !lower_hash(expected) {
        return Err("reviewed complete AAF SHA256 must be 64 lowercase hex digits".into());
    }
    let dimension = |k: &str, d: u32| -> Result<u32, String> {
        match a.get(k) {
            None => Ok(d),
            Some(v) => v
                .as_u64()
                .filter(|n| (16..=16384).contains(n))
                .map(|n| n as u32)
                .ok_or_else(|| format!("invalid blank audio-project canvas {k}")),
        }
    };
    let canonical = input_path.canonicalize().map_err(|e| e.to_string())?;
    let dest = publish::destination(str_arg(a, "dest_dir")?)?;
    let info = fs::symlink_metadata(input_path).map_err(|e| e.to_string())?;
    if !info.file_type().is_file()
        || info.len() == 0
        || info.len() > verified_embedded::MAX_AAF_BYTES as u64
    {
        return Err("embedded AAF input must be bounded regular file".into());
    }
    let reserve = (info.len() as usize)
        .checked_mul(16)
        .and_then(|n| n.checked_add(64 << 20))
        .ok_or("embedded AAF parse memory overflow")?;
    crate::resource_limits::reserve(reserve)?;
    let original = read(input_path, verified_embedded::MAX_AAF_BYTES)?;
    if sha256_hex(&original) != expected {
        return Err("reviewed embedded AAF full SHA256 mismatch".into());
    }
    let native_phase = match a.get("native_phase") {
        None => false,
        Some(v) => v.as_bool().ok_or("native_phase must be boolean")?,
    };
    let doc = if native_phase {
        verified_embedded::read_native_phase(&original)
    } else {
        verified_embedded::read(&original)
    }
    .map_err(|e| e.to_string())?;
    if sec(doc.sequence_end) > crate::guard::limits().max_duration_s {
        return Err("embedded sound composition exceeds session timeline limit".into());
    }
    let mut stage = Stage::new(dest.parent().ok_or("missing AAF package parent")?)?;
    let media = stage.0.join("media");
    fs::create_dir(&media).map_err(|e| e.to_string())?;
    let aaf_hash = write(&stage.0.join("source.aaf"), &original)?;
    let mut p = Project::fresh();
    p.name = doc.name.clone();
    p.fps = doc.picture_rate.as_f64();
    p.width = dimension("canvas_width", 1920)?;
    p.height = dimension("canvas_height", 1080)?;
    p.base_dir = Some(stage.0.clone());
    let (ids, sources) = extract(&mut p, &doc, &stage.0)?;
    let (edits, lanes, extent) = place(&mut p, &doc, &ids, native_phase)?;
    let schema = crate::buildinfo::project_schema_version(&p);
    verify_project(&p, &doc, &edits, &ids, &extent, schema, native_phase)?;
    #[derive(serde::Serialize)]
    struct Saved<'a> {
        kimo: Option<Value>,
        #[serde(flatten)]
        project: &'a Project,
    }
    let bytes = serde_json::to_vec_pretty(&Saved {
        kimo: crate::buildinfo::saved_block_version(&mut None, schema),
        project: &p,
    })
    .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_JSON {
        return Err("embedded sound project metadata exceeds limit".into());
    }
    let project_file = stage.0.join("sound.kimo");
    let project_hash = write(&project_file, &bytes)?;
    let mut reopened: Project =
        serde_json::from_slice(&read(&project_file, MAX_JSON)?).map_err(|e| e.to_string())?;
    reopened.base_dir = Some(stage.0.clone());
    verify_project(&reopened, &doc, &edits, &ids, &extent, schema, native_phase)?;
    // The copied container itself is exact. The verified project pins point
    // only to extracted package members, never to the input AAF or original
    // recording workstation. Mob names cannot escape the media directory.
    let manifest = json!({"schema":if native_phase{"kimo.verified-embedded-sound-aaf.2"}else{"kimo.verified-embedded-sound-aaf.1"},"input_aaf":"source.aaf","input_aaf_sha256":aaf_hash,"input_aaf_bytes":original.len(),"project":"sound.kimo","project_sha256":project_hash,"project_schema_version":schema,"composition_mob_id":hex(&doc.composition_mob_id),"composition_name":doc.name,"record_rate":48000,"picture_rate_num":doc.picture_rate.num,"picture_rate_den":doc.picture_rate.den,"timecode_start_frames":doc.timecode_start_frames,"timecode_length_frames":doc.timecode_length_frames,"timecode_drop_frame":doc.drop_frame,"timecode_note":" composition timecode retained here; Kimo editable record sample positions remain relative to sequence zero","sequence_out_exclusive_sample":doc.sequence_end,"sound_out_exclusive_sample":doc.sound_end,"trailing_filler_samples":doc.sequence_end-doc.sound_end,"silent_extent_carrier_clip_id":extent,"canvas":{"width":p.width,"height":p.height,"note":"blank sound-project canvas, not source picture metadata"},"sources":sources,"lanes":lanes,"edits":edits,"profile":if native_phase{"raw native 48/96k mono/stereo integer PCM; exact native phase on 48k record clock, no source transcoding"}else{"raw native 48k mono/stereo integer PCM16/24/32; exact source samples, record lanes and supported gain; no physical-source/BWF timecode or iXML invention"}});
    let mb = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    if mb.len() > MAX_JSON {
        return Err("embedded sound provenance manifest exceeds limit".into());
    }
    let mh = write(&stage.0.join("sound-map.json"), &mb)?;
    if input_path.canonicalize().map_err(|e| e.to_string())? != canonical
        || sha256_hex(&read(input_path, verified_embedded::MAX_AAF_BYTES)?) != expected
    {
        return Err("reviewed input AAF changed before publication".into());
    }
    if native_phase {
        crate::audio::native_pcm::verify_current(&reopened)?;
    }
    publish::sync_dir(&media)?;
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dest)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dest,"project":dest.join("sound.kimo"),"manifest":dest.join("sound-map.json"),"manifest_sha256":mh,"input_aaf_sha256":aaf_hash,"project_sha256":project_hash,"record_rate":48000,"picture_rate_num":doc.picture_rate.num,"picture_rate_den":doc.picture_rate.den,"sources":ids.len(),"lanes":lanes.len(),"edits":edits.len(),"sequence_out_exclusive_sample":doc.sequence_end,"sound_out_exclusive_sample":doc.sound_end,"trailing_filler_samples":doc.sequence_end-doc.sound_end,"silent_extent_carrier_clip_id":extent,"native_pcm_verified":true,"relative_pinned_sources":true,"project_changed":false,"contract":"load the portable sound.kimo; no current project mutation, no source media conversion or external locator resolution"}),
    ))
}
pub(super) fn command() -> Command {
    Command {
        name: "ingest_verified_embedded_sound_aaf",
        description: "Create a portable editable sound-post project from a reviewed self-contained 48 kHz PCM AAF. Verify actual Mob/slot references, descriptors, native sample bytes, exact record edits and supported gain. Retain the original AAF and native PCM WAVs with exact relative asset pins, timecode/provenance manifest and declared silent record extent. New atomic directory; no live project mutation, external locators, source metadata invention or resampling. Default native 48 kHz mono/stereo PCM16/24/32. Opt-in native_phase:true admits exact 48/96 kHz sources and persists verified source phase on 48k record clock; no raw source conversion.",
        mutates: false,
        schema: obj(
            vec![
                ("path", s("absolute reviewed local embedded AAF path")),
                ("expected_sha256", s("reviewed complete input AAF SHA256")),
                (
                    "dest_dir",
                    s("new absolute local package directory; existing parent, never overwrite"),
                ),
                (
                    "native_phase",
                    json!({"type":"boolean","default":false,"description":"certify mixed native 48/96 kHz PCM source phases in a schema24 project"}),
                ),
                (
                    "canvas_width",
                    json!({"type":"integer","minimum":16,"maximum":16384,"default":1920,"description":"blank sound-project canvas, not inferred picture metadata"}),
                ),
                (
                    "canvas_height",
                    json!({"type":"integer","minimum":16,"maximum":16384,"default":1080}),
                ),
            ],
            &["path", "expected_sha256", "dest_dir"],
        ),
        run,
    }
}
