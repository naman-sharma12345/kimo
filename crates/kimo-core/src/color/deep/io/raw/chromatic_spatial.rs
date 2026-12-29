//! Original correlated renderer micro-ray masks, not pixel-average alpha.
//! Evaluate actual simultaneous optical records on each fixed spatial ray;
//! the native result is an exact equal average of unrounded optical terms.
use super::super::super::chromatic_finish::opaque_header;
use super::super::super::chromatic_over::open_regular;
use super::*;

const MODEL: &str = "reviewed_native_chromatic_deep_correlated_micro_ray_v1";
const SCHEMA: &str = "kimo.verified-chromatic-deep-spatial-coverage.1";
const GRID_MODEL: &str = "renderer_4x4_equal_texel_center_row_major_v1";
const CONTRACT: &str = "reviewed_unaveraged_constant_optics_on_native_mask_lanes";
const BACK_CONTRACT: &str = "reviewed_actual_4x_center_grid_opaque_rgb";
const BEAUTY_ROLE: &str = "original_unaveraged_micro_ray_beauty";
const HOLDOUT_ROLE: &str = "original_unaveraged_micro_ray_absorption_only_holdout";
const BACK_ROLE: &str = "registered_4x_opaque_backing";
const GRID_TAG: &[u8] = b"kimoDeepSpatialGridId";
const MODEL_TAG: &[u8] = b"kimoDeepSpatialGridModel";
const CONTRACT_TAG: &[u8] = b"kimoDeepSpatialContract";
const ROLE_TAG: &[u8] = b"kimoDeepSpatialRole";
const OUTPUT_TAG: &[u8] = b"kimoDeepSpatialProfile";
const MASK: &[u8] = b"coverage.mask";
const LANES: usize = 16;
const MAX_PLATES: usize = 4;

struct Config {
    shot: Shot,
    grids: Vec<String>,
}
fn config(a: &Value) -> Res<Config> {
    let mut v = a.clone();
    let o = v
        .as_object_mut()
        .ok_or("expected reviewed native correlated micro-ray request")?;
    let gm: String = serde_json::from_value(
        o.remove("spatial_grid_model")
            .ok_or("missing exact reviewed native spatial grid model")?,
    )?;
    let contract: String = serde_json::from_value(
        o.remove("coverage_contract")
            .ok_or("missing reviewed original per-active-lane unaveraged optical contract")?,
    )?;
    if gm != GRID_MODEL || contract != CONTRACT {
        return err("reviewed spatial coverage requires original unaveraged optics on exact equal 4x4 renderer micro-ray mask lanes");
    }
    let mut grids = Vec::new();
    for f in o
        .get_mut("frames")
        .and_then(Value::as_array_mut)
        .filter(|a| (1..=MAX_FRAMES).contains(&a.len()))
        .ok_or("missing bounded reviewed spatial frame rows")?
    {
        let g: String = serde_json::from_value(
            f.as_object_mut()
                .ok_or("invalid reviewed spatial frame row")?
                .remove("camera_sample_grid_id")
                .ok_or("missing per-frame actual reviewed camera sample grid SHA256")?,
        )?;
        if !hash_ok(&g) {
            return err("invalid per-frame reviewed spatial camera grid SHA256");
        }
        grids.push(g);
    }
    let mut shot: Shot = serde_json::from_value(v)?;
    shot.admit(None)?;
    if shot.width > 1024 || shot.height > 1024 || shot.plates.len() > MAX_PLATES {
        return err("reviewed native spatial coverage admits at most 1024x1024 base raster, 2..4 original plates, and actual 4x backing");
    }
    let finishing = shot.frames[0].opaque_background.is_some();
    let pixels = u64::from(shot.width) * u64::from(shot.height) * shot.frames.len() as u64;
    let visits = pixels
        .checked_mul((LANES * (shot.plates.len() + usize::from(finishing))) as u64)
        .ok_or("reviewed spatial aggregate micro-ray visits overflow")?;
    if visits > MAX_PIXELS.min(crate::resource_limits::current().max_samples) {
        return err(
            "reviewed native spatial coverage aggregate original micro-ray raster visit limit",
        );
    }
    let mut paths = BTreeSet::new();
    let mut backing = BTreeSet::new();
    for f in &shot.frames {
        for s in &f.sources {
            if backing.contains(&s.source_path) {
                return err("reviewed spatial backing path reused as original deep plate");
            }
            paths.insert(&s.source_path);
        }
        if let Some(b) = &f.opaque_background {
            if paths.contains(&b.path) || !backing.insert(&b.path) {
                return err(
                    "reviewed spatial original highres backing path reused across roles or frames",
                );
            }
        }
    }
    Ok(Config { shot, grids })
}
fn tagged(a: &Attrs, k: &[u8], v: &str) -> bool {
    a.get(k)
        .is_some_and(|(t, b)| t == b"string" && b == v.as_bytes())
}
fn source_header(r: &mut RawReader, view: &Request, frame: i64, grid: &str, role: Role) -> Res<()> {
    if !r.source.explicit_chromaticities
        || [
            b"kimoDeepChromatic".as_slice(),
            b"kimoAlphaMode",
            b"kimoPlateFrame",
            b"kimoPlateRateNum",
            b"kimoPlateRateDen",
            b"framesPerSecond",
        ]
        .iter()
        .any(|k| !r.attrs.contains_key(*k))
    {
        return err("reviewed spatial original requires physically declared native component optical/color/frame/clock metadata");
    }
    if r.attrs.contains_key(b"multiView".as_slice())
        || r.attrs
            .get(b"deepImageState".as_slice())
            .is_some_and(|(t, v)| t != b"deepImageState" || v.len() != 1 || v[0] > 3)
    {
        return err("reviewed spatial original has unsupported view/deep state");
    }
    let tags = [
        (GRID_TAG, grid),
        (MODEL_TAG, GRID_MODEL),
        (CONTRACT_TAG, CONTRACT),
        (
            ROLE_TAG,
            if role == Role::Beauty {
                BEAUTY_ROLE
            } else {
                HOLDOUT_ROLE
            },
        ),
    ];
    if tags.iter().any(|(k, v)| !tagged(&r.attrs, k, v)) {
        return err("reviewed spatial original grid identity/model, per-lane unaveraged contract or beauty/holdout role mismatch");
    }
    let mut removed = Attrs::new();
    for (k, _) in tags {
        removed.insert(
            k.to_vec(),
            r.attrs
                .remove(k)
                .ok_or("missing original micro-ray source tag")?,
        );
    }
    let result = attrs(r, view, frame, true);
    r.attrs.extend(removed);
    result?;
    Ok(())
}
// Canonical spelling alone cannot identify a physical original: two
// different canonical names may be hardlinks to one actual file. Keep all
// actual safe regular handles alive until publication so native file IDs
// cannot be recycled. Same canonical named multipart remains one reviewed
// file; FrameSnapshots enforces disjoint actual part names/indices/roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PhysicalId {
    volume: u64,
    file: [u8; 16],
}
#[cfg(unix)]
fn physical_id(file: &File) -> Res<PhysicalId> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    if !m.is_file() || m.ino() == 0 {
        return err(
            "reviewed spatial physical original requires a valid native device/inode file identity",
        );
    }
    let mut id = [0; 16];
    id[..8].copy_from_slice(&m.ino().to_le_bytes());
    Ok(PhysicalId {
        volume: m.dev(),
        file: id,
    })
}
#[cfg(windows)]
fn physical_id(file: &File) -> Res<PhysicalId> {
    use std::{ffi::c_void, mem::MaybeUninit, os::windows::io::AsRawHandle};
    // Win32 FILE_ID_INFO: ULONGLONG volume serial, FILE_ID_128 bytes.
    // Legacy BY_HANDLE_FILE_INFORMATION's 64-bit index is not guaranteed
    // unique on ReFS. Never fall back to it (or to timestamps/content).
    #[repr(C)]
    struct FileIdInfo {
        volume: u64,
        id: [u8; 16],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            h: *mut c_void,
            class: i32,
            target: *mut c_void,
            size: u32,
        ) -> i32;
    }
    let mut native = MaybeUninit::<FileIdInfo>::uninit();
    // SAFETY: File owns the actual opened regular handle, storage is the
    // exact FILE_ID_INFO C layout, and success initializes the buffer.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            18, // FileIdInfo
            native.as_mut_ptr().cast(),
            std::mem::size_of::<FileIdInfo>() as u32,
        )
    } == 0
    {
        return err("reviewed spatial physical original requires native Windows 128-bit FILE_ID_INFO support");
    }
    let native = unsafe { native.assume_init() };
    if native.id == [0; 16] {
        return err("reviewed spatial physical original native Windows file ID unavailable");
    }
    Ok(PhysicalId {
        volume: native.volume,
        file: native.id,
    })
}
#[cfg(not(any(unix, windows)))]
fn physical_id(_: &File) -> Res<PhysicalId> {
    err("reviewed spatial physical original requires supported native Unix/Windows file identity")
}
struct PhysicalPin {
    requested: PathBuf,
    canonical: PathBuf,
    id: PhysicalId,
    _handle: File,
}
#[derive(Default)]
pub(super) struct PhysicalOriginals {
    originals: Vec<PhysicalPin>,
}
impl PhysicalOriginals {
    fn handle(path: &Path) -> Res<(PathBuf, PhysicalId, File)> {
        let canonical = canonical_regular(path)?;
        let h = open_regular(path)?;
        let id = physical_id(&h)?;
        let c = open_regular(&canonical)?;
        if id != physical_id(&c)?
            || canonical_regular(path)? != canonical
            || id != physical_id(&open_regular(path)?)?
        {
            return err(
                "reviewed spatial physical original changed during safe handle identity admission",
            );
        }
        Ok((canonical, id, h))
    }
    pub(super) fn admit(&mut self, path: &Path) -> Res<()> {
        let (canonical, id, handle) = Self::handle(path)?;
        for old in &self.originals {
            if old.canonical == canonical {
                if old.requested != path || old.id != id {
                    return err(
                        "reviewed spatial canonical original alias or physical identity changed",
                    );
                }
                return Ok(());
            }
            if old.id == id {
                return err("reviewed spatial same physical original file reused via distinct canonical hardlink paths");
            }
        }
        if self.originals.len() >= MAX_FRAMES * (MAX_PLATES + 1) {
            return err("reviewed spatial original physical identity handle limit");
        }
        self.originals.push(PhysicalPin {
            requested: path.to_owned(),
            canonical,
            id,
            _handle: handle,
        });
        Ok(())
    }
    pub(super) fn verify(&self, path: &Path) -> Res<()> {
        let old = self
            .originals
            .iter()
            .find(|p| p.requested == path)
            .ok_or("missing reviewed spatial physical original pin")?;
        let (canonical, id, _handle) = Self::handle(path)?;
        if canonical != old.canonical || id != old.id {
            return err("reviewed spatial original canonical/physical file identity changed");
        }
        Ok(())
    }
    // Bind the actual opened file being consumed, not merely matching
    // path spellings before/after an independent open. This is required
    // for callers that hash bytes directly from an original handle.
    pub(super) fn verify_handle(&self, path: &Path, file: &File) -> Res<()> {
        let old = self
            .originals
            .iter()
            .find(|p| p.requested == path)
            .ok_or("missing reviewed physical original pin for consumed handle")?;
        if old.canonical != canonical_regular(path)? || old.id != physical_id(file)? {
            return err("reviewed physical original consumed handle identity changed");
        }
        Ok(())
    }
    pub(super) fn verify_all(&self) -> Res<()> {
        for p in &self.originals {
            crate::guard::check();
            self.verify(&p.requested)?;
        }
        Ok(())
    }
}
struct MaskRoute {
    route: Route,
    mask: usize,
}
impl MaskRoute {
    fn new(r: &RawReader, view: &Request, l: &Layer, index: usize) -> Res<Self> {
        let route = Route::new_with_extra(r, view, l, &[], index, 1)?;
        let ch = &r.output_channels;
        let mask = ch
            .iter()
            .position(|c| c.name == MASK)
            .ok_or("missing original renderer-native coverage.mask UINT channel")?;
        if ch[mask].kind != 0
            || ch[mask].size != 4
            || ch[mask].p_linear != 1
            || route.ids.is_some_and(|ids| ids.contains(mask))
            || route.a.contains(&mask)
            || route.z == mask
            || route.back == mask
            || route.rgba.is_some_and(|s| s.contains(&mask))
        {
            return err("reviewed spatial coverage.mask needs a distinct native UINT data channel, not RGB, opacity or ID");
        }
        if route
            .rgba
            .is_some_and(|s| s.iter().any(|&i| ch[i].p_linear != 0))
            || route
                .a
                .into_iter()
                .chain([route.z, route.back])
                .any(|i| ch[i].p_linear != 1)
            || ch
                .iter()
                .enumerate()
                .any(|(i, c)| route.ids.is_some_and(|s| s.contains(i)) && c.p_linear != 1)
        {
            return err("reviewed spatial original RGB requires color declarations and optical depth/opacity/full identity require data declarations");
        }
        Ok(Self { route, mask })
    }
    fn record(&self, ch: &[Channel], row: &RawRow, j: usize, role: Role) -> Res<MaskedRecord> {
        let at = j
            .checked_mul(4)
            .ok_or("original coverage mask byte offset overflow")?;
        let bits = u32::from_le_bytes(
            row.planes[self.mask]
                .get(at..at + 4)
                .ok_or("short original native coverage.mask row")?
                .try_into()?,
        );
        if bits == 0 || bits > 0xffff {
            return err("reviewed original native coverage.mask requires nonzero low 16 bits only (no unknown spatial lanes)");
        }
        Ok(MaskedRecord {
            mask: bits as u16,
            record: self.route.record(ch, row, j, role)?,
        })
    }
}
#[derive(Clone, Copy)]
struct MaskedRecord {
    mask: u16,
    record: Record,
}
struct ReviewedMask {
    reader: RawReader,
    route: MaskRoute,
    audit: RawAudit,
    report: Value,
}
struct Backing {
    pixels: Vec<[f32; 4]>,
    words: BTreeMap<String, String>,
    memory: u64,
}
fn source_backing(
    b: &grade::Background,
    q: &Shot,
    low: &Layout,
    frame: i64,
    grid: &str,
    stage: &Stage,
    unique: &mut BTreeSet<PathBuf>,
    remaining: &mut u64,
    pins: &mut Vec<Pin>,
    available: u64,
    work: &mut usize,
    physical: &PhysicalOriginals,
) -> Res<Backing> {
    let canonical = canonical_regular(&b.path)?;
    if !unique.insert(canonical.clone()) {
        return err("reviewed spatial original highres backing canonical path reused across roles or frames");
    }
    let plate = Plate {
        source_path: canonical.clone(),
        sha256: b.sha256.clone(),
    };
    let mut budget = b.bytes.min(*remaining);
    let snap = Snapshot::copy_checked(
        &plate,
        stage.dir.join("reviewed-spatial-backing.exr"),
        &mut budget,
        |file| physical.verify_handle(&b.path, file),
    )?;
    if snap.stamp.len() != b.bytes || budget != 0 {
        return err("reviewed spatial highres backing original bytes differ");
    }
    *remaining = remaining
        .checked_sub(b.bytes)
        .ok_or("reviewed spatial backing aggregate encoded byte limit")?;
    let mut f = BufReader::new(File::open(&snap.path)?);
    let mut a = read_single_flat_header(&mut f, false)?;
    let tags = [
        (GRID_TAG, grid),
        (MODEL_TAG, GRID_MODEL),
        (CONTRACT_TAG, BACK_CONTRACT),
        (ROLE_TAG, BACK_ROLE),
    ];
    if tags.iter().any(|(k, v)| !tagged(&a, k, v)) {
        return err(
            "reviewed actual spatial 4x highres backing grid/model/opaque role contract mismatch",
        );
    }
    for (k, _) in tags {
        a.remove(k);
    }
    if fixed(&a, b"compression", b"compression", 1)? != [0]
        || fixed(&a, b"lineOrder", b"lineOrder", 1)? != [0]
        || (a.contains_key(b"type".as_slice()) && !tagged(&a, b"type", "scanlineimage"))
    {
        return err("reviewed actual spatial highres backing requires uncompressed increasing-Y single scanline FLOAT RGB(A)");
    }
    if [
        b"kimoTimelineFrame".as_slice(),
        b"kimoTimelineSeconds",
        b"kimoProjectFps",
    ]
    .iter()
    .any(|k| a.contains_key(*k))
    {
        return err("reviewed spatial backing cannot carry a competing editorial clock");
    }
    for (k, v) in [
        (b"kimoPlateFrame".as_slice(), frame),
        (b"kimoPlateRateNum", q.rate.num),
        (b"kimoPlateRateDen", q.rate.den),
    ] {
        if i64::from(i32::from_le_bytes(fixed(&a, k, b"int", 4)?.try_into()?)) != v {
            return err("reviewed spatial backing original frame/rate clock differs");
        }
    }
    let fps = fixed(&a, b"framesPerSecond", b"rational", 8)?;
    let n = i64::from(i32::from_le_bytes(fps[..4].try_into()?));
    let d = i64::from(u32::from_le_bytes(fps[4..].try_into()?));
    if n <= 0
        || d == 0
        || i128::from(n) * i128::from(q.rate.den) != i128::from(d) * i128::from(q.rate.num)
    {
        return err("reviewed spatial backing exact standard source frame rate differs");
    }
    let w = low.w * 4;
    let h = low.h * 4;
    let high = Layout {
        w,
        h,
        data: [0, 0, w as i32 - 1, h as i32 - 1],
        display: [0, 0, w as i32 - 1, h as i32 - 1],
        meta: low.meta.clone(),
    };
    let mut spec = q.spec();
    spec.width = w as u32;
    spec.height = h as u32;
    let alpha = opaque_header(&a, &high, spec)?;
    let rgba = alpha != "opaque";
    // The backing is an actual registered high-resolution RGB(A) plate,
    // not a resampling of the low-resolution result. Opaque A, if present,
    // must be exactly one at every original lane.
    let (ty, list) = a
        .get(b"channels".as_slice())
        .ok_or("missing original backing channel table")?;
    if ty != b"chlist" {
        return err("invalid original spatial backing channel declaration");
    }
    let names = if rgba {
        vec![b"A".as_slice(), b"B", b"G", b"R"]
    } else {
        vec![b"B".as_slice(), b"G", b"R"]
    };
    let mut p = list.as_slice();
    for name in &names {
        if cstring(&mut p, 255)? != *name
            || i32::from_le_bytes(bytes(&mut p)?) != 2
            || bytes::<4>(&mut p)? != [u8::from(*name == b"A"), 0, 0, 0]
            || i32::from_le_bytes(bytes(&mut p)?) != 1
            || i32::from_le_bytes(bytes(&mut p)?) != 1
        {
            return err("reviewed spatial highres backing needs exact native FLOAT RGB color and optional A data declarations");
        }
    }
    if p != [0] {
        return err("reviewed spatial highres backing native channel table differs");
    }
    if a.contains_key(b"chunkCount".as_slice())
        && fixed(&a, b"chunkCount", b"int", 4)? != (h as i32).to_le_bytes()
    {
        return err("reviewed spatial highres backing chunk count differs");
    }
    let row_bytes = w
        .checked_mul(names.len() * 4)
        .ok_or("spatial highres backing row bytes overflow")?;
    let start = f
        .stream_position()?
        .checked_add(h as u64 * 8)
        .ok_or("spatial highres backing offsets overflow")?;
    let stride = row_bytes as u64 + 8;
    if start.checked_add(h as u64 * stride) != Some(b.bytes) {
        return err(
            "reviewed spatial highres backing must have exact contiguous native scanline extent",
        );
    }
    for y in 0..h {
        if u64::from_le_bytes(bytes(&mut f)?) != start + y as u64 * stride {
            return err("reviewed spatial highres backing original offsets differ");
        }
    }
    let area = w
        .checked_mul(h)
        .ok_or("reviewed spatial highres backing pixels overflow")?;
    let memory = area as u64 * 16;
    if memory + row_bytes as u64 + 4 * 1024 * 1024 > available {
        return err("reviewed spatial original highres backing retained memory limit");
    }
    crate::resource_limits::reserve(usize::try_from(
        FIXED + memory + row_bytes as u64 + 4 * 1024 * 1024,
    )?)?;
    charge(
        work,
        area.checked_mul(8)
            .ok_or("reviewed spatial original backing work overflow")?,
    )?;
    let mut pixels = vec![[0., 0., 0., 1.]; area];
    let mut row = vec![0u8; row_bytes];
    let mut hashes: Vec<_> = names.iter().map(|_| Sha256::new()).collect();
    for y in 0..h {
        crate::guard::check();
        if i32::from_le_bytes(bytes(&mut f)?) != y as i32
            || u32::from_le_bytes(bytes(&mut f)?) as usize != row_bytes
        {
            return err("reviewed spatial highres backing actual scanline header mismatch");
        }
        f.read_exact(&mut row)?;
        for (i, name) in names.iter().enumerate() {
            let k = match *name {
                b"R" => 0,
                b"G" => 1,
                b"B" => 2,
                b"A" => 3,
                _ => unreachable!(),
            };
            hashes[i].update(&row[i * w * 4..(i + 1) * w * 4]);
            for x in 0..w {
                let at = (i * w + x) * 4;
                let v = f32::from_le_bytes(row[at..at + 4].try_into()?);
                if !v.is_finite() || k == 3 && v != 1. {
                    return err("reviewed spatial original highres backing requires finite RGB and exact opaque alpha at every lane");
                }
                pixels[y * w + x][k] = v;
            }
        }
    }
    if f.stream_position()? != b.bytes {
        return err("reviewed spatial highres backing trailing bytes");
    }
    drop(f);
    snap.verify(&plate)?;
    if canonical_regular(&b.path)? != canonical {
        return err("reviewed spatial highres backing path changed after decode");
    }
    std::fs::remove_file(&snap.path)?;
    pins.push(Pin {
        requested: b.path.clone(),
        canonical,
        bytes: b.bytes,
        sha256: b.sha256.clone(),
        stamp: snap.stamp,
    });
    let words = names
        .into_iter()
        .zip(hashes)
        .map(|(n, h)| (String::from_utf8_lossy(n).into_owned(), h.finish_hex()))
        .collect();
    Ok(Backing {
        pixels,
        words,
        memory,
    })
}

#[derive(Clone, Copy)]
enum FieldKind {
    Rad(usize, usize),
    Abs(usize, usize),
    Light(usize),
    Trans(usize),
}
struct FieldSpec {
    channel: FlatAovChannel,
    kind: FieldKind,
}
fn fields(q: &Shot) -> Vec<FieldSpec> {
    let mut v = Vec::new();
    let mut add = |name: String, kind, p_linear| {
        v.push(FieldSpec {
            channel: FlatAovChannel { name, p_linear },
            kind,
        })
    };
    for k in 0..4 {
        add(format!("spatial.T{}", C[k]), FieldKind::Trans(k), true);
        if k < 3 {
            add(format!("spatial.L{}", C[k]), FieldKind::Light(k), false);
        }
        for (i, l) in q.plates.iter().enumerate() {
            add(
                format!("abs.{}.{}", l.name, C[k]),
                FieldKind::Abs(i, k),
                true,
            );
            if k < 3 {
                add(
                    format!("rad.{}.{}", l.name, C[k]),
                    FieldKind::Rad(i, k),
                    false,
                );
            }
        }
    }
    v.sort_by(|a, b| a.channel.name.cmp(&b.channel.name));
    v
}
#[derive(Default, Serialize)]
struct SpatialStats {
    original_native_records: u64,
    active_mask_lane_records: u64,
    lane_point_records: u64,
    lane_volume_records: u64,
    micro_rays: u64,
    empty_micro_rays: u64,
    max_simultaneous_lane_records: usize,
    max_lane_f64_absorption_closure_error: f64,
    max_spatial_f64_absorption_closure_error: f64,
    max_spatial_stored_absorption_closure_error: f64,
    exact_constant_unaffected_backing_pixels: u64,
    fully_unaffected_backing_pixels: u64,
}
fn merge_expansion(dst: &mut Sum, src: &Sum, work: &mut usize) -> Res<()> {
    for &x in &src.parts[..src.n] {
        dst.add(x, work)?;
    }
    Ok(())
}
fn mean(s: &Sum, work: &mut usize) -> Res<f32> {
    // Denominator 16 is exact; round against exact f32 neighbor midpoints
    // times 16, not via an already rounded per-ray or averaged f64 picture.
    super::shutter::normalized(s, LANES as u32, work)
}
struct Acc {
    rad: [[Sum; 3]; MAX_PLATES],
    abs: [[Sum; 4]; MAX_PLATES],
    light: [Sum; 3],
    trans: [Sum; 4],
    total_abs: [Sum; 4],
    beauty: [Sum; 3],
    first_backing: Option<[f32; 4]>,
    constant_backing: bool,
    unaffected: bool,
    any_original_records: bool,
}
impl Default for Acc {
    fn default() -> Self {
        Self {
            rad: [[Sum::default(); 3]; MAX_PLATES],
            abs: [[Sum::default(); 4]; MAX_PLATES],
            light: [Sum::default(); 3],
            trans: [Sum::default(); 4],
            total_abs: [Sum::default(); 4],
            beauty: [Sum::default(); 3],
            first_backing: None,
            constant_backing: true,
            unaffected: true,
            any_original_records: false,
        }
    }
}
impl Acc {
    fn ray(
        &mut self,
        records: &[Record],
        plate_count: usize,
        b: Option<&[f32; 4]>,
        work: &mut usize,
        stats: &mut SpatialStats,
        samples: &mut Vec<Sample>,
        weights: &mut Vec<f64>,
    ) -> Res<()> {
        if records.len() > PER_PIXEL {
            return err("reviewed spatial combined original per-micro-ray sample limit");
        }
        stats.micro_rays += 1;
        stats.max_simultaneous_lane_records =
            stats.max_simultaneous_lane_records.max(records.len());
        if let Some(b) = b {
            if b[3] != 1. || b.iter().any(|v| !v.is_finite()) {
                return err("reviewed spatial actual backing ray must be finite opaque RGB");
            }
            if self.first_backing.is_none() {
                self.first_backing = Some(*b);
            }
            if self
                .first_backing
                .is_some_and(|x| x.map(f32::to_bits) != b.map(f32::to_bits))
            {
                self.constant_backing = false;
            }
        }
        let n = records.len();
        charge(
            work,
            8 + n * (24 + 4 * (usize::BITS - (2 * n).leading_zeros()) as usize),
        )?;
        if n == 0 {
            stats.empty_micro_rays += 1;
            for k in 0..4 {
                self.trans[k].weighted(1., 1., work)?;
                if k < 3 {
                    if let Some(b) = b {
                        self.beauty[k].product(1., b[k], work)?;
                    }
                }
            }
            return Ok(());
        }
        self.any_original_records = true;
        for r in records {
            if r.z == r.back {
                stats.lane_point_records += 1;
            } else {
                stats.lane_volume_records += 1;
            }
        }
        for k in 0..4 {
            samples.clear();
            for r in records {
                samples.push(Sample {
                    rgba: [0., 0., 0., r.a[k]],
                    z: r.z,
                    back: r.back,
                });
            }
            let t = math::visibility_weights_and_transmission(samples, &[], work, weights)?;
            if !t.is_finite() || !(0. ..=1.).contains(&t) {
                return err("invalid reviewed original micro-ray optical residual");
            }
            let mut lane_abs = Sum::default();
            let mut lane_light = Sum::default();
            let mut a = [Sum::default(); MAX_PLATES];
            let mut l = [Sum::default(); MAX_PLATES];
            for (r, &w) in records.iter().zip(weights.iter()) {
                lane_abs.product(w, r.a[k], work)?;
                a[r.layer].product(w, r.a[k], work)?;
                if k < 3 {
                    lane_light.product(w, r.rgb[k], work)?;
                    l[r.layer].product(w, r.rgb[k], work)?;
                }
            }
            let closure = (lane_abs.value() + t - 1.).abs();
            if closure > 1e-10 {
                return err("reviewed original micro-ray absorption and residual do not conserve");
            }
            stats.max_lane_f64_absorption_closure_error =
                stats.max_lane_f64_absorption_closure_error.max(closure);
            self.trans[k].weighted(1., t, work)?;
            merge_expansion(&mut self.total_abs[k], &lane_abs, work)?;
            for i in 0..plate_count {
                merge_expansion(&mut self.abs[i][k], &a[i], work)?;
            }
            if k < 3 {
                merge_expansion(&mut self.light[k], &lane_light, work)?;
                for i in 0..plate_count {
                    merge_expansion(&mut self.rad[i][k], &l[i], work)?;
                }
                if t != 1. || lane_light.n != 0 {
                    self.unaffected = false;
                }
                if let Some(b) = b {
                    // Original same spatial ray transmission multiplies its
                    // own actual highres backing, not an averaged pixel.
                    lane_light.product(t, b[k], work)?;
                    merge_expansion(&mut self.beauty[k], &lane_light, work)?;
                }
            }
        }
        Ok(())
    }
    fn finish(
        &self,
        fields: &[FieldSpec],
        plates: usize,
        stats: &mut SpatialStats,
        work: &mut usize,
    ) -> Res<(Vec<f32>, [f32; 4])> {
        let mut beauty = [0., 0., 0., 1.];
        if let Some(b) = self.first_backing {
            if self.unaffected {
                stats.fully_unaffected_backing_pixels += 1;
            }
            if self.unaffected && self.constant_backing {
                beauty = b;
                stats.exact_constant_unaffected_backing_pixels += 1;
            } else {
                for k in 0..3 {
                    beauty[k] = mean(&self.beauty[k], work)?;
                }
            }
        }
        if !self.any_original_records {
            return Ok((
                fields
                    .iter()
                    .map(|f| {
                        if matches!(f.kind, FieldKind::Trans(_)) {
                            1.
                        } else {
                            0.
                        }
                    })
                    .collect(),
                beauty,
            ));
        }
        for k in 0..4 {
            let closure =
                ((self.total_abs[k].value() + self.trans[k].value()) / LANES as f64 - 1.).abs();
            if closure > 1e-10 {
                return err(
                    "reviewed native spatial average absorption and residual do not conserve",
                );
            }
            stats.max_spatial_f64_absorption_closure_error =
                stats.max_spatial_f64_absorption_closure_error.max(closure);
            let mut stored = f64::from(mean(&self.trans[k], work)?);
            for i in 0..plates {
                stored += f64::from(mean(&self.abs[i][k], work)?);
            }
            let error = (stored - 1.).abs();
            if error > 2e-7 {
                return err(
                    "reviewed native spatial stored FLOAT absorption and residual do not conserve",
                );
            }
            stats.max_spatial_stored_absorption_closure_error =
                stats.max_spatial_stored_absorption_closure_error.max(error);
        }
        let mut vals = Vec::with_capacity(fields.len());
        for f in fields {
            let s = match f.kind {
                FieldKind::Rad(i, k) => &self.rad[i][k],
                FieldKind::Abs(i, k) => &self.abs[i][k],
                FieldKind::Light(k) => &self.light[k],
                FieldKind::Trans(k) => &self.trans[k],
            };
            let v = mean(s, work)?;
            if matches!(f.kind, FieldKind::Abs(..) | FieldKind::Trans(_))
                && !(0. ..=1.).contains(&v)
            {
                return err(
                    "reviewed native spatial average optical coverage outside unit interval",
                );
            }
            vals.push(v);
        }
        Ok((vals, beauty))
    }
}
fn insert_clock(a: &mut Attrs, frame: i64, s: SequencePackageSpec) -> Res<()> {
    for (k, v) in [
        (b"kimoPlateFrame".as_slice(), frame),
        (b"kimoPlateRateNum", s.rate_num),
        (b"kimoPlateRateDen", s.rate_den),
    ] {
        a.insert(
            k.to_vec(),
            (b"int".to_vec(), i32::try_from(v)?.to_le_bytes().to_vec()),
        );
    }
    Ok(())
}
fn same_channels(a: &[Channel], b: &[Channel]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.name == y.name && x.kind == y.kind && x.size == y.size && x.p_linear == y.p_linear
        })
}
// The ordinary picture producer has only committed into this private parent.
// Require exact finite leaf membership and actual regular file/directory types,
// not merely the expected file digests or a top-level member count.
fn plain_member(meta: &std::fs::Metadata, directory: bool) -> bool {
    let t = meta.file_type();
    if t.is_symlink() || (if directory { !t.is_dir() } else { !t.is_file() }) {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}
fn verify_members(
    dir: &Path,
    mut expected: BTreeMap<std::ffi::OsString, bool>,
    child: bool,
) -> Res<()> {
    let label = if child {
        "reviewed spatial staged beauty child"
    } else {
        "reviewed spatial staged parent"
    };
    if !plain_member(&std::fs::symlink_metadata(dir)?, true) {
        return err(&format!("{label} is not an actual private directory"));
    }
    for entry in std::fs::read_dir(dir)? {
        crate::guard::check();
        let entry = entry?;
        let Some(is_dir) = expected.remove(&entry.file_name()) else {
            return err(&format!("{label} has an unexpected member"));
        };
        if !plain_member(&std::fs::symlink_metadata(entry.path())?, is_dir) {
            return err(&format!(
                "{label} has an unexpected staged member file type"
            ));
        }
    }
    if !expected.is_empty() {
        return err(&format!("{label} is missing an expected staged member"));
    }
    Ok(())
}
fn verify_tree(stage: &Stage, files: &[(PathBuf, u64, String)], has_beauty: bool) -> Res<()> {
    let child = stage.dir.join("beauty");
    let mut top = BTreeMap::new();
    let mut leaves = BTreeMap::new();
    for (path, _, _) in files {
        let name = path
            .file_name()
            .ok_or("reviewed spatial staged file missing leaf name")?
            .to_owned();
        let collection = if path.parent() == Some(stage.dir.as_path()) {
            &mut top
        } else if has_beauty && path.parent() == Some(child.as_path()) {
            &mut leaves
        } else {
            return err("reviewed spatial staged file outside exact package tree");
        };
        if collection.insert(name, false).is_some() {
            return err("duplicate reviewed spatial staged package file");
        }
    }
    if has_beauty {
        if top.insert("beauty".into(), true).is_some() || leaves.is_empty() {
            return err("reviewed spatial staged beauty child inventory invalid");
        }
        verify_members(&child, leaves, true)?;
    }
    verify_members(&stage.dir, top, false)
}
pub(super) fn run(a: &Value) -> Res<Value> {
    let cfg = config(a)?;
    let q = &cfg.shot;
    let spec = q.spec();
    let limits = crate::resource_limits::current();
    let finishing = q.frames[0].opaque_background.is_some();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(FIXED)
        .filter(|v| *v > 0)
        .ok_or("insufficient reviewed spatial coverage memory")?;
    crate::resource_limits::reserve(FIXED as usize)?;
    let stage = Stage::new(&q.output_dir)?;
    let mut beauty = if finishing {
        Some(OutputSequence::new(&stage.dir.join("beauty"), spec)?)
    } else {
        None
    };
    let mut unique = BTreeSet::new();
    let mut physical = PhysicalOriginals::default();
    let mut pins = Vec::new();
    let mut reg = None::<Layout>;
    let mut maps = vec![None::<(Option<String>, Option<String>)>; q.plates.len()];
    let mut channel_refs = vec![None::<Vec<Channel>>; q.plates.len()];
    let mut source_bytes = MAX_BYTES;
    let mut decoded = MAX_BYTES;
    let mut sample_budget = limits.max_samples.min(MAX_SAMPLES);
    let mut lane_budget = limits.max_samples.min(MAX_SAMPLES);
    let mut work = MAX_WORK;
    let mut output_bytes = TOTAL_OUTPUT;
    let fields = fields(q);
    let channels = fields.iter().map(|f| f.channel.clone()).collect::<Vec<_>>();
    let beauty_channels = ["A", "B", "G", "R"]
        .into_iter()
        .map(|n| FlatAovChannel {
            name: n.into(),
            p_linear: n == "A",
        })
        .collect::<Vec<_>>();
    let mut frame_rows = Vec::new();
    let mut reports = Vec::new();
    let mut files = Vec::new();
    for (job, grid) in q.frames.iter().zip(&cfg.grids) {
        crate::guard::check();
        let mut snapshots = FrameSnapshots::new();
        let mut readers = Vec::<ReviewedMask>::new();
        let mut retained = 0u64;
        for (i, l) in q.plates.iter().enumerate() {
            let src = job
                .sources
                .iter()
                .find(|s| s.plate == l.name)
                .ok_or("missing original spatial coverage plate")?;
            physical.admit(&src.source_path)?;
            let shared =
                snapshots.get_checked(src, &stage, &mut unique, &mut source_bytes, |file| {
                    physical.verify_handle(&src.source_path, file)
                })?;
            physical.verify(&src.source_path)?;
            let path = shared.snapshot.path.clone();
            let shared_file = shared.shared;
            let free = available
                .checked_sub(retained)
                .filter(|v| *v > 0)
                .ok_or("reviewed spatial retained original reader memory")?;
            let mut adm = limits;
            adm.memory_bytes = free;
            let restore = crate::resource_limits::install(adm);
            let reader = Reader::open_impl(
                &path,
                src.source_part_index,
                false,
                None,
                limits.max_pixels,
                usize::try_from(sample_budget.max(1))?,
                (free / 256).min(524288) as usize,
                (free / 192).min(4194304) as usize,
                (free / 4).min(128 << 20) as usize,
                true,
            )?;
            drop(restore);
            let mut reader = RawReader::new(reader, None)?;
            verify_part_identity(&reader, src, shared_file)?;
            if reader.source.multipart && src.source_part_name.is_none() {
                return err(
                    "reviewed spatial original multipart requires exact actual selected part name",
                );
            }
            let view = q.view(l);
            source_header(&mut reader, &view, job.frame, grid, l.role)?;
            let layout = &reader.source.lay;
            if reg.as_ref().is_some_and(|r| r != layout) {
                return err("reviewed original spatial plate raster/color registration differs across plates or frames");
            }
            if reg.is_none() {
                reg = Some(layout.clone());
            }
            if channel_refs[i]
                .as_ref()
                .is_some_and(|ch| !same_channels(ch, &reader.output_channels))
            {
                return err("reviewed original spatial plate native channel declarations changed across shot");
            }
            if channel_refs[i].is_none() {
                channel_refs[i] = Some(reader.output_channels.clone());
            }
            let n = reader.source.declared_samples();
            sample_budget = sample_budget
                .checked_sub(n)
                .ok_or("reviewed spatial aggregate original sample budget")?;
            decoded = decoded
                .checked_sub(reader.source.declared_bytes())
                .ok_or("reviewed spatial aggregate original decoded byte budget")?;
            retained = retained
                .checked_add(reader.source.retained_chunks_bytes() as u64)
                .filter(|n| *n <= available)
                .ok_or("reviewed spatial retained original reader memory")?;
            crate::resource_limits::reserve(usize::try_from(FIXED + retained)?)?;
            let route = MaskRoute::new(&reader, &view, l, i)?;
            let semantic = route.route.map.as_ref().map(|m| m.semantic_sha256.clone());
            let compressed = reader
                .attrs
                .get(b"idManifest".as_slice())
                .map(|(_, b)| sha256_hex(b));
            if maps[i]
                .as_ref()
                .is_some_and(|(s, c)| s != &semantic || c != &compressed)
            {
                return err(
                    "reviewed original spatial complete native IDManifest changed across shot",
                );
            }
            maps[i] = Some((semantic.clone(), compressed.clone()));
            let audit = RawAudit::new(&reader.output_channels);
            let report = json!({"source":src,"declared_original_samples":n,"source_actual_part_index":reader.source.part_index,"source_actual_part_name":reader.source.part_name,"native_id_manifest_semantic_sha256":semantic,"original_compressed_id_manifest_sha256":compressed});
            readers.push(ReviewedMask {
                reader,
                route,
                audit,
                report,
            });
        }
        let layout = reg
            .as_ref()
            .ok_or("missing reviewed spatial registration")?;
        let backing = if let Some(b) = &job.opaque_background {
            let free = available
                .checked_sub(retained)
                .filter(|v| *v > 0)
                .ok_or("reviewed spatial remaining original backing memory")?;
            physical.admit(&b.path)?;
            let backing = source_backing(
                b,
                q,
                layout,
                job.frame,
                grid,
                &stage,
                &mut unique,
                &mut source_bytes,
                &mut pins,
                free,
                &mut work,
                &physical,
            )?;
            physical.verify(&b.path)?;
            Some(backing)
        } else {
            None
        };
        let back_bytes = backing.as_ref().map_or(0, |b| b.memory);
        if retained
            .checked_add(back_bytes)
            .is_none_or(|v| v > available)
        {
            return err("reviewed spatial aggregate retained reader and backing memory bound");
        }
        let mut aov_meta = layout.meta.clone();
        insert_clock(&mut aov_meta, job.frame, spec)?;
        for (k, v) in [
            (OUTPUT_TAG, MODEL),
            (GRID_TAG, grid.as_str()),
            (MODEL_TAG, GRID_MODEL),
        ] {
            aov_meta.insert(k.to_vec(), (b"string".to_vec(), v.as_bytes().to_vec()));
        }
        let mut beauty_meta = layout.meta.clone();
        insert_clock(&mut beauty_meta, job.frame, spec)?;
        beauty_meta.insert(
            b"kimoAlphaMode".to_vec(),
            (b"string".to_vec(), b"straight".to_vec()),
        );
        let path = stage.dir.join(format!("frame_{:08}.exr", job.frame));
        let mut writer = FlatAovWriter::create(
            path.to_str()
                .ok_or("invalid reviewed spatial utility path")?,
            layout,
            &channels,
            aov_meta.clone(),
        )?;
        let mut bw = beauty
            .as_ref()
            .map(|b| -> Res<_> {
                let p = b.frame_path(job.frame)?;
                FlatAovWriter::create(
                    p.to_str()
                        .ok_or("invalid reviewed spatial ordinary beauty path")?,
                    layout,
                    &beauty_channels,
                    beauty_meta.clone(),
                )
            })
            .transpose()?;
        let mut stats = SpatialStats::default();
        let mut h = Sha256::new();
        let mut bh = Sha256::new();
        let mut masked = Vec::<MaskedRecord>::new();
        let mut records = Vec::<Record>::new();
        let mut samples = Vec::<Sample>::new();
        let mut weights = Vec::<f64>::new();
        for y in 0..layout.h {
            crate::guard::check();
            let base = retained
                .checked_add(back_bytes)
                .and_then(|n| n.checked_add(writer.retained()))
                .and_then(|n| n.checked_add(bw.as_ref().map_or(0, FlatAovWriter::retained)))
                .and_then(|n| n.checked_add(8 << 20))
                .and_then(|n| n.checked_add(layout.w as u64 * (channels.len() as u64 + 4) * 8))
                .ok_or("reviewed spatial aggregate row memory overflow")?;
            let plan = readers.iter().try_fold(base, |n, r| {
                n.checked_add(r.reader.plan(y))
                    .ok_or("reviewed spatial aggregate row memory overflow")
            })?;
            if plan > available {
                return err("reviewed spatial original/builder/actual backing row memory bound");
            }
            crate::resource_limits::reserve(usize::try_from(FIXED + plan)?)?;
            let mut rows = Vec::with_capacity(readers.len());
            for r in &mut readers {
                let row = r.reader.row(y)?;
                if let Some(ids) = r.route.route.ids {
                    ids.validate_row(&row)?;
                }
                r.audit.row(&row)?;
                rows.push(row);
            }
            let mut planes = vec![vec![0.; layout.w]; fields.len()];
            let mut bp = vec![vec![0.; layout.w]; 4];
            for x in 0..layout.w {
                if x % 64 == 0 {
                    crate::guard::check();
                }
                masked.clear();
                for (i, row) in rows.iter().enumerate() {
                    let (lo, hi) = row.from_to(x, 1);
                    if masked.len() + hi - lo > PER_PIXEL * MAX_PLATES {
                        return err("reviewed spatial combined original masked record bound");
                    }
                    let rr = &readers[i];
                    charge(&mut work, (hi - lo) * 24)?;
                    for j in lo..hi {
                        let r = rr.route.record(
                            &rr.reader.output_channels,
                            row,
                            j,
                            q.plates[i].role,
                        )?;
                        let active = u64::from(r.mask.count_ones());
                        lane_budget = lane_budget.checked_sub(active).ok_or(
                            "reviewed spatial aggregate active native mask lane record budget",
                        )?;
                        stats.original_native_records += 1;
                        stats.active_mask_lane_records += active;
                        masked.push(r);
                    }
                }
                charge(&mut work, LANES * (masked.len() + 1))?;
                let mut acc = Acc::default();
                for lane in 0..LANES {
                    records.clear();
                    for r in &masked {
                        if r.mask & (1u16 << lane) != 0 {
                            if records.len() >= PER_PIXEL {
                                return err(
                                    "reviewed spatial combined original per-micro-ray sample limit",
                                );
                            }
                            records.push(r.record);
                        }
                    }
                    let b = backing
                        .as_ref()
                        .map(|p| &p.pixels[(y * 4 + lane / 4) * (layout.w * 4) + x * 4 + lane % 4]);
                    acc.ray(
                        &records,
                        q.plates.len(),
                        b,
                        &mut work,
                        &mut stats,
                        &mut samples,
                        &mut weights,
                    )?;
                }
                let (vals, rgba) = acc.finish(&fields, q.plates.len(), &mut stats, &mut work)?;
                for (v, p) in vals.into_iter().zip(&mut planes) {
                    p[x] = v;
                }
                if bw.is_some() {
                    for v in rgba {
                        bh.update(&v.to_le_bytes());
                    }
                    for (j, v) in [rgba[3], rgba[2], rgba[1], rgba[0]].into_iter().enumerate() {
                        bp[j][x] = v;
                    }
                }
            }
            hash_row(&mut h, &planes);
            writer.row(&planes)?;
            if let Some(b) = bw.as_mut() {
                b.row(&bp)?;
            }
        }
        let mut sources = Vec::new();
        let mut total = 0u64;
        for r in readers {
            let n = r.reader.source.declared_samples();
            if r.audit.samples != n || r.reader.source.samples as u64 != n {
                return err("reviewed spatial failed to audit every original masked native sample");
            }
            total += n;
            r.reader.source.unchanged()?;
            let mut rep = r.report;
            rep["consumed_original_raw"] = r.audit.finish(&r.reader.output_channels);
            sources.push(rep);
            drop(r.reader);
        }
        if stats.original_native_records != total
            || stats.active_mask_lane_records
                != stats.lane_point_records + stats.lane_volume_records
            || stats.micro_rays != layout.w as u64 * layout.h as u64 * LANES as u64
        {
            return err("reviewed spatial native original and active micro-ray optical sample inventory differs");
        }
        let backing_words = backing.as_ref().map(|b| b.words.clone());
        drop(backing);
        let (unique_count, shared_count) = snapshots.finish(&mut pins)?;
        writer.finish()?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&path, None)?;
        let words = h.finish_hex();
        output_bytes = output_bytes
            .checked_sub(stamp.len())
            .ok_or("reviewed spatial aggregate utility output bytes")?;
        verify_aov(&path, layout, &channels, &aov_meta, &words)?;
        let (after, hash) = digest_file(&path, Some(stamp.len()))?;
        if !same_stamp(&stamp, &after) || hash != sha {
            return err("reviewed spatial utility changed on native reopen");
        }
        let file = path
            .file_name()
            .and_then(|p| p.to_str())
            .ok_or("invalid reviewed spatial utility filename")?;
        frame_rows.push(json!({"frame":job.frame,"file":file,"bytes":stamp.len(),"sha256":sha}));
        let mut rep = json!({"frame":job.frame,"camera_sample_grid_id":grid,"sources":sources,"opaque_background":job.opaque_background,"original_4x_backing_native_planes_f32le_sha256":backing_words,
            "unique_reviewed_deep_file_snapshots":unique_count,"shared_multipart_file_snapshots":shared_count,"stats":stats,"native_float_scanline_planes_f32le_sha256":words});
        if let Some(b) = bw {
            b.finish()?;
            rep["ordinary_beauty"] = serde_json::to_value(
                beauty
                    .as_mut()
                    .ok_or("missing reviewed spatial ordinary beauty sequence")?
                    .record_frame(job.frame, Some(&bh.finish_hex()))?,
            )?;
        }
        reports.push(rep);
        files.push((path, stamp.len(), sha));
    }
    let finished=beauty.map(|b|b.finish(json!({"model":MODEL,"profile":"ordinary_opaque_scene_linear_correlated_spatial_micro_ray_optical_average_with_actual_4x_backing","parent_manifest":"../manifest.json"}))).transpose()?;
    let beauty_manifest = if let Some(b) = finished {
        let dir = stage.dir.join("beauty");
        for r in b.frames {
            output_bytes = output_bytes
                .checked_sub(r.bytes)
                .ok_or("reviewed spatial aggregate beauty output limit")?;
            files.push((dir.join(r.file), r.bytes, r.sha256));
        }
        for (name, sha) in [
            ("manifest.json", b.manifest_sha256.clone()),
            ("provenance.json", b.provenance_sha256.clone()),
        ] {
            let p = dir.join(name);
            let (stamp, h) = digest_file(&p, None)?;
            if h != sha {
                return err("reviewed spatial nested ordinary beauty manifest changed");
            }
            files.push((p, stamp.len(), sha));
        }
        Some(
            json!({"directory":"beauty","manifest_sha256":b.manifest_sha256,"provenance_sha256":b.provenance_sha256}),
        )
    } else {
        None
    };
    let m = json!({"schema":SCHEMA,"width":q.width,"height":q.height,"first_frame":q.first_frame,"rate":{"num":q.rate.num,"den":q.rate.den},
        "spatial_grid_model":GRID_MODEL,"coverage_contract":CONTRACT,"native_mask_channel":"coverage.mask","micro_rays_per_pixel":LANES,"gamut":q.gamut,"reference_white_nits":q.reference_white_nits,"plates":q.plates,"frames":frame_rows,"beauty":beauty_manifest,"storage":"float32","profile":"spatially_integrated_original_micro_ray_chromatic_radiance_and_residual_not_deep_or_over"});
    let p = json!({"model":MODEL,"scope":"sixteen fixed equally weighted original renderer-supplied spatial micro-rays per native pixel; exact mask membership of original unaveraged native deep records with same-ray joint points and homogeneous intervals; no guessed subpixel coverage, temporal bins or scalar opacity approximation",
        "grid_bit_order":"bit (4*y+x) at original centered micro-ray ((x+.5)/4,(y+.5)/4); mask nonzero low16 bits only","backing_policy":"actual reviewed registered 4x RGB(A) original sample at (4*x+lane_x,4*y+lane_y); each lane's own residual multiplied by that backing before spatial average, not product of averaged terms",
        "utility_policy":"spatial.L additive original emitted radiance, spatial.T independent original RGB/general A residual expectation; named abs/rad spatially averaged original plate ledgers, not layers or new geometry",
        "precision_policy":"independent per original active micro-ray solve, scaled expansions of unrounded optical contributions/associated same-lane backing; exact equal /16 normalization via adjacent FLOAT midpoint comparisons",
        "source_snapshot_and_final_rehash_verified":true,"distinct_physical_original_handles_verified":true,"aggregate_original_samples":limits.max_samples.min(MAX_SAMPLES)-sample_budget,
        "aggregate_active_mask_lane_records":limits.max_samples.min(MAX_SAMPLES)-lane_budget,"aggregate_unique_encoded_source_bytes":MAX_BYTES-source_bytes,"aggregate_decoded_original_deep_bytes":MAX_BYTES-decoded,"aggregate_work":MAX_WORK-work,"frames":reports});
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, v)?;
        files.push((path, n, h));
    }
    let has_beauty = beauty_manifest.is_some();
    verify_tree(&stage, &files, has_beauty)?;
    // Rehash originals before the final package evidence pass, so a late
    // private-child change during a long original-source verification cannot
    // escape the outer transaction. Child provenance is among exact hashes.
    physical.verify_all()?;
    verify_originals(&pins)?;
    physical.verify_all()?;
    verify_tree(&stage, &files, has_beauty)?;
    for (path, n, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("reviewed spatial package member changed before publication");
        }
    }
    if has_beauty {
        publish::sync_dir(&stage.dir.join("beauty"))?;
    }
    publish::sync_dir(&stage.dir)?;
    verify_tree(&stage, &files, has_beauty)?;
    let dest = stage.dest.clone();
    let synced = stage.commit()?;
    Ok(
        json!({"package":{"directory":dest,"manifest_sha256":files[files.len()-2].2,"provenance_sha256":files[files.len()-1].2,"parent_directory_synced":synced,"manifest":m},"proof":p}),
    )
}

#[cfg(test)]
mod private_tree {
    use super::*;
    #[test]
    fn spatial_exact_child_and_parent_membership_refuses_extra_and_wrong_types() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "kimo-spatial-tree-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _temp = Temp(root.clone());
        let st = Stage::new(&root.join("result")).unwrap();
        let child = st.dir.join("beauty");
        std::fs::create_dir(&child).unwrap();
        let paths = [
            st.dir.join("manifest.json"),
            st.dir.join("provenance.json"),
            st.dir.join("frame_00000001.exr"),
            child.join("manifest.json"),
            child.join("provenance.json"),
            child.join("frame_00000001.exr"),
        ];
        for p in &paths {
            std::fs::write(p, b"x").unwrap();
        }
        let files = paths
            .iter()
            .map(|p| (p.clone(), 1, "digest".to_owned()))
            .collect::<Vec<_>>();
        verify_tree(&st, &files, true).unwrap();
        let extra = child.join("other-master");
        std::fs::write(&extra, b"extra").unwrap();
        assert!(verify_tree(&st, &files, true)
            .unwrap_err()
            .to_string()
            .contains("staged beauty child has an unexpected member"));
        std::fs::remove_file(&extra).unwrap();
        let p = st.dir.join("unexpected");
        std::fs::write(&p, b"extra").unwrap();
        assert!(verify_tree(&st, &files, true)
            .unwrap_err()
            .to_string()
            .contains("staged parent has an unexpected member"));
        std::fs::remove_file(&p).unwrap();
        #[cfg(unix)]
        {
            std::fs::remove_file(&paths[4]).unwrap();
            std::os::unix::fs::symlink(&paths[0], &paths[4]).unwrap();
            assert!(verify_tree(&st, &files, true)
                .unwrap_err()
                .to_string()
                .contains("unexpected staged member file type"));
            std::fs::remove_file(&paths[4]).unwrap();
            std::fs::write(&paths[4], b"x").unwrap();
        }
        std::fs::remove_file(&paths[1]).unwrap();
        std::fs::create_dir(&paths[1]).unwrap();
        assert!(verify_tree(&st, &files, true)
            .unwrap_err()
            .to_string()
            .contains("unexpected staged member file type"));
    }
}

#[cfg(all(test, any(unix, windows)))]
mod physical_identity_tests {
    use super::*;
    #[test]
    fn spatial_physical_original_pin_refuses_actual_hardlink_and_same_bytes_replacement() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "kimo-spatial-original-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _temp = Temp(root.clone());
        let first = root.join("source.exr");
        let hard = root.join("hard.exr");
        let copy = root.join("different.exr");
        std::fs::write(&first, b"same valid reviewed bytes").unwrap();
        std::fs::hard_link(&first, &hard).unwrap();
        std::fs::copy(&first, &copy).unwrap();
        let mut pins = PhysicalOriginals::default();
        pins.admit(&first).unwrap();
        // Same canonical original may be a separately reviewed multipart
        // selection; FrameSnapshots handles actual disjoint part checks.
        pins.admit(&first).unwrap();
        assert!(pins
            .admit(&hard)
            .unwrap_err()
            .to_string()
            .contains("same physical original file reused"));
        // Equal content on actually distinct opened files is not an alias.
        pins.admit(&copy).unwrap();
        pins.verify_handle(&first, &open_regular(&first).unwrap())
            .unwrap();
        assert!(pins
            .verify_handle(&first, &open_regular(&copy).unwrap())
            .unwrap_err()
            .to_string()
            .contains("consumed handle identity changed"));
        // This checked snapshot actually opens a distinct same-byte file
        // while the originally reviewed path still resolves to its retained
        // native identity. The check must refuse before spending source
        // byte budget or creating any copied file.
        let plate = Plate {
            source_path: copy.clone(),
            sha256: crate::deps::sha256_hex(b"same valid reviewed bytes"),
        };
        let mut budget = 1024;
        let temporary = root.join("refused-snapshot.exr");
        let result = Snapshot::copy_checked(&plate, temporary.clone(), &mut budget, |file| {
            pins.verify_handle(&first, file)
        });
        assert!(result
            .err()
            .unwrap()
            .to_string()
            .contains("consumed handle identity changed"));
        assert_eq!(budget, 1024);
        assert!(!temporary.exists());
        pins.verify_all().unwrap();
        std::fs::rename(&first, root.join("retired.exr")).unwrap();
        std::fs::copy(&copy, &first).unwrap();
        assert!(pins
            .verify(&first)
            .unwrap_err()
            .to_string()
            .contains("physical file identity changed"));
    }
}
