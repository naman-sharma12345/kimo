//! Native multipart deep file packaging. The original checked compressed or
//! raw payloads are NOT re-encoded, sorted, flattened or optically merged.
//! Validate the very byte blocks we publish, then write a new multipart header,
//! part-index prefix and global offset table with normalized physical ordering.
use super::*;
use crate::deps::Sha256;

const MAX_PARTS: usize = 16;
const MAX_PIXEL_VISITS: u64 = 256_000_000;
const SHARED_OPTIONAL: &[&[u8]] = &[b"chromaticities", b"timeCode"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    name: String,
    source_path: PathBuf,
    part_index: Option<usize>,
    #[serde(default)]
    metadata_keys: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    parts: Vec<Input>,
    path: PathBuf,
    /// Explicit assertion that any missing optional EXR file-wide tags may
    /// inherit the sole matching defined value. No default metadata guessing.
    #[serde(default)]
    inherit_missing_shared_metadata: bool,
}
struct Prepared {
    input: Input,
    reader: RawReader,
    header: Attrs,
    inherited: Vec<String>,
    packed_bytes: u64,
    copied_payload: Option<Value>,
}
fn path_ok(p: &Path) -> Res<()> {
    if p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
        Ok(())
    } else {
        err("multipart deep assembly requires .exr paths")
    }
}
fn name_ok(n: &str) -> bool {
    !n.trim().is_empty() && n.len() <= 255 && !n.chars().any(char::is_control)
}
fn codec_label(v: u8) -> &'static str {
    match v {
        0 => "none",
        1 => "rle",
        2 => "zips",
        _ => unreachable!("validated deep compression"),
    }
}
fn tile_size(s: Storage) -> Option<[usize; 2]> {
    match s {
        Storage::Tile { tw, th, .. } => Some([tw, th]),
        _ => None,
    }
}
fn prepare(input: Input, reader: RawReader, reviewed: bool) -> Res<Prepared> {
    // Keep recognized independent camera/color/registration metadata and
    // explicitly requested permitted opaque custom attributes. Structural
    // payload declarations are the original validated attributes, not guessed
    // from a reconstructed float RGBA view. Source channel list bytes include
    // exact original case-sensitive names, native types and pLinear flags.
    let mut header = metadata(&reader, true, &input.metadata_keys)?;
    for key in [
        b"channels".as_slice(),
        b"dataWindow",
        b"displayWindow",
        b"compression",
        b"type",
        b"version",
        b"chunkCount",
    ] {
        header.insert(
            key.to_vec(),
            reader
                .attrs
                .get(key)
                .ok_or("missing validated deep structural attribute")?
                .clone(),
        );
    }
    if reader.source.is_tiled() {
        header.insert(
            b"tiles".to_vec(),
            reader
                .attrs
                .get(b"tiles".as_slice())
                .ok_or("missing validated deep tile declaration")?
                .clone(),
        );
    }
    header.insert(
        b"name".to_vec(),
        (b"string".to_vec(), input.name.as_bytes().to_vec()),
    );
    if reviewed {
        if !reader.source.explicit_chromaticities
            || reader.attrs.contains_key(b"multiView".as_slice())
            || reader.source.aces_container.is_some()
            || !input.metadata_keys.is_empty()
        {
            return err("reviewed multipart requires explicit physical chromaticities and supported original single-view metadata");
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
            header.insert(key.to_vec(),reader.attrs.get(key).ok_or("missing reviewed multipart per-part identity, chromatic profile or exact frame metadata")?.clone());
        }
        let (kind, raw) = &header[b"idManifest".as_slice()];
        if kind != b"idmanifest" {
            return err("reviewed multipart standard IDManifest attribute type required");
        }
        manifest_wire::decode(raw)?;
        if let Some((kind, raw)) = reader.attrs.get(b"deepImageState".as_slice()) {
            if kind != b"deepImageState" || raw.len() != 1 || raw[0] > 3 {
                return err("unsupported original multipart deepImageState");
            }
            header.insert(b"deepImageState".to_vec(), (kind.clone(), raw.clone()));
        }
    }
    // Move the original payloads into logical chunk order in the new file;
    // no change to samples within a chunk or to its count table/payload bytes.
    header.insert(b"lineOrder".to_vec(), (b"lineOrder".to_vec(), vec![0]));
    let packed_bytes = reader.source.chunks.iter().try_fold(0u64, |n, c| {
        n.checked_add(c.counts as u64)
            .and_then(|v| v.checked_add(c.data as u64))
            .ok_or("multipart packed payload size overflow")
    })?;
    Ok(Prepared {
        input,
        reader,
        header,
        inherited: Vec::new(),
        packed_bytes,
        copied_payload: None,
    })
}
fn shared(parts: &mut [Prepared], inherit: bool) -> Res<()> {
    let base = &parts[0];
    // OpenEXR multipart mandates a common physical display window and aspect.
    if parts[1..].iter().any(|p| {
        p.reader.source.lay.display != base.reader.source.lay.display
            || p.header.get(b"pixelAspectRatio".as_slice())
                != base.header.get(b"pixelAspectRatio".as_slice())
    }) {
        return err("multipart assembly display window or pixel aspect differs");
    }
    for &key in SHARED_OPTIONAL {
        let present: Vec<_> = parts.iter().filter_map(|p| p.header.get(key)).collect();
        if present.windows(2).any(|v| v[0] != v[1]) {
            return err("multipart assembly shared chromaticities or timeCode conflict");
        }
        if let Some(v) = present.first().map(|v| (**v).clone()) {
            if present.len() != parts.len() && !inherit {
                return err("multipart assembly shared optional metadata is missing in a selected part; provide matching tags or explicitly allow inheritance");
            }
            for p in parts.iter_mut() {
                if !p.header.contains_key(key) {
                    p.header.insert(key.to_vec(), v.clone());
                    p.inherited.push(String::from_utf8(key.to_vec())?);
                }
            }
        }
    }
    Ok(())
}
fn header_size(p: &Prepared) -> Res<usize> {
    if p.header.len() > 256 {
        return err("multipart deep output part exceeds attribute limit");
    }
    p.header.iter().try_fold(1usize, |n, (key, (typ, v))| {
        n.checked_add(key.len() + typ.len() + 6)
            .and_then(|n| n.checked_add(v.len()))
            .ok_or_else(|| "multipart deep header size overflow".into())
    })
}
/// Read original packed blocks once, validate the actual compressed/raw bytes
/// we will write, and preserve exactly those owned byte vectors. Never seek
/// back and copy an unvalidated second read of the same source chunk.
fn checked_chunk(
    src: &mut Reader,
    i: usize,
    retained: u64,
    available: u64,
    strip_rows: &mut Vec<usize>,
) -> Res<(Vec<u8>, Vec<u8>)> {
    let c = src.chunks[i];
    let (cw, ch, nw, nh) = src.storage.shape(src.lay.w, src.lay.h, i);
    // Original packed counts/sample buffer, exact bounded decode buffers,
    // rearranged payload and any Vec growth, count row/end arrays, compressor
    // scratch. Only one actual chunk (not the whole frame or tile band) is
    // copied; declaration caps still apply to the entire source strip.
    let scratch = (2u64 << 20) + (nw as u64 * nh as u64) * 40 + c.raw as u64 * 4;
    if retained.checked_add(scratch).is_none_or(|n| n > available) {
        return err("multipart assembly checked chunk exceeds aggregate memory budget");
    }
    crate::resource_limits::reserve(usize::try_from(scratch)?)?;
    src.f.seek(SeekFrom::Start(c.offset))?;
    let mut counts = vec![0; c.counts];
    src.f.read_exact(&mut counts)?;
    let count_size = if src.codec == 0 {
        c.counts
    } else {
        cw * ch * 4
    };
    let decoded = unpack(&mut counts.as_slice(), c.counts, count_size, src.codec)?;
    let rows = src.count_rows(c, cw, ch, &decoded)?;
    drop(decoded);
    // Existing stitched native/optical readers enforce a total sample cap per
    // real row across all horizontal tiles. Packaging doesn't stitch samples,
    // but cannot accidentally bypass that same full-row cap.
    if let Storage::Tile { nx, .. } = src.storage {
        if i % nx == 0 {
            strip_rows.clear();
            strip_rows.resize(ch, 0);
        }
        if strip_rows.len() != ch {
            return err("inconsistent multipart source tile strip height");
        }
        for (sum, (_, n)) in strip_rows.iter_mut().zip(&rows) {
            *sum = sum
                .checked_add(*n)
                .ok_or("multipart source row sample overflow")?;
            if *sum > src.row_limit {
                return err("multipart source tiled row exceeds sample limit");
            }
        }
    }
    drop(rows);
    let mut data = vec![0; c.data];
    src.f.read_exact(&mut data)?;
    let raw = unpack(&mut data.as_slice(), c.data, c.raw, src.codec)?;
    drop(raw);
    crate::guard::check();
    Ok((counts, data))
}
struct PackedHasher {
    counts: Sha256,
    samples: Sha256,
    chunks: usize,
    bytes: u64,
}
impl PackedHasher {
    fn new() -> Self {
        Self {
            counts: Sha256::new(),
            samples: Sha256::new(),
            chunks: 0,
            bytes: 0,
        }
    }
    fn push(&mut self, counts: &[u8], samples: &[u8]) -> Res<()> {
        self.counts.update(&(counts.len() as u64).to_le_bytes());
        self.counts.update(counts);
        self.samples.update(&(samples.len() as u64).to_le_bytes());
        self.samples.update(samples);
        self.chunks += 1;
        self.bytes = self
            .bytes
            .checked_add((counts.len() + samples.len()) as u64)
            .ok_or("reviewed packed payload byte overflow")?;
        Ok(())
    }
    fn finish(self) -> Value {
        json!({"chunks":self.chunks,"packed_payload_bytes":self.bytes,
            "packed_count_blocks_length_prefixed_sha256":self.counts.finish_hex(),"packed_sample_blocks_length_prefixed_sha256":self.samples.finish_hex()})
    }
}
/// Independent exact selected packed-block verification on native reopen.
/// The digest uses the actual compressed/raw block lengths and bytes in
/// logical coordinate order, not offsets or reconstructed FLOAT values.
pub(super) fn verify_packed(src: &mut Reader, available: u64) -> Res<Value> {
    let retained = src.retained_chunks_bytes() as u64;
    let mut stripe = Vec::new();
    let mut h = PackedHasher::new();
    for i in 0..src.chunks.len() {
        crate::guard::check();
        let (counts, data) = checked_chunk(src, i, retained, available, &mut stripe)?;
        h.push(&counts, &data)?;
    }
    if src.samples as u64 != src.declared_samples() {
        return err("reviewed multipart packed reopen missed original records");
    }
    src.unchanged()?;
    Ok(h.finish())
}
fn chunk_prefix(f: &mut impl Write, src: &Reader, part: usize, i: usize) -> Res<()> {
    f.write_all(&(part as u32).to_le_bytes())?;
    match src.storage {
        Storage::Scan { lines } => {
            let y = i32::try_from(i64::from(src.lay.data[1]) + (i * lines) as i64)?;
            f.write_all(&y.to_le_bytes())?;
        }
        Storage::Tile { nx, .. } => {
            for v in [i % nx, i / nx, 0, 0] {
                f.write_all(&(v as i32).to_le_bytes())?;
            }
        }
    }
    let c = src.chunks[i];
    for n in [c.counts, c.data, c.raw] {
        f.write_all(&(n as u64).to_le_bytes())?;
    }
    Ok(())
}
pub fn run(a: &Value) -> Result<Value, String> {
    inner(a, false).map_err(|e| format!("multipart deep assembly: {e}"))
}
pub(super) fn run_reviewed(a: &Value) -> Res<Value> {
    inner(a, true)
}
fn inner(a: &Value, reviewed: bool) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    if !(2..=MAX_PARTS).contains(&r.parts.len()) {
        return err("multipart deep assembly requires 2..16 explicit selected parts");
    }
    path_ok(&r.path)?;
    if reviewed && r.inherit_missing_shared_metadata {
        return err("reviewed multipart refuses implicit shared metadata inheritance");
    }
    let mut names = BTreeSet::new();
    let dst_id = r.path.canonicalize().ok();
    for input in &r.parts {
        path_ok(&input.source_path)?;
        if !name_ok(&input.name) || !names.insert(&input.name) {
            return err("multipart deep part names must be distinct, nonempty printable strings of at most 255 bytes");
        }
        if Some(input.source_path.canonicalize()?) == dst_id {
            return err("cannot overwrite a multipart deep source");
        }
    }
    drop(names);
    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    // Each selected reader retains selected original header/native channels,
    // and one reconstructed header. The 1 MiB source multipart header cap
    // applies across all of its original parts, not merely the selected one.
    let fixed = (12u64 << 20) + (r.parts.len() as u64) * (4 << 20);
    let available = memory
        .checked_sub(fixed)
        .ok_or("insufficient multipart deep assembly memory")?;
    if available == 0 {
        return err("insufficient multipart deep assembly memory");
    }
    crate::resource_limits::reserve(usize::try_from(fixed)?)?;
    let row_limit = (available / 256).min(524_288) as usize;
    let band_limit = (available / 192).min(4_194_304) as usize;
    let byte_limit = (available / 4).min(128 << 20) as usize;
    let sample_limit = limits.max_samples.min(256_000_000);
    let mut prepared = Vec::with_capacity(r.parts.len());
    let mut source_ids = BTreeSet::new();
    let (mut samples, mut raw_bytes, mut packed_bytes, mut pixel_visits, mut retained) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    let (mut selected_chunks, mut validated_chunks) = (0usize, 0usize);
    for input in r.parts {
        crate::guard::check();
        let src = Reader::open_impl(
            &input.source_path,
            input.part_index,
            false,
            None,
            limits.max_pixels,
            sample_limit as usize,
            row_limit,
            band_limit,
            byte_limit,
            true,
        )?;
        if !source_ids.insert((input.source_path.canonicalize()?, src.part_index)) {
            return err("duplicate selected source part in multipart assembly");
        }
        let p = prepare(input, RawReader::new(src, None)?, reviewed)?;
        let src = &p.reader.source;
        samples = samples
            .checked_add(src.declared_samples())
            .ok_or("multipart sample overflow")?;
        raw_bytes = raw_bytes
            .checked_add(src.declared_bytes())
            .ok_or("multipart decoded-byte overflow")?;
        packed_bytes = packed_bytes
            .checked_add(p.packed_bytes)
            .ok_or("multipart packed-byte overflow")?;
        pixel_visits = pixel_visits
            .checked_add(src.lay.w as u64 * src.lay.h as u64)
            .ok_or("multipart pixel visit overflow")?;
        selected_chunks = selected_chunks
            .checked_add(src.chunks.len())
            .ok_or("multipart selected chunk overflow")?;
        validated_chunks = validated_chunks
            .checked_add(src.chunk_count())
            .ok_or("multipart validated chunk overflow")?;
        retained = retained
            .checked_add(src.retained_chunks_bytes() as u64)
            .ok_or("multipart retained chunk overflow")?;
        if samples > sample_limit
            || raw_bytes > (16u64 << 30)
            || packed_bytes > (16u64 << 30)
            || selected_chunks > MAX_CHUNKS
            || validated_chunks > MAX_CHUNKS
            || pixel_visits > MAX_PIXEL_VISITS
            || retained > available
        {
            return err("aggregate multipart samples, decoded/packed payload bytes, chunks, pixel visits or memory exceed limits");
        }
        prepared.push(p);
    }
    shared(&mut prepared, r.inherit_missing_shared_metadata)?;
    let header_bytes = prepared.iter().try_fold(1usize, |n, p| -> Res<usize> {
        n.checked_add(header_size(p)?)
            .ok_or_else(|| "multipart header size overflow".into())
    })?;
    if header_bytes > HEADER_MAX {
        return err("multipart output cumulative header exceeds 1 MiB");
    }
    let long = prepared.iter().any(|p| {
        p.reader.output_channels.iter().any(|c| c.name.len() > 31)
            || p.header
                .iter()
                .any(|(k, (t, _))| k.len() > 31 || t.len() > 31)
    });
    // Account output offset storage and deterministic zero placeholder table
    // separately from all source chunk tables before staging anything.
    retained = retained
        .checked_add(selected_chunks as u64 * 16)
        .ok_or("multipart offset memory overflow")?;
    if retained > available {
        return err("multipart source/output offset tables exceed memory budget");
    }
    crate::resource_limits::reserve(selected_chunks * 16)?;
    let dst = r
        .path
        .to_str()
        .ok_or("invalid multipart deep destination")?;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let mut process = || -> Res<()> {
            let mut f = BufWriter::new(File::create(stage)?);
            f.write_all(&MAGIC)?;
            f.write_all(&(if long { 0x1c02u32 } else { 0x1802u32 }).to_le_bytes())?;
            for p in &prepared {
                for (key, (typ, val)) in &p.header {
                    attr(&mut f, key, typ, val)?;
                }
                f.write_all(&[0])?;
            }
            f.write_all(&[0])?; // required extra multipart header terminator
            let table = f.stream_position()?;
            f.write_all(&vec![0; selected_chunks * 8])?;
            let mut offsets = Vec::with_capacity(selected_chunks);
            for (part, p) in prepared.iter_mut().enumerate() {
                let src = &mut p.reader.source;
                let mut strip_rows = Vec::new();
                let mut payload = reviewed.then(PackedHasher::new);
                for i in 0..src.chunks.len() {
                    crate::guard::check();
                    let (counts, data) =
                        checked_chunk(src, i, retained, available, &mut strip_rows)?;
                    if let Some(h) = payload.as_mut() {
                        h.push(&counts, &data)?;
                    }
                    offsets.push(f.stream_position()?);
                    chunk_prefix(&mut f, src, part, i)?;
                    f.write_all(&counts)?;
                    f.write_all(&data)?;
                }
                if src.samples as u64 != src.declared_samples() {
                    return err("multipart source did not consume every declared sample");
                }
                src.unchanged()?;
                p.copied_payload = payload.map(PackedHasher::finish);
            }
            if offsets.len() != selected_chunks {
                return err("incomplete multipart output offset table");
            }
            for p in &prepared {
                p.reader.source.unchanged()?;
            }
            f.seek(SeekFrom::Start(table))?;
            for o in offsets {
                f.write_all(&o.to_le_bytes())?;
            }
            f.flush()?;
            Ok(())
        };
        process().map_err(|e| e.to_string())
    })?;
    let reports:Vec<_>=prepared.iter().enumerate().map(|(i,p)| {
        let src=&p.reader.source;
        let mut report=json!({"name":p.input.name,"part_index":i,"source_path":p.input.source_path,"source_part_index":src.part_index,"source_part_name":src.part_name,
               "storage":if src.is_tiled(){"deeptile"}else{"deepscanline"},"tile_size":tile_size(src.storage),"compression":codec_label(src.codec),
               "native_channels":p.reader.output_channels.len(),"samples":src.samples,"chunks":src.chunks.len(),"packed_payload_bytes":p.packed_bytes,"decoded_sample_bytes":src.declared_bytes(),
               "data_window":src.lay.data,"display_window":src.lay.display,"copied_custom_metadata":p.input.metadata_keys, "inherited_shared_metadata":p.inherited});
        if let Some(h)=&p.copied_payload{report["copied_packed_payload"]=h.clone();}
        report
    }).collect();
    Ok(
        json!({"path":dst,"format":"multipart_deep_exr","part_count":prepared.len(),"parts":reports,"source_files_untouched":true,"native_channel_declarations_preserved":true,"native_sample_bits_and_order_preserved":true,"original_packed_payload_bytes_preserved":true,"optical_merge":false,"recompression_applied":false,"physical_chunk_order":"increasing_y","input_samples":samples,"input_decoded_sample_bytes":raw_bytes,"packed_payload_bytes":packed_bytes,"selected_chunks":selected_chunks,"validated_source_chunks":validated_chunks,"inherit_missing_shared_metadata":r.inherit_missing_shared_metadata}),
    )
}
