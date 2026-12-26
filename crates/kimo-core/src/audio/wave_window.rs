//! Bounded sample-addressed native PCM WAVE/RF64 window reader. Direct
//! file offsets avoid container-duration/seek rounding and preserve exact
//! source sample handles for correlation analysis. No generic codec decode.
use std::{
    fs::{File, OpenOptions},
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
    time::SystemTime,
};

#[derive(Clone, Copy)]
enum Sample {
    Pcm16,
    Pcm24,
    Pcm32,
    Float32,
}
impl Sample {
    fn width(self) -> usize {
        match self {
            Self::Pcm16 => 2,
            Self::Pcm24 => 3,
            _ => 4,
        }
    }
    fn read(self, b: &[u8]) -> f64 {
        match self {
            Self::Pcm16 => i16::from_le_bytes(b.try_into().unwrap()) as f64 / 32768.,
            Self::Pcm24 => {
                let x = (b[0] as i32) | ((b[1] as i32) << 8) | ((b[2] as i32) << 16);
                ((x << 8) >> 8) as f64 / 8388608.
            }
            Self::Pcm32 => i32::from_le_bytes(b.try_into().unwrap()) as f64 / 2147483648.,
            Self::Float32 => f32::from_le_bytes(b.try_into().unwrap()) as f64,
        }
    }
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

fn fmt(b: &[u8]) -> Result<(usize, Sample), String> {
    if b.len() < 16 {
        return Err("crossfade WAVE fmt chunk is truncated".into());
    }
    let tag = u16le(b);
    let channels = u16le(&b[2..]) as usize;
    let bits = u16le(&b[14..]);
    if !matches!(channels, 1 | 2 | 6) || u32le(&b[4..]) != 48000 {
        return Err(
            "crossfade requires native 48 kHz mono, stereo or declared 5.1(side) WAVE".into(),
        );
    }
    let encoding = if tag == 0xfffe {
        if b.len() != 40 || u16le(&b[16..]) != 22 || u16le(&b[18..]) != bits {
            return Err("unsupported WAVEFORMATEXTENSIBLE for crossfade".into());
        }
        let mask = u32le(&b[20..]);
        if !matches!((channels, mask), (1, 0 | 4) | (2, 3) | (6, 0x60f)) {
            return Err("crossfade source WAVE channel mask is ambiguous or unsupported".into());
        }
        match &b[24..40] {
            [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] => 1,
            [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] => 3,
            _ => return Err("unsupported WAVE sample subtype for crossfade".into()),
        }
    } else {
        if channels == 6 || !(b.len() == 16 || (b.len() == 18 && u16le(&b[16..]) == 0)) {
            return Err("crossfade six-channel PCM must declare a native 5.1(side) mask".into());
        }
        tag
    };
    let sample = match (encoding, bits) {
        (1, 16) => Sample::Pcm16,
        (1, 24) => Sample::Pcm24,
        (1, 32) => Sample::Pcm32,
        (3, 32) => Sample::Float32,
        _ => return Err("crossfade supports PCM16/24/32 or float32 WAVE".into()),
    };
    let align = channels * sample.width();
    if u16le(&b[12..]) as usize != align || u32le(&b[8..]) as usize != 48000 * align {
        return Err("invalid WAVE sample alignment for crossfade".into());
    }
    Ok((channels, sample))
}
fn read_at(f: &mut File, pos: u64, b: &mut [u8]) -> Result<(), String> {
    f.seek(SeekFrom::Start(pos))
        .and_then(|_| f.read_exact(b))
        .map_err(|e| format!("read crossfade WAVE header: {e}"))
}

pub(crate) struct WaveFile {
    file: BufReader<File>,
    size: u64,
    modified: Option<SystemTime>,
    data_offset: u64,
    pub channels: usize,
    pub frames: u64,
    sample: Sample,
    remaining: u64,
}
impl WaveFile {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        if !std::fs::metadata(path)
            .map_err(|e| format!("inspect crossfade source: {e}"))?
            .is_file()
        {
            return Err("crossfade source must be a regular WAVE file".into());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let mut f = options
            .open(path)
            .map_err(|e| format!("open crossfade source: {e}"))?;
        let meta = f.metadata().map_err(|e| e.to_string())?;
        let size = meta.len();
        if !meta.is_file() || size < 12 {
            return Err("crossfade source must be a regular WAVE file".into());
        }
        let mut h = [0u8; 12];
        read_at(&mut f, 0, &mut h)?;
        if &h[8..] != b"WAVE" {
            return Err("crossfade requires actual native PCM RIFF/WAVE or RF64".into());
        }
        let (mut pos, ds) = match &h[..4] {
            b"RIFF" => {
                if u32le(&h[4..]) as u64 != size - 8 {
                    return Err("crossfade RIFF byte count differs from file".into());
                }
                (12, None)
            }
            b"RF64" => {
                if u32le(&h[4..]) != u32::MAX || size < 48 {
                    return Err("invalid crossfade RF64 size sentinel".into());
                }
                let mut d = [0u8; 36];
                read_at(&mut f, 12, &mut d)?;
                if &d[..4] != b"ds64"
                    || u32le(&d[4..]) != 28
                    || u64le(&d[8..]) != size - 8
                    || u32le(&d[32..]) != 0
                {
                    return Err(
                        "crossfade RF64 requires valid ds64 without extra size table".into(),
                    );
                }
                (48, Some((u64le(&d[16..]), u64le(&d[24..]))))
            }
            _ => return Err("crossfade requires actual native PCM RIFF/WAVE or RF64".into()),
        };
        let mut layout = None;
        let mut data = None;
        let mut chunks = 0;
        while pos < size {
            crate::guard::check();
            chunks += 1;
            if chunks > 1024 || size - pos < 8 {
                return Err("crossfade WAVE has excessive or truncated chunks".into());
            }
            let mut h = [0u8; 8];
            read_at(&mut f, pos, &mut h)?;
            let id = &h[..4];
            let n = u32le(&h[4..]);
            let bytes = if let (b"data", Some((d, _))) = (id, ds) {
                if n != u32::MAX {
                    return Err("crossfade RF64 data size sentinel absent".into());
                }
                d
            } else {
                // Additional RF64 size substitutions require a table, which
                // this explicitly strict PCM workflow does not support.
                if ds.is_some() && n == u32::MAX {
                    return Err("crossfade RF64 contains unsupported extra large chunk".into());
                }
                n as u64
            };
            let offset = pos.checked_add(8).ok_or("crossfade WAVE offset overflow")?;
            pos = offset
                .checked_add(bytes)
                .and_then(|p| p.checked_add(bytes & 1))
                .ok_or("crossfade WAVE chunk overflow")?;
            if pos > size {
                return Err("crossfade WAVE chunk extends beyond file".into());
            }
            if id == b"fmt " {
                if layout.is_some() || !matches!(bytes, 16 | 18 | 40) {
                    return Err("crossfade malformed or duplicate WAVE fmt chunk".into());
                }
                let mut b = [0u8; 40];
                read_at(&mut f, offset, &mut b[..bytes as usize])?;
                layout = Some(fmt(&b[..bytes as usize])?);
            } else if id == b"data" {
                if data.replace((offset, bytes)).is_some() {
                    return Err("crossfade duplicate WAVE data chunk".into());
                }
            }
        }
        let (channels, sample) = layout.ok_or("crossfade WAVE missing fmt")?;
        let (data_offset, bytes) = data.ok_or("crossfade WAVE missing data")?;
        let align = (channels * sample.width()) as u64;
        if bytes == 0 || bytes % align != 0 {
            return Err("crossfade WAVE incomplete or empty native PCM".into());
        }
        let frames = bytes / align;
        if ds.is_some_and(|(_, n)| n != frames) {
            return Err("crossfade RF64 ds64 frame count differs from PCM".into());
        }
        crate::audio::reserve_audio(65536).map_err(|e| e.to_string())?;
        Ok(Self {
            file: BufReader::with_capacity(65536, f),
            size,
            modified: meta.modified().ok(),
            data_offset,
            channels,
            frames,
            sample,
            remaining: 0,
        })
    }
    pub(crate) fn window(&mut self, start: u64, count: u64) -> Result<(), String> {
        if count == 0 || count > 96000 || start.checked_add(count).is_none_or(|e| e > self.frames) {
            return Err(
                "crossfade source has insufficient actual PCM handle or oversized window".into(),
            );
        }
        let offset = start
            .checked_mul((self.channels * self.sample.width()) as u64)
            .and_then(|v| v.checked_add(self.data_offset))
            .ok_or("crossfade PCM seek overflow")?;
        self.file
            .seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        self.remaining = count;
        Ok(())
    }
    pub(crate) fn frame(&mut self) -> Result<[f64; 6], String> {
        if self.remaining == 0 {
            return Err("crossfade source window overread".into());
        }
        let mut bytes = [0u8; 24];
        let w = self.sample.width();
        let align = self.channels * w;
        self.file
            .read_exact(&mut bytes[..align])
            .map_err(|e| format!("read crossfade PCM window: {e}"))?;
        let mut result = [0.; 6];
        for ch in 0..self.channels {
            result[ch] = self.sample.read(&bytes[ch * w..(ch + 1) * w]);
            if !result[ch].is_finite() {
                return Err("nonfinite PCM in crossfade source handle".into());
            }
        }
        self.remaining -= 1;
        Ok(result)
    }
    pub(crate) fn finish(&self) -> Result<(), String> {
        let meta = self.file.get_ref().metadata().map_err(|e| e.to_string())?;
        if self.remaining != 0 || meta.len() != self.size || meta.modified().ok() != self.modified {
            return Err("crossfade source changed or window was not read completely".into());
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn fixture(
        ch: usize,
        encoding: u16,
        bits: u16,
        mask: u32,
        rate: u32,
        data: &[u8],
        rf64: bool,
    ) -> Vec<u8> {
        let extended = ch == 6;
        let mut fmt = Vec::new();
        fmt.extend((if extended { 0xfffeu16 } else { encoding }).to_le_bytes());
        fmt.extend((ch as u16).to_le_bytes());
        fmt.extend(rate.to_le_bytes());
        let align = ch as u16 * bits / 8;
        fmt.extend((rate * align as u32).to_le_bytes());
        fmt.extend(align.to_le_bytes());
        fmt.extend(bits.to_le_bytes());
        if extended {
            fmt.extend(22u16.to_le_bytes());
            fmt.extend(bits.to_le_bytes());
            fmt.extend(mask.to_le_bytes());
            fmt.extend((encoding as u32).to_le_bytes());
            fmt.extend([0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
        }
        let mut body = b"WAVE".to_vec();
        if rf64 {
            body.extend(b"ds64");
            body.extend(28u32.to_le_bytes());
            body.extend(0u64.to_le_bytes());
            body.extend((data.len() as u64).to_le_bytes());
            body.extend((data.len() as u64 / align as u64).to_le_bytes());
            body.extend(0u32.to_le_bytes());
        }
        body.extend(b"fmt ");
        body.extend((fmt.len() as u32).to_le_bytes());
        body.extend(fmt);
        body.extend(b"data");
        body.extend((if rf64 { u32::MAX } else { data.len() as u32 }).to_le_bytes());
        body.extend(data);
        if data.len() % 2 != 0 {
            body.push(0);
        }
        if rf64 {
            let len = body.len() as u64;
            body[12..20].copy_from_slice(&len.to_le_bytes());
        }
        let mut wav = if rf64 {
            b"RF64".to_vec()
        } else {
            b"RIFF".to_vec()
        };
        wav.extend((if rf64 { u32::MAX } else { body.len() as u32 }).to_le_bytes());
        wav.extend(body);
        wav
    }
    pub(crate) fn dir() -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!(
            "kimo-crossfade-window-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&d).unwrap();
        d
    }
    #[test]
    fn exact_pcm24_and_native_rf64_windows_refuse_truncation_and_nonfinite() {
        let d = dir();
        let mut pcm = Vec::new();
        for i in 0..8i32 {
            for a in [1024 * i - 524288, 524288 - 2048 * i] {
                pcm.extend(&a.to_le_bytes()[..3]);
            }
        }
        for large in [false, true] {
            let p = d.join(format!("native-{large}.wav"));
            std::fs::write(&p, fixture(2, 1, 24, 3, 48000, &pcm, large)).unwrap();
            let mut w = WaveFile::open(&p).unwrap();
            assert_eq!((w.channels, w.frames), (2, 8));
            assert!(w.window(7, 2).is_err());
            w.window(3, 3).unwrap();
            for i in 3..6i32 {
                let f = w.frame().unwrap();
                assert_eq!(f[0], (1024 * i - 524288) as f64 / 8388608.);
                assert_eq!(f[1], (524288 - 2048 * i) as f64 / 8388608.);
            }
            assert!(w.frame().is_err());
            w.finish().unwrap();
        }
        let data = [1.5f32, -0.5, 0.25, 0., -0.25, 0.75]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        let p = d.join("float.wav");
        std::fs::write(&p, fixture(6, 3, 32, 0x60f, 48000, &data, false)).unwrap();
        let mut w = WaveFile::open(&p).unwrap();
        w.window(0, 1).unwrap();
        assert_eq!(w.frame().unwrap(), [1.5, -0.5, 0.25, 0., -0.25, 0.75]);
        drop(w);
        std::fs::write(&p, fixture(6, 3, 32, 0x3f, 48000, &data, false)).unwrap();
        assert!(WaveFile::open(&p).is_err());
        std::fs::write(&p, fixture(6, 3, 32, 0x60f, 44100, &data, false)).unwrap();
        assert!(WaveFile::open(&p).is_err());
        let mut b = fixture(6, 3, 32, 0x60f, 48000, &data, false);
        b.pop();
        std::fs::write(&p, b).unwrap();
        assert!(WaveFile::open(&p).is_err());
        std::fs::write(
            &p,
            fixture(1, 3, 32, 4, 48000, &f32::NAN.to_le_bytes(), false),
        )
        .unwrap();
        let mut w = WaveFile::open(&p).unwrap();
        w.window(0, 1).unwrap();
        assert!(w.frame().is_err());
        drop(w);
        std::fs::remove_dir_all(d).unwrap();
    }
}
