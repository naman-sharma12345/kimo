//! Generate reusable unculled deep records from reviewed physical fields.
//! This is a pure absorption/emission volume, never newly inferred lighting
//! or a flat render. Exact rational camera-axial events determine native
//! interval boundaries; the physical optical length includes obliquity.
use super::super::super::chromatic_over::{
    digest_file_checked, open_regular, regular_handle_metadata,
};
use super::spatial::PhysicalOriginals;
use super::*;
use crate::deps::sha256_hex;

const MODEL: &str = "reviewed_camera_space_piecewise_constant_extinction_emission_per_metre_v1";
const CAMERA: &str = "centred_dyadic_pinhole_camera_z_metres_v1";
const SCHEMA: &str = "kimo.verified-deep-exr-sequence.1";
const MAGIC_FIELD: &[u8; 8] = b"KDVOL001";
const HEADER: usize = 64;
const STRIDE: usize = 28;
const MAX_GRID: u32 = 64;
const MAX_FRAMES_VOLUME: usize = 64;
const MAX_FRAME_PIXELS: u64 = 1024 * 1024;
const MAX_VISITS: u64 = 128_000_000;
const MAX_OUTPUT: u64 = 4 << 30;
const WORK_MEMORY: u64 = 96 << 20;
const CHANS: [&str; 9] = ["A", "AB", "AG", "AR", "B", "G", "R", "Z", "ZBack"];

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grid {
    dimensions: [u32; 3],
    origin_ticks: [i32; 3],
    cell_ticks: [u32; 3],
    position_shift: u32,
}
impl Grid {
    fn edge(&self, axis: usize, i: i64) -> i64 {
        i64::from(self.origin_ticks[axis]) + i * i64::from(self.cell_ticks[axis])
    }
    fn count(&self) -> usize {
        self.dimensions.into_iter().map(|n| n as usize).product()
    }
    fn index(&self, p: [i64; 3]) -> usize {
        (p[0] + i64::from(self.dimensions[0]) * (p[1] + i64::from(self.dimensions[1]) * p[2]))
            as usize
    }
    fn bound(&self) -> usize {
        self.dimensions
            .into_iter()
            .map(|n| n as usize)
            .sum::<usize>()
            + 1
    }
    fn admit(&self) -> Res<()> {
        if self.position_shift > 20
            || self.dimensions.iter().any(|n| !(1..=MAX_GRID).contains(n))
            || self.cell_ticks.contains(&0)
            || self.origin_ticks[2] <= 0
            || (0..3).any(|k| {
                self.edge(k, 0).abs() > (1 << 20)
                    || self.edge(k, i64::from(self.dimensions[k])).abs() > (1 << 20)
            })
        {
            return err("reviewed volume requires positive camera-forward finite bounded dyadic voxel edges and 1..64 cells per axis");
        }
        Ok(())
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FieldJob {
    frame: i64,
    source_path: PathBuf,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VolumeRequest {
    output_dir: PathBuf,
    width: u32,
    height: u32,
    first_frame: i64,
    rate: Rate,
    gamut: usize,
    reference_white_nits: f64,
    field_model: String,
    camera_model: String,
    camera_slope_shift: u32,
    grid: Grid,
    frames: Vec<FieldJob>,
    #[serde(default)]
    compression: OutputCompression,
}
impl VolumeRequest {
    fn spec(&self) -> SequencePackageSpec {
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
    fn admit(&self) -> Res<()> {
        self.spec().validate()?;
        self.grid.admit()?;
        let pixels = u64::from(self.width) * u64::from(self.height);
        let visits = pixels * self.frames.len() as u64 * self.grid.bound() as u64;
        if self.field_model != MODEL
            || self.camera_model != CAMERA
            || self.width > 1024
            || self.height > 1024
            || pixels > MAX_FRAME_PIXELS
            || self.frames.len() > MAX_FRAMES_VOLUME
            || !(1..=16).contains(&self.camera_slope_shift)
            || u64::from(self.width.max(self.height) - 1) > (4u64 << self.camera_slope_shift)
            || visits > MAX_VISITS.min(crate::resource_limits::current().max_samples)
        {
            return err("reviewed volume profile, dyadic centered camera raster or bounded aggregate exact ray visits unsupported");
        }
        let bytes = (HEADER + self.grid.count() * STRIDE) as u64;
        let mut names = BTreeSet::new();
        for (i, f) in self.frames.iter().enumerate() {
            if f.frame != self.first_frame + i as i64
                || !f.source_path.is_absolute()
                || f.source_path.to_str().is_none_or(|v| v.len() > 4096)
                || f.bytes != bytes
                || !hash_ok(&f.sha256)
                || !names.insert(&f.source_path)
            {
                return err("reviewed native volume requires contiguous exact source field frames, distinct absolute paths, complete byte count and SHA256");
            }
        }
        Ok(())
    }
    fn descriptor(&self) -> Vec<u8> {
        // Portable canonical configuration bytes. Bound actual camera ray
        // geometry, field indexing/units, linear basis and native white.
        let mut d = b"KDVOL001/camera-grid-config\0".to_vec();
        for v in [
            self.width,
            self.height,
            self.camera_slope_shift,
            self.grid.position_shift,
        ]
        .into_iter()
        .chain(self.grid.dimensions)
        {
            d.extend(v.to_le_bytes());
        }
        for v in self.grid.origin_ticks {
            d.extend(v.to_le_bytes());
        }
        for v in self.grid.cell_ticks {
            d.extend(v.to_le_bytes());
        }
        d.extend((self.gamut as u32).to_le_bytes());
        d.extend((self.reference_white_nits as f32).to_le_bytes());
        d
    }
    fn field_header(&self, f: &FieldJob, config_id: &str) -> Res<Vec<u8>> {
        let mut h = MAGIC_FIELD.to_vec();
        for n in self.grid.dimensions {
            h.extend(n.to_le_bytes());
        }
        h.extend(i32::try_from(f.frame)?.to_le_bytes());
        h.extend(i32::try_from(self.rate.num)?.to_le_bytes());
        h.extend(i32::try_from(self.rate.den)?.to_le_bytes());
        for i in (0..64).step_by(2) {
            h.push(u8::from_str_radix(&config_id[i..i + 2], 16)?);
        }
        debug_assert_eq!(h.len(), HEADER);
        Ok(h)
    }
}
#[derive(Clone, Copy)]
struct Cell {
    // Independent general A and component RGB extinction per metre.
    sigma: [f32; 4],
    // Signed scene-linear emitted radiance per physical metre.
    j: [f32; 3],
}
impl Cell {
    fn empty(self) -> bool {
        self.sigma.into_iter().all(|v| v == 0.) && self.j.into_iter().all(|v| v == 0.)
    }
}
struct FieldPin {
    job: FieldJob,
    canonical: PathBuf,
    stamp: std::fs::Metadata,
}
fn load_field(
    q: &VolumeRequest,
    f: &FieldJob,
    config_id: &str,
    physical: &mut PhysicalOriginals,
    unique: &mut BTreeSet<PathBuf>,
) -> Res<(Vec<Cell>, FieldPin)> {
    let canonical = canonical_regular(&f.source_path)?;
    if !unique.insert(canonical.clone()) {
        return err("reviewed volume reuses a canonical original field");
    }
    physical.admit(&f.source_path)?;
    // Immutable in-memory original from the exact actual bytes consumed,
    // not a later path reopen or ad hoc inferred field. Never read all
    // frames at once.
    let file = open_regular(&f.source_path)?;
    physical.verify_handle(&f.source_path, &file)?;
    let stamp = regular_handle_metadata(&file)?;
    if stamp.len() != f.bytes {
        return err("reviewed native volume field byte count mismatch");
    }
    let mut stream = BufReader::new(file);
    let mut hash = Sha256::new();
    let mut h = [0; HEADER];
    stream.read_exact(&mut h)?;
    if h.as_slice() != q.field_header(f, config_id)?.as_slice() {
        return err(
            "reviewed volume native field header/configuration, frame or rational clock mismatch",
        );
    }
    hash.update(&h);
    let mut cells = Vec::with_capacity(q.grid.count());
    for n in 0..q.grid.count() {
        if n % 512 == 0 {
            crate::guard::check();
        }
        let mut raw = [0u8; STRIDE];
        stream.read_exact(&mut raw)?;
        hash.update(&raw);
        let words: [f32; 7] =
            std::array::from_fn(|k| f32::from_le_bytes(raw[k * 4..k * 4 + 4].try_into().unwrap()));
        if words.iter().any(|v| !v.is_finite()) || words[..4].iter().any(|v| *v < 0. || *v > 1e4) {
            return err("reviewed field requires complete finite nonnegative general/RGB extinction <=10000 per metre and finite signed RGB emission");
        }
        cells.push(Cell {
            sigma: words[..4].try_into().unwrap(),
            j: words[4..].try_into().unwrap(),
        });
    }
    if stream.read(&mut [0])? != 0
        || hash.finish_hex() != f.sha256
        || !same_stamp(&stamp, &regular_handle_metadata(stream.get_ref())?)
    {
        return err("reviewed volume field actual bytes changed or SHA256 mismatch");
    }
    physical.verify(&f.source_path)?;
    Ok((
        cells,
        FieldPin {
            job: f.clone(),
            canonical,
            stamp,
        },
    ))
}
impl FieldPin {
    fn verify(&self, physical: &PhysicalOriginals) -> Res<()> {
        let (now, hash) =
            digest_file_checked(&self.job.source_path, Some(self.job.bytes), |file| {
                physical.verify_handle(&self.job.source_path, file)
            })?;
        if canonical_regular(&self.job.source_path)? != self.canonical
            || hash != self.job.sha256
            || !same_stamp(&self.stamp, &now)
        {
            return err("reviewed volume original field changed before publication");
        }
        Ok(())
    }
}

// All exact rational values express camera-axial Z in dyadic grid ticks.
// Bounds ensure n <= 2^36, d <= 65536; comparisons and exact midpoint
// rounding use i128, with no floating DDA accumulated boundary error.
#[derive(Clone, Copy, Debug, Eq)]
struct Depth {
    n: i64,
    d: i64,
}
impl Depth {
    fn new(n: i64, d: i64) -> Self {
        debug_assert_ne!(d, 0);
        if d < 0 {
            Self { n: -n, d: -d }
        } else {
            Self { n, d }
        }
    }
    fn cmp_power(self, power: i32, grid_shift: u32) -> std::cmp::Ordering {
        let shift = power + grid_shift as i32;
        let (n, d) = (i128::from(self.n), i128::from(self.d));
        if shift >= 0 {
            n.cmp(&(d << shift))
        } else {
            (n << -shift).cmp(&d)
        }
    }
    fn world(self, grid_shift: u32) -> f64 {
        self.n as f64 / (self.d as f64 * (1u64 << grid_shift) as f64)
    }
    fn native(self, grid_shift: u32) -> Res<f32> {
        if self.n <= 0 {
            return err("reviewed deep volume depth must be positive");
        }
        let mut e = self.world(grid_shift).log2().floor() as i32;
        while self.cmp_power(e, grid_shift).is_lt() {
            e -= 1;
        }
        while !self.cmp_power(e + 1, grid_shift).is_lt() {
            e += 1;
        }
        // All actual admitted positive axial depths remain normal.
        if !(-126..=127).contains(&e) {
            return err("reviewed deep volume depth outside native normal FLOAT");
        }
        let shift = 23 - e - grid_shift as i32;
        let (mut n, mut d) = (i128::from(self.n), i128::from(self.d));
        if shift >= 0 {
            n <<= shift;
        } else {
            d <<= -shift;
        }
        let mut mant = n / d;
        let rem = n % d;
        if 2 * rem > d || (2 * rem == d && mant & 1 != 0) {
            mant += 1;
        }
        if mant == (1 << 24) {
            mant >>= 1;
            e += 1;
        }
        if !(1 << 23..1 << 24).contains(&mant) || e > 127 {
            return err("reviewed deep volume invalid native depth rounding");
        }
        Ok(f32::from_bits(
            ((e + 127) as u32) << 23 | (mant as u32 & 0x7fffff),
        ))
    }
    fn span(self, b: Self, grid_shift: u32) -> f64 {
        let n = i128::from(b.n) * i128::from(self.d) - i128::from(self.n) * i128::from(b.d);
        let d = i128::from(self.d) * i128::from(b.d) * (1i128 << grid_shift);
        n as f64 / d as f64
    }
}
impl PartialEq for Depth {
    fn eq(&self, b: &Self) -> bool {
        self.cmp(b).is_eq()
    }
}
impl PartialOrd for Depth {
    fn partial_cmp(&self, b: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(b))
    }
}
impl Ord for Depth {
    fn cmp(&self, b: &Self) -> std::cmp::Ordering {
        (i128::from(self.n) * i128::from(b.d)).cmp(&(i128::from(b.n) * i128::from(self.d)))
    }
}
struct Ray {
    numer: [i64; 3],
    den: i64,
}
impl Ray {
    fn new(q: &VolumeRequest, x: usize, y: usize) -> Self {
        let den = 1i64 << q.camera_slope_shift;
        Self {
            numer: [
                2 * x as i64 + 1 - i64::from(q.width),
                i64::from(q.height) - 2 * y as i64 - 1,
                den,
            ],
            den,
        }
    }
    fn norm(&self) -> f64 {
        let x = self.numer[0] as f64 / self.den as f64;
        let y = self.numer[1] as f64 / self.den as f64;
        (1. + x * x + y * y).sqrt()
    }
    fn cross(&self, k: usize, edge: i64) -> Depth {
        Depth::new(edge * self.den, self.numer[k])
    }
    fn traverse(&self, g: &Grid, mut visit: impl FnMut(usize, Depth, Depth) -> Res<()>) -> Res<()> {
        let mut start = Depth::new(g.edge(2, 0), 1);
        let mut end = Depth::new(g.edge(2, i64::from(g.dimensions[2])), 1);
        for k in 0..2 {
            let lo = g.edge(k, 0);
            let hi = g.edge(k, i64::from(g.dimensions[k]));
            if self.numer[k] == 0 {
                if lo > 0 || hi <= 0 {
                    return Ok(());
                }
            } else {
                let a = self.cross(k, lo);
                let b = self.cross(k, hi);
                start = start.max(a.min(b));
                end = end.min(a.max(b));
            }
        }
        if start >= end {
            return Ok(());
        }
        let mut cell = [0i64; 3];
        for k in 0..3 {
            // Exact immediately-inside cell index at start, including
            // negative directions crossing a half-open boundary.
            let den = i128::from(start.d) * i128::from(self.den);
            let coord = i128::from(start.n) * i128::from(self.numer[k]);
            let rel = coord - i128::from(g.edge(k, 0)) * den;
            let step = den * i128::from(g.cell_ticks[k]);
            let mut idx = rel.div_euclid(step);
            if rel.rem_euclid(step) == 0 && self.numer[k] < 0 {
                idx -= 1;
            }
            cell[k] = i64::try_from(idx)?;
        }
        let mut here = start;
        for _ in 0..g.bound() {
            if here == end {
                return Ok(());
            }
            if (0..3).any(|k| cell[k] < 0 || cell[k] >= i64::from(g.dimensions[k])) {
                return err(
                    "reviewed volume exact ray left occupied grid before terminal boundary",
                );
            }
            let mut events = [None; 3];
            let mut next = end;
            for k in 0..3 {
                if self.numer[k] != 0 {
                    let boundary = g.edge(k, cell[k] + i64::from(self.numer[k] > 0));
                    let e = self.cross(k, boundary);
                    if e <= here {
                        return err("reviewed volume exact traverser nonpositive next interval");
                    }
                    next = next.min(e);
                    events[k] = Some(e);
                }
            }
            visit(g.index(cell), here, next)?;
            if next == end {
                return Ok(());
            }
            for k in 0..3 {
                if events[k] == Some(next) {
                    cell[k] += self.numer[k].signum();
                }
            }
            here = next;
        }
        err("reviewed volume exact voxel event limit")
    }
}
// Every admitted axial depth lies in [2^-20,2^20] metres; its
// normal native FLOAT word is an exact integer number of 2^-43 metre
// units. Compare encoded span against the original rational span without
// floating cancellation or a rounded threshold. Refuse distortion >1%,
// including surviving but grossly stretched grazing intervals.
fn encoded_span_relative_error(
    front: Depth,
    back: Depth,
    z: f32,
    zb: f32,
    grid_shift: u32,
) -> Res<f64> {
    fn units(z: f32) -> Res<i128> {
        let b = z.to_bits();
        let e = ((b >> 23) & 255) as i32 - 127;
        if !(z.is_finite() && z > 0.) || !(-20..=20).contains(&e) {
            return err(
                "reviewed volume encoded depth outside admitted exact span comparison range",
            );
        }
        Ok(i128::from((b & 0x7fffff) | (1 << 23)) << (e + 20))
    }
    let exact_n =
        i128::from(back.n) * i128::from(front.d) - i128::from(front.n) * i128::from(back.d);
    let exact_d = i128::from(front.d) * i128::from(back.d) * (1i128 << grid_shift);
    let encoded_units = units(zb)? - units(z)?;
    if exact_n <= 0 || exact_d <= 0 || encoded_units <= 0 {
        return err("reviewed volume invalid positive exact or encoded native span");
    }
    // Cross multiply in units of 2^-43 metre. Bounds: original depth
    // denominators <=2^16, grid shift <=20, native unit count <=2^63.
    // All products and the exact percentage comparison fit i128.
    let exact = exact_n
        .checked_mul(1i128 << 43)
        .ok_or("reviewed volume exact span comparison overflow")?;
    let stored = encoded_units
        .checked_mul(exact_d)
        .ok_or("reviewed volume encoded span comparison overflow")?;
    let diff = stored.abs_diff(exact);
    if diff.checked_mul(100).is_none_or(|v| v > exact as u128) {
        return err("reviewed volume native FLOAT relative depth span distortion exceeds 1%");
    }
    Ok(diff as f64 / exact as f64)
}
#[derive(Default, Serialize)]
struct Stats {
    visited_intervals: u64,
    native_records: u64,
    empty_rays: u64,
    zero_extinction_emission_components: u64,
    signed_negative_emission_components: u64,
    max_depth_abs_metres_storage_error: f64,
    max_encoded_interval_relative_span_error: f64,
    max_opacity_abs_storage_error: f64,
    max_radiance_abs_storage_error: f64,
    max_radiance_relative_storage_error: f64,
}
fn encode(
    c: Cell,
    front: Depth,
    back: Depth,
    grid_shift: u32,
    norm: f64,
    stats: &mut Stats,
) -> Res<[f32; 9]> {
    let z = front.native(grid_shift)?;
    let zb = back.native(grid_shift)?;
    if zb <= z {
        return err("reviewed volume native FLOAT endpoint collapse");
    }
    stats.max_encoded_interval_relative_span_error = stats
        .max_encoded_interval_relative_span_error
        .max(encoded_span_relative_error(front, back, z, zb, grid_shift)?);
    let length = front.span(back, grid_shift) * norm;
    if !(length.is_finite() && length > 0.) {
        return err("reviewed volume invalid physical interval length");
    }
    stats.max_depth_abs_metres_storage_error = stats
        .max_depth_abs_metres_storage_error
        .max((f64::from(z) - front.world(grid_shift)).abs())
        .max((f64::from(zb) - back.world(grid_shift)).abs());
    let mut a = [0.; 4];
    let mut color = [0.; 3];
    for i in 0..4 {
        let sigma = f64::from(c.sigma[i]);
        let tau = sigma * length;
        let opacity = if sigma == 0. { 0. } else { -(-tau).exp_m1() };
        a[i] = opacity as f32;
        if sigma > 0. && !(a[i] > 0. && a[i] < 1.) {
            return err(
                "reviewed volume positive extinction collapses to native zero or one opacity",
            );
        }
        stats.max_opacity_abs_storage_error = stats
            .max_opacity_abs_storage_error
            .max((opacity - f64::from(a[i])).abs());
        if i > 0 {
            let j = f64::from(c.j[i - 1]);
            if j < 0. {
                stats.signed_negative_emission_components += 1;
            }
            if sigma == 0. && j != 0. {
                stats.zero_extinction_emission_components += 1;
            }
            let radiance = if sigma == 0. {
                j * length
            } else {
                j * (opacity / sigma)
            };
            let word = radiance as f32;
            if !word.is_finite() || (j != 0. && word == 0.) {
                return err("reviewed volume associated emission outside representable native FLOAT radiance");
            }
            let error = (f64::from(word) - radiance).abs();
            stats.max_radiance_abs_storage_error = stats.max_radiance_abs_storage_error.max(error);
            if radiance != 0. {
                stats.max_radiance_relative_storage_error = stats
                    .max_radiance_relative_storage_error
                    .max(error / radiance.abs());
            }
            color[i - 1] = word;
        }
    }
    Ok([a[0], a[3], a[2], a[1], color[2], color[1], color[0], z, zb])
}

fn channels() -> Vec<Channel> {
    CHANS
        .into_iter()
        .map(|n| Channel {
            name: n.as_bytes().to_vec(),
            kind: 2,
            size: 4,
            p_linear: u8::from(!matches!(n, "R" | "G" | "B")),
        })
        .collect()
}
fn equal_channels(a: &[Channel], b: &[Channel]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.name == b.name && a.kind == b.kind && a.size == b.size && a.p_linear == b.p_linear
        })
}
fn layout(q: &VolumeRequest) -> Layout {
    let mut meta = Attrs::new();
    let mut attr = |n: &[u8], t: &[u8], v: Vec<u8>| {
        meta.insert(n.to_vec(), (t.to_vec(), v));
    };
    attr(b"pixelAspectRatio", b"float", 1f32.to_le_bytes().to_vec());
    attr(b"screenWindowWidth", b"float", 1f32.to_le_bytes().to_vec());
    attr(b"screenWindowCenter", b"v2f", vec![0; 8]);
    let (p, w) = crate::color::managed::chroma(q.gamut);
    attr(
        b"chromaticities",
        b"chromaticities",
        p.into_iter()
            .chain([w])
            .flatten()
            .flat_map(|v| (v as f32).to_le_bytes())
            .collect(),
    );
    attr(
        b"whiteLuminance",
        b"float",
        (q.reference_white_nits as f32).to_le_bytes().to_vec(),
    );
    attr(b"colorInteropID", b"string", COLOR_IDS[q.gamut].to_vec());
    attr(
        b"adoptedNeutral",
        b"v2f",
        w.into_iter()
            .flat_map(|v| (v as f32).to_le_bytes())
            .collect(),
    );
    let ocio = [
        b"Linear Rec.709".as_slice(),
        b"Linear Rec.2020",
        b"Linear P3-D65",
        b"ACEScg",
        b"ACES2065-1",
    ];
    attr(b"ocioColorSpace", b"string", ocio[q.gamut].to_vec());
    let d = [0, 0, q.width as i32 - 1, q.height as i32 - 1];
    Layout {
        data: d,
        display: d,
        meta,
        w: q.width as usize,
        h: q.height as usize,
    }
}
fn headers(q: &VolumeRequest, l: &Layout, frame: i64) -> Res<Attrs> {
    let mut a = l.meta.clone();
    for (n, v) in [
        (b"kimoPlateFrame".as_slice(), frame),
        (b"kimoPlateRateNum", q.rate.num),
        (b"kimoPlateRateDen", q.rate.den),
    ] {
        a.insert(
            n.to_vec(),
            (b"int".to_vec(), i32::try_from(v)?.to_le_bytes().to_vec()),
        );
    }
    let mut rate = i32::try_from(q.rate.num)?.to_le_bytes().to_vec();
    rate.extend(u32::try_from(q.rate.den)?.to_le_bytes());
    a.insert(b"framesPerSecond".to_vec(), (b"rational".to_vec(), rate));
    a.insert(
        super::super::super::chromatic::TAG.to_vec(),
        (
            b"string".to_vec(),
            super::super::super::chromatic::PROFILE.to_vec(),
        ),
    );
    a.insert(
        b"kimoAlphaMode".to_vec(),
        (b"string".to_vec(), b"component_associated".to_vec()),
    );
    // Exact sorted non-overlapping encoded original intervals, no point samples.
    a.insert(
        b"deepImageState".to_vec(),
        (b"deepImageState".to_vec(), vec![3]),
    );
    Ok(a)
}
struct Ledger {
    counts: Sha256,
    words: Vec<Sha256>,
    samples: u64,
}
impl Ledger {
    fn new() -> Self {
        Self {
            counts: Sha256::new(),
            words: CHANS.iter().map(|_| Sha256::new()).collect(),
            samples: 0,
        }
    }
    fn row(&mut self, r: &RawRow) -> Res<()> {
        let mut prev = 0;
        for &end in &r.ends {
            let n = end
                .checked_sub(prev)
                .filter(|v| *v <= PER_PIXEL)
                .ok_or("invalid generated native deep sample count")?;
            self.counts.update(&u32::try_from(n)?.to_le_bytes());
            prev = end;
        }
        self.samples += r.n() as u64;
        if r.planes.len() != CHANS.len() {
            return err("invalid generated native deep channel planes");
        }
        for (h, p) in self.words.iter_mut().zip(&r.planes) {
            if p.len() != r.n() * 4 {
                return err("invalid generated native deep word count");
            }
            h.update(p);
        }
        Ok(())
    }
    fn finish(self) -> Value {
        json!({"samples":self.samples,"sample_count_u32le_sha256":self.counts.finish_hex(),
            "native_planes_sha256":CHANS.into_iter().zip(self.words).map(|(n,h)|(n,h.finish_hex())).collect::<BTreeMap<_,_>>()})
    }
}
fn verify_tree(stage: &Stage, files: &[(PathBuf, u64, String)]) -> Res<()> {
    let check = |p: &Path, dir: bool| -> Res<()> {
        let m = std::fs::symlink_metadata(p)?;
        if m.file_type().is_symlink() || (if dir { !m.is_dir() } else { !m.is_file() }) {
            return err("reviewed volume staged member is not an actual expected file/directory");
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                return err("reviewed volume stage refuses reparse member");
            }
        }
        Ok(())
    };
    check(&stage.dir, true)?;
    let mut expect = files
        .iter()
        .map(|(p, _, _)| p.file_name().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    if expect.len() != files.len() {
        return err("reviewed volume duplicate staged member");
    }
    for entry in std::fs::read_dir(&stage.dir)? {
        crate::guard::check();
        let e = entry?;
        if !expect.remove(&e.file_name()) {
            return err("reviewed volume stage unexpected member");
        }
        check(&e.path(), false)?;
    }
    if !expect.is_empty() {
        return err("reviewed volume stage missing expected member");
    }
    Ok(())
}
pub(super) fn run(a: &Value) -> Res<Value> {
    let q: VolumeRequest = serde_json::from_value(a.clone())?;
    q.admit()?;
    let limits = crate::resource_limits::current();
    let available = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64)
        .checked_sub(WORK_MEMORY)
        .ok_or("insufficient reviewed volume memory")?;
    let row_bound = q.width as usize * q.grid.bound() * 36;
    let cell_memory = q.grid.count() as u64 * std::mem::size_of::<Cell>() as u64;
    // Conservative independent row, compressed writer/reader and field memory.
    let planned = cell_memory + row_bound as u64 * 5 + (8 << 20);
    if planned > available {
        return err("reviewed volume field/row/writer memory limit");
    }
    crate::resource_limits::reserve(usize::try_from(WORK_MEMORY + planned)?)?;
    let config_id = sha256_hex(&q.descriptor());
    let stage = Stage::new(&q.output_dir)?;
    let layout = layout(&q);
    let channels = channels();
    let mut physical = PhysicalOriginals::default();
    let mut seen = BTreeSet::new();
    let mut pins = Vec::new();
    let mut receipts = Vec::new();
    let mut proof = Vec::new();
    let mut files = Vec::new();
    let mut sample_budget = limits.max_samples.min(MAX_SAMPLES).min(MAX_OUTPUT / 36);
    let mut encoded_budget = MAX_OUTPUT;
    for job in &q.frames {
        crate::guard::check();
        let (field, pin) = load_field(&q, job, &config_id, &mut physical, &mut seen)?;
        let header = headers(&q, &layout, job.frame)?;
        let name = format!("frame_{:08}.exr", job.frame);
        let path = stage.dir.join(&name);
        let mut wr = RawWriter::create(
            path.to_str().ok_or("invalid reviewed volume output path")?,
            &layout,
            &channels,
            header.clone(),
            None,
            0,
            row_bound,
            q.compression,
        )?;
        let mut audit = Ledger::new();
        let mut stats = Stats::default();
        for y in 0..layout.h {
            crate::guard::check();
            let mut r = RawRow::empty(layout.w, channels.len());
            for x in 0..layout.w {
                if x % 32 == 0 {
                    crate::guard::check();
                }
                let ray = Ray::new(&q, x, y);
                let norm = ray.norm();
                let before = r.n();
                // RawRow::n uses the last completed pixel end; count the
                // new samples by native plane length during this pixel.
                let mut previous_back = None::<f32>;
                ray.traverse(&q.grid, |i, front, back| {
                    stats.visited_intervals += 1;
                    let c = field[i];
                    if c.empty() {
                        return Ok(());
                    }
                    sample_budget = sample_budget
                        .checked_sub(1)
                        .ok_or("reviewed volume native record budget exceeded")?;
                    let words = encode(c, front, back, q.grid.position_shift, norm, &mut stats)?;
                    if previous_back.is_some_and(|v| words[7] < v) {
                        return err("reviewed volume native encoded intervals overlap");
                    }
                    previous_back = Some(words[8]);
                    for (word, p) in words.into_iter().zip(&mut r.planes) {
                        p.extend(word.to_le_bytes());
                    }
                    stats.native_records += 1;
                    Ok(())
                })?;
                let after = r.planes[0].len() / 4;
                if after == before {
                    stats.empty_rays += 1;
                }
                if after - before > PER_PIXEL {
                    return err("reviewed volume per-ray native records limit");
                }
                r.ends.push(after);
            }
            audit.row(&r)?;
            wr.row(r)?;
        }
        wr.finish()?;
        drop(field);
        let want = audit.finish();
        let declared = stats.native_records;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)?
            .sync_all()?;
        let (stamp, sha) = digest_file(&path, None)?;
        encoded_budget = encoded_budget
            .checked_sub(stamp.len())
            .ok_or("reviewed volume total encoded EXR byte limit")?;
        let mut rd = super::super::delivery::open(
            &path,
            None,
            available,
            declared.max(1),
            limits.max_pixels,
        )?;
        if rd.source.lay != layout
            || !equal_channels(&channels, &rd.output_channels)
            || rd.source.declared_samples() != declared
            || rd.source.declared_bytes() != declared * 36
            || header.iter().any(|(k, v)| rd.attrs.get(k) != Some(v))
        {
            return err(
                "reviewed volume native EXR header, layout, channels or counts changed on reopen",
            );
        }
        let mut got = Ledger::new();
        for y in 0..layout.h {
            crate::guard::check();
            super::super::delivery::reserve_row(&rd, y, 0, available)?;
            got.row(&rd.row(y)?)?;
        }
        rd.source.unchanged()?;
        let got = got.finish();
        if got != want {
            return err("reviewed volume reopened native sample count/word mismatch");
        }
        drop(rd);
        let (now, h) = digest_file(&path, Some(stamp.len()))?;
        if h != sha || !same_stamp(&now, &stamp) {
            return err("reviewed volume native EXR changed during reopen");
        }
        pin.verify(&physical)?;
        physical.verify(&job.source_path)?;
        receipts.push(json!({"frame":job.frame,"file":name,"bytes":stamp.len(),"sha256":sha}));
        proof.push(json!({"frame":job.frame,"source":job,"generated_native_raw":want,"reopened_native_raw":got,"stats":stats}));
        pins.push(pin);
        files.push((path, stamp.len(), sha));
    }
    let m = json!({"schema":SCHEMA,"kind":"generated_native_chromatic_deep_volume","width":q.width,"height":q.height,
        "first_frame":q.first_frame,"rate":{"num":q.rate.num,"den":q.rate.den},"gamut":q.gamut,
        "reference_white_nits":q.reference_white_nits,"association":"component_associated_scene_linear",
        "overlap_model":"homogeneous_optical_depth","coincident_points":"simultaneous_optical_samples",
        "camera_grid_config_sha256":config_id,"frames":receipts});
    let p = json!({"model":MODEL,"camera_model":CAMERA,"camera_grid_config_sha256":config_id,
        "grid":q.grid,"camera_slope_shift":q.camera_slope_shift,"source_field_encoding":"KDVOL001 little-endian float32 x-fastest sigmaA,sigmaR,sigmaG,sigmaB,jR,jG,jB per metre",
        "scope":"unculled independently emitted and absorbed homogeneous voxel intervals in camera-axial depth; no geometry, lighting/scatter inference, camera plate, flatten or OpenVDB ingestion",
        "quantization_policy":"Exact rational boundaries rounded to nearest-even native FLOAT, reject positive endpoint collapse, exact rational relative encoded depth span distortion >1%, positive extinction stored zero/one, and unrepresentable emission. Optical path length before encoding uses camera ray norm. Stats measure native storage discrepancy against binary64 optical evaluation; not exact continuous recomposition after arbitrary interval splits.",
        "original_fields_exact_actual_byte_hash":true,"native_generated_count_and_words_reopened":true,
        "source_physical_identity_verified":true,"unculled":true,"frames":proof});
    for (name, v) in [("manifest.json", &m), ("provenance.json", &p)] {
        let path = stage.dir.join(name);
        let (n, h) = json_file(&path, v)?;
        files.push((path, n, h));
    }
    physical.verify_all()?;
    for pin in &pins {
        crate::guard::check();
        pin.verify(&physical)?;
    }
    physical.verify_all()?;
    verify_tree(&stage, &files)?;
    for (path, n, h) in &files {
        crate::guard::check();
        if digest_file(path, Some(*n))?.1 != *h {
            return err("reviewed volume staged native/receipt SHA changed before publication");
        }
    }
    publish::sync_dir(&stage.dir)?;
    verify_tree(&stage, &files)?;
    let dest = stage.dest.clone();
    let parent_synced = stage.commit()?;
    Ok(
        json!({"package":{"directory":dest,"manifest":m,"manifest_sha256":files[files.len()-2].2,
        "provenance_sha256":files[files.len()-1].2,"parent_directory_synced":parent_synced},"proof":p}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn surviving_native_grazing_interval_rejects_severe_span_distortion() {
        let a = Depth::new(701923328, 979);
        let b = Depth::new(648866816, 905);
        let z = a.native(0).unwrap();
        let zb = b.native(0).unwrap();
        assert_eq!(z, 716979.875);
        assert_eq!(zb, 716979.9375);
        assert!((b.world(0) - a.world(0)) > 0.00115 && (b.world(0) - a.world(0)) < 0.00116);
        assert!(encoded_span_relative_error(a, b, z, zb, 0)
            .unwrap_err()
            .to_string()
            .contains("relative depth span distortion exceeds 1%"));
        // Exact threshold: a true interval length 100 and stored span
        // 101 is exactly 1% and accepted. The next native word exceeds it.
        let a = Depth::new(1, 1);
        let b = Depth::new(101, 1);
        assert_eq!(
            encoded_span_relative_error(a, b, 1., 102., 0).unwrap(),
            0.01
        );
        assert!(
            encoded_span_relative_error(a, b, 1., f32::from_bits(102f32.to_bits() + 1), 0).is_err()
        );
        // Exact unchanged native span.
        assert_eq!(
            encoded_span_relative_error(Depth::new(1, 1), Depth::new(101, 1), 1., 101., 0).unwrap(),
            0.
        );
    }
    #[test]
    #[cfg(any(unix, windows))]
    fn physical_original_final_fingerprint_rejects_actual_equal_byte_wrong_handle() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "kimo-volume-fingerprint-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        struct Clean(PathBuf);
        impl Drop for Clean {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _clear = Clean(root.clone());
        let a = root.join("original.kdvol");
        let b = root.join("copy.kdvol");
        std::fs::write(&a, b"same exact original bytes").unwrap();
        std::fs::copy(&a, &b).unwrap();
        let mut physical = PhysicalOriginals::default();
        physical.admit(&a).unwrap();
        let good = digest_file_checked(&a, None, |f| physical.verify_handle(&a, f)).unwrap();
        assert_eq!(
            good.1,
            crate::deps::sha256_hex(b"same exact original bytes")
        );
        assert!(
            digest_file_checked(&b, None, |f| physical.verify_handle(&a, f))
                .unwrap_err()
                .to_string()
                .contains("consumed handle identity changed")
        );
    }
    #[test]
    fn exact_grid_ties_parallel_half_open_and_oblique_lengths() {
        let grid = Grid {
            dimensions: [2, 2, 2],
            origin_ticks: [-2, -2, 2],
            cell_ticks: [2, 2, 2],
            position_shift: 0,
        };
        let mut r = Vec::new();
        Ray {
            numer: [0, 0, 4],
            den: 4,
        }
        .traverse(&grid, |i, a, b| {
            r.push((i, a, b));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            r,
            vec![
                (3, Depth::new(2, 1), Depth::new(4, 1)),
                (7, Depth::new(4, 1), Depth::new(6, 1))
            ]
        );
        // Negative x/y crossing the center and terminal together; no zero
        // length tangent or duplicate sample on coincident boundaries.
        let mut rows = Vec::new();
        Ray {
            numer: [-1, -1, 2],
            den: 2,
        }
        .traverse(&grid, |i, a, b| {
            rows.push((i, a, b));
            Ok(())
        })
        .unwrap();
        assert_eq!(rows, vec![(0, Depth::new(2, 1), Depth::new(4, 1))]);
        assert_eq!(
            Depth::new(1, 3).native(0).unwrap().to_bits(),
            (1f32 / 3.).to_bits()
        );
        let a = Depth::new((1 << 24) + 1, 1 << 24);
        assert_eq!(a.native(0).unwrap(), 1.);
        let b = Depth::new((1 << 24) + 3, 1 << 24);
        assert_eq!(b.native(0).unwrap().to_bits(), 1f32.to_bits() + 2);
        let mut st = Stats::default();
        let a = encode(
            Cell {
                sigma: [0.25, 0., 0.5, 1.],
                j: [2., -3., 4.],
            },
            Depth::new(2, 1),
            Depth::new(3, 1),
            0,
            1.25,
            &mut st,
        )
        .unwrap();
        assert_eq!(a[6], 2.5);
        assert_eq!(a[3], 0.);
        assert_eq!(a[5], (-3f64 * (-(-0.625f64).exp_m1()) / 0.5) as f32);
        assert_eq!(st.zero_extinction_emission_components, 1);
        assert_eq!(st.signed_negative_emission_components, 1);
        assert!(encode(
            Cell {
                sigma: [10000.; 4],
                j: [1.; 3]
            },
            Depth::new(2, 1),
            Depth::new(3, 1),
            0,
            1.,
            &mut st
        )
        .is_err());
    }
}
