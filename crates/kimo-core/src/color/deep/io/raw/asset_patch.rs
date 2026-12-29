//! Selective native render-patch replacement, not a composited pixel mask.
//! Every surviving base and selected-only independent donor record is carried
//! unchanged. The resulting native ray has no inferred ordering or visibility.
use super::*;

const MODEL: &str = "reviewed_selective_native_chromatic_deep_render_patch_v1";
const CONTRACT_VALUE: &str = "reviewed_unculled_independent_native_camera_samples";
const BASE_ROLE: &str = "original_unculled_camera_scene";
const DONOR_ROLE: &str = "selected_only_unculled_camera_asset_patch";
const RESULT_ROLE: &str = "verified_selective_native_camera_scene";
const PROJECTION: &[u8] = b"kimoDeepPatchCameraId";
const UNITS: &[u8] = b"kimoDeepPatchDepthUnits";
const CONTRACT: &[u8] = b"kimoDeepPatchContract";
const ROLE: &[u8] = b"kimoDeepPatchSourceRole";
const SELECTION: &[u8] = b"kimoDeepPatchSelectionSHA";
const FIXED: u64 = 96 << 20;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Donor {
    source_path: PathBuf,
    bytes: u64,
    sha256: String,
    source_part_index: Option<usize>,
    source_part_name: Option<String>,
}
struct FramePatch {
    projection: String,
    donor: Donor,
}
struct Config {
    shot: Request,
    patches: Vec<FramePatch>,
    units: String,
    extra: Vec<String>,
    base_part_name: Option<String>,
    compression: OutputCompression,
}
fn part_name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && !s.chars().any(char::is_control)
}
fn config(a: &Value) -> Res<Config> {
    let mut v = a.clone();
    let o = v
        .as_object_mut()
        .ok_or("expected native deep render-patch object")?;
    let units: String = serde_json::from_value(
        o.remove("camera_depth_units")
            .ok_or("missing native camera depth units")?,
    )?;
    let contract: String = serde_json::from_value(
        o.remove("replacement_contract")
            .ok_or("missing independent original render contract")?,
    )?;
    let mut extra: Vec<String> =
        serde_json::from_value(o.remove("native_aov_channels").ok_or(
            "explicitly declare every additional native opaque AOV channel, even if empty",
        )?)?;
    let base_part_name: Option<String> = o
        .remove("base_part_name")
        .map(serde_json::from_value)
        .transpose()?;
    let compression = o
        .remove("compression")
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or(OutputCompression::Zips);
    extra.sort();
    if units.is_empty()
        || units.len() > 32
        || !units.as_bytes()[0].is_ascii_alphabetic()
        || !units
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || contract != CONTRACT_VALUE
        || extra.len() > 16
        || extra.windows(2).any(|p| p[0] == p[1])
        || extra.iter().any(|n| {
            n.is_empty()
                || n.len() > 128
                || !n
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        })
        || base_part_name.as_deref().is_some_and(|n| !part_name_ok(n))
    {
        return err("reviewed native deep replacement needs explicit independent unculled original contract, camera depth units and bounded distinct native opaque AOV names");
    }
    let mut patches = Vec::new();
    for f in o
        .get_mut("frames")
        .and_then(Value::as_array_mut)
        .filter(|a| (1..=MAX_FRAMES).contains(&a.len()))
        .ok_or("missing bounded reviewed deep replacement frame rows")?
    {
        let f = f
            .as_object_mut()
            .ok_or("invalid deep replacement frame row")?;
        let projection: String = serde_json::from_value(
            f.remove("camera_projection_id")
                .ok_or("missing frame's actual reviewed camera projection identity")?,
        )?;
        let donor: Donor = serde_json::from_value(
            f.remove("replacement")
                .ok_or("missing selected-only original replacement renderer plate")?,
        )?;
        if !hash_ok(&projection)
            || donor.bytes < 8
            || !donor.source_path.is_absolute()
            || donor.source_path.to_str().is_none_or(|s| s.len() > 4096)
            || !path_ok(&donor.source_path)
            || !hash_ok(&donor.sha256)
            || donor.source_part_index.is_some_and(|i| i >= 64)
            || donor
                .source_part_name
                .as_deref()
                .is_some_and(|n| !part_name_ok(n))
        {
            return err("reviewed deep replacement needs exact calibrated camera projection SHA256 and absolute original donor path, bytes, digest and selected part name/index");
        }
        patches.push(FramePatch { projection, donor });
    }
    let shot: Request = serde_json::from_value(v)?;
    shot.admit(true)?;
    if (u64::from(shot.width) * u64::from(shot.height) * shot.frames.len() as u64 * 2)
        > MAX_PIXELS.min(crate::resource_limits::current().max_samples)
    {
        return err("reviewed deep replacement aggregate two-source raster visit limit");
    }
    let mut paths = BTreeSet::new();
    let mut bytes = MAX_BYTES;
    for (base, p) in shot.frames.iter().zip(&patches) {
        if !paths.insert(&base.source_path) || !paths.insert(&p.donor.source_path) {
            return err("reviewed deep replacement original path reused across roles or frames");
        }
        bytes = bytes
            .checked_sub(base.bytes)
            .and_then(|n| n.checked_sub(p.donor.bytes))
            .ok_or("reviewed deep replacement aggregate encoded source limit")?;
    }
    Ok(Config {
        shot,
        patches,
        units,
        extra,
        base_part_name,
        compression,
    })
}
fn explicit_part(r: &RawReader, name: Option<&str>) -> Res<()> {
    if r.source.multipart && (name.is_none() || r.source.part_name.as_deref() != name)
        || !r.source.multipart && name.is_some()
    {
        return err("reviewed deep replacement original multipart requires its actual selected exact part name");
    }
    Ok(())
}
fn selection_digest(req: &Request, m: &Mapping) -> String {
    // Bind even an empty donor to the intended complete selected identities;
    // sorting the actual native words also canonicalizes caller tuple order.
    let mut h = Sha256::new();
    h.update(b"kimo-native-deep-patch-selection-v1");
    h.update(&[if req.id_high_channel.is_some() { 2 } else { 1 }]);
    h.update(&(m.selected.len() as u64).to_le_bytes());
    for id in &m.selected {
        h.update(&id.to_le_bytes());
    }
    h.finish_hex()
}
fn header(
    r: &mut RawReader,
    c: &Config,
    frame: i64,
    p: &FramePatch,
    selection: &str,
    role: &str,
) -> Res<Attrs> {
    if !r.source.explicit_chromaticities
        || [
            TAG,
            b"kimoAlphaMode",
            b"kimoPlateFrame",
            b"kimoPlateRateNum",
            b"kimoPlateRateDen",
            b"framesPerSecond",
        ]
        .iter()
        .any(|k| !r.attrs.contains_key(*k))
    {
        return err("reviewed deep replacement requires physically explicit original optical association, color basis and exact source clock");
    }
    if r.attrs.contains_key(b"multiView".as_slice())
        || (role == RESULT_ROLE && r.attrs.contains_key(b"deepImageState".as_slice()))
    {
        return err(
            "native deep replacement cannot claim multiview or an inferred output deepImageState",
        );
    }
    let mut tags = vec![
        (PROJECTION, p.projection.as_str()),
        (UNITS, c.units.as_str()),
        (CONTRACT, CONTRACT_VALUE),
        (ROLE, role),
    ];
    if role != BASE_ROLE {
        tags.push((SELECTION, selection));
    } else if r.attrs.contains_key(SELECTION) {
        return err(
            "native original unculled base must not claim a selected-only replacement identity",
        );
    }
    for (key, val) in &tags {
        if !r
            .attrs
            .get(*key)
            .is_some_and(|(t, v)| t == b"string" && v == val.as_bytes())
        {
            return err("native deep replacement camera projection/depth units/independent role or full selected identity contract mismatch");
        }
    }
    let mut removed = Attrs::new();
    for (key, _) in &tags {
        removed.insert(
            key.to_vec(),
            r.attrs
                .remove(*key)
                .ok_or("missing reviewed original render-patch tag")?,
        );
    }
    let out = delivery_metadata(r, &c.shot, frame);
    r.attrs.extend(removed.clone());
    let mut out = out?;
    out.extend(removed);
    // The new row is the original base survivors then original donor records.
    // Native sorted/tidy state from either original is not valid to inherit.
    out.remove(b"deepImageState".as_slice());
    out.insert(
        ROLE.to_vec(),
        (b"string".to_vec(), RESULT_ROLE.as_bytes().to_vec()),
    );
    out.insert(
        SELECTION.to_vec(),
        (b"string".to_vec(), selection.as_bytes().to_vec()),
    );
    Ok(out)
}
fn routes(r: &RawReader, c: &Config) -> Res<Routes> {
    let v = Routes::new_with_extra(r, &c.shot, true, c.extra.len())?;
    let ch = &r.output_channels;
    for n in &c.extra {
        let i = ch
            .iter()
            .position(|x| x.name == n.as_bytes())
            .ok_or("reviewed declared native opaque AOV missing in original render")?;
        if v.rgba.contains(&i)
            || v.component_a.unwrap().contains(&i)
            || v.z == i
            || v.back == Some(i)
            || v.ids.contains(i)
        {
            return err("declared native opaque AOV overlaps original optical or identity channel");
        }
    }
    if v.rgba[..3].iter().any(|&i| ch[i].p_linear != 0)
        || v.component_a
            .unwrap()
            .into_iter()
            .chain([v.rgba[3], v.z, v.back.unwrap()])
            .any(|i| ch[i].p_linear != 1)
        || ch
            .iter()
            .enumerate()
            .any(|(i, ch)| v.ids.contains(i) && ch.p_linear != 1)
    {
        return err("reviewed native deep replacement requires RGB color and optical depth/opacity/identity data declarations");
    }
    Ok(v)
}
fn picked(row: &RawRow, ch: &[Channel], v: &Routes, map: &Mapping, j: usize) -> Res<bool> {
    let id = v.ids.read(row, j)?;
    if map.known.binary_search(&id).is_err() {
        return err("reviewed deep replacement original has undeclared full native identity");
    }
    let get = |i| Optical::value(ch, row, i, j);
    let z = get(v.z)?;
    if z < 0. || get(v.back.unwrap())? < z {
        return err("invalid original native deep replacement depth interval");
    }
    for i in v.component_a.unwrap().into_iter().chain([v.rgba[3]]) {
        if !(0. ..=1.).contains(&get(i)?) {
            return err("invalid original native deep replacement component/general opacity");
        }
    }
    for i in &v.rgba[..3] {
        get(*i)?;
    }
    // All explicitly reviewed opaque utility channels are carried raw, even
    // non-finite payloads. They are not part of the optical solve.
    Ok(map.selected.contains(&id))
}
#[derive(Debug, PartialEq, Eq, Serialize)]
struct WordsProof {
    pixel_sample_counts_u32le_sha256: String,
    native_planes_sha256: BTreeMap<String, String>,
    sample_records: u64,
}
struct Words {
    counts: Sha256,
    channels: Vec<Sha256>,
    records: u64,
}
impl Words {
    fn new(ch: &[Channel]) -> Self {
        Self {
            counts: Sha256::new(),
            channels: ch.iter().map(|_| Sha256::new()).collect(),
            records: 0,
        }
    }
    fn pixel(&mut self, n: usize) -> Res<()> {
        if n > PER_PIXEL {
            return err("native deep replacement per-ray sample limit");
        }
        self.counts.update(&u32::try_from(n)?.to_le_bytes());
        self.records = self
            .records
            .checked_add(n as u64)
            .ok_or("native deep replacement sample inventory overflow")?;
        Ok(())
    }
    fn record(&mut self, row: &RawRow, ch: &[Channel], j: usize) {
        for (i, c) in ch.iter().enumerate() {
            self.channels[i].update(&row.planes[i][j * c.size..(j + 1) * c.size]);
        }
    }
    fn finish(self, ch: &[Channel]) -> Res<WordsProof> {
        Ok(WordsProof {
            pixel_sample_counts_u32le_sha256: self.counts.finish_hex(),
            native_planes_sha256: ch
                .iter()
                .zip(self.channels)
                .map(|(c, h)| Ok((String::from_utf8(c.name.clone())?, h.finish_hex())))
                .collect::<Res<_>>()?,
            sample_records: self.records,
        })
    }
}
struct SpliceAudit {
    base: Words,
    removed: Words,
    retained: Words,
    donor: Words,
    output: Words,
}
impl SpliceAudit {
    fn new(ch: &[Channel]) -> Self {
        Self {
            base: Words::new(ch),
            removed: Words::new(ch),
            retained: Words::new(ch),
            donor: Words::new(ch),
            output: Words::new(ch),
        }
    }
}
fn append(out: &mut RawRow, ch: &[Channel], row: &RawRow, j: usize) {
    for (i, c) in ch.iter().enumerate() {
        out.planes[i].extend_from_slice(&row.planes[i][j * c.size..(j + 1) * c.size]);
    }
}
fn splice(
    base: &RawRow,
    donor: &RawRow,
    ch: &[Channel],
    bv: &Routes,
    dv: &Routes,
    bm: &Mapping,
    dm: &Mapping,
    audit: &mut SpliceAudit,
    work: &mut usize,
) -> Res<RawRow> {
    bv.ids.validate_row(base)?;
    dv.ids.validate_row(donor)?;
    if base.ends.len() != donor.ends.len() {
        return err("native deep replacement row registrations differ");
    }
    charge(
        work,
        (base.n() + donor.n()) * (24 + ch.len() * 8) + base.ends.len() * 12,
    )?;
    let mut out = RawRow::empty(base.ends.len(), ch.len());
    let mut cumulative = 0usize;
    for x in 0..base.ends.len() {
        if x % 128 == 0 {
            crate::guard::check();
        }
        let (lo, hi) = base.from_to(x, 1);
        let mut n_removed = 0;
        let mut n_retained = 0;
        for j in lo..hi {
            audit.base.record(base, ch, j);
            if picked(base, ch, bv, bm, j)? {
                audit.removed.record(base, ch, j);
                n_removed += 1;
            } else {
                audit.retained.record(base, ch, j);
                audit.output.record(base, ch, j);
                append(&mut out, ch, base, j);
                n_retained += 1;
            }
        }
        let (dl, dh) = donor.from_to(x, 1);
        let n_donor = dh - dl;
        if n_retained + n_donor > PER_PIXEL {
            return err("native deep replacement combined per-ray sample limit");
        }
        for j in dl..dh {
            if !picked(donor, ch, dv, dm, j)? {
                return err("native selected-only replacement donor contains a nonselected full original identity");
            }
            audit.donor.record(donor, ch, j);
            audit.output.record(donor, ch, j);
            append(&mut out, ch, donor, j);
        }
        audit.base.pixel(hi - lo)?;
        audit.removed.pixel(n_removed)?;
        audit.retained.pixel(n_retained)?;
        audit.donor.pixel(n_donor)?;
        audit.output.pixel(n_retained + n_donor)?;
        cumulative += n_retained + n_donor;
        out.ends.push(cumulative);
    }
    Ok(out)
}
fn reopened_row(
    row: &RawRow,
    ch: &[Channel],
    v: &Routes,
    m: &Mapping,
    all: &mut Words,
    retained: &mut Words,
    donor: &mut Words,
    work: &mut usize,
) -> Res<()> {
    v.ids.validate_row(row)?;
    charge(work, row.n() * (24 + ch.len() * 6) + row.ends.len() * 8)?;
    for x in 0..row.ends.len() {
        if x % 128 == 0 {
            crate::guard::check();
        }
        let (lo, hi) = row.from_to(x, 1);
        let mut n_retained = 0;
        let mut n_donor = 0;
        for j in lo..hi {
            all.record(row, ch, j);
            if picked(row, ch, v, m, j)? {
                donor.record(row, ch, j);
                n_donor += 1;
            } else {
                if n_donor != 0 {
                    return err(
                        "reopened native deep replacement violated base-survivor then donor order",
                    );
                }
                retained.record(row, ch, j);
                n_retained += 1;
            }
        }
        all.pixel(hi - lo)?;
        retained.pixel(n_retained)?;
        donor.pixel(n_donor)?;
    }
    Ok(())
}
fn snapshot(
    path: &Path,
    bytes: u64,
    sha: &str,
    scratch: PathBuf,
    unique: &mut BTreeSet<PathBuf>,
    remaining: &mut u64,
) -> Res<(Plate, Snapshot)> {
    let canonical = canonical_regular(path)?;
    if !unique.insert(canonical.clone()) {
        return err(
            "reviewed deep replacement original canonical path reused across roles or frames",
        );
    }
    let plate = Plate {
        source_path: canonical,
        sha256: sha.into(),
    };
    let mut budget = bytes.min(*remaining);
    let snap = Snapshot::copy(&plate, scratch, &mut budget)?;
    if snap.stamp.len() != bytes || budget != 0 {
        return err("reviewed native deep replacement original byte count differs");
    }
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or("reviewed deep replacement aggregate encoded source limit")?;
    Ok((plate, snap))
}
fn pin(path: &Path, plate: &Plate, snap: Snapshot, pins: &mut Vec<Pin>) -> Res<()> {
    snap.verify(plate)?;
    if canonical_regular(path)? != plate.source_path {
        return err("reviewed deep replacement source path alias changed");
    }
    std::fs::remove_file(&snap.path)?;
    pins.push(Pin {
        requested: path.to_owned(),
        canonical: plate.source_path.clone(),
        bytes: snap.stamp.len(),
        sha256: plate.sha256.clone(),
        stamp: snap.stamp,
    });
    Ok(())
}
fn reserve_pair(
    base: &RawReader,
    donor: &RawReader,
    y: usize,
    writer: &RawWriter,
    available: u64,
) -> Res<()> {
    // Both retained chunk directories and decode strips, simultaneous raw rows,
    // output plane growth/packing, writer allocation and bounded scratch.
    let plan = (base.source.retained_chunks_bytes() as u64)
        .checked_add(donor.source.retained_chunks_bytes() as u64)
        .and_then(|n| n.checked_add(base.plan(y)))
        .and_then(|n| n.checked_add(donor.plan(y)))
        .and_then(|n| n.checked_add(base.plan(y)))
        .and_then(|n| n.checked_add(donor.plan(y)))
        .and_then(|n| n.checked_add(writer.retained()))
        .and_then(|n| n.checked_add(4 << 20))
        .ok_or("reviewed native replacement row memory plan overflow")?;
    if plan > available {
        return err("reviewed native replacement aggregate original rows/output writer exceeds memory budget");
    }
    crate::resource_limits::reserve(usize::try_from(FIXED + plan)?)?;
    Ok(())
}
pub(super) fn run(a: &Value) -> Res<Value> {
    let c = config(a)?;
    let req = &c.shot;
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED)
        .filter(|v| *v > 0)
        .ok_or("insufficient reviewed native deep replacement memory")?;
    crate::resource_limits::reserve(FIXED as usize)?;
    let stage = Stage::new(&req.output_dir)?;
    let mut unique = BTreeSet::new();
    let mut pins = Vec::new();
    let mut source_bytes = MAX_BYTES;
    let mut decoded_bytes = MAX_BYTES;
    let mut output_bytes = MAX_BYTES;
    let mut samples = limits.max_samples.min(MAX_SAMPLES);
    let mut work = MAX_WORK;
    let mut registration = None::<Layout>;
    let mut channel_ref = None::<Vec<Channel>>;
    let mut mapping_ref = None::<(String, String, String, Vec<Selected>, &'static str)>;
    let mut frame_rows = Vec::new();
    let mut reports = Vec::new();
    let mut files = Vec::new();
    for (job, p) in req.frames.iter().zip(&c.patches) {
        crate::guard::check();
        let (bp, bs) = snapshot(
            &job.source_path,
            job.bytes,
            &job.sha256,
            stage.dir.join("reviewed-base.exr"),
            &mut unique,
            &mut source_bytes,
        )?;
        let (dp, ds) = snapshot(
            &p.donor.source_path,
            p.donor.bytes,
            &p.donor.sha256,
            stage.dir.join("reviewed-donor.exr"),
            &mut unique,
            &mut source_bytes,
        )?;
        let mut base = open(
            &bs.path,
            req.source_part_index,
            available / 2,
            samples.max(1),
            limits.max_pixels,
        )?;
        let (bn, bb) = (base.source.declared_samples(), base.source.declared_bytes());
        samples = samples
            .checked_sub(bn)
            .ok_or("reviewed deep replacement aggregate base sample budget")?;
        decoded_bytes = decoded_bytes
            .checked_sub(bb)
            .ok_or("reviewed deep replacement aggregate base decoded byte budget")?;
        let mut donor = open(
            &ds.path,
            p.donor.source_part_index,
            available / 2,
            samples.max(1),
            limits.max_pixels,
        )?;
        let (dn, db) = (
            donor.source.declared_samples(),
            donor.source.declared_bytes(),
        );
        samples = samples
            .checked_sub(dn)
            .ok_or("reviewed deep replacement aggregate donor sample budget")?;
        decoded_bytes = decoded_bytes
            .checked_sub(db)
            .ok_or("reviewed deep replacement aggregate donor decoded byte budget")?;
        explicit_part(&base, c.base_part_name.as_deref())?;
        explicit_part(&donor, p.donor.source_part_name.as_deref())?;
        let layout = base.source.lay.clone();
        let channels = base.output_channels.clone();
        if donor.source.lay != layout || registration.as_ref().is_some_and(|l| l != &layout) {
            return err("native deep replacement requires exact original base/donor registered camera raster and linear optical metadata across shot");
        }
        if !same_channels(&channels, &donor.output_channels)
            || channel_ref
                .as_ref()
                .is_some_and(|ch| !same_channels(ch, &channels))
        {
            return err("native deep replacement requires exact matching complete original native channel declarations across shot");
        }
        if registration.is_none() {
            registration = Some(layout.clone());
        }
        if channel_ref.is_none() {
            channel_ref = Some(channels.clone());
        }
        let bv = routes(&base, &c)?;
        let dv = routes(&donor, &c)?;
        // Both source dictionaries must independently parse. Reusing a low
        // word or an equivalent-but-different compressed namespace is not allowed.
        let bm = mapping(&base, req)?;
        let dm = mapping(&donor, req)?;
        let selected_sha = selection_digest(req, &bm);
        let original_header = header(&mut base, &c, job.frame, p, &selected_sha, BASE_ROLE)?;
        let donor_header = header(&mut donor, &c, job.frame, p, &selected_sha, DONOR_ROLE)?;
        if original_header != donor_header
            || bm.semantic_sha256 != dm.semantic_sha256
            || bm.selected != dm.selected
        {
            return err("native deep replacement requires exact same complete compressed IDManifest and physical original base/donor optical/clock metadata");
        }
        let manifest_sha = sha256_hex(&original_header[b"idManifest".as_slice()].1);
        if mapping_ref
            .as_ref()
            .is_some_and(|(semantic, manifest, selection, _, _)| {
                semantic != &bm.semantic_sha256
                    || manifest != &manifest_sha
                    || selection != &selected_sha
            })
        {
            return err("reviewed native deep replacement complete original dictionary or selected identity changed across shot");
        }
        if mapping_ref.is_none() {
            mapping_ref = Some((
                bm.semantic_sha256.clone(),
                manifest_sha.clone(),
                selected_sha.clone(),
                bm.rows.clone(),
                bm.lifetime,
            ));
        }
        let name = format!("frame_{:08}.exr", job.frame);
        let dest = stage.dir.join(&name);
        let mut writer = RawWriter::create(
            dest.to_str()
                .ok_or("invalid native deep replacement output path")?,
            &layout,
            &channels,
            original_header.clone(),
            None,
            (available / 384).min(4194304) as usize,
            (available / 8).min(128 << 20) as usize,
            c.compression,
        )?;
        let mut audit = SpliceAudit::new(&channels);
        for y in 0..layout.h {
            crate::guard::check();
            reserve_pair(&base, &donor, y, &writer, available)?;
            let br = base.row(y)?;
            let dr = donor.row(y)?;
            let out = splice(
                &br, &dr, &channels, &bv, &dv, &bm, &dm, &mut audit, &mut work,
            )?;
            writer.row(out)?;
        }
        if base.source.samples as u64 != bn || donor.source.samples as u64 != dn {
            return err("native replacement failed to consume all original base/donor records");
        }
        base.source.unchanged()?;
        donor.source.unchanged()?;
        let (bi, bname, di, dname) = (
            base.source.part_index,
            base.source.part_name.clone(),
            donor.source.part_index,
            donor.source.part_name.clone(),
        );
        let base_proof = audit.base.finish(&channels)?;
        let removed = audit.removed.finish(&channels)?;
        let retained = audit.retained.finish(&channels)?;
        let donor_proof = audit.donor.finish(&channels)?;
        let want = audit.output.finish(&channels)?;
        if base_proof.sample_records != bn
            || donor_proof.sample_records != dn
            || removed.sample_records + retained.sample_records != bn
            || retained.sample_records + dn != want.sample_records
        {
            return err("native deep replacement sample conservation failure");
        }
        let stride = channels.iter().map(|x| x.size as u64).sum::<u64>();
        let want_decoded = want
            .sample_records
            .checked_mul(stride)
            .ok_or("native deep replacement output byte overflow")?;
        drop(base);
        drop(donor);
        drop(bm);
        drop(dm);
        writer.finish()?;
        pin(&job.source_path, &bp, bs, &mut pins)?;
        pin(&p.donor.source_path, &dp, ds, &mut pins)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&dest)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&dest, None)?;
        output_bytes = output_bytes
            .checked_sub(stamp.len())
            .ok_or("reviewed native deep replacement aggregate output bytes")?;
        let mut reopened = open(
            &dest,
            None,
            available,
            want.sample_records.max(1),
            limits.max_pixels,
        )?;
        let rm = mapping(&reopened, req)?;
        if reopened.source.lay != layout
            || reopened.source.declared_samples() != want.sample_records
            || reopened.source.declared_bytes() != want_decoded
            || !same_channels(&channels, &reopened.output_channels)
            || rm.semantic_sha256.as_str() != mapping_ref.as_ref().unwrap().0.as_str()
            || selection_digest(req, &rm) != selected_sha
            || header(&mut reopened, &c, job.frame, p, &selected_sha, RESULT_ROLE)?
                != original_header
        {
            return err("native deep replacement staged layout/channel declaration, full dictionary or reviewed camera/frame metadata changed on reopen");
        }
        let rv = routes(&reopened, &c)?;
        let (mut all, mut keep, mut insert) = (
            Words::new(&channels),
            Words::new(&channels),
            Words::new(&channels),
        );
        for y in 0..layout.h {
            crate::guard::check();
            reserve_row(&reopened, y, 0, available)?;
            let row = reopened.row(y)?;
            reopened_row(
                &row,
                &channels,
                &rv,
                &rm,
                &mut all,
                &mut keep,
                &mut insert,
                &mut work,
            )?;
        }
        if reopened.source.samples as u64 != want.sample_records {
            return err("native deep replacement reopened complete record count differs");
        }
        reopened.source.unchanged()?;
        let actual = all.finish(&channels)?;
        let actual_keep = keep.finish(&channels)?;
        let actual_insert = insert.finish(&channels)?;
        if actual != want || actual_keep != retained || actual_insert != donor_proof {
            return err("native deep replacement reopened native counts/plane words or original per-ray subsequences differ");
        }
        drop(reopened);
        let (now, hash) = digest_file(&dest, Some(stamp.len()))?;
        if hash != sha || !same_stamp(&now, &stamp) {
            return err("native deep replacement output changed on native reopen");
        }
        reports.push(json!({"frame":job.frame,"camera_projection_id":p.projection,"original_base":job,"base_actual_part_index":bi,"base_actual_part_name":bname,"replacement":p.donor,"donor_actual_part_index":di,"donor_actual_part_name":dname,"id_manifest_original_compressed_attribute_sha256":manifest_sha,
            "base_original_raw":base_proof,"base_removed_selected_raw":removed,"base_retained_original_raw":retained,"replacement_original_raw":donor_proof,"expected_output_raw":want,"reopened_output_raw":actual,"reopened_retained_base_raw":actual_keep,"reopened_inserted_donor_raw":actual_insert,
            "channels":channels.iter().map(|ch|json!({"name":String::from_utf8_lossy(&ch.name),"native_kind":ch.kind,"p_linear":ch.p_linear})).collect::<Vec<_>>() }));
        frame_rows.push(json!({"frame":job.frame,"file":name,"bytes":stamp.len(),"sha256":sha}));
        files.push((dest, stamp.len(), sha));
    }
    let (semantic, manifest_sha, selected_sha, selected, lifetime) =
        mapping_ref.ok_or("empty reviewed deep replacement shot")?;
    let m = json!({"schema":SCHEMA,"width":req.width,"height":req.height,"first_frame":req.first_frame,"rate":{"num":req.rate.num,"den":req.rate.den},"gamut":req.gamut,"reference_white_nits":req.reference_white_nits,"association":req.association,"overlap_model":req.overlap_model,"coincident_points":req.coincident_points,"id_channel":req.id_channel,"id_high_channel":req.id_high_channel,"id_manifest_semantic_sha256":semantic,"frames":frame_rows});
    let p = json!({"model":MODEL,"scope":"replace exact full selected original camera deep records from an independently rendered selected-only unculled donor; every base-unselected and donor selected record remains unchanged; no geometry recovery, indirect light update, depth averaging or flattening",
        "replacement_contract":CONTRACT_VALUE,"camera_depth_units":c.units,"selected_identity_sha256":selected_sha,"id_manifest_original_compressed_attribute_sha256":manifest_sha,"selected":selected,"id_manifest_lifetime":lifetime,"native_aov_channels":c.extra,
        "sample_order":"per ray original base-unselected subsequence then original donor subsequence; no inferred deepImageState","all_original_and_reopened_native_planes_verified":true,"original_compressed_id_manifest_verified":true,"source_snapshot_and_final_rehash_verified":true,"aggregate_original_base_and_donor_samples":limits.max_samples.min(MAX_SAMPLES)-samples,"aggregate_source_decoded_bytes":MAX_BYTES-decoded_bytes,"aggregate_encoded_source_bytes":MAX_BYTES-source_bytes,"aggregate_work":MAX_WORK-work,"compression":c.compression.label(),"frames":reports});
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, v)?;
        files.push((path, n, h));
    }
    if std::fs::read_dir(&stage.dir)?.count() != files.len() {
        return err("unexpected reviewed native replacement stage member");
    }
    for (path, n, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("reviewed native replacement package member changed before publication");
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
