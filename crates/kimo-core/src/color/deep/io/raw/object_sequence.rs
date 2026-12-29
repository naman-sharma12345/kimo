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

#[path = "chromatic_object_grade.rs"]
mod grade;

#[path = "deep_delivery.rs"]
mod delivery;
pub(super) fn run_delivery(a: &Value) -> Result<Value, String> {
    delivery::run(a).map_err(|e| format!("verified deep delivery: {e}"))
}

pub(super) fn run_density_delivery(a: &Value) -> Result<Value, String> {
    delivery::run_density(a).map_err(|e| format!("verified chromatic density delivery: {e}"))
}

pub(super) fn run_light_group_delivery(a: &Value) -> Result<Value, String> {
    delivery::run_light_groups(a)
        .map_err(|e| format!("verified selected chromatic light-group delivery: {e}"))
}

pub(super) fn run_depth_partition(a: &Value) -> Result<Value, String> {
    delivery::run_bands(a).map_err(|e| format!("verified chromatic native depth partition: {e}"))
}

#[path = "chromatic_contribution_sequence.rs"]
mod decomposition;
pub(super) fn run_decomposition(a: &Value) -> Result<Value, String> {
    decomposition::run(a).map_err(|e| format!("verified chromatic deep contributions: {e}"))
}

pub(super) fn run_group_decomposition(a: &Value) -> Result<Value, String> {
    decomposition::run_groups(a).map_err(|e| format!("verified chromatic deep ID partitions: {e}"))
}

pub(super) fn run_multipart_turnover(a: &Value) -> Result<Value, String> {
    decomposition::run_multipart(a)
        .map_err(|e| format!("verified chromatic standard multipart shot: {e}"))
}

pub(super) fn run_affine_transport(a:&Value)->Result<Value,String>{decomposition::run_affine(a).map_err(|e|format!("verified chromatic affine transport: {e}"))}
pub(super) fn apply_affine_transport(a:&Value)->Result<Value,String>{decomposition::apply_affine(a).map_err(|e|format!("verified stored affine transport: {e}"))}

pub(super) fn run_shutter_exposure(a:&Value)->Result<Value,String>{decomposition::run_shutter(a).map_err(|e|format!("verified native chromatic deep shutter: {e}"))}

pub(super) fn run_light_space_shadow(a:&Value)->Result<Value,String>{delivery::run_light_space_shadow(a).map_err(|e|format!("reviewed native deep light-space shadow: {e}"))}

pub(super) fn run_asset_patch(a:&Value)->Result<Value,String>{delivery::run_asset_patch(a).map_err(|e|format!("reviewed native deep asset replacement: {e}"))}

pub(super) fn run_diffuse_texture(a:&Value)->Result<Value,String>{delivery::run_diffuse_texture(a).map_err(|e|format!("reviewed native deep diffuse material retexture: {e}"))}

pub(super) fn run_spatial_coverage(a:&Value)->Result<Value,String>{decomposition::run_spatial(a).map_err(|e|format!("reviewed native deep correlated spatial coverage: {e}"))}

pub(super) fn run_volume(a:&Value)->Result<Value,String>{decomposition::run_volume(a).map_err(|e|format!("reviewed native chromatic deep volume: {e}"))}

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
    fn admit(&self, chromatic: bool) -> Res<()> {
        self.admit_profile(chromatic, true)
    }
    fn admit_profile(&self, chromatic: bool, require_selection: bool) -> Res<()> {
        self.package_spec().validate()?;
        self.domain()
            .validate_route(&self.id_channel, self.id_high_channel.as_deref())?;
        if self.association
            != if chromatic {
                "component_associated_scene_linear"
            } else {
                "scalar_associated_scene_linear"
            }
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
            || (if require_selection {
                !(1..=MAX_SELECTION).contains(&self.selection.len())
            } else {
                !self.selection.is_empty()
            })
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
    component_a: Option<[usize; 3]>,
    rgba: [usize; 4],
    z: usize,
    back: Option<usize>,
    ids: Slots,
}
impl Routes {
    fn new(reader: &RawReader, req: &Request, chromatic: bool) -> Res<Self> {
        Self::new_with_extra(reader, req, chromatic, 0)
    }
    // An exact opt-in for separately verified complete native RGB AOV
    // routes; ordinary object/density delivery still accepts no extra words.
    fn new_with_extra(
        reader: &RawReader,
        req: &Request,
        chromatic: bool,
        extra: usize,
    ) -> Res<Self> {
        let ch = &reader.output_channels;
        let ids = req
            .domain()
            .bind(ch, &req.id_channel, req.id_high_channel.as_deref())?;
        let find = |name: &[u8]| ch.iter().position(|c| c.name.as_slice() == name);
        let get = |name: &[u8]| find(name).ok_or("missing exact base deep RGBA or Z channel");
        let rgba = [get(b"R")?, get(b"G")?, get(b"B")?, get(b"A")?];
        let z = get(b"Z")?;
        let back = find(b"ZBack");
        let component_a = if chromatic {
            if back.is_none() {
                return err("chromatic object grade requires explicit ZBack");
            }
            Some([get(b"AR")?, get(b"AG")?, get(b"AB")?])
        } else {
            None
        };
        let slots: Vec<_> = rgba
            .into_iter()
            .chain([z])
            .chain(back)
            .chain(component_a.into_iter().flatten())
            .collect();
        if ch.len() != slots.len() + ids.word_count() + extra
            || slots
                .iter()
                .any(|&i| ids.contains(i) || !matches!(ch[i].kind, 1 | 2))
        {
            return err("deep object shot requires exactly native HALF/FLOAT base RGBA,Z[,ZBack] and selected UINT ID word(s); no extra/component opacity or ambiguous AOVs");
        }
        Ok(Self {
            component_a,
            rgba,
            z,
            back,
            ids,
        })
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

fn attrs(reader: &RawReader, req: &Request, frame: i64, chromatic: bool) -> Res<Attrs> {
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
            super::chromatic::TAG if chromatic => {
                if !reader
                    .attrs
                    .get(key)
                    .is_some_and(|(t, v)| t == b"string" && v == super::chromatic::PROFILE)
                {
                    return err("conflicting deep chromatic profile metadata");
                }
            }
            b"kimoAlphaMode" => {
                let expected: &[u8] = if chromatic {
                    b"component_associated"
                } else {
                    b"associated"
                };
                if !reader
                    .attrs
                    .get(key)
                    .is_some_and(|(t, v)| t == b"string" && v == expected)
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
        (
            b"string".to_vec(),
            if chromatic {
                b"straight".to_vec()
            } else {
                b"associated".to_vec()
            },
        ),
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

// Error-free accumulation of the ALREADY derived binary64 optical weights
// times the native binary32 sample words. The transcendental optical solve
// remains binary64. Scaling by 2^512 makes even a product of the smallest
// positive f64 and f32 normal in the working domain, with generous exponent
// headroom for 4096 finite samples. Retain product residual and TwoSum low
// words; f64 rounding must not decide a final f32 midpoint or overflow tie.
const ROUND_SCALE: f64 = f64::from_bits(1535u64 << 52);
const MAX_FLOAT_BITS: u32 = 0x7f7f_ffff;
const OVERFLOW_MIDPOINT: f64 = f32::MAX as f64 + f64::from_bits(1126u64 << 52);
const PARTS: usize = 64;
#[derive(Clone, Copy)]
struct Sum {
    parts: [f64; PARTS],
    n: usize,
}
impl Default for Sum {
    fn default() -> Self {
        Self {
            parts: [0.; PARTS],
            n: 0,
        }
    }
}
impl Sum {
    fn add(&mut self, mut x: f64, work: &mut usize) -> Res<()> {
        if x == 0. {
            return Ok(());
        }
        charge(work, self.n + 1)?;
        let mut n = 0;
        for j in 0..self.n {
            let mut y = self.parts[j];
            if x.abs() < y.abs() {
                std::mem::swap(&mut x, &mut y);
            }
            let hi = x + y;
            let lo = y - (hi - x);
            if lo != 0. {
                self.parts[n] = lo;
                n += 1;
            }
            x = hi;
        }
        if x != 0. {
            if n >= PARTS {
                return err("reviewed deep object contribution expansion bound exceeded");
            }
            self.parts[n] = x;
            n += 1;
        }
        self.n = n;
        Ok(())
    }
    fn product(&mut self, w: f64, v: f32, work: &mut usize) -> Res<()> {
        self.weighted(w, f64::from(v), work)
    }
    // v is an exact binary32 sample or its exact binary32 × binary32 gain
    // product (at most 48 significant bits); no intermediate FLOAT rounding.
    fn weighted(&mut self, w: f64, v: f64, work: &mut usize) -> Res<()> {
        let scaled = v * ROUND_SCALE;
        let p = w * scaled;
        self.add(p, work)?;
        self.add(w.mul_add(scaled, -p), work)
    }
    fn value(&self) -> f64 {
        self.parts[..self.n].iter().copied().sum::<f64>() / ROUND_SCALE
    }
    fn sign(&self) -> std::cmp::Ordering {
        self.parts[..self.n]
            .iter()
            .rev()
            .find(|x| **x != 0.)
            .map_or(std::cmp::Ordering::Equal, |x| {
                if *x < 0. {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            })
    }
    fn compare_abs(
        &self,
        midpoint: f64,
        negative: bool,
        work: &mut usize,
    ) -> Res<std::cmp::Ordering> {
        let mut residual = *self;
        residual.add(
            if negative {
                midpoint * ROUND_SCALE
            } else {
                -midpoint * ROUND_SCALE
            },
            work,
        )?;
        let sign = residual.sign();
        Ok(if negative { sign.reverse() } else { sign })
    }
    fn f32(&self, work: &mut usize) -> Res<f32> {
        use std::cmp::Ordering as Cmp;
        if self.n == 0 {
            return Ok(0.);
        }
        if self.n == 1 {
            // One exact scaled binary64 term: direct cast has no f64 sum
            // roundoff. Values below f64 range are also below f32 range.
            let v = (self.parts[0] / ROUND_SCALE) as f32;
            return if v.is_finite() {
                Ok(v)
            } else {
                err("deep selected visible contribution exceeds finite FLOAT storage")
            };
        }
        let sign = self.sign();
        if sign == Cmp::Equal {
            return Ok(0.);
        }
        let negative = sign == Cmp::Less;
        let sign_bit = if negative { 0x8000_0000 } else { 0 };
        let mut bits = (self.value().abs() as f32).to_bits();
        for _ in 0..3 {
            if bits > MAX_FLOAT_BITS {
                if self.compare_abs(OVERFLOW_MIDPOINT, negative, work)? == Cmp::Less {
                    bits = MAX_FLOAT_BITS;
                    continue;
                }
                return err("deep selected visible contribution exceeds finite FLOAT storage");
            }
            let cur = f64::from(f32::from_bits(bits));
            if bits > 0 {
                let lower = (cur + f64::from(f32::from_bits(bits - 1))) * 0.5;
                let c = self.compare_abs(lower, negative, work)?;
                if c == Cmp::Less || (c == Cmp::Equal && bits & 1 != 0) {
                    bits -= 1;
                    continue;
                }
            }
            let upper = if bits == MAX_FLOAT_BITS {
                OVERFLOW_MIDPOINT
            } else {
                (cur + f64::from(f32::from_bits(bits + 1))) * 0.5
            };
            let c = self.compare_abs(upper, negative, work)?;
            if c == Cmp::Greater || (c == Cmp::Equal && bits & 1 != 0) {
                if bits == MAX_FLOAT_BITS {
                    return err("deep selected visible contribution exceeds finite FLOAT storage");
                }
                bits += 1;
                continue;
            }
            return Ok(f32::from_bits(bits | sign_bit));
        }
        err("reviewed deep object contribution final FLOAT rounding candidate did not converge")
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
fn output_pixel(sums: [Sum; 4], work: &mut usize) -> Res<([f32; 4], [f32; 4])> {
    let v = sums.map(|s| s.value());
    if v.iter().any(|x| !x.is_finite()) || !(-1e-12..=1. + 1e-12).contains(&v[3]) {
        return err("deep selected visible contribution exceeds finite scalar RGBA");
    }
    let mut p = [0.; 4];
    for (dst, s) in p.iter_mut().zip(&sums) {
        *dst = s.f32(work)?;
    }
    // Numerical tolerance is only for the mathematically bounded alpha.
    p[3] = p[3].clamp(0., 1.);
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
        // The ordinary compositor intentionally skips transparent pixels;
        // canonicalize numeric zero here so empty contribution pixels replay
        // identically (no undefined hidden signed-zero distinction).
        p = [0.; 4];
        straight = p;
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
                    s.product(w, v, work)?;
                }
            }
        }
        let (assoc, straight) = output_pixel(sums, work)?;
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
    inner(
        serde_json::from_value(a.clone()).map_err(|e| e.to_string())?,
        None,
    )
    .map_err(|e| format!("verified deep object shot: {e}"))
}
pub(super) fn run_grade(a: &Value) -> Result<Value, String> {
    grade::request(a)
        .and_then(|(req, g)| inner(req, Some(g)))
        .map_err(|e| format!("chromatic deep object grade: {e}"))
}
fn inner(req: Request, grade: Option<grade::Grade>) -> Res<Value> {
    let chromatic = grade.is_some();
    req.admit(chromatic)?;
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
    let mut package = if chromatic {
        OutputSequence::new(&req.output_dir, req.package_spec())?
    } else {
        OutputSequence::new_associated(&req.output_dir, req.package_spec())?
    };
    let mut registration = None;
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

    for (index, job) in req.frames.iter().enumerate() {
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
        let route = Routes::new(&reader, &req, chromatic)?;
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
        let attrs = attrs(&reader, &req, job.frame, chromatic)?;
        let backing = grade.as_ref().and_then(|g| g.backings[index].as_ref());
        let picture = if chromatic {
            if registration.as_ref().is_some_and(|l| l != &layout) {
                return err("deep chromatic registration changed across reviewed shot");
            }
            if registration.is_none() {
                registration = Some(layout.clone());
            }
            backing
                .map(|b| {
                    grade::background(
                        b,
                        &layout,
                        req.package_spec(),
                        job.frame,
                        &package.stage().join("reviewed-background.exr"),
                        available.saturating_sub(retained),
                        &mut encoded_remaining,
                        &mut pins,
                    )
                })
                .transpose()?
        } else {
            None
        };
        let bg_bytes = picture.as_ref().map_or(0, |f| (f.d.len() as u64) * 4);
        let mut extinction = Sha256::new();
        let mut grade_counts = grade::GradeCounts::default();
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
                .checked_add(bg_bytes)
                .and_then(|n| n.checked_add(reader.plan(y)))
                .and_then(|n| n.checked_add(writer.retained()))
                .and_then(|n| n.checked_add(2 << 20))
                .ok_or("reviewed deep object shot row memory plan overflow")?;
            if plan > available {
                return err("reviewed deep object shot native row/strip + writer + optical workspace exceeds memory budget");
            }
            crate::resource_limits::reserve(usize::try_from(FIXED_MEMORY + plan)?)?;
            let row = reader.row(y)?;
            if let Some(g) = &grade {
                let bg = picture
                    .as_ref()
                    .map(|f| &f.d[y * layout.w * 4..(y + 1) * layout.w * 4]);
                writer.row(&grade::row_pixels(
                    &reader,
                    &row,
                    &route,
                    &map,
                    g.gain,
                    bg,
                    &mut work,
                    &mut counts,
                    &mut grade_counts,
                    &mut extinction,
                    &mut straight,
                )?)?;
            } else {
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
        }
        if counts.source_samples != declared || reader.source.samples as u64 != declared {
            return err("reviewed deep object shot failed to consume every original sample");
        }
        reader.source.unchanged()?;
        let part = reader.source.part_index;
        drop(reader);
        // record_frame performs a full independent ordinary decode. Release
        // the live opaque backing and per-frame ID table BEFORE that decode,
        // not merely at the end of this loop's lexical scope.
        drop(picture);
        drop(map);
        writer.finish()?;
        snapshot.verify(&plate)?;
        if canonical_regular(&job.source_path)? != canonical {
            return err("reviewed deep original path changed after sample decode");
        }
        std::fs::remove_file(&scratch)?;
        let assoc_sha = assoc.finish_hex();
        let straight_sha = straight.finish_hex();
        let row = package.record_frame(job.frame, Some(&straight_sha))?;
        if chromatic {
            reports.push(json!({"source":job,"source_part_index":part,"source_decoded_bytes":decoded,
            "opaque_background":backing,"selected_original_records":counts.selected_samples,"original_records":counts.source_samples,
            "extinction":grade_counts,"transmission_r_g_b_general_f64le_sha256":extinction.finish_hex(),
            "decoded_straight_rgba_f32le_sha256":straight_sha,"output":row}));
        } else {
            reports.push(json!({"source":job,"source_part_index":part,"source_decoded_bytes":decoded,
            "native_associated_rgba_f32le_sha256":assoc_sha,"decoded_straight_rgba_f32le_sha256":straight_sha,
            "counts":counts,"output":row}));
        }
        pins.push(Pin {
            requested: job.source_path.clone(),
            canonical,
            bytes: job.bytes,
            sha256: job.sha256.clone(),
            stamp: snapshot.stamp,
        });
    }
    let (semantic, selected, lifetime) = mapping_ref.ok_or("empty reviewed deep object shot")?;
    let mut provenance = json!({
        "model":MODEL, "scope":"visible additive associated contribution from selected original native deep samples; nonselected still occlude; not an OVER reconstruction or isolated unobstructed object",
        "source_profile":req.association,"overlap_model":req.overlap_model,"coincident_points":req.coincident_points,
        "id_channel":req.id_channel,"id_high_channel":req.id_high_channel,"id_domain":req.domain().label(),
        "id_manifest_semantic_sha256":semantic,"id_manifest_lifetime":lifetime,"selected":selected,"frames":reports,
        "reviewed_snapshot_and_final_original_sha256":true,"source_sample_bits_untouched":true,
        "aggregate_source_samples":limits.max_samples.min(MAX_SAMPLES)-sample_remaining,
        "aggregate_source_decoded_bytes":MAX_BYTES-decoded_remaining,"aggregate_optical_work":MAX_WORK-work,
        "output_contract":"associated FLOAT32, canonical verified ordinary scene-linear sequence; original contribution additive, not independent OVER or revealed geometry"
    });
    if let Some(g) = grade {
        provenance["model"] = json!("reviewed_chromatic_deep_object_radiance_grade_v1");
        provenance["scope"]=json!("diagonal gain on selected original associated scene-linear RGB, full other radiance and all four extinction fields unchanged; not object reveal or an independent OVER foreground");
        provenance["gain_rgb_binary32"] = json!(g.gain);
        provenance["output_contract"]=json!("ordinary opaque straight FLOAT32; background RGB weighted by native full R/G/B transmittances (not scalar A); absent backing requires an actually opaque source sample in each of all four sweeps");
        provenance["aggregate_encoded_input_bytes"] = json!(MAX_BYTES - encoded_remaining);
    }
    let receipt = package.finish_checked(provenance.clone(), || {
        verify_originals(&pins).map_err(|e| e.to_string())
    })?;
    Ok(json!({"package":receipt,"proof":provenance}))
}
