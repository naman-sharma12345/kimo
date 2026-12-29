//! Reviewed ordered component-associated flat OVER. Strictly consumes the
//! lossless single-scanline-part profile emitted by flatten_deep_chromatic.
//! No scalar alpha, no image-space resampling, no color basis conversion.
use super::super::super::transform;
use super::super::flat_aov::{FlatAovChannel, FlatAovWriter};
use super::chromatic::{OUTPUT, PROFILE, TAG};
use super::*;
use crate::deps::Sha256;

const MAX_PLATES: usize = 8;
const MAX_INPUT_BYTES: u64 = 4 << 30;
const MAX_VISITS: u64 = 64_000_000;
pub(super) const ALPHA_TAG: &[u8] = b"kimoAlphaMode";
pub(super) const ALPHA_VALUE: &[u8] = b"component_associated";
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plate {
    source_path: PathBuf,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    plates: Vec<Plate>,
    path: PathBuf,
}
pub(super) fn hash_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
pub(super) fn path_ok(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exr"))
}
fn plain_regular(meta: Metadata) -> Res<Metadata> {
    if !meta.is_file() || meta.file_type().is_symlink() {
        return err("reviewed chromatic input must be a regular nonsymlink file");
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return err("reviewed chromatic input refuses reparse-point files");
        }
    }
    Ok(meta)
}
pub(super) fn regular_path_metadata(path: &Path) -> Res<Metadata> {
    plain_regular(std::fs::symlink_metadata(path)?)
}
pub(super) fn regular_handle_metadata(file: &File) -> Res<Metadata> {
    plain_regular(file.metadata()?)
}
/// Reject a link/reparse file before resolving or opening it. Canonical
/// paths can traverse caller-selected directory roots, but the actual input
/// name must represent a regular file, not a linked file target.
pub(super) fn canonical_regular(path: &Path) -> Res<PathBuf> {
    let before = regular_path_metadata(path)?;
    let resolved = path.canonicalize()?;
    if !same_stamp(&before, &regular_path_metadata(path)?)
        || !same_stamp(&before, &regular_path_metadata(&resolved)?)
    {
        return err("reviewed chromatic input changed during path resolution");
    }
    Ok(resolved)
}
pub(super) fn open_regular(path: &Path) -> Res<File> {
    let before = regular_path_metadata(path)?;
    // A stat check alone cannot stop a swapped-in Unix FIFO from blocking
    // or a swapped-in Windows file reparse object from being followed.
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path)?;
    if !same_stamp(&before, &regular_handle_metadata(&file)?)
        || !same_stamp(&before, &regular_path_metadata(path)?)
    {
        return err("reviewed chromatic input changed while opening file");
    }
    Ok(file)
}
pub(super) fn same_stamp(a: &Metadata, b: &Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}
/// Hash the ACTUAL sequential bytes consumed, including header, offsets,
/// each image row and all padding permitted by this profile (none).
struct CheckedRead {
    input: BufReader<File>,
    hash: Sha256,
    pos: u64,
}
impl Read for CheckedRead {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.input.read(b)?;
        self.hash.update(&b[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}
pub(super) struct Input {
    path: PathBuf,
    expected_sha: String,
    pub(super) stamp: Metadata,
    stream: CheckedRead,
    pub(super) layout: Layout,
    row_bytes: usize,
}
fn channels_exact(attrs: &Attrs) -> Res<()> {
    let (ty, list) = attrs
        .get(b"channels".as_slice())
        .ok_or("missing chromatic flat channels")?;
    if ty != b"chlist" {
        return err("invalid chromatic flat channel declaration");
    }
    let mut p = list.as_slice();
    for name in OUTPUT {
        if cstring(&mut p, 255)? != name.as_bytes() || i32::from_le_bytes(bytes(&mut p)?) != 2 {
            return err("chromatic OVER requires exactly ordered FLOAT A/AB/AG/AR/B/G/R");
        }
        let flags = bytes::<4>(&mut p)?;
        if flags != [u8::from(name.starts_with("A")), 0, 0, 0]
            || i32::from_le_bytes(bytes(&mut p)?) != 1
            || i32::from_le_bytes(bytes(&mut p)?) != 1
        {
            return err("chromatic OVER requires canonical native pLinear flags and unit sampling");
        }
    }
    if p != [0] {
        return err("chromatic OVER does not accept extra, missing or duplicate channels");
    }
    Ok(())
}
fn string_attr(attrs: &Attrs, key: &[u8], value: &[u8]) -> bool {
    attrs
        .get(key)
        .is_some_and(|(t, v)| t == b"string" && v == value)
}
/// Bounded raw header reader for single flat EXR inputs. W22 still admits
/// only its exact uncompressed scanline transport; finishing may inspect a
/// reviewed ordinary tiled/lossless backdrop header before using the existing
/// native verified-sequence decoder for its actual pixels.
pub(super) fn read_single_flat_header(input: &mut impl Read, allow_tiles: bool) -> Res<Attrs> {
    if bytes::<4>(input)? != MAGIC {
        return err("reviewed flat input is not an OpenEXR");
    }
    let version = u32::from_le_bytes(bytes(input)?);
    if !matches!(version, 2 | 0x402) && !(allow_tiles && matches!(version, 0x202 | 0x602)) {
        return err("reviewed flat input requires one v2 scanline (or explicitly admitted one-level tiled) part");
    }
    let mut attrs = Attrs::new();
    let mut hdr = input.take(HEADER_MAX as u64);
    loop {
        let name = cstring(&mut hdr, 255)?;
        if name.is_empty() {
            break;
        }
        let ty = cstring(&mut hdr, 255)?;
        let n = u32::from_le_bytes(bytes(&mut hdr)?) as usize;
        if n > hdr.limit() as usize || attrs.len() >= 256 {
            return err("reviewed flat header exceeds bounds");
        }
        let mut value = vec![0; n];
        hdr.read_exact(&mut value)?;
        if attrs.insert(name, (ty, value)).is_some() {
            return err("duplicate reviewed flat header attribute");
        }
    }
    Ok(attrs)
}
impl Input {
    pub(super) fn open(path: PathBuf, expected_sha: String, max_pixels: u64) -> Res<Self> {
        let file = open_regular(&path)?;
        let stamp = regular_handle_metadata(&file)?;
        if stamp.len() == 0 || stamp.len() > MAX_INPUT_BYTES {
            return err("chromatic source file exceeds byte bound");
        }
        let mut stream = CheckedRead {
            input: BufReader::new(file),
            hash: Sha256::new(),
            pos: 0,
        };
        let attrs = read_single_flat_header(&mut stream, false)?;
        if !string_attr(&attrs, TAG, PROFILE) || !string_attr(&attrs, ALPHA_TAG, ALPHA_VALUE) {
            return err("chromatic OVER requires the explicit Kimo component-associated scene-linear profile tags");
        }
        if fixed(&attrs, b"compression", b"compression", 1)? != [0]
            || fixed(&attrs, b"lineOrder", b"lineOrder", 1)? != [0]
        {
            return err(
                "chromatic OVER currently requires uncompressed increasing-Y native scanlines",
            );
        }
        if attrs.contains_key(b"type".as_slice()) && !string_attr(&attrs, b"type", b"scanlineimage")
        {
            return err("chromatic OVER selected image is not a flat scanline part");
        }
        channels_exact(&attrs)?;
        let (data, w, h) = geom(fixed(&attrs, b"dataWindow", b"box2i", 16)?, max_pixels)?;
        let (display, _, _) = geom(fixed(&attrs, b"displayWindow", b"box2i", 16)?, max_pixels)?;
        if attrs.contains_key(b"chunkCount".as_slice())
            && fixed(&attrs, b"chunkCount", b"int", 4)? != (h as i32).to_le_bytes()
        {
            return err("chromatic flat chunk count disagrees with registered raster");
        }
        let layout = registered_layout(&attrs, data, display, w, h)?;
        // Different tagged scene-linear coordinate bases cannot be combined
        // component by component. Explicitly require a recognized basis on
        // EVERY source (never invent a basis from absent metadata).
        let known = matches!(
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
        );
        if !known {
            return err("chromatic OVER requires an explicitly declared supported scene-linear Color Interop ID");
        }
        transform::verify_contribution_linear(&layout, None)?;
        // Refuse hidden structural/projection/utility tags this handoff does
        // not preserve. The native writer emits exactly these known fields.
        for key in attrs.keys() {
            if !layout.meta.contains_key(key)
                && ![
                    b"channels".as_slice(),
                    b"dataWindow",
                    b"displayWindow",
                    b"compression",
                    b"lineOrder",
                    b"type",
                    b"chunkCount",
                    TAG,
                    ALPHA_TAG,
                ]
                .contains(&key.as_slice())
            {
                return err("chromatic OVER source has unsupported extra header metadata");
            }
        }
        let row_bytes = w
            .checked_mul(28)
            .ok_or("chromatic flat row byte overflow")?;
        let stride = row_bytes as u64 + 8;
        let first = stream
            .pos
            .checked_add(h as u64 * 8)
            .ok_or("chromatic flat offset overflow")?;
        let end = first
            .checked_add(h as u64 * stride)
            .ok_or("chromatic flat file size overflow")?;
        if end != stamp.len() {
            return err("chromatic flat source must contain exactly one complete contiguous native scanline payload");
        }
        for y in 0..h {
            if y % 256 == 0 {
                crate::guard::check();
            }
            if u64::from_le_bytes(bytes(&mut stream)?) != first + y as u64 * stride {
                return err(
                    "chromatic flat scanline offset table is not exact increasing native order",
                );
            }
        }
        Ok(Self {
            path,
            expected_sha,
            stamp,
            stream,
            layout,
            row_bytes,
        })
    }
    pub(super) fn row(&mut self, y: usize, buffer: &mut Vec<u8>) -> Res<()> {
        let absolute = self.layout.data[1]
            .checked_add(i32::try_from(y)?)
            .ok_or("chromatic flat Y overflow")?;
        if i32::from_le_bytes(bytes(&mut self.stream)?) != absolute
            || u32::from_le_bytes(bytes(&mut self.stream)?) as usize != self.row_bytes
        {
            return err(
                "chromatic flat scanline coordinate or payload bytes do not match registered row",
            );
        }
        buffer.resize(self.row_bytes, 0);
        self.stream.read_exact(buffer)?;
        Ok(())
    }
    pub(super) fn finish(mut self) -> Res<()> {
        if self.stream.pos != self.stamp.len() || self.stream.read(&mut [0u8; 1])? != 0 {
            return err("chromatic input payload did not consume exact reviewed file");
        }
        if !same_stamp(
            &self.stamp,
            &regular_handle_metadata(self.stream.input.get_ref())?,
        ) || self.stream.hash.finish_hex() != self.expected_sha
        {
            return err("chromatic input consumed bytes disagree with reviewed SHA256");
        }
        // Recheck current original path bytes, uncached, before publication.
        // The first digest protected exactly the data actually composited;
        // this second one detects a persistent same-stat replacement of path.
        let (now, sha) = digest_file(&self.path, Some(self.stamp.len()))?;
        if !same_stamp(&self.stamp, &now) || sha != self.expected_sha {
            return err("chromatic original changed during compositing");
        }
        Ok(())
    }
}
pub(super) fn digest_file(path: &Path, expected_bytes: Option<u64>) -> Res<(Metadata, String)> {
    digest_file_checked(path, expected_bytes, |_| Ok(()))
}
/// Opt-in actual handle identity binding: the caller's guard runs on the
/// same safe regular File that this fingerprint subsequently streams.
pub(super) fn digest_file_checked(
    path: &Path,
    expected_bytes: Option<u64>,
    check_handle: impl FnOnce(&File) -> Res<()>,
) -> Res<(Metadata, String)> {
    let mut file = open_regular(path)?;
    check_handle(&file)?;
    let stamp = regular_handle_metadata(&file)?;
    if expected_bytes.is_some_and(|n| n != stamp.len()) || stamp.len() > MAX_INPUT_BYTES {
        return err("chromatic reviewed file length changed or exceeds limit");
    }
    let mut remaining = stamp.len();
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    while remaining > 0 {
        crate::guard::check();
        let n = file.read(&mut buf[..remaining.min(1 << 20) as usize])?;
        if n == 0 {
            return err("chromatic file truncated during full verification");
        }
        hash.update(&buf[..n]);
        remaining -= n as u64;
    }
    if file.read(&mut [0u8; 1])? != 0
        || !same_stamp(&stamp, &regular_handle_metadata(&file)?)
        || !same_stamp(&stamp, &regular_path_metadata(path)?)
    {
        return err("chromatic file changed during full verification");
    }
    Ok((stamp, hash.finish_hex()))
}

#[derive(Clone, Copy, Default)]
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
    fn get(self) -> f64 {
        self.hi + self.lo
    }
}
struct Pixel {
    sums: [Sum; 7],
    trans: [f64; 4],
}
impl Default for Pixel {
    fn default() -> Self {
        Self {
            sums: [Sum::default(); 7],
            trans: [1.; 4],
        }
    }
}
impl Pixel {
    fn over(&mut self, values: [f32; 7]) -> Res<()> {
        if values.iter().any(|v| !v.is_finite())
            || values[..4].iter().any(|v| !(0. ..=1.).contains(v))
        {
            return err(
                "chromatic OVER requires finite original associated RGB and every opacity in [0,1]",
            );
        }
        // A,AB,AG,AR,B,G,R: component transmittances address B/G/R in
        // matching order. General A remains independent of all color.
        for (c, &v) in values[4..].iter().enumerate() {
            self.sums[c + 4].add(self.trans[c + 1] * f64::from(v));
        }
        for (i, &v) in values[..4].iter().enumerate() {
            let a = f64::from(v);
            // Accumulate alpha contributions rather than 1-product alone;
            // tiny FLOAT alphas survive loss of precision in 1-a.
            self.sums[i].add(self.trans[i] * a);
            self.trans[i] *= 1. - a;
        }
        Ok(())
    }
    fn finish(self) -> Res<[f32; 7]> {
        let mut out = [0.; 7];
        for (i, v) in self.sums.into_iter().map(Sum::get).enumerate() {
            if !v.is_finite() || (i < 4 && !(-1e-12..=1. + 1e-12).contains(&v)) {
                return err("invalid chromatic composite optical result");
            }
            let v = if i < 4 { v.clamp(0., 1.) } else { v };
            out[i] = v as f32;
            if !out[i].is_finite() {
                return err("chromatic composite exceeds finite FLOAT32 range");
            }
        }
        Ok(out)
    }
}
pub(super) fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("chromatic flat OVER: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    if !(2..=MAX_PLATES).contains(&r.plates.len()) || !path_ok(&r.path) {
        return err(
            "chromatic OVER needs 2..8 explicitly ordered input plates and new .exr output",
        );
    }
    if r.path.symlink_metadata().is_ok() {
        return err("chromatic OVER destination exists; no clobber");
    }
    let limits = crate::resource_limits::current();
    let fixed = (r.plates.len() + 2) * (1 << 20);
    crate::resource_limits::reserve(fixed)?;
    let mut readers = Vec::new();
    let mut input_bytes = 0u64;
    for plate in &r.plates {
        crate::guard::check();
        if !hash_ok(&plate.sha256) || !path_ok(&plate.source_path) {
            return err(
                "chromatic OVER plates require original .exr files with lowercase full SHA256",
            );
        }
        let path = canonical_regular(&plate.source_path)?;
        let reader = Input::open(path, plate.sha256.clone(), limits.max_pixels)?;
        input_bytes = input_bytes
            .checked_add(reader.stamp.len())
            .filter(|n| *n <= MAX_INPUT_BYTES)
            .ok_or("chromatic OVER aggregate input bytes exceed 4 GiB")?;
        if let Some(first) = readers.first() {
            let first: &Input = first;
            if reader.layout != first.layout {
                return err("chromatic OVER requires identical data/display windows and exact registered color/view/camera/time metadata; no resampling or implicit conversion");
            }
        }
        readers.push(reader);
    }
    let layout = readers[0].layout.clone();
    let visits = layout.w as u64 * layout.h as u64 * readers.len() as u64;
    if visits > MAX_VISITS.min(limits.max_samples) {
        return err("chromatic OVER aggregate pixel visits exceed session limit");
    }
    let row_scratch = layout
        .w
        .checked_mul(std::mem::size_of::<Pixel>() + 2 * 28)
        .ok_or("chromatic OVER row working memory overflow")?;
    crate::resource_limits::reserve(
        fixed
            .checked_add(row_scratch)
            .ok_or("chromatic OVER memory overflow")?,
    )?;
    let mut attrs = layout.meta.clone();
    attrs.insert(TAG.to_vec(), (b"string".to_vec(), PROFILE.to_vec()));
    attrs.insert(
        ALPHA_TAG.to_vec(),
        (b"string".to_vec(), ALPHA_VALUE.to_vec()),
    );
    let fields: Vec<_> = OUTPUT
        .iter()
        .map(|n| FlatAovChannel {
            name: n.to_string(),
            p_linear: n.starts_with("A"),
        })
        .collect();
    let dst = r
        .path
        .to_str()
        .ok_or("invalid chromatic OVER destination")?;
    let (output_hash, output_bytes) = crate::render::staged_output::publish_new(dst, |stage| {
        let process = || -> Res<(String, u64)> {
            let mut writer = FlatAovWriter::create(stage, &layout, &fields, attrs)?;
            let mut buf = Vec::new();
            for y in 0..layout.h {
                crate::guard::check();
                let mut row: Vec<Pixel> = (0..layout.w).map(|_| Pixel::default()).collect();
                for input in &mut readers {
                    input.row(y, &mut buf)?;
                    for (x, pixel) in row.iter_mut().enumerate() {
                        if x % 256 == 0 {
                            crate::guard::check();
                        }
                        let values = std::array::from_fn(|j| {
                            let i = (j * layout.w + x) * 4;
                            f32::from_le_bytes(buf[i..i + 4].try_into().unwrap())
                        });
                        pixel.over(values)?;
                    }
                }
                let mut planes: Vec<Vec<f32>> =
                    (0..7).map(|_| Vec::with_capacity(layout.w)).collect();
                for pixel in row {
                    for (p, v) in planes.iter_mut().zip(pixel.finish()?) {
                        p.push(v);
                    }
                }
                writer.row(&planes)?;
            }
            for input in readers {
                input.finish()?;
            }
            writer.finish()?;
            let (stamp, digest) = digest_file(Path::new(stage), None)?;
            Ok((digest, stamp.len()))
        };
        process().map_err(|e| e.to_string())
    })?;
    let inputs:Vec<_>=r.plates.iter().enumerate().map(|(i,p)|json!({"front_to_back_index":i,"source_path":p.source_path,"verified_sha256":p.sha256})).collect();
    Ok(
        json!({"path":dst,"sha256":output_hash,"bytes":output_bytes,"inputs":inputs,"input_bytes":input_bytes,
              "order":"front_to_back","format":"scanlineimage","channel_type":"FLOAT","channels":OUTPUT,
              "data_window":layout.data,"display_window":layout.display,"profile":"component_associated_scene_linear_v1",
              "alpha_mode":"component_associated","associated_pairs":[["R","AR"],["G","AG"],["B","AB"]],
              "scalar_A_policy":"independent_general_opacity","standard_scalar_rgba_over_compatible":false,
              "color_transform_applied":false,"decoded_pixel_visits":visits,"input_consumed_bytes_and_final_full_sha_verified":true}),
    )
}
