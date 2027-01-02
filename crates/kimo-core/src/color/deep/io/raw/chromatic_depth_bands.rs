//! Exhaustive physical depth-band partition of original component-associated
//! optical records. A split is a homogeneous interval restriction (not a
//! new density estimate); original native words remain intact where unsplit.
use super::*;

const MODEL: &str = "reviewed_native_chromatic_deep_depth_bands_v1";
const SCHEMA: &str = "kimo.verified-chromatic-deep-depth-bands.1";
const BAND_SCHEMA: &str = "kimo.verified-deep-exr-sequence.1";
const MAX_OUTPUT: u64 = 4 << 30;
const FIXED: u64 = 96 << 20;

struct Config {
    shot: Request,
    requested_cuts: Vec<f64>,
    cuts: Vec<f32>,
    groups: Vec<LightGroup>,
    compression: OutputCompression,
}
fn config(a: &Value) -> Res<Config> {
    let mut v = a.clone();
    let o = v
        .as_object_mut()
        .ok_or("expected reviewed chromatic depth partition")?;
    if o.contains_key("selection") || o.contains_key("gain_rgb") || o.contains_key("tile_size") {
        return err("depth partition is exhaustive across original material IDs, not selection, gain, or tiled output");
    }
    let requested_cuts: Vec<f64> = serde_json::from_value(
        o.remove("cuts")
            .ok_or("missing reviewed physical depth cuts")?,
    )?;
    let cuts: Vec<f32> = requested_cuts.iter().map(|v| *v as f32).collect();
    if !(1..=7).contains(&cuts.len())
        || cuts.iter().any(|v| !v.is_finite() || *v <= 0.)
        || cuts.windows(2).any(|x| x[0] >= x[1])
    {
        return err(
            "depth partition requires 1..7 finite strictly increasing positive binary32 cuts",
        );
    }
    let names: Vec<String> = o
        .remove("recorded_light_groups")
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let contract = o
        .remove("additive_group_contract")
        .map(serde_json::from_value::<String>)
        .transpose()?;
    if names.len() > 8
        || (!names.is_empty() && contract.as_deref() != Some(GROUP_CONTRACT))
        || (names.is_empty() && contract.is_some())
    {
        return err("depth partition optional recorded light groups require explicit disjoint component-associated additive contract");
    }
    let mut groups = Vec::new();
    let mut seen = BTreeSet::new();
    for name in names {
        if name.is_empty()
            || name.len() > 32
            || !name.as_bytes()[0].is_ascii_alphabetic()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || !seen.insert(name.to_ascii_lowercase())
        {
            return err("depth partition requires bounded unique recorded light group names");
        }
        groups.push(LightGroup {
            name,
            gain_rgb: [1.; 3],
        });
    }
    groups.sort_by(|a, b| a.name.cmp(&b.name));
    let compression = o
        .remove("compression")
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or(OutputCompression::Zips);
    o.insert("selection".into(), json!([]));
    let shot: Request = serde_json::from_value(v)?;
    shot.admit_profile(true, false)?;
    let visits = u64::from(shot.width)
        * u64::from(shot.height)
        * shot.frames.len() as u64
        * (cuts.len() + 1) as u64;
    if visits > MAX_PIXELS.min(crate::resource_limits::current().max_samples) {
        return err("aggregate reviewed depth-band raster visit limit exceeded");
    }
    Ok(Config {
        shot,
        requested_cuts,
        cuts,
        groups,
        compression,
    })
}
struct Ledger {
    counts: Sha256,
    words: Vec<Sha256>,
    samples: u64,
}
impl Ledger {
    fn new(ch: &[Channel]) -> Self {
        Self {
            counts: Sha256::new(),
            words: ch.iter().map(|_| Sha256::new()).collect(),
            samples: 0,
        }
    }
    fn row(&mut self, r: &RawRow) -> Res<()> {
        let mut lo = 0;
        for &hi in &r.ends {
            let n = hi
                .checked_sub(lo)
                .filter(|n| *n <= PER_PIXEL)
                .ok_or("depth partition per-pixel sample limit")?;
            self.counts.update(&u32::try_from(n)?.to_le_bytes());
            lo = hi;
        }
        for (h, b) in self.words.iter_mut().zip(&r.planes) {
            h.update(b);
        }
        self.samples = self
            .samples
            .checked_add(r.n() as u64)
            .ok_or("depth ledger count overflow")?;
        Ok(())
    }
    fn finish(self, ch: &[Channel]) -> Value {
        json!({"sample_count_u32le_sha256":self.counts.finish_hex(),"samples":self.samples,
            "native_planes_sha256":ch.iter().zip(self.words).map(|(c,h)|(String::from_utf8_lossy(&c.name).to_string(),h.finish_hex())).collect::<BTreeMap<_,_>>()})
    }
}
#[derive(Default, Serialize)]
struct Stats {
    original_records: u64,
    point_records: u64,
    volume_records: u64,
    split_originals: u64,
    complete_fragments: u64,
    clipped_fragments: u64,
    total_fragments: u64,
}
/// The clipped interval fraction is calculated in f64 from the original
/// representable native depths and canonical binary32 cuts. No alpha-linear
/// blending or arbitrary resampling is legal for a homogeneous volume.
fn restricted_opacity(a: f32, f: f64) -> Res<(f32, f64)> {
    if !(0. < f && f <= 1.) || !a.is_finite() || !(0. ..=1.).contains(&a) {
        return err("invalid depth-band homogeneous fraction or original opacity");
    }
    if a == 0. {
        return Ok((a, f));
    }
    if a == 1. {
        return Ok((a, 1.));
    }
    let x = f64::from(a);
    let exact = -(f * (-x).ln_1p()).exp_m1();
    let native = exact as f32;
    if !exact.is_finite() || !(0. < native && native < 1.) {
        return err("finite positive depth-band extinction rounds to transparent or infinitely opaque FLOAT endpoint");
    }
    let factor = exact / x;
    if !factor.is_finite() || factor <= 0. || factor > 1. + 1e-12 {
        return err("invalid retained homogeneous associated source fraction");
    }
    Ok((native, factor.min(1.)))
}
fn scaled(v: f32, f: f64) -> Res<[u8; 4]> {
    let n = (f64::from(v) * f) as f32;
    if !n.is_finite() {
        return err("depth-band associated radiance exceeds finite FLOAT storage");
    }
    Ok(n.to_le_bytes())
}
fn depth_word(c: &Channel, v: f32) -> Res<Vec<u8>> {
    if c.kind == 2 {
        return Ok(v.to_le_bytes().to_vec());
    }
    let h = f16::from_f32(v);
    if h.to_f32().to_bits() != v.to_bits() {
        return err("clipped physical depth is not exactly representable in original HALF channel");
    }
    Ok(h.to_bits().to_le_bytes().to_vec())
}
fn push_original(row: &RawRow, ch: &[Channel], j: usize, out: &mut RawRow) {
    for (i, c) in ch.iter().enumerate() {
        out.planes[i].extend_from_slice(&row.planes[i][j * c.size..(j + 1) * c.size]);
    }
}
fn replace_tail(out: &mut RawRow, i: usize, word: &[u8]) {
    let p = &mut out.planes[i];
    let at = p.len() - word.len();
    p[at..].copy_from_slice(word);
}
fn bounds(cuts: &[f32], i: usize) -> (f32, Option<f32>) {
    (if i == 0 { 0. } else { cuts[i - 1] }, cuts.get(i).copied())
}
fn split_row(
    row: &RawRow,
    ch: &[Channel],
    route: &Routes,
    groups: &[GroupRoute],
    map: &Mapping,
    cuts: &[f32],
    stats: &mut Stats,
    work: &mut usize,
) -> Res<Vec<RawRow>> {
    route.ids.validate_row(row)?;
    let bins = cuts.len() + 1;
    let mut out: Vec<_> = (0..bins)
        .map(|_| RawRow::empty(row.ends.len(), ch.len()))
        .collect();
    let mut totals = vec![0; bins];
    let back = route.back.ok_or("depth-band requires explicit ZBack")?;
    let op = route
        .component_a
        .ok_or("depth-band requires component opacity")?;
    let a_slots = [op[0], op[1], op[2], route.rgba[3]];
    let mut lo = 0;
    for &hi in &row.ends {
        let n = hi
            .checked_sub(lo)
            .filter(|n| *n <= PER_PIXEL)
            .ok_or("invalid original pixel sample count")?;
        charge(work, bins + n * (24 + bins * (16 + groups.len() * 3)))?;
        for j in lo..hi {
            if j % 1024 == 0 {
                crate::guard::check();
            }
            if map.known.binary_search(&route.ids.read(row, j)?).is_err() {
                return err("depth partition original has undeclared native sample identity");
            }
            let get = |i| Optical::value(ch, row, i, j);
            let z = get(route.z)?;
            let zb = get(back)?;
            if z < 0. || zb < z {
                return err("depth partition requires nonnegative original Z and ZBack >= Z");
            }
            let a = [
                get(a_slots[0])?,
                get(a_slots[1])?,
                get(a_slots[2])?,
                get(a_slots[3])?,
            ];
            if a.iter().any(|a| !(0. ..=1.).contains(a)) {
                return err("original depth-band component/general opacity outside [0,1]");
            }
            let rgb = [
                get(route.rgba[0])?,
                get(route.rgba[1])?,
                get(route.rgba[2])?,
            ];
            let mut group_values = [[0.; 3]; 8];
            for (i, g) in groups.iter().enumerate() {
                for c in 0..3 {
                    group_values[i][c] = get(g.slots[c])?;
                }
            }
            stats.original_records += 1;
            if z == zb {
                stats.point_records += 1;
                stats.complete_fragments += 1;
                stats.total_fragments += 1;
                let i = cuts.partition_point(|x| *x <= z);
                push_original(row, ch, j, &mut out[i]);
                totals[i] += 1;
                continue;
            }
            stats.volume_records += 1;
            let mut fragments = 0;
            for (i, o) in out.iter_mut().enumerate() {
                let (near, far) = bounds(cuts, i);
                let left = z.max(near);
                let right = far.map_or(zb, |f| zb.min(f));
                if left >= right {
                    continue;
                }
                fragments += 1;
                push_original(row, ch, j, o);
                totals[i] += 1;
                if left == z && right == zb {
                    stats.complete_fragments += 1;
                    continue;
                }
                stats.clipped_fragments += 1;
                if left != z {
                    replace_tail(o, route.z, &depth_word(&ch[route.z], left)?);
                }
                if right != zb {
                    replace_tail(o, back, &depth_word(&ch[back], right)?);
                }
                let fraction =
                    (f64::from(right) - f64::from(left)) / (f64::from(zb) - f64::from(z));
                for c in 0..4 {
                    let (opacity, factor) = restricted_opacity(a[c], fraction)?;
                    replace_tail(o, a_slots[c], &opacity.to_le_bytes());
                    if c < 3 {
                        replace_tail(o, route.rgba[c], &scaled(rgb[c], factor)?);
                        for (k, g) in groups.iter().enumerate() {
                            replace_tail(o, g.slots[c], &scaled(group_values[k][c], factor)?);
                        }
                    }
                }
            }
            if fragments == 0 {
                return err("original volume lost by exhaustive depth partition");
            }
            if fragments > 1 {
                stats.split_originals += 1;
            }
            stats.total_fragments += fragments;
        }
        for (i, o) in out.iter_mut().enumerate() {
            o.ends.push(totals[i]);
        }
        lo = hi;
    }
    Ok(out)
}
fn validate_band(
    row: &RawRow,
    ch: &[Channel],
    route: &Routes,
    groups: &[GroupRoute],
    map: &Mapping,
    interval: (f32, Option<f32>),
) -> Res<()> {
    route.ids.validate_row(row)?;
    let back = route.back.ok_or("missing output band depth")?;
    let op = route
        .component_a
        .ok_or("missing output component opacity")?;
    for j in 0..row.n() {
        if j % 1024 == 0 {
            crate::guard::check();
        }
        if map.known.binary_search(&route.ids.read(row, j)?).is_err() {
            return err("reopened depth-band undeclared native identity");
        }
        let get = |i| Optical::value(ch, row, i, j);
        let z = get(route.z)?;
        let zb = get(back)?;
        if z < interval.0
            || zb < z
            || interval
                .1
                .is_some_and(|end| if z == zb { z >= end } else { zb > end })
        {
            return err("reopened native record lies outside its reviewed half-open depth band");
        }
        for a in op.into_iter().chain([route.rgba[3]]) {
            if !(0. ..=1.).contains(&get(a)?) {
                return err("reopened depth-band invalid opacity");
            }
        }
        for i in route.rgba[..3]
            .iter()
            .copied()
            .chain(groups.iter().flat_map(|g| g.slots))
        {
            get(i)?;
        }
    }
    Ok(())
}
fn reserve_partition_row(r: &RawReader, y: usize, w: &[RawWriter], available: u64) -> Res<()> {
    // Every output row contains at most the original row population; bound
    // all copies, input strip and writer scratch simultaneously.
    let need = (r.source.retained_chunks_bytes() as u64)
        .checked_add(
            r.plan(y)
                .checked_mul(w.len() as u64 + 1)
                .ok_or("depth partition source row plan overflow")?,
        )
        .and_then(|n| n.checked_add(w.iter().map(RawWriter::retained).sum::<u64>()))
        .and_then(|n| n.checked_add(4 << 20))
        .ok_or("depth partition row memory overflow")?;
    if need > available {
        return err("depth partition aggregate row/writer memory limit");
    }
    crate::resource_limits::reserve(usize::try_from(FIXED + need)?)?;
    Ok(())
}
fn scan_bound(
    layout: &Layout,
    header: &Attrs,
    channels: &[Channel],
    decoded: u64,
    bands: usize,
) -> Res<u64> {
    // NO/ZIPS never stores more than the raw chunk. Bound header and
    // per-row table/chunk overhead, dense count plane and maximum duplicates
    // BEFORE opening outputs. Avoid writing multi-GiB partial stages.
    let h = header.iter().try_fold(8192u64, |n, (k, (t, v))| {
        n.checked_add((k.len() + t.len() + v.len() + 16) as u64)
            .ok_or("depth band header bound")
    })?;
    let channel_header = channels
        .iter()
        .map(|c| c.name.len() as u64 + 32)
        .sum::<u64>();
    let rows = layout.h as u64;
    let one = decoded
        .checked_add(h)
        .and_then(|n| n.checked_add(channel_header))
        .and_then(|n| n.checked_add(rows * 64))
        .and_then(|n| n.checked_add(rows * layout.w as u64 * 4))
        .ok_or("depth band encoded file bound")?;
    one.checked_mul(bands as u64)
        .ok_or_else(|| "depth band aggregate file bound".into())
}
pub(super) fn run(a: &Value) -> Res<Value> {
    let cfg = config(a)?;
    let req = &cfg.shot;
    let bins = cfg.cuts.len() + 1;
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED)
        .filter(|n| *n > 0)
        .ok_or("insufficient native depth partition memory")?;
    crate::resource_limits::reserve(FIXED as usize)?;
    let stage = Stage::new(&req.output_dir)?;
    let names: Vec<_> = (0..bins).map(|i| format!("band_{i:02}")).collect();
    for name in &names {
        std::fs::create_dir(stage.dir.join(name))?;
    }
    let scratch = stage.dir.join("reviewed-original.exr");
    let mut pins = Vec::new();
    let mut unique = BTreeSet::new();
    let mut registration = None::<Layout>;
    let mut channel_names = None::<Vec<Vec<u8>>>;
    let mut semantic_hash = None::<String>;
    let mut source_remaining = MAX_BYTES;
    let mut decoded_remaining = MAX_BYTES;
    let mut output_remaining = MAX_OUTPUT;
    let mut samples_remaining = limits.max_samples.min(MAX_SAMPLES);
    let mut fragments_remaining = limits.max_samples.min(MAX_SAMPLES);
    let mut work = MAX_WORK;
    let mut all_files = Vec::new();
    let mut frame_reports = Vec::new();
    let mut band_frames = vec![Vec::new(); bins];
    for job in &req.frames {
        crate::guard::check();
        let canonical = canonical_regular(&job.source_path)?;
        if !unique.insert(canonical.clone()) {
            return err("depth partition reuses original canonical source");
        }
        let plate = Plate {
            source_path: canonical.clone(),
            sha256: job.sha256.clone(),
        };
        let mut budget = job.bytes.min(source_remaining);
        let snapshot = Snapshot::copy(&plate, scratch.clone(), &mut budget)?;
        if snapshot.stamp.len() != job.bytes || budget != 0 {
            return err("depth partition reviewed source bytes changed");
        }
        source_remaining = source_remaining
            .checked_sub(job.bytes)
            .ok_or("depth partition encoded original budget")?;
        let mut reader = open(
            &scratch,
            req.source_part_index,
            available,
            samples_remaining.max(1),
            limits.max_pixels,
        )?;
        let declared = reader.source.declared_samples();
        let decoded = reader.source.declared_bytes();
        samples_remaining = samples_remaining
            .checked_sub(declared)
            .ok_or("depth partition source sample budget")?;
        decoded_remaining = decoded_remaining
            .checked_sub(decoded)
            .ok_or("depth partition decoded source budget")?;
        let route = Routes::new_with_extra(&reader, req, true, cfg.groups.len() * 3)?;
        rgba_float(&reader, &route, true)?;
        let groups = bind_groups(&reader, &route, &cfg.groups)?;
        let map = mapping(&reader, req)?;
        if semantic_hash
            .as_ref()
            .is_some_and(|h| h != &map.semantic_sha256)
        {
            return err("depth partition original IDManifest semantics changed across shot");
        }
        semantic_hash = Some(map.semantic_sha256.clone());
        let layout = reader.source.lay.clone();
        let channels = reader.output_channels.clone();
        if registration.as_ref().is_some_and(|l| l != &layout) {
            return err("depth partition original registered raster changed across shot");
        }
        registration = Some(layout.clone());
        let cn: Vec<_> = channels.iter().map(|c| c.name.clone()).collect();
        if channel_names.as_ref().is_some_and(|n| n != &cn) {
            return err("depth partition original native channel names changed across shot");
        }
        channel_names = Some(cn);
        let mut header = delivery_metadata(&reader, req, job.frame)?;
        // Clipping may alter a source's declared sorted/tidy state. Never
        // carry a stale assertion about the resulting optical geometry.
        let removed_state = header.remove(b"deepImageState".as_slice()).is_some();
        let manifest_sha = sha256_hex(&header[b"idManifest".as_slice()].1);
        if scan_bound(&layout, &header, &channels, decoded, bins)? > output_remaining {
            return err("depth partition maximum encoded band output budget exceeded");
        }
        let file = format!("frame_{:08}.exr", job.frame);
        let paths: Vec<_> = names
            .iter()
            .map(|n| stage.dir.join(n).join(&file))
            .collect();
        let mut writers = paths
            .iter()
            .map(|p| {
                RawWriter::create(
                    p.to_str().ok_or("invalid depth band path")?,
                    &layout,
                    &channels,
                    header.clone(),
                    None,
                    (available / 192).min(4194304) as usize,
                    (available / 4).min(128 << 20) as usize,
                    cfg.compression,
                )
            })
            .collect::<Res<Vec<_>>>()?;
        let mut before = Ledger::new(&channels);
        let mut expected: Vec<_> = (0..bins).map(|_| Ledger::new(&channels)).collect();
        let mut stats = Stats::default();
        for y in 0..layout.h {
            crate::guard::check();
            reserve_partition_row(&reader, y, &writers, available)?;
            let row = reader.row(y)?;
            before.row(&row)?;
            let split = split_row(
                &row, &channels, &route, &groups, &map, &cfg.cuts, &mut stats, &mut work,
            )?;
            for (i, r) in split.into_iter().enumerate() {
                fragments_remaining = fragments_remaining
                    .checked_sub(r.n() as u64)
                    .ok_or("depth partition total fragment sample limit")?;
                expected[i].row(&r)?;
                writers[i].row(r)?;
            }
        }
        if stats.original_records != declared
            || reader.source.samples as u64 != declared
            || stats.complete_fragments + stats.clipped_fragments != stats.total_fragments
            || stats.point_records + stats.volume_records != declared
            || expected.iter().map(|l| l.samples).sum::<u64>() != stats.total_fragments
        {
            return err("depth partition original and fragment accounting mismatch");
        }
        reader.source.unchanged()?;
        let part = reader.source.part_index;
        drop(reader);
        drop(map);
        for w in writers {
            w.finish()?;
        }
        snapshot.verify(&plate)?;
        std::fs::remove_file(&scratch)?;
        let original = before.finish(&channels);
        let mut reports = Vec::new();
        for (i, (p, e)) in paths.iter().zip(expected).enumerate() {
            let emitted = e.samples;
            let want = e.finish(&channels);
            std::fs::OpenOptions::new()
                .write(true)
                .open(p)?
                .sync_all()?;
            let (stamp, sha) = digest_file(p, None)?;
            output_remaining = output_remaining
                .checked_sub(stamp.len())
                .ok_or("depth partition aggregate output byte limit")?;
            let mut check = open(p, None, available, emitted.max(1), limits.max_pixels)?;
            if check.source.lay != layout
                || check.source.declared_samples() != emitted
                || !same_channels(&channels, &check.output_channels)
                || header.iter().any(|(k, v)| check.attrs.get(k) != Some(v))
                || delivery_metadata(&check, req, job.frame)? != header
            {
                return err("reopened depth band declaration, registration, clock or compressed manifest differs");
            }
            let route = Routes::new_with_extra(&check, req, true, cfg.groups.len() * 3)?;
            let groups = bind_groups(&check, &route, &cfg.groups)?;
            let map = mapping(&check, req)?;
            if Some(&map.semantic_sha256) != semantic_hash.as_ref() {
                return err("reopened native band identity semantics differ");
            }
            let mut audit = Ledger::new(&channels);
            for y in 0..layout.h {
                crate::guard::check();
                reserve_partition_row(&check, y, &[], available)?;
                let row = check.row(y)?;
                charge(
                    &mut work,
                    row.ends.len() + row.n() * (16 + groups.len() * 3),
                )?;
                validate_band(&row, &channels, &route, &groups, &map, bounds(&cfg.cuts, i))?;
                audit.row(&row)?;
            }
            check.source.unchanged()?;
            let actual = audit.finish(&channels);
            if actual != want || check.source.samples as u64 != emitted {
                return err("reopened original depth band native sample words changed");
            }
            drop(check);
            drop(map);
            let (now, hash) = digest_file(p, Some(stamp.len()))?;
            if hash != sha || !same_stamp(&now, &stamp) {
                return err("native band changed during exact reopen");
            }
            band_frames[i]
                .push(json!({"frame":job.frame,"file":file,"bytes":stamp.len(),"sha256":sha}));
            reports.push(json!({"band":names[i],"expected_raw":want,"reopened_raw":actual}));
            all_files.push((p.clone(), stamp.len(), sha));
        }
        frame_reports.push(json!({"frame":job.frame,"source":job,"source_part_index":part,
            "original_compressed_id_manifest_sha256":manifest_sha,"original_raw":original,"stats":stats,"removed_deep_state_assertion":removed_state,
            "bands":reports}));
        pins.push(Pin {
            requested: job.source_path.clone(),
            canonical,
            bytes: job.bytes,
            sha256: job.sha256.clone(),
            stamp: snapshot.stamp,
        });
    }
    let semantic = semantic_hash.ok_or("missing native depth partition manifest")?;
    let mut bands = Vec::new();
    let group_names: Vec<_> = cfg.groups.iter().map(|g| &g.name).collect();
    for (i, rows) in band_frames.into_iter().enumerate() {
        let (near, far) = bounds(&cfg.cuts, i);
        let m = json!({"schema":BAND_SCHEMA,"width":req.width,"height":req.height,"first_frame":req.first_frame,
            "rate":{"num":req.rate.num,"den":req.rate.den},"gamut":req.gamut,"reference_white_nits":req.reference_white_nits,
            "association":req.association,"overlap_model":req.overlap_model,"coincident_points":req.coincident_points,
            "id_channel":req.id_channel,"id_high_channel":req.id_high_channel,"id_manifest_semantic_sha256":semantic,"frames":rows});
        let dir = stage.dir.join(&names[i]);
        let path = dir.join("manifest.json");
        let (n, h) = json_file(&path, &m)?;
        all_files.push((path, n, h.clone()));
        let provenance = dir.join("provenance.json");
        let (n, ph) = json_file(
            &provenance,
            &json!({"model":MODEL,"band":names[i],"near":near,"far":far,"recorded_light_groups":group_names,
            "parent_provenance":"../provenance.json","scope":"native original clipped homogeneous intervals; keep root receipt for reviewed source and exact per-band native word evidence"}),
        )?;
        all_files.push((provenance, n, ph.clone()));
        if std::fs::read_dir(&dir)?.count() != req.frames.len() + 2 {
            return err("unexpected staged band directory member");
        }
        publish::sync_dir(&dir)?;
        bands.push(json!({"name":names[i],"near":near,"far":far,"directory":names[i],"manifest_sha256":h,"provenance_sha256":ph,"frames":m["frames"]}));
    }
    let m = json!({"schema":SCHEMA,"width":req.width,"height":req.height,"first_frame":req.first_frame,
        "rate":{"num":req.rate.num,"den":req.rate.den},"gamut":req.gamut,"reference_white_nits":req.reference_white_nits,
        "cuts_binary32":cfg.cuts,"recorded_light_groups":group_names,"bands":bands});
    let p = json!({"model":MODEL,"scope":"exhaustive disjoint half-open physical bands of all original point and homogeneous interval records; retain original per-pixel order and IDs; no density inferred or flat masking",
        "requested_cuts_f64":cfg.requested_cuts,"partition_rule":"points at cut enter farther band; interval fragments are nonempty intersections",
        "recombine_policy":"independent native FLOAT rounding per optical fragment; not universal word-identical recomposition",
        "source_snapshot_and_final_rehash_verified":true,"original_compressed_id_manifest_verified":true,
        "recorded_light_group_contract":if cfg.groups.is_empty(){None}else{Some(GROUP_CONTRACT)},
        "aggregate_original_samples":limits.max_samples.min(MAX_SAMPLES)-samples_remaining,
        "aggregate_fragment_samples":limits.max_samples.min(MAX_SAMPLES)-fragments_remaining,
        "aggregate_work":MAX_WORK-work,"frames":frame_reports});
    for (name, value) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, value)?;
        all_files.push((path, n, h));
    }
    if std::fs::read_dir(&stage.dir)?.count() != bins + 2 {
        return err("unexpected depth partition root stage member");
    }
    for (path, n, h) in &all_files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("depth band package member changed before atomic publication");
        }
    }
    publish::sync_dir(&stage.dir)?;
    verify_originals(&pins)?;
    let dest = stage.dest.clone();
    let synced = stage.commit()?;
    Ok(
        json!({"package":{"directory":dest,"manifest_sha256":all_files[all_files.len()-2].2,"provenance_sha256":all_files[all_files.len()-1].2,"parent_directory_synced":synced,"manifest":m},"proof":p}),
    )
}
