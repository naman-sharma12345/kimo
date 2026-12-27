//! Immutable, complete-file digest checked PCM snapshot. Decode actual native
//! WAVE payload, never playlists/demuxer aliases, timestamp repair, arbitrary
//! codec conversions or a source pathname reopened after its hash was checked.
use crate::deps::Sha256;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
    process::Command,
};

const MAX_SECONDS: u64 = 120;
const LIMIT: u64 = MAX_SECONDS * 96000 * 24 + 16 * 1024 * 1024;
const META_LIMIT: u64 = 16 * 1024 * 1024;
const BLOCK: usize = 4096;
const PCM_GUID: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
const FLOAT_GUID: [u8; 16] = [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
fn err(e: std::io::Error) -> String {
    e.to_string()
}
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}
#[derive(Clone, Copy)]
struct Format {
    rate: u32,
    float: bool,
}
impl Format {
    fn parse(b: &[u8; 40]) -> Result<Self, String> {
        let rate = u32le(&b[4..]);
        let float = b[24..] == FLOAT_GUID;
        let bits = if float { 32 } else { 24 };
        if u16le(b) != 0xfffe
            || u16le(&b[2..]) != 6
            || !matches!(rate, 48000 | 96000)
            || (!float && b[24..] != PCM_GUID)
            || u16le(&b[16..]) != 22
            || u16le(&b[14..]) != bits
            || u16le(&b[18..]) != bits
            || u32le(&b[20..]) != 0x60f
            || u16le(&b[12..]) != bits * 6 / 8
            || u32le(&b[8..]) != rate * u32::from(bits) * 6 / 8
        {
            return Err("pitch conform requires native WAVEFORMATEXTENSIBLE 5.1(side) PCM24/float32, 48 or 96 kHz".into());
        }
        Ok(Self { rate, float })
    }
    fn align(self) -> usize {
        if self.float {
            24
        } else {
            18
        }
    }
}
struct Scan {
    file: File,
    hash: Sha256,
    pos: u64,
    size: u64,
}
impl Scan {
    fn read(&mut self, b: &mut [u8]) -> Result<(), String> {
        self.pos = self
            .pos
            .checked_add(b.len() as u64)
            .filter(|p| *p <= self.size)
            .ok_or("truncated pitch WAVE")?;
        self.file.read_exact(b).map_err(err)?;
        self.hash.update(b);
        Ok(())
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut b = [0u8; N];
        self.read(&mut b)?;
        Ok(b)
    }
    fn skip(&mut self, mut n: u64) -> Result<(), String> {
        let mut b = [0; 32768];
        while n > 0 {
            crate::guard::check();
            let k = n.min(b.len() as u64) as usize;
            self.read(&mut b[..k])?;
            n -= k as u64;
        }
        Ok(())
    }
    fn data(&mut self, format: Format, frames: u64, out: &mut File) -> Result<(), String> {
        let mut b = vec![0u8; BLOCK * format.align()];
        let mut f32_block = vec![0u8; BLOCK * 24];
        let mut left = frames;
        while left > 0 {
            crate::guard::check();
            let n = left.min(BLOCK as u64) as usize;
            let b = &mut b[..n * format.align()];
            self.read(b)?;
            if format.float {
                if b.chunks_exact(4)
                    .any(|w| !f32::from_le_bytes(w.try_into().unwrap()).is_finite())
                {
                    return Err("source pitch conform contains nonfinite F32 samples".into());
                }
                out.write_all(b).map_err(err)?;
            } else {
                let dst = &mut f32_block[..n * 24];
                for (w, x) in b.chunks_exact(3).zip(dst.chunks_exact_mut(4)) {
                    let v = i32::from_le_bytes([
                        w[0],
                        w[1],
                        w[2],
                        if w[2] & 128 != 0 { 255 } else { 0 },
                    ]);
                    x.copy_from_slice(&(v as f32 / 8388608.).to_le_bytes());
                }
                out.write_all(dst).map_err(err)?;
            }
            left -= n as u64;
        }
        Ok(())
    }
}
fn snapshot(path: &Path, pin: &str, size: u64, out: &Path) -> Result<(u32, u64), String> {
    if !(12..=LIMIT).contains(&size) || !std::fs::metadata(path).map_err(err)?.is_file() {
        return Err("pitch conform supports a pinned regular WAVE up to 120 seconds".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(err)?;
    let m = file.metadata().map_err(err)?;
    if !m.is_file() || m.len() != size {
        return Err("pitch source changed from its pinned size".into());
    }
    let mut s = Scan {
        file,
        hash: Sha256::new(),
        pos: 0,
        size,
    };
    let h = s.array::<12>()?;
    if &h[8..] != b"WAVE" {
        return Err("pitch conform source is not native WAVE".into());
    }
    let ds = match &h[..4] {
        b"RIFF" if u32le(&h[4..]) as u64 == size - 8 => None,
        b"RF64" if u32le(&h[4..]) == u32::MAX => {
            let d = s.array::<36>()?;
            if &d[..4] != b"ds64"
                || u32le(&d[4..]) != 28
                || u64le(&d[8..]) != size - 8
                || u32le(&d[32..]) != 0
            {
                return Err("invalid RF64 pitch source ds64".into());
            }
            Some((u64le(&d[16..]), u64le(&d[24..])))
        }
        _ => return Err("pitch source requires size-consistent RIFF/RF64".into()),
    };
    let mut format = None;
    let mut data = None;
    let mut fact = None;
    let mut bext = false;
    let mut metadata = s.pos;
    for _ in 0..1024 {
        if s.pos == s.size {
            break;
        }
        let h = s.array::<8>()?;
        let n32 = u32le(&h[4..]);
        let n = match (&h[..4], ds) {
            (b"data", Some((n, _))) if n32 == u32::MAX => n,
            (b"data", Some(_)) => return Err("RF64 pitch data sentinel missing".into()),
            _ => n32 as u64,
        };
        let padded = n.checked_add(n & 1).ok_or("pitch WAVE chunk overflow")?;
        if padded > s.size - s.pos {
            return Err("pitch WAVE chunk exceeds actual file".into());
        }
        metadata = metadata
            .checked_add(8 + if &h[..4] == b"data" { n & 1 } else { padded })
            .ok_or("pitch WAVE metadata size overflow")?;
        if metadata > META_LIMIT {
            return Err("oversized pitch WAVE ancillary data".into());
        }
        match &h[..4] {
            b"fmt " if format.is_none() && n == 40 => {
                format = Some(Format::parse(&s.array::<40>()?)?)
            }
            b"data" if data.is_none() => {
                let f = format.ok_or("pitch WAVE requires fmt before data")?;
                let align = f.align() as u64;
                if n == 0 || n % align != 0 {
                    return Err("incomplete native pitch PCM frame".into());
                }
                let frames = n / align;
                if frames > MAX_SECONDS * f.rate as u64
                    || frames % (f.rate as u64 / 48000) != 0
                    || ds.is_some_and(|(_, count)| count != frames)
                {
                    return Err("pitch source needs an exact whole 48 kHz sample extent, at most 120 seconds".into());
                }
                let bytes = frames * 24;
                let need = if f.rate == 96000 {
                    bytes + bytes / 2
                } else {
                    bytes
                };
                if super::super::stems::available_bytes(out.parent().ok_or("missing pitch stage")?)
                    .is_some_and(|free| free < need)
                {
                    return Err("insufficient pitch-conform scratch storage".into());
                }
                let mut dst = File::options()
                    .write(true)
                    .create_new(true)
                    .open(out)
                    .map_err(err)?;
                s.data(f, frames, &mut dst)?;
                dst.sync_all().map_err(err)?;
                data = Some(frames);
            }
            b"fact" if fact.is_none() && n == 4 => fact = Some(u32le(&s.array::<4>()?) as u64),
            b"bext" if !bext && n >= 602 => {
                bext = true;
                s.skip(n)?;
            }
            b"LIST" if n >= 4 => {
                if &s.array::<4>()? != b"INFO" {
                    return Err("unsupported LIST type in pitch source".into());
                }
                s.skip(n - 4)?;
            }
            b"JUNK" | b"PAD " | b"iXML" | b"axml" | b"MD5 " => s.skip(n)?,
            _ => return Err("unsupported, duplicate or malformed native pitch WAVE chunk".into()),
        }
        if n & 1 != 0 {
            s.array::<1>()?;
        }
    }
    let f = format.ok_or("missing native pitch WAVE format")?;
    let n = data.ok_or("missing native pitch PCM data")?;
    if f.float && fact != Some(n) || fact.is_some_and(|v| v != n) {
        return Err("native pitch WAVE fact does not equal actual sample extent".into());
    }
    if s.pos != s.size || s.file.read(&mut [0]).map_err(err)? != 0 || s.hash.finish_hex() != pin {
        return Err("pitch source does not match reviewed full original SHA256".into());
    }
    Ok((f.rate, n))
}
pub(super) fn prepare(
    path: &Path,
    pin: &str,
    size: u64,
    dir: &Path,
) -> Result<(File, u32, u64), String> {
    crate::audio::reserve_audio(BLOCK * 48 + 65536).map_err(|e| e.to_string())?;
    let native = dir.join("pinned-native.f32le");
    let (rate, n) = snapshot(path, pin, size, &native)?;
    if rate == 48000 {
        return Ok((File::open(native).map_err(err)?, rate, n));
    }
    let converted = dir.join("programme-48k.f32le");
    let mut c = Command::new("ffmpeg");
    c.args(["-v","error","-nostdin","-n","-f","f32le","-ar","96000","-ac","6","-channel_layout","5.1(side)","-i"])
        .arg(&native).args(["-map","0:a:0","-af","aresample=48000:resampler=swr:filter_size=128:phase_shift=12:exact_rational=1:linear_interp=0:cutoff=0.95:filter_type=kaiser:kaiser_beta=10:tsf=dblp:osf=flt:dither_method=none","-c:a","pcm_f32le","-f","f32le"]).arg(&converted);
    crate::color::process::wait_command(
        &mut c,
        crate::color::process::encode_deadline((n / 4000 + 1) as usize),
    )?;
    let f = File::open(converted).map_err(err)?;
    if f.metadata().map_err(err)?.len() != n / 2 * 24 {
        return Err("96 kHz rational SRC did not produce exact 48 kHz extent".into());
    }
    std::fs::remove_file(native).map_err(err)?;
    Ok((f, rate, n / 2))
}
