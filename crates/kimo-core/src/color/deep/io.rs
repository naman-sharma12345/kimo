//! Single/multipart scanline and one-level tile EXR streaming reader/writer.
//! Every offset/size is bounded before decoding. Tile strips are decoded just
//! once and released row by row; no file-wide sample array is allocated.
use super::{err, Res, Sample, PER_PIXEL};
use exr::prelude::f16;
use flate2::{Decompress, FlushDecompress, Status};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, Metadata},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};
pub(super) type Attrs = BTreeMap<Vec<u8>, (Vec<u8>, Vec<u8>)>;
const MAGIC: [u8; 4] = [0x76, 0x2f, 0x31, 1];
const HEADER_MAX: usize = 1 << 20;
#[path = "io/flat_aov.rs"]
pub(super) mod flat_aov;
#[path = "io/raw.rs"]
pub(super) mod raw;
#[path = "io/zips.rs"]
mod zips;
pub(super) use zips::OutputCompression;
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Layout {
    pub data: [i32; 4],
    pub display: [i32; 4],
    pub(super) meta: Attrs,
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
const TILE_PIXELS: usize = 1_048_576;
const STRIP_PIXELS: usize = 4_194_304;
const MAX_CHUNKS: usize = 262_144;

#[derive(Clone, Copy)]
enum Storage {
    Scan {
        lines: usize,
    },
    Tile {
        tw: usize,
        th: usize,
        nx: usize,
        ny: usize,
    },
}
impl Storage {
    fn tile(w: usize, h: usize, tw: usize, th: usize) -> Res<Self> {
        if !(1..=1024).contains(&tw) || !(1..=1024).contains(&th) || tw * th > TILE_PIXELS {
            return err("deep EXR tile dimensions exceed supported range");
        }
        let nx = w.div_ceil(tw);
        let ny = h.div_ceil(th);
        if nx * ny > MAX_CHUNKS || nx * tw * th > STRIP_PIXELS {
            return err("deep EXR tile table or strip exceeds supported bounds");
        }
        Ok(Self::Tile { tw, th, nx, ny })
    }
    fn chunks(self, h: usize) -> usize {
        match self {
            Self::Scan { lines } => h.div_ceil(lines),
            Self::Tile { nx, ny, .. } => nx * ny,
        }
    }
    fn is_tiled(self) -> bool {
        matches!(self, Self::Tile { .. })
    }
    // (actual width, actual height, count-table width and height)
    fn shape(self, w: usize, h: usize, i: usize) -> (usize, usize, usize, usize) {
        match self {
            Self::Scan { lines } => {
                let ch = lines.min(h - i * lines);
                (w, ch, w, ch)
            }
            Self::Tile { tw, th, nx, .. } => {
                let tx = i % nx;
                let ty = i / nx;
                (tw.min(w - tx * tw), th.min(h - ty * th), tw, th)
            }
        }
    }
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
    chans: Vec<(Option<usize>, usize)>,
    pub selected_channels: BTreeMap<String, String>,
    pub ignored_channels: usize,
    stride: usize,
    codec: u8,
    pub part_index: usize,
    pub part_name: Option<String>,
    pub part_count: usize,
    pub multipart: bool,
    // Record physical presence before the legacy parser supplies shared tags.
    pub explicit_chromaticities: bool,
    pub aces_container: Option<bool>,
    raw_info: Option<(Vec<Channel>, Attrs)>,
    chunks: Vec<Chunk>,
    validated_chunks: usize,
    storage: Storage,
    band: Option<Band>,
    band_limit: usize,
    pub samples: usize,
    sample_limit: usize,
    row_limit: usize,
}
struct Band {
    first: usize,
    rows: Vec<Option<Row>>,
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
    explicit_chromaticities: bool,
    name: Option<String>,
    data: [i32; 4],
    display: [i32; 4],
    w: usize,
    h: usize,
    deep: bool,
    codec: u8,
    storage: Storage,
    chunks: usize,
    chans: Vec<Channel>,

    stride: usize,
}

#[derive(Clone)]
struct Channel {
    name: Vec<u8>,
    kind: i32,
    size: usize,
    p_linear: u8,
}
/// Explicit pass routing: the caller declares that selected RGB is associated
/// with the selected scalar A. Depth is always the physical base Z/ZBack.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Route {
    pub r: Option<String>,
    pub g: Option<String>,
    pub b: Option<String>,
    pub a: String,
}
fn routing(
    p: &Part,
    route: Option<&Route>,
    matte: bool,
) -> Res<(Vec<(Option<usize>, usize)>, BTreeMap<String, String>, usize)> {
    let wanted = [b"R".as_slice(), b"G", b"B", b"A", b"Z", b"ZBack"];
    let mut selected: [Option<&[u8]>; 6] = wanted.map(Some);
    if let Some(r) = route {
        if matte {
            if r.r.is_some() || r.g.is_some() || r.b.is_some() {
                return err("holdout_channels accepts only a; matte RGB is not composited");
            }
        } else if r.r.is_none() || r.g.is_none() || r.b.is_none() {
            return err("explicit deep color routing requires r, g, b and a");
        }
        for (i, v) in [
            r.r.as_deref(),
            r.g.as_deref(),
            r.b.as_deref(),
            Some(r.a.as_str()),
        ]
        .into_iter()
        .enumerate()
        {
            selected[i] = v.map(str::as_bytes);
        }
        // Avoid ambiguous assignments and never reinterpret physical depths
        // as RGB/opacity. ZBack may legitimately be absent.
        let mut names = BTreeSet::new();
        for n in selected.iter().flatten() {
            if n.is_empty() || n.len() > 255 || n.contains(&0) || !names.insert(*n) {
                return err("deep channel routing requires distinct valid names, with base Z/ZBack reserved");
            }
        }
    }
    let exists = |name: &[u8]| p.chans.iter().any(|c| c.name == name);
    if selected[..3]
        .iter()
        .flatten()
        .any(|name| super::has_component_alpha(name, exists))
        || selected[3].is_some_and(|name| super::scalar_opacity_has_components(name, exists))
        || p.attrs.contains_key(b"kimoDeepChromatic".as_slice())
    {
        return err("component-alpha deep optics cannot be flattened, merged or converted as scalar RGBA; use flatten_deep_chromatic or raw data extraction");
    }
    let mut chans = Vec::with_capacity(p.chans.len());
    let mut actual = BTreeMap::new();
    let mut required = 0u8;
    let mut ignored = 0;
    for ch in &p.chans {
        let slot = selected
            .iter()
            .position(|n| n.is_some_and(|v| v == ch.name));
        if let Some(v) = slot {
            if !matches!(ch.kind, 1 | 2) {
                return err(
                    "routed deep color, opacity and depth channels must be HALF or FLOAT, not UINT",
                );
            }
            required |= 1 << v;
            actual.insert(
                ["r", "g", "b", "a", "z", "z_back"][v].into(),
                String::from_utf8(ch.name.clone())?,
            );
        } else {
            if route.is_none() {
                return err("selected deep EXR contains additional channels; provide an explicit channel route instead of silently dropping AOVs");
            }
            ignored += 1;
        }
        chans.push((slot, ch.size));
    }
    if required & 24 != 24 || (!matte && required & 31 != 31) {
        return err("selected deep EXR requires routed R G B A and base Z (holdout may omit RGB)");
    }
    Ok((chans, actual, ignored))
}
/// These are shared multipart header attributes, not independent layers.
/// Optional chromaticities and timeCode inherit from any part defining them.
fn validate_shared(parts: &mut [Part]) -> Res<()> {
    let mut shared: Attrs = Attrs::new();
    let mut aspect = None;
    for p in parts.iter() {
        let a = fixed(&p.attrs, b"pixelAspectRatio", b"float", 4)?;
        let v = f32::from_le_bytes(a.try_into()?);
        if !v.is_finite() || v <= 0. {
            return err("invalid EXR pixel aspect");
        }
        if aspect.is_some_and(|old: f32| old != v) {
            return err("multipart EXR pixel aspect ratios disagree");
        }
        aspect = Some(v);
        for (key, typ, n) in [
            (
                b"chromaticities".as_slice(),
                b"chromaticities".as_slice(),
                32,
            ),
            (b"timeCode", b"timecode", 8),
        ] {
            if p.attrs.contains_key(key) {
                let val = fixed(&p.attrs, key, typ, n)?;
                if key == b"chromaticities"
                    && val
                        .chunks_exact(4)
                        .any(|v| !f32::from_le_bytes(v.try_into().unwrap()).is_finite())
                {
                    return err("nonfinite shared EXR chromaticities");
                }
                if let Some(old) = shared.get(key) {
                    if old.1 != val {
                        return err("multipart EXR shared chromaticities or timeCode disagree");
                    }
                } else {
                    shared.insert(key.to_vec(), (typ.to_vec(), val.to_vec()));
                }
            }
        }
    }
    for p in parts.iter_mut() {
        for (k, v) in &shared {
            p.attrs.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(())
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
        if chunks > MAX_CHUNKS {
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
    validate_shared(&mut result)?;
    Ok((multipart, result))
}
fn parse_part(attrs: Attrs, max_pixels: u64, multipart: bool, max_name: usize) -> Res<Part> {
    let (t, v) = attrs
        .get(b"type".as_slice())
        .ok_or("missing EXR part type")?;
    if t != b"string" {
        return err("invalid EXR part type");
    }
    let (deep, tiled) = match v.as_slice() {
        b"deepscanline" => (true, false),
        b"deeptile" => (true, true),
        b"scanlineimage" if multipart => (false, false),
        b"tiledimage" if multipart => (false, true),
        _ => return err("unsupported EXR part type"),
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
    let storage = if tiled {
        let td = fixed(&attrs, b"tiles", b"tiledesc", 9)?;
        // A single level is explicit. Never discard lower mip/rip levels.
        if !matches!(td[8], 0 | 16) {
            return err("only ONE_LEVEL deep/flat tiled EXR parts are supported");
        }
        Storage::tile(
            w,
            h,
            u32::from_le_bytes(td[0..4].try_into()?) as usize,
            u32::from_le_bytes(td[4..8].try_into()?) as usize,
        )?
    } else {
        if attrs.contains_key(b"tiles".as_slice()) {
            return err("scanline part contains a tile declaration");
        }
        Storage::Scan { lines }
    };
    let chunks = storage.chunks(h);
    if fixed(&attrs, b"chunkCount", b"int", 4)? != (chunks as i32).to_le_bytes() {
        return err("EXR chunk count mismatch");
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
        prev = n.clone();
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
        chans.push(Channel {
            name: n,
            kind: t,
            size,
            p_linear: flag[0],
        });
        stride += size;
    }
    if !ch.is_empty() || chans.is_empty() {
        return err("empty or malformed EXR channel list");
    }
    Ok(Part {
        explicit_chromaticities: attrs.contains_key(b"chromaticities".as_slice()),
        attrs,
        name,
        data,
        display,
        w,
        h,
        deep,
        codec,
        storage,
        chunks,
        chans,
        stride,
    })
}
fn layout(p: &Part) -> Res<Layout> {
    registered_layout(&p.attrs, p.data, p.display, p.w, p.h)
}
fn registered_layout(
    attrs: &Attrs,
    data: [i32; 4],
    display: [i32; 4],
    w: usize,
    h: usize,
) -> Res<Layout> {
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
            let val = fixed(attrs, name, ty, n)?;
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
    if attrs.contains_key(b"timeCode".as_slice()) {
        let v = fixed(attrs, b"timeCode", b"timecode", 8)?;
        meta.insert(b"timeCode".to_vec(), (b"timecode".to_vec(), v.to_vec()));
    }
    if attrs.contains_key(b"multiView".as_slice()) {
        return err("multiview deep EXR not supported");
    }

    Ok(Layout {
        data,
        display,
        meta,
        w,
        h,
    })
}
impl Layout {
    pub fn time_code(&self) -> Option<&[u8]> {
        self.meta
            .get(b"timeCode".as_slice())
            .map(|(_, v)| v.as_slice())
    }
    pub fn compatible(&self, other: &Self, matte: bool) -> bool {
        if self.display != other.display
            || self
                .meta
                .get(b"timeCode".as_slice())
                .zip(other.meta.get(b"timeCode".as_slice()))
                .is_some_and(|(a, b)| a != b)
        {
            return false;
        }
        // Holdout uses only A and Z/ZBack. Its RGB encoding (or absence of
        // RGB) cannot affect extinction, but camera and view still must match.
        let relevant = |name: &[u8]| {
            name != b"timeCode"
                && (!matte
                    || ![
                        b"chromaticities".as_slice(),
                        b"whiteLuminance",
                        b"adoptedNeutral",
                        b"colorInteropID",
                        b"ocioColorSpace",
                        b"oiio:ColorSpace",
                    ]
                    .contains(&name))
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
        self.with_data_window(d, max_pixels)
    }
    /// Change only data coverage, never camera/display registration.
    pub fn with_data_window(&self, d: [i32; 4], max_pixels: u64) -> Res<Self> {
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
        route: Option<&Route>,
        max_pixels: u64,
        sample_limit: usize,
        row_limit: usize,
        band_limit: usize,
        byte_limit: usize,
    ) -> Res<Self> {
        Self::open_impl(
            path,
            part,
            matte,
            route,
            max_pixels,
            sample_limit,
            row_limit,
            band_limit,
            byte_limit,
            false,
        )
    }
    fn open_impl(
        path: &Path,
        part: Option<usize>,
        matte: bool,
        route: Option<&Route>,
        max_pixels: u64,
        sample_limit: usize,
        row_limit: usize,
        band_limit: usize,
        byte_limit: usize,
        raw: bool,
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
        let (chans, selected_channels, ignored_channels) = if raw {
            (Vec::new(), BTreeMap::new(), 0)
        } else {
            routing(p, route, matte)?
        };
        let lay = layout(p)?;
        let raw_info = raw.then(|| (p.chans.clone(), p.attrs.clone()));
        // A container flag is an additional source-color assertion, not a
        // promise that our rewritten deep output is an ACES image container.
        let aces_container = if p.attrs.contains_key(b"acesImageContainerFlag".as_slice()) {
            match fixed(&p.attrs, b"acesImageContainerFlag", b"int", 4)? {
                [0, 0, 0, 0] => Some(false),
                [1, 0, 0, 0] => Some(true),
                _ => return err("invalid ACES image container flag"),
            }
        } else {
            None
        };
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
            let mut declared_bytes = 0u64;
            let mut strip_samples = 0usize;
            for i in 0..sibling.chunks {
                if i % 256 == 0 {
                    crate::guard::check();
                }
                let off = it.next().ok_or("missing EXR chunk offset")?;
                let coord_bytes = if sibling.storage.is_tiled() { 16 } else { 4 };
                let head =
                    coord_bytes + if sibling.deep { 24 } else { 4 } + if multipart { 4 } else { 0 };
                if off < header_end || off.checked_add(head).is_none_or(|v| v > stamp.len()) {
                    return err("invalid EXR chunk offset");
                }
                f.seek(SeekFrom::Start(off))?;
                if multipart && u32::from_le_bytes(bytes(&mut f)?) != id as u32 {
                    return err("EXR chunk points to a different part");
                }
                match sibling.storage {
                    Storage::Scan { lines } => {
                        if i64::from(i32::from_le_bytes(bytes(&mut f)?))
                            != i64::from(sibling.data[1]) + (i * lines) as i64
                        {
                            return err("EXR chunk row mismatch");
                        }
                    }
                    Storage::Tile { nx, .. } => {
                        let x = i32::from_le_bytes(bytes(&mut f)?);
                        let y = i32::from_le_bytes(bytes(&mut f)?);
                        if x != (i % nx) as i32
                            || y != (i / nx) as i32
                            || i32::from_le_bytes(bytes(&mut f)?) != 0
                            || i32::from_le_bytes(bytes(&mut f)?) != 0
                        {
                            return err("EXR chunk tile/level mismatch");
                        }
                        if i % nx == 0 {
                            strip_samples = 0;
                        }
                    }
                }
                let (cw, ch, nw, nh) = sibling.storage.shape(sibling.w, sibling.h, i);
                let actual_count_bytes = cw * ch * 4;
                // SDK uncompressed tiles reserve a nominal-size count table;
                // compressed tiles encode/fallback to the clipped real table.
                let count_bytes = if sibling.codec == 0 {
                    nw * nh * 4
                } else {
                    actual_count_bytes
                };
                let offset = off + head;
                let end = if sibling.deep {
                    let counts = usize::try_from(u64::from_le_bytes(bytes(&mut f)?))?;
                    let packed = usize::try_from(u64::from_le_bytes(bytes(&mut f)?))?;
                    let raw = usize::try_from(u64::from_le_bytes(bytes(&mut f)?))?;
                    if raw % sibling.stride != 0
                        || raw / sibling.stride
                            > if sibling.storage.is_tiled() {
                                band_limit
                            } else {
                                row_limit
                            }
                        || counts == 0
                        || counts > count_bytes
                        || packed > raw
                        || (raw > 0 && packed == 0)
                        || (sibling.codec == 0
                            && ((counts != count_bytes && counts != actual_count_bytes)
                                || packed != raw))
                    {
                        return err("invalid or over-budget deep EXR chunk sizes");
                    }
                    if sibling.storage.is_tiled() {
                        strip_samples = strip_samples
                            .checked_add(raw / sibling.stride)
                            .ok_or("deep tile strip sample overflow")?;
                        if strip_samples > band_limit {
                            return err("deep tile strip exceeds sample/memory bound");
                        }
                    }
                    declared = declared
                        .checked_add(raw / sibling.stride)
                        .ok_or("sample count overflow")?;
                    if declared > sample_limit {
                        return err("deep EXR exceeds total sample budget per part");
                    }
                    if id == part_index {
                        declared_bytes = declared_bytes
                            .checked_add(raw as u64)
                            .ok_or("deep byte count overflow")?;
                        if raw > byte_limit || declared_bytes > (16u64 << 30) {
                            return err("selected deep raw payload exceeds per-chunk or total decoded-byte limit");
                        }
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
                    let decoded = cw
                        .checked_mul(ch)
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
            selected_channels,
            ignored_channels,
            stride: p.stride,
            codec: p.codec,
            chunks,
            validated_chunks: all_chunks,
            storage: p.storage,
            band: None,
            band_limit,
            samples: 0,
            sample_limit,
            row_limit,
            part_index,
            part_name: p.name.clone(),
            part_count: parts.len(),
            multipart,
            explicit_chromaticities: p.explicit_chromaticities,
            aces_container,
            raw_info,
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
    pub fn is_tiled(&self) -> bool {
        self.storage.is_tiled()
    }
    /// Already validated selected declarations. Multi-input composition uses
    /// them to impose an aggregate budget before any output staging.
    pub fn declared_samples(&self) -> u64 {
        self.chunks
            .iter()
            .map(|c| (c.raw / self.stride) as u64)
            .sum()
    }
    pub fn declared_bytes(&self) -> u64 {
        self.chunks.iter().map(|c| c.raw as u64).sum()
    }
    pub fn chunk_count(&self) -> usize {
        self.validated_chunks
    }
    pub fn retained_chunks_bytes(&self) -> usize {
        self.chunks.capacity() * std::mem::size_of::<Chunk>()
    }
    /// Conservative memory plan for the input's current row or tile strip:
    /// count/temp buffers, decompression scratch, original and assembled rows.
    /// A stack sums the plans, even when scratch allocations could be reused.
    pub fn row_plan(&self, i: usize) -> usize {
        match self.storage {
            Storage::Scan { .. } => {
                let c = self.chunks[i];
                let n = c.raw / self.stride;
                (1 << 20) + self.lay.w * 32 + n * 48 + c.raw * 3
            }
            Storage::Tile { tw, th, nx, .. } => {
                let first = i / th * nx;
                let chunks = &self.chunks[first..first + nx];
                let n: usize = chunks.iter().map(|c| c.raw / self.stride).sum();
                let raw = chunks.iter().map(|c| c.raw).max().unwrap_or(0);
                (2 << 20) + nx * tw * th * 32 + n * 160 + raw * 3
            }
        }
    }
    pub fn prepare_row(&mut self, i: usize) -> Res<usize> {
        match self.storage {
            Storage::Scan { .. } => Ok(self.chunks[i].raw / self.stride),
            Storage::Tile { th, nx, .. } => {
                let first = i / th * th;
                if self.band.as_ref().is_none_or(|b| b.first != first) {
                    // All prior rows have been handed to the sequential
                    // compositor. Drop the old strip before reserving the next.
                    if self
                        .band
                        .take()
                        .is_some_and(|b| b.rows.iter().any(Option::is_some))
                    {
                        return err("incomplete deep tile strip consumption");
                    }
                    let begin = i / th * nx;
                    let n: usize = self.chunks[begin..begin + nx]
                        .iter()
                        .map(|c| c.raw / self.stride)
                        .sum();
                    if n > self.band_limit {
                        return err("deep tile strip sample bound exceeded");
                    }
                    // Includes decoded/stitched rows, one compressed tile and
                    // reconstructed counts, sample buffers and Vec growth.
                    crate::resource_limits::reserve(self.row_plan(i))?;
                    let h = th.min(self.lay.h - first);
                    let mut rows: Vec<Row> = (0..h)
                        .map(|_| Row {
                            ends: Vec::with_capacity(self.lay.w),
                            data: Vec::new(),
                        })
                        .collect();
                    for j in begin..begin + nx {
                        crate::guard::check();
                        let tile = self.decode_chunk(j)?;
                        for (out, row) in rows.iter_mut().zip(tile) {
                            let base = out.data.len();
                            if base + row.data.len() > self.row_limit {
                                return err("deep tiled row exceeds sample limit");
                            }
                            out.ends.extend(row.ends.into_iter().map(|n| base + n));
                            out.data.extend(row.data);
                        }
                    }
                    if rows.iter().any(|r| r.ends.len() != self.lay.w) {
                        return err("incomplete decoded deep tile strip");
                    }
                    self.band = Some(Band {
                        first,
                        rows: rows.into_iter().map(Some).collect(),
                    });
                }
                Ok(self
                    .band
                    .as_ref()
                    .and_then(|b| b.rows[i - first].as_ref())
                    .ok_or("deep tile strip row already consumed")?
                    .data
                    .len())
            }
        }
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
        match self.storage {
            Storage::Scan { .. } => {
                let mut rows = self.decode_chunk(i)?;
                rows.pop().ok_or_else(|| "missing deep EXR row".into())
            }
            Storage::Tile { .. } => {
                self.prepare_row(i)?;
                let b = self.band.as_mut().unwrap();
                b.rows[i - b.first]
                    .take()
                    .ok_or_else(|| "missing deep tiled row".into())
            }
        }
    }
    fn decode_payload(
        &mut self,
        i: usize,
        extra_per_sample: usize,
    ) -> Res<(Vec<(Vec<usize>, usize)>, Vec<u8>)> {
        let c = self.chunks[i];
        let (cw, ch, nw, nh) = self.storage.shape(self.lay.w, self.lay.h, i);
        crate::resource_limits::reserve(
            (1 << 20) + nw * nh * 32 + c.raw * 3 + (c.raw / self.stride) * extra_per_sample,
        )?;
        self.f.seek(SeekFrom::Start(c.offset))?;
        let count_size = if self.codec == 0 {
            c.counts
        } else {
            cw * ch * 4
        };
        let counts = unpack(&mut self.f, c.counts, count_size, self.codec)?;
        let ends = self.count_rows(c, cw, ch, &counts)?;
        let raw = unpack(&mut self.f, c.data, c.raw, self.codec)?;
        Ok((ends, raw))
    }
    // Common exact cumulative-count validation for decoded optical/native
    // samples and byte-preserving multipart packaging. No trusted count
    // table shortcut when copying an existing compressed payload.
    fn count_rows(
        &mut self,
        c: Chunk,
        cw: usize,
        ch: usize,
        counts: &[u8],
    ) -> Res<Vec<(Vec<usize>, usize)>> {
        if counts.len() < cw * ch * 4 {
            return err("deep EXR count table is shorter than the real chunk window");
        }
        let mut ends = Vec::with_capacity(ch);
        let mut total = 0usize;
        for y in 0..ch {
            crate::guard::check();
            let mut row = Vec::with_capacity(cw);
            let mut n = 0usize;
            // Count table allocation is the full nominal tile, but actual
            // rows are packed at the clipped width. Only trailing words
            // outside the actual data window are unspecified padding.
            for x in 0..cw {
                let at = (y * cw + x) * 4;
                let next = u32::from_le_bytes(counts[at..at + 4].try_into()?) as usize;
                if next < n || next - n > PER_PIXEL || next > self.row_limit {
                    return err("invalid or excessive cumulative deep sample count");
                }
                row.push(next);
                n = next;
            }
            total = total.checked_add(n).ok_or("deep count overflow")?;
            ends.push((row, n));
        }
        if total.checked_mul(self.stride) != Some(c.raw) {
            return err("EXR sample count table disagrees with chunk payload");
        }
        self.samples = self
            .samples
            .checked_add(total)
            .ok_or("deep sample overflow")?;
        if self.samples > self.sample_limit {
            return err("EXR total sample limit exceeded");
        }
        Ok(ends)
    }
    fn decode_chunk(&mut self, i: usize) -> Res<Vec<Row>> {
        let (ends, raw) = self.decode_payload(i, std::mem::size_of::<Sample>())?;
        let mut at = 0usize;
        let mut rows = Vec::with_capacity(ends.len());
        // Deep tile payload is ordered by real scanline, then by channel,
        // then by pixel/sample within that channel (not channel-major tile).
        for (ends, n) in ends {
            let mut data = vec![Sample::default(); n];
            for &(slot, size) in &self.chans {
                let Some(slot) = slot else {
                    // Byte loss is explicit, and the decompressed size still
                    // includes this channel. Do not coerce utility UINTs,
                    // nonfinite auxiliary values, IDs or normals into RGB.
                    at += n * size;
                    continue;
                };
                for (k, s) in data.iter_mut().enumerate() {
                    if k % 65536 == 0 {
                        crate::guard::check();
                    }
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
            for s in &mut data {
                s.back = s.z.max(s.back);
            }
            rows.push(Row { ends, data });
        }
        if at != raw.len() {
            return err("deep chunk payload did not end at decoded sample boundary");
        }
        Ok(rows)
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
    matte: bool,
    compression: OutputCompression,
    storage: Storage,
    seen_rows: usize,
    band: Vec<Row>,
    band_samples: usize,
    band_limit: usize,
    band_end_bytes: usize,
}
impl Writer {
    pub fn create(
        path: &str,
        lay: &Layout,
        deep: bool,
        tile: Option<[usize; 2]>,
        band_limit: usize,
        compression: OutputCompression,
    ) -> Res<Self> {
        Self::create_with_role(path, lay, deep, false, tile, band_limit, compression)
    }
    pub fn create_matte(
        path: &str,
        lay: &Layout,
        tile: Option<[usize; 2]>,
        band_limit: usize,
        compression: OutputCompression,
    ) -> Res<Self> {
        Self::create_with_role(path, lay, true, true, tile, band_limit, compression)
    }
    fn create_with_role(
        path: &str,
        lay: &Layout,
        deep: bool,
        matte: bool,
        tile: Option<[usize; 2]>,
        band_limit: usize,
        compression: OutputCompression,
    ) -> Res<Self> {
        if !deep && compression != OutputCompression::None {
            return err("ZIPS output applies only to supported deep operations");
        }
        let storage = match tile {
            Some([tw, th]) if deep => Storage::tile(lay.w, lay.h, tw, th)?,
            Some(_) => return err("tiled output is available for deep merge only"),
            None => Storage::Scan { lines: 1 },
        };
        let chunks = storage.chunks(lay.h);
        // Even a zero-sample strip retains one usize end per real pixel and
        // one row header. Charge these before creating an output, independent
        // of the sample-count budget (an almost-empty strip can still be large).
        let band_rows = if let Storage::Tile { th, .. } = storage {
            th.min(lay.h)
        } else {
            0
        };
        let band_end_bytes =
            band_rows * (lay.w * std::mem::size_of::<usize>() + std::mem::size_of::<Row>());
        crate::resource_limits::reserve(chunks * 16 + band_end_bytes + (1 << 20))?;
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
        let channels: &[&[u8]] = if matte {
            &[b"A", b"Z", b"ZBack"]
        } else if deep {
            &[b"A", b"B", b"G", b"R", b"Z", b"ZBack"]
        } else {
            &[b"A", b"B", b"G", b"R"]
        };
        for &n in channels {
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
        attr(
            &mut f,
            b"compression",
            b"compression",
            &[compression.code()],
        )?;
        attr(&mut f, b"lineOrder", b"lineOrder", &[0])?;
        if deep {
            attr(
                &mut f,
                b"type",
                b"string",
                if storage.is_tiled() {
                    b"deeptile"
                } else {
                    b"deepscanline"
                },
            )?;
            attr(&mut f, b"version", b"int", &1i32.to_le_bytes())?;
            attr(
                &mut f,
                b"chunkCount",
                b"int",
                &(chunks as i32).to_le_bytes(),
            )?;
            if let Storage::Tile { tw, th, .. } = storage {
                let mut desc = Vec::with_capacity(9);
                desc.extend_from_slice(&(tw as u32).to_le_bytes());
                desc.extend_from_slice(&(th as u32).to_le_bytes());
                desc.push(0);
                attr(&mut f, b"tiles", b"tiledesc", &desc)?;
            }
        }
        f.write_all(&[0])?;
        let table = f.stream_position()?;
        f.write_all(&vec![0; 8 * chunks])?;
        Ok(Self {
            f,
            table,
            offsets: Vec::with_capacity(chunks),
            lay: lay.clone(),
            deep,
            matte,
            compression,
            storage,
            seen_rows: 0,
            band: Vec::with_capacity(band_rows),
            band_samples: 0,
            band_limit,
            band_end_bytes,
        })
    }
    pub fn retained_bytes(&self) -> usize {
        self.band_end_bytes
            + self.band_samples * 2 * std::mem::size_of::<Sample>()
            + self.offsets.capacity() * std::mem::size_of::<u64>()
            + (1 << 20)
    }
    fn begin(&mut self) -> Res<()> {
        if self.seen_rows >= self.lay.h || self.storage.is_tiled() {
            return err("unexpected extra EXR scanline");
        }
        self.offsets.push(self.f.stream_position()?);
        self.f
            .write_all(&(self.lay.data[1] + self.seen_rows as i32).to_le_bytes())?;
        self.seen_rows += 1;
        Ok(())
    }
    pub fn deep_row(&mut self, row: Row) -> Res<()> {
        if !self.deep || row.ends.len() != self.lay.w || self.seen_rows >= self.lay.h {
            return err("unexpected deep EXR output row");
        }
        match self.storage {
            Storage::Scan { .. } => {
                self.begin()?;
                let size = row.data.len() * if self.matte { 12 } else { 24 };
                let retained = self.retained_bytes() as u64
                    + row.ends.capacity() as u64 * 8
                    + row.data.capacity() as u64 * std::mem::size_of::<Sample>() as u64;
                let matte = self.matte;
                zips::write_blocks(
                    &mut self.f,
                    self.compression,
                    self.lay.w * 4,
                    size,
                    retained,
                    |f| {
                        for &n in &row.ends {
                            f.write_all(&(n as u32).to_le_bytes())?;
                        }
                        Ok(())
                    },
                    |f| write_samples(f, &row.data, matte),
                )?;
            }
            Storage::Tile { th, .. } => {
                if self.band.is_empty() {
                    crate::resource_limits::reserve(self.band_end_bytes + (1 << 20))?;
                }
                self.band_samples = self
                    .band_samples
                    .checked_add(row.data.len())
                    .ok_or("output deep tile sample overflow")?;
                let bytes =
                    self.band_end_bytes + self.band_samples * 2 * std::mem::size_of::<Sample>();
                if self.band_samples > self.band_limit
                    || bytes as u64 > crate::resource_limits::current().memory_bytes
                {
                    return err("output deep tile strip exceeds sample/memory bound; use smaller tiles or scanlines");
                }
                self.band.push(row);
                self.seen_rows += 1;
                if self.band.len() == th || self.seen_rows == self.lay.h {
                    self.flush_tile_band()?;
                }
            }
        }
        Ok(())
    }
    fn flush_tile_band(&mut self) -> Res<()> {
        let Storage::Tile { tw, th, nx, .. } = self.storage else {
            return err("expected tiled output");
        };
        let ty = (self.seen_rows - self.band.len()) / th;
        for tx in 0..nx {
            crate::guard::check();
            let x0 = tx * tw;
            let cw = tw.min(self.lay.w - x0);
            let samples = |row: &Row| {
                let from = if x0 == 0 { 0 } else { row.ends[x0 - 1] };
                let to = row.ends[x0 + cw - 1];
                (from, to)
            };
            let total: usize = self
                .band
                .iter()
                .map(|row| {
                    let (from, to) = samples(row);
                    to - from
                })
                .sum();
            let size = total * if self.matte { 12 } else { 24 };
            self.offsets.push(self.f.stream_position()?);
            for v in [tx as i32, ty as i32, 0, 0] {
                self.f.write_all(&v.to_le_bytes())?;
            }
            let pixels = self.compression.count_pixels(tw * th, self.band.len() * cw);
            let retained = self.retained_bytes() as u64;
            let band = &self.band;
            let matte = self.matte;
            zips::write_blocks(
                &mut self.f,
                self.compression,
                pixels * 4,
                size,
                retained,
                |f| {
                    for row in band {
                        let (from, _) = samples(row);
                        for x in 0..cw {
                            f.write_all(&((row.ends[x0 + x] - from) as u32).to_le_bytes())?;
                        }
                    }
                    // Only NONE retains nominal-size trailing zero padding.
                    for _ in band.len() * cw..pixels {
                        f.write_all(&0u32.to_le_bytes())?;
                    }
                    Ok(())
                },
                |f| {
                    for row in band {
                        let (from, to) = samples(row);
                        write_samples(f, &row.data[from..to], matte)?;
                    }
                    Ok(())
                },
            )?;
        }
        self.band.clear();
        self.band_samples = 0;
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
        if self.seen_rows != self.lay.h
            || self.offsets.len() != self.storage.chunks(self.lay.h)
            || !self.band.is_empty()
        {
            return err("incomplete EXR rows or tiles");
        }
        self.f.seek(SeekFrom::Start(self.table))?;
        for o in self.offsets {
            self.f.write_all(&o.to_le_bytes())?;
        }
        self.f.flush()?;
        Ok(())
    }
}

fn write_samples(f: &mut (impl Write + ?Sized), samples: &[Sample], matte: bool) -> Res<()> {
    let channels: &[usize] = if matte {
        &[3, 4, 5]
    } else {
        &[3, 2, 1, 0, 4, 5]
    };
    for &slot in channels {
        for (k, s) in samples.iter().enumerate() {
            if k % 65536 == 0 {
                crate::guard::check();
            }
            let c = match slot {
                4 => s.z,
                5 => s.back,
                _ => s.rgba[slot],
            };
            f.write_all(&c.to_le_bytes())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tile_budget_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            for _ in 0..64 {
                let path = std::env::temp_dir().join(format!(
                    "kimo-tile-end-budget-{}-{stamp}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match std::fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("create deep EXR budget fixture directory: {e}"),
                }
            }
            panic!("cannot allocate unique deep EXR budget fixture directory");
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn nearly_empty_large_output_strip_admission_accounts_for_pixel_ends() {
        let mut limits = crate::resource_limits::current();
        limits.memory_bytes = 16 << 20;
        let _scope = crate::resource_limits::install(limits);
        let scratch = Scratch::new();
        let path = scratch.0.join("must-not-publish.exr");
        let lay = Layout {
            data: [0, 0, 4095, 1023],
            display: [0, 0, 4095, 1023],
            w: 4096,
            h: 1024,
            meta: Attrs::new(),
        };
        let result = Writer::create(
            path.to_str().unwrap(),
            &lay,
            true,
            Some([1024, 1024]),
            1,
            OutputCompression::None,
        );
        assert!(
            result.is_err(),
            "an empty pixel strip still requires its count/row storage"
        );
        assert!(!path.exists());
    }
}
