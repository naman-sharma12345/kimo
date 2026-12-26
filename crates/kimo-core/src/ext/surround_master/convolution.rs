//! Offline native room / speaker convolution on the exact 48 kHz clock.
//! IRs are user-registered WAVE assets pinned by full-file SHA256. Finite
//! PCM is decoded exactly, no hidden SRC, level normalization or onset trim.
//! Overlap-add uses f64 transforms, sufficient zero padding, explicit anchor,
//! and complete programme history regardless of export crop.
use crate::audio::surround_graph::{Convolution, Graph, MAX_IR_FRAMES};
use crate::model::Project;
use rustfft::{num_complex::Complex, FftPlanner};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs::OpenOptions, io::Read, path::Path};

type Frame = [f32; 6];
const MAX_FILE_BYTES: usize = MAX_IR_FRAMES * 24 + 1024 * 1024;
struct Impulse {
    kernels: Vec<Vec<f64>>,
    sha256: String,
}
impl Impulse {
    fn len(&self) -> usize {
        self.kernels[0].len()
    }
    fn validate_pin(&self, c: &Convolution) -> Result<(), String> {
        c.validate()?;
        if self.sha256 != c.sha256 {
            return Err(format!(
                "convolution IR asset '{}' SHA256 differs from the authored pin",
                c.asset_id
            ));
        }
        if c.anchor_sample >= self.len() {
            return Err("convolution anchor_sample must be within the actual IR".into());
        }
        Ok(())
    }
}
fn reserve(n: usize) -> Result<(), String> {
    crate::audio::reserve_audio(n).map_err(|e| e.to_string())
}
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes(b[..2].try_into().unwrap())
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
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
            Sample::Pcm16 => 2,
            Sample::Pcm24 => 3,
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
fn layout(f: &[u8]) -> Result<(usize, Sample), String> {
    if f.len() < 16 {
        return Err("truncated convolution IR fmt chunk".into());
    }
    let tag = u16le(f);
    let channels = u16le(&f[2..]) as usize;
    let bits = u16le(&f[14..]);
    if !matches!(channels, 1 | 6) || u32le(&f[4..]) != 48000 {
        return Err("convolution IR requires native 48 kHz mono or declared 5.1(side) WAVE".into());
    }
    let encoding = if tag == 0xfffe {
        if f.len() != 40 || u16le(&f[16..]) != 22 || u16le(&f[18..]) != bits {
            return Err("invalid convolution IR WAVEFORMATEXTENSIBLE".into());
        }
        let mask = u32le(&f[20..]);
        if (channels == 6 && mask != 0x60f) || (channels == 1 && !matches!(mask, 0 | 4)) {
            return Err("convolution IR speaker mask is not mono or declared 5.1(side)".into());
        }
        match &f[24..40] {
            [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] => 1,
            [3, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] => 3,
            _ => return Err("unsupported convolution IR WAVE subtype".into()),
        }
    } else {
        if channels != 1 || !(f.len() == 16 || (f.len() == 18 && u16le(&f[16..]) == 0)) {
            return Err("six-channel convolution IR must declare a 5.1(side) speaker mask".into());
        }
        tag
    };
    let sample = match (encoding, bits) {
        (1, 16) => Sample::Pcm16,
        (1, 24) => Sample::Pcm24,
        (1, 32) => Sample::Pcm32,
        (3, 32) => Sample::Float32,
        _ => return Err("IR supports PCM16/24/32 or float32 WAVE".into()),
    };
    let align = sample.width() * channels;
    if u16le(&f[12..]) as usize != align || u32le(&f[8..]) as usize != 48000 * align {
        return Err("invalid convolution IR WAVE block alignment".into());
    }
    Ok((channels, sample))
}
fn decode(bytes: &[u8], sha256: String) -> Result<Impulse, String> {
    if bytes.len() < 12
        || bytes.len() > MAX_FILE_BYTES
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
        || u32le(&bytes[4..]) as usize != bytes.len() - 8
    {
        return Err("convolution IR must be a bounded RIFF/WAVE file".into());
    }
    let mut fmt = None;
    let mut data = None;
    let mut pos = 12usize;
    let mut chunks = 0;
    while pos < bytes.len() {
        crate::guard::check();
        chunks += 1;
        if chunks > 1024 {
            return Err("too many convolution IR WAVE chunks".into());
        }
        let h = bytes
            .get(pos..pos + 8)
            .ok_or("truncated convolution IR WAVE chunk")?;
        let n = u32le(&h[4..]) as usize;
        let first = pos.checked_add(8).ok_or("IR chunk offset overflow")?;
        let end = first.checked_add(n).ok_or("IR chunk length overflow")?;
        let payload = bytes
            .get(first..end)
            .ok_or("truncated convolution IR WAVE data")?;
        pos = end.checked_add(n & 1).ok_or("IR chunk padding overflow")?;
        if pos > bytes.len() {
            return Err("missing convolution IR WAVE padding".into());
        }
        match &h[..4] {
            b"fmt " => {
                if fmt.replace(layout(payload)?).is_some() {
                    return Err("duplicate convolution IR fmt chunk".into());
                }
            }
            b"data" => {
                if data.replace(payload).is_some() {
                    return Err("duplicate convolution IR data chunk".into());
                }
            }
            _ => {} // Bounded ancillary RIFF chunks do not affect PCM.
        }
    }
    let (channels, sample) = fmt.ok_or("convolution IR missing fmt chunk")?;
    let data = data.ok_or("convolution IR missing data chunk")?;
    let align = channels * sample.width();
    let frames = data.len() / align;
    if data.len() % align != 0 || frames == 0 || frames > MAX_IR_FRAMES {
        return Err("convolution IR needs 1..384000 complete sample frames (8 seconds)".into());
    }
    reserve(frames * channels * size_of::<f64>())?;
    let mut kernels: Vec<Vec<f64>> = (0..channels).map(|_| Vec::with_capacity(frames)).collect();
    for (i, frame) in data.chunks_exact(align).enumerate() {
        if i % 4096 == 0 {
            crate::guard::check();
        }
        for (k, word) in kernels.iter_mut().zip(frame.chunks_exact(sample.width())) {
            let x = sample.read(word);
            if !x.is_finite() {
                return Err("nonfinite convolution IR sample".into());
            }
            k.push(x);
        }
    }
    Ok(Impulse { kernels, sha256 })
}
fn load(path: &Path) -> Result<Impulse, String> {
    let size = |m: &std::fs::Metadata| -> Result<usize, String> {
        let n = usize::try_from(m.len()).map_err(|_| "IR file length overflow")?;
        if !m.is_file() || !(12..=MAX_FILE_BYTES).contains(&n) {
            return Err(
                "convolution IR requires a regular WAVE file within its bounded byte limit".into(),
            );
        }
        Ok(n)
    };
    // Defense against a blocking FIFO/path replacement. The same opened
    // handle supplies all hashed and decoded contents.
    size(&std::fs::metadata(path).map_err(|e| format!("inspect convolution IR: {e}"))?)?;
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NONBLOCK);
    }
    let mut file = o
        .open(path)
        .map_err(|e| format!("open convolution IR: {e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let n = size(&meta)?;
    reserve(n)?;
    let mut bytes = vec![0u8; n];
    let mut hash = crate::deps::Sha256::new();
    for block in bytes.chunks_mut(65536) {
        crate::guard::check();
        file.read_exact(block)
            .map_err(|e| format!("read convolution IR: {e}"))?;
        hash.update(block);
    }
    let after = file.metadata().map_err(|e| e.to_string())?;
    if after.len() != meta.len() || after.modified().ok() != meta.modified().ok() {
        return Err("convolution IR changed while reading".into());
    }
    decode(&bytes, hash.finish_hex())
}
fn asset_ir(p: &Project, id: &str) -> Result<Impulse, String> {
    // The insert's authored SHA pin and the optional project original-media
    // pin are independent. A user must explicitly unpin the original before
    // inspecting/re-authoring against changed IR bytes.
    crate::media_pins::verify_asset(p, id)?;
    let a = p
        .assets
        .get(id)
        .ok_or_else(|| format!("missing convolution IR asset '{id}'"))?;
    load(Path::new(&p.resolve(&a.path)))
}
pub(super) fn inspect(p: &Project, id: &str) -> Result<Value, String> {
    let ir = asset_ir(p, id)?;
    let peak: Vec<_> = ir
        .kernels
        .iter()
        .map(|k| k.iter().fold(0.0f64, |m, x| m.max(x.abs())))
        .collect();
    let first_nonzero: Vec<_> = ir
        .kernels
        .iter()
        .map(|k| k.iter().position(|x| *x != 0.))
        .collect();
    Ok(
        json!({"asset_id":id,"sample_rate":48000,"ir_frames":ir.len(),"channels":ir.kernels.len(),
        "layout":if ir.kernels.len()==1{"mono_common"}else{"5.1(side)_diagonal"},
        "sha256":ir.sha256,"sample_peak":peak,"first_nonzero_sample":first_nonzero,
        "insert":{"kind":"convolution","asset_id":id,"sha256":ir.sha256,"wet":1.,"wet_gain_db":0.,"anchor_sample":0},
        "note":"Coefficients and recorded predelay are retained exactly; inspect does not infer an acoustic alignment anchor."}),
    )
}
/// Authoring validates every pin once, without holding all IRs in RAM.
pub(super) fn validate_graph(p: &Project, g: &Graph) -> Result<(), String> {
    g.validate_assets(&p.assets)?;
    let mut known = BTreeMap::<&str, (String, usize)>::new();
    for c in g.convolutions() {
        if !known.contains_key(c.asset_id.as_str()) {
            let ir = asset_ir(p, &c.asset_id)?;
            known.insert(c.asset_id.as_str(), (ir.sha256.clone(), ir.len()));
        }
        let (sha, n) = &known[c.asset_id.as_str()];
        c.validate()?;
        if sha != &c.sha256 {
            return Err(format!(
                "convolution IR asset '{}' SHA256 differs from the authored pin",
                c.asset_id
            ));
        }
        if c.anchor_sample >= *n {
            return Err("convolution anchor_sample must be within the actual IR".into());
        }
    }
    Ok(())
}
pub(super) fn process(
    p: &Project,
    c: &Convolution,
    frames: u64,
    read: impl FnMut() -> Result<Frame, String>,
    dry: impl FnMut() -> Result<Frame, String>,
    write: impl FnMut(Frame) -> Result<(), String>,
) -> Result<(), String> {
    let ir = asset_ir(p, &c.asset_id)?;
    ir.validate_pin(c)?;
    convolve(&ir, c, frames, read, dry, write)
}

/// Linear, not circular, convolution. N >= 2M means the valid input hop
/// H=N-M+1 is at least M-1, so one preceding M-1 tail contains every
/// overlapping contribution. Explicit anchor A selects output y[n+A]
/// without shifting or guessing acoustic predelay.
fn convolve(
    ir: &Impulse,
    c: &Convolution,
    frames: u64,
    mut read: impl FnMut() -> Result<Frame, String>,
    mut dry: impl FnMut() -> Result<Frame, String>,
    mut write: impl FnMut(Frame) -> Result<(), String>,
) -> Result<(), String> {
    ir.validate_pin(c)?;
    let anchor = c.anchor_sample;
    if frames == 0 {
        return Ok(());
    }
    let identity = c.wet_gain_db == 0.
        && ir.kernels.iter().all(|k| {
            k.iter()
                .enumerate()
                .all(|(i, x)| *x == if i == anchor { 1. } else { 0. })
        });
    if c.wet == 0. || identity {
        // Exact bypass / aligned unit impulse, including signed PCM zeros.
        for i in 0..frames {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            write(read()?)?;
        }
        return Ok(());
    }
    let m = ir.len();
    let n = (m * 2).max(2048).next_power_of_two();
    let hop = n - m + 1;
    // Includes half spectra for one or six kernels, complex workspace and
    // two FFT plans/scratch, six-channel block and overlap, plus headroom.
    // The decoded IR already exists and is accounted as live memory.
    reserve(
        n.checked_mul(176 + 8 * ir.kernels.len())
            .ok_or("convolution memory estimate overflow")?,
    )?;
    let mut planner = FftPlanner::<f64>::new();
    let forward = planner.plan_fft_forward(n);
    let inverse = planner.plan_fft_inverse(n);
    let scratch_len = forward
        .get_inplace_scratch_len()
        .max(inverse.get_inplace_scratch_len());
    if scratch_len > 2 * n {
        return Err("unexpected convolution FFT scratch extent".into());
    }
    let mut scratch = vec![Complex::ZERO; scratch_len];
    let mut fft = vec![Complex::ZERO; n];
    let mut spectra = Vec::with_capacity(ir.kernels.len());
    for k in &ir.kernels {
        crate::guard::check();
        fft.fill(Complex::ZERO);
        for (z, x) in fft.iter_mut().zip(k) {
            z.re = *x;
        }
        forward.process_with_scratch(&mut fft, &mut scratch);
        spectra.push(fft[..=n / 2].to_vec());
    }
    let mut data = vec![[0.0f64; 6]; hop];
    let mut overlap = vec![[0.0f64; 6]; m - 1];
    let extent = frames
        .checked_add(anchor as u64)
        .ok_or("convolution sample clock overflow")?;
    let gain = c.wet * 10f64.powf(c.wet_gain_db / 20.);
    let dry_gain = 1. - c.wet;
    let mut base = 0u64;
    let mut consumed = 0u64;
    let mut emitted = 0u64;
    while base < extent {
        crate::guard::check();
        let take = (extent - base).min(hop as u64) as usize;
        for v in &mut data[..take] {
            *v = if consumed < frames {
                consumed += 1;
                read()?.map(f64::from)
            } else {
                [0.; 6]
            };
        }
        for ch in 0..6 {
            crate::guard::check();
            fft.fill(Complex::ZERO);
            for (z, x) in fft.iter_mut().zip(&data[..take]) {
                z.re = x[ch];
            }
            forward.process_with_scratch(&mut fft, &mut scratch);
            let h = &spectra[if spectra.len() == 1 { 0 } else { ch }];
            for (i, z) in fft.iter_mut().enumerate() {
                *z *= if i <= n / 2 { h[i] } else { h[n - i].conj() };
            }
            inverse.process_with_scratch(&mut fft, &mut scratch);
            for i in 0..take {
                data[i][ch] = fft[i].re / n as f64 + overlap.get(i).map_or(0., |v| v[ch]);
            }
            // hop >= M-1, so no preceding tail survives past this hop.
            for (i, v) in overlap.iter_mut().enumerate() {
                v[ch] = fft[hop + i].re / n as f64;
            }
        }
        for (i, x) in data[..take].iter().enumerate() {
            if i % 4096 == 0 {
                crate::guard::check();
            }
            if base + (i as u64) < anchor as u64 {
                continue;
            }
            let d = if dry_gain == 0. { [0.; 6] } else { dry()? };
            let y = std::array::from_fn(|ch| (x[ch] * gain + d[ch] as f64 * dry_gain) as f32);
            if y.iter().any(|x| !x.is_finite()) {
                return Err("convolution produced nonfinite PCM".into());
            }
            write(y)?;
            emitted += 1;
        }
        base += take as u64;
    }
    if consumed != frames || emitted != frames {
        return Err("convolution changed the exact programme sample count".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cfg(anchor_sample: usize, wet: f64) -> Convolution {
        Convolution {
            asset_id: "ir".into(),
            sha256: "a".repeat(64),
            wet,
            wet_gain_db: 0.,
            anchor_sample,
        }
    }
    fn run(x: &[Frame], k: Vec<Vec<f64>>, c: &Convolution) -> Vec<Frame> {
        let ir = Impulse {
            kernels: k,
            sha256: "a".repeat(64),
        };
        let mut r = x.iter().copied();
        let mut d = x.iter().copied();
        let mut out = Vec::new();
        convolve(
            &ir,
            c,
            x.len() as u64,
            || r.next().ok_or("overread input".into()),
            || d.next().ok_or("overread dry".into()),
            |f| {
                out.push(f);
                Ok(())
            },
        )
        .unwrap();
        assert!(r.next().is_none());
        assert_eq!(out.len(), x.len());
        out
    }
    fn signal(n: usize) -> Vec<Frame> {
        let mut r = 52u64;
        (0..n)
            .map(|_| {
                std::array::from_fn(|_| {
                    r = r.wrapping_mul(6364136223846793005).wrapping_add(1);
                    ((r >> 40) as f32 / (1u32 << 24) as f32 - 0.5) * 0.25
                })
            })
            .collect()
    }
    fn oracle(x: &[Frame], h: &[Vec<f64>], c: &Convolution, actual: &[Frame]) {
        // Independent time-domain scalar sum of nonzero taps; no FFT.
        let taps: Vec<Vec<_>> = h
            .iter()
            .map(|k| {
                k.iter()
                    .copied()
                    .enumerate()
                    .filter(|(_, v)| *v != 0.)
                    .collect()
            })
            .collect();
        let mut error = 0.0f64;
        for i in 0..x.len() {
            for ch in 0..6 {
                let kernel = &taps[if taps.len() == 1 { 0 } else { ch }];
                let wet: f64 = kernel
                    .iter()
                    .map(|(k, v)| {
                        (i + c.anchor_sample)
                            .checked_sub(*k)
                            .and_then(|j| x.get(j))
                            .map_or(0., |x| x[ch] as f64 * *v)
                    })
                    .sum();
                let expected = (wet * c.wet * 10f64.powf(c.wet_gain_db / 20.)
                    + x[i][ch] as f64 * (1. - c.wet)) as f32;
                error = error.max((actual[i][ch] as f64 - expected as f64).abs());
            }
        }
        eprintln!("maximum scalar convolution absolute error: {error:e}");
        assert!(
            error < 2.0e-7,
            "linear convolution differs from direct oracle"
        );
    }
    #[test]
    fn dense_mono_and_long_asymmetric_diagonal_match_linear_oracle_across_fft_hops() {
        let x = signal(12001);
        let mono = vec![(0..83)
            .map(|i| ((i * 31 % 101) as f64 / 101. - 0.5) * 0.03)
            .collect()];
        let c = cfg(31, 0.37);
        oracle(&x, &mono, &c, &run(&x, mono.clone(), &c));
        let mut h = vec![vec![0.; 3001]; 6];
        for ch in 0..6 {
            for (i, v) in [
                (0, 0.12),
                (17 + ch * 13, -0.45),
                (119 + ch * 17, 0.25),
                (2400 + ch * 79, 0.0625),
                (3000, -0.04),
            ] {
                h[ch][i] = v;
            }
        }
        // 8192 point FFT, hop 5192: crosses two overlap boundaries.
        let mut c = cfg(17, 0.91);
        c.wet_gain_db = 3.;
        oracle(&x, &h, &c, &run(&x, h.clone(), &c));
        // Anchor extends output clock past physical input, with zero support.
        let x = signal(7);
        let c = cfg(2900, 1.);
        oracle(&x, &h, &c, &run(&x, h.clone(), &c));
    }
    #[test]
    fn bypass_and_explicitly_aligned_unit_ir_are_bit_exact() {
        let x = vec![[0.125, -0., 0., -0.125, 1.5, -1.75]; 5001];
        let bits = |x: &[Frame]| x.iter().map(|r| r.map(f32::to_bits)).collect::<Vec<_>>();
        let c = cfg(29, 0.32);
        let mut h = vec![0.; 101];
        h[29] = 1.;
        assert_eq!(bits(&run(&x, vec![h], &c)), bits(&x));
        let c = cfg(0, 0.);
        assert_eq!(bits(&run(&x, vec![vec![0.5, -0.2]], &c)), bits(&x));
    }
    fn wav(ch: usize, tag: u16, rate: u32, mask: u32, bits: u16, data: &[u8]) -> Vec<u8> {
        let mut body = b"WAVEfmt ".to_vec();
        let ext = ch != 1;
        body.extend((if ext { 40u32 } else { 16 }).to_le_bytes());
        body.extend((if ext { 0xfffeu16 } else { tag }).to_le_bytes());
        body.extend((ch as u16).to_le_bytes());
        body.extend(rate.to_le_bytes());
        let align = ch as u16 * bits / 8;
        body.extend((rate * align as u32).to_le_bytes());
        body.extend(align.to_le_bytes());
        body.extend(bits.to_le_bytes());
        if ext {
            body.extend(22u16.to_le_bytes());
            body.extend(bits.to_le_bytes());
            body.extend(mask.to_le_bytes());
            body.extend((tag as u32).to_le_bytes());
            body.extend([0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
        }
        body.extend(b"data");
        body.extend((data.len() as u32).to_le_bytes());
        body.extend(data);
        if data.len() % 2 != 0 {
            body.push(0);
        }
        let mut b = b"RIFF".to_vec();
        b.extend((body.len() as u32).to_le_bytes());
        b.extend(body);
        b
    }
    #[test]
    fn native_wav_layout_and_pin_are_strict_with_exact_pcm() {
        let b = wav(1, 1, 48000, 0, 24, &[0, 0, 128, 255, 255, 127, 0, 0, 192]);
        let ir = decode(&b, "a".repeat(64)).unwrap();
        assert_eq!(ir.kernels[0], vec![-1., 8388607. / 8388608., -0.5]);
        let data = [1.5f32, -1.25, 0.125, 0., 0.5, -0.25]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        let b = wav(6, 3, 48000, 0x60f, 32, &data);
        let ir = decode(&b, "a".repeat(64)).unwrap();
        assert_eq!(
            ir.kernels.iter().map(|c| c[0]).collect::<Vec<_>>(),
            vec![1.5, -1.25, 0.125, 0., 0.5, -0.25]
        );
        assert!(decode(&wav(6, 3, 48000, 0x3f, 32, &data), String::new()).is_err());
        assert!(decode(&wav(6, 3, 44100, 0x60f, 32, &data), String::new()).is_err());
        assert!(decode(
            &wav(1, 3, 48000, 0, 32, &f32::NAN.to_le_bytes()),
            String::new()
        )
        .is_err());
        assert!(decode(&wav(1, 1, 48000, 0, 16, &[1]), String::new()).is_err());
        assert!(decode(&b[..b.len() - 1], String::new()).is_err());
        assert!(ir.validate_pin(&cfg(1, 1.)).is_err());
        let mut c = cfg(0, 1.);
        c.sha256 = "b".repeat(64);
        assert!(ir.validate_pin(&c).unwrap_err().contains("SHA256"));
        let mut c = cfg(0, 1.);
        c.sha256 = "A".repeat(64);
        assert!(c.validate().is_err());
        let long = vec![0u8; (MAX_IR_FRAMES + 1) * 2];
        assert!(decode(&wav(1, 1, 48000, 0, 16, &long), String::new()).is_err());
    }
    #[test]
    fn convolution_reserves_fft_before_consuming_signal() {
        let mut l = crate::resource_limits::current();
        l.memory_bytes = 32 * 1024;
        let _g = crate::resource_limits::install(l);
        let ir = Impulse {
            kernels: vec![vec![0.25; 3001]],
            sha256: "a".repeat(64),
        };
        let r = convolve(
            &ir,
            &cfg(0, 1.),
            100,
            || panic!("consumed before FFT reserve"),
            || panic!("dry before FFT reserve"),
            |_| panic!("wrote before FFT reserve"),
        );
        assert!(r.unwrap_err().contains("resource"));
    }
}
