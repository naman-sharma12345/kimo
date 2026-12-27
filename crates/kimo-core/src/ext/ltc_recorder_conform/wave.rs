//! Strict native, contiguous BWF input and canonical float WAVE output.
//! No demux guessing, sample-rate conversion, edit lists or external paths.
use std::ops::Range;
pub(super) const SR: u32 = 48000;
pub(super) const DAY: u64 = SR as u64 * 86400;
pub(super) const MIN_FRAMES: usize = 4 * SR as usize;
pub(super) const MAX_FRAMES: usize = 60 * SR as usize;
pub(super) const MAX_FILE: usize = MAX_FRAMES * 8 * 3 + (4 << 20);
const PCM_GUID: [u8; 16] = [
    1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes(b.try_into().unwrap())
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b.try_into().unwrap())
}
fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b.try_into().unwrap())
}
pub(super) struct Bwf {
    pub channels: usize,
    pub bits: usize,
    pub frames: usize,
    pub reference: u64,
    data: Range<usize>,
}
impl Bwf {
    pub fn sample(&self, raw: &[u8], frame: usize, ch: usize) -> f32 {
        let n = self.bits / 8;
        let i = self.data.start + (frame * self.channels + ch) * n;
        if n == 2 {
            i16::from_le_bytes(raw[i..i + 2].try_into().unwrap()) as f32 / 32768.
        } else {
            (i32::from_le_bytes([0, raw[i], raw[i + 1], raw[i + 2]]) >> 8) as f32 / 8388608.
        }
    }
}
fn format(f: &[u8]) -> Result<(usize, usize), String> {
    if f.len() < 16 {
        return Err("truncated BWF format".into());
    }
    let tag = u16le(&f[0..2]);
    let channels = u16le(&f[2..4]) as usize;
    let bits = u16le(&f[14..16]) as usize;
    if !(2..=8).contains(&channels) || !matches!(bits, 16 | 24) || u32le(&f[4..8]) != SR {
        return Err(
            "LTC recorder conform requires 2..8 channels of native 48 kHz PCM16/PCM24 BWF".into(),
        );
    }
    let block = channels * bits / 8;
    if u16le(&f[12..14]) as usize != block || u32le(&f[8..12]) as usize != block * SR as usize {
        return Err("BWF format block alignment or byte rate differs from native PCM".into());
    }
    match tag{
        1 if f.len()==16 || (f.len()==18&&u16le(&f[16..18])==0)=>{},
        0xfffe if f.len()==40&&u16le(&f[16..18])==22&&u16le(&f[18..20]) as usize==bits&&f[24..40]==PCM_GUID=>{
            let mask=u32le(&f[20..24]);if mask!=0&&mask.count_ones()as usize!=channels{return Err("BWF extensible channel mask disagrees with native channel count".into());}
        }
        _=>return Err("BWF source must be standard integer PCM or PCM WAVEFORMATEXTENSIBLE; no altered valid-bit clocks".into()),
    }
    Ok((channels, bits))
}
pub(super) fn parse(b: &[u8]) -> Result<Bwf, String> {
    if b.len() < 12
        || b.len() > MAX_FILE
        || &b[..4] != b"RIFF"
        || &b[8..12] != b"WAVE"
        || (u32le(&b[4..8]) as usize).checked_add(8) != Some(b.len())
    {
        return Err("LTC recorder conform requires a complete little-endian RIFF BWF (no RF64, external references or trailing data)".into());
    }
    let (mut pos, mut fmt, mut reference, mut fact, mut data) = (12, None, None, None, None);
    let mut chunks = 0;
    while pos < b.len() {
        crate::guard::check();
        chunks += 1;
        if chunks > 128 {
            return Err("too many BWF chunks".into());
        }
        if b.len() - pos < 8 {
            return Err("truncated BWF chunk header".into());
        }
        let id = &b[pos..pos + 4];
        let n = u32le(&b[pos + 4..pos + 8]) as usize;
        let start = pos + 8;
        let end = start
            .checked_add(n)
            .filter(|e| *e <= b.len())
            .ok_or("truncated BWF chunk")?;
        pos = end
            .checked_add(n & 1)
            .filter(|e| *e <= b.len())
            .ok_or("missing BWF pad byte")?;
        let payload = &b[start..end];
        match id{
            b"fmt " if fmt.is_none()=>fmt=Some(format(payload)?),
            b"bext" if reference.is_none()=>{
                if !(602..=1<<20).contains(&n)||u16le(&payload[346..348])>2{return Err("unsupported BWF broadcast extension".into());}
                reference=Some(u64le(&payload[338..346]));
            }
            b"fact" if fact.is_none()&&n==4=>fact=Some(u32le(payload)),
            b"data" if data.is_none()=>data=Some(start..end),
            b"JUNK"|b"PAD "|b"iXML"|b"axml" if n<=1<<20=>{},
            b"LIST" if n>=4&&n<=1<<20&&&payload[..4]==b"INFO"=>{},
            _=>return Err("unsupported or duplicate BWF chunk; native uninterrupted data and unambiguous metadata required".into()),
        }
    }
    let (channels, bits) = fmt.ok_or("BWF source missing fmt")?;
    let reference = reference.ok_or("BWF source missing bext TimeReference")?;
    let data = data.ok_or("BWF source missing contiguous data")?;
    let block = channels * bits / 8;
    let frames = data.len() / block;
    if data.len() % block != 0 || fact.is_some_and(|f| f as usize != frames) {
        return Err("BWF data length differs from complete native sample frames".into());
    }
    if !(MIN_FRAMES..=MAX_FRAMES).contains(&frames) {
        return Err("LTC conform supports full recorder takes of 4..60 seconds".into());
    }
    if reference.checked_add(frames as u64).is_none_or(|x| x > DAY) {
        return Err("BWF time reference/recording extent crosses one programme day".into());
    }
    Ok(Bwf {
        channels,
        bits,
        frames,
        reference,
        data,
    })
}
pub(super) fn header(frames: usize, channels: usize, reference: u64) -> Result<Vec<u8>, String> {
    let data = frames
        .checked_mul(channels)
        .and_then(|x| x.checked_mul(4))
        .and_then(|x| u32::try_from(x).ok())
        .ok_or("float BWF data overflow")?;
    let (count, channels32) = (
        u32::try_from(frames).map_err(|_| "float BWF fact overflow")?,
        channels as u32,
    );
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend(0u32.to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(18u32.to_le_bytes());
    b.extend(3u16.to_le_bytes());
    b.extend((channels as u16).to_le_bytes());
    b.extend(SR.to_le_bytes());
    b.extend((SR * channels32 * 4).to_le_bytes());
    b.extend((channels as u16 * 4).to_le_bytes());
    b.extend(32u16.to_le_bytes());
    b.extend(0u16.to_le_bytes());
    b.extend(b"fact");
    b.extend(4u32.to_le_bytes());
    b.extend(count.to_le_bytes());
    b.extend(b"bext");
    b.extend(602u32.to_le_bytes());
    let mut bext = [0u8; 602];
    let label = b"Kimo measured recorder clock conform";
    bext[..label.len()].copy_from_slice(label);
    bext[256..260].copy_from_slice(b"Kimo");
    bext[338..346].copy_from_slice(&reference.to_le_bytes());
    b.extend(bext);
    b.extend(b"data");
    b.extend(data.to_le_bytes());
    let riff_size = u32::try_from(b.len() - 8)
        .ok()
        .and_then(|n| n.checked_add(data))
        .ok_or("float BWF RIFF extent overflow")?;
    b[4..8].copy_from_slice(&riff_size.to_le_bytes());
    Ok(b)
}
