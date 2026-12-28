//! Reviewed shot-wide visible contributions from original native scalar
//! associated deep samples. Nonselected samples still extinguish the ray.
//! Unlike a flat ID cutout this attributes actual original RGB, not mixed
//! pixel color. A selected contribution is additive, not a new OVER layer
//! or a reconstruction of the object with its occluders removed.
use super::super::super::math;
use super::super::flat_aov::{FlatAovChannel, FlatAovWriter};
use super::chromatic_merge::{Plate, Snapshot};
use super::chromatic_over::{canonical_regular, digest_file, hash_ok, path_ok, same_stamp};
use super::id_words::{Domain, Slots};
use super::*;
use crate::deps::{sha256_hex, Sha256};
use crate::ext::verified_exr_sequence::output_package::{OutputSequence, SequencePackageSpec};
use serde::Serialize;

const MAX_FRAMES: usize = 128;
const MAX_BYTES: u64 = 4 << 30;
const MAX_PIXELS: u64 = 64_000_000;
const MAX_SAMPLES: u64 = 64_000_000;
const MAX_WORK: usize = 512_000_000;
const MAX_SELECTION: usize = 64;
const FIXED_MEMORY: u64 = 48 << 20;
const COLOR_IDS: [&[u8]; 5] = [
    b"lin_rec709_scene",
    b"lin_rec2020_scene",
    b"lin_p3d65_scene",
    b"lin_ap1_scene",
    b"lin_ap0_scene",
];
const MODEL: &str = "reviewed_native_deep_visible_object_contributions_v1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rate {
    num: i64,
    den: i64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Job {
    frame: i64,
    source_path: PathBuf,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    output_dir: PathBuf,
    width: u32,
    height: u32,
    first_frame: i64,
    rate: Rate,
    gamut: usize,
    reference_white_nits: f64,
    association: String,
    overlap_model: String,
    coincident_points: String,
    source_part_index: Option<usize>,
    id_channel: String,
    id_high_channel: Option<String>,
    selection: Vec<BTreeMap<String, String>>,
    frames: Vec<Job>,
}
impl Request {
    fn package_spec(&self) -> SequencePackageSpec {
        SequencePackageSpec {
            width: self.width,
            height: self.height,
            first_frame: self.first_frame,
            rate_num: self.rate.num,
            rate_den: self.rate.den,
            gamut: self.gamut,
            reference_white_nits: self.reference_white_nits,
            frame_count: self.frames.len(),
        }
    }
    fn domain(&self) -> Domain {
        if self.id_high_channel.is_some() {
            Domain::Uint64Pair
        } else {
            Domain::Uint32
        }
    }
    fn admit(&self) -> Res<()> {
        self.package_spec().validate()?;
        self.domain()
            .validate_route(&self.id_channel, self.id_high_channel.as_deref())?;
        if self.association != "scalar_associated_scene_linear"
            || self.overlap_model != "homogeneous_optical_depth"
            || self.coincident_points != "simultaneous_optical_samples"
            || self.width > 4096
            || self.height > 4096
            || self.frames.len() > MAX_FRAMES
            || (u64::from(self.width) * u64::from(self.height) * self.frames.len() as u64)
                > MAX_PIXELS
            || self.source_part_index.is_some_and(|p| p >= 64)
            || self
                .id_high_channel
                .as_ref()
                .is_some_and(|h| h <= &self.id_channel)
            || !(1..=MAX_SELECTION).contains(&self.selection.len())
            || self.selection.iter().collect::<BTreeSet<_>>().len() != self.selection.len()
            || self.selection.iter().any(|tuple| {
                !(1..=16).contains(&tuple.len())
                    || tuple.iter().any(|(name, value)| {
                        name.is_empty()
                            || name.len() > 255
                            || value.len() > 4096
                            || name.contains('\0')
                            || value.contains('\0')
                    })
            })
            || serde_json::to_string(&self.selection)?.len() > 65536
        {
            return err("reviewed deep object shot needs bounded exact selection tuples, scalar associated scene-linear RGBA, homogeneous optical depth and simultaneous points; canonical native id/id2 channel order");
        }
        let mut encoded = 0u64;
        let mut names = BTreeSet::new();
        for (i, f) in self.frames.iter().enumerate() {
            if f.frame != self.first_frame + i as i64
                || f.bytes < 8
                || !f.source_path.is_absolute()
                || f.source_path.to_str().is_none_or(|p| p.len() > 4096)
                || !path_ok(&f.source_path)
                || !hash_ok(&f.sha256)
                || !names.insert(&f.source_path)
            {
                return err("reviewed deep object shot requires contiguous frame rows and distinct absolute original EXR paths, byte counts and lowercase SHA256");
            }
            encoded = encoded
                .checked_add(f.bytes)
                .filter(|n| *n <= MAX_BYTES)
                .ok_or(
                    "reviewed deep object shot aggregate encoded byte budget (4 GiB) exceeded",
                )?;
        }
        Ok(())
    }
}

#[derive(Clone, Serialize)]
struct Selected {
    id: String,
    components: BTreeMap<String, String>,
}
struct Mapping {
    semantic_sha256: String,
    known: Vec<u64>,
    selected: BTreeSet<u64>,
    rows: Vec<Selected>,
    lifetime: &'static str,
}
fn hash_text(h: &mut Sha256, s: &str) {
    h.update(&(s.len() as u64).to_le_bytes());
    h.update(s.as_bytes());
}
fn mapping(reader: &RawReader, req: &Request) -> Res<Mapping> {
    let (ty, raw) = reader
        .attrs
        .get(b"idManifest".as_slice())
        .ok_or("reviewed deep object shot requires embedded standard IDManifest")?;
    if ty != b"idmanifest" {
        return err("wrong standard IDManifest attribute type");
    }
    let m = manifest_wire::decode(raw)?;
    // The narrow native channel profile has exactly one identity group.
    // Do not allow an orphan group to attest to nonexistent source channels.
    if m.groups.len() != 1 {
        return err(
            "reviewed deep object shot requires exactly one complete standard IDManifest group",
        );
    }
    let group = &m.groups[0];
    let names: Vec<_> = Some(req.id_channel.as_str())
        .into_iter()
        .chain(req.id_high_channel.as_deref())
        .collect();
    if group.channels.iter().map(String::as_str).ne(names)
        || group.encoding
            != if req.id_high_channel.is_some() {
                "id2"
            } else {
                "id"
            }
        || !matches!(group.lifetime, "shot" | "stable")
        || group.entries.is_empty()
        || (req.id_high_channel.is_none()
            && group
                .entries
                .last()
                .is_some_and(|(id, _)| *id > u64::from(u32::MAX)))
    {
        return err("deep shot IDManifest requires exact id/id2 native group, nonempty map, and shot or stable lifetime");
    }
    // Hash each dictionary string once. The stable semantic digest does not
    // depend on compressed bytes, dictionary positions or integer delta form.
    // This bounds processing even if a long dictionary word is referenced by
    // many ID entries. Confirm matched tuples by actual text, not hash alone.
    let strings: Vec<_> = m.strings.iter().map(|s| sha256_hex(s.as_bytes())).collect();
    let mut wanted = BTreeMap::new();
    for (i, selection) in req.selection.iter().enumerate() {
        if selection.len() != group.components.len()
            || group.components.iter().any(|s| !selection.contains_key(s))
        {
            return err(
                "deep shot selection must give every exact component name in the IDManifest group",
            );
        }
        let tuple: Vec<_> = group
            .components
            .iter()
            .map(|k| sha256_hex(selection[k].as_bytes()))
            .collect();
        if wanted.insert(tuple, i).is_some() {
            return err("ambiguous or duplicate selected component tuple");
        }
    }
    let mut h = Sha256::new();
    h.update(b"kimo-deep-shot-id-map-v1");
    for values in [&group.channels, &group.components] {
        h.update(&(values.len() as u64).to_le_bytes());
        for v in values {
            hash_text(&mut h, v);
        }
    }
    for v in [group.lifetime, group.hash.as_str(), group.encoding.as_str()] {
        hash_text(&mut h, v);
    }
    h.update(&(group.entries.len() as u64).to_le_bytes());
    let mut known = Vec::with_capacity(group.entries.len());
    let mut matched = vec![None; req.selection.len()];
    for (i, (id, fields)) in group.entries.iter().enumerate() {
        if i % 1024 == 0 {
            crate::guard::check();
        }
        known.push(*id);
        h.update(&id.to_le_bytes());
        let words: Vec<_> = fields.iter().map(|&j| strings[j].clone()).collect();
        for word in &words {
            h.update(word.as_bytes());
        }
        if let Some(&j) = wanted.get(&words) {
            let actual = &req.selection[j];
            if group
                .components
                .iter()
                .zip(fields)
                .any(|(k, &v)| actual[k] != m.strings[v])
            {
                return err("selected deep IDManifest name digest collision");
            }
            if matched[j].replace(*id).is_some() {
                return err(
                    "ambiguous full IDManifest component tuple maps to multiple native IDs",
                );
            }
        }
    }
    let mut rows = Vec::with_capacity(matched.len());
    let mut selected = BTreeSet::new();
    for (m, components) in matched.into_iter().zip(&req.selection) {
        let id = m.ok_or("selected deep object component tuple absent from IDManifest")?;
        selected.insert(id);
        rows.push(Selected {
            id: req.domain().format(id),
            components: components.clone(),
        });
    }
    Ok(Mapping {
        semantic_sha256: h.finish_hex(),
        known,
        selected,
        rows,
        lifetime: group.lifetime,
    })
}

struct Routes {
    rgba: [usize; 4],
    z: usize,
    back: Option<usize>,
    ids: Slots,
}
impl Routes {
    fn new(reader: &RawReader, req: &Request) -> Res<Self> {
        let ch = &reader.output_channels;
        let ids = req
            .domain()
            .bind(ch, &req.id_channel, req.id_high_channel.as_deref())?;
        let find = |name: &[u8]| ch.iter().position(|c| c.name.as_slice() == name);
        let get = |name: &[u8]| find(name).ok_or("missing exact base deep RGBA or Z channel");
        let rgba = [get(b"R")?, get(b"G")?, get(b"B")?, get(b"A")?];
        let z = get(b"Z")?;
        let back = find(b"ZBack");
        let slots: Vec<_> = rgba.into_iter().chain([z]).chain(back).collect();
        if ch.len() != slots.len() + ids.word_count()
            || slots
                .iter()
                .any(|&i| ids.contains(i) || !matches!(ch[i].kind, 1 | 2))
        {
            return err("deep object shot requires exactly native HALF/FLOAT base RGBA,Z[,ZBack] and selected UINT ID word(s); no extra/component opacity or ambiguous AOVs");
        }
        Ok(Self { rgba, z, back, ids })
    }
    fn sample(&self, row: &RawRow, ch: &[Channel], j: usize) -> Res<Sample> {
        let f = |i: usize| -> Res<f32> {
            let c = &ch[i];
            let b = &row.planes[i][j * c.size..(j + 1) * c.size];
            let v = match c.kind {
                1 => f16::from_bits(u16::from_le_bytes(b.try_into()?)).to_f32(),
                2 => f32::from_le_bytes(b.try_into()?),
                _ => return err("invalid selected deep optical sample storage"),
            };
            if v.is_finite() {
                Ok(v)
            } else {
                err("nonfinite original deep optical sample")
            }
        };
        let rgba = [
            f(self.rgba[0])?,
            f(self.rgba[1])?,
            f(self.rgba[2])?,
            f(self.rgba[3])?,
        ];
        let z = f(self.z)?;
        let back = self.back.map(f).transpose()?.unwrap_or(z);
        if !(0. ..=1.).contains(&rgba[3]) || z < 0. || back < 0. {
            return err(
                "original deep sample has invalid scalar opacity or negative physical depth",
            );
        }
        Ok(Sample {
            rgba,
            z,
            back: back.max(z),
        })
    }
}

fn attrs(reader: &RawReader, req: &Request, frame: i64) -> Res<Attrs> {
    let src = &reader.source.lay;
    if src.data != [0, 0, req.width as i32 - 1, req.height as i32 - 1]
        || src.display != src.data
        || (src.w, src.h) != (req.width as usize, req.height as usize)
        || f32::from_le_bytes(fixed(&src.meta, b"pixelAspectRatio", b"float", 4)?.try_into()?) != 1.
        || f32::from_le_bytes(fixed(&src.meta, b"screenWindowWidth", b"float", 4)?.try_into()?)
            != 1.
        || fixed(&src.meta, b"screenWindowCenter", b"v2f", 8)?
            .chunks_exact(4)
            .any(|v| f32::from_le_bytes(v.try_into().unwrap()) != 0.)
        || [
            b"worldToCamera".as_slice(),
            b"worldToNDC",
            b"view",
            b"timeCode",
        ]
        .iter()
        .any(|k| src.meta.contains_key(*k))
        || reader.source.aces_container.is_some()
    {
        return err("reviewed deep object shot requires full origin-zero square-pixel raster, centered screen, no camera/view/timecode or ACES-container profile");
    }
    if !src
        .meta
        .get(b"colorInteropID".as_slice())
        .is_some_and(|(_, v)| v == COLOR_IDS[req.gamut])
        || !src.meta.contains_key(b"chromaticities".as_slice())
        || !src.meta.contains_key(b"whiteLuminance".as_slice())
    {
        return err("reviewed deep object shot requires explicit matching scene-linear Color Interop ID, chromaticities and reference white");
    }
    super::super::super::transform::verify_contribution_linear(src, reader.source.aces_container)?;
    let white = f64::from(f32::from_le_bytes(
        fixed(&src.meta, b"whiteLuminance", b"float", 4)?.try_into()?,
    ));
    if (white - req.reference_white_nits).abs() > req.reference_white_nits * 1e-6 {
        return err("deep shot original reference white differs from reviewed shot");
    }
    let (_, wp) = crate::color::managed::chroma(req.gamut);
    if let Some((_, v)) = src.meta.get(b"adoptedNeutral".as_slice()) {
        if v.chunks_exact(4)
            .zip(wp)
            .any(|(x, w)| (f64::from(f32::from_le_bytes(x.try_into().unwrap())) - w).abs() > 1e-6)
        {
            return err("deep shot adopted neutral differs from declared scene-linear white");
        }
    }
    for key in reader.attrs.keys() {
        if src.meta.contains_key(key)
            || STRUCTURAL.contains(&key.as_slice())
            || key == b"idManifest"
        {
            continue;
        }
        match key.as_slice() {
            b"kimoAlphaMode" => {
                if !reader
                    .attrs
                    .get(key)
                    .is_some_and(|(t, v)| t == b"string" && v == b"associated")
                {
                    return err("deep shot original alpha marker contradicts scalar associated optical contract");
                }
            }
            b"kimoPlateFrame" | b"kimoPlateRateNum" | b"kimoPlateRateDen" => {
                let expected = match key.as_slice() {
                    b"kimoPlateFrame" => frame,
                    b"kimoPlateRateNum" => req.rate.num,
                    _ => req.rate.den,
                };
                if i64::from(i32::from_le_bytes(
                    fixed(&reader.attrs, key, b"int", 4)?.try_into()?,
                )) != expected
                {
                    return err("deep shot original frame/clock marker contradicts reviewed row");
                }
            }
            b"framesPerSecond" => {
                let v = fixed(&reader.attrs, key, b"rational", 8)?;
                let n = i64::from(i32::from_le_bytes(v[..4].try_into()?));
                let d = i64::from(u32::from_le_bytes(v[4..].try_into()?));
                if n <= 0
                    || d == 0
                    || i128::from(n) * i128::from(req.rate.den)
                        != i128::from(d) * i128::from(req.rate.num)
                {
                    return err("deep shot original standard frame rate contradicts reviewed rate");
                }
            }
            _ => {
                return err(
                    "reviewed deep object shot original contains unsupported semantic metadata",
                )
            }
        }
    }
    let mut out = metadata(reader, true, &[])?;
    out.insert(
        b"kimoAlphaMode".to_vec(),
        (b"string".to_vec(), b"associated".to_vec()),
    );
    for (key, value) in [
        (b"kimoPlateFrame".as_slice(), frame),
        (b"kimoPlateRateNum", req.rate.num),
        (b"kimoPlateRateDen", req.rate.den),
    ] {
        out.insert(
            key.to_vec(),
            (
                b"int".to_vec(),
                i32::try_from(value)?.to_le_bytes().to_vec(),
            ),
        );
    }
    Ok(out)
}

// Neumaier compensation, with a product residual to prevent signed HDR
// cancellation from being needlessly lost before checking FLOAT storage.
#[derive(Default, Clone, Copy)]
struct Sum {
    hi: f64,
    lo: f64,
}
impl Sum {
    fn add(&mut self, x: f64) {
        let t = self.hi + x;
        self.lo += if self.hi.abs() >= x.abs() {
            (self.hi - t) + x
        } else {
            (x - t) + self.hi
        };
        self.hi = t;
    }
    fn product(&mut self, w: f64, v: f32) {
        let v = f64::from(v);
        let p = w * v;
        self.add(p);
        self.add(w.mul_add(v, -p));
    }
    fn value(self) -> f64 {
        self.hi + self.lo
    }
}
#[derive(Default, Serialize)]
struct Counts {
    source_samples: u64,
    selected_samples: u64,
    visible_selected_samples: u64,
    occluded_selected_samples: u64,
    nonzero_pixels: u64,
}
fn output_pixel(sums: [Sum; 4]) -> Res<([f32; 4], [f32; 4])> {
    let v = sums.map(Sum::value);
    if v.iter().any(|x| !x.is_finite()) || !(-1e-12..=1. + 1e-12).contains(&v[3]) {
        return err("deep selected visible contribution exceeds finite scalar RGBA");
    }
    let mut p = v.map(|x| x as f32);
    p[3] = v[3].clamp(0., 1.) as f32;
    if p.iter().any(|x| !x.is_finite()) {
        return err("deep selected visible contribution exceeds finite FLOAT storage");
    }
    // Ordinary editable sources carry straight RGBA internally. Preserve
    // native associated output words, but refuse material that cannot be
    // unassociated to finite straight FLOAT codes. No discarded emission.
    let mut straight = p;
    let a = p[3];
    if a == 0. {
        if p[..3] != [0.; 3] {
            return err("selected visible zero-alpha emission cannot be represented by ordinary editable RGBA");
        }
    } else {
        for c in &mut straight[..3] {
            *c /= a;
            if !c.is_finite() {
                return err("selected visible contribution FLOAT unassociation overflow");
            }
        }
    }
    Ok((p, straight))
}
fn charge(work: &mut usize, n: usize) -> Res<()> {
    *work = work
        .checked_sub(n)
        .ok_or("reviewed deep object shot aggregate optical work limit exceeded")?;
    Ok(())
}
fn row_pixels(
    reader: &RawReader,
    row: &RawRow,
    route: &Routes,
    ids: &Mapping,
    work: &mut usize,
    counts: &mut Counts,
    assoc_hash: &mut Sha256,
    straight_hash: &mut Sha256,
) -> Res<Vec<Vec<f32>>> {
    route.ids.validate_row(row)?;
    let width = reader.source.lay.w;
    let mut planes = vec![vec![0f32; width]; 4]; // A,B,G,R lexicographic file order
    let mut samples = Vec::new();
    let mut selected = Vec::new();
    let mut weights = Vec::new();
    let mut from = 0;
    for (x, &to) in row.ends.iter().enumerate() {
        if x % 256 == 0 {
            crate::guard::check();
        }
        if to - from > PER_PIXEL {
            return err("deep object shot pixel sample count exceeds optical limit");
        }
        charge(work, 1 + (to - from) * (route.ids.word_count() + 8))?;
        samples.clear();
        selected.clear();
        for j in from..to {
            let id = route.ids.read(row, j)?;
            if ids.known.binary_search(&id).is_err() {
                return err("original deep sample contains undeclared native ID bits");
            }
            samples.push(route.sample(row, &reader.output_channels, j)?);
            selected.push(ids.selected.contains(&id));
        }
        counts.source_samples += samples.len() as u64;
        // All original optical samples participate: even when selected IDs
        // are hidden, an unselected object's extinction is never removed.
        math::visibility_weights(&samples, &[], work, &mut weights)?;
        let mut sums = [Sum::default(); 4];
        for (i, (&w, &pick)) in weights.iter().zip(&selected).enumerate() {
            if pick {
                counts.selected_samples += 1;
                if w > 0. {
                    counts.visible_selected_samples += 1;
                } else {
                    counts.occluded_selected_samples += 1;
                }
                for (s, v) in sums.iter_mut().zip(samples[i].rgba) {
                    s.product(w, v);
                }
            }
        }
        let (assoc, straight) = output_pixel(sums)?;
        if assoc.iter().any(|x| *x != 0.) {
            counts.nonzero_pixels += 1;
        }
        for v in assoc {
            assoc_hash.update(&v.to_le_bytes());
        }
        for v in straight {
            straight_hash.update(&v.to_le_bytes());
        }
        for (i, v) in [assoc[3], assoc[2], assoc[1], assoc[0]]
            .into_iter()
            .enumerate()
        {
            planes[i][x] = v;
        }
        from = to;
    }
    Ok(planes)
}

struct Pin {
    requested: PathBuf,
    canonical: PathBuf,
    bytes: u64,
    sha256: String,
    stamp: Metadata,
}
fn verify_originals(pins: &[Pin]) -> Res<()> {
    for pin in pins {
        crate::guard::check();
        if canonical_regular(&pin.requested)? != pin.canonical {
            return err("reviewed deep original path changed before shot publication");
        }
        let (stamp, sha) = digest_file(&pin.canonical, Some(pin.bytes))?;
        if !same_stamp(&stamp, &pin.stamp)
            || sha != pin.sha256
            || canonical_regular(&pin.requested)? != pin.canonical
        {
            return err("reviewed deep original bytes changed before shot publication");
        }
    }
    Ok(())
}

pub(super) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("verified deep object shot: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let req: Request = serde_json::from_value(a.clone())?;
    req.admit()?;
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED_MEMORY)
        .filter(|v| *v > 0)
        .ok_or("insufficient deep object shot memory")?;
    crate::resource_limits::reserve(FIXED_MEMORY as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let chunk_bytes = (available / 4).min(128 << 20) as usize;
    let mut sample_remaining = limits.max_samples.min(MAX_SAMPLES);
    let mut encoded_remaining = MAX_BYTES;
    let mut decoded_remaining = MAX_BYTES;
    let mut work = MAX_WORK;
    let mut package = OutputSequence::new_associated(&req.output_dir, req.package_spec())?;
    let scratch = package.stage().join("reviewed-original.exr");
    let mut pins = Vec::with_capacity(req.frames.len());
    let mut source_names = BTreeSet::new();
    let mut mapping_ref: Option<(String, Vec<Selected>, &'static str)> = None;
    let mut reports = Vec::with_capacity(req.frames.len());
    let output_channels: Vec<_> = ["A", "B", "G", "R"]
        .into_iter()
        .map(|n| FlatAovChannel {
            name: n.into(),
            p_linear: n == "A",
        })
        .collect();

    for job in &req.frames {
        crate::guard::check();
        let canonical = canonical_regular(&job.source_path)?;
        if !source_names.insert(canonical.clone()) {
            return err("reviewed deep shot reuses an original source path");
        }
        let plate = Plate {
            source_path: canonical.clone(),
            sha256: job.sha256.clone(),
        };
        // Bound the actual handle copy by the explicitly reviewed row extent,
        // not merely by a larger shot-wide budget if a path was substituted.
        let mut frame_budget = job.bytes.min(encoded_remaining);
        let snapshot = Snapshot::copy(&plate, scratch.clone(), &mut frame_budget)?;
        if snapshot.stamp.len() != job.bytes || frame_budget != 0 {
            return err("reviewed deep original byte count differs from shot row");
        }
        encoded_remaining = encoded_remaining
            .checked_sub(job.bytes)
            .ok_or("reviewed deep object shot aggregate encoded byte budget exceeded")?;
        let mut admission = limits;
        admission.memory_bytes = available;
        let restore = crate::resource_limits::install(admission);
        let reader = Reader::open_impl(
            &snapshot.path,
            req.source_part_index,
            false,
            None,
            limits.max_pixels,
            usize::try_from(sample_remaining)?,
            cap,
            band,
            chunk_bytes,
            true,
        )?;
        drop(restore);
        let mut reader = RawReader::new(reader, None)?;
        let declared = reader.source.declared_samples();
        let decoded = reader.source.declared_bytes();
        sample_remaining = sample_remaining
            .checked_sub(declared)
            .ok_or("reviewed deep object shot aggregate sample budget exceeded")?;
        decoded_remaining = decoded_remaining
            .checked_sub(decoded)
            .ok_or("reviewed deep object shot aggregate decoded byte budget exceeded")?;
        let retained = reader.source.retained_chunks_bytes() as u64;
        if retained > available {
            return err(
                "reviewed deep object shot retained native chunk table exceeds memory budget",
            );
        }
        crate::resource_limits::reserve(usize::try_from(FIXED_MEMORY + retained)?)?;
        let route = Routes::new(&reader, &req)?;
        let map = mapping(&reader, &req)?;
        if mapping_ref
            .as_ref()
            .is_some_and(|(digest, _, _)| digest != &map.semantic_sha256)
        {
            return err("reviewed deep shot IDManifest name-to-ID mapping or semantics changed between frames");
        }
        if mapping_ref.is_none() {
            mapping_ref = Some((map.semantic_sha256.clone(), map.rows.clone(), map.lifetime));
        }
        let layout = reader.source.lay.clone();
        let attrs = attrs(&reader, &req, job.frame)?;
        let path = package.frame_path(job.frame)?;
        let mut writer = FlatAovWriter::create(
            path.to_str().ok_or("invalid output frame path")?,
            &layout,
            &output_channels,
            attrs,
        )?;
        let mut counts = Counts::default();
        let mut assoc = Sha256::new();
        let mut straight = Sha256::new();
        for y in 0..layout.h {
            crate::guard::check();
            let plan = retained
                .checked_add(reader.plan(y))
                .and_then(|n| n.checked_add(writer.retained()))
                .and_then(|n| n.checked_add(2 << 20))
                .ok_or("reviewed deep object shot row memory plan overflow")?;
            if plan > available {
                return err("reviewed deep object shot native row/strip + writer + optical workspace exceeds memory budget");
            }
            crate::resource_limits::reserve(usize::try_from(FIXED_MEMORY + plan)?)?;
            let row = reader.row(y)?;
            writer.row(&row_pixels(
                &reader,
                &row,
                &route,
                &map,
                &mut work,
                &mut counts,
                &mut assoc,
                &mut straight,
            )?)?;
        }
        if counts.source_samples != declared || reader.source.samples as u64 != declared {
            return err("reviewed deep object shot failed to consume every original sample");
        }
        reader.source.unchanged()?;
        let part = reader.source.part_index;
        drop(reader);
        writer.finish()?;
        snapshot.verify(&plate)?;
        if canonical_regular(&job.source_path)? != canonical {
            return err("reviewed deep original path changed after sample decode");
        }
        std::fs::remove_file(&scratch)?;
        let assoc_sha = assoc.finish_hex();
        let straight_sha = straight.finish_hex();
        let row = package.record_frame(job.frame, Some(&straight_sha))?;
        reports.push(json!({"source":job,"source_part_index":part,"source_decoded_bytes":decoded,
            "native_associated_rgba_f32le_sha256":assoc_sha,"decoded_straight_rgba_f32le_sha256":straight_sha,
            "counts":counts,"output":row}));
        pins.push(Pin {
            requested: job.source_path.clone(),
            canonical,
            bytes: job.bytes,
            sha256: job.sha256.clone(),
            stamp: snapshot.stamp,
        });
    }
    let (semantic, selected, lifetime) = mapping_ref.ok_or("empty reviewed deep object shot")?;
    let provenance = json!({
        "model":MODEL, "scope":"visible additive associated contribution from selected original native deep samples; nonselected still occlude; not an OVER reconstruction or isolated unobstructed object",
        "source_profile":req.association,"overlap_model":req.overlap_model,"coincident_points":req.coincident_points,
        "id_channel":req.id_channel,"id_high_channel":req.id_high_channel,"id_domain":req.domain().label(),
        "id_manifest_semantic_sha256":semantic,"id_manifest_lifetime":lifetime,"selected":selected,"frames":reports,
        "reviewed_snapshot_and_final_original_sha256":true,"source_sample_bits_untouched":true,
        "aggregate_source_samples":limits.max_samples.min(MAX_SAMPLES)-sample_remaining,
        "aggregate_source_decoded_bytes":MAX_BYTES-decoded_remaining,"aggregate_optical_work":MAX_WORK-work,
        "output_contract":"associated FLOAT32, canonical verified ordinary scene-linear sequence; original contribution additive, not independent OVER or revealed geometry"
    });
    let receipt = package.finish_checked(provenance.clone(), || {
        verify_originals(&pins).map_err(|e| e.to_string())
    })?;
    Ok(json!({"package":receipt,"proof":provenance}))
}
