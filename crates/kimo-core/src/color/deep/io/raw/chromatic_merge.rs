//! Native registered component-associated deep sample union. Preserve exact
//! optical/depth words, not a scalarized tidy image. Refuse occupied depth
//! interval intersections: splitting/merging colored volumes would require an
//! additional explicit physical model. Coincident points are simultaneous
//! samples, not a request-order front-over operation.
use super::super::super::{transform, PER_PIXEL};
use super::chromatic::{Optical, OUTPUT, PROFILE, TAG};
use super::chromatic_over::{
    canonical_regular, digest_file, hash_ok, open_regular, path_ok, regular_handle_metadata,
    regular_path_metadata, same_stamp, ALPHA_TAG, ALPHA_VALUE,
};
use super::*;
use crate::deps::Sha256;
use std::cmp::Ordering as Cmp;

pub(super) const MAX_INPUTS: usize = 8;
const MAX_SOURCE_BYTES: u64 = 4 << 30;
const MAX_WORK: u64 = 512_000_000;
const MAX_CHUNK_VALIDATIONS: usize = 262_144;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plate {
    pub(super) source_path: PathBuf,
    pub(super) sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    plates: Vec<Plate>,
    path: PathBuf,
    association: String,
    coincident_points: String,
    #[serde(default)]
    compression: OutputCompression,
}

pub(super) struct Snapshot {
    pub(super) path: PathBuf,
    pub(super) stamp: Metadata,
}
impl Snapshot {
    pub(super) fn copy(plate: &Plate, path: PathBuf, remaining: &mut u64) -> Res<Self> {
        Self::copy_checked(plate, path, remaining, |_| Ok(()))
    }
    // Opt-in identity guard for a caller with a retained physical pin.
    // The original File checked here is exactly the handle subsequently
    // copied and hashed. All existing unchecked callers keep their
    // original behavior.
    pub(super) fn copy_checked(
        plate: &Plate, path: PathBuf, remaining: &mut u64,
        check_handle: impl FnOnce(&File) -> Res<()>,
    ) -> Res<Self> {
        let mut original = open_regular(&plate.source_path)?;
        check_handle(&original)?;
        let stamp = regular_handle_metadata(&original)?;
        *remaining = remaining
            .checked_sub(stamp.len())
            .ok_or("aggregate reviewed deep source exceeds 4 GiB")?;
        if stamp.len() < 8 {
            return err("reviewed deep source is too short");
        }
        // Random-access deep readers decode a private immutable-by-construction
        // snapshot, rather than hashing the original and later reopening it.
        // Every byte copied is hashed; the original is reverified before
        // publication. No whole-file RAM allocation or cache.
        let mut tmp = File::create_new(&path)?;
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut left = stamp.len();
        while left > 0 {
            crate::guard::check();
            let n = original.read(&mut buf[..left.min(1 << 20) as usize])?;
            if n == 0 {
                return err("reviewed deep source truncated during snapshot");
            }
            hash.update(&buf[..n]);
            tmp.write_all(&buf[..n])?;
            left -= n as u64;
        }
        if original.read(&mut [0u8; 1])? != 0
            || !same_stamp(&stamp, &regular_handle_metadata(&original)?)
            || !same_stamp(&stamp, &regular_path_metadata(&plate.source_path)?)
            || hash.finish_hex() != plate.sha256
        {
            return err("reviewed deep source bytes disagree with SHA256");
        }
        tmp.flush()?;
        Ok(Self { path, stamp })
    }
    pub(super) fn verify(&self, p: &Plate) -> Res<()> {
        let (_, snap_sha) = digest_file(&self.path, Some(self.stamp.len()))?;
        let (now, sha) = digest_file(&p.source_path, Some(self.stamp.len()))?;
        if snap_sha != p.sha256 || sha != p.sha256 || !same_stamp(&self.stamp, &now) {
            return err("reviewed deep source/snapshot changed before publication");
        }
        Ok(())
    }
}
fn valid_profile(r: &RawReader) -> Res<()> {
    let names = &r.output_channels;
    if !matches!(names.len(), 8 | 9)
        || names
            .iter()
            .map(|c| c.name.as_slice())
            .ne(OUTPUT.iter().map(|n| n.as_bytes()).chain(
                [b"Z".as_slice()]
                    .into_iter()
                    .chain((names.len() == 9).then_some(b"ZBack".as_slice())),
            ))
        || names.iter().any(|c| !matches!(c.kind, 1 | 2))
    {
        return err(
            "reviewed chromatic deep plates require exactly native HALF/FLOAT A/AB/AG/AR/B/G/R/Z[,ZBack]",
        );
    }
    for (key, value) in [(TAG, PROFILE), (ALPHA_TAG, ALPHA_VALUE)] {
        if r.attrs
            .get(key)
            .is_some_and(|(t, v)| t != b"string" || v != value)
        {
            return err("conflicting component-associated deep profile");
        }
    }
    let layout = &r.source.lay;
    if !matches!(
        layout
            .meta
            .get(b"colorInteropID".as_slice())
            .map(|(_, v)| v.as_slice()),
        Some(
            b"lin_rec709_scene"
                | b"lin_rec2020_scene"
                | b"lin_p3d65_scene"
                | b"lin_ap1_scene"
                | b"lin_ap0_scene"
        )
    ) {
        return err(
            "reviewed chromatic deep plates require explicit supported scene-linear Color Interop ID",
        );
    }
    transform::verify_contribution_linear(layout, r.source.aces_container)?;
    // Exact matching invalid registration/color markers are still invalid;
    // the common layout validator has already checked types, lengths and
    // finiteness, not all of these field-specific physical constraints.
    let screen = fixed(&r.attrs, b"screenWindowWidth", b"float", 4)?;
    if f32::from_le_bytes(screen.try_into()?) <= 0. {
        return err("reviewed chromatic deep screenWindowWidth must be positive");
    }
    if let Some((_, neutral)) = layout.meta.get(b"adoptedNeutral".as_slice()) {
        let x = f64::from(f32::from_le_bytes(neutral[..4].try_into()?));
        let y = f64::from(f32::from_le_bytes(neutral[4..].try_into()?));
        if x <= 0. || y <= 0. || x + y >= 1. {
            return err("reviewed chromatic deep adoptedNeutral is not a physical xy chromaticity");
        }
    }
    // Preserve exactly registered metadata. Do not silently discard color,
    // deep state, IDManifest or unknown semantic fields. A part's storage-only
    // name/chunk table/compression may differ, because output is a new part.
    for key in r.attrs.keys() {
        if !layout.meta.contains_key(key)
            && ![
                b"channels".as_slice(),
                b"dataWindow",
                b"displayWindow",
                b"compression",
                b"lineOrder",
                b"type",
                b"chunkCount",
                b"version",
                b"name",
                b"tiles",
                TAG,
                ALPHA_TAG,
            ]
            .contains(&key.as_slice())
        {
            return err("reviewed chromatic deep source has unsupported extra header metadata");
        }
    }
    Ok(())
}
fn same_channels(a: &[Channel], b: &[Channel]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.name == b.name && a.kind == b.kind && a.size == b.size && a.p_linear == b.p_linear
        })
}
/// Shared strict admission for a reviewed stack of original component-alpha
/// deep plates. Optical commands may use different depth policies, but never
/// different source-integrity, channel or registration semantics.
pub(super) fn validate_plates(plates: &[Plate]) -> Res<()> {
    let mut paths = BTreeSet::new();
    for p in plates {
        if !path_ok(&p.source_path)
            || !hash_ok(&p.sha256)
            || !paths.insert(canonical_regular(&p.source_path)?)
        {
            return err("reviewed chromatic deep plates require distinct .exr sources with lowercase SHA256");
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    pub(super) fixed: u64,
    pub(super) available: u64,
    pub(super) cap: usize,
    pub(super) band: usize,
    pub(super) bytes: usize,
    total_limit: usize,
    max_pixels: u64,
}
impl Bounds {
    pub(super) fn new(count: usize) -> Res<Self> {
        let limits = crate::resource_limits::current();
        let fixed = (10u64 << 20) + count as u64 * (2 << 20);
        let available = limits
            .memory_bytes
            .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
            .checked_sub(fixed)
            .filter(|v| *v > 0)
            .ok_or("insufficient memory for reviewed chromatic deep plates")?;
        crate::resource_limits::reserve(fixed as usize)?;
        Ok(Self {
            fixed,
            available,
            cap: (available / 256).min(524_288) as usize,
            band: (available / 192).min(4_194_304) as usize,
            bytes: (available / 4).min(128 << 20) as usize,
            total_limit: limits.max_samples.min(256_000_000) as usize,
            max_pixels: limits.max_pixels,
        })
    }
}

pub(super) struct ReviewedInputs {
    pub(super) readers: Vec<RawReader>,
    pub(super) total_samples: u64,
    pub(super) retained: u64,
    snapshots: Vec<Snapshot>,
}
impl ReviewedInputs {
    pub(super) fn open(stage: &str, plates: &[Plate], b: &Bounds) -> Res<Self> {
        let inputs_dir = Path::new(stage)
            .parent()
            .ok_or("missing reviewed deep staging directory")?
            .join("inputs");
        std::fs::create_dir(&inputs_dir)?;
        let mut readers = Vec::<RawReader>::with_capacity(plates.len());
        let mut snapshots = Vec::with_capacity(plates.len());
        let mut budget = MAX_SOURCE_BYTES;
        let mut total_samples = 0u64;
        let mut total_bytes = 0u64;
        let mut chunks = 0usize;
        let mut retained = 0u64;
        for (i, p) in plates.iter().enumerate() {
            crate::guard::check();
            let snapshot =
                Snapshot::copy(p, inputs_dir.join(format!("plate-{i}.exr")), &mut budget)?;
            // This profile deliberately binds a complete single-part optical
            // source; ambiguous multipart and extra metadata are unsupported.
            // The selected source's transient index/validation memory must
            // fit beside earlier retained indexes and fixed stack overhead.
            // A per-source reserve against the entire session is insufficient
            // when several large tables are already resident.
            let mut admission = crate::resource_limits::current();
            admission.memory_bytes = b
                .available
                .checked_sub(retained)
                .filter(|v| *v > 0)
                .ok_or("insufficient aggregate reviewed deep index memory")?;
            let restore = crate::resource_limits::install(admission);
            let source = Reader::open_impl(
                &snapshot.path,
                None,
                false,
                None,
                b.max_pixels,
                b.total_limit,
                b.cap,
                b.band,
                b.bytes,
                true,
            )?;
            drop(restore);
            total_samples = total_samples
                .checked_add(source.declared_samples())
                .ok_or("aggregate sample overflow")?;
            total_bytes = total_bytes
                .checked_add(source.declared_bytes())
                .ok_or("aggregate byte overflow")?;
            chunks = chunks
                .checked_add(source.chunk_count())
                .ok_or("aggregate chunk overflow")?;
            retained = retained
                .checked_add(source.retained_chunks_bytes() as u64)
                .ok_or("aggregate memory overflow")?;
            if total_samples > b.total_limit as u64
                || total_bytes > MAX_SOURCE_BYTES
                || chunks > MAX_CHUNK_VALIDATIONS
                || retained > b.available
            {
                return err(
                    "reviewed chromatic deep aggregate sample/byte/chunk or memory limit exceeded",
                );
            }
            let reader = RawReader::new(source, None)?;
            valid_profile(&reader)?;
            if let Some(first) = readers.first() {
                if reader.source.lay != first.source.lay
                    || !same_channels(&reader.output_channels, &first.output_channels)
                {
                    return err("reviewed chromatic deep registered window, metadata or native channel declaration differs");
                }
            }
            readers.push(reader);
            snapshots.push(snapshot);
        }
        Ok(Self {
            readers,
            total_samples,
            retained,
            snapshots,
        })
    }
    pub(super) fn finish(self, plates: &[Plate]) -> Res<()> {
        // Do not publish even a valid-looking output unless every selected
        // original record was decoded and the snapshots/originals still hash
        // to the exact reviewed content.
        for reader in &self.readers {
            if reader.source.samples as u64 != reader.source.declared_samples() {
                return err(
                    "reviewed chromatic deep operation did not consume every original sample",
                );
            }
            reader.source.unchanged()?;
        }
        drop(self.readers);
        for (snap, plate) in self.snapshots.iter().zip(plates) {
            snap.verify(plate)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Ref {
    z: f32,
    back: f32,
    input: usize,
    index: usize,
}
impl Ref {
    fn depth_cmp(&self, b: &Self) -> Cmp {
        // Finite depths are validated. Physical +0/-0 are the same location,
        // but their original representations survive the raw copy.
        self.z
            .partial_cmp(&b.z)
            .unwrap()
            .then_with(|| self.back.partial_cmp(&b.back).unwrap())
            .then(self.input.cmp(&b.input))
            .then(self.index.cmp(&b.index))
    }
}
#[derive(Default)]
struct Stats {
    coincident_points: u64,
    point_samples: u64,
    volume_samples: u64,
}
fn combine(
    rows: &[RawRow],
    channels: &[Channel],
    width: usize,
    row_samples: usize,
    work: &mut u64,
    stats: &mut Stats,
) -> Res<RawRow> {
    let mut out = RawRow {
        ends: Vec::with_capacity(width),
        planes: channels
            .iter()
            .map(|c| Vec::with_capacity(row_samples * c.size))
            .collect(),
    };
    let mut refs = Vec::new();
    for x in 0..width {
        if x % 256 == 0 {
            crate::guard::check();
        }
        refs.clear();
        let n: usize = rows
            .iter()
            .map(|r| {
                let (lo, hi) = r.from_to(x, 1);
                hi - lo
            })
            .sum();
        if n > PER_PIXEL {
            return err("merged chromatic deep pixel exceeds 4096 samples");
        }
        let log = if n > 1 {
            usize::BITS - (n - 1).leading_zeros()
        } else {
            0
        };
        let cost = rows.len() as u64 + n as u64 * (channels.len() as u64 + u64::from(log) + 2);
        *work = work
            .checked_sub(cost)
            .ok_or("chromatic deep merge combined work limit exceeded")?;
        for (input, row) in rows.iter().enumerate() {
            let (lo, hi) = row.from_to(x, 1);
            for i in lo..hi {
                // Check every selected native optical/depth value, including
                // hidden samples and zero-opacity signed emission.
                for ch in 0..7 {
                    let v = Optical::value(channels, row, ch, i)?;
                    if ch < 4 && !(0. ..=1.).contains(&v) {
                        return err("deep component/general opacity outside [0,1]");
                    }
                }
                let z = Optical::value(channels, row, 7, i)?;
                let back = if channels.len() == 9 {
                    Optical::value(channels, row, 8, i)?
                } else {
                    z
                };
                if z < 0. || back < z {
                    return err("deep chromatic requires nonnegative front depth and ZBack >= Z");
                }
                refs.push(Ref {
                    z,
                    back,
                    input,
                    index: i,
                });
            }
        }
        refs.sort_unstable_by(Ref::depth_cmp);
        let mut volume_end = None::<f32>;
        let mut previous_point = None::<f32>;
        for r in &refs {
            if volume_end.is_some_and(|e| r.z < e) {
                return err("ambiguous chromatic deep overlap: nonzero intervals may only touch; points cannot be inside volumes");
            }
            if r.z == r.back {
                stats.point_samples += 1;
                if previous_point == Some(r.z) {
                    stats.coincident_points += 1;
                }
                previous_point = Some(r.z);
            } else {
                stats.volume_samples += 1;
                volume_end = Some(r.back);
            }
            let row = &rows[r.input];
            for (ch, c) in channels.iter().enumerate() {
                let at = r.index * c.size;
                out.planes[ch].extend_from_slice(&row.planes[ch][at..at + c.size]);
            }
        }
        out.ends
            .push(out.ends.last().copied().unwrap_or(0usize) + n);
    }
    if out.n() != row_samples {
        return err("merged chromatic deep row did not preserve declared sample count");
    }
    Ok(out)
}
pub(super) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("chromatic deep merge: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    let count = r.plates.len();
    if !(2..=MAX_INPUTS).contains(&count)
        || r.association != "component_associated_scene_linear"
        || r.coincident_points != "preserve_simultaneous_samples"
        || !path_ok(&r.path)
    {
        return err("chromatic deep merge requires 2..8 reviewed .exr plates, explicit component association, simultaneous-point policy and new .exr destination");
    }
    validate_plates(&r.plates)?;
    let bounds = Bounds::new(count)?;
    let dst = r.path.to_str().ok_or("invalid deep destination path")?;
    crate::render::staged_output::publish_new(dst, |stage| {
        let process = || -> Res<Value> {
            let mut reviewed = ReviewedInputs::open(stage, &r.plates, &bounds)?;
            let readers = &mut reviewed.readers;
            let total_samples = reviewed.total_samples;
            let retained = reviewed.retained;
            let Bounds { fixed, available, cap, band, bytes, .. } = bounds;
            let layout = readers[0].source.lay.clone();
            let channels = readers[0].output_channels.clone();
            let stride: usize = channels.iter().map(|c| c.size).sum();
            let mut attrs = layout.meta.clone();
            attrs.insert(TAG.to_vec(), (b"string".to_vec(), PROFILE.to_vec()));
            attrs.insert(ALPHA_TAG.to_vec(), (b"string".to_vec(), ALPHA_VALUE.to_vec()));
            let mut writer = RawWriter::create(stage,&layout,&channels,attrs,None,band,bytes,r.compression)?;
            let mut emitted=0usize;
            let mut work = MAX_WORK;
            let mut stats = Stats::default();
            for y in 0..layout.h {
                crate::guard::check();
                let plan = readers.iter().try_fold(retained + writer.retained(), |n,reader| {
                    n.checked_add(reader.plan(y)).ok_or("aggregate deep merge memory overflow")
                })?;
                if plan > available {
                    return err("aggregate chromatic deep merge strip memory exceeds budget");
                }
                crate::resource_limits::reserve(usize::try_from(fixed+plan)?)?;
                let rows: Vec<_> = readers.iter_mut().map(|reader| reader.row(y)).collect::<Res<_>>()?;
                let row_samples: usize = rows.iter().map(RawRow::n).sum();
                if row_samples>cap || row_samples.saturating_mul(stride)>bytes {
                    return err("merged native deep row exceeds sample/byte limit");
                }
                let scratch = (1u64 << 20) + layout.w as u64 * 16 + row_samples as u64 * stride as u64 * 3 + PER_PIXEL as u64 * 64;
                if plan.checked_add(scratch).is_none_or(|n| n>available) {
                    return err("aggregate chromatic deep merge output scratch exceeds memory budget");
                }
                crate::resource_limits::reserve(usize::try_from(fixed+plan+scratch)?)?;
                let row=combine(&rows,&channels,layout.w,row_samples,&mut work,&mut stats)?;
                emitted=emitted.checked_add(row.n()).ok_or("merged output sample overflow")?;
                writer.row(row)?;
            }
            if emitted as u64 != total_samples {
                return err("chromatic deep merge did not preserve aggregate sample count");
            }
            writer.finish()?;
            let (_, output_sha) = digest_file(Path::new(stage), None)?;
            reviewed.finish(&r.plates)?;
            // All snapshots live within the output transaction's private
            // stage and are removed by its guard on success/error/cancel.
            Ok(json!({
                "path":dst,"sha256":output_sha,"format":"deepscanline","compression":r.compression.label(),
                "inputs":count,"input_samples":total_samples,"output_deep_samples":emitted,
                "point_samples":stats.point_samples,"volume_samples":stats.volume_samples,
                "coincident_point_samples_beyond_first":stats.coincident_points,
                "native_optical_and_depth_bits_preserved":true,"registered_metadata_preserved":true,
                "reviewed_snapshot_and_final_source_sha_verified":true,
                "data_window":layout.data,"display_window":layout.display,
                "depth_order":"ascending_Z_point_before_starting_volume_coincident_points_stable_input_then_original_index",
                "overlap_policy":"refuse_intersecting_nonzero_intervals_or_interior_points",
                "standard_scalar_rgba_over_compatible":false,
            }))
        };
        process().map_err(|e| e.to_string())
    }).map_err(Into::into)
}
