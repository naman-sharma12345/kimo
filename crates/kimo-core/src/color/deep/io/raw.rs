//! Structural, bit-preserving native deep channel interchange. UInt hashes,
//! float NaN payloads, signed zero and HALF bits are not optical samples.
//! Do not normalize, reinterpret or pretend to composite utility channels.
use super::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
#[path = "raw/object_sequence.rs"]
mod object_sequence;
pub fn render_verified_object_sequence(a: &Value) -> Result<Value, String> {
    object_sequence::run(a)
}
pub fn grade_chromatic_object_sequence(a: &Value) -> Result<Value, String> {
    object_sequence::run_grade(a)
}
pub fn grade_deep_delivery_sequence(a: &Value) -> Result<Value, String> {
    object_sequence::run_delivery(a)
}
pub fn remap_chromatic_density_sequence(a: &Value) -> Result<Value, String> {
    object_sequence::run_density_delivery(a)
}
pub fn reweight_chromatic_light_group_sequence(a: &Value) -> Result<Value, String> {
    object_sequence::run_light_group_delivery(a)
}
pub fn partition_chromatic_deep_depth_sequence(a: &Value) -> Result<Value, String> {
    object_sequence::run_depth_partition(a)
}
pub fn assemble_verified_chromatic_multipart_sequence(a:&Value)->Result<Value,String>{
    object_sequence::run_multipart_turnover(a)
}
pub fn chromatic_contribution_sequence(a: &Value) -> Result<Value, String> {
    object_sequence::run_decomposition(a)
}
pub fn chromatic_group_sequence(a: &Value) -> Result<Value, String> {
    object_sequence::run_group_decomposition(a)
}
pub fn chromatic_affine_transport(a:&Value)->Result<Value,String>{object_sequence::run_affine_transport(a)}
pub fn apply_chromatic_affine_transport(a:&Value)->Result<Value,String>{object_sequence::apply_affine_transport(a)}
pub fn chromatic_shutter_exposure(a:&Value)->Result<Value,String>{object_sequence::run_shutter_exposure(a)}
pub fn chromatic_light_space_shadow(a:&Value)->Result<Value,String>{object_sequence::run_light_space_shadow(a)}
pub fn chromatic_asset_patch(a:&Value)->Result<Value,String>{object_sequence::run_asset_patch(a)}
pub fn chromatic_diffuse_texture(a:&Value)->Result<Value,String>{object_sequence::run_diffuse_texture(a)}
pub fn chromatic_spatial_coverage(a:&Value)->Result<Value,String>{object_sequence::run_spatial_coverage(a)}
pub fn chromatic_volume(a:&Value)->Result<Value,String>{object_sequence::run_volume(a)}
#[path = "raw/light_groups.rs"]
mod light_groups;
pub fn reweight_light_groups(a: &Value) -> Result<Value, String> {
    light_groups::run(a)
}
#[path = "raw/chromatic_finish.rs"]
mod chromatic_finish;
pub fn finish_chromatic_sequence(a: &Value) -> Result<Value, String> {
    chromatic_finish::run(a)
}
#[path = "raw/chromatic_stack.rs"]
mod chromatic_stack;
pub fn flatten_chromatic_stack(a: &Value) -> Result<Value, String> {
    chromatic_stack::run(a)
}
#[path = "raw/chromatic_merge.rs"]
mod chromatic_merge;
pub fn merge_chromatic(a: &Value) -> Result<Value, String> {
    chromatic_merge::run(a)
}
#[path = "raw/chromatic_over.rs"]
mod chromatic_over;
pub fn composite_chromatic(a: &Value) -> Result<Value, String> {
    chromatic_over::run(a)
}
#[path = "raw/chromatic.rs"]
mod chromatic;
pub fn flatten_chromatic(a: &Value) -> Result<Value, String> {
    chromatic::run(a)
}
#[path = "raw/id_matte.rs"]
mod id_matte;
#[path = "raw/manifest.rs"]
mod manifest;
#[path = "raw/manifest_copy.rs"]
mod manifest_copy;
#[path = "raw/manifest_wire.rs"]
mod manifest_wire;
pub fn resolve_ids(a: &Value) -> Result<Value, String> {
    manifest::run(a)
}
#[path = "raw/id_words.rs"]
mod id_words;
pub fn render_id_mattes(a: &Value) -> Result<Value, String> {
    id_matte::run(a)
}
#[path = "raw/visibility.rs"]
mod visibility;
pub fn annotate_visibility(a: &Value) -> Result<Value, String> {
    visibility::run(a)
}
#[path = "raw/assemble.rs"]
mod assemble;
#[path = "raw/density.rs"]
mod density;
#[path = "raw/join.rs"]
mod join;
pub fn assemble_parts(a: &Value) -> Result<Value, String> {
    assemble::run(a)
}
pub fn mask_ids(a: &Value) -> Result<Value, String> {
    density::mask_ids(a)
}
pub fn remap_density(a: &Value) -> Result<Value, String> {
    density::run(a)
}
pub fn join_channels(a: &Value) -> Result<Value, String> {
    join::run(a)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: PathBuf,
    source_part_index: Option<usize>,
    channels: Option<Vec<String>>,
    path: PathBuf,
    data_window: Option<[i32; 4]>,
    preserve_color_metadata: Option<bool>,
    #[serde(default)]
    id_manifest_policy: manifest_copy::Policy,
    #[serde(default)]
    metadata_keys: Vec<String>,
    tile_size: Option<[usize; 2]>,
    #[serde(default)]
    compression: OutputCompression,
}
struct RawRow {
    ends: Vec<usize>,     // sample offsets, not byte offsets
    planes: Vec<Vec<u8>>, // one native byte plane per selected channel
}
impl RawRow {
    fn empty(w: usize, channels: usize) -> Self {
        Self {
            ends: Vec::with_capacity(w),
            planes: (0..channels).map(|_| Vec::new()).collect(),
        }
    }
    fn n(&self) -> usize {
        self.ends.last().copied().unwrap_or(0)
    }
    fn from_to(&self, x: usize, w: usize) -> (usize, usize) {
        let from = if x == 0 { 0 } else { self.ends[x - 1] };
        (from, self.ends[x + w - 1])
    }
}
struct RawBand {
    first: usize,
    rows: Vec<Option<RawRow>>,
}
struct RawReader {
    source: Reader,
    input_channels: Vec<Channel>,
    attrs: Attrs,
    output_channels: Vec<Channel>,
    selected: Vec<bool>,
    stride: usize,
    band: Option<RawBand>,
}
impl RawReader {
    fn new(mut source: Reader, names: Option<&[String]>) -> Res<Self> {
        let (input_channels, attrs) = source
            .raw_info
            .take()
            .ok_or("raw EXR channel table absent")?;
        let selection: Option<BTreeSet<&[u8]>> = names
            .map(|v| -> Res<_> {
                if v.is_empty() || v.len() > 256 {
                    return err("raw channel selection must contain 1..256 distinct names");
                }
                let set: BTreeSet<_> = v.iter().map(|n| n.as_bytes()).collect();
                if set.len() != v.len() {
                    return err("duplicate deep channel selection");
                }
                if set
                    .iter()
                    .any(|n| !input_channels.iter().any(|c| c.name.as_slice() == *n))
                {
                    return err("requested deep channel name not found");
                }
                Ok(set)
            })
            .transpose()?;
        let selected: Vec<_> = input_channels
            .iter()
            .map(|c| {
                selection
                    .as_ref()
                    .is_none_or(|s| s.contains(c.name.as_slice()))
            })
            .collect();
        // Always preserve EXR's native lexicographic file order; request order
        // cannot cause a channel/type mismatch in a reserialized header.
        let output_channels: Vec<_> = input_channels
            .iter()
            .zip(&selected)
            .filter_map(|(c, yes)| yes.then_some(c.clone()))
            .collect();
        let stride = output_channels.iter().map(|c| c.size).sum();
        Ok(Self {
            source,
            input_channels,
            attrs,
            output_channels,
            selected,
            stride,
            band: None,
        })
    }
    fn plan(&self, row: usize) -> u64 {
        let (chunks, nominal, rows) = match self.source.storage {
            Storage::Scan { .. } => (&self.source.chunks[row..row + 1], self.source.lay.w, 1),
            Storage::Tile { tw, th, nx, .. } => {
                let base = row / th * nx;
                (&self.source.chunks[base..base + nx], nx * tw * th, th)
            }
        };
        let n: u64 = chunks
            .iter()
            .map(|c| (c.raw / self.source.stride) as u64)
            .sum();
        let raw = chunks.iter().map(|c| c.raw).max().unwrap_or(0) as u64;
        // Selected planes may retain far more than 24 bytes/sample. Count
        // assembled strip, one temporary tile, Vec growth, per-plane headers,
        // nominal cumulative count arrays and one bounded raw decompress.
        (2u64 << 20)
            + (nominal as u64) * 32
            + raw * 3
            + n * self.stride as u64 * 4
            + rows as u64 * self.output_channels.len() as u64 * 96
    }
    fn decode(&mut self, i: usize) -> Res<Vec<RawRow>> {
        let (ends, raw) = self.source.decode_payload(i, self.stride)?;
        let mut at = 0usize;
        let mut rows = Vec::with_capacity(ends.len());
        for (ends, n) in ends {
            let mut planes = Vec::with_capacity(self.output_channels.len());
            for (c, yes) in self.input_channels.iter().zip(&self.selected) {
                crate::guard::check();
                let len = n.checked_mul(c.size).ok_or("raw channel byte overflow")?;
                let end = at.checked_add(len).ok_or("raw channel offset overflow")?;
                let values = raw
                    .get(at..end)
                    .ok_or("raw channel exceeds decoded payload")?;
                if *yes {
                    planes.push(values.to_vec());
                }
                at = end;
            }
            rows.push(RawRow { ends, planes });
        }
        if at != raw.len() {
            return err("raw deep channel layout did not consume payload");
        }
        Ok(rows)
    }
    fn row(&mut self, i: usize) -> Res<RawRow> {
        match self.source.storage {
            Storage::Scan { .. } => {
                crate::resource_limits::reserve(usize::try_from(self.plan(i))?)?;
                self.decode(i)?
                    .pop()
                    .ok_or_else(|| "missing raw deep row".into())
            }
            Storage::Tile { th, nx, .. } => {
                let first = i / th * th;
                if self.band.as_ref().is_none_or(|b| b.first != first) {
                    if self
                        .band
                        .take()
                        .is_some_and(|b| b.rows.iter().any(Option::is_some))
                    {
                        return err("incomplete raw deep tile strip consumption");
                    }
                    crate::resource_limits::reserve(usize::try_from(self.plan(i))?)?;
                    let h = th.min(self.source.lay.h - first);
                    let mut rows: Vec<_> = (0..h)
                        .map(|_| RawRow::empty(self.source.lay.w, self.output_channels.len()))
                        .collect();
                    let begin = i / th * nx;
                    for j in begin..begin + nx {
                        for (out, tile) in rows.iter_mut().zip(self.decode(j)?) {
                            let base = out.n();
                            let count =
                                base.checked_add(tile.n()).ok_or("raw deep row overflow")?;
                            if count > self.source.row_limit {
                                return err("raw deep tiled row exceeds sample limit");
                            }
                            out.ends.extend(tile.ends.into_iter().map(|n| base + n));
                            for (dst, src) in out.planes.iter_mut().zip(tile.planes) {
                                dst.extend(src);
                            }
                        }
                    }
                    if rows.iter().any(|r| r.ends.len() != self.source.lay.w) {
                        return err("incomplete raw tiled strip");
                    }
                    self.band = Some(RawBand {
                        first,
                        rows: rows.into_iter().map(Some).collect(),
                    });
                }
                self.band
                    .as_mut()
                    .and_then(|b| b.rows[i - b.first].take())
                    .ok_or_else(|| "raw deep row already consumed".into())
            }
        }
    }
}

const COLOR_KEYS: &[&[u8]] = &[
    b"chromaticities",
    b"whiteLuminance",
    b"adoptedNeutral",
    b"colorInteropID",
    b"ocioColorSpace",
    b"oiio:ColorSpace",
];
const STRUCTURAL: &[&[u8]] = &[
    b"channels",
    b"compression",
    b"dataWindow",
    b"displayWindow",
    b"lineOrder",
    b"tiles",
    b"type",
    b"name",
    b"version",
    b"chunkCount",
    b"deepImageState",
    b"acesImageContainerFlag",
    b"multiView",
];
fn metadata(reader: &RawReader, color: bool, keys: &[String]) -> Res<Attrs> {
    if keys.len() > 64 {
        return err("at most 64 explicit custom metadata names");
    }
    let set: BTreeSet<_> = keys.iter().map(|v| v.as_bytes()).collect();
    if set.len() != keys.len() {
        return err("duplicate custom deep metadata key");
    }
    let mut attrs = reader.source.lay.meta.clone();
    if !color {
        attrs.retain(|k, _| !COLOR_KEYS.contains(&k.as_slice()));
    }
    for key in set {
        if STRUCTURAL.contains(&key) || COLOR_KEYS.contains(&key) {
            return err("structural or color metadata must not be copied as a custom attribute");
        }
        let attr = reader
            .attrs
            .get(key)
            .ok_or("requested custom metadata not found")?;
        if attr.0.is_empty() {
            return err("invalid custom attribute type");
        }
        attrs.insert(key.to_vec(), attr.clone());
    }
    Ok(attrs)
}
pub(super) fn attr(f: &mut impl Write, name: &[u8], ty: &[u8], value: &[u8]) -> Res<()> {
    for s in [name, ty] {
        f.write_all(s)?;
        f.write_all(&[0])?;
    }
    f.write_all(&(u32::try_from(value.len())?).to_le_bytes())?;
    f.write_all(value)?;
    Ok(())
}
struct RawWriter {
    f: BufWriter<File>,
    table: u64,
    offsets: Vec<u64>,
    layout: Layout,
    storage: Storage,
    compression: OutputCompression,
    sizes: Vec<usize>,
    stride: usize,
    seen: usize,
    band: Vec<RawRow>,
    band_samples: usize,
    band_limit: usize,
    band_end_bytes: u64,
    byte_limit: usize,
}
impl RawWriter {
    fn create(
        path: &str,
        layout: &Layout,
        chans: &[Channel],
        mut attrs: Attrs,
        tile: Option<[usize; 2]>,
        band_limit: usize,
        byte_limit: usize,
        compression: OutputCompression,
    ) -> Res<Self> {
        let storage = match tile {
            Some([tw, th]) => Storage::tile(layout.w, layout.h, tw, th)?,
            None => Storage::Scan { lines: 1 },
        };
        let chunks = storage.chunks(layout.h);
        let rows = match storage {
            Storage::Tile { th, .. } => th.min(layout.h),
            _ => 0,
        };
        let band_end_bytes = rows as u64
            * (layout.w as u64 * 8
                + std::mem::size_of::<RawRow>() as u64
                + chans.len() as u64 * std::mem::size_of::<Vec<u8>>() as u64);
        crate::resource_limits::reserve(usize::try_from(
            chunks as u64 * 16 + band_end_bytes + (1 << 20),
        )?)?;
        let mut list = Vec::new();
        for c in chans {
            list.extend(&c.name);
            list.push(0);
            list.extend(c.kind.to_le_bytes());
            list.extend([c.p_linear, 0, 0, 0]);
            list.extend(1i32.to_le_bytes());
            list.extend(1i32.to_le_bytes());
        }
        list.push(0);
        attrs.insert(b"channels".to_vec(), (b"chlist".to_vec(), list));
        for (name, w) in [
            (b"dataWindow".as_slice(), layout.data),
            (b"displayWindow", layout.display),
        ] {
            attrs.insert(
                name.to_vec(),
                (
                    b"box2i".to_vec(),
                    w.into_iter().flat_map(i32::to_le_bytes).collect(),
                ),
            );
        }
        attrs.insert(
            b"compression".to_vec(),
            (b"compression".to_vec(), vec![compression.code()]),
        );
        attrs.insert(b"lineOrder".to_vec(), (b"lineOrder".to_vec(), vec![0]));
        attrs.insert(
            b"type".to_vec(),
            (
                b"string".to_vec(),
                if storage.is_tiled() {
                    b"deeptile".to_vec()
                } else {
                    b"deepscanline".to_vec()
                },
            ),
        );
        attrs.insert(
            b"version".to_vec(),
            (b"int".to_vec(), 1i32.to_le_bytes().to_vec()),
        );
        attrs.insert(
            b"chunkCount".to_vec(),
            (b"int".to_vec(), (chunks as i32).to_le_bytes().to_vec()),
        );
        if let Some([tw, th]) = tile {
            let mut v = Vec::new();
            v.extend((tw as u32).to_le_bytes());
            v.extend((th as u32).to_le_bytes());
            v.push(0);
            attrs.insert(b"tiles".to_vec(), (b"tiledesc".to_vec(), v));
        }
        let header_size = attrs
            .iter()
            .map(|(k, (t, v))| k.len() + t.len() + v.len() + 6)
            .sum::<usize>()
            + 1;
        if header_size > HEADER_MAX || attrs.len() > 256 {
            return err("raw deep output header exceeds supported bounds");
        }
        let long = chans.iter().any(|c| c.name.len() > 31)
            || attrs.iter().any(|(k, (t, _))| k.len() > 31 || t.len() > 31);
        let mut f = BufWriter::new(File::create(path)?);
        f.write_all(&MAGIC)?;
        f.write_all(&(if long { 0xc02u32 } else { 0x802u32 }).to_le_bytes())?;
        for (k, (t, v)) in &attrs {
            attr(&mut f, k, t, v)?;
        }
        f.write_all(&[0])?;
        let table = f.stream_position()?;
        f.write_all(&vec![0; chunks * 8])?;
        Ok(Self {
            f,
            table,
            offsets: Vec::with_capacity(chunks),
            layout: layout.clone(),
            storage,
            compression,
            sizes: chans.iter().map(|c| c.size).collect(),
            stride: chans.iter().map(|c| c.size).sum(),
            seen: 0,
            band: Vec::with_capacity(rows),
            band_samples: 0,
            band_limit,
            band_end_bytes,
            byte_limit,
        })
    }
    fn retained(&self) -> u64 {
        self.band_end_bytes
            + self.band_samples as u64 * self.stride as u64 * 2
            + self.offsets.capacity() as u64 * 8
            + (1 << 20)
    }
    fn raw_bytes(&self, samples: usize) -> Res<usize> {
        let raw = samples
            .checked_mul(self.stride)
            .ok_or("raw output chunk byte overflow")?;
        if raw > self.byte_limit {
            return err("raw output chunk exceeds decoded byte limit");
        }
        Ok(raw)
    }
    fn row(&mut self, r: RawRow) -> Res<()> {
        if self.seen >= self.layout.h
            || r.ends.len() != self.layout.w
            || r.planes.len() != self.sizes.len()
            || r.planes
                .iter()
                .zip(&self.sizes)
                .any(|(p, n)| p.len() != r.n() * n)
        {
            return err("invalid raw deep output row");
        }
        match self.storage {
            Storage::Scan { .. } => {
                self.offsets.push(self.f.stream_position()?);
                self.f
                    .write_all(&(self.layout.data[1] + self.seen as i32).to_le_bytes())?;
                let raw = self.raw_bytes(r.n())?;
                let retained = self.retained()
                    + r.ends.capacity() as u64 * 8
                    + r.planes.iter().map(|v| v.capacity() as u64).sum::<u64>()
                    + r.planes.capacity() as u64 * std::mem::size_of::<Vec<u8>>() as u64;
                zips::write_blocks(
                    &mut self.f,
                    self.compression,
                    self.layout.w * 4,
                    raw,
                    retained,
                    |f| {
                        for &n in &r.ends {
                            f.write_all(&(n as u32).to_le_bytes())?;
                        }
                        Ok(())
                    },
                    |f| {
                        for p in &r.planes {
                            crate::guard::check();
                            f.write_all(p)?;
                        }
                        Ok(())
                    },
                )?;
                self.seen += 1;
            }
            Storage::Tile { th, .. } => {
                self.band_samples = self
                    .band_samples
                    .checked_add(r.n())
                    .ok_or("raw output band overflow")?;
                if self.band_samples > self.band_limit
                    || self.retained() > crate::resource_limits::current().memory_bytes
                {
                    return err("raw output tile band exceeds memory/sample bounds");
                }
                self.band.push(r);
                self.seen += 1;
                if self.band.len() == th || self.seen == self.layout.h {
                    self.flush_band()?;
                }
            }
        }
        Ok(())
    }
    fn flush_band(&mut self) -> Res<()> {
        let Storage::Tile { tw, th, nx, .. } = self.storage else {
            return err("expected tiled raw output");
        };
        let ty = (self.seen - self.band.len()) / th;
        for tx in 0..nx {
            crate::guard::check();
            let x = tx * tw;
            let cw = tw.min(self.layout.w - x);
            let n: usize = self
                .band
                .iter()
                .map(|row| {
                    let (a, b) = row.from_to(x, cw);
                    b - a
                })
                .sum();
            self.offsets.push(self.f.stream_position()?);
            for v in [tx as i32, ty as i32, 0, 0] {
                self.f.write_all(&v.to_le_bytes())?;
            }
            let raw = self.raw_bytes(n)?;
            let pixels = self.compression.count_pixels(tw * th, self.band.len() * cw);
            let retained = self.retained();
            let band = &self.band;
            let sizes = &self.sizes;
            zips::write_blocks(
                &mut self.f,
                self.compression,
                pixels * 4,
                raw,
                retained,
                |f| {
                    for row in band {
                        let (base, _) = row.from_to(x, cw);
                        for at in x..x + cw {
                            f.write_all(&((row.ends[at] - base) as u32).to_le_bytes())?;
                        }
                    }
                    for _ in band.len() * cw..pixels {
                        f.write_all(&0u32.to_le_bytes())?;
                    }
                    Ok(())
                },
                |f| {
                    for row in band {
                        let (a, b) = row.from_to(x, cw);
                        for (plane, size) in row.planes.iter().zip(sizes) {
                            crate::guard::check();
                            f.write_all(&plane[a * size..b * size])?;
                        }
                    }
                    Ok(())
                },
            )?;
        }
        self.band.clear();
        self.band_samples = 0;
        Ok(())
    }
    fn finish(mut self) -> Res<()> {
        if self.seen != self.layout.h
            || !self.band.is_empty()
            || self.offsets.len() != self.storage.chunks(self.layout.h)
        {
            return err("incomplete raw deep output");
        }
        self.f.seek(SeekFrom::Start(self.table))?;
        for o in self.offsets {
            self.f.write_all(&o.to_le_bytes())?;
        }
        self.f.flush()?;
        Ok(())
    }
}
fn crop_row(
    original: Option<RawRow>,
    source: &Layout,
    dst: &Layout,
    sizes: &[usize],
) -> Res<RawRow> {
    let mut out = RawRow::empty(dst.w, sizes.len());
    let Some(row) = original else {
        out.ends.resize(dst.w, 0);
        return Ok(out);
    };
    let x0 = source.data[0].max(dst.data[0]);
    let x1 = source.data[2].min(dst.data[2]);
    if x0 > x1 {
        out.ends.resize(dst.w, 0);
        return Ok(out);
    }
    let from = (i64::from(x0) - i64::from(source.data[0])) as usize;
    let w = (i64::from(x1) - i64::from(x0) + 1) as usize;
    let (a, b) = row.from_to(from, w);
    let left = (i64::from(x0) - i64::from(dst.data[0])) as usize;
    out.ends.resize(left, 0);
    out.ends
        .extend(row.ends[from..from + w].iter().map(|n| n - a));
    out.ends.resize(dst.w, b - a);
    for ((dst, src), size) in out.planes.iter_mut().zip(row.planes).zip(sizes) {
        dst.extend_from_slice(&src[a * size..b * size]);
    }
    Ok(out)
}
fn decode_row(
    reader: &mut RawReader,
    writer: &RawWriter,
    i: usize,
    copy: bool,
    available: u64,
) -> Res<RawRow> {
    let plan = reader.source.retained_chunks_bytes() as u64 + writer.retained() + reader.plan(i);
    if plan > available {
        return err("raw deep input and output strips exceed memory budget");
    }
    let row = reader.row(i)?;
    if copy {
        let scratch = (1u64 << 20)
            + writer.layout.w as u64 * 16
            + row.n() as u64 * reader.stride as u64 * 2
            + reader.output_channels.len() as u64 * 64;
        if plan + scratch > available {
            return err("raw deep crop row exceeds memory budget");
        }
        crate::resource_limits::reserve(usize::try_from(scratch)?)?;
    }
    Ok(row)
}
pub fn run(a: &Value) -> Result<Value, String> {
    inner(a).map_err(|e| format!("raw deep channels: {e}"))
}
fn inner(a: &Value) -> Res<Value> {
    let r: Request = serde_json::from_value(a.clone())?;
    for p in [&r.source_path, &r.path] {
        if !p.extension().is_some_and(|v| v.eq_ignore_ascii_case("exr")) {
            return err("raw deep channel extraction requires .exr paths");
        }
    }
    if Some(r.source_path.canonicalize()?) == r.path.canonicalize().ok() {
        return err("cannot overwrite raw deep source");
    }
    let limits = crate::resource_limits::current();
    let memory = limits
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    let fixed = (8u64 << 20) + r.id_manifest_policy.reserve_bytes();
    let available = memory
        .checked_sub(fixed)
        .ok_or("insufficient raw deep memory")?;
    if available == 0 {
        return err("insufficient raw deep memory");
    }
    crate::resource_limits::reserve(fixed as usize)?;
    let cap = (available / 256).min(524_288) as usize;
    let band = (available / 192).min(4_194_304) as usize;
    let total = limits.max_samples.min(256_000_000) as usize;
    let bytes = (available / 4).min(128 << 20) as usize;
    let source = Reader::open_impl(
        &r.source_path,
        r.source_part_index,
        false,
        None,
        limits.max_pixels,
        total,
        cap,
        band,
        bytes,
        true,
    )?;
    let mut reader = RawReader::new(source, r.channels.as_deref())?;
    let layout = reader.source.lay.with_data_window(
        r.data_window.unwrap_or(reader.source.lay.data),
        limits.max_pixels,
    )?;
    let all = reader.input_channels.len() == reader.output_channels.len();
    let color = r.preserve_color_metadata.unwrap_or(all);
    // The standard manifest must never hitchhike through unvalidated custom
    // attributes, regardless of whether its canonical name or type is used.
    manifest_copy::reject_opaque_keys(&reader, &r.metadata_keys)?;
    let mut attrs = metadata(&reader, color, &r.metadata_keys)?;
    let manifest_report = manifest_copy::apply(&reader, &mut attrs, r.id_manifest_policy)?;
    let retained_color_keys: Vec<_> = COLOR_KEYS
        .iter()
        .filter(|k| attrs.contains_key(**k))
        .map(|k| String::from_utf8_lossy(k).into_owned())
        .collect();
    let sizes: Vec<_> = reader.output_channels.iter().map(|c| c.size).collect();
    let dst = r.path.to_str().ok_or("invalid raw deep output path")?;
    let mut emitted = 0usize;
    crate::render::staged_output::publish_completed(dst, |stage| {
        let process = || -> Res<()> {
            let mut writer = RawWriter::create(
                stage,
                &layout,
                &reader.output_channels,
                attrs,
                r.tile_size,
                band,
                bytes,
                r.compression,
            )?;
            let input_y0 = i64::from(reader.source.lay.data[1]);
            let input_h = reader.source.lay.h;
            let mut next = 0usize;
            for j in 0..layout.h {
                crate::guard::check();
                let y = i64::from(layout.data[1]) + j as i64;
                while next < input_h && input_y0 + (next as i64) < y {
                    crate::guard::check();
                    let _ = decode_row(&mut reader, &writer, next, false, available)?;
                    next += 1;
                }
                let row = if next < input_h && input_y0 + next as i64 == y {
                    let row = decode_row(&mut reader, &writer, next, true, available)?;
                    next += 1;
                    Some(row)
                } else {
                    let scratch = (1u64 << 20) + layout.w as u64 * 16 + sizes.len() as u64 * 64;
                    if reader.source.retained_chunks_bytes() as u64 + writer.retained() + scratch
                        > available
                    {
                        return err("raw deep padding exceeds memory budget");
                    }
                    crate::resource_limits::reserve(usize::try_from(scratch)?)?;
                    None
                };
                let output = crop_row(row, &reader.source.lay, &layout, &sizes)?;
                emitted = emitted
                    .checked_add(output.n())
                    .ok_or("raw output sample overflow")?;
                if emitted > total || emitted as u64 * reader.stride as u64 > (16u64 << 30) {
                    return err("raw output exceeds total sample or byte limit");
                }
                writer.row(output)?;
            }
            while next < input_h {
                crate::guard::check();
                let _ = decode_row(&mut reader, &writer, next, false, available)?;
                next += 1;
            }
            if reader.source.samples as u64 != reader.source.declared_samples() {
                return err("raw deep extraction did not consume all declared source samples");
            }
            reader.source.unchanged()?;
            writer.finish()
        };
        process().map_err(|e| e.to_string())
    })?;
    let channels:Vec<_>=reader.output_channels.iter().map(|c|json!({"name":String::from_utf8_lossy(&c.name),"name_bytes_hex":if std::str::from_utf8(&c.name).is_err(){Some(c.name.iter().map(|b|format!("{b:02x}")).collect::<String>())}else{None},"sample_type":match c.kind{0=>"UINT",1=>"HALF",_=>"FLOAT"},"p_linear":c.p_linear==1})).collect();
    Ok(
        json!({"path":dst,"format":if r.tile_size.is_some(){"deeptile"}else{"deepscanline"},"tile_size":r.tile_size,"compression":r.compression.label(),
        "source_part_index":reader.source.part_index,"source_part_name":reader.source.part_name,
        "source_storage":if reader.source.is_tiled(){"deeptile"}else{"deepscanline"},
        "source_data_window":reader.source.lay.data,"data_window":layout.data,"display_window":layout.display,
        "source_samples":reader.source.samples,"output_deep_samples":emitted,"native_sample_bits_preserved":true,
        "sample_order_preserved":true,"optical_values_validated":false,"channels":channels,"source_channel_count":reader.input_channels.len(),
        "omitted_channel_count":reader.input_channels.len()-reader.output_channels.len(),"preserved_original_color_metadata":color,"preserved_color_metadata_keys":retained_color_keys,
        "copied_custom_metadata":r.metadata_keys,"id_manifest":manifest_report,"sample_interpretation":"opaque_native_bytes"}),
    )
}
