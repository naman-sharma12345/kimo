//! OpenEXR ZIPS lossless deep chunk encoder. The packed count table and packed
//! sample payload are separately zlib-compressed after byte shuffling and the
//! EXR predictor. Never store a block that is not strictly smaller than its
//! native bytes: OpenEXR defines equal stored/decoded size as raw fallback.
use super::{err, Res};
use flate2::{Compress, Compression, FlushCompress, Status};
use serde::Deserialize;
use std::{
    io::{Cursor, Write},
    sync::atomic::Ordering,
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutputCompression {
    #[default]
    None,
    Zips,
}
impl OutputCompression {
    pub fn code(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Zips => 2,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Zips => "zips",
        }
    }
    // For NONE, keep the SDK-compatible nominal count table with deterministic
    // trailing zero padding. ZIPS uses the *clipped* real tile table, including
    // when the block is stored raw because compression did not reduce its size.
    pub fn count_pixels(self, nominal: usize, actual: usize) -> usize {
        match self {
            Self::None => nominal,
            Self::Zips => actual,
        }
    }
}

fn pack(raw: Vec<u8>) -> Res<Vec<u8>> {
    // The minimum zlib stream overhead is greater than these blocks.
    if raw.len() <= 6 {
        return Ok(raw);
    }
    let mut diffs = Vec::with_capacity(raw.len());
    let mut prior = 0u8;
    // Reorder native bytes into the even lane followed by the odd lane,
    // then calculate the predictor from adjacent reordered bytes. Perform
    // both in a single pass while retaining original bytes for raw fallback.
    for (i, x) in raw
        .iter()
        .step_by(2)
        .chain(raw.iter().skip(1).step_by(2))
        .copied()
        .enumerate()
    {
        if i % 1_048_576 == 0 {
            crate::guard::check();
        }
        diffs.push(if i == 0 {
            x
        } else {
            x.wrapping_sub(prior).wrapping_add(128)
        });
        prior = x;
    }
    // A fixed-capacity destination prevents incompressible input from growing
    // scratch beyond the admitted raw length. If it fills before stream end,
    // or if a complete stream is not smaller, return the untouched raw bytes.
    let mut packed = vec![0; raw.len()];
    let mut c = Compress::new(Compression::default(), true);
    let status = c.compress(&diffs, &mut packed, FlushCompress::Finish)?;
    crate::guard::check();
    if status == Status::StreamEnd {
        if c.total_in() != raw.len() as u64 || c.total_out() > raw.len() as u64 {
            return err("invalid deep ZIPS encoder stream length");
        }
        if c.total_out() < raw.len() as u64 {
            packed.truncate(c.total_out() as usize);
            return Ok(packed);
        }
    }
    Ok(raw)
}

fn block(n: usize, write: impl FnOnce(&mut dyn Write) -> Res<()>) -> Res<Vec<u8>> {
    // A bounded cursor also makes a writer/declared-size mismatch fail closed
    // instead of growing a Vec past the admitted scratch memory.
    let mut raw = vec![0; n];
    let mut cursor = Cursor::new(raw.as_mut_slice());
    write(&mut cursor)?;
    if cursor.position() != n as u64 {
        return err("deep ZIPS block did not fill the declared native bytes");
    }
    pack(raw)
}

pub(super) fn write_blocks(
    f: &mut impl Write,
    compression: OutputCompression,
    count_bytes: usize,
    sample_bytes: usize,
    retained: u64,
    write_counts: impl FnOnce(&mut dyn Write) -> Res<()>,
    write_samples: impl FnOnce(&mut dyn Write) -> Res<()>,
) -> Res<()> {
    if compression == OutputCompression::None {
        // Keep existing direct streaming and allocation behavior unchanged.
        for n in [count_bytes, sample_bytes, sample_bytes] {
            f.write_all(&(n as u64).to_le_bytes())?;
        }
        write_counts(f)?;
        return write_samples(f);
    }
    if count_bytes == 0 || count_bytes > 4 * 1_048_576 || sample_bytes > 128 * 1_048_576 {
        return err("deep ZIPS block exceeds native decoded-byte bound");
    }
    // Count/payload raw, reordered and bounded packed buffers; retain the
    // packed count block while encoding the sample block. Two MiB covers
    // compressor state and allocator overhead. Include the writer's already
    // retained row/band estimate and separately check actual LIVE headroom.
    let scratch = (2u64 << 20) + 3 * (count_bytes as u64 + sample_bytes as u64);
    let memory = crate::resource_limits::current()
        .memory_bytes
        .min(crate::guard::BUDGET.load(Ordering::Relaxed) as u64);
    if retained.checked_add(scratch).is_none_or(|n| n > memory) {
        return err("deep ZIPS output block and retained rows exceed memory budget");
    }
    crate::resource_limits::reserve(usize::try_from(scratch)?)?;
    let counts = block(count_bytes, write_counts)?;
    let samples = block(sample_bytes, write_samples)?;
    for n in [counts.len(), samples.len(), sample_bytes] {
        f.write_all(&(n as u64).to_le_bytes())?;
    }
    f.write_all(&counts)?;
    f.write_all(&samples)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_predictor_stream_and_raw_fallback() {
        let mut state = 0x56b86681u32;
        for n in [0, 4, 7, 13, 16, 31, 4095, 4096, 65537] {
            for random in [false, true] {
                let data = (0..n)
                    .map(|i| {
                        if random {
                            state ^= state << 13;
                            state ^= state >> 17;
                            state ^= state << 5;
                            state as u8
                        } else {
                            (i / 8 % 4) as u8
                        }
                    })
                    .collect::<Vec<_>>();
                let packed = pack(data.clone()).unwrap();
                assert!(packed.len() <= data.len());
                if n > 4090 && !random {
                    assert!(packed.len() < data.len() / 16);
                }
                if n > 4090 && random {
                    assert_eq!(packed.len(), data.len());
                }
                assert_eq!(
                    super::super::unpack(&mut packed.as_slice(), packed.len(), n, 2).unwrap(),
                    data
                );
            }
        }
    }
    #[test]
    fn writer_checks_size_and_budget_before_allocating() {
        let mut dst = Vec::new();
        assert!(write_blocks(
            &mut dst,
            OutputCompression::Zips,
            4,
            8,
            0,
            |f| {
                f.write_all(&[0; 5])?;
                Ok(())
            },
            |_| Ok(())
        )
        .is_err());
        assert!(dst.is_empty());
        assert!(write_blocks(
            &mut dst,
            OutputCompression::Zips,
            4,
            8,
            0,
            |f| {
                f.write_all(&[0; 4])?;
                Ok(())
            },
            |f| {
                f.write_all(&[0; 7])?;
                Ok(())
            }
        )
        .is_err());
        assert!(dst.is_empty());
        let mut limits = crate::resource_limits::current();
        limits.memory_bytes = 8 << 20;
        let _scope = crate::resource_limits::install(limits);
        assert!(write_blocks(
            &mut dst,
            OutputCompression::Zips,
            4,
            3 << 20,
            1 << 20,
            |_| panic!("must refuse before constructing blocks"),
            |_| panic!("must refuse before constructing blocks")
        )
        .is_err());
        assert!(dst.is_empty());
    }
}
