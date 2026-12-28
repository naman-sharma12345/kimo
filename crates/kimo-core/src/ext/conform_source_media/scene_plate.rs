//! Scene-linear full native ordinal turnover and exact detached facility
//! checkout for reviewed original VFR, including nonmonotonic timewarps.
use super::{returned as io, *};
use crate::{
    deps::{DepRecord, Sha256},
    effects::Frame,
    ext::verified_project_package as package,
    media_pins::Pin,
    model::{Asset, Audio, Clip, Project, Source, TimeMode, Track},
    render::original_vfr::turnover::{self, Ledger, PhysicalFrame, RecordSample},
};
use exr::prelude::*;
use serde::{Deserialize, Serialize};
use std::{fs, io::Read, result::Result, sync::Arc};

const PLATE_SCHEMA: &str = "kimo.native-vfr-scene-plate.1";
const FACILITY_SCHEMA: &str = "kimo.native-vfr-facility-return.1";
const RETURN_SCHEMA: &str = "kimo.native-vfr-record-return.1";
const MAX_JSON: usize = 32 << 20;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlateFile {
    plate_frame: i64,
    source_ordinal: usize,
    file: String,
    bytes: u64,
    sha256: String,
    decoded_rgba_f32le_sha256: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatePackage {
    schema: String,
    transfer: String,
    alpha: String,
    sample_type: String,
    ledger: Ledger,
    frames: Vec<PlateFile>,
}
impl PlatePackage {
    fn validate(&self) -> Result<(), String> {
        if self.schema != PLATE_SCHEMA
            || self.transfer != "scene_linear"
            || self.alpha != "straight"
            || self.sample_type != "FLOAT32"
        {
            return Err("unrecognized native scene-linear plate package format".into());
        }
        self.ledger.validate()?;
        if self.frames.len() != self.ledger.physical_frames.len() {
            return Err("native scene plate omits physical frame files or handles".into());
        }
        for (f, p) in self.frames.iter().zip(&self.ledger.physical_frames) {
            if f.plate_frame != p.plate_frame
                || f.source_ordinal != p.source_ordinal
                || f.file != io::frame_name(p.plate_frame, "exr")
                || f.bytes == 0
                || !io::sha_ok(&f.sha256)
                || !io::sha_ok(&f.decoded_rgba_f32le_sha256)
            {
                return Err(
                    "native scene plate file identity differs from physical ordinal inventory"
                        .into(),
                );
            }
        }
        Ok(())
    }
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FacilityFile {
    plate_frame: i64,
    source_ordinal: usize,
    file: String,
    sha256: String,
    bytes: u64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Facility {
    schema: String,
    plate_manifest_sha256: String,
    source_original_sha256: String,
    source_asset_id: String,
    source_clip_id: String,
    facility_shot_id: String,
    facility_version: String,
    source_raster: [u32; 2],
    working_gamut: usize,
    reference_white: f64,
    transfer: String,
    alpha: String,
    sample_type: String,
    frames: Vec<FacilityFile>,
}
impl Facility {
    fn validate(&self, p: &PlatePackage, digest: &str) -> Result<(), String> {
        let l = &p.ledger;
        if self.schema != FACILITY_SCHEMA
            || !io::sha_ok(&self.plate_manifest_sha256)
            || self.plate_manifest_sha256 != digest
            || self.source_original_sha256 != l.original_sha256
            || self.source_asset_id != l.asset_id
            || self.source_clip_id != l.clip_id
            || !io::label_ok(&self.facility_shot_id)
            || !io::label_ok(&self.facility_version)
        {
            return Err(
                "facility scene return references different reviewed native plate provenance"
                    .into(),
            );
        }
        if self.source_raster != l.source_raster
            || self.working_gamut != l.working_gamut
            || self.reference_white.to_bits() != l.reference_white.to_bits()
            || self.transfer != "scene_linear"
            || self.alpha != "straight"
            || self.sample_type != "FLOAT32"
        {
            return Err("facility scene return requires matching original raster, scene-linear gamut/white, opaque straight FLOAT32 profile".into());
        }
        if self.frames.len() != p.frames.len() {
            return Err("facility scene return must provide every native physical plate frame including handles".into());
        }
        for (f, orig) in self.frames.iter().zip(&p.frames) {
            if f.plate_frame != orig.plate_frame
                || f.source_ordinal != orig.source_ordinal
                || f.file != orig.file
                || f.bytes == 0
                || !io::sha_ok(&f.sha256)
            {
                return Err(
                    "facility scene return file identity/order differs from exact plate map".into(),
                );
            }
        }
        Ok(())
    }
}

fn raw_sha(f: &Frame) -> String {
    let mut hash = Sha256::new();
    let mut buf = Vec::with_capacity(65536);
    for block in f.d.chunks(16384) {
        crate::guard::check();
        buf.clear();
        for v in block {
            buf.extend(v.to_le_bytes());
        }
        hash.update(&buf);
    }
    hash.finish_hex()
}
fn same_frame(a: &Frame, b: &Frame) -> bool {
    (a.w, a.h) == (b.w, b.h)
        && a.d.len() == b.d.len()
        && a.d
            .iter()
            .zip(&b.d)
            .all(|(x, y)| x.to_bits() == y.to_bits())
}
fn write_plate_exr(
    path: &Path,
    frame: &Frame,
    l: &Ledger,
    row: &PhysicalFrame,
) -> Result<(), String> {
    crate::color::frame::validate(frame)?;
    if frame.d.chunks_exact(4).any(|p| p[3] != 1.) {
        return Err("native plate output unexpectedly not opaque".into());
    }
    let (primaries, white) = crate::color::managed::chroma(l.working_gamut);
    let xy = |v: [f64; 2]| Vec2(v[0] as f32, v[1] as f32);
    let mut attributes = LayerAttributes::named("kimo-native-vfr-scene-plate");
    attributes.white_luminance = Some(l.reference_white as f32);
    attributes.adopted_neutral = Some(xy(white));
    attributes.other.insert(
        Text::from("kimoAlphaMode"),
        AttributeValue::Text(Text::from("straight")),
    );
    attributes.other.insert(
        Text::from("kimoPlateFrame"),
        AttributeValue::I32(row.plate_frame as i32),
    );
    attributes.other.insert(
        Text::from("kimoPlateRateNum"),
        AttributeValue::I32(l.record_rate[0] as i32),
    );
    attributes.other.insert(
        Text::from("kimoPlateRateDen"),
        AttributeValue::I32(l.record_rate[1] as i32),
    );
    let layer = Layer::new(
        (frame.w, frame.h),
        attributes,
        Encoding::SMALL_FAST_LOSSLESS,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            if pos.x() % 64 == 0 && pos.y() % 16 == 0 {
                crate::guard::check()
            }
            let i = (pos.y() * frame.w + pos.x()) * 4;
            (frame.d[i], frame.d[i + 1], frame.d[i + 2], frame.d[i + 3])
        }),
    );
    let mut image = Image::from_layer(layer);
    image.attributes.chromaticities = Some(exr::meta::attribute::Chromaticities {
        red: xy(primaries[0]),
        green: xy(primaries[1]),
        blue: xy(primaries[2]),
        white: xy(white),
    });
    image
        .write()
        .non_parallel()
        .to_file(path)
        .map_err(|e| format!("write native scene plate FLOAT EXR: {e}"))?;
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())
}
fn read_exr(path: &Path, l: &Ledger, frame: i64) -> Result<Frame, String> {
    let got = crate::color::exr_channels::returned_beauty(
        path,
        (l.source_raster[0] as usize, l.source_raster[1] as usize),
        false,
        l.working_gamut,
        l.reference_white,
        frame,
        (l.record_rate[0], l.record_rate[1]),
    )?;
    if got.d.chunks_exact(4).any(|p| p[3] != 1.) {
        return Err("native scene return requires opaque full FLOAT32 facility beauty".into());
    }
    crate::color::frame::validate(&got)?;
    Ok(got)
}
fn output_cap(a: &Value) -> Result<u64, String> {
    Ok(match a.get("max_output_mib") {
        None => 4096,
        Some(v) => v
            .as_u64()
            .filter(|n| (16..=32768).contains(n))
            .ok_or("max_output_mib must be integer 16..32768")?,
    } << 20)
}
fn handles(a: &Value, key: &str) -> Result<usize, String> {
    Ok(match a.get(key) {
        None => 0,
        Some(v) => v
            .as_u64()
            .filter(|n| *n <= turnover::MAX_HANDLES as u64)
            .ok_or("native scene physical handle count must be integer 0..1000")?,
    } as usize)
}
fn args_only(a: &Value, keys: &[&str]) -> Result<(), String> {
    let fields = a
        .as_object()
        .ok_or("native scene command arguments must be object")?;
    if fields.keys().any(|k| !keys.contains(&k.as_str())) {
        return Err("unknown native scene command argument".into());
    }
    Ok(())
}
fn read_json<T: serde::de::DeserializeOwned>(p: &Path, sha: &str) -> Result<(Vec<u8>, T), String> {
    let raw = io::read_reviewed(p, sha)?;
    let doc =
        serde_json::from_slice(&raw).map_err(|e| format!("invalid native scene manifest: {e}"))?;
    Ok((raw, doc))
}
fn write_json<T: Serialize>(
    path: &Path,
    value: &T,
    total: &mut u64,
    max: u64,
) -> Result<String, String> {
    let data = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    if data.len() > MAX_JSON {
        return Err("native scene manifest metadata exceeds 32 MiB".into());
    }
    io::add_bytes(total, data.len() as u64, max)?;
    io::write_bytes(path, &data)
}
fn check_file(path: &Path, bytes: u64, sha: &str) -> Result<(), String> {
    // Re-open the actual regular member without following a substituted
    // symlink/FIFO, hash complete bytes and verify the file identity again.
    let before = crate::proxy::stamp(path)?;
    if before.bytes != bytes {
        return Err("native scene reviewed member size changed".into());
    }
    let mut f = io::open_regular(path)?;
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        crate::guard::check();
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        count = count
            .checked_add(n as u64)
            .ok_or("native scene member length overflow")?;
        if count > bytes {
            return Err("native scene reviewed member grew".into());
        }
        hash.update(&buf[..n]);
    }
    if count != bytes || hash.finish_hex() != sha || crate::proxy::stamp(path)? != before {
        return Err("native scene reviewed member content identity changed".into());
    }
    Ok(())
}

fn export_run(s: &mut Session, a: &Value) -> Result<Value, String> {
    args_only(
        a,
        &[
            "clip_id",
            "output_dir",
            "handle_frames_before",
            "handle_frames_after",
            "max_output_mib",
        ],
    )?;
    let target = package::destination(str_arg(a, "output_dir")?)?;
    let l = turnover::plan_plate(
        &s.project,
        str_arg(a, "clip_id")?,
        handles(a, "handle_frames_before")?,
        handles(a, "handle_frames_after")?,
    )?;
    let max = output_cap(a)?;
    let st = stage(&target)?;
    let mut total = 0u64;
    let mut frames = Vec::<PlateFile>::new();
    turnover::stream(&s.project, &l, |row, frame| {
        let name = io::frame_name(row.plate_frame, "exr");
        let path = st.0.join(&name);
        write_plate_exr(&path, &frame, &l, row)?;
        let fp = crate::proxy::fingerprint(&path)?;
        io::add_bytes(&mut total, fp.stamp.bytes, max)?;
        let got = read_exr(&path, &l, row.plate_frame)?;
        if !same_frame(&frame, &got) {
            return Err("native plate EXR decoded working sample identity differs".into());
        }
        let raw = raw_sha(&got);
        check_file(&path, fp.stamp.bytes, &fp.sha256)?;
        frames.push(PlateFile {
            plate_frame: row.plate_frame,
            source_ordinal: row.source_ordinal,
            file: name,
            bytes: fp.stamp.bytes,
            sha256: fp.sha256,
            decoded_rgba_f32le_sha256: raw,
        });
        Ok(())
    })?;
    let p = PlatePackage {
        schema: PLATE_SCHEMA.into(),
        transfer: "scene_linear".into(),
        alpha: "straight".into(),
        sample_type: "FLOAT32".into(),
        ledger: l,
        frames,
    };
    p.validate()?;
    let digest = write_json(&st.0.join("plate-map.json"), &p, &mut total, max)?;
    package::sync_dir(&st.0)?;
    crate::guard::check();
    turnover::verify_original(&s.project, &p.ledger)?;
    package::publish(&st.0, &target)?;
    let synced = cfg!(unix)
        && target
            .parent()
            .is_some_and(|x| package::sync_dir(x).is_ok());
    Ok(
        json!({"directory":target,"manifest":target.join("plate-map.json"),"manifest_sha256":digest,
        "physical_frames":p.frames.len(),"record_frames":p.ledger.record_frame_map.len(),"bytes":total,
        "original_changed":false,"project_changed":false,"display_transform_applied":false,"aperture_or_grade_baked":false,
        "parent_directory_sync":synced}),
    )
}

fn still_clip(
    p: &mut Project,
    asset: String,
    row: &RecordSample,
    count: usize,
    rate: [i64; 2],
) -> Clip {
    let id = p.gen_id("clip");
    let seconds = |n: i64| n as f64 * rate[1] as f64 / rate[0] as f64;
    Clip {
        id,
        source: Source::Media { asset },
        start: seconds(row.record_frame),
        duration: seconds(count as i64),
        in_point: 0.,
        speed: 1.,
        speed_curve: None,
        analytic_speed_curve: None,
        time_remap: None,
        speed_blend: Default::default(),
        props: crate::model::default_props(),
        effects: vec![],
        grade_graph: None,
        blend: "normal".into(),
        mask: None,
        time_mode: TimeMode::Normal,
        reverse_picture: None,
        native_vfr_timewarp: None,
        corners: None,
        audio: Audio::default(),
        motion_blur: 0.,
        echo: None,
        motion_path: None,
        posterize_fps: 0.,
        text_fx: None,
        parent: None,
        inherit: Default::default(),
        name: Some(format!("native plate {}", row.plate_frame)),
        role: Some("vfx_return".into()),
        tags: vec![format!("plate_frame:{}", row.plate_frame)],
        transition_in: None,
    }
}

fn return_run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    args_only(
        a,
        &[
            "plate_directory",
            "plate_manifest_sha256",
            "return_directory",
            "return_manifest_sha256",
            "output_dir",
            "review_mode",
            "max_output_mib",
        ],
    )?;
    let original = io::input_dir(str_arg(a, "plate_directory")?)?;
    let facility = io::input_dir(str_arg(a, "return_directory")?)?;
    let target = package::destination(str_arg(a, "output_dir")?)?;
    if original == facility
        || original.starts_with(&facility)
        || facility.starts_with(&original)
        || target.starts_with(&original)
        || target.starts_with(&facility)
    {
        return Err(
            "native scene return requires distinct reviewed input directories and separate output"
                .into(),
        );
    }
    let mode = str_arg(a, "review_mode")?;
    let apply_recipe = match mode {
        "aperture_only" => false,
        "review_recipe" => true,
        _ => return Err("explicit review_mode aperture_only or review_recipe required".into()),
    };
    let plate_digest = str_arg(a, "plate_manifest_sha256")?;
    let facility_digest = str_arg(a, "return_manifest_sha256")?;
    let pm = io::member(&original, "plate-map.json")?;
    let fm = io::member(&facility, "return-manifest.json")?;
    let (pb, p): (Vec<u8>, PlatePackage) = read_json(&pm, plate_digest)?;
    p.validate()?;
    let (fb, f): (Vec<u8>, Facility) = read_json(&fm, facility_digest)?;
    f.validate(&p, plate_digest)?;
    let l = &p.ledger;
    let max = output_cap(a)?;
    let [cw, ch] = l.record_canvas;
    let work_bytes = u64::from(cw)
        .checked_mul(u64::from(ch))
        .and_then(|v| v.checked_mul(16))
        .and_then(|v| v.checked_add(16))
        .ok_or("native scene returned working size overflow")?;
    let mut total = 0u64;
    io::add_bytes(&mut total, pb.len() as u64, max)?;
    io::add_bytes(&mut total, fb.len() as u64, max)?;
    // Bound the complete planned output before copying any input member.
    for (raw, ret) in p.frames.iter().zip(&f.frames) {
        for n in [raw.bytes, ret.bytes, work_bytes] {
            io::add_bytes(&mut total, n, max)?;
        }
    }
    let st = stage(&target)?;
    let od = st.0.join("original");
    let fd = st.0.join("facility");
    let md = st.0.join("media");
    for path in [&od, &fd, &md] {
        fs::create_dir(path).map_err(|e| e.to_string())?;
    }
    io::write_bytes(&od.join("plate-map.json"), &pb)?;
    io::write_bytes(&fd.join("return-manifest.json"), &fb)?;
    let mut project = Project::fresh();
    project.name = format!(
        "Native VFR scene return {} {}",
        f.facility_shot_id, f.facility_version
    );
    project.width = cw;
    project.height = ch;
    project.fps = l.record_rate[0] as f64 / l.record_rate[1] as f64;
    project.auto_motion_blur = 0.;
    project.color_pipeline.enabled = true;
    project.color_pipeline.working_gamut = l.working_gamut;
    project.color_pipeline.input_gamut = l.working_gamut;
    project.color_pipeline.input_transfer = 0;
    project.color_pipeline.reference_white = l.reference_white;
    project.color_pipeline.validate()?;
    let mut returned = Vec::new();
    let mut ids = Vec::new();
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(crate::guard::limits().timeout_s))
        .ok_or("native scene return deadline overflow")?;
    for (raw, ret) in p.frames.iter().zip(&f.frames) {
        crate::guard::check();
        remaining(deadline)?;
        let op = od.join(&raw.file);
        let fp = fd.join(&ret.file);
        io::copy_verified(
            &io::member(&original, &raw.file)?,
            &op,
            raw.bytes,
            &raw.sha256,
        )?;
        let source = read_exr(&op, l, raw.plate_frame)?;
        if raw_sha(&source) != raw.decoded_rgba_f32le_sha256 {
            return Err("original native scene plate actual decoded RGBA identity differs".into());
        }
        drop(source);
        io::copy_verified(
            &io::member(&facility, &ret.file)?,
            &fp,
            ret.bytes,
            &ret.sha256,
        )?;
        let native = read_exr(&fp, l, ret.plate_frame)?;
        let native_hash = raw_sha(&native);
        let review = turnover::review_frame(l, native, apply_recipe)?;
        let review_hash = raw_sha(&review);
        let work = io::frame_name(ret.plate_frame, "kimopx");
        let work_path = md.join(&work);
        let data = crate::pixels::encode(&review)?;
        if data.len() as u64 != work_bytes {
            return Err("native scene returned record raster byte size differs".into());
        }
        let work_sha = io::write_bytes(&work_path, &data)?;
        drop(data);
        let reopened = crate::pixels::read(
            work_path
                .to_str()
                .ok_or("native scene working file path not UTF8")?,
        )?;
        if !same_frame(&review, &reopened) {
            return Err("native scene returned record raster loses sample words".into());
        }
        let asset = project.gen_id("asset");
        let rel = format!("media/{work}");
        project.assets.insert(
            asset.clone(),
            Asset {
                id: asset.clone(),
                path: rel.clone(),
                width: cw,
                height: ch,
                duration: 0.,
                fps: 25.,
                origin: None,
                hash: None,
                kind: None,
                bin: None,
            },
        );
        project.editorial.pinned_media.insert(
            asset.clone(),
            Pin {
                sha256: work_sha.clone(),
                bytes: work_bytes,
                extension: "kimopx".into(),
                width: cw,
                height: ch,
                duration: 0.,
                fps: 25.,
            },
        );
        project.deps.get_or_insert_with(Default::default).insert(
            rel.clone(),
            DepRecord {
                kind: "image".into(),
                rel_path: rel.clone(),
                size: work_bytes,
                sha256: work_sha.clone(),
                hash_mode: "full".into(),
                status: "ok".into(),
                ..Default::default()
            },
        );
        ids.push(asset.clone());
        returned.push(json!({"plate_frame":ret.plate_frame,"source_ordinal":ret.source_ordinal,
            "facility_exr":format!("facility/{}",ret.file),"facility_exr_sha256":ret.sha256,"facility_exr_bytes":ret.bytes,
            "facility_native_rgba_f32le_sha256":native_hash,"record_file":rel,"record_file_sha256":work_sha,
            "record_file_bytes":work_bytes,"record_straight_rgba_f32le_sha256":review_hash,"asset_id":asset}));
    }
    let mut clips = Vec::new();
    let mut placed = Vec::new();
    let mut at = 0;
    while at < l.record_frame_map.len() {
        let r = &l.record_frame_map[at];
        let n = l.record_frame_map[at..]
            .iter()
            .take_while(|x| x.plate_index == r.plate_index)
            .count();
        let asset = ids[r.plate_index].clone();
        let clip = still_clip(&mut project, asset.clone(), r, n, l.record_rate);
        placed.push(json!({"record_start_frame":r.record_frame,"record_out_exclusive_frame":r.record_frame+n as i64,
            "plate_frame":r.plate_frame,"plate_index":r.plate_index,"asset_id":asset,"clip_id":clip.id}));
        clips.push(Arc::new(clip));
        at += n;
    }
    let tid = project.gen_id("track");
    project.tracks.push(Track {
        id: tid.clone(),
        clips,
        locked: false,
        muted: false,
        solo: false,
        name: "Verified native VFR facility return".into(),
    });
    crate::guard::check_project(&project, crate::guard::limits())?;
    let schema = crate::buildinfo::project_schema_version(&project);
    crate::buildinfo::validate_project_schema(&project, schema)?;
    #[derive(Serialize)]
    struct Saved<'a> {
        kimo: Option<Value>,
        #[serde(flatten)]
        project: &'a Project,
    }
    let project_digest = write_json(
        &st.0.join("record.kimo"),
        &Saved {
            kimo: crate::buildinfo::saved_block_version(&mut None, schema),
            project: &project,
        },
        &mut total,
        max,
    )?;
    let map = json!({"schema":RETURN_SCHEMA,"plate_manifest_sha256":plate_digest,"facility_manifest_sha256":facility_digest,
        "original_source_sha256":l.original_sha256,"source_clip_id":l.clip_id,"source_asset_id":l.asset_id,
        "facility_shot_id":f.facility_shot_id,"facility_version":f.facility_version,"review_mode":mode,
        "record_canvas":l.record_canvas,"record_rate":l.record_rate,"record_interval":l.record_interval,
        "working_gamut":l.working_gamut,"reference_white":l.reference_white,"record_project":"record.kimo",
        "record_project_sha256":project_digest,"record_track_id":tid,"original_plate_manifest":"original/plate-map.json",
        "facility_manifest":"facility/return-manifest.json","record_frame_map":l.record_frame_map,
        "returned_frames":returned,"placed_runs":placed,"original_visual_equivalence_claimed":false});
    let map_sha = write_json(&st.0.join("return-map.json"), &map, &mut total, max)?;
    // Recheck all explicitly reviewed input members before no-replace
    // publication; the standalone result contains independent verified copies.
    for (raw, ret) in p.frames.iter().zip(&f.frames) {
        remaining(deadline)?;
        check_file(&io::member(&original, &raw.file)?, raw.bytes, &raw.sha256)?;
        check_file(&io::member(&facility, &ret.file)?, ret.bytes, &ret.sha256)?;
    }
    check_file(
        &io::member(&original, "plate-map.json")?,
        pb.len() as u64,
        plate_digest,
    )?;
    check_file(
        &io::member(&facility, "return-manifest.json")?,
        fb.len() as u64,
        facility_digest,
    )?;
    for path in [&od, &fd, &md, &st.0] {
        package::sync_dir(path)?;
    }
    crate::guard::check();
    remaining(deadline)?;
    package::publish(&st.0, &target)?;
    let synced = cfg!(unix)
        && target
            .parent()
            .is_some_and(|p| package::sync_dir(p).is_ok());
    Ok(
        json!({"directory":target,"project":target.join("record.kimo"),"project_sha256":project_digest,
        "manifest":target.join("return-map.json"),"manifest_sha256":map_sha,"physical_frames":f.frames.len(),
        "record_frames":l.record_frame_map.len(),"review_mode":mode,"bytes":total,"project_changed":false,
        "parent_directory_sync":synced,"facility_native_bytes_preserved":true}),
    )
}

pub(super) fn export_command() -> Command {
    Command{name:"export_native_vfr_scene_plate",mutates:false,
        description:"Publish full native-raster scene-linear EXR physical ordinal plates from a reviewed VFR shot. Retains exact timewarp windows; opaque straight FLOAT32. Includes every physical native frame within sampled source envelope and exact requested unused ordinal pre/post handles; no hold duplicates, native picture synthesis, output/display transform, grade or aperture baked. Exact rational source tick to record/physical frame mapping, original native word and EXR sample/file SHA inventories, optional aperture and static creative review recipe stored separately. Managed top-level original only; atomic new directory, fail closed source verification, no edit.",
        schema:obj(vec![("clip_id",s("reviewed managed original-native VFR picture clip")),("output_dir",s("new absolute plate directory")),
            ("handle_frames_before",json!({"type":"integer","minimum":0,"maximum":1000,"default":0})),("handle_frames_after",json!({"type":"integer","minimum":0,"maximum":1000,"default":0})),
            ("max_output_mib",json!({"type":"integer","minimum":16,"maximum":32768,"default":4096}))],&["clip_id","output_dir"]),run:export_run}
}
pub(super) fn return_command() -> Command {
    Command{name:"ingest_native_vfr_scene_return",mutates:false,
        description:"Verify a native physical scene plate and matching facility EXR returns. Requires opaque straight FLOAT32 scene-linear plates and independently reviewed exact manifest SHA-256. Preserve all original plate and facility EXR bytes including physical handles; create a detached portable pinned record-grid still project with exact original nonmonotonic/held native frame ordering. Explicit aperture_only or review_recipe applies exact documented optical mapping and optionally static native review grade/integer placement/opacity into separate record-grid stills; never modifies facility EXRs or original project, no interpolated frames or guessed color. New atomic no-overwrite directory.",
        schema:obj(vec![("plate_directory",s("original verified scene plate directory")),("plate_manifest_sha256",s("reviewed exact original plate-map.json SHA-256")),
            ("return_directory",s("facility directory with explicit return-manifest.json and matching native numbered EXRs")),("return_manifest_sha256",s("reviewed exact facility manifest SHA-256")),
            ("output_dir",s("new separate absolute output directory")),("review_mode",json!({"type":"string","enum":["aperture_only","review_recipe"],"description":"Explicitly include only native aperture or also apply the admitted static original review recipe to separate record stills."})),
            ("max_output_mib",json!({"type":"integer","minimum":16,"maximum":32768,"default":4096}))],
            &["plate_directory","plate_manifest_sha256","return_directory","return_manifest_sha256","output_dir","review_mode"]),run:return_run}
}
