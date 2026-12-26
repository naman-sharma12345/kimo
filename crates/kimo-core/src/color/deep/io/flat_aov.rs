//! Bounded row-streamed named FLOAT flat OpenEXR contribution AOV output.
//! Metadata and numeric channel interpretation are supplied explicitly by
//! the caller. No display transform, automatic RGB association or ID math.
use super::raw::attr;
use super::*;

#[derive(Clone)]
pub(in super::super) struct FlatAovChannel {
    pub name: String,
    pub p_linear: bool,
}
pub(in super::super) struct FlatAovWriter {
    f: BufWriter<File>,
    table: u64,
    offsets: Vec<u64>,
    w: usize,
    h: usize,
    ymin: i32,
    count: usize,
    seen: usize,
}
impl FlatAovWriter {
    /// A real flat OpenEXR with 1..128 unique lexicographic names. Each row
    /// holds only this raster row's planes, even for many named outputs.
    pub fn create(
        path: &str,
        layout: &Layout,
        channels: &[FlatAovChannel],
        mut attrs: Attrs,
    ) -> Res<Self> {
        let count = channels.len();
        if !(1..=128).contains(&count)
            || channels.windows(2).any(|v| v[0].name >= v[1].name)
            || channels
                .iter()
                .any(|c| c.name.is_empty() || c.name.len() > 255 || c.name.as_bytes().contains(&0))
        {
            return err("flat contribution output requires 1..128 unique ordered channel names");
        }
        let pixels = layout.w as u64 * layout.h as u64;
        if pixels
            .checked_mul(count as u64 * 4)
            .is_none_or(|n| n > (16u64 << 30))
        {
            return err("flat contribution raw output exceeds 16 GiB");
        }
        crate::resource_limits::reserve(layout.h * 16 + (1 << 20))?;
        let mut list = Vec::new();
        for c in channels {
            list.extend(c.name.as_bytes());
            list.push(0);
            list.extend(2i32.to_le_bytes()); // FLOAT
            list.extend([u8::from(c.p_linear), 0, 0, 0]);
            list.extend(1i32.to_le_bytes());
            list.extend(1i32.to_le_bytes());
        }
        list.push(0);
        for k in [
            b"channels".as_slice(),
            b"dataWindow",
            b"displayWindow",
            b"compression",
            b"lineOrder",
            b"type",
            b"tiles",
            b"chunkCount",
            b"deepImageState",
            b"acesImageContainerFlag",
            b"multiView",
            b"name",
            b"version",
        ] {
            if attrs.contains_key(k) {
                return err("cannot copy structural metadata into flat contribution output");
            }
        }
        attrs.insert(b"channels".to_vec(), (b"chlist".to_vec(), list));
        for (name, window) in [
            (b"dataWindow".as_slice(), layout.data),
            (b"displayWindow", layout.display),
        ] {
            attrs.insert(
                name.to_vec(),
                (
                    b"box2i".to_vec(),
                    window.into_iter().flat_map(i32::to_le_bytes).collect(),
                ),
            );
        }
        attrs.insert(b"compression".to_vec(), (b"compression".to_vec(), vec![0]));
        attrs.insert(b"lineOrder".to_vec(), (b"lineOrder".to_vec(), vec![0]));
        let header_size = attrs
            .iter()
            .map(|(k, (t, v))| k.len() + t.len() + v.len() + 6)
            .sum::<usize>()
            + 1;
        if header_size > HEADER_MAX || attrs.len() > 256 {
            return err("flat contribution header exceeds bounds");
        }
        let long = channels.iter().any(|c| c.name.len() > 31)
            || attrs.iter().any(|(k, (t, _))| k.len() > 31 || t.len() > 31);
        let mut f = BufWriter::new(File::create(path)?);
        f.write_all(&MAGIC)?;
        f.write_all(&(if long { 0x402u32 } else { 2u32 }).to_le_bytes())?;
        for (k, (t, v)) in attrs {
            attr(&mut f, &k, &t, &v)?;
        }
        f.write_all(&[0])?;
        let table = f.stream_position()?;
        f.write_all(&vec![0; layout.h * 8])?;
        Ok(Self {
            f,
            table,
            offsets: Vec::with_capacity(layout.h),
            w: layout.w,
            h: layout.h,
            ymin: layout.data[1],
            count,
            seen: 0,
        })
    }
    pub fn retained(&self) -> u64 {
        (1u64 << 20) + self.offsets.capacity() as u64 * 8
    }
    pub fn row(&mut self, planes: &[Vec<f32>]) -> Res<()> {
        if self.seen >= self.h
            || planes.len() != self.count
            || planes.iter().any(|p| p.len() != self.w)
        {
            return err("invalid flat contribution output row");
        }
        self.offsets.push(self.f.stream_position()?);
        self.f
            .write_all(&(self.ymin + self.seen as i32).to_le_bytes())?;
        self.f
            .write_all(&i32::try_from(self.count * self.w * 4)?.to_le_bytes())?;
        let mut bytes = Vec::with_capacity(self.w * 4);
        for p in planes {
            crate::guard::check();
            bytes.clear();
            for v in p {
                if !v.is_finite() {
                    return err("nonfinite output flat contribution channel");
                }
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            self.f.write_all(&bytes)?;
        }
        self.seen += 1;
        Ok(())
    }
    pub fn finish(mut self) -> Res<()> {
        if self.seen != self.h || self.offsets.len() != self.h {
            return err("incomplete flat contribution rows");
        }
        self.f.seek(SeekFrom::Start(self.table))?;
        for o in self.offsets {
            self.f.write_all(&o.to_le_bytes())?;
        }
        self.f.flush()?;
        Ok(())
    }
}
