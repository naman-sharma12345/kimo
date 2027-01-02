//! Reviewed additive deep light-group reweight. Edit radiance in the original
//! sample, before any optical flatten. The original beauty is the baseline:
//! add only the change in each declared contribution, retain its residual.
//! This is neither new light transport nor automatic renderer AOV semantics.
use super::chromatic_merge::{Plate, Snapshot};
use super::chromatic_over::{canonical_regular, digest_file, hash_ok, path_ok, ALPHA_TAG};
use super::*;
use serde::Serialize;
use std::cmp::Ordering as Cmp;

const MAX_BYTES: u64 = 4 << 30;
const MAX_WORK: u64 = 512_000_000;
// Exact power-of-two scale: a finite binary32 value times any admitted
// binary64 gain (including 2^-1074) has a smallest possible exact product
// bit at 2^-1223. Shifting by 512 makes that bit normal binary64, while the
// largest sum of eight 64x FLOAT32 groups still lies well below overflow.
// TwoSum and FMA product residuals are thus error-free, even for gains whose
// unscaled product or low part would underflow f64.
const ROUND_SCALE: f64 = f64::from_bits(1535u64 << 52);
const MAX_FLOAT_BITS: u32 = 0x7f7f_ffff;
const OVERFLOW_MIDPOINT: f64 = f32::MAX as f64 + f64::from_bits(1126u64 << 52);
const MODEL: &str = "reviewed_additive_associated_deep_light_groups_v1";
const TAG: &[u8] = b"kimoDeepLightGroups";
const COLOR_IDS: &[&[u8]] = &[
    b"lin_rec709_scene",
    b"lin_rec2020_scene",
    b"lin_p3d65_scene",
    b"lin_ap1_scene",
    b"lin_ap0_scene",
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Rgb {
    r: String,
    g: String,
    b: String,
}
impl Rgb {
    fn names(&self) -> [&str; 3] {
        [&self.r, &self.g, &self.b]
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Group {
    channels: Rgb,
    gain: [f64; 3],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    sha256: String,
    source_part_index: Option<usize>,
    path: PathBuf,
    association: String,
    additive_group_contract: String,
    opacity_channel: String,
    beauty: Rgb,
    groups: Vec<Group>,
    #[serde(default)]
    metadata_keys: Vec<String>,
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    compression: OutputCompression,
}
struct GroupSlots {
    rgb: [usize; 3],
    gain: [f64; 3],
}
struct Routes {
    a: usize,
    z: usize,
    back: Option<usize>,
    beauty: [usize; 3],
    groups: Vec<GroupSlots>,
}
fn find(ch: &[Channel], name: &str) -> Res<usize> {
    ch.iter()
        .position(|c| c.name == name.as_bytes())
        .ok_or_else(|| format!("missing reviewed deep light-group channel {name}").into())
}
fn bind_rgb(ch: &[Channel], route: &Rgb, claimed: &mut BTreeSet<usize>) -> Res<[usize; 3]> {
    // Restrict the new profile to conventional, explicitly named complete
    // RGB layers inheriting the common base A. A closer local scalar A
    // or component alpha means these are not the same optical association.
    let names = route.names();
    let prefix = names[0]
        .strip_suffix('R')
        .ok_or("light groups require conventional RGB triples")?;
    if (!prefix.is_empty()
        && (!prefix.ends_with('.') || prefix[..prefix.len() - 1].split('.').any(str::is_empty)))
        || names[1] != format!("{prefix}G")
        || names[2] != format!("{prefix}B")
        || names
            .iter()
            .any(|n| n.len() > 255 || n.is_empty() || !n.bytes().all(|b| b.is_ascii_graphic()))
    {
        return err("light groups require distinct complete conventional layer.R/G/B triples");
    }
    let mut local = prefix.trim_end_matches('.');
    while !local.is_empty() {
        if ch.iter().any(|c| c.name == format!("{local}.A").as_bytes()) {
            return err(
                "light group has a different nearer scalar A; common base opacity required",
            );
        }
        local = local.rsplit_once('.').map_or("", |(p, _)| p);
    }
    let mut slots = [0usize; 3];
    for (c, name) in names.into_iter().enumerate() {
        let i = find(ch, name)?;
        if ch[i].kind != 2 || ch[i].size != 4 || ch[i].p_linear != 0 || !claimed.insert(i) {
            return err("beauty and light groups must be distinct native FLOAT RGB channels with canonical color flags");
        }
        slots[c] = i;
    }
    Ok(slots)
}
fn routes(reader: &RawReader, r: &Request) -> Res<Routes> {
    let ch = &reader.output_channels;
    if r.opacity_channel != "A"
        || reader.attrs.contains_key(b"kimoDeepChromatic".as_slice())
        || ch.iter().any(|c| {
            matches!(
                c.name.rsplit(|&b| b == b'.').next(),
                Some(b"AR" | b"AG" | b"AB")
            )
        })
        || reader
            .attrs
            .get(ALPHA_TAG)
            .is_some_and(|(ty, v)| ty != b"string" || v != b"associated")
    {
        return err("reviewed light group reweight is scalar associated with base A only; component/straight optics refused");
    }
    let a = find(ch, "A")?;
    let z = find(ch, "Z")?;
    let back = ch.iter().position(|c| c.name == b"ZBack");
    let mut claimed = BTreeSet::new();
    for i in [Some(a), Some(z), back].into_iter().flatten() {
        if !matches!(ch[i].kind, 1 | 2) || !claimed.insert(i) {
            return err("deep light-group common opacity and physical depth must be distinct native HALF/FLOAT");
        }
    }
    let beauty = bind_rgb(ch, &r.beauty, &mut claimed)?;
    let groups = r
        .groups
        .iter()
        .map(|g| -> Res<_> {
            Ok(GroupSlots {
                rgb: bind_rgb(ch, &g.channels, &mut claimed)?,
                gain: g.gain,
            })
        })
        .collect::<Res<_>>()?;
    Ok(Routes {
        a,
        z,
        back,
        beauty,
        groups,
    })
}
fn registered_metadata(reader: &RawReader, r: &Request) -> Res<(Attrs, Value)> {
    let layout = &reader.source.lay;
    if !layout
        .meta
        .get(b"colorInteropID".as_slice())
        .is_some_and(|(_, v)| COLOR_IDS.contains(&v.as_slice()))
        || !layout.meta.contains_key(b"chromaticities".as_slice())
        || !layout.meta.contains_key(b"whiteLuminance".as_slice())
    {
        return err("reviewed deep light groups require explicit known scene-linear Color Interop ID, chromaticities and whiteLuminance");
    }
    super::super::super::transform::verify_contribution_linear(
        layout,
        reader.source.aces_container,
    )?;
    let screen =
        f32::from_le_bytes(fixed(&layout.meta, b"screenWindowWidth", b"float", 4)?.try_into()?);
    if screen <= 0. {
        return err("invalid registered screenWindowWidth");
    }
    if let Some((_, v)) = layout.meta.get(b"adoptedNeutral".as_slice()) {
        let x = f64::from(f32::from_le_bytes(v[..4].try_into()?));
        let y = f64::from(f32::from_le_bytes(v[4..].try_into()?));
        if x <= 0. || y <= 0. || x + y >= 1. {
            return err("invalid registered adoptedNeutral chromaticity");
        }
    }
    // Unknown semantic header attributes may carry alternate optics/color
    // or registration. Reject rather than silently interpreting/dropping
    // them. Explicit reviewed studio.* custom data alone may be retained
    // as opaque metadata; never let it override known structural/ID tags.
    if r.metadata_keys.iter().any(|k| {
        !k.starts_with("studio.") || k.len() > 255 || !k.bytes().all(|b| b.is_ascii_graphic())
    }) {
        return err("custom reviewed light-group metadata keys must be explicit studio.* names");
    }
    manifest_copy::reject_opaque_keys(reader, &r.metadata_keys)?;
    for key in reader.attrs.keys() {
        if !layout.meta.contains_key(key)
            && !STRUCTURAL.contains(&key.as_slice())
            && !matches!(key.as_slice(), b"idManifest" | ALPHA_TAG | TAG)
            && !r
                .metadata_keys
                .iter()
                .any(|s| s.as_bytes() == key.as_slice())
        {
            return err("reviewed light-group source has unsupported additional header metadata");
        }
    }
    if let Some((t, v)) = reader.attrs.get(TAG) {
        if t != b"string"
            || serde_json::from_slice::<Value>(v)?
                .get("model")
                .and_then(Value::as_str)
                != Some(MODEL)
        {
            return err("unrecognized existing deep light-group provenance");
        }
    }
    let mut attrs = metadata(reader, true, &r.metadata_keys)?;
    // All original native channels are retained and edits are only FLOAT
    // RGB; UINT ID group words/manifest remain unchanged. Validate standard
    // metadata before preserving exact original bytes; never copy opaque.
    let policy = if reader.attrs.contains_key(b"idManifest".as_slice()) {
        manifest_copy::Policy::Preserve
    } else {
        manifest_copy::Policy::Drop
    };
    let retained = reader.source.retained_chunks_bytes() as u64;
    let manifest_reserve = retained
        .checked_add(policy.reserve_bytes())
        .ok_or("manifest memory overflow")?;
    crate::resource_limits::reserve(usize::try_from(manifest_reserve)?)?;
    let id_manifest = manifest_copy::apply(reader, &mut attrs, policy)?;
    attrs.insert(
        ALPHA_TAG.to_vec(),
        (b"string".to_vec(), b"associated".to_vec()),
    );
    let provenance = json!({"model":MODEL,"source_sha256":r.sha256,"source_part_index":reader.source.part_index,
        "source_part_name":reader.source.part_name,"association":r.association,"additive_group_contract":r.additive_group_contract,
        "opacity_channel":r.opacity_channel,"beauty":r.beauty,"groups":r.groups,
        "derived_unselected_aovs_recomputed":false,"geometry_relighting":false});
    attrs.insert(
        TAG.to_vec(),
        (b"string".to_vec(), serde_json::to_vec(&provenance)?),
    );
    Ok((attrs, id_manifest))
}
fn optical(row: &RawRow, ch: &[Channel], slot: usize, j: usize) -> Res<f64> {
    let c = &ch[slot];
    let b = &row.planes[slot][j * c.size..(j + 1) * c.size];
    let v = if c.kind == 1 {
        f16::from_bits(u16::from_le_bytes(b.try_into()?)).to_f32()
    } else {
        f32::from_le_bytes(b.try_into()?)
    };
    if !v.is_finite() {
        return err("nonfinite selected deep light-group opacity, depth or radiance");
    }
    Ok(f64::from(v))
}
fn put(row: &mut RawRow, slot: usize, j: usize, value: f32) -> bool {
    let word = &mut row.planes[slot][j * 4..(j + 1) * 4];
    let next = value.to_le_bytes();
    if word == next.as_slice() {
        false
    } else {
        word.copy_from_slice(&next);
        true
    }
}

/// Small, bounded non-overlapping floating expansion. Error-free TwoSum
/// keeps the lost low parts instead of losing a small residual when large
/// signed contributions cancel. At most 1+3*8 original terms plus one exact
/// midpoint comparison; no heap. All terms are scaled by ROUND_SCALE.
#[derive(Clone)]
struct Expansion {
    parts: [f64; 26],
    n: usize,
}
impl Expansion {
    fn new(v: f64) -> Self {
        let mut out = Self {
            parts: [0.; 26],
            n: 0,
        };
        out.parts[0] = v;
        out.n = 1;
        out
    }
    fn add(&mut self, mut x: f64, work: &mut u64) -> Res<()> {
        if x == 0. {
            return Ok(());
        }
        charge(work, self.n as u64 + 1)?;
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
        if n >= self.parts.len() {
            return err("deep light-group compensated expansion bound exceeded");
        }
        self.parts[n] = x;
        self.n = n + 1;
        Ok(())
    }
    fn sign(&self) -> Cmp {
        // The nonzero partials are non-overlapping in increasing magnitude;
        // the highest nonzero partial gives the exact expansion's sign.
        self.parts[..self.n]
            .iter()
            .rev()
            .find(|v| **v != 0.)
            .map_or(
                Cmp::Equal,
                |v| if *v < 0. { Cmp::Less } else { Cmp::Greater },
            )
    }
    fn compare_abs(&self, midpoint: f64, negative: bool, work: &mut u64) -> Res<Cmp> {
        // A binary32 midpoint is exactly representable in f64. Test the
        // complete expansion against that exact midpoint, not an epsilon or
        // a rounded f64 approximation. One additional partial is admitted.
        let mut residual = self.clone();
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
    fn f32(&self, work: &mut u64) -> Res<f32> {
        let sign = self.sign();
        if sign == Cmp::Equal {
            return Ok(0.);
        }
        let negative = sign == Cmp::Less;
        let sign_bit = if negative { 0x8000_0000 } else { 0 };
        // This f64 approximation nominates a nearby FLOAT candidate only.
        // It may double-round at a midpoint, so it never decides the answer.
        let approx = self.parts[..self.n].iter().copied().sum::<f64>().abs() / ROUND_SCALE;
        let mut bits = (approx as f32).to_bits();
        for _ in 0..3 {
            if bits > MAX_FLOAT_BITS {
                if self.compare_abs(OVERFLOW_MIDPOINT, negative, work)? == Cmp::Less {
                    bits = MAX_FLOAT_BITS;
                    continue;
                }
                // Exactly halfway above MAX ties to infinity; do not clamp.
                return err("reweighted deep radiance exceeds finite FLOAT range");
            }
            let current = f64::from(f32::from_bits(bits));
            if bits > 0 {
                let lower = (current + f64::from(f32::from_bits(bits - 1))) * 0.5;
                let c = self.compare_abs(lower, negative, work)?;
                if c == Cmp::Less || (c == Cmp::Equal && bits & 1 != 0) {
                    bits -= 1;
                    continue;
                }
            }
            let upper = if bits == MAX_FLOAT_BITS {
                OVERFLOW_MIDPOINT
            } else {
                (current + f64::from(f32::from_bits(bits + 1))) * 0.5
            };
            let c = self.compare_abs(upper, negative, work)?;
            if c == Cmp::Greater || (c == Cmp::Equal && bits & 1 != 0) {
                if bits == MAX_FLOAT_BITS {
                    return err("reweighted deep radiance exceeds finite FLOAT range");
                }
                bits += 1;
                continue;
            }
            // Both exact midpoint tests pass, including subnormal and signed
            // underflow boundaries. Even native significand wins exact ties.
            return Ok(f32::from_bits(bits | sign_bit));
        }
        err("deep light-group exact FLOAT rounding candidate did not converge")
    }
}
/// Common original associated-radiance edit used by the reviewed chromatic
/// shot route. All inputs are genuine native FLOAT words, with independent
/// bounded binary64 gains. Never derive a beauty delta from rounded group
/// values; directly retain the baseline plus exact original product tails.
pub(super) fn reweight_component(
    beauty: f32,
    terms: &[(f32, f64)],
    work: &mut u64,
) -> Res<(f32, [f32; 8])> {
    if !beauty.is_finite()
        || !(1..=8).contains(&terms.len())
        || terms
            .iter()
            .any(|(v, g)| !v.is_finite() || !(0. ..=64.).contains(g))
    {
        return err("invalid reviewed original component light-group radiance or gain");
    }
    let mut sum = Expansion::new(f64::from(beauty) * ROUND_SCALE);
    let mut groups = [0.; 8];
    let mut delta = false;
    for (i, &(v, g)) in terms.iter().enumerate() {
        charge(work, 9)?;
        groups[i] = v;
        if g == 1. {
            continue;
        }
        let scaled = f64::from(v) * ROUND_SCALE;
        let product = if g == 0. { 0. } else { g * scaled };
        let low = if g == 0. {
            0.
        } else {
            g.mul_add(scaled, -product)
        };
        groups[i] = if g == 0. {
            0.
        } else if v == 0. {
            v
        } else {
            let mut exact = Expansion::new(product);
            exact.add(low, work)?;
            exact.f32(work)?
        };
        if product != scaled || low != 0. {
            delta = true;
            sum.add(-scaled, work)?;
            sum.add(product, work)?;
            sum.add(low, work)?;
        }
    }
    Ok((if delta { sum.f32(work)? } else { beauty }, groups))
}

fn charge(work: &mut u64, amount: u64) -> Res<()> {
    *work = work
        .checked_sub(amount)
        .ok_or("reviewed deep light-group work limit exceeded")?;
    Ok(())
}
#[derive(Default)]
struct Stats {
    samples: usize,
    volumes: usize,
    beauty_words: u64,
    group_words: u64,
    changed_samples: usize,
    zero_alpha_samples: usize,
}
fn edit_row(
    mut row: RawRow,
    ch: &[Channel],
    t: &Routes,
    stats: &mut Stats,
    work: &mut u64,
) -> Res<RawRow> {
    for j in 0..row.n() {
        if j % 4096 == 0 {
            crate::guard::check();
        }
        charge(work, 6 + t.groups.len() as u64 * 9)?;
        let a = optical(&row, ch, t.a, j)?;
        let z = optical(&row, ch, t.z, j)?;
        let back = t
            .back
            .map(|i| optical(&row, ch, i, j))
            .transpose()?
            .unwrap_or(z);
        if !(0. ..=1.).contains(&a) || z < 0. || back < 0. {
            return err("invalid reviewed deep light-group scalar opacity or physical depth");
        }
        stats.samples += 1;
        stats.volumes += usize::from(back > z);
        stats.zero_alpha_samples += usize::from(a == 0.);
        let mut sample_changed = false;
        for c in 0..3 {
            let beauty = t.beauty[c];
            let p = optical(&row, ch, beauty, j)?;
            let mut sum = Expansion::new(p * ROUND_SCALE);
            let mut delta = false;
            for group in &t.groups {
                let slot = group.rgb[c];
                let v = optical(&row, ch, slot, j)?;
                let g = group.gain[c];
                if g == 1. {
                    continue;
                } // exact original native word incl signed zero
                  // Work in the scaled domain to preserve the exact product
                  // tail even for a minimum subnormal f64 gain. The native
                  // group and beauty each round independently, exactly once.
                let scaled = v * ROUND_SCALE;
                let product = if g == 0. { 0. } else { g * scaled };
                let low = if g == 0. {
                    0.
                } else {
                    g.mul_add(scaled, -product)
                };
                let rounded = if g == 0. {
                    0.
                } else if v == 0. {
                    v as f32
                }
                // positive gain preserves signed zero
                else {
                    let mut group_sum = Expansion::new(product);
                    group_sum.add(low, work)?;
                    group_sum.f32(work)?
                };
                if put(&mut row, slot, j, rounded) {
                    stats.group_words += 1;
                    sample_changed = true;
                }
                // Separate -v and g*v rather than calculating (g-1)*v:
                // even a tiny reviewed gain may leave a meaningful residual.
                if product != scaled || low != 0. {
                    delta = true;
                    sum.add(-scaled, work)?;
                    sum.add(product, work)?;
                    sum.add(low, work)?;
                }
            }
            if delta && put(&mut row, beauty, j, sum.f32(work)?) {
                stats.beauty_words += 1;
                sample_changed = true;
            }
        }
        stats.changed_samples += usize::from(sample_changed);
    }
    Ok(row)
}
fn encoded_bound(layout: &Layout, bytes: u64, tile: Option<[usize; 2]>) -> Res<u64> {
    let storage = match tile {
        Some([x, y]) => Storage::tile(layout.w, layout.h, x, y)?,
        None => Storage::Scan { lines: 1 },
    };
    let chunks = storage.chunks(layout.h) as u64;
    let count_pixels = match storage {
        Storage::Tile { tw, th, .. } => chunks
            .checked_mul(tw as u64)
            .and_then(|n| n.checked_mul(th as u64))
            .ok_or("deep light-group output tile count overflow")?,
        _ => layout.w as u64 * layout.h as u64,
    };
    bytes
        .checked_add(count_pixels * 4)
        .and_then(|n| n.checked_add(chunks * 48 + HEADER_MAX as u64 + 16))
        .filter(|&n| n <= MAX_BYTES)
        .ok_or_else(|| "reweighted encoded output raw-fallback bound exceeds 4 GiB".into())
}
pub(super) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("deep light groups: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let mut r: Request = serde_json::from_value(a.clone())?;
    if r.association != "scalar_associated_scene_linear"
        || r.additive_group_contract != "reviewed_disjoint_additive_contributions_in_beauty"
        || !(1..=8).contains(&r.groups.len())
        || r.groups.iter().any(|g| {
            g.gain
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=64.).contains(v))
        })
        || [&r.source_path, &r.path]
            .iter()
            .any(|p| !p.is_absolute() || !path_ok(p) || p.to_str().is_none_or(|s| s.len() > 4096))
        || !hash_ok(&r.sha256)
    {
        return err("deep light groups require reviewed absolute .exr/SHA256, scalar associated disjoint additive declaration, and 1..8 groups with RGB gains in [0,64]");
    }
    r.groups.sort_by(|a, b| a.channels.r.cmp(&b.channels.r));
    let canonical = canonical_regular(&r.source_path)?;
    let plate = Plate {
        source_path: canonical.clone(),
        sha256: r.sha256.clone(),
    };
    let limits = crate::resource_limits::current();
    let fixed = 12u64 << 20;
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(fixed)
        .filter(|n| *n > 0)
        .ok_or("insufficient deep light-group memory")?;
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let chunk_bytes = (available / 4).min(128 << 20) as usize;
    let total = limits.max_samples.min(256_000_000) as usize;
    let dst = r.path.to_str().ok_or("invalid reviewed deep output path")?;
    crate::render::staged_output::publish_new(dst, |stage| {
        let process=||->Res<Value> {
            let scratch=Path::new(stage).parent().ok_or("missing private deep light-group stage")?.join("reviewed-input");
            std::fs::create_dir(&scratch)?;
            let mut source_budget=MAX_BYTES;
            let snapshot=Snapshot::copy(&plate,scratch.join("original.exr"),&mut source_budget)?;
            let mut admission=limits;
            admission.memory_bytes=available;
            let restore=crate::resource_limits::install(admission);
            let source=Reader::open_impl(&snapshot.path,r.source_part_index,false,None,limits.max_pixels,total,cap,band,chunk_bytes,true)?;
            drop(restore);
            let declared=source.declared_samples();
            let raw=source.declared_bytes();
            if declared>total as u64 || raw>MAX_BYTES || declared.checked_mul(6+r.groups.len() as u64*9).is_none_or(|v|v>MAX_WORK) {
                return err("reviewed deep light-group source decoded sample/byte/work limit exceeded");
            }
            let mut reader=RawReader::new(source,None)?;
            let t=routes(&reader,&r)?;
            let retained=reader.source.retained_chunks_bytes() as u64;
            // Preserve exact idManifest if present; all native ID channels
            // remain. Its bounded parser must fit beside the retained index.
            if reader.attrs.contains_key(b"idManifest".as_slice()) && retained+manifest_copy::Policy::Preserve.reserve_bytes()>available {
                return err("reviewed deep light-group manifest/index exceeds memory budget");
            }
            let (attrs,id_manifest)=registered_metadata(&reader,&r)?;
            let layout=reader.source.lay.clone();
            let max_encoded=encoded_bound(&layout,raw,r.tile_size)?;
            let mut writer=RawWriter::create(stage,&layout,&reader.output_channels,attrs,r.tile_size,band,chunk_bytes,r.compression)?;
            let mut stats=Stats::default();let mut work=MAX_WORK;
            for y in 0..layout.h {
                crate::guard::check();
                let reader_plan=reader.plan(y);
                let plan=retained.checked_add(reader_plan).and_then(|n|n.checked_add(writer.retained())).ok_or("reviewed deep light-group memory overflow")?;
                if plan>available { return err("reviewed deep light-group reader/output strip memory exceeds budget"); }
                crate::resource_limits::reserve(usize::try_from(fixed+plan)?)?;
                let row=reader.row(y)?;
                let row=edit_row(row,&reader.output_channels,&t,&mut stats,&mut work)?;
                // RawWriter separately admits its compressed block scratch.
                // Lower its allowance by the source strip/index it does not
                // own; this keeps simultaneous read/write storage bounded.
                let mut writer_limits=limits;
                writer_limits.memory_bytes=available.checked_sub(retained+reader_plan).filter(|n|*n>0).ok_or("insufficient deep light-group writer headroom")?;
                let restore=crate::resource_limits::install(writer_limits);
                writer.row(row)?;
                drop(restore);
            }
            if stats.samples as u64!=declared || reader.source.samples!=stats.samples { return err("deep light-group processing did not preserve every original sample"); }
            reader.source.unchanged()?;
            writer.finish()?;
            let (out_meta, output_sha)=digest_file(Path::new(stage),None)?;
            if out_meta.len()>max_encoded { return err("reweighted output exceeded admitted encoded bound"); }
            // Recheck exact consumed private snapshot AND original name/bytes
            // after all output writes, immediately before atomic publication.
            snapshot.verify(&plate)?;
            if canonical_regular(&r.source_path)?!=canonical { return err("reviewed original path changed before deep light-group publication"); }
            Ok(json!({"path":dst,"sha256":output_sha,"bytes":out_meta.len(),"source_sha256":r.sha256,
                "source_part_index":reader.source.part_index,"source_part_name":reader.source.part_name,"compression":r.compression.label(),"tile_size":r.tile_size,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},
                "source_samples":declared,"output_deep_samples":stats.samples,"point_samples":stats.samples-stats.volumes,"volume_samples":stats.volumes,"zero_alpha_samples":stats.zero_alpha_samples,
                "changed_samples":stats.changed_samples,"changed_beauty_words":stats.beauty_words,"changed_group_words":stats.group_words,"source_channel_count":reader.output_channels.len(),
                "data_window":layout.data,"display_window":layout.display,"beauty":r.beauty,"groups":r.groups,"id_manifest":id_manifest,
                "sample_order_preserved":true,"all_original_channel_types_preserved":true,"native_opacity_depth_ID_and_unedited_bits_preserved":true,
                "registered_metadata_preserved":true,"aces_container_compliance_not_reasserted":reader.source.aces_container.is_some(),"copied_custom_metadata":r.metadata_keys,
                "reviewed_snapshot_and_final_source_sha_verified":true,"derived_unselected_aovs_recomputed":false,"geometry_relighting":false,"color_transform_applied":false,
                "charged_work_units":MAX_WORK-work,"model":MODEL}))
        };
        process().map_err(|e|e.to_string())
    }).map_err(Into::into)
}
