//! Disk-backed intermediate. RAM for the summing/quantizing loop is constant;
//! stereo render stems may still require the existing mixer's memory budget.
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};
const BLOCK: usize = 4096;
const CHANNEL_MASK: u32 = 0x60f; // FL, FR, FC, LFE, SL, SR, in WAVE bit order.

pub(super) struct Bus {
    f: File,
    frames: u64,
}
impl Bus {
    pub fn new(dir: &Path, frames: u64) -> Result<Self, String> {
        let f = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(dir.join("surround-bus.f32le"))
            .map_err(|e| e.to_string())?;
        f.set_len(frames.checked_mul(24).ok_or("5.1 bus size overflow")?)
            .map_err(|e| e.to_string())?;
        Ok(Self { f, frames })
    }
    pub fn add(
        &mut self,
        start: u64,
        frames: u64,
        m: &[[f32; 6]; 6],
        input_channels: usize,
        mut input: impl FnMut(u64) -> Result<[f32; 6], String>,
    ) -> Result<(), String> {
        if start.checked_add(frames).is_none_or(|e| e > self.frames) {
            return Err("route extends beyond bus".into());
        }
        let mut b = vec![0u8; BLOCK * 24];
        let mut done = 0u64;
        while done < frames {
            crate::guard::check();
            let n = (frames - done).min(BLOCK as u64) as usize;
            let pos = (start + done) * 24;
            let block = &mut b[..n * 24];
            self.f
                .seek(SeekFrom::Start(pos))
                .and_then(|_| self.f.read_exact(block))
                .map_err(|e| format!("read 5.1 bus: {e}"))?;
            for (i, frame) in block.chunks_exact_mut(24).enumerate() {
                let x = input(done + i as u64)?;
                for (row, ch) in frame.chunks_exact_mut(4).enumerate() {
                    let mut sum = f32::from_le_bytes(ch[..].try_into().unwrap());
                    for k in 0..input_channels {
                        sum += m[row][k] * x[k];
                    }
                    if !sum.is_finite() {
                        return Err("non-finite 5.1 signal".into());
                    }
                    ch.copy_from_slice(&sum.to_le_bytes());
                }
            }
            self.f
                .seek(SeekFrom::Start(pos))
                .and_then(|_| self.f.write_all(block))
                .map_err(|e| format!("write 5.1 bus: {e}"))?;
            done += n as u64;
        }
        Ok(())
    }
    pub fn finish(mut self, path: &Path, gain: f64) -> Result<([f64; 6], bool), String> {
        self.f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let mut dst = File::create(path).map_err(|e| e.to_string())?;
        let rf64 = header(&mut dst, self.frames).map_err(|e| e.to_string())?;
        let mut peak = [0f64; 6];
        let mut b = vec![0u8; BLOCK * 24];
        let mut out = Vec::with_capacity(BLOCK * 18);
        let mut remaining = self.frames;
        while remaining > 0 {
            crate::guard::check();
            let n = remaining.min(BLOCK as u64) as usize;
            let block = &mut b[..n * 24];
            self.f.read_exact(block).map_err(|e| e.to_string())?;
            out.clear();
            for (i, ch) in block.chunks_exact(4).enumerate() {
                let x = f64::from(f32::from_le_bytes(ch.try_into().unwrap())) * gain;
                if !x.is_finite() || x.abs() > 1.0 {
                    return Err(format!(
                        "surround master exceeds full scale on channel {}; lower output_gain_db",
                        i % 6 + 1
                    ));
                }
                peak[i % 6] = peak[i % 6].max(x.abs());
                let q = (x * 8388608.).round().clamp(-8388608., 8388607.) as i32;
                out.extend_from_slice(&q.to_le_bytes()[..3]);
            }
            dst.write_all(&out)
                .map_err(|e| format!("write 5.1 master: {e}"))?;
            remaining -= n as u64;
        }
        dst.sync_all()
            .map_err(|e| format!("sync 5.1 master: {e}"))?;
        Ok((peak, rf64))
    }
}
/// 24-bit WAVE_FORMAT_EXTENSIBLE; switch to RF64 before RIFF's 4 GiB ceiling.
fn header(w: &mut impl Write, frames: u64) -> io::Result<bool> {
    let data = frames.checked_mul(18).ok_or(io::ErrorKind::InvalidInput)?;
    let riff = data.checked_add(60).ok_or(io::ErrorKind::InvalidInput)?;
    let large = riff > u32::MAX as u64;
    w.write_all(if large { b"RF64" } else { b"RIFF" })?;
    w.write_all(&(if large { u32::MAX } else { riff as u32 }).to_le_bytes())?;
    w.write_all(b"WAVE")?;
    if large {
        w.write_all(b"ds64")?;
        w.write_all(&28u32.to_le_bytes())?;
        w.write_all(
            &riff
                .checked_add(36)
                .ok_or(io::ErrorKind::InvalidInput)?
                .to_le_bytes(),
        )?;
        w.write_all(&data.to_le_bytes())?;
        w.write_all(&frames.to_le_bytes())?;
        w.write_all(&0u32.to_le_bytes())?;
    }
    w.write_all(b"fmt ")?;
    w.write_all(&40u32.to_le_bytes())?;
    w.write_all(&0xfffeu16.to_le_bytes())?;
    w.write_all(&6u16.to_le_bytes())?;
    w.write_all(&48000u32.to_le_bytes())?;
    w.write_all(&(48000u32 * 18).to_le_bytes())?;
    for n in [18u16, 24, 22, 24] {
        w.write_all(&n.to_le_bytes())?
    }
    w.write_all(&CHANNEL_MASK.to_le_bytes())?;
    w.write_all(&[1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113])?;
    w.write_all(b"data")?;
    w.write_all(&(if large { u32::MAX } else { data as u32 }).to_le_bytes())?;
    Ok(large)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extensible_and_rf64_sizes_are_consistent() {
        let mut b = vec![];
        assert!(!header(&mut b, 50).unwrap());
        assert_eq!(b.len(), 68);
        assert_eq!(&b[40..44], &CHANNEL_MASK.to_le_bytes());
        assert_eq!(&b[64..68], &900u32.to_le_bytes());
        b.clear();
        let n = 300_000_000;
        assert!(header(&mut b, n).unwrap());
        assert_eq!(b.len(), 104);
        assert_eq!(&b[..4], b"RF64");
        assert_eq!(&b[20..28], &(n * 18 + 96).to_le_bytes());
        assert_eq!(&b[28..36], &(n * 18).to_le_bytes());
        assert_eq!(&b[36..44], &n.to_le_bytes());
    }
}
