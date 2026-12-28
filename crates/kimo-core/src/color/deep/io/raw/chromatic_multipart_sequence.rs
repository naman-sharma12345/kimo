//! Verified standard multipart OpenEXR shot turnover, not an optical merge.
//! Every original selected part is reviewed, decoded and preserved as its own
//! named native deep part; actual packed payload blocks are copied and then
//! independently reopened in the finished multipart file.
use super::super::super::assemble;
use super::*;

const SCHEMA: &str = "kimo.verified-chromatic-multipart-deep-sequence.1";
const MODEL: &str = "reviewed_chromatic_native_multipart_turnover_v1";

struct ReviewedPart {
    native: Value,
    header: Attrs,
    semantic: String,
    compressed_manifest_sha: String,
    original_part_index: usize,
    original_part_name: Option<String>,
    declared_samples: u64,
    decoded_bytes: u64,
    packed_bytes: u64,
    chunks: usize,
    data_window: [i32; 4],
}
fn open_part(
    path: &Path,
    index: Option<usize>,
    available: u64,
    samples: u64,
    max_pixels: u64,
) -> Res<RawReader> {
    let mut l = crate::resource_limits::current();
    l.memory_bytes = available;
    let restore = crate::resource_limits::install(l);
    let reader = Reader::open_impl(
        path,
        index,
        false,
        None,
        max_pixels,
        usize::try_from(samples.max(1))?,
        (available / 256).min(524288) as usize,
        (available / 192).min(4194304) as usize,
        (available / 4).min(128 << 20) as usize,
        true,
    )?;
    drop(restore);
    RawReader::new(reader, None)
}
/// Exact supported physical original attributes except the standard new
/// part name and normalized storage order. Absolute chunk offsets and
/// part-index prefixes are not original sample payload bytes.
fn original_header(reader: &RawReader) -> Res<Attrs> {
    if !reader.source.explicit_chromaticities
        || reader.source.aces_container.is_some()
        || reader.attrs.contains_key(b"multiView".as_slice())
    {
        return err("reviewed multipart requires explicit physical per-part chromaticities and supported single-view metadata");
    }
    for key in [
        b"idManifest".as_slice(),
        b"kimoDeepChromatic",
        b"kimoAlphaMode",
        b"kimoPlateFrame",
        b"kimoPlateRateNum",
        b"kimoPlateRateDen",
        b"framesPerSecond",
    ] {
        if !reader.attrs.contains_key(key) {
            return err("reviewed multipart original must carry exact identity, component association and frame/rate metadata");
        }
    }
    if let Some((t, v)) = reader.attrs.get(b"deepImageState".as_slice()) {
        if t != b"deepImageState" || v.len() != 1 || v[0] > 3 {
            return err("unsupported original multipart deepImageState");
        }
    }
    let mut a = reader.attrs.clone();
    a.remove(b"name".as_slice());
    a.remove(b"lineOrder".as_slice());
    Ok(a)
}
fn review(
    mut reader: RawReader,
    q: &Shot,
    l: &Layer,
    frame: i64,
    available: u64,
    work: &mut usize,
) -> Res<ReviewedPart> {
    let view = q.view(l);
    attrs(&reader, &view, frame, true)?;
    let header = original_header(&reader)?;
    let route = Route::new(&reader, &view, l, &[], 0)?;
    let map=route.map.as_ref().ok_or("reviewed multipart requires explicit original native identity and standard manifest for every part")?;
    let semantic = map.semantic_sha256.clone();
    let compressed_manifest_sha = sha256_hex(&header[b"idManifest".as_slice()].1);
    let declared_samples = reader.source.declared_samples();
    let decoded_bytes = reader.source.declared_bytes();
    let chunks = reader.source.chunks.len();
    let packed_bytes = reader.source.chunks.iter().try_fold(0u64, |n, c| {
        n.checked_add(c.counts as u64)
            .and_then(|v| v.checked_add(c.data as u64))
            .ok_or("reviewed multipart packed payload overflow")
    })?;
    let mut audit = RawAudit::new(&reader.output_channels);
    for y in 0..reader.source.lay.h {
        crate::guard::check();
        let need = (reader.source.retained_chunks_bytes() as u64)
            .checked_add(reader.plan(y))
            .ok_or("reviewed multipart native row memory overflow")?;
        if need > available {
            return err("reviewed multipart native row memory limit");
        }
        crate::resource_limits::reserve(usize::try_from(FIXED + need)?)?;
        let row = reader.row(y)?;
        charge(work, row.ends.len() + row.n() * 24)?;
        audit.row(&row)?;
        for j in 0..row.n() {
            if j % 1024 == 0 {
                crate::guard::check();
            }
            // Validate original material ID, physical depth, all four
            // opacities and finite beauty or true absorption-only holdout.
            route.record(&reader.output_channels, &row, j, l.role)?;
        }
    }
    if audit.samples != declared_samples || reader.source.samples as u64 != declared_samples {
        return err("reviewed multipart native audit missed original records");
    }
    reader.source.unchanged()?;
    Ok(ReviewedPart {
        native: audit.finish(&reader.output_channels),
        header,
        semantic,
        compressed_manifest_sha,
        original_part_index: reader.source.part_index,
        original_part_name: reader.source.part_name.clone(),
        declared_samples,
        decoded_bytes,
        packed_bytes,
        chunks,
        data_window: reader.source.lay.data,
    })
}
pub(super) fn run(a: &Value) -> Res<Value> {
    let mut q: Shot = serde_json::from_value(a.clone())?;
    if q.frames.iter().any(|f| f.opaque_background.is_some())
        || q.plates.iter().any(|p| p.id_channel.is_none())
    {
        return err("reviewed multipart turnover is native deep originals only, with explicit standard native identity routes on all parts");
    }
    q.admit(None)?;
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED)
        .filter(|v| *v > 0)
        .ok_or("insufficient reviewed multipart memory")?;
    crate::resource_limits::reserve(FIXED as usize)?;
    let stage = Stage::new(&q.output_dir)?;
    let mut unique = BTreeSet::new();
    let mut pins = Vec::new();
    let mut source_bytes = MAX_BYTES;
    let mut decoded_bytes = MAX_BYTES;
    let mut output_bytes = MAX_BYTES;
    let mut sample_budget = limits.max_samples.min(MAX_SAMPLES);
    let mut work = MAX_WORK;
    let mut registration = None::<Layout>;
    let mut semantic_maps = vec![None::<String>; q.plates.len()];
    let mut original_profiles = vec![None::<Vec<Vec<u8>>>; q.plates.len()];
    let mut rows = Vec::new();
    let mut reports = Vec::new();
    let mut files = Vec::new();
    for job in &q.frames {
        crate::guard::check();
        let mut snapshots = FrameSnapshots::new();
        let mut reviewed = Vec::new();
        let mut assembly_parts = Vec::new();
        let file = format!("frame_{:08}.exr", job.frame);
        let dest = stage.dir.join(&file);
        let mut bound = 2u64 << 20;
        for (i, l) in q.plates.iter().enumerate() {
            let src = job
                .sources
                .iter()
                .find(|s| s.plate == l.name)
                .ok_or("missing reviewed original multipart plate")?;
            let shared = snapshots.get(src, &stage, &mut unique, &mut source_bytes)?;
            let path = shared.snapshot.path.clone();
            let reader = open_part(
                &path,
                src.source_part_index,
                available,
                sample_budget,
                limits.max_pixels,
            )?;
            verify_part_identity(&reader, src, shared.shared)?;
            let layout = &reader.source.lay;
            if registration.as_ref().is_some_and(|r| r != layout) {
                return err("reviewed multipart original raster or color registration differs across parts or frames");
            }
            if registration.is_none() {
                registration = Some(layout.clone());
            }
            let names: Vec<_> = reader
                .output_channels
                .iter()
                .map(|c| c.name.clone())
                .collect();
            if original_profiles[i].as_ref().is_some_and(|n| n != &names) {
                return err("reviewed multipart part native channel names changed across shot");
            }
            original_profiles[i] = Some(names);
            let data = review(reader, &q, l, job.frame, available, &mut work)?;
            if semantic_maps[i]
                .as_ref()
                .is_some_and(|m| m != &data.semantic)
            {
                return err("reviewed multipart original IDManifest semantics changed across shot");
            }
            semantic_maps[i] = Some(data.semantic.clone());
            sample_budget = sample_budget
                .checked_sub(data.declared_samples)
                .ok_or("reviewed multipart aggregate original sample budget")?;
            decoded_bytes = decoded_bytes
                .checked_sub(data.decoded_bytes)
                .ok_or("reviewed multipart aggregate decoded source budget")?;
            bound = bound
                .checked_add(data.packed_bytes)
                .and_then(|v| v.checked_add(data.chunks as u64 * 64))
                .ok_or("reviewed multipart output encoded bound overflow")?;
            reviewed.push(data);
            assembly_parts.push(json!({"name":l.name,"source_path":path,"part_index":src.source_part_index,"metadata_keys":[]}));
        }
        if bound > output_bytes {
            return err("reviewed multipart aggregate encoded output bound exceeded");
        }
        // The private exact-source snapshots are the only files the native
        // standard multipart assembler sees. Its checked chunk bytes become
        // the original packed-copy proofs, not a later reread of public paths.
        let assembled = assemble::run_reviewed(
            &json!({"parts":assembly_parts,"path":dest,"inherit_missing_shared_metadata":false}),
        )?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&dest)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&dest, None)?;
        output_bytes = output_bytes
            .checked_sub(stamp.len())
            .ok_or("reviewed multipart aggregate output byte limit")?;
        let part_reports = assembled["parts"]
            .as_array()
            .ok_or("missing checked native assembly part receipts")?;
        if part_reports.len() != reviewed.len() {
            return err("native multipart assembler omitted a reviewed part");
        }
        let mut per_part = Vec::new();
        for (i, (l, data)) in q.plates.iter().zip(reviewed).enumerate() {
            crate::guard::check();
            let src = job
                .sources
                .iter()
                .find(|s| s.plate == l.name)
                .ok_or("missing original reviewed row")?;
            let reader = open_part(
                &dest,
                Some(i),
                available,
                limits.max_samples.min(MAX_SAMPLES),
                limits.max_pixels,
            )?;
            if !reader.source.multipart
                || reader.source.part_count != q.plates.len()
                || reader.source.part_name.as_deref() != Some(l.name.as_str())
                || reader.source.part_index != i
            {
                return err(
                    "native reopened multipart output part identity or selected part count differs",
                );
            }
            if original_header(&reader)? != data.header {
                return err("reopened standard multipart part header differs from exact reviewed original attributes");
            }
            let actual = review(reader, &q, l, job.frame, available, &mut work)?;
            if actual.native != data.native
                || actual.semantic != data.semantic
                || actual.compressed_manifest_sha != data.compressed_manifest_sha
                || actual.declared_samples != data.declared_samples
                || actual.decoded_bytes != data.decoded_bytes
                || actual.packed_bytes != data.packed_bytes
                || actual.chunks != data.chunks
                || actual.data_window != data.data_window
            {
                return err("native multipart original sample words, identity, codec or chunk declarations differ on reopen");
            }
            let mut reader = open_part(
                &dest,
                Some(i),
                available,
                limits.max_samples.min(MAX_SAMPLES),
                limits.max_pixels,
            )?;
            charge(
                &mut work,
                data.chunks + usize::try_from(data.declared_samples)?,
            )?;
            let packed = assemble::verify_packed(&mut reader.source, available)?;
            if packed != part_reports[i]["copied_packed_payload"]
                || packed["packed_payload_bytes"] != data.packed_bytes
                || packed["chunks"] != data.chunks
            {
                return err("native multipart reopened compressed count/sample payload bytes disagree with the checked original copied blocks");
            }
            drop(reader);
            per_part.push(json!({"part":l.name,"output_part_index":i,"source":src,
                "source_actual_part_index":data.original_part_index,"source_actual_part_name":data.original_part_name,
                "original_compressed_id_manifest_sha256":data.compressed_manifest_sha,"original_id_manifest_semantic_sha256":data.semantic,
                "original_native":data.native,"reopened_native":actual.native,"copied_original_packed":part_reports[i]["copied_packed_payload"],"reopened_packed":packed,
                "original_storage":part_reports[i]["storage"],"original_compression":part_reports[i]["compression"],"original_tile_size":part_reports[i]["tile_size"]}));
        }
        let (unique_count, shared_count) = snapshots.finish(&mut pins)?;
        let (now, after) = digest_file(&dest, Some(stamp.len()))?;
        if !same_stamp(&stamp, &now) || after != sha {
            return err("reviewed multipart output changed on independent native reopen");
        }
        rows.push(json!({"frame":job.frame,"file":file,"bytes":stamp.len(),"sha256":sha}));
        reports.push(
            json!({"frame":job.frame,"unique_reviewed_file_snapshots":unique_count,
            "shared_reviewed_multipart_snapshots":shared_count,"parts":per_part}),
        );
        files.push((dest, stamp.len(), sha));
    }
    let part_schema=q.plates.iter().enumerate().map(|(i,l)|json!({"name":l.name,"part_index":i,
        "role":l.role,"id_channel":l.id_channel,"id_high_channel":l.id_high_channel,"stable_id_manifest_semantic_sha256":semantic_maps[i]})).collect::<Vec<_>>();
    let m = json!({"schema":SCHEMA,"width":q.width,"height":q.height,"first_frame":q.first_frame,
        "rate":{"num":q.rate.num,"den":q.rate.den},"gamut":q.gamut,"reference_white_nits":q.reference_white_nits,"association":q.association,
        "parts":part_schema,"frames":rows});
    let p = json!({"model":MODEL,"scope":"standard multipart OpenEXR v2 exact selected original deep part payload blocks, original native sample words and compressed IDManifest; only part names, part prefixes, absolute offsets and normalized chunk storage order rebuilt; no recompression or optical merge",
        "source_snapshot_and_final_rehash_verified":true,"exact_standard_multipart_part_identity_verified":true,"implicit_shared_metadata_inheritance":false,
        "aggregate_unique_encoded_source_bytes":MAX_BYTES-source_bytes,"aggregate_decoded_original_bytes":MAX_BYTES-decoded_bytes,
        "aggregate_original_samples":limits.max_samples.min(MAX_SAMPLES)-sample_budget,"aggregate_work":MAX_WORK-work,"frames":reports});
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, v)?;
        files.push((path, n, h));
    }
    if std::fs::read_dir(&stage.dir)?.count() != files.len() {
        return err("unreviewed multipart stage member");
    }
    for (path, n, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("reviewed native multipart packaged member SHA changed before publication");
        }
    }
    publish::sync_dir(&stage.dir)?;
    verify_originals(&pins)?;
    let dest = stage.dest.clone();
    let synced = stage.commit()?;
    Ok(
        json!({"package":{"directory":dest,"manifest_sha256":files[files.len()-2].2,"provenance_sha256":files[files.len()-1].2,"parent_directory_synced":synced,"manifest":m},"proof":p}),
    )
}
