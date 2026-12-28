//! Reviewed paired Cryptomatte shot turnover. The actual native ordinary
//! beauty/rank words come from sealed originals; a single candidate project
//! acquires the whole shot with existing registered source and matte effects.
use super::*;
use crate::ext::{
    flat_exr_aux::{
        inline_manifest_sha256, reviewed_shot_effects,
        sealed_crypto::{self, Original, ReviewSpec},
        CryptoShotBinding,
    },
    verified_exr_sequence::input_plate::{bounded_fingerprint, path_stamp},
};

const SHOT_ROWS: usize = 128;
const SHOT_BYTES: u64 = 4 << 30;
const RANK_VISITS: u64 = 256_000_000;
const SCHEMA: &str = "kimo.verified-cryptomatte-sequence.1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    directory: PathBuf,
    manifest_sha256: String,
    cryptomatte_manifest_sha256: String,
    track_id: String,
    record_start_frame: i64,
    selection: Vec<String>,
    mode: String,
    #[serde(default)]
    dry_run: bool,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CryptoRow {
    frame: i64,
    beauty_sha256: String,
    file: String,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CryptoManifest {
    schema: String,
    beauty_manifest_sha256: String,
    width: u32,
    height: u32,
    first_frame: i64,
    rate: Rate,
    part_index: usize,
    layer: String,
    frames: Vec<CryptoRow>,
}
fn root_dir(path: &Path) -> Result<PathBuf, String> {
    let name = path
        .to_str()
        .ok_or("Cryptomatte shot directory must be UTF-8")?;
    if !path.is_absolute() || name.len() > 4096 {
        return Err("Cryptomatte shot requires an absolute bounded directory".into());
    }
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("Cryptomatte shot root must be an actual directory".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("Cryptomatte shot root refuses reparse-point directories".into());
        }
    }
    canonical_dir(name)
}
fn raw_member(root: &Path, name: &str, cap: u64) -> Result<PathBuf, String> {
    let p = root.join(name);
    path_stamp(&p, cap)?;
    // Validate containment but OPEN the original member name. Resolving a
    // file symlink first and opening its target loses the guarded contract.
    let c = member(root, name)?;
    if c.parent() != Some(root) || c.file_name() != p.file_name() {
        return Err("Cryptomatte shot member escaped its reviewed directory/name".into());
    }
    Ok(p)
}
fn read_json(
    root: &Path,
    name: &str,
    digest: &str,
) -> Result<(PathBuf, Vec<u8>, Fingerprint), String> {
    if !hash_ok(digest) {
        return Err("reviewed Cryptomatte shot requires lowercase full manifest SHA256".into());
    }
    let path = raw_member(root, name, MAX_JSON as u64)?;
    let n = path_stamp(&path, MAX_JSON as u64)?.bytes;
    crate::resource_limits::reserve(
        usize::try_from(n * 6).map_err(|_| "Cryptomatte shot JSON memory overflow")?,
    )?;
    let mut bytes = Vec::with_capacity(n as usize);
    let fp = bounded_fingerprint(&path, n, MAX_JSON as u64, Some(&mut bytes))?;
    if fp.sha256 != digest {
        return Err("reviewed Cryptomatte shot manifest SHA256 mismatch".into());
    }
    Ok((path, bytes, fp))
}
fn verify_original(path: &Path, fp: &Fingerprint, cap: u64) -> Result<(), String> {
    let again = bounded_fingerprint(path, fp.stamp.bytes, cap, None)?;
    if again.sha256 != fp.sha256 || again.stamp != fp.stamp {
        return Err(
            "reviewed Cryptomatte shot original changed before transaction disposition".into(),
        );
    }
    Ok(())
}
fn admit_pair(m: &Manifest, c: &CryptoManifest, r: &Request) -> Result<(), String> {
    if c.schema != SCHEMA
        || c.beauty_manifest_sha256 != r.manifest_sha256
        || c.width != m.width
        || c.height != m.height
        || c.first_frame != m.first_frame
        || c.rate.num != m.rate.num
        || c.rate.den != m.rate.den
        || c.frames.len() != m.frames.len()
        || !(1..=SHOT_ROWS).contains(&c.frames.len())
        || m.width > 4096
        || m.height > 4096
        || !matches!(m.storage, Storage::Float32)
        || !matches!(m.alpha, Alpha::Straight | Alpha::Associated)
        || c.part_index > 255
        || c.layer.is_empty()
        || c.layer.len() > 200
        || !c.layer.bytes().all(|x| x.is_ascii_graphic())
    {
        return Err("Cryptomatte shot manifests must bind the same reviewed FLOAT32 RGBA raster, exact rational rate and contiguous frame range, one rank part/layer, maximum 128 frames and 4096 axes".into());
    }
    if !matches!(r.mode.as_str(), "matte" | "cutout")
        || r.selection.is_empty()
        || r.selection.len() > 256
        || r.selection.iter().any(|n| n.is_empty() || n.len() > 1024)
        || r.selection.iter().collect::<BTreeSet<_>>().len() != r.selection.len()
        || serde_json::to_string(&r.selection)
            .map_err(|e| e.to_string())?
            .len()
            > 65536
    {
        return Err("Cryptomatte shot requires 1..256 unique explicit name selections (64 KiB) and matte or cutout".into());
    }
    let mut total = 0u64;
    for (b, a) in m.frames.iter().zip(&c.frames) {
        if a.frame != b.frame
            || a.beauty_sha256 != b.sha256
            || a.file != format!("crypto_{:08}.exr", a.frame)
            || a.bytes == 0
            || !hash_ok(&a.sha256)
        {
            return Err("Cryptomatte reviewed sidecar must pair exact numbered frame and original beauty SHA256".into());
        }
        total = total
            .checked_add(b.bytes)
            .and_then(|n| n.checked_add(a.bytes))
            .filter(|n| *n <= SHOT_BYTES)
            .ok_or("Cryptomatte shot aggregate original encoded byte budget (4 GiB) exceeded")?;
    }
    Ok(())
}
fn coverage_hash(
    crypto: &crate::color::exr_channels::CryptoLayer,
    selection: &BTreeSet<u32>,
    beauty: &crate::effects::Frame,
) -> String {
    let mut sha = Sha256::new();
    let mut bytes = Vec::with_capacity(65536);
    for (i, px) in beauty.d.chunks_exact(4).enumerate() {
        if i % 16384 == 0 {
            crate::guard::check();
            sha.update(&bytes);
            bytes.clear();
        }
        bytes.extend_from_slice(&crypto.coverage_at(selection, i).min(px[3]).to_le_bytes());
    }
    sha.update(&bytes);
    sha.finish_hex()
}
fn run(ss: &mut Session, a: &Value) -> Result<Value, String> {
    let r: Request =
        serde_json::from_value(a.clone()).map_err(|e| format!("verified Cryptomatte shot: {e}"))?;
    let p = &ss.project;
    crate::media_pins::validate(p)?;
    crate::sequence::validate_snapshot(p)?;
    let root = root_dir(&r.directory)?;
    let (beauty_path, beauty_bytes, beauty_manifest_fp) =
        read_json(&root, "manifest.json", &r.manifest_sha256)?;
    let (crypto_path, crypto_bytes, crypto_manifest_fp) =
        read_json(&root, "cryptomatte.json", &r.cryptomatte_manifest_sha256)?;
    let m = parse_manifest(&beauty_bytes)?;
    let c: CryptoManifest = serde_json::from_slice(&crypto_bytes)
        .map_err(|e| format!("invalid reviewed Cryptomatte manifest: {e}"))?;
    admit(p, &m, r.record_start_frame, &r.track_id)?;
    admit_pair(&m, &c, &r)?;
    p.next_id
        .checked_add(4 * m.frames.len() as u64)
        .ok_or("Cryptomatte shot native ID counter overflow")?;
    crate::resource_limits::reserve(m.frames.len().saturating_mul(16384))?;
    let mut candidate = p.clone();
    let mut existing: BTreeSet<String> = p.assets.values().map(|a| p.resolve(&a.path)).collect();
    if let Some(deps) = &p.deps {
        existing.extend(deps.keys().map(|s| p.resolve(s)));
    }
    let mut retained = Vec::new();
    let mut clips = Vec::new();
    let mut receipts = Vec::new();
    let mut manifest: Option<BTreeMap<String, u32>> = None;
    let mut rank_visits = 0u64;
    let mut total_decoded = 0u64;
    let associated = m.alpha == Alpha::Associated;
    for (i, (b, x)) in m.frames.iter().zip(&c.frames).enumerate() {
        crate::guard::check();
        let bp = raw_member(&root, &b.file, SHOT_BYTES)?;
        let xp = raw_member(&root, &x.file, SHOT_BYTES)?;
        let bn = bp
            .to_str()
            .ok_or("non-UTF8 reviewed beauty path")?
            .to_owned();
        let xn = xp
            .to_str()
            .ok_or("non-UTF8 reviewed Cryptomatte path")?
            .to_owned();
        if !existing.insert(bn.clone()) || !existing.insert(xn.clone()) {
            return Err("reviewed Cryptomatte shot member repeats or already belongs to project media/dependencies".into());
        }
        let seq = crate::color::exr_channels::SequenceFrameSpec {
            dims: (m.width as usize, m.height as usize),
            gamut: m.gamut,
            white: m.reference_white_nits,
            sample: m.storage.sample(),
            alpha: m.alpha.name(),
            source_frame: b.frame,
            rate: (m.rate.num, m.rate.den),
        };
        let reviewed = sealed_crypto::review(
            Original {
                path: &bp,
                bytes: b.bytes,
                sha256: &b.sha256,
            },
            Original {
                path: &xp,
                bytes: x.bytes,
                sha256: &x.sha256,
            },
            ReviewSpec {
                dims: seq.dims,
                associated,
                gamut: m.gamut,
                white: m.reference_white_nits,
                part: c.part_index,
                layer: &c.layer,
                sequence: Some(&seq),
            },
        )?;
        if manifest
            .as_ref()
            .is_some_and(|old| old != &reviewed.crypto.manifest)
        {
            return Err(
                "shot-wide Cryptomatte inline name-to-ID mapping changed between reviewed frames"
                    .into(),
            );
        }
        if manifest.is_none() {
            manifest = Some(reviewed.crypto.manifest.clone());
        }
        let selected = reviewed.crypto.selected(&r.selection)?;
        let rank_bytes = reviewed.crypto.bytes() as u64;
        rank_visits = rank_visits
            .checked_add(rank_bytes / 16)
            .filter(|n| *n <= RANK_VISITS.min(crate::resource_limits::current().max_samples))
            .ok_or("Cryptomatte shot aggregate decoded rank pixel visit budget exceeded")?;
        total_decoded = total_decoded
            .checked_add(rank_bytes)
            .and_then(|n| n.checked_add((reviewed.beauty.d.len() as u64) * 4))
            .filter(|n| *n <= MAX_TOTAL)
            .ok_or("Cryptomatte shot aggregate decoded byte budget exceeded")?;
        let beauty_raw = hash_frame(&reviewed.beauty);
        let coverage_raw = coverage_hash(&reviewed.crypto, &selected, &reviewed.beauty);
        let tf = r.record_start_frame + i as i64;
        let (asset, mut clip) = register(&mut candidate, &bp, b, &reviewed.beauty_fp, &m, tf)?;
        let inline_digest = inline_manifest_sha256(&reviewed.crypto.manifest)?;
        let shot = CryptoShotBinding {
            source_frame: b.frame,
            rate_num: m.rate.num,
            rate_den: m.rate.den,
            beauty_bytes: b.bytes,
            aux_bytes: x.bytes,
            beauty_manifest_sha256: r.manifest_sha256.clone(),
            crypto_manifest_sha256: r.cryptomatte_manifest_sha256.clone(),
            inline_manifest_sha256: inline_digest.clone(),
        };
        let effects = reviewed_shot_effects(
            &mut candidate,
            &clip,
            &xn,
            &b.sha256,
            &x.sha256,
            c.part_index,
            &c.layer,
            associated,
            &r.selection,
            &r.mode,
            shot,
        )?;
        let attachment_id = effects[0].id.clone();
        let selection_id = effects[1].id.clone();
        Arc::make_mut(&mut clip).effects = effects;
        // Exact original dependency receipt for the sidecar, never introduced
        // as an ordinary-color still or a decoded derivative. The persisted
        // existing binding itself also pins its full SHA and routes.
        if candidate
            .deps
            .get_or_insert_with(BTreeMap::new)
            .insert(
                xn.clone(),
                DepRecord {
                    kind: "image".into(),
                    rel_path: xn.clone(),
                    abs_hint: xn,
                    size: x.bytes,
                    sha256: x.sha256.clone(),
                    hash_mode: "full".into(),
                    mtime: 0,
                    status: "ok".into(),
                },
            )
            .is_some()
        {
            return Err("Cryptomatte shot sidecar dependency identity collision".into());
        }
        receipts.push(json!({"source_frame":b.frame,"record_frame":tf,"beauty_file":b.file,"beauty_sha256":b.sha256,"crypto_file":x.file,"crypto_sha256":x.sha256,"crypto_bytes":x.bytes,
            "decoded_straight_rgba_f32le_sha256":beauty_raw,"selected_coverage_f32le_sha256":coverage_raw,"inline_manifest_sha256":inline_digest,"asset_id":asset,"clip_id":clip.id,"attachment_effect_id":attachment_id,"selection_effect_id":selection_id}));
        clips.push(clip);
        retained.push((bp, reviewed.beauty_fp));
        retained.push((xp, reviewed.aux_fp));
    }
    candidate
        .tracks
        .iter_mut()
        .find(|t| t.id == r.track_id)
        .ok_or("Cryptomatte destination track vanished")?
        .clips
        .extend(clips);
    crate::media_pins::validate(&candidate)?;
    crate::ext::flat_exr_aux::validate_project(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    if root_dir(&r.directory)? != root {
        return Err(
            "reviewed Cryptomatte shot directory changed before transaction disposition".into(),
        );
    }
    for (path, fp) in &retained {
        crate::guard::check();
        verify_original(path, fp, SHOT_BYTES)?;
    }
    verify_original(&beauty_path, &beauty_manifest_fp, MAX_JSON as u64)?;
    verify_original(&crypto_path, &crypto_manifest_fp, MAX_JSON as u64)?;
    let manifest = manifest.ok_or("empty Cryptomatte shot")?;
    if !r.dry_run {
        ss.project = candidate;
        ss.cache = crate::render::Cache::new();
        ss.fcache.clear();
        ss.audio_decode_cache.clear();
    }
    Ok(
        json!({"dry_run":r.dry_run,"no_history":r.dry_run,"track_id":r.track_id,"record_start_frame":r.record_start_frame,"record_out_exclusive_frame":r.record_start_frame+m.frames.len() as i64,
        "verified_manifest_sha256":r.manifest_sha256,"verified_cryptomatte_manifest_sha256":r.cryptomatte_manifest_sha256,"manifest":m,"cryptomatte_manifest":c,
        "selection":r.selection,"mode":r.mode,"inline_manifest_name_to_ID":manifest,"all_original_bytes_verified":true,"stable_inline_manifest":true,"frames":receipts,
        "decoded_rank_pixel_visits":rank_visits,"decoded_bytes":total_decoded,"selection_representation":"absolute coverage from exact stored FLOAT rank pairs, no RGB unmixing or inferred segmentation"}),
    )
}
pub(super) fn command() -> Command {
    Command{name:"ingest_verified_cryptomatte_sequence",mutates:true,
        description:"Atomically ingest a reviewed paired FLOAT32 RGBA and native Cryptomatte shot as editable pinned stills. Strict exact beauty/sidecar manifest digests, per-frame pairing and rational clock, one stable inline standard name-to-ID rank layer, full raster, explicit selected names and matte/cutout; sealed native read, actual existing Cryptomatte effects, dry run and no partial edit. No inferred masks or RGB unmixing.",
        schema:obj(vec![("directory",s("absolute local shot directory containing manifest.json and cryptomatte.json plus canonical numbered original EXRs")),("manifest_sha256",s("reviewed complete beauty manifest SHA256")),("cryptomatte_manifest_sha256",s("reviewed complete paired rank manifest SHA256")),("track_id",s("existing empty active unlocked track")),("record_start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_FRAME-1})),("selection",json!({"type":"array","items":{"type":"string"},"minItems":1,"maxItems":256,"uniqueItems":true})),("mode",json!({"type":"string","enum":["matte","cutout"]})),("dry_run",json!({"type":"boolean"}))],&["directory","manifest_sha256","cryptomatte_manifest_sha256","track_id","record_start_frame","selection","mode"]),run}
}
