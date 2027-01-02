//! Measured room/speaker transfer from a reviewed same-clock electrical
//! excitation and physical microphone captures, not blind dereverberation.
//! Finite causal ridge least squares with exact linear-convolution support.
use super::*;
use crate::ext::verified_project_package as publish;
use rustfft::{Fft, FftPlanner, num_complex::Complex};
use serde::{Deserialize, Serialize};

const RATE: u32 = 48000;
const GUARD: usize = 256;
const MAX_IR: usize = 32768;
const MAX_EXCITATION: usize = 65536;
const SCALE: f64 = 8388608.;
const MIN_BIN_RATIO: f64 = 1e-6;
const MIN_BAND_RATIO: f64 = 1e-3;
const BANDS: usize = 32;
const MAX_CONDITION_BOUND: f64 = 1e7;
const MAX_WORK_POINTS: usize = 16 * 1024 * 1024;
const SOLVE_TOL: f64 = 1e-11;
const TRUE_TOL: f64 = 1e-9;
const FLOAT_TOL: f64 = 5e-6;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mic {
    interleave_index: u32,
    recorder_channel_index: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source_path: String,
    expected_sha256: String,
    dest_dir: String,
    reference: Mic,
    responses: Vec<Mic>,
    training_starts: [u64; 2],
    heldout_start_sample: u64,
    excitation_frames: usize,
    ir_frames: usize,
    ridge_relative: f64,
    min_prediction_snr_db: f64,
    max_iterations: usize,
}
#[derive(Clone, Copy)]
struct Extents {
    starts: [u64; 3],
    handle: usize,
    frames: usize,
    fft_len: usize,
    first: u64,
    last: u64,
}
fn validate(q: &Request) -> Result<Extents, String> {
    if !(1..=4).contains(&q.responses.len())
        || !(128..=MAX_IR).contains(&q.ir_frames)
        || !(2048..=MAX_EXCITATION).contains(&q.excitation_frames)
        || q.excitation_frames < q.ir_frames * 2
        || !(1e-8..=1e-2).contains(&q.ridge_relative)
        || !(20.0..=90.0).contains(&q.min_prediction_snr_db)
        || !(16..=128).contains(&q.max_iterations)
        || q.training_starts[0] >= q.training_starts[1]
    {
        return Err("room response requires bounded 1..4 mics, 128..32768 IR frames, independent ordered training starts, 2048..65536 excitation frames >= 2*IR, ridge 1e-8..0.01, prediction 20..90 dB, 16..128 iterations".into());
    }
    let mut columns = BTreeSet::new();
    let mut recorders = BTreeSet::new();
    for m in std::iter::once(&q.reference).chain(&q.responses) {
        if !(1..=8).contains(&m.interleave_index)
            || m.recorder_channel_index == 0
            || !columns.insert(m.interleave_index)
            || !recorders.insert(m.recorder_channel_index)
        {
            return Err(
                "room response requires distinct explicit physical and recorder channel identities"
                    .into(),
            );
        }
    }
    let handle = q.ir_frames - 1;
    let frames = GUARD + q.excitation_frames + handle + GUARD;
    // Zero-pad beyond even the mathematical complete convolution extent;
    // the trailing reference guard is physically zero, not synthetic fill.
    let fft_len = (frames + handle).next_power_of_two();
    if fft_len
        .checked_mul(q.max_iterations)
        .and_then(|v| v.checked_mul(q.responses.len()))
        .is_none_or(|v| v > MAX_WORK_POINTS)
    {
        return Err("room response bounded iterative FFT work budget exceeded".into());
    }
    let starts = [
        q.training_starts[0],
        q.training_starts[1],
        q.heldout_start_sample,
    ];
    let mut intervals = vec![];
    for start in starts {
        let left = start
            .checked_sub(handle as u64)
            .ok_or("room response requires actual preceding causal source handle")?;
        let right = start
            .checked_add(frames as u64)
            .filter(|&e| e <= wire::day(RATE))
            .ok_or("room response capture extent overflow")?;
        intervals.push((left, right));
    }
    intervals.sort_unstable();
    if intervals.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err(
            "room response training and heldout complete causal capture supports must be disjoint"
                .into(),
        );
    }
    let (first, last) = (intervals[0].0, intervals[2].1);
    let sample_words = (frames + handle) * 3 * (1 + q.responses.len());
    if last - first > MAX_EXTRACT_SECONDS * RATE as u64
        || sample_words as u64 > crate::guard::effective_limits().max_samples
    {
        return Err("room response capture span/sample budget exceeded".into());
    }
    Ok(Extents {
        starts,
        handle,
        frames,
        fft_len,
        first,
        last,
    })
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn norm(a: &[f64]) -> f64 {
    dot(a, a).sqrt()
}
fn rms(a: &[f64]) -> f64 {
    norm(a) / (a.len() as f64).sqrt()
}
fn pcm24(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], if b[2] & 128 != 0 { 255 } else { 0 }])
}

struct Capture {
    start: u64,
    reference: Vec<f64>,
    responses: Vec<Vec<f64>>,
    support_sha256: String,
    excitation_sha256: String,
    excitation_rms: f64,
}
fn read_captures(
    snapshot: &Path,
    r: &wire::Recording,
    q: &Request,
    e: Extents,
) -> Result<Vec<Capture>, String> {
    let (mut f, st) = guarded_input(snapshot)?;
    if st.0 != r.bytes {
        return Err("room response private source snapshot size changed".into());
    }
    let align = r.format.align() as usize;
    let count = (e.frames + e.handle) * 3 * (1 + q.responses.len());
    crate::audio::reserve_audio(count * 8 + FRAME_BLOCK * align).map_err(|e| e.to_string())?;
    let roles: Vec<_> = std::iter::once(&q.reference).chain(&q.responses).collect();
    // One continuous selected-span read, independently compared against
    // wire::scan's actual interleaved PCM hash, including gaps; only admitted
    // windows are stored. The private snapshot is always the consumed input.
    f.seek(SeekFrom::Start(
        r.data_offset
            .checked_add(e.first * align as u64)
            .ok_or("room response PCM offset overflow")?,
    ))
    .map_err(io)?;
    let mut captures: Vec<_> = e
        .starts
        .iter()
        .map(|&start| Capture {
            start,
            reference: Vec::with_capacity(e.frames),
            responses: (0..q.responses.len())
                .map(|_| Vec::with_capacity(e.frames))
                .collect(),
            support_sha256: String::new(),
            excitation_sha256: String::new(),
            excitation_rms: 0.,
        })
        .collect();
    let mut support: Vec<_> = (0..3).map(|_| Sha256::new()).collect();
    let mut excitation: Vec<_> = (0..3).map(|_| Sha256::new()).collect();
    let mut selected = Sha256::new();
    let mut block = vec![0u8; FRAME_BLOCK * align];
    let mut pos = e.first;
    while pos < e.last {
        crate::guard::check();
        let n = (e.last - pos).min(FRAME_BLOCK as u64) as usize;
        let b = &mut block[..n * align];
        f.read_exact(b).map_err(io)?;
        selected.update(b);
        for (i, frame) in b.chunks_exact(align).enumerate() {
            let index = pos + i as u64;
            for j in 0..3 {
                let s = e.starts[j];
                if index < s - e.handle as u64 || index >= s + e.frames as u64 {
                    continue;
                }
                support[j].update(frame);
                let mut values = [0i32; 5];
                for (m, &role) in roles.iter().enumerate() {
                    let ii = (role.interleave_index as usize - 1) * 3;
                    let word = pcm24(&frame[ii..ii + 3]);
                    if word <= -8388608 || word >= 8388607 {
                        return Err("room response selected excitation or microphone reached PCM24 clip rail".into());
                    }
                    values[m] = word;
                }
                if index < s {
                    if values[0] != 0 {
                        return Err("room response actual reference causal pre-handle must be exactly silent".into());
                    }
                    continue;
                }
                let local = (index - s) as usize;
                let active = (GUARD..GUARD + q.excitation_frames).contains(&local);
                if !active && values[0] != 0 {
                    return Err("room response excitation must have actual exact zero guard and complete decay".into());
                }
                if active {
                    excitation[j].update(&values[0].to_le_bytes()[..3]);
                }
                let c = &mut captures[j];
                c.reference.push(values[0] as f64 / SCALE);
                for (row, &v) in c
                    .responses
                    .iter_mut()
                    .zip(&values[1..1 + q.responses.len()])
                {
                    row.push(v as f64 / SCALE);
                }
            }
        }
        pos += n as u64;
    }
    if !unchanged(&f, snapshot, st)?
        || r.selected_hash.as_deref() != Some(selected.finish_hex().as_str())
    {
        return Err(
            "room response actual consumed interleaved PCM differs from reviewed snapshot".into(),
        );
    }
    for ((c, sha), xhash) in captures.iter_mut().zip(support).zip(excitation) {
        if c.reference.len() != e.frames || c.responses.iter().any(|x| x.len() != e.frames) {
            return Err("room response actual capture extent differs".into());
        }
        c.support_sha256 = sha.finish_hex();
        c.excitation_sha256 = xhash.finish_hex();
        c.excitation_rms = rms(&c.reference[GUARD..GUARD + q.excitation_frames]);
        if c.excitation_rms < 1e-4 {
            return Err("room response insufficient actual excitation signal".into());
        }
        let limit = 10f64.powf(-q.min_prediction_snr_db / 20.);
        for y in &c.responses {
            let signal = rms(&y[GUARD..e.frames - GUARD]);
            if signal < 1e-6 {
                return Err("room response insufficient measured microphone signal".into());
            }
            // A real guard after the requested FIR extent must be quiet;
            // no circular/trimmed decay or unknown prior signal may be fitted.
            if rms(&y[..GUARD]) > signal * limit || rms(&y[e.frames - GUARD..]) > signal * limit {
                return Err("room response actual pre/decay guards exceed reviewed residual floor; extend IR or make a clean capture".into());
            }
        }
    }
    for i in 0..3 {
        for j in i + 1..3 {
            let (a, b) = (&captures[i].reference, &captures[j].reference);
            if captures[i].excitation_sha256 == captures[j].excitation_sha256
                || (dot(a, b) / (norm(a) * norm(b))).abs() >= 0.995
            {
                return Err("room response requires distinct independently captured excitation waveforms, not duplicated/scaled training stimulus".into());
            }
        }
    }
    Ok(captures)
}

struct Transform {
    n: usize,
    forward: Arc<dyn Fft<f64>>,
    inverse: Arc<dyn Fft<f64>>,
    scratch: Vec<Complex<f64>>,
    work: Vec<Complex<f64>>,
}
impl Transform {
    fn new(n: usize) -> Result<Self, String> {
        // Three immutable source spectra, normal power, RHS, work and plan
        // scratch plus conservative solver/FFT plan allocation headroom.
        crate::audio::reserve_audio(n * 192).map_err(|e| e.to_string())?;
        let mut p = FftPlanner::new();
        let forward = p.plan_fft_forward(n);
        let inverse = p.plan_fft_inverse(n);
        let scratch = vec![
            Complex::new(0., 0.);
            forward
                .get_inplace_scratch_len()
                .max(inverse.get_inplace_scratch_len())
        ];
        Ok(Self {
            n,
            forward,
            inverse,
            scratch,
            work: vec![Complex::new(0., 0.); n],
        })
    }
    fn fft(&mut self, x: &[f64]) {
        crate::guard::check();
        self.work.fill(Complex::new(0., 0.));
        for (z, &v) in self.work.iter_mut().zip(x) {
            z.re = v;
        }
        self.forward
            .process_with_scratch(&mut self.work, &mut self.scratch);
    }
    fn ifft(&mut self) {
        crate::guard::check();
        self.inverse
            .process_with_scratch(&mut self.work, &mut self.scratch);
    }
    fn real(&self, x: &mut [f64]) {
        let n = self.n as f64;
        for (v, z) in x.iter_mut().zip(&self.work) {
            *v = z.re / n;
        }
    }
    fn weighted(&mut self, x: &[f64], p: &[f64], inverse: bool, y: &mut [f64]) {
        self.fft(x);
        for (z, &d) in self.work.iter_mut().zip(p) {
            if inverse {
                *z /= d;
            } else {
                *z *= d;
            }
        }
        self.ifft();
        self.real(y);
    }
    fn convolve(&mut self, h: &[f64], s: &[Complex<f64>], pred: &mut [f64]) {
        self.fft(h);
        for (z, x) in self.work.iter_mut().zip(s) {
            *z *= *x;
        }
        self.ifft();
        self.real(pred);
    }
}
#[derive(Serialize)]
struct Conditioning {
    excitation_energy: f64,
    min_bin_over_mean: f64,
    max_bin_over_mean: f64,
    regularization_lambda: f64,
    normal_condition_upper_bound: f64,
    per_capture_min_band_over_mean: [f64; 3],
}
struct Normal {
    spectra: Vec<Vec<Complex<f64>>>,
    power: Vec<f64>,
    conditioning: Conditioning,
}
impl Normal {
    fn new(t: &mut Transform, captures: &[Capture], q: &Request) -> Result<Self, String> {
        let spectra = captures
            .iter()
            .map(|c| {
                t.fft(&c.reference);
                t.work.clone()
            })
            .collect::<Vec<_>>();
        // The independent heldout waveform must also exercise every broad
        // frequency band. A narrowband check cannot certify a broadband
        // response. Individual spectral notches are permitted but the two
        // training spectra jointly must resolve every FFT bin.
        let mut per_capture_min_band_over_mean = [0.; 3];
        for (j, spectrum) in spectra.iter().enumerate() {
            let energy = dot(&captures[j].reference, &captures[j].reference);
            let mut minimum = f64::INFINITY;
            for k in 0..BANDS {
                let lo = k * (t.n / 2 + 1) / BANDS;
                let hi = (k + 1) * (t.n / 2 + 1) / BANDS;
                let mean =
                    spectrum[lo..hi].iter().map(|v| v.norm_sqr()).sum::<f64>() / (hi - lo) as f64;
                minimum = minimum.min(mean / energy);
            }
            if !minimum.is_finite() || minimum < MIN_BAND_RATIO {
                return Err("room response training/heldout excitation does not cover all broadband frequency bands".into());
            }
            per_capture_min_band_over_mean[j] = minimum;
        }
        // Only the two explicit training captures enter the estimator.
        let mut power = vec![0.; t.n];
        for s in &spectra[..2] {
            for (d, z) in power.iter_mut().zip(s) {
                *d += z.norm_sqr();
            }
        }
        let energy = captures[..2]
            .iter()
            .map(|c| dot(&c.reference, &c.reference))
            .sum::<f64>();
        let min = power.iter().copied().fold(f64::INFINITY, f64::min);
        let max = power.iter().copied().fold(0., f64::max);
        let lambda = q.ridge_relative * energy;
        let condition = (max + lambda) / (min + lambda);
        if !condition.is_finite()
            || !energy.is_finite()
            || energy <= 0.
            || min / energy < MIN_BIN_RATIO
            || condition > MAX_CONDITION_BOUND
        {
            return Err("room response excitation is spectrally unobservable or normal system ill-conditioned".into());
        }
        for v in &mut power {
            *v += lambda;
        }
        Ok(Self {
            spectra,
            power,
            conditioning: Conditioning {
                excitation_energy: energy,
                min_bin_over_mean: min / energy,
                max_bin_over_mean: max / energy,
                regularization_lambda: lambda,
                normal_condition_upper_bound: condition,
                per_capture_min_band_over_mean,
            },
        })
    }
    fn rhs(&self, t: &mut Transform, captures: &[Capture], mic: usize, l: usize) -> Vec<f64> {
        // A^T y is the exact finite linear correlation for causal lags
        // 0..L-1. No heldout waveform is used, not even for normalization.
        let mut b = vec![Complex::new(0., 0.); t.n];
        for (j, c) in captures[..2].iter().enumerate() {
            t.fft(&c.responses[mic]);
            for ((a, &x), &y) in b.iter_mut().zip(&self.spectra[j]).zip(&t.work) {
                *a += x.conj() * y;
            }
        }
        t.work.copy_from_slice(&b);
        t.ifft();
        let mut r = vec![0.; l];
        t.real(&mut r);
        r
    }
}
fn residual(t: &mut Transform, power: &[f64], b: &[f64], h: &[f64], r: &mut [f64]) -> f64 {
    t.weighted(h, power, false, r);
    for (v, &a) in r.iter_mut().zip(b) {
        *v = a - *v;
    }
    norm(r) / norm(b)
}
fn solve(
    t: &mut Transform,
    power: &[f64],
    b: &[f64],
    max_iters: usize,
) -> Result<(Vec<f64>, usize, f64), String> {
    let n = b.len();
    let bnorm = norm(b);
    if !bnorm.is_finite() || bnorm < 1e-10 {
        return Err("room response insufficient observable microphone correlation".into());
    }
    let (mut h, mut z, mut p, mut ap) = (vec![0.; n], vec![0.; n], vec![0.; n], vec![0.; n]);
    let mut r = b.to_vec();
    t.weighted(&r, power, true, &mut z);
    p.copy_from_slice(&z);
    let mut rz = dot(&r, &z);
    // Projected inverse circular spectrum is a positive-definite
    // preconditioner only; the actual operator is the finite causal normal
    // matrix P C^T C P^T (no circular wrap, no free unconstrained taps).
    for i in 0..max_iters {
        crate::guard::check();
        t.weighted(&p, power, false, &mut ap);
        let pap = dot(&p, &ap);
        if !rz.is_finite() || rz <= 0. || !pap.is_finite() || pap <= 0. {
            return Err("room response finite ridge solver nonpositive/nonfinite curvature".into());
        }
        let a = rz / pap;
        for j in 0..n {
            h[j] += a * p[j];
            r[j] -= a * ap[j];
        }
        if norm(&r) / bnorm <= SOLVE_TOL {
            let actual = residual(t, power, b, &h, &mut ap);
            if actual.is_finite() && actual <= TRUE_TOL && h.iter().all(|v| v.is_finite()) {
                return Ok((h, i + 1, actual));
            }
            return Err("room response recomputed true finite normal residual failed".into());
        }
        t.weighted(&r, power, true, &mut z);
        let next = dot(&r, &z);
        if !next.is_finite() || next <= 0. {
            return Err("room response finite ridge solver lost positive preconditioner".into());
        }
        let beta = next / rz;
        for j in 0..n {
            p[j] = z[j] + beta * p[j];
        }
        rz = next;
    }
    let actual = residual(t, power, b, &h, &mut ap);
    Err(format!(
        "room response finite ridge solver did not converge within reviewed iteration budget (relative residual {actual:.6e})"
    ))
}
#[derive(Serialize)]
struct Prediction {
    start_sample: u64,
    sample_frames: usize,
    measured_rms: f64,
    predicted_rms: f64,
    residual_rms: f64,
    snr_db: f64,
    max_abs_residual: f64,
    correlation: f64,
}
fn predict(
    t: &mut Transform,
    normal: &Normal,
    captures: &[Capture],
    mic: usize,
    h: &[f64],
    q: &Request,
) -> Result<Vec<Prediction>, String> {
    let mut result = vec![];
    for (j, c) in captures.iter().enumerate() {
        let actual = &c.responses[mic];
        let mut predicted = vec![0.; actual.len()];
        t.convolve(h, &normal.spectra[j], &mut predicted);
        let ae = dot(actual, actual);
        let pe = dot(&predicted, &predicted);
        let mut error = 0.;
        let mut mx = 0f64;
        for (&v, &p) in actual.iter().zip(&predicted) {
            let d = v - p;
            error += d * d;
            mx = mx.max(d.abs());
        }
        let snr = 10. * (ae / error.max(ae * 1e-30)).log10();
        let raw_rho = dot(actual, &predicted) / (ae * pe).sqrt();
        // Full-capture sums can round a unity correlation a few ULPs
        // beyond its mathematical range. Refuse any material departure;
        // clamp only diagnostic roundoff, never a sample or SNR.
        if !raw_rho.is_finite() || raw_rho.abs() > 1. + 1e-10 {
            return Err(
                "room response actual whole-waveform correlation is outside numerical bounds"
                    .into(),
            );
        }
        let rho = raw_rho.clamp(-1., 1.);
        if !snr.is_finite() || snr < q.min_prediction_snr_db || rho <= 0. {
            return Err(format!(
                "room response actual rounded IR {} whole-waveform prediction failed: {snr:.6} dB",
                if j < 2 { "training" } else { "heldout" }
            ));
        }
        result.push(Prediction {
            start_sample: c.start,
            sample_frames: actual.len(),
            measured_rms: rms(actual),
            predicted_rms: rms(&predicted),
            residual_rms: (error / actual.len() as f64).sqrt(),
            snr_db: snr,
            max_abs_residual: mx,
            correlation: rho,
        });
    }
    Ok(result)
}
fn ir_wave(h: &[f64]) -> Result<Vec<u8>, String> {
    // A room response is relative to excitation sample zero, not a BWF
    // recording/time-of-day clock. Canonical native convolution asset only.
    let mut fmt = vec![];
    fmt.extend_from_slice(&3u16.to_le_bytes());
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&RATE.to_le_bytes());
    fmt.extend_from_slice(&(RATE * 4).to_le_bytes());
    fmt.extend_from_slice(&4u16.to_le_bytes());
    fmt.extend_from_slice(&32u16.to_le_bytes());
    fmt.extend_from_slice(&0u16.to_le_bytes());
    let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
    chunk(&mut out, b"fmt ", &fmt)?;
    chunk(&mut out, b"fact", &(h.len() as u32).to_le_bytes())?;
    let mut data = Vec::with_capacity(h.len() * 4);
    for &x in h {
        let v = x as f32;
        if !v.is_finite() {
            return Err("room response nonfinite FLOAT32 coefficient".into());
        }
        data.extend(v.to_le_bytes());
    }
    chunk(&mut out, b"data", &data)?;
    let length = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&length.to_le_bytes());
    Ok(out)
}
fn output(
    root: &Path,
    t: &mut Transform,
    normal: &Normal,
    captures: &[Capture],
    q: &Request,
    mic: usize,
    declared: &Value,
) -> Result<Value, String> {
    let b = normal.rhs(t, captures, mic, q.ir_frames);
    let (h, iters, solver_residual) = solve(t, &normal.power, &b, q.max_iterations)?;
    let id = &q.responses[mic];
    let file = format!("room-mic-{:02}.wav", id.interleave_index);
    let path = root.join(&file);
    let raw = ir_wave(&h)?;
    let file_sha = write_exact(&path, &raw)?;
    let actual = read_metadata(&path, raw.len())?;
    if actual != raw {
        return Err("room response actual reopened IR header/payload differs".into());
    }
    let data = &actual[actual.len() - q.ir_frames * 4..];
    let actual_h: Vec<f64> = data
        .chunks_exact(4)
        .map(|v| f32::from_le_bytes(v.try_into().unwrap()) as f64)
        .collect();
    if actual_h
        .iter()
        .zip(&h)
        .any(|(&x, &y)| (x as f32).to_bits() != (y as f32).to_bits())
    {
        return Err("room response actual reopened coefficient words differ".into());
    }
    let rounded_residual = residual(t, &normal.power, &b, &actual_h, &mut vec![0.; q.ir_frames]);
    if !rounded_residual.is_finite() || rounded_residual > FLOAT_TOL {
        return Err("room response actual rounded FLOAT32 finite normal residual failed".into());
    }
    // All sample predictions, including heldout, use the actual reopened
    // FLOAT32 coefficients, not unrounded fitted or idealized IR values.
    let predictions = predict(t, normal, captures, mic, &actual_h, q)?;
    let peak = actual_h.iter().copied().map(f64::abs).fold(0., f64::max);
    let mut row = json!({"file":file,"file_bytes":actual.len(),"file_sha256":file_sha,"data_sha256":sha256_hex(data),
      "data_bytes":data.len(),"sample_rate":RATE,"sample_frames":q.ir_frames,"encoding":"float32","channels":1,"container":"RIFF",
      "anchor_sample":0,"wet":1.,"wet_gain_db":0.,"source_mic":id,"source_declared_track":declared});
    row.as_object_mut().unwrap().extend(json!({"iterations":iters,"relative_true_normal_residual":solver_residual,
      "actual_float32_relative_normal_residual":rounded_residual,"actual_peak_coefficient":peak,"actual_ir_l2":norm(&actual_h),
      "train_predictions":&predictions[..2],"heldout_prediction":&predictions[2],"actual_words_verified":true}).as_object().unwrap().clone());
    Ok(row)
}
fn run(_s: &mut Session, a: &Value) -> Result<Value, String> {
    let q: Request = serde_json::from_value(a.clone())
        .map_err(|e| format!("invalid reviewed room response request: {e}"))?;
    let e = validate(&q)?;
    let want = q.expected_sha256.as_str();
    if want.len() != 64
        || !want
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("room response requires full reviewed source SHA256".into());
    }
    let source = Path::new(&q.source_path);
    if !source.is_absolute() {
        return Err("room response source_path must be absolute local reviewed BWF".into());
    }
    stamp(&fs::symlink_metadata(source).map_err(io)?)?;
    let name = source
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|v| !v.is_empty() && v.len() <= 1024 && !v.chars().any(char::is_control))
        .ok_or("invalid room response source basename")?;
    let canonical = fs::canonicalize(source).map_err(io)?;
    let dest = publish::destination(&q.dest_dir)?;
    if canonical.starts_with(&dest) {
        return Err("room response destination overlaps source".into());
    }
    let mut stage = Stage::new(
        dest.parent()
            .ok_or("room response destination parent missing")?,
    )?;
    let snap = stage.0.join("reviewed-source.wav");
    let bytes = copy_hash(source, Some(&snap), want, None)?;
    let r = wire::scan(
        &snap,
        Some(wire::Crop {
            start: e.first,
            count: e.last - e.first,
        }),
    )
    .map_err(|e| format!("room response actual source support/decay invalid: {e}"))?;
    confirm(&r, Some(want))?;
    if r.bytes != bytes || r.format.rate != RATE || !r.blocked.is_empty() {
        return Err("room response requires supported actual native PCM24/48 kHz BWF without opaque metadata".into());
    }
    let meta = read_meta(&r)?
        .ok_or("room response requires actual complete iXML physical/recorder identities")?;
    if !meta.blocked.is_empty() {
        return Err("room response refuses unsupported or contradictory source iXML".into());
    }
    if r.bext
        .reference
        .checked_add(e.last)
        .is_none_or(|v| v > wire::day(RATE))
    {
        return Err("room response capture extent crosses native BWF day".into());
    }
    let tracks = meta.report["tracks"]
        .as_array()
        .ok_or("room response source lacks declared tracks")?;
    let mut declared = vec![];
    for m in std::iter::once(&q.reference).chain(&q.responses) {
        let v = tracks
            .iter()
            .find(|x| x["interleave_index"] == m.interleave_index)
            .ok_or("room response physical iXML column absent")?;
        if m.interleave_index > r.format.channels as u32
            || v["channel_index"] != m.recorder_channel_index
        {
            return Err("room response recorder identity differs from actual physical iXML".into());
        }
        declared.push(v);
    }
    let captures = read_captures(&snap, &r, &q, e)?;
    let mut transform = Transform::new(e.fft_len)?;
    let normal = Normal::new(&mut transform, &captures, &q)?;
    let mut outputs = vec![];
    for (i, d) in declared[1..].iter().enumerate() {
        outputs.push(output(
            &stage.0,
            &mut transform,
            &normal,
            &captures,
            &q,
            i,
            d,
        )?);
    }
    let rows:Vec<_>=captures.iter().enumerate().map(|(i,c)|json!({"role":if i<2{"training"}else{"heldout"},
      "capture_start_sample":c.start,"capture_bwf_time_reference":r.bext.reference+c.start,"capture_frames":e.frames,
      "causal_handle_start_sample":c.start-e.handle as u64,"causal_handle_frames":e.handle,"excitation_start_sample":c.start+GUARD as u64,
      "excitation_frames":q.excitation_frames,"quiet_guard_frames":GUARD,"actual_support_sha256":c.support_sha256,"actual_reference_excitation_pcm24_sha256":c.excitation_sha256,
      "reference_excitation_rms":c.excitation_rms})).collect();
    let mut manifest = json!({"schema":"kimo.native-measured-room-response.1","source_filename":name,"source":report(&r,Some(&meta)),
       "source_support_start_sample":e.first,"source_support_sample_frames":e.last-e.first,"source_support_interleaved_pcm24_sha256":r.selected_hash,
       "reference":q.reference,"source_declared_reference":declared[0],"responses":q.responses,"captures":rows,"outputs":outputs});
    manifest.as_object_mut().unwrap().extend(json!({"sample_rate":RATE,"ir_frames":q.ir_frames,"fft_points":e.fft_len,"conditioning":normal.conditioning,
      "max_iterations":q.max_iterations,"ridge_relative":q.ridge_relative,"min_prediction_snr_db":q.min_prediction_snr_db,
      "algorithm":"finite causal linear convolution ridge normal equations, deterministic projected-spectrum preconditioned conjugate gradient; actual FLOAT32 whole-capture residual checked",
      "anchor_sample":0,"ir_clock":"causal response coefficient lag relative to actual excitation; not record time-of-day",
      "gain_normalization_applied":false,"delay_trimmed":false,"heldout_used_for_fit":false,"actual_words_verified":true,"source_unchanged":true,"project_changed":false}).as_object().unwrap().clone());
    let raw = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let sh = write_exact(&stage.0.join("manifest.json"), &raw)?;
    for o in &outputs {
        copy_hash(
            &stage.0.join(o["file"].as_str().unwrap()),
            None,
            o["file_sha256"].as_str().unwrap(),
            o["file_bytes"].as_u64(),
        )?;
    }
    copy_hash(
        &stage.0.join("manifest.json"),
        None,
        &sh,
        Some(raw.len() as u64),
    )?;
    copy_hash(&snap, None, want, Some(bytes))?;
    fs::remove_file(&snap).map_err(io)?;
    copy_hash(source, None, want, Some(bytes))
        .map_err(|e| format!("reviewed room response source changed: {e}"))?;
    if fs::canonicalize(source).map_err(io)? != canonical {
        return Err("reviewed room response source path identity changed".into());
    }
    publish::sync_dir(&stage.0)?;
    crate::guard::check();
    publish::publish(&stage.0, &dest)?;
    stage.1 = true;
    Ok(crate::buildinfo::stamp(
        json!({"directory":dest,"manifest":dest.join("manifest.json"),"manifest_sha256":sh,"source_sha256":want,
       "sample_rate":RATE,"ir_frames":q.ir_frames,"outputs":outputs,"actual_words_verified":true,"source_unchanged":true,"project_changed":false}),
    ))
}
pub(super) fn command() -> Command {
    let mic = json!({"type":"object","additionalProperties":false,"required":["interleave_index","recorder_channel_index"],"properties":{
        "interleave_index":{"type":"integer","minimum":1,"maximum":8},"recorder_channel_index":{"type":"integer","minimum":1}}});
    let mut schema = obj(
        vec![
            (
                "source_path",
                s("absolute reviewed native PCM24/48 kHz poly BWF recording"),
            ),
            (
                "expected_sha256",
                json!({"type":"string","pattern":"^[a-f0-9]{64}$"}),
            ),
            (
                "dest_dir",
                s("new absolute measured room impulse-response package"),
            ),
            ("reference", mic.clone()),
            (
                "responses",
                json!({"type":"array","minItems":1,"maxItems":4,"items":mic}),
            ),
            (
                "training_starts",
                json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","minimum":0}}),
            ),
            (
                "heldout_start_sample",
                json!({"type":"integer","minimum":0}),
            ),
            (
                "excitation_frames",
                json!({"type":"integer","minimum":2048,"maximum":MAX_EXCITATION}),
            ),
            (
                "ir_frames",
                json!({"type":"integer","minimum":128,"maximum":MAX_IR}),
            ),
            (
                "ridge_relative",
                json!({"type":"number","minimum":1e-8,"maximum":0.01}),
            ),
            (
                "min_prediction_snr_db",
                json!({"type":"number","minimum":20,"maximum":90}),
            ),
            (
                "max_iterations",
                json!({"type":"integer","minimum":16,"maximum":128}),
            ),
        ],
        &[
            "source_path",
            "expected_sha256",
            "dest_dir",
            "reference",
            "responses",
            "training_starts",
            "heldout_start_sample",
            "excitation_frames",
            "ir_frames",
            "ridge_relative",
            "min_prediction_snr_db",
            "max_iterations",
        ],
    );
    schema["additionalProperties"] = json!(false);
    Command {
        name: "measure_verified_native_room_response",
        mutates: false,
        run,
        schema,
        description: "Measure a causal 48 kHz room/speaker impulse response from a reviewed same-clock PCM24 BWF reference and up to four identified microphones. Two distinct training and one unused independent heldout excitation captures, real quiet causal handles/full decay, broad spectral conditioning, bounded linear convolution ridge least squares and actual rounded FLOAT32 whole-capture prediction. Creates verified canonical mono native convolution IR WAVE assets with unchanged gain/onset, exact source and capture provenance and create-only transactional safety. No blind speech matching, synthetic source inference or universal acoustic recovery.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finite_fft_ridge_normal_and_solution_are_not_circular() {
        let x = [0., 0.25, -0.1, 0.4, 0., 0., 0., 0.];
        let h = [0.1, 0.3, -0.2];
        let mut t = Transform::new(16).unwrap();
        t.fft(&x);
        let p = t
            .work
            .iter()
            .map(|z| z.norm_sqr() + 0.01)
            .collect::<Vec<_>>();
        let mut actual = [0.; 3];
        t.weighted(&h, &p, false, &mut actual);
        let y = (0..x.len() + h.len() - 1)
            .map(|i| {
                (0..h.len())
                    .filter_map(|k| i.checked_sub(k).and_then(|j| x.get(j)).map(|v| v * h[k]))
                    .sum::<f64>()
            })
            .collect::<Vec<_>>();
        let mut direct = [0.; 3];
        for k in 0..h.len() {
            direct[k] = 0.01 * h[k] + x.iter().zip(&y[k..]).map(|(a, b)| a * b).sum::<f64>();
        }
        for (&a, &b) in actual.iter().zip(&direct) {
            assert!((a - b).abs() < 1e-12, "{a} vs {b}");
        }
        let (sol, _, r) = solve(&mut t, &p, &direct, 32).unwrap();
        assert!(r < 1e-10);
        for (&a, &b) in sol.iter().zip(&h) {
            assert!((a - b).abs() < 1e-10, "{a} vs {b}");
        }
    }
}
