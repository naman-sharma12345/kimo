//! Native deep AOV reassembly by exact caller-declared sample identity keys.
//! Identical counts alone do NOT establish identity. Equal-depth duplicates,
//! missing anchors and contradictory registration fail closed. No optical
//! compositing, pixel resampling, tolerance matching or guessed ID semantics.
use super::*;

const MAX_INPUTS: usize = 8;
const MAX_ANCHORS: usize = 8;
const MAX_CHUNK_VALIDATIONS: usize = 262_144;
const MAX_KEY_CONTRIBUTIONS: u64 = 256_000_000;
type Key = [u8; MAX_ANCHORS * 4];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    source_path: PathBuf,
    part_index: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    inputs: Vec<Input>,
    anchors: Vec<String>,
    path: PathBuf,
    #[serde(default)]
    allow_reorder: bool,
    #[serde(default)]
    metadata_keys: Vec<String>,
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    compression: OutputCompression,
}

fn key(row: &RawRow, i: usize, anchor: &[(usize, usize)]) -> Key {
    // Native bits, including a float-bit-encoded ID. The key tuple has fixed
    // channel types/sizes across inputs and is never interpreted numerically.
    let mut k = [0u8; MAX_ANCHORS * 4];
    let mut at = 0;
    for &(ch, size) in anchor {
        k[at..at + size].copy_from_slice(&row.planes[ch][i * size..(i + 1) * size]);
        at += size;
    }
    k
}
fn same_channel(a: &Channel, b: &Channel) -> bool {
    a.name == b.name && a.kind == b.kind && a.size == b.size && a.p_linear == b.p_linear
}
fn path_ok(p: &Path) -> Res<()> {
    if p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
        Ok(())
    } else {
        err("deep channel join requires .exr paths")
    }
}
#[derive(Default)]
struct ReorderStats {
    pixels: u64,
    input_pixels: u64,
    moved_samples: u64,
}

/// Return one optional secondary gather list per input for this pixel.
/// The primary's order never changes; None means contiguous original order.
fn correspondence(
    rows: &[RawRow],
    anchors: &[Vec<(usize, usize)>],
    from: usize,
    to: usize,
    allow: bool,
    stats: &mut ReorderStats,
) -> Res<Vec<Option<Vec<usize>>>> {
    let mut primary = Vec::with_capacity(to - from);
    for i in from..to {
        primary.push(key(&rows[0], i, &anchors[0]));
    }
    let mut unique = primary.clone();
    unique.sort_unstable();
    if unique.windows(2).any(|k| k[0] == k[1]) {
        return err("ambiguous duplicate primary anchor tuple in deep pixel");
    }
    let mut gather = Vec::with_capacity(rows.len());
    gather.push(None);
    let mut any = false;
    for j in 1..rows.len() {
        let row = &rows[j];
        let anchor = &anchors[j];
        if primary
            .iter()
            .enumerate()
            .all(|(k, v)| key(row, from + k, anchor) == *v)
        {
            // Positional equality with the already proved-unique primary
            // establishes the same unique keys, no secondary map required.
            gather.push(None);
            continue;
        }
        if !allow {
            return err(
                "deep sample anchor order/key differs; unique exact reorder requires allow_reorder",
            );
        }
        let mut positions = BTreeMap::new();
        for i in from..to {
            if positions.insert(key(row, i, anchor), i).is_some() {
                return err("ambiguous duplicate secondary anchor tuple in deep pixel");
            }
        }
        let indices: Vec<_> = primary
            .iter()
            .map(|k| {
                positions
                    .get(k)
                    .copied()
                    .ok_or("missing matching deep sample anchor")
            })
            .collect::<Result<_, _>>()?;
        // Counts equal, both sets unique and every primary key found => exact
        // bijection. This is not sorting by approximate Z or object label.
        any = true;
        stats.input_pixels += 1;
        stats.moved_samples += indices
            .iter()
            .enumerate()
            .filter(|(i, k)| from + *i != **k)
            .count() as u64;
        gather.push(Some(indices));
    }
    if any {
        stats.pixels += 1;
    }
    Ok(gather)
}

struct Assembly {
    channels: Vec<Channel>,
    // output lexicographic name -> first source and native channel slot
    sources: Vec<(usize, usize)>,
    anchors: Vec<Vec<(usize, usize)>>,
    stride: usize,
}
fn assembly(readers: &[RawReader], names: &[String]) -> Res<Assembly> {
    if names.is_empty() || names.len() > MAX_ANCHORS {
        return err("deep join requires 1..8 explicit anchor channels");
    }
    let set: BTreeSet<&[u8]> = names.iter().map(|n| n.as_bytes()).collect();
    if set.len() != names.len() || set.contains(b"".as_slice()) {
        return err("deep join anchor names must be nonempty and distinct");
    }
    let mut anchors = Vec::with_capacity(readers.len());
    let mut first_specs = Vec::with_capacity(names.len());
    let mut joined: BTreeMap<Vec<u8>, (usize, usize, Channel)> = BTreeMap::new();
    for (j, reader) in readers.iter().enumerate() {
        let mut indices = Vec::with_capacity(names.len());
        for (k, name) in names.iter().enumerate() {
            let i = reader
                .output_channels
                .iter()
                .position(|c| c.name == name.as_bytes())
                .ok_or("anchor channel missing from a deep join source")?;
            let c = &reader.output_channels[i];
            if j == 0 {
                first_specs.push(c.clone())
            } else if !same_channel(&first_specs[k], c) {
                return err("deep join anchor native type or pLinear differs");
            }
            indices.push((i, c.size));
        }
        anchors.push(indices);
        for (i, c) in reader.output_channels.iter().enumerate() {
            if let Some((_, _, old)) = joined.get(c.name.as_slice()) {
                if !set.contains(c.name.as_slice()) {
                    return err(
                        "duplicate non-anchor deep channel; extract disjoint AOV sets first",
                    );
                }
                if !same_channel(old, c) {
                    return err("duplicate anchor native channel declaration differs");
                }
            } else {
                joined.insert(c.name.clone(), (j, i, c.clone()));
                if joined.len() > 256 {
                    return err("deep join output exceeds 256 native channels");
                }
            }
        }
    }
    let mut sources = Vec::with_capacity(joined.len());
    let mut channels = Vec::with_capacity(joined.len());
    for (_, (j, i, c)) in joined {
        sources.push((j, i));
        channels.push(c);
    }
    let stride = channels.iter().map(|c| c.size).sum();
    Ok(Assembly {
        channels,
        sources,
        anchors,
        stride,
    })
}
fn assemble(rows: &[RawRow], a: &Assembly, allow: bool, stats: &mut ReorderStats) -> Res<RawRow> {
    let p = &rows[0];
    if rows.iter().skip(1).any(|r| r.ends != p.ends) {
        return err("deep join pixel sample counts differ");
    }
    let n = p.n();
    let mut out = RawRow {
        ends: p.ends.clone(),
        planes: a
            .channels
            .iter()
            .map(|c| Vec::with_capacity(n * c.size))
            .collect(),
    };
    let mut from = 0;
    for (x, &to) in p.ends.iter().enumerate() {
        if x % 256 == 0 {
            crate::guard::check();
        }
        if to == from {
            continue;
        }
        // The overwhelmingly common one-sample pixel needs no map, sort
        // or per-pixel heap allocation. Its exact key either agrees or not.
        if to - from == 1 {
            let k = key(&rows[0], from, &a.anchors[0]);
            if rows
                .iter()
                .zip(&a.anchors)
                .skip(1)
                .any(|(row, anchor)| key(row, from, anchor) != k)
            {
                return err("missing matching deep sample anchor");
            }
            for (k, (&(j, i), c)) in a.sources.iter().zip(&a.channels).enumerate() {
                out.planes[k].extend_from_slice(&rows[j].planes[i][from * c.size..to * c.size]);
            }
            from = to;
            continue;
        }
        let gather = correspondence(rows, &a.anchors, from, to, allow, stats)?;
        for (k, (&(j, i), c)) in a.sources.iter().zip(&a.channels).enumerate() {
            let src = &rows[j].planes[i];
            let dst = &mut out.planes[k];
            if let Some(indices) = &gather[j] {
                for &sample in indices {
                    dst.extend_from_slice(&src[sample * c.size..(sample + 1) * c.size]);
                }
            } else {
                dst.extend_from_slice(&src[from * c.size..to * c.size]);
            }
        }
        from = to;
    }
    Ok(out)
}

pub fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep channel join: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    let count = r.inputs.len();
    if !(2..=MAX_INPUTS).contains(&count) {
        return err("deep join requires 2..8 original channel plates");
    }
    if r.anchors.is_empty()
        || r.anchors.len() > MAX_ANCHORS
        || r.anchors.iter().collect::<BTreeSet<_>>().len() != r.anchors.len()
        || r.anchors.iter().any(|n| n.is_empty())
    {
        return err("deep join requires 1..8 distinct nonempty anchor channels");
    }
    path_ok(&r.path)?;
    let dst_id = r.path.canonicalize().ok();
    for input in &r.inputs {
        path_ok(&input.source_path)?;
        if Some(input.source_path.canonicalize()?) == dst_id {
            return err("cannot overwrite deep join source");
        }
    }
    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    let fixed = (8u64 << 20) + count as u64 * (2 << 20);
    let available = memory
        .checked_sub(fixed)
        .ok_or("insufficient memory for raw deep join")?;
    if available == 0 {
        return err("insufficient memory for raw deep join");
    }
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let total = limits.max_samples.min(256_000_000) as usize;
    let bytes = (available / 4).min(128 << 20) as usize;
    let mut readers = Vec::<RawReader>::with_capacity(count);
    let mut total_samples = 0u64;
    let mut total_bytes = 0u64;
    let mut chunks = 0usize;
    let mut retained = 0u64;
    let mut agreed: Option<Attrs> = None;
    for input in &r.inputs {
        crate::guard::check();
        let source = Reader::open_impl(
            &input.source_path,
            input.part_index,
            false,
            None,
            limits.max_pixels,
            total,
            cap,
            band,
            bytes,
            true,
        )?;
        total_samples = total_samples
            .checked_add(source.declared_samples())
            .ok_or("deep join sample overflow")?;
        total_bytes = total_bytes
            .checked_add(source.declared_bytes())
            .ok_or("deep join byte overflow")?;
        chunks = chunks
            .checked_add(source.chunk_count())
            .ok_or("deep join chunk overflow")?;
        retained = retained
            .checked_add(source.retained_chunks_bytes() as u64)
            .ok_or("deep join memory overflow")?;
        if total_samples > total as u64
            || total_bytes > (16u64 << 30)
            || chunks > MAX_CHUNK_VALIDATIONS
            || retained > available
            || total_samples.saturating_mul(r.anchors.len() as u64) > MAX_KEY_CONTRIBUTIONS
        {
            return err("aggregate deep join sample/byte/chunk/key work or memory limit exceeded");
        }
        let reader = RawReader::new(source, None)?;
        if let Some(primary) = readers.first() {
            // Stronger than optical merging: data windows and all known
            // registration/color/time declarations (including absence) must
            // match, not just a common display or coincident depth values.
            if reader.source.lay != primary.source.lay {
                return err("deep join registered data/display window or metadata differs");
            }
        }
        let attrs = metadata(&reader, true, &r.metadata_keys)?;
        if let Some(old) = &agreed {
            if &attrs != old {
                return err("deep join requested custom metadata differs");
            }
        } else {
            agreed = Some(attrs);
        }
        readers.push(reader);
    }
    let a = assembly(&readers, &r.anchors)?;
    let layout = readers[0].source.lay.clone();
    let attrs = agreed.ok_or("missing deep join metadata")?;
    let dst = r.path.to_str().ok_or("invalid deep join output path")?;
    let mut stats = ReorderStats::default();
    let mut emitted = 0usize;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let process = || -> Res<()> {
            let mut writer = RawWriter::create(
                stage,
                &layout,
                &a.channels,
                attrs,
                r.tile_size,
                band,
                bytes,
                r.compression,
            )?;
            for y in 0..layout.h {
                crate::guard::check();
                let mut plan = retained
                    .checked_add(writer.retained())
                    .ok_or("deep join memory overflow")?;
                for reader in &readers {
                    plan = plan
                        .checked_add(reader.plan(y))
                        .ok_or("deep join memory overflow")?;
                }
                if plan > available {
                    return err("aggregate deep join input and output strip memory exceeds budget");
                }
                let rows: Vec<_> = readers
                    .iter_mut()
                    .map(|reader| reader.row(y))
                    .collect::<Res<_>>()?;
                let primary = &rows[0];
                if rows.iter().skip(1).any(|r| r.ends != primary.ends) {
                    return err("deep join pixel sample counts differ");
                }
                let mut previous = 0usize;
                let mut max_pixel = 0usize;
                for &n in &primary.ends {
                    max_pixel = max_pixel.max(n - previous);
                    previous = n;
                }
                let scratch = (1u64 << 20)
                    + layout.w as u64 * 16
                    + primary.n() as u64 * a.stride as u64 * 2
                    + a.channels.len() as u64 * 64
                    + max_pixel as u64 * (256 + count as u64 * 16);
                if plan.checked_add(scratch).is_none_or(|v| v > available) {
                    return err("aggregate deep join output/key scratch exceeds memory budget");
                }
                crate::resource_limits::reserve(usize::try_from(scratch)?)?;
                let output = assemble(&rows, &a, r.allow_reorder, &mut stats)?;
                emitted = emitted
                    .checked_add(output.n())
                    .ok_or("deep joined sample overflow")?;
                if emitted > total || emitted as u64 * a.stride as u64 > (16u64 << 30) {
                    return err("deep join output exceeds sample/byte limit");
                }
                writer.row(output)?;
            }
            for reader in &readers {
                if reader.source.samples as u64 != reader.source.declared_samples()
                    || reader.source.samples != emitted
                {
                    return err("deep join did not preserve each input's declared sample topology");
                }
                reader.source.unchanged()?;
            }
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    let channels:Vec<_>=a.channels.iter().zip(&a.sources).map(|(c,(j,_))|json!({"name":String::from_utf8_lossy(&c.name),"name_bytes_hex":if std::str::from_utf8(&c.name).is_err(){Some(c.name.iter().map(|b|format!("{b:02x}")).collect::<String>())}else{None},"source_index":j,"sample_type":match c.kind{0=>"UINT",1=>"HALF",_=>"FLOAT"},"p_linear":c.p_linear==1})).collect();
    let inputs:Vec<_>=readers.iter().zip(&r.inputs).map(|(v,input)|json!({"source_path":input.source_path,"part_index":v.source.part_index,"part_name":v.source.part_name,"samples":v.source.samples,"channels":v.output_channels.len()})).collect();
    Ok(
        json!({"path":dst,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},"tile_size":r.tile_size,"compression":r.compression.label(),
        "inputs":inputs,"input_samples":total_samples,"output_deep_samples":emitted,"channels":channels,"anchors":r.anchors,
        "data_window":layout.data,"display_window":layout.display,"copied_custom_metadata":r.metadata_keys,
        "native_sample_bits_preserved":true,"primary_sample_order_preserved":true,"optical_values_validated":false,
        "allow_reorder":r.allow_reorder,"reordered_pixels":stats.pixels,"reordered_input_pixels":stats.input_pixels,"moved_samples":stats.moved_samples,
        "correspondence":"exact_unique_native_anchor_tuple_per_registered_pixel"}),
    )
}
