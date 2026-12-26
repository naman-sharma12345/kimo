//! Limited single/multipart scanline EXR reader/writer. Bound and check the offset table,
//! row sizes and cumulative counts before creating a single Sample. There
//! is no file-wide sample array and no allocation derived from packed bytes
//! without a checked uncompressed bound.
use super::{err, Res, Sample, PER_PIXEL};
use exr::prelude::f16;
use flate2::{Decompress, FlushDecompress, Status};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, Metadata},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};
type Attrs = BTreeMap<Vec<u8>, (Vec<u8>, Vec<u8>)>;
const MAGIC: [u8; 4] = [0x76, 0x2f, 0x31, 1];
const HEADER_MAX: usize = 1 << 20;
const RGBAZ: [&[u8]; 6] = [b"R", b"G", b"B", b"A", b"Z", b"ZBack"];
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Layout {
    pub data: [i32; 4],
    pub display: [i32; 4],
    meta: Attrs,
    pub w: usize,
    pub h: usize,
}
fn bytes<const N: usize>(r: &mut impl Read) -> Res<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b)?;
    Ok(b)
}
fn cstring(r: &mut impl Read, max: usize) -> Res<Vec<u8>> {
    let mut result = Vec::new();
    loop {
        let b = bytes::<1>(r)?[0];
        if b == 0 {
            return Ok(result);
        }
        if result.len() == max {
            return err("EXR string exceeds supported length");
        }
        result.push(b);
    }
}
fn fixed<'a>(map: &'a Attrs, key: &[u8], typ: &[u8], n: usize) -> Res<&'a [u8]> {
    let (t, b) = map
        .get(key)
        .ok_or_else(|| format!("missing EXR attribute {}", String::from_utf8_lossy(key)))?;
    if t != typ || b.len() != n {
        return err("unexpected EXR attribute type or size");
    }
    Ok(b)
}
fn geom(b: &[u8], max_pixels: u64) -> Res<([i32; 4], usize, usize)> {
    let a: [i32; 4] =
        std::array::from_fn(|i| i32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap()));
    let (w, h) = (
        i64::from(a[2]) - i64::from(a[0]) + 1,
        i64::from(a[3]) - i64::from(a[1]) + 1,
    );
    if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || (w * h) as u64 > max_pixels {
        return err("EXR window exceeds pixel or dimension limit");
    }
    Ok((a, w as usize, h as usize))
}
#[derive(Clone, Copy)]
struct Chunk {
    offset: u64,
    counts: usize,
    data: usize,
    raw: usize,
}
pub(super) struct Reader {
    f: BufReader<File>,
    stamp: Metadata,
    pub lay: Layout,
    chans: Vec<(usize, usize)>,
    stride: usize,
    codec: u8,
    pub part_index: usize,
    pub part_name: Option<String>,
    chunks: Vec<Chunk>,
    pub samples: usize,
    sample_limit: usize,
    row_limit: usize,
}
pub(super) struct Row {
    pub ends: Vec<usize>,
    pub data: Vec<Sample>,
}
impl Row {
    pub fn pixel(&self, i: usize) -> &[Sample] {
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.data[start..self.ends[i]]
    }
}

struct Part {
    attrs: Attrs,
    name: Option<String>,
    data: [i32; 4],
    display: [i32; 4],
    w: usize,
    h: usize,
    deep: bool,
    codec: u8,
    lines: usize,
    chunks: usize,
    // Some(slot) for the six supported deep base channels, None for siblings.
    chans: Vec<(Option<usize>, usize)>,
    stride: usize,
}

fn parse_parts(f: &mut BufReader<File>, max_pixels: u64) -> Res<(bool, Vec<Part>)> {
    if bytes::<4>(f)? != MAGIC {
        return err("not an OpenEXR file");
    }
    let flags = u32::from_le_bytes(bytes(f)?);
    // Single deep or multipart deep bit, v2 only; reject tiled-single bit.
    if flags & !0x1c00 != 2 || flags & 0x800 == 0 {
        return err("requires OpenEXR v2 containing deep data");
    }
    let multipart = flags & 0x1000 != 0;
    let max_name = if flags & 0x400 != 0 { 255 } else { 31 };
    let mut hdr = f.take(HEADER_MAX as u64);
    let mut result = Vec::new();
    let mut names = BTreeSet::new();
    let mut chunks = 0usize;
    loop {
        let mut attrs = Attrs::new();
        loop {
            let name = cstring(&mut hdr, max_name)?;
            if name.is_empty() {
                break;
            }
            let ty = cstring(&mut hdr, max_name)?;
            let n = u32::from_le_bytes(bytes(&mut hdr)?) as usize;
            if n > hdr.limit() as usize || attrs.len() >= 256 {
                return err("deep EXR header exceeds limit");
            }
            let mut v = vec![0; n];
            hdr.read_exact(&mut v)?;
            if attrs.insert(name, (ty, v)).is_some() {
                return err("duplicate EXR header attribute");
            }
        }
        // Multipart headers are terminated by an extra empty header.
        if attrs.is_empty() && multipart && !result.is_empty() {
            break;
        }
        if result.len() == 64 {
            return err("deep EXR supports at most 64 multipart headers");
        }
        let p = parse_part(attrs, max_pixels, multipart, max_name)?;
        if let Some(n) = &p.name {
            if !names.insert(n.clone()) {
                return err("duplicate multipart EXR part name");
            }
        }
        if let Some(prev) = result.first() {
            let prev: &Part = prev;
            if prev.display != p.display {
                return err("multipart EXR display windows disagree");
            }
        }
        chunks = chunks
            .checked_add(p.chunks)
            .ok_or("EXR chunk count overflow")?;
        if chunks > 262_144 {
            return err("multipart EXR chunk table exceeds limit");
        }
        result.push(p);
        if !multipart {
            break;
        }
    }
    if !result.iter().any(|p| p.deep) {
        return err("deep flag without a deep EXR part");
    }
    Ok((multipart, result))
}
fn parse_part(attrs: Attrs, max_pixels: u64, multipart: bool, max_name: usize) -> Res<Part> {
    let (t, v) = attrs
        .get(b"type".as_slice())
        .ok_or("missing EXR part type")?;
    if t != b"string" {
        return err("invalid EXR part type");
    }
    let deep =
        match v.as_slice() {
            b"deepscanline" => true,
            b"scanlineimage" if multipart => false,
            _ => return err(
                "deep compositor supports scanline parts only (no tiled or other EXR part types)",
            ),
        };
    if deep && fixed(&attrs, b"version", b"int", 4)? != 1i32.to_le_bytes() {
        return err("requires deep data version 1");
    }
    let name = if let Some((t, v)) = attrs.get(b"name".as_slice()) {
        if t != b"string" || v.is_empty() || v.len() > 255 || v.contains(&0) {
            return err("invalid EXR part name");
        }
        Some(std::str::from_utf8(v)?.to_owned())
    } else if multipart {
        return err("multipart EXR part name required");
    } else {
        None
    };
    let (data, w, h) = geom(fixed(&attrs, b"dataWindow", b"box2i", 16)?, max_pixels)?;
    let (display, _, _) = geom(fixed(&attrs, b"displayWindow", b"box2i", 16)?, max_pixels)?;
    if fixed(&attrs, b"lineOrder", b"lineOrder", 1)?[0] > 2 {
        return err("invalid EXR line order");
    }
    let codec = fixed(&attrs, b"compression", b"compression", 1)?[0];
    // Flat siblings are never decompressed. These are the standard scanline
    // block dimensions for the known compression methods, not a claim to
    // support these codecs as deep samples.
    let lines = match codec {
        0..=2 => 1,
        3 | 5 if !deep => 16,
        4 | 6 | 7 | 8 if !deep => 32,
        9 if !deep => 256,
        _ => return err("unsupported deep EXR or sibling compression"),
    };
    let chunks = h.div_ceil(lines);
    if fixed(&attrs, b"chunkCount", b"int", 4)? != (chunks as i32).to_le_bytes() {
        return err("EXR scanline chunk count mismatch");
    }
    let (ct, ch) = attrs
        .get(b"channels".as_slice())
        .ok_or("missing channels")?;
    if ct != b"chlist" {
        return err("invalid channels attribute");
    }
    let mut ch = ch.as_slice();
    let mut chans = Vec::new();
    let mut prev = Vec::new();
    let mut stride = 0usize;
    loop {
        let n = cstring(&mut ch, max_name)?;
        if n.is_empty() {
            break;
        }
        if n <= prev || chans.len() >= 256 {
            return err("repeated, unsorted or excessive EXR channels");
        }
        let slot = RGBAZ.iter().position(|v| *v == n);
        prev = n;
        let t = i32::from_le_bytes(bytes(&mut ch)?);
        let size = match t {
            0 | 2 => 4,
            1 => 2,
            _ => return err("invalid EXR sample type"),
        };
        // Retain exact type for selected channels (UINT support is only for skipped parts).
        let flag = bytes::<4>(&mut ch)?;
        if flag[0] > 1 || flag[1..] != [0; 3] {
            return err("invalid EXR channel flags");
        }
        for _ in 0..2 {
            if i32::from_le_bytes(bytes(&mut ch)?) != 1 {
                return err("EXR scanline selection requires unit sampling in all parts");
            }
        }
        chans.push((if t == 0 { None } else { slot }, size));
        stride += size;
    }
    if !ch.is_empty() || chans.is_empty() {
        return err("empty or malformed EXR channel list");
    }
    Ok(Part {
        attrs,
        name,
        data,
        display,
        w,
        h,
        deep,
        codec,
        lines,
        chunks,
        chans,
        stride,
    })
}
fn layout(p: &Part) -> Res<Layout> {
    let attrs = &p.attrs;
    let mut meta = Attrs::new();
    for (name, ty, n, required) in [
        (b"pixelAspectRatio".as_slice(), b"float".as_slice(), 4, true),
        (b"screenWindowWidth", b"float", 4, true),
        (b"screenWindowCenter", b"v2f", 8, true),
        (b"chromaticities", b"chromaticities", 32, false),
        (b"whiteLuminance", b"float", 4, false),
        (b"adoptedNeutral", b"v2f", 8, false),
        (b"worldToCamera", b"m44f", 64, false),
        (b"worldToNDC", b"m44f", 64, false),
    ] {
        if required || attrs.contains_key(name) {
            let val = fixed(&attrs, name, ty, n)?;
            for v in val.chunks_exact(4) {
                let x = f32::from_le_bytes(v.try_into()?);
                if !x.is_finite() || (name == b"pixelAspectRatio" && x <= 0.) {
                    return err("invalid EXR camera/color metadata");
                }
            }
            meta.insert(name.to_vec(), (ty.to_vec(), val.to_vec()));
        }
    }
    for name in [
        b"colorInteropID".as_slice(),
        b"ocioColorSpace",
        b"oiio:ColorSpace",
        b"view",
    ] {
        if let Some((kind, value)) = attrs.get(name) {
            if kind != b"string"
                || value.is_empty()
                || value.len() > 4096
                || value.contains(&0)
                || std::str::from_utf8(value).is_err()
            {
                return err("invalid EXR color identifier or view");
            }
            meta.insert(name.to_vec(), (kind.clone(), value.clone()));
        }
    }
    if attrs.contains_key(b"multiView".as_slice()) {
        return err("multiview deep EXR not supported");
    }

    Ok(Layout {
        data: p.data,
        display: p.display,
        meta,
        w: p.w,
        h: p.h,
    })
}
impl Layout {
    pub fn compatible(&self, other: &Self, matte: bool) -> bool {
        if self.display != other.display {
            return false;
        }
        // Holdout uses only A and Z/ZBack. Its RGB encoding (or absence of
        // RGB) cannot affect extinction, but camera and view still must match.
        let relevant = |name: &[u8]| {
            !matte
                || ![
                    b"chromaticities".as_slice(),
                    b"whiteLuminance",
                    b"adoptedNeutral",
                    b"colorInteropID",
                    b"ocioColorSpace",
                    b"oiio:ColorSpace",
                ]
                .contains(&name)
        };
        self.meta
            .iter()
            .filter(|(k, _)| relevant(k))
            .eq(other.meta.iter().filter(|(k, _)| relevant(k)))
    }
    pub fn union(&self, other: &Self, max_pixels: u64) -> Res<Self> {
        let d = [
            self.data[0].min(other.data[0]),
            self.data[1].min(other.data[1]),
            self.data[2].max(other.data[2]),
            self.data[3].max(other.data[3]),
        ];
        let bytes: Vec<_> = d.into_iter().flat_map(i32::to_le_bytes).collect();
        let (data, w, h) = geom(&bytes, max_pixels)?;
        Ok(Self {
            data,
            w,
            h,
            ..self.clone()
        })
    }
}
impl Reader {
    pub fn open(
        path: &Path,
        part: Option<usize>,
        matte: bool,
        max_pixels: u64,
        sample_limit: usize,
        row_limit: usize,
    ) -> Res<Self> {
        if !path.metadata()?.is_file() {
            return err("deep EXR source must be a regular file");
        }
        let f = File::open(path)?;
        let stamp = f.metadata()?;
        if !stamp.is_file() {
            return err("deep EXR source must be a regular file");
        }
        let mut f = BufReader::new(f);
        let (multipart, parts) = parse_parts(&mut f, max_pixels)?;
        if multipart && part.is_none() {
            return err("multipart deep EXR requires an explicit part index");
        }
        let part_index = part.unwrap_or(0);
        let p = parts
            .get(part_index)
            .ok_or("deep EXR part index out of range")?;
        if !p.deep {
            return err("selected EXR part is flat, not deep");
        }
        let mut chans = Vec::new();
        let mut required = 0;
        for &(slot, n) in &p.chans {
            let v=slot.ok_or("selected deep EXR supports only HALF/FLOAT R G B A Z and optional ZBack; extra or UINT channels refused")?;
            required |= 1 << v;
            chans.push((v, n));
        }
        if required & 24 != 24 || (!matte && required & 31 != 31) {
            return err("selected deep EXR requires R G B A Z (holdout may omit RGB)");
        }
        let lay = layout(p)?;
        // Every part's offset table and every chunk header are validated, even
        // when another part is selected. Never trust a selected offset into
        // unselected payload bytes or decompress an unselected chunk.
        let all_chunks: usize = parts.iter().map(|p| p.chunks).sum();
        crate::resource_limits::reserve(all_chunks * 56 + 1_048_576)?;
        let mut offsets = Vec::with_capacity(all_chunks);
        for _ in 0..all_chunks {
            offsets.push(u64::from_le_bytes(bytes(&mut f)?));
        }
        let header_end = f.stream_position()?;
        let mut ranges = Vec::with_capacity(all_chunks);
        let mut chunks = Vec::with_capacity(p.chunks);
        let mut it = offsets.into_iter();
        for (id, sibling) in parts.iter().enumerate() {
            let mut declared = 0usize;
            for i in 0..sibling.chunks {
                if i % 256 == 0 {
                    crate::guard::check();
                }
                let off = it.next().ok_or("missing EXR chunk offset")?;
                let head = if sibling.deep { 28 } else { 8 } + if multipart { 4 } else { 0 };
                if off < header_end || off.checked_add(head).is_none_or(|v| v > stamp.len()) {
                    return err("invalid EXR chunk offset");
                }
                f.seek(SeekFrom::Start(off))?;
                if multipart && u32::from_le_bytes(bytes(&mut f)?) != id as u32 {
                    return err("EXR chunk points to a different part");
                }
                if i64::from(i32::from_le_bytes(bytes(&mut f)?))
                    != i64::from(sibling.data[1]) + (i * sibling.lines) as i64
                {
                    return err("EXR chunk row mismatch");
                }
                let offset = off + head;
                let end = if sibling.deep {
                    let counts = usize::try_from(u64::from_le_bytes(bytes(&mut f)?))?;
                    let packed = usize::try_from(u64::from_le_bytes(bytes(&mut f)?))?;
                    let raw = usize::try_from(u64::from_le_bytes(bytes(&mut f)?))?;
                    if raw % sibling.stride != 0
                        || raw / sibling.stride > row_limit
                        || counts == 0
                        || counts > sibling.w * 4
                        || packed > raw
                        || (raw > 0 && packed == 0)
                        || (sibling.codec == 0 && (counts != sibling.w * 4 || packed != raw))
                    {
                        return err("invalid or over-budget deep EXR row sizes");
                    }
                    declared = declared
                        .checked_add(raw / sibling.stride)
                        .ok_or("sample count overflow")?;
                    if declared > sample_limit {
                        return err("deep EXR exceeds total sample budget per part");
                    }
                    if id == part_index {
                        chunks.push(Chunk {
                            offset,
                            counts,
                            data: packed,
                            raw,
                        });
                    }
                    offset
                        .checked_add(counts as u64)
                        .and_then(|v| v.checked_add(packed as u64))
                        .ok_or("EXR chunk size overflow")?
                } else {
                    let n = i32::from_le_bytes(bytes(&mut f)?);
                    let decoded = sibling
                        .w
                        .checked_mul(sibling.lines.min(sibling.h - i * sibling.lines))
                        .and_then(|v| v.checked_mul(sibling.stride))
                        .ok_or("flat sibling chunk size overflow")?;
                    if n <= 0
                        || n as usize > decoded
                        || (sibling.codec == 0 && n as usize != decoded)
                    {
                        return err("invalid flat sibling chunk size");
                    }
                    offset
                        .checked_add(n as u64)
                        .ok_or("EXR chunk size overflow")?
                };
                if end > stamp.len() {
                    return err("EXR chunk exceeds file length");
                }
                ranges.push((off, end));
            }
        }
        ranges.sort_unstable();
        if ranges.windows(2).any(|p| p[0].1 > p[1].0) {
            return err("overlapping EXR chunk storage");
        }
        Ok(Self {
            f,
            stamp,
            lay,
            chans,
            stride: p.stride,
            codec: p.codec,
            chunks,
            samples: 0,
            sample_limit,
            row_limit,
            part_index,
            part_name: p.name.clone(),
        })
    }
    pub fn input_row(&self, y: i64) -> Option<usize> {
        if y < i64::from(self.lay.data[1]) || y > i64::from(self.lay.data[3]) {
            None
        } else {
            Some((y - i64::from(self.lay.data[1])) as usize)
        }
    }
    pub fn pixel<'a>(&self, row: Option<&'a Row>, x: i64) -> &'a [Sample] {
        if x < i64::from(self.lay.data[0]) || x > i64::from(self.lay.data[2]) {
            return &[];
        }
        row.map_or(&[], |r| r.pixel((x - i64::from(self.lay.data[0])) as usize))
    }
    pub fn row_samples(&self, i: usize) -> usize {
        self.chunks[i].raw / self.stride
    }
    pub fn unchanged(&self) -> Res<()> {
        let m = self.f.get_ref().metadata()?;
        if m.len() != self.stamp.len() || m.modified().ok() != self.stamp.modified().ok() {
            err("deep EXR input changed during processing")
        } else {
            Ok(())
        }
    }
    pub fn row(&mut self, i: usize) -> Res<Row> {
        let c = self.chunks[i];
        self.f.seek(SeekFrom::Start(c.offset))?;
        let raw = unpack(&mut self.f, c.counts, self.lay.w * 4, self.codec)?;
        let mut ends = Vec::with_capacity(self.lay.w);
        let mut n = 0;
        for b in raw.chunks_exact(4) {
            let next = u32::from_le_bytes(b.try_into()?) as usize;
            if next < n || next - n > PER_PIXEL || next > self.row_limit {
                return err("invalid or excessive cumulative deep sample count");
            }
            ends.push(next);
            n = next;
        }
        if n * self.stride != c.raw {
            return err("EXR sample count table disagrees with row payload");
        }
        self.samples = self.samples.checked_add(n).ok_or("deep sample overflow")?;
        if self.samples > self.sample_limit {
            return err("EXR total sample limit exceeded");
        }
        let raw = unpack(&mut self.f, c.data, c.raw, self.codec)?;
        let mut samples = vec![Sample::default(); n];
        let mut at = 0;
        for &(slot, size) in &self.chans {
            for s in &mut samples {
                let v = if size == 4 {
                    f32::from_le_bytes(raw[at..at + 4].try_into()?)
                } else {
                    f16::from_bits(u16::from_le_bytes(raw[at..at + 2].try_into()?)).to_f32()
                };
                at += size;
                if !v.is_finite()
                    || (slot >= 4 && v < 0.)
                    || (slot == 3 && !(0.0..=1.0).contains(&v))
                {
                    return err("invalid deep EXR sample (finite RGB, 0..1 opacity, nonnegative finite Z required)");
                }
                match slot {
                    0..=3 => s.rgba[slot] = v,
                    4 => s.z = v,
                    _ => s.back = v,
                }
            }
        }
        // Absent ZBack and ZBack <= Z both denote points in the OpenEXR model.
        for s in &mut samples {
            s.back = s.z.max(s.back);
        }
        Ok(Row {
            ends,
            data: samples,
        })
    }
}
fn unpack(f: &mut impl Read, packed: usize, raw: usize, codec: u8) -> Res<Vec<u8>> {
    let mut b = vec![0; packed];
    f.read_exact(&mut b)?;
    if packed == raw {
        return Ok(b);
    }
    let mut diffs;
    match codec {
        1 => {
            diffs = Vec::with_capacity(raw);
            let mut i = 0;
            while i < b.len() {
                let run = b[i] as i8;
                i += 1;
                if run < 0 {
                    let n = usize::from(run.unsigned_abs());
                    if n > b.len() - i || n > raw - diffs.len() {
                        return err("invalid deep EXR RLE literal");
                    }
                    diffs.extend_from_slice(&b[i..i + n]);
                    i += n;
                } else {
                    let n = run as usize + 1;
                    if i == b.len() || n > raw - diffs.len() {
                        return err("invalid deep EXR RLE repeat");
                    }
                    diffs.resize(diffs.len() + n, b[i]);
                    i += 1;
                }
            }
            if diffs.len() != raw {
                return err("invalid deep EXR RLE stream length");
            }
        }
        2 => {
            // Exact bounded decode, including end-of-stream and consumed input.
            diffs = vec![0; raw + 1];
            let mut d = Decompress::new(true);
            if d.decompress(&b, &mut diffs, FlushDecompress::Finish)? != Status::StreamEnd
                || d.total_in() != packed as u64
                || d.total_out() != raw as u64
            {
                return err("invalid deep EXR ZIPS stream length");
            }
            diffs.truncate(raw);
        }
        _ => return err("packed deep EXR row without supported compression"),
    }
    for i in 1..raw {
        diffs[i] = diffs[i].wrapping_add(diffs[i - 1]).wrapping_sub(128);
    }
    b.resize(raw, 0);
    let half = raw.div_ceil(2);
    for (i, x) in b.iter_mut().enumerate() {
        *x = diffs[(i / 2) + if i % 2 == 1 { half } else { 0 }];
    }
    Ok(b)
}
pub(super) struct Writer {
    f: BufWriter<File>,
    table: u64,
    offsets: Vec<u64>,
    lay: Layout,
    deep: bool,
}
impl Writer {
    pub fn create(path: &str, lay: &Layout, deep: bool) -> Res<Self> {
        let mut f = BufWriter::new(File::create(path)?);
        f.write_all(&MAGIC)?;
        f.write_all(&(if deep { 0x802u32 } else { 2 }).to_le_bytes())?;
        let attr = |f: &mut BufWriter<File>, name: &[u8], ty: &[u8], v: &[u8]| -> Res<()> {
            for s in [name, ty] {
                f.write_all(s)?;
                f.write_all(&[0])?;
            }
            f.write_all(&(v.len() as i32).to_le_bytes())?;
            f.write_all(v)?;
            Ok(())
        };
        let mut list = Vec::new();
        for &n in &[b"A".as_slice(), b"B", b"G", b"R", b"Z", b"ZBack"][..if deep { 6 } else { 4 }] {
            list.extend_from_slice(n);
            list.push(0);
            list.extend_from_slice(&2i32.to_le_bytes());
            list.extend_from_slice(&[0; 4]);
            list.extend_from_slice(&1i32.to_le_bytes());
            list.extend_from_slice(&1i32.to_le_bytes());
        }
        list.push(0);
        attr(&mut f, b"channels", b"chlist", &list)?;
        for (name, b) in [
            (b"dataWindow".as_slice(), lay.data),
            (b"displayWindow", lay.display),
        ] {
            let vals: Vec<u8> = b.into_iter().flat_map(i32::to_le_bytes).collect();
            attr(&mut f, name, b"box2i", &vals)?;
        }
        for (k, (t, v)) in &lay.meta {
            attr(&mut f, k, t, v)?;
        }
        attr(&mut f, b"compression", b"compression", &[0])?;
        attr(&mut f, b"lineOrder", b"lineOrder", &[0])?;
        if deep {
            attr(&mut f, b"type", b"string", b"deepscanline")?;
            attr(&mut f, b"version", b"int", &1i32.to_le_bytes())?;
            attr(&mut f, b"chunkCount", b"int", &(lay.h as i32).to_le_bytes())?;
        }
        f.write_all(&[0])?;
        let table = f.stream_position()?;
        f.write_all(&vec![0; 8 * lay.h])?;
        Ok(Self {
            f,
            table,
            offsets: Vec::with_capacity(lay.h),
            lay: lay.clone(),
            deep,
        })
    }
    fn begin(&mut self) -> Res<()> {
        let i = self.offsets.len();
        if i >= self.lay.h {
            return err("unexpected extra EXR row");
        }
        self.offsets.push(self.f.stream_position()?);
        self.f
            .write_all(&(self.lay.data[1] + i as i32).to_le_bytes())?;
        Ok(())
    }
    pub fn deep_row(&mut self, row: &Row) -> Res<()> {
        if !self.deep {
            return err("expected deep EXR output");
        }
        self.begin()?;
        let size = row.data.len() * 24;
        for n in [self.lay.w * 4, size, size] {
            self.f.write_all(&(n as u64).to_le_bytes())?;
        }
        for &n in &row.ends {
            self.f.write_all(&(n as u32).to_le_bytes())?;
        }
        for slot in [3, 2, 1, 0, 4, 5] {
            for s in &row.data {
                let c = match slot {
                    4 => s.z,
                    5 => s.back,
                    _ => s.rgba[slot],
                };
                self.f.write_all(&c.to_le_bytes())?;
            }
        }
        Ok(())
    }
    pub fn flat_row(&mut self, row: &[[f32; 4]]) -> Res<()> {
        if self.deep {
            return err("expected flat EXR output");
        }
        self.begin()?;
        self.f.write_all(&((16 * row.len()) as i32).to_le_bytes())?;
        for slot in [3, 2, 1, 0] {
            for p in row {
                self.f.write_all(&p[slot].to_le_bytes())?;
            }
        }
        Ok(())
    }
    pub fn finish(mut self) -> Res<()> {
        if self.offsets.len() != self.lay.h {
            return err("incomplete EXR rows");
        }
        self.f.seek(SeekFrom::Start(self.table))?;
        for o in self.offsets {
            self.f.write_all(&o.to_le_bytes())?;
        }
        self.f.flush()?;
        Ok(())
    }
}
