//! Reviewed native uncompressed classic-TIFF DNG CFA sequence. Source
//! codes remain pinned, independently reproducible, and never enter RGB8.
//! Explicit D65 camera matrix/neutral; no auto WB/IDT, ODT or scanner claims.
use super::kit::*;
use crate::{
    deps::{DepRecord, Sha256},
    effects::Frame,
    media_pins,
    model::{Asset, Audio, Clip, Project, Source, TimeMode},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
const SCHEMA: &str = "kimo.verified-dng-cfa-sequence.1";
const KERNEL: &str = "malvar_he_cutler_5x5_mirror";
const MAX_DIM: u32 = 4096;
const MAX_FILE: u64 = 128 << 20;
const MAX_TOTAL: u64 = 16 << 30;
const MAX_JSON: usize = 1 << 20;
const MAX_ROWS: usize = 512;
const MAX_FRAME: i64 = 1_000_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Endian {
    Big,
    Little,
}
impl Endian {
    fn u16(self, b: &[u8]) -> u16 {
        let v = b[..2].try_into().unwrap();
        match self {
            Self::Big => u16::from_be_bytes(v),
            Self::Little => u16::from_le_bytes(v),
        }
    }
    fn u32(self, b: &[u8]) -> u32 {
        let v = b[..4].try_into().unwrap();
        match self {
            Self::Big => u32::from_be_bytes(v),
            Self::Little => u32::from_le_bytes(v),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rat {
    num: i64,
    den: i64,
}
impl Rat {
    fn new(num: i64, den: i64) -> Result<Self, String> {
        if den <= 0 || num < i32::MIN as i64 || num > u32::MAX as i64 || den > u32::MAX as i64 {
            return Err(
                "DNG source rational outside positive-denominator bounded TIFF range".into(),
            );
        }
        let mut a = num.unsigned_abs();
        let mut b = den as u64;
        while b != 0 {
            let r = a % b;
            a = b;
            b = r
        }
        let g = a.max(1) as i64;
        Ok(Self {
            num: num / g,
            den: den / g,
        })
    }
    fn int(n: i64) -> Self {
        Self { num: n, den: 1 }
    }
    fn f(self) -> f64 {
        self.num as f64 / self.den as f64
    }
    fn valid(self) -> bool {
        Self::new(self.num, self.den).is_ok_and(|v| v == self)
    }
}
type Mat = [[f64; 3]; 3];
fn inverse(a: Mat) -> Result<Mat, String> {
    let d = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    if !d.is_finite() || d.abs() < 1e-9 {
        return Err("DNG reviewed camera matrix singular or ill-conditioned".into());
    }
    let b: Mat = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let (r, s) = ((j + 1) % 3, (j + 2) % 3);
            let (u, v) = ((i + 1) % 3, (i + 2) % 3);
            (a[r][u] * a[s][v] - a[r][v] * a[s][u]) / d
        })
    });
    let norm = |m: Mat| {
        m.iter()
            .map(|r| r.iter().map(|x| x.abs()).sum::<f64>())
            .fold(0., f64::max)
    };
    if !norm(b).is_finite() || norm(a) * norm(b) > 128. {
        return Err("DNG reviewed camera matrix condition exceeds bounded profile".into());
    }
    Ok(b)
}
fn mm(a: Mat, b: Mat) -> Mat {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
const D65: [f64; 3] = [0.3127 / 0.329, 1., (1. - 0.3127 - 0.329) / 0.329];
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    camera_model: String,
    cfa_pattern: [u8; 4],
    black_level: [Rat; 4],
    white_level: u32,
    xyz_d65_to_camera: [Rat; 9],
    as_shot_neutral: [Rat; 3],
    demosaic: String,
}
impl Profile {
    fn matrix(&self) -> Mat {
        std::array::from_fn(|i| std::array::from_fn(|j| self.xyz_d65_to_camera[3 * i + j].f()))
    }
    fn validate(&self) -> Result<(), String> {
        if self.camera_model.is_empty()
            || self.camera_model.len() > 128
            || !self.camera_model.bytes().all(|c| (32..=126).contains(&c))
            || !matches!(
                self.cfa_pattern,
                [0, 1, 1, 2] | [2, 1, 1, 0] | [1, 0, 2, 1] | [1, 2, 0, 1]
            )
            || self.demosaic != KERNEL
            || !(16..=65535).contains(&self.white_level)
            || self
                .black_level
                .iter()
                .any(|r| !r.valid() || r.num < 0 || self.white_level as f64 - r.f() < 16.)
            || self
                .xyz_d65_to_camera
                .iter()
                .any(|r| !r.valid() || r.f().abs() > 16.)
            || self
                .as_shot_neutral
                .iter()
                .any(|r| !r.valid() || r.num <= 0 || r.f() > 16.)
        {
            return Err("DNG requires reviewed 2x2 Bayer, physical black/white, bounded explicit single-D65 camera calibration and named demosaic".into());
        }
        let m = self.matrix();
        inverse(m)?;
        let neutral = crate::color::managed::mv(m, D65);
        if neutral.iter().any(|v| !v.is_finite() || *v <= 1e-6) {
            return Err("DNG declared D65 camera neutral is nonphysical".into());
        }
        for i in 0..3 {
            let a = neutral[i] / neutral[1];
            let b = self.as_shot_neutral[i].f() / self.as_shot_neutral[1].f();
            if (a - b).abs() > 2e-6 * a.abs().max(1.) {
                return Err("DNG AsShotNeutral must explicitly agree with the declared D65 ColorMatrix1; no guessed WB".into());
            }
        }
        Ok(())
    }
    fn to_working(&self, gamut: usize) -> Result<Mat, String> {
        self.validate()?;
        if !matches!(gamut, 0 | 3) {
            return Err("DNG source replay requires Rec709 or ACEScg working gamut".into());
        }
        let to709 = mm(
            inverse(crate::color::managed::rgb_xyz(0))?,
            inverse(self.matrix())?,
        );
        Ok(if gamut == 0 {
            to709
        } else {
            mm(crate::color::managed::conversion(0, 3), to709)
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    endian: Endian,
    version: [u8; 4],
    backward_version: [u8; 4],
    sensor_width: u32,
    sensor_height: u32,
    width: u32,
    height: u32,
    active_rect: [u32; 4],
    bits: u16,
    rows_per_strip: u32,
    strip_count: u32,
}
impl Header {
    fn validate(&self, len: u64, p: &Profile) -> Result<(), String> {
        let [x, y, w, h] = self.active_rect;
        if len == 0
            || len > MAX_FILE
            || self.version[0] != 1
            || !(1..=4).contains(&self.version[1])
            || self.version[2..] != [0, 0]
            || self.backward_version[0] != 1
            || self.backward_version > self.version
            || self.backward_version[2..] != [0, 0]
            || !(4..=MAX_DIM).contains(&self.sensor_width)
            || !(4..=MAX_DIM).contains(&self.sensor_height)
            || !(4..=MAX_DIM).contains(&w)
            || !(4..=MAX_DIM).contains(&h)
            || self.width != w
            || self.height != h
            || x.checked_add(w).is_none_or(|v| v > self.sensor_width)
            || y.checked_add(h).is_none_or(|v| v > self.sensor_height)
            || !matches!(self.bits, 12 | 14 | 16)
            || p.white_level > ((1u32 << self.bits) - 1)
            || self.rows_per_strip == 0
            || self.rows_per_strip > self.sensor_height
            || self.strip_count != self.sensor_height.div_ceil(self.rows_per_strip)
            || self.strip_count > 512
        {
            return Err("DNG unsupported physical sensor/active aperture, precision, version or strip descriptor".into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy)]
struct Tag<'a> {
    ty: u16,
    count: usize,
    data: &'a [u8],
}
struct Parsed {
    header: Header,
    profile: Profile,
    strips: Vec<(usize, usize)>,
}
fn tags<'a>(
    b: &'a [u8],
    e: Endian,
    spans: &mut Vec<(usize, usize)>,
) -> Result<BTreeMap<u16, Tag<'a>>, String> {
    let at = e.u32(&b[4..]) as usize;
    if at < 8 || at + 2 > b.len() {
        return Err("DNG classic TIFF IFD offset invalid".into());
    }
    let count = e.u16(&b[at..]) as usize;
    if count == 0 || count > 128 {
        return Err("DNG classic TIFF primary IFD count outside bound".into());
    }
    let end = at
        .checked_add(2 + count * 12 + 4)
        .ok_or("DNG IFD overflow")?;
    if end > b.len() || e.u32(&b[end - 4..]) != 0 {
        return Err("DNG requires one complete primary CFA IFD, no subsequent/sibling IFD".into());
    }
    spans.push((0, 8));
    spans.push((at, end));
    let mut m = BTreeMap::new();
    let mut prior = 0;
    for entry in b[at + 2..end - 4].chunks_exact(12) {
        let tag = e.u16(entry);
        let ty = e.u16(&entry[2..]);
        let n = e.u32(&entry[4..]) as usize;
        let size = match ty {
            1 | 2 | 7 => 1,
            3 => 2,
            4 | 9 => 4,
            5 | 10 => 8,
            _ => return Err(format!("DNG unsupported TIFF tag storage type {ty}")),
        };
        let bytes = n
            .checked_mul(size)
            .ok_or("DNG TIFF value extent overflow")?;
        if tag <= prior || n == 0 || bytes > 1 << 20 {
            return Err("DNG duplicate/unordered or unbounded TIFF tag".into());
        }
        prior = tag;
        let data = if bytes <= 4 {
            &entry[8..8 + bytes]
        } else {
            let from = e.u32(&entry[8..]) as usize;
            let to = from
                .checked_add(bytes)
                .ok_or("DNG TIFF value offset overflow")?;
            let v = b
                .get(from..to)
                .ok_or("DNG TIFF value extends past complete source file")?;
            spans.push((from, to));
            v
        };
        m.insert(tag, Tag { ty, count: n, data });
    }
    Ok(m)
}
fn tag<'a>(t: &BTreeMap<u16, Tag<'a>>, key: u16) -> Result<Tag<'a>, String> {
    t.get(&key)
        .copied()
        .ok_or_else(|| format!("DNG required TIFF tag {key} missing"))
}
fn uints(t: Tag, e: Endian, n: usize) -> Result<Vec<u32>, String> {
    if t.count != n || !matches!(t.ty, 3 | 4) {
        return Err("DNG TIFF unsigned value type/count differs".into());
    }
    Ok(if t.ty == 3 {
        t.data.chunks_exact(2).map(|b| e.u16(b) as u32).collect()
    } else {
        t.data.chunks_exact(4).map(|b| e.u32(b)).collect()
    })
}
fn uint(t: &BTreeMap<u16, Tag>, key: u16, e: Endian) -> Result<u32, String> {
    Ok(uints(tag(t, key)?, e, 1)?[0])
}
fn optional_uint(t: &BTreeMap<u16, Tag>, key: u16, e: Endian, want: u32) -> Result<(), String> {
    if let Some(v) = t.get(&key) {
        if uints(*v, e, 1)?[0] != want {
            return Err(format!("DNG TIFF tag {key} unsupported value"));
        }
    }
    Ok(())
}
fn byte_values<const N: usize>(t: &BTreeMap<u16, Tag>, key: u16) -> Result<[u8; N], String> {
    let v = tag(t, key)?;
    if v.ty != 1 || v.count != N {
        return Err(format!("DNG TIFF byte tag {key} type/count differs"));
    }
    Ok(v.data.try_into().unwrap())
}
fn rats(t: Tag, e: Endian, n: usize) -> Result<Vec<Rat>, String> {
    if t.count != n || !matches!(t.ty, 3 | 4 | 5 | 10) {
        return Err("DNG TIFF physical rational type/count differs".into());
    }
    match t.ty {
        3 | 4 => Ok(uints(t, e, n)?
            .into_iter()
            .map(|v| Rat::int(v as i64))
            .collect()),
        5 | 10 => t
            .data
            .chunks_exact(8)
            .map(|b| {
                let cv = |v: &[u8]| {
                    if t.ty == 10 {
                        e.u32(v) as i32 as i64
                    } else {
                        e.u32(v) as i64
                    }
                };
                Rat::new(cv(b), cv(&b[4..]))
            })
            .collect(),
        _ => unreachable!(),
    }
}
fn ascii(t: Tag) -> Result<String, String> {
    if t.ty != 2
        || t.count < 2
        || t.count > 129
        || t.data.last() != Some(&0)
        || !t.data[..t.count - 1].iter().all(|b| (32..=126).contains(b))
    {
        return Err("DNG bounded TIFF ASCII model/descriptive string invalid".into());
    }
    Ok(String::from_utf8(t.data[..t.count - 1].to_vec()).unwrap())
}
fn parse(b: &[u8]) -> Result<Parsed, String> {
    if b.len() < 64 || b.len() as u64 > MAX_FILE {
        return Err("DNG complete classic TIFF byte count outside bound".into());
    }
    let e = match &b[..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return Err("DNG TIFF byte order invalid".into()),
    };
    if e.u16(&b[2..]) != 42 {
        return Err("DNG requires classic TIFF, not BigTIFF or other format".into());
    }
    let mut spans = Vec::new();
    let t = tags(b, e, &mut spans)?;
    // Restrict admission to known native encoding/calibration fields and a
    // handful of non-rendering TIFF descriptive tags. No SubIFDs, codecs,
    // linearization/opcode lists, lens metadata, dual illuminant, hidden IFDs.
    let allowed = [
        254, 256, 257, 258, 259, 262, 266, 270, 271, 272, 273, 274, 277, 278, 279, 282, 283, 284,
        296, 305, 306, 315, 317, 339, 33421, 33422, 50706, 50707, 50708, 50710, 50711, 50713,
        50714, 50717, 50718, 50719, 50720, 50721, 50723, 50727, 50728, 50730, 50778, 50829,
    ];
    if let Some(k) = t.keys().find(|k| !allowed.contains(k)) {
        return Err(format!("DNG unsupported TIFF/DNG tag {k}; no implicit sensor correction, secondary IFD or alternate calibration"));
    }
    optional_uint(&t, 254, e, 0)?;
    if uint(&t, 259, e)? != 1 || uint(&t, 262, e)? != 32803 || uint(&t, 277, e)? != 1 {
        return Err("DNG requires a single uncompressed CFA sample, not developed RGB".into());
    }
    if uint(&t, 274, e)? != 1 {
        return Err("DNG requires explicit top-left orientation".into());
    }
    for (k, v) in [(266, 1), (284, 1), (317, 1), (339, 1)] {
        optional_uint(&t, k, e, v)?;
    }
    for k in [270, 271, 272, 305, 306, 315] {
        if let Some(v) = t.get(&k) {
            ascii(*v)?;
        }
    }
    for k in [282, 283] {
        if let Some(v) = t.get(&k) {
            let r = rats(*v, e, 1)?;
            if r[0].num <= 0 {
                return Err("DNG descriptive resolution must be positive".into());
            }
        }
    }
    if let Some(v) = t.get(&296) {
        if !matches!(uints(*v, e, 1)?[0], 1 | 2 | 3) {
            return Err("DNG TIFF resolution unit invalid".into());
        }
    }
    let version = byte_values(&t, 50706)?;
    let backward_version = byte_values(&t, 50707)?;
    let camera_model = ascii(tag(&t, 50708)?)?;
    if uints(tag(&t, 33421)?, e, 2)? != [2, 2]
        || byte_values::<3>(&t, 50710)? != [0, 1, 2]
        || uint(&t, 50711, e)? != 1
        || uints(tag(&t, 50713)?, e, 2)? != [2, 2]
        || uint(&t, 50778, e)? != 21
    {
        return Err("DNG requires rectangular Bayer CFA, 2x2 site black and single D65 calibration illuminant".into());
    }
    let cfa_pattern = byte_values(&t, 33422)?;
    let black = tag(&t, 50714)?;
    if !matches!(black.ty, 3 | 4 | 5) {
        return Err("DNG BlackLevel must be unsigned SHORT/LONG/RATIONAL".into());
    }
    let black_level = rats(black, e, 4)?.try_into().unwrap();
    let white_level = uint(&t, 50717, e)?;
    let m = tag(&t, 50721)?;
    if m.ty != 10 {
        return Err("DNG ColorMatrix1 requires explicit signed rational coefficients".into());
    }
    let xyz_d65_to_camera = rats(m, e, 9)?.try_into().unwrap();
    let neutral = tag(&t, 50728)?;
    if !matches!(neutral.ty, 3 | 5) {
        return Err("DNG AsShotNeutral must be unsigned SHORT/RATIONAL".into());
    }
    let as_shot_neutral = rats(neutral, e, 3)?.try_into().unwrap();
    if let Some(v) = t.get(&50723) {
        if v.ty != 10
            || rats(*v, e, 9)?
                != [
                    Rat::int(1),
                    Rat::int(0),
                    Rat::int(0),
                    Rat::int(0),
                    Rat::int(1),
                    Rat::int(0),
                    Rat::int(0),
                    Rat::int(0),
                    Rat::int(1),
                ]
        {
            return Err(
                "DNG nonidentity CameraCalibration1 outside reviewed matrix profile".into(),
            );
        }
    }
    if let Some(v) = t.get(&50727) {
        if v.ty != 5 || rats(*v, e, 3)? != [Rat::int(1); 3] {
            return Err("DNG nonidentity AnalogBalance outside reviewed matrix profile".into());
        }
    }
    if let Some(v) = t.get(&50730) {
        if v.ty != 10 || rats(*v, e, 1)? != [Rat::int(0)] {
            return Err(
                "DNG nonzero BaselineExposure outside reviewed explicit source profile".into(),
            );
        }
    }
    if let Some(v) = t.get(&50718) {
        if v.ty != 5 || rats(*v, e, 2)? != [Rat::int(1); 2] {
            return Err("DNG DefaultScale must be identity".into());
        }
    }
    let profile = Profile {
        camera_model,
        cfa_pattern,
        black_level,
        white_level,
        xyz_d65_to_camera,
        as_shot_neutral,
        demosaic: KERNEL.into(),
    };
    profile.validate()?;
    let sensor_width = uint(&t, 256, e)?;
    let sensor_height = uint(&t, 257, e)?;
    let bits = u16::try_from(uint(&t, 258, e)?).map_err(|_| "DNG sensor bits invalid")?;
    let a = uints(tag(&t, 50829)?, e, 4)?;
    let width = a[3].checked_sub(a[1]).ok_or("DNG ActiveArea inverted")?;
    let height = a[2].checked_sub(a[0]).ok_or("DNG ActiveArea inverted")?;
    if rats(tag(&t, 50719)?, e, 2)? != [Rat::int(0); 2]
        || rats(tag(&t, 50720)?, e, 2)? != [Rat::int(width as i64), Rat::int(height as i64)]
    {
        return Err(
            "DNG requires explicit full ActiveArea default crop; no implicit aperture/scale".into(),
        );
    }
    let rows_per_strip = uint(&t, 278, e)?;
    if rows_per_strip == 0 {
        return Err("DNG zero RowsPerStrip".into());
    }
    let strip_count = sensor_height.div_ceil(rows_per_strip);
    let header = Header {
        endian: e,
        version,
        backward_version,
        sensor_width,
        sensor_height,
        width,
        height,
        active_rect: [a[1], a[0], width, height],
        bits,
        rows_per_strip,
        strip_count,
    };
    header.validate(b.len() as u64, &profile)?;
    let offs = uints(tag(&t, 273)?, e, strip_count as usize)?;
    let counts = uints(tag(&t, 279)?, e, strip_count as usize)?;
    let row_bytes = (sensor_width as usize * bits as usize).div_ceil(8);
    let mut strips = Vec::new();
    for (i, (off, len)) in offs.into_iter().zip(counts).enumerate() {
        let nrows = (sensor_height - i as u32 * rows_per_strip).min(rows_per_strip) as usize;
        let expected = nrows
            .checked_mul(row_bytes)
            .ok_or("DNG strip extent overflow")?;
        let lo = off as usize;
        let hi = lo
            .checked_add(len as usize)
            .ok_or("DNG strip end overflow")?;
        if len as usize != expected || hi > b.len() {
            return Err("DNG exact native strip row-byte extent differs".into());
        }
        spans.push((lo, hi));
        strips.push((lo, hi));
    }
    spans.sort_unstable();
    let mut end = 0usize;
    for (lo, hi) in spans {
        if lo < end
            || lo > hi
            || hi > b.len()
            || lo - end > 65536
            || b[end..lo].iter().any(|v| *v != 0)
        {
            return Err(
                "DNG overlapping TIFF header/tag/strip extent or nonzero unreviewed padding".into(),
            );
        }
        end = hi
    }
    if b.len() - end > 65536 || b[end..].iter().any(|v| *v != 0) {
        return Err("DNG unreviewed trailing payload or padding".into());
    }
    Ok(Parsed {
        header,
        profile,
        strips,
    })
}
fn mosaic(b: &[u8], p: &Parsed) -> Result<(Vec<u16>, String), String> {
    let h = &p.header;
    let w = h.sensor_width as usize;
    let height = h.sensor_height as usize;
    let bits = h.bits as usize;
    let n = w.checked_mul(height).ok_or("DNG mosaic size overflow")?;
    crate::resource_limits::reserve(n * 2)?;
    let mut values = Vec::with_capacity(n);
    let mut hash = Sha256::new();
    let row = (w * bits).div_ceil(8);
    let mut code_bytes = Vec::with_capacity(w * 2);
    for (lo, hi) in &p.strips {
        for line in b[*lo..*hi].chunks_exact(row) {
            crate::guard::check();
            code_bytes.clear();
            if bits == 16 {
                for x in line.chunks_exact(2) {
                    let v = h.endian.u16(x);
                    values.push(v);
                    code_bytes.extend_from_slice(&v.to_le_bytes());
                }
            } else {
                let mut acc = 0u32;
                let mut nbits = 0usize;
                let mut count = 0;
                for byte in line {
                    acc = (acc << 8) | u32::from(*byte);
                    nbits += 8;
                    if nbits >= bits && count < w {
                        nbits -= bits;
                        let v = (acc >> nbits) as u16;
                        acc &= (1u32 << nbits) - 1;
                        values.push(v);
                        code_bytes.extend_from_slice(&v.to_le_bytes());
                        count += 1;
                    }
                }
                if count != w || nbits >= 8 || acc != 0 {
                    return Err("DNG packed 12/14-bit native row fill bits/count invalid".into());
                }
            }
            hash.update(&code_bytes);
        }
    }
    if values.len() != n {
        return Err("DNG full physical native CFA mosaic pixel extent differs".into());
    }
    Ok((values, hash.finish_hex()))
}
// Published Malvar-He-Cutler 5x5 gradient-corrected linear interpolation,
// weights expressed as exact integers /16. Source measured photosites are
// unchanged. Whole-sample symmetric mirror applies ONLY within ActiveArea;
// masked physical margins cannot leak into developed pixels, and Bayer
// CFA and repeat-black tags are ActiveArea-relative (Adobe DNG 1.4,
// pp.20,27). Sensor-coordinate offset applies only to sample address,
// never to the repeated metadata phase.
const G_AT_RB: [[i16; 5]; 5] = [
    [0, 0, -2, 0, 0],
    [0, 0, 4, 0, 0],
    [-2, 4, 8, 4, -2],
    [0, 0, 4, 0, 0],
    [0, 0, -2, 0, 0],
];
const H_AT_G: [[i16; 5]; 5] = [
    [0, 0, 1, 0, 0],
    [0, -2, 0, -2, 0],
    [-2, 8, 10, 8, -2],
    [0, -2, 0, -2, 0],
    [0, 0, 1, 0, 0],
];
const OPPOSITE: [[i16; 5]; 5] = [
    [0, 0, -3, 0, 0],
    [0, 4, 0, 4, 0],
    [-3, 0, 12, 0, -3],
    [0, 4, 0, 4, 0],
    [0, 0, -3, 0, 0],
];
fn mirror(x: i64, n: usize) -> usize {
    let k = 2 * (n as i64 - 1);
    let x = x.rem_euclid(k);
    if x < n as i64 {
        x as usize
    } else {
        (k - x) as usize
    }
}
fn demosaic(
    sensor: &[u16],
    h: &Header,
    p: &Profile,
    gamut: usize,
    limit: usize,
) -> Result<Frame, String> {
    let [x, y, w, n] = h.active_rect.map(|v| v as usize);
    let count = w.checked_mul(n).ok_or("DNG active CFA extent overflow")?;
    let bytes = count.checked_mul(24).ok_or("DNG working memory overflow")?;
    if bytes > limit {
        return Err("DNG native demosaic exceeds bounded working raster cache budget".into());
    }
    crate::resource_limits::reserve(bytes)?;
    let m = p.to_working(gamut)?;
    let mut norm = Vec::with_capacity(count);
    let sensor_w = h.sensor_width as usize;
    let site = |xx: usize, yy: usize| (yy % 2) * 2 + xx % 2;
    // In Chapter 5 the scale is common to the single CFA sample plane:
    // WhiteLevel minus the maximum of all computed repeating black levels.
    // This explicit scene-domain profile deliberately extends the standard
    // clipped reference values, retaining sub-black and overwhite light.
    let scale = p.white_level as f64 - p.black_level.iter().map(|r| r.f()).fold(0., f64::max);
    for yy in 0..n {
        crate::guard::check();
        for xx in 0..w {
            let b = p.black_level[site(xx, yy)].f();
            norm.push((f64::from(sensor[(yy + y) * sensor_w + xx + x]) - b) / scale);
        }
    }
    let mut d = Vec::with_capacity(count * 4);
    let sample = |xx: i64, yy: i64| norm[mirror(yy, n) * w + mirror(xx, w)];
    let filter = |xx: usize, yy: usize, k: &[[i16; 5]; 5], transpose: bool| -> f64 {
        let mut q = 0.;
        for j in 0..5 {
            for i in 0..5 {
                let a = if transpose { k[i][j] } else { k[j][i] };
                if a != 0 {
                    q += a as f64 * sample(xx as i64 + i as i64 - 2, yy as i64 + j as i64 - 2)
                }
            }
        }
        q / 16.
    };
    for yy in 0..n {
        crate::guard::check();
        for xx in 0..w {
            let i = site(xx, yy);
            let c = p.cfa_pattern[i];
            let own = norm[yy * w + xx];
            let rgb = match c {
                0 => [
                    own,
                    filter(xx, yy, &G_AT_RB, false),
                    filter(xx, yy, &OPPOSITE, false),
                ],
                2 => [
                    filter(xx, yy, &OPPOSITE, false),
                    filter(xx, yy, &G_AT_RB, false),
                    own,
                ],
                _ => {
                    let red_h = p.cfa_pattern[i ^ 1] == 0;
                    [
                        filter(xx, yy, &H_AT_G, !red_h),
                        own,
                        filter(xx, yy, &H_AT_G, red_h),
                    ]
                }
            };
            let rgb = crate::color::managed::mv(m, rgb);
            if rgb
                .iter()
                .any(|v| !v.is_finite() || v.abs() > f32::MAX as f64)
            {
                return Err("DNG scene-linear demosaic/working gamut overflows Float32".into());
            }
            d.extend(rgb.map(|v| v as f32));
            d.push(1.);
        }
    }
    Ok(Frame { w, h: n, d })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rate {
    num: i64,
    den: i64,
}
impl Rate {
    fn of(p: &Project) -> Result<Self, String> {
        let r = crate::ext::reel_edl::exact_rate(p.fps)?;
        if p.fps != r.num as f64 / r.den as f64 {
            return Err("DNG requires an exact canonical project record rate".into());
        }
        Ok(Self {
            num: r.num,
            den: r.den,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    header: Header,
    profile: Profile,
    rate: Rate,
    source_frame: i64,
    original_bytes: u64,
    original_sha256: String,
    native_cfa_u16le_sha256: String,
}
impl Binding {
    fn validate(&self) -> Result<(), String> {
        self.header.validate(self.original_bytes, &self.profile)?;
        self.profile.validate()?;
        if !(0..MAX_FRAME).contains(&self.source_frame)
            || !hash_ok(&self.original_sha256)
            || !hash_ok(&self.native_cfa_u16le_sha256)
        {
            return Err("invalid reviewed DNG original or native CFA digest".into());
        }
        Ok(())
    }
}

fn hash_ok(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn open_regular(path: &Path) -> Result<File, String> {
    let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("DNG reviewed file must be regular nonsymlink".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("DNG reviewed file refuses reparse input".into());
        }
    }
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x00200000);
    }
    let f = o.open(path).map_err(|e| e.to_string())?;
    if !f.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("DNG source open handle not regular".into());
    }
    Ok(f)
}
#[derive(PartialEq, Eq)]
struct RegularStamp {
    bytes: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    creation: u64,
}
fn regular_stamp(m: &fs::Metadata) -> Result<RegularStamp, String> {
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("DNG reviewed source must be regular nonsymlink file".into());
    }
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;
    #[cfg(windows)]
    if m.file_attributes() & 0x400 != 0 {
        return Err("DNG reviewed source refuses reparse input".into());
    }
    Ok(RegularStamp {
        bytes: m.len(),
        modified: m.modified().map_err(|e| e.to_string())?,
        #[cfg(unix)]
        identity: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
        #[cfg(windows)]
        creation: m.creation_time(),
    })
}

fn bounded_read(
    path: &Path,
    bytes: u64,
    max: u64,
    capture: bool,
) -> Result<(Vec<u8>, crate::proxy::Fingerprint), String> {
    if bytes == 0 || bytes > max {
        return Err("DNG reviewed native byte extent outside cap".into());
    }
    let st = regular_stamp(&fs::symlink_metadata(path).map_err(|e| e.to_string())?)?;
    if st.bytes != bytes {
        return Err("DNG original reviewed byte count differs".into());
    }
    let mut f = open_regular(path)?;
    if regular_stamp(&f.metadata().map_err(|e| e.to_string())?)? != st {
        return Err("DNG original changed during guarded open".into());
    }
    let mut raw = Vec::new();
    if capture {
        let n = usize::try_from(bytes).map_err(|_| "DNG bounded allocation overflow")?;
        crate::resource_limits::reserve(n)?;
        raw.try_reserve_exact(n)
            .map_err(|_| "DNG immutable allocation refused")?;
    }
    let mut hash = Sha256::new();
    let mut b = [0u8; 65536];
    let mut left = bytes;
    while left > 0 {
        crate::guard::check();
        let n = left.min(b.len() as u64) as usize;
        f.read_exact(&mut b[..n]).map_err(|e| e.to_string())?;
        hash.update(&b[..n]);
        if capture {
            raw.extend_from_slice(&b[..n]);
        }
        left -= n as u64;
    }
    if f.read(&mut [0]).map_err(|e| e.to_string())? != 0
        || regular_stamp(&f.metadata().map_err(|e| e.to_string())?)? != st
        || regular_stamp(&fs::symlink_metadata(path).map_err(|e| e.to_string())?)? != st
    {
        return Err("DNG original changed during bounded read".into());
    }
    let modified_ns = st
        .modified
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos()
        .to_string();
    Ok((
        raw,
        crate::proxy::Fingerprint {
            stamp: crate::proxy::Stamp { bytes, modified_ns },
            sha256: hash.finish_hex(),
        },
    ))
}
fn read_exact(
    path: &Path,
    bytes: u64,
    sha: &str,
    bound: u64,
) -> Result<(Vec<u8>, crate::proxy::Fingerprint), String> {
    if !hash_ok(sha) {
        return Err("DNG requires reviewed lowercase full SHA-256".into());
    }
    let (raw, fp) = bounded_read(path, bytes, bound, true)?;
    if fp.sha256 != sha {
        return Err("DNG original full content identity mismatch".into());
    }
    Ok((raw, fp))
}
// Package paths must use the same native bound and nonsymlink regular handle,
// not a generic blocking pathname read or caller-defined allocation extent.
pub(crate) fn package_bytes(path: &Path, bytes: u64, sha: &str) -> Result<Vec<u8>, String> {
    Ok(read_exact(path, bytes, sha, MAX_FILE)?.0)
}
pub(crate) fn package_fingerprint(
    path: &Path,
    bytes: u64,
) -> Result<crate::proxy::Fingerprint, String> {
    Ok(bounded_read(path, bytes, MAX_FILE, false)?.1)
}
fn recheck(path: &Path, bytes: u64, sha: &str, bound: u64) -> Result<(), String> {
    if bounded_read(path, bytes, bound, false)?.1.sha256 != sha {
        return Err("DNG original full content identity mismatch".into());
    }
    Ok(())
}
pub(crate) fn fingerprint_path(
    p: &Project,
    a: &Asset,
    path: &Path,
) -> Result<Option<crate::proxy::Fingerprint>, String> {
    let Some(b) = p.editorial.verified_dng.get(&a.id) else {
        return Ok(None);
    };
    b.validate()?;
    if path
        .extension()
        .and_then(|v| v.to_str())
        .is_none_or(|v| !v.eq_ignore_ascii_case("dng"))
    {
        return Err("DNG bound pathname has wrong native extension".into());
    }
    Ok(Some(
        bounded_read(path, b.original_bytes, MAX_FILE, false)?.1,
    ))
}
pub(crate) fn original_identity(
    p: &Project,
    id: &str,
) -> Result<Option<(PathBuf, crate::proxy::Fingerprint)>, String> {
    if !p.editorial.verified_dng.contains_key(id) {
        return Ok(None);
    }
    let a = p.assets.get(id).ok_or("DNG bound original asset missing")?;
    let resolved = crate::deps::resolve_path(p.base_dir.as_deref(), &a.path);
    if resolved.how == crate::deps::How::WindowsStyle {
        return Err("DNG source path not locally available".into());
    }
    let fp = fingerprint_path(p, a, &resolved.path)?.ok_or("DNG original binding missing")?;
    let canonical = resolved.path.canonicalize().map_err(|e| e.to_string())?;
    Ok(Some((canonical, fp)))
}
fn decode(
    raw: &[u8],
    profile: &Profile,
    gamut: usize,
    budget: usize,
) -> Result<(Header, String, Frame), String> {
    let parsed = parse(raw)?;
    let need = raw
        .len()
        .saturating_add(
            (parsed.header.sensor_width as usize)
                .saturating_mul(parsed.header.sensor_height as usize)
                .saturating_mul(2),
        )
        .saturating_add(
            (parsed.header.width as usize)
                .saturating_mul(parsed.header.height as usize)
                .saturating_mul(24),
        );
    if need > budget {
        return Err(
            "DNG complete physical source plus developed working raster exceeds memory budget"
                .into(),
        );
    }
    if &parsed.profile != profile {
        return Err("DNG physical header calibration differs from reviewed profile".into());
    }
    let (mosaic, hash) = mosaic(raw, &parsed)?;
    let f = demosaic(&mosaic, &parsed.header, profile, gamut, budget)?;
    Ok((parsed.header, hash, f))
}
pub(crate) fn has_project(p: &Project) -> bool {
    !p.editorial.verified_dng.is_empty()
}
/// Editorial locator formats cannot express the reviewed CFA-to-scene
/// interpretation. Scope strictly to the top-level clips that the requested
/// handoff would actually contain; source logs and native rendered outputs
/// remain available, as do unrelated selected-track and sound-only handoffs.
pub(crate) fn guard_editorial_handoff(p: &Project, name: &str, args: &Value) -> Result<(), String> {
    if !has_project(p) {
        return Ok(());
    }
    let selected = match name {
        "export_edl" | "export_reel_edl" | "export_verified_otio" => {
            args.get("track_id").and_then(Value::as_str)
        }
        "export_timeline" => None,
        "export_aaf" => {
            if args.get("audio_post").and_then(Value::as_bool) == Some(true) {
                return Ok(());
            }
            let omf = args
                .get("format")
                .and_then(Value::as_str)
                .map(|f| f == "omf")
                .unwrap_or_else(|| {
                    args.get("path")
                        .and_then(Value::as_str)
                        .is_some_and(|x| x.to_ascii_lowercase().ends_with(".omf"))
                });
            if omf {
                return Ok(());
            }
            None
        }
        // Linked verified OTIO only exports explicitly named existing
        // linked-media groups; a bound zero-duration DNG still cannot be a
        // member of that strict original movie profile.
        _ => return Ok(()),
    };
    if p.tracks
        .iter()
        .filter(|t| selected.is_none_or(|id| id == t.id))
        .flat_map(|t| &t.clips)
        .any(|c| binding(p, c).is_some())
    {
        return Err("editorial handoff cannot encode the verified DNG camera CFA calibration; render a reviewed plate or choose an unrelated supported track".into());
    }
    Ok(())
}

pub(crate) fn binding<'a>(p: &'a Project, c: &Clip) -> Option<&'a Binding> {
    if let Source::Media { asset } = &c.source {
        p.editorial.verified_dng.get(asset)
    } else {
        None
    }
}
pub(crate) fn signature(p: &Project, c: &Clip) -> Option<String> {
    binding(p, c).map(|b| {
        format!(
            "{}:{}",
            crate::deps::sha256_hex(
                &serde_json::to_vec(b).expect("validated DNG binding serializes")
            ),
            p.color_pipeline.working_gamut
        )
    })
}
pub(crate) fn decode_heap(p: &Project, id: &str) -> Option<usize> {
    p.editorial.verified_dng.get(id).map(|b| {
        (b.original_bytes as usize)
            .saturating_add(
                (b.header.sensor_width as usize)
                    .saturating_mul(b.header.sensor_height as usize)
                    .saturating_mul(2),
            )
            .saturating_add(
                (b.header.width as usize)
                    .saturating_mul(b.header.height as usize)
                    .saturating_mul(24),
            )
            .saturating_add(1 << 20)
    })
}
pub(crate) fn inspect_asset(p: &Project, asset: &str) -> Option<Value> {
    p.editorial.verified_dng.get(asset).map(|b|json!({"source_gamut":null,"source_transfer":"reviewed_raw_linear_photosites","profile":b.profile,
        "native_pixel_format":"uncompressed_bayer_cfa","native_sample_bits":b.header.bits,"sensor_width":b.header.sensor_width,"sensor_height":b.header.sensor_height,"active_rect":b.header.active_rect,"byte_order":b.header.endian,"native_cfa_u16le_sha256":b.native_cfa_u16le_sha256,
        "source_domain":"declared_scene_relative","opaque":true,"display_transform_applied":false}))
}
fn admitted_project(p: &Project) -> Result<(), String> {
    let q = &p.color_pipeline;
    q.validate()?;
    if !q.enabled
        || !q.linear_resample
        || !p.v10()
        || q.is_reference_display_master()
        || !matches!(q.working_gamut, 0 | 3)
    {
        return Err("verified DNG requires current managed scene-linear native resample and Rec709/ACEScg working gamut; no display fallback".into());
    }
    Ok(())
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    if p.assets.iter().any(|(id, a)| {
        a.path.to_ascii_lowercase().ends_with(".dng") && !p.editorial.verified_dng.contains_key(id)
    }) {
        return Err("DNG asset requires complete reviewed native CFA calibration binding".into());
    }
    if !has_project(p) {
        return Ok(());
    }
    admitted_project(p)?;
    let rate = Rate::of(p)?;
    media_pins::validate(p)?;
    if p.editorial.verified_dng.len() > 4096 {
        return Err("too many verified DNG originals".into());
    }
    for (id, b) in &p.editorial.verified_dng {
        b.validate()?;
        let a = p.assets.get(id).ok_or("verified DNG asset missing")?;
        let pin = p
            .editorial
            .pinned_media
            .get(id)
            .ok_or("verified DNG original needs matching full media pin")?;
        if a.id != *id
            || pin.extension != "dng"
            || pin.sha256 != b.original_sha256
            || pin.bytes != b.original_bytes
            || (a.width, a.height) != (b.header.width, b.header.height)
            || a.duration != 0.
            || a.fps != 25.
            || p.proxies.entries.contains_key(id)
            || (p.width, p.height) != (b.header.width, b.header.height)
            || b.rate != rate
        {
            return Err("verified DNG source pin/raster or exact record clock differs".into());
        }
    }
    fn nested(p: &Project, c: &Clip) -> bool {
        binding(p, c).is_some()
            || matches!(&c.source,Source::Precomp{tracks,..} if tracks.iter().flat_map(|t|&t.clips).any(|c|nested(p,c)))
    }
    if p.editorial
        .sequences
        .values()
        .any(|s| s.tracks.iter().flat_map(|t| &t.clips).any(|c| nested(p, c)))
        || p.editorial
            .sequence_versions
            .values()
            .flat_map(|v| v.values())
            .any(|v| {
                v.sources
                    .values()
                    .any(|s| s.tracks.iter().flat_map(|t| &t.clips).any(|c| nested(p, c)))
            })
        || p.editorial
            .multicams
            .values()
            .any(|m| m.angles.iter().any(|c| nested(p, c)))
    {
        return Err(
            "verified DNG does not admit nested/canonical/multicam source consumption".into(),
        );
    }
    let ids: BTreeSet<&str> = p
        .tracks
        .iter()
        .flat_map(|t| &t.clips)
        .filter(|c| binding(p, c).is_some())
        .map(|c| c.id.as_str())
        .collect();
    if p.occluders.values().any(|o| ids.contains(o.src.as_str()))
        || p.links
            .iter()
            .any(|l| ids.contains(l.driver_clip_id.as_str()))
    {
        return Err("verified DNG cannot be a live layer source or adaptive occluder".into());
    }
    for c in p.tracks.iter().flat_map(|t| &t.clips) {
        if c.parent.as_deref().is_some_and(|id| ids.contains(id))
            || crate::model::clip_refs(c)
                .iter()
                .any(|(_, id)| ids.contains(id.as_str()))
            || c.effects
                .iter()
                .any(|e| e.strings.values().any(|id| ids.contains(id.as_str())))
        {
            return Err(
                "verified DNG cannot be an unreviewed layer-reference, matte or parent source"
                    .into(),
            );
        }
        if binding(p, c).is_some() {
            if c.props.contains_key("input_gamut")
                || c.props.contains_key("input_transfer")
                || !c.audio.mute
                || crate::reframe::active(c)
                || crate::ext::flat_exr_aux::bound(c)
                || c.props
                    .get("audio_only")
                    .is_some_and(|v| v.base != 0. || !v.keys.is_empty() || !v.expr.is_empty())
            {
                return Err("verified DNG source interpretation is explicit; generic input-color override, reframe, registered EXR or audio-only route refused".into());
            }
        } else if nested(p, c) {
            return Err("verified DNG nested source consumption refused".into());
        }
    }
    Ok(())
}
/// An already-bound DNG member is checked by the strict native profile,
/// never the generic still whitelist. The caller supplies the actually
/// resolved original or a candidate verified relink member. Verify full
/// physical and canonical code identity before permitting this exception.
pub(crate) fn inspect_reviewed_member(
    p: &Project,
    asset: &Asset,
    path: &Path,
) -> Result<bool, String> {
    let Some(b) = p.editorial.verified_dng.get(&asset.id) else {
        return Ok(false);
    };
    b.validate()?;
    let pin = p
        .editorial
        .pinned_media
        .get(&asset.id)
        .ok_or("verified DNG original pin missing")?;
    if pin.extension != "dng"
        || pin.sha256 != b.original_sha256
        || pin.bytes != b.original_bytes
        || (asset.width, asset.height) != (b.header.width, b.header.height)
        || asset.duration != 0.
        || asset.fps != 25.
        || path
            .extension()
            .and_then(|v| v.to_str())
            .is_none_or(|v| !v.eq_ignore_ascii_case("dng"))
    {
        return Err("verified DNG original member metadata differs from reviewed binding".into());
    }
    let (raw, _) = read_exact(path, b.original_bytes, &b.original_sha256, MAX_FILE)?;
    let parsed = parse(&raw)?;
    if parsed.profile != b.profile {
        return Err("DNG actual header calibration differs from reviewed identity".into());
    }
    let (_, hash) = mosaic(&raw, &parsed)?;
    let h = parsed.header;
    if h != b.header || hash != b.native_cfa_u16le_sha256 {
        return Err("verified DNG actual member header/native physical CFA words differ from reviewed identity".into());
    }
    Ok(true)
}

pub(crate) fn decode_bound(
    p: &Project,
    c: &Clip,
    path: &str,
    limit: usize,
) -> Result<Frame, String> {
    let b = binding(p, c).ok_or("missing verified DNG source binding")?;
    let Source::Media { asset } = &c.source else {
        return Err("verified DNG clip source missing".into());
    };
    let a = p.assets.get(asset).ok_or("verified DNG asset missing")?;
    let original = crate::deps::resolve_path(p.base_dir.as_deref(), &a.path).path;
    if original != Path::new(path)
        && original.canonicalize().map_err(|e| e.to_string())?
            != Path::new(path).canonicalize().map_err(|e| e.to_string())?
    {
        return Err("verified DNG requires actual original source pathname, no proxy".into());
    }
    let (raw, _) = read_exact(&original, b.original_bytes, &b.original_sha256, MAX_FILE)?;
    let (h, hash, frame) = decode(&raw, &b.profile, p.color_pipeline.working_gamut, limit)?;
    if h != b.header || hash != b.native_cfa_u16le_sha256 {
        return Err(
            "verified DNG actual header/native physical CFA words differ from reviewed identity"
                .into(),
        );
    }
    Ok(frame)
}
/// Fresh full source checks immediately before publishing or reusing an
/// exact prepared picture. Unplaced originals remain offline-capable.
pub(crate) fn verify_used(p: &Project) -> Result<(), String> {
    if !has_project(p) {
        return Ok(());
    }
    let ids = p
        .tracks
        .iter()
        .filter(|t| !crate::model::effective_mute(&p.tracks, t))
        .flat_map(|t| &t.clips)
        .filter_map(|c| match &c.source {
            Source::Media { asset } if p.editorial.verified_dng.contains_key(asset) => Some(asset),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    for id in ids {
        // Full uncached pin fingerprint, not the warm-cache stamp.
        media_pins::verify_asset(p, id)?;
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    frame: i64,
    file: String,
    bytes: u64,
    sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_cfa_u16le_sha256: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    width: u32,
    height: u32,
    rate: Rate,
    first_frame: i64,
    profile: Profile,
    frames: Vec<Row>,
}
impl Manifest {
    fn validate(&self) -> Result<(), String> {
        self.profile.validate()?;
        if self.schema != SCHEMA
            || !(1..=MAX_DIM).contains(&self.width)
            || !(1..=MAX_DIM).contains(&self.height)
            || !(1..=MAX_ROWS).contains(&self.frames.len())
            || self.first_frame < 0
            || self
                .first_frame
                .checked_add(self.frames.len() as i64)
                .is_none_or(|n| n > MAX_FRAME)
        {
            return Err("invalid verified DNG manifest schema/raster/frame inventory".into());
        }
        let mut names = BTreeSet::new();
        let mut total = 0u64;
        for (i, row) in self.frames.iter().enumerate() {
            if row.frame != self.first_frame + i as i64
                || !safe_name(&row.file)
                || !names.insert(row.file.to_ascii_lowercase())
                || row.bytes < 64
                || row.bytes > MAX_FILE
                || !hash_ok(&row.sha256)
                || row
                    .native_cfa_u16le_sha256
                    .as_ref()
                    .is_some_and(|s| !hash_ok(s))
            {
                return Err(
                    "verified DNG manifest missing/duplicate/malformed source frame or digest"
                        .into(),
                );
            }
            total = total
                .checked_add(row.bytes)
                .filter(|n| *n <= MAX_TOTAL)
                .ok_or("verified DNG manifest total source byte limit exceeded")?;
        }
        Ok(())
    }
}
fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.contains(['/', '\\', '%', ':', '\0'])
        && !s.chars().any(char::is_control)
        && s.to_ascii_lowercase().ends_with(".dng")
}
fn directory(s: &str) -> Result<PathBuf, String> {
    let p = Path::new(s);
    if !p.is_absolute() || s.len() > 4096 {
        return Err("verified DNG requires explicit absolute local directory".into());
    }
    let m = fs::symlink_metadata(p).map_err(|e| e.to_string())?;
    if !m.is_dir() || m.file_type().is_symlink() {
        return Err("verified DNG input must be a real directory".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("DNG input directory refuses reparse point".into());
        }
    }
    p.canonicalize().map_err(|e| e.to_string())
}
fn member(root: &Path, name: &str) -> Result<PathBuf, String> {
    let p = root.join(name);
    let m =
        fs::symlink_metadata(&p).map_err(|e| format!("missing DNG original member {name}: {e}"))?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err("verified DNG member must be regular nonsymlink".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("DNG source member refuses reparse point".into());
        }
    }
    let canonical = p.canonicalize().map_err(|e| e.to_string())?;
    if canonical.parent() != Some(root) {
        return Err("verified DNG member escapes sequence directory".into());
    }
    Ok(p)
}
fn register(
    p: &mut Project,
    path: &Path,
    b: Binding,
    fp: &crate::proxy::Fingerprint,
    start: i64,
) -> Result<(String, Arc<Clip>), String> {
    let name = path
        .to_str()
        .ok_or("DNG original path not UTF8")?
        .to_owned();
    if p.deps.as_ref().is_some_and(|d| d.contains_key(&name)) {
        return Err("DNG original path already has dependency evidence".into());
    }
    let aid = p.gen_id("asset");
    let cid = p.gen_id("clip");
    let a = Asset {
        id: aid.clone(),
        path: name.clone(),
        width: b.header.width,
        height: b.header.height,
        duration: 0.,
        fps: 25.,
        origin: None,
        hash: None,
        kind: None,
        bin: None,
    };
    let pin = media_pins::make_pin(&a, fp)?;
    p.deps.get_or_insert_with(Default::default).insert(
        name.clone(),
        DepRecord {
            kind: "image".into(),
            rel_path: name.clone(),
            abs_hint: name,
            size: b.original_bytes,
            sha256: b.original_sha256.clone(),
            hash_mode: "full".into(),
            status: "ok".into(),
            ..Default::default()
        },
    );
    p.editorial.pinned_media.insert(aid.clone(), pin);
    p.editorial.verified_dng.insert(aid.clone(), b);
    p.assets.insert(aid.clone(), a);
    let mut audio = Audio::default();
    audio.mute = true;
    let c = Clip {
        id: cid,
        source: Source::Media { asset: aid.clone() },
        start: start as f64 / p.fps,
        duration: 1. / p.fps,
        in_point: 0.,
        speed: 1.,
        speed_curve: None,
        analytic_speed_curve: None,
        time_remap: None,
        speed_blend: Default::default(),
        props: crate::model::default_props(),
        effects: vec![],
        grade_graph: None,
        blend: "normal".into(),
        mask: None,
        time_mode: TimeMode::Normal,
        reverse_picture: None,
        native_vfr_timewarp: None,
        corners: None,
        audio,
        motion_blur: 0.,
        echo: None,
        motion_path: None,
        posterize_fps: 0.,
        text_fx: None,
        transition_in: None,
        parent: None,
        inherit: Default::default(),
        name: None,
        role: None,
        tags: vec![],
    };
    Ok((aid, Arc::new(c)))
}
fn only(a: &Value, keys: &[&str]) -> Result<(), String> {
    if a.as_object()
        .is_none_or(|m| m.keys().any(|k| !keys.contains(&k.as_str())))
    {
        return Err("unknown verified DNG command argument".into());
    }
    Ok(())
}
fn ingest(ss: &mut Session, a: &Value) -> Result<Value, String> {
    only(
        a,
        &[
            "directory",
            "manifest_sha256",
            "track_id",
            "record_start_frame",
            "dry_run",
        ],
    )?;
    let p = &ss.project;
    admitted_project(p)?;
    media_pins::validate(p)?;
    let root = directory(str_arg(a, "directory")?)?;
    let mp = member(&root, "manifest.json")?;
    let bytes = regular_stamp(&fs::symlink_metadata(&mp).map_err(|e| e.to_string())?)?.bytes;
    let digest = str_arg(a, "manifest_sha256")?;
    let (raw, _) = read_exact(&mp, bytes, digest, MAX_JSON as u64)?;
    let m: Manifest =
        serde_json::from_slice(&raw).map_err(|e| format!("invalid verified DNG manifest: {e}"))?;
    m.validate()?;
    let start = a["record_start_frame"]
        .as_i64()
        .filter(|n| {
            *n >= 0
                && n.checked_add(m.frames.len() as i64)
                    .is_some_and(|v| v <= MAX_FRAME)
        })
        .ok_or("verified DNG record_start_frame outside bounded clock")?;
    if Rate::of(p)? != m.rate || (p.width, p.height) != (m.width, m.height) {
        return Err("verified DNG sequence needs exact matching record rate and canvas".into());
    }
    let tid = str_arg(a, "track_id")?;
    let t = p
        .tracks
        .iter()
        .find(|t| t.id == tid)
        .ok_or("unknown DNG destination track")?;
    if t.locked
        || crate::model::effective_mute(&p.tracks, t)
        || !t.clips.is_empty()
        || p.editorial.captions.values().any(|g| g.track_id == tid)
        || p.editorial.multicams.values().any(|g| g.track_id == tid)
    {
        return Err(
            "verified DNG requires empty active unlocked ordinary picture destination track".into(),
        );
    }
    p.next_id
        .checked_add(2 * m.frames.len() as u64)
        .ok_or("DNG sequence ID counter overflow")?;
    crate::resource_limits::reserve(m.frames.len().saturating_mul(8192))?;
    let mut candidate = p.clone();
    let mut clips = Vec::new();
    let mut receipts = Vec::new();
    let mut files = Vec::new();
    let existing = p
        .assets
        .values()
        .filter_map(|a| Path::new(&p.resolve(&a.path)).canonicalize().ok())
        .collect::<BTreeSet<_>>();
    let budget =
        usize::try_from(crate::resource_limits::current().memory_bytes).unwrap_or(usize::MAX);
    let mut paths = BTreeSet::new();
    for (i, row) in m.frames.iter().enumerate() {
        let path = member(&root, &row.file)?;
        if existing.contains(&path.canonicalize().map_err(|e| e.to_string())?)
            || !paths.insert(path.clone())
        {
            return Err(
                "verified DNG original already belongs to an asset or repeats a physical member"
                    .into(),
            );
        }
        let (raw, fp) = read_exact(&path, row.bytes, &row.sha256, MAX_FILE)?;
        let (h, hash, frame) = decode(&raw, &m.profile, p.color_pipeline.working_gamut, budget)?;
        if (h.width, h.height) != (m.width, m.height)
            || row
                .native_cfa_u16le_sha256
                .as_ref()
                .is_some_and(|v| v != &hash)
        {
            return Err(
                "verified DNG original geometry or native physical CFA code inventory differs"
                    .into(),
            );
        }
        let fhash = crate::ext::verified_exr_sequence::hash_frame(&frame);
        let b = Binding {
            header: h,
            profile: m.profile.clone(),
            rate: m.rate,
            source_frame: row.frame,
            original_bytes: row.bytes,
            original_sha256: row.sha256.clone(),
            native_cfa_u16le_sha256: hash.clone(),
        };
        let record = start + i as i64;
        let (id, clip) = register(&mut candidate, &path, b, &fp, record)?;
        receipts.push(json!({"source_frame":row.frame,"record_frame":record,"original_file":row.file,"original_sha256":row.sha256,
            "native_cfa_u16le_sha256":hash,"working_rgba_f32le_sha256":fhash,"asset_id":id,"clip_id":clip.id}));
        files.push(path);
        clips.push(clip);
    }
    candidate
        .tracks
        .iter_mut()
        .find(|t| t.id == tid)
        .ok_or("DNG destination track disappeared")?
        .clips
        .extend(clips);
    validate_project(&candidate)?;
    crate::guard::check_project(&candidate, crate::guard::limits())?;
    for (path, row) in files.iter().zip(&m.frames) {
        recheck(path, row.bytes, &row.sha256, MAX_FILE)?;
    }
    recheck(&mp, bytes, digest, MAX_JSON as u64)?;
    let dry = a
        .get("dry_run")
        .map(|v| v.as_bool().ok_or("dry_run must be boolean"))
        .transpose()?
        .unwrap_or(false);
    if !dry {
        ss.project = candidate;
        ss.cache = crate::render::Cache::new();
        ss.fcache.clear();
        ss.audio_decode_cache.clear();
    }
    Ok(
        json!({"dry_run":dry,"no_history":dry,"verified_manifest_sha256":digest,"manifest":m,"track_id":tid,"record_start_frame":start,
        "record_out_exclusive_frame":start+receipts.len() as i64,"frames":receipts,"decoded_domain":"working_scene_linear","unsigned_rgb_intermediate":false,"demosaic":KERNEL,"automatic_white_balance":false,"display_transform_applied":false}),
    )
}

pub fn commands() -> Vec<Command> {
    vec![Command{name:"ingest_verified_dng_sequence",mutates:true,description:"Atomically admit a reviewed native uncompressed classic-TIFF DNG Bayer CFA sequence. Explicit physical 12/14/16-bit codes, both byte orders, active area, rectangular Bayer pattern, per-site black/white and single-illuminant D65 signed camera matrix with consistent reviewed neutral. Native scene-relative Float32 Malvar-He-Cutler 5x5 mirror demosaic, no inferred white balance, hidden linearization, lens correction, scanner calibration, RGB8 intermediate or display transform. Exact original SHA and native complete physical CFA u16le digest per frame, exact record rate, empty unlocked matching managed scene-linear track, dry run; no original writes.",schema:obj(vec![("directory",s("absolute local DNG sequence directory with manifest.json")),("manifest_sha256",s("externally reviewed exact manifest SHA-256")),("track_id",s("empty active unlocked ordinary picture track")),("record_start_frame",json!({"type":"integer","minimum":0,"maximum":MAX_FRAME-1})),("dry_run",json!({"type":"boolean"}))],&["directory","manifest_sha256","track_id","record_start_frame"]),run:ingest}]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile(pattern: [u8; 4]) -> Profile {
        Profile {
            camera_model: "Independent control".into(),
            cfa_pattern: pattern,
            black_level: [Rat::int(1), Rat::int(2), Rat::int(3), Rat::int(4)],
            white_level: 500,
            xyz_d65_to_camera: [
                Rat::int(1),
                Rat::int(0),
                Rat::int(0),
                Rat::int(0),
                Rat::int(1),
                Rat::int(0),
                Rat::int(0),
                Rat::int(0),
                Rat::int(1),
            ],
            as_shot_neutral: [
                Rat::new(3127, 3290).unwrap(),
                Rat::int(1),
                Rat::new(3583, 3290).unwrap(),
            ],
            demosaic: KERNEL.into(),
        }
    }
    fn header() -> Header {
        Header {
            endian: Endian::Little,
            version: [1, 4, 0, 0],
            backward_version: [1, 1, 0, 0],
            sensor_width: 8,
            sensor_height: 8,
            width: 6,
            height: 6,
            active_rect: [1, 1, 6, 6],
            bits: 16,
            rows_per_strip: 8,
            strip_count: 1,
        }
    }
    fn camera(f: &Frame, x: usize, y: usize) -> [f64; 3] {
        let i = (y * f.w + x) * 4;
        crate::color::managed::mv(
            crate::color::managed::rgb_xyz(0),
            [f.d[i] as f64, f.d[i + 1] as f64, f.d[i + 2] as f64],
        )
    }
    #[test]
    fn dng_odd_active_phase_common_plane_scale_and_no_masked_border_leakage() {
        let h = header();
        for pattern in [[0, 1, 1, 2], [2, 1, 1, 0], [1, 0, 2, 1], [1, 2, 0, 1]] {
            let p = profile(pattern);
            let mut a = vec![65535u16; 64];
            let mut b = vec![0u16; 64];
            for y in 0..6 {
                for x in 0..6 {
                    let v = (100 + p.black_level[(y % 2) * 2 + x % 2].num) as u16;
                    a[(y + 1) * 8 + x + 1] = v;
                    b[(y + 1) * 8 + x + 1] = v;
                }
            }
            let fa = demosaic(&a, &h, &p, 0, 1 << 20).unwrap();
            let fb = demosaic(&b, &h, &p, 0, 1 << 20).unwrap();
            assert_eq!(fa.d, fb.d);
            for y in 0..6 {
                for x in 0..6 {
                    let c = camera(&fa, x, y);
                    assert!(c.iter().all(|q| (q - 100. / 496.).abs() < 1e-7));
                    assert_eq!(fa.d[(y * 6 + x) * 4 + 3], 1.);
                }
            }
        }
    }
    #[test]
    fn dng_signed_and_overwhite_measured_photosites_survive_mhc() {
        let h = header();
        let p = profile([0, 1, 1, 2]);
        let mut a = vec![0u16; 64];
        for y in 0..6 {
            for x in 0..6 {
                a[(y + 1) * 8 + x + 1] = p.black_level[(y % 2) * 2 + x % 2].num as u16;
            }
        }
        a[3 * 8 + 3] = 1000; // active red site (2,2)
        a[4 * 8 + 4] = 0; // active blue site (3,3)
        let f = demosaic(&a, &h, &p, 0, 1 << 20).unwrap();
        assert!((camera(&f, 2, 2)[0] - 999. / 496.).abs() < 3e-7);
        assert!((camera(&f, 3, 3)[2] + 4. / 496.).abs() < 3e-7);
        assert!(f.d.iter().any(|x| *x < 0.));
        assert!(f.d.iter().any(|x| *x > 1.));
        let mut bad = p.clone();
        bad.as_shot_neutral[0] = Rat::int(1);
        assert!(bad.validate().is_err());
    }
    #[test]
    fn dng_packed_row_msb_words_and_zero_padding_for_both_endians() {
        for bits in [12, 14] {
            let mut header = header();
            header.bits = bits;
            header.sensor_width = 5;
            header.sensor_height = 4;
            let rows: Vec<u16> = (0..20).map(|i| ((i * 541) % (1 << bits)) as u16).collect();
            let mut raw = Vec::new();
            for row in rows.chunks_exact(5) {
                let mut b = 0u8;
                let mut n = 0;
                for v in row {
                    for i in (0..bits).rev() {
                        b = (b << 1) | ((v >> i) & 1) as u8;
                        n += 1;
                        if n == 8 {
                            raw.push(b);
                            n = 0;
                            b = 0;
                        }
                    }
                }
                if n != 0 {
                    raw.push(b << (8 - n));
                }
            }
            let hash = crate::deps::sha256_hex(
                &rows
                    .iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect::<Vec<_>>(),
            );
            for e in [Endian::Big, Endian::Little] {
                header.endian = e;
                let p = Parsed {
                    header: header.clone(),
                    profile: profile([0, 1, 1, 2]),
                    strips: vec![(0, raw.len())],
                };
                let (got, sha) = mosaic(&raw, &p).unwrap();
                assert_eq!(got, rows);
                assert_eq!(sha, hash);
                let mut bad = raw.clone();
                let last = (5usize * bits as usize).div_ceil(8) - 1;
                bad[last] |= 1;
                assert!(mosaic(&bad, &p).is_err());
            }
        }
    }
}
