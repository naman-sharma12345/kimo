//! Sample-lattice dailies alignment. Independent recorder gains, DC, and
//! polarity do not define a new clock. Confidence is a measured peak and
//! agreement across distinct time regions, not a manufactured probability.
use crate::audio::SR;
use rustfft::{num_complex::Complex32, FftPlanner};
use std::process::Command;

const MIN_OVERLAP: usize = SR / 2;
const MIN_RMS: f64 = 1e-5;
const MARGIN: f64 = 0.025;
const PEAK_RADIUS: i64 = 24; // ignore the immediate correlation lobe (0.5 ms)
const MAX_WORKSPACE: usize = 384 << 20;

#[derive(Clone, Debug)]
pub(crate) struct Match {
    pub offset: i64, // other sample zero occurs this many samples AFTER reference zero
    pub score: f64,
    pub second: f64,
    pub overlap: usize,
    pub polarity: i32,
    pub anchors: Vec<i64>,
}

#[derive(Clone, Copy, Default)]
struct Moments {
    sum: f64,
    squares: f64,
}
impl Moments {
    fn prefix(v: &[f32]) -> Vec<Self> {
        let mut out = Vec::with_capacity(v.len() + 1);
        let mut q = Self::default();
        out.push(q);
        for &sample in v {
            let x = f64::from(sample);
            q.sum += x;
            q.squares += x * x;
            out.push(q);
        }
        out
    }
    fn interval(p: &[Self], s: usize, n: usize) -> Self {
        Self {
            sum: p[s + n].sum - p[s].sum,
            squares: p[s + n].squares - p[s].squares,
        }
    }
}
fn normalized(ab: f64, a: Moments, b: Moments, n: usize) -> Option<f64> {
    let n = n as f64;
    let aa = a.squares - a.sum * a.sum / n;
    let bb = b.squares - b.sum * b.sum / n;
    if aa / n < MIN_RMS * MIN_RMS || bb / n < MIN_RMS * MIN_RMS {
        return None;
    }
    Some(((ab - a.sum * b.sum / n) / (aa * bb).sqrt()).clamp(-1., 1.))
}

fn overlap(a: usize, b: usize, off: i64) -> (usize, usize, usize) {
    let i = off.max(0) as usize;
    let j = (-off).max(0) as usize;
    (i, j, a.saturating_sub(i).min(b.saturating_sub(j)))
}
fn energy(v: &[f32]) -> f64 {
    v.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>()
}

fn workspace(bytes: usize) -> Result<(), String> {
    let m = crate::guard::MemProfile::host();
    let budget = m.budget.min(crate::guard::limits().mem_bytes);
    if bytes
        > MAX_WORKSPACE
            .min(budget / 3)
            .min(budget.saturating_sub(m.live))
            .min(m.available.unwrap_or(usize::MAX))
    {
        return Err(
            "audio sync correlation exceeds workspace admission; use a shorter window".into(),
        );
    }
    crate::guard::reserve(bytes);
    Ok(())
}

/// Raw correlation, not envelope alignment. Zero-padded linear convolution
/// produces every possible discrete lag; normalize each actual overlap
/// independently so louder recordings or truncated overlaps do not win.
pub(crate) fn correlate(a: &[f32], b: &[f32], lag: i64, min_score: f64) -> Result<Match, String> {
    if a.len().min(b.len()) < MIN_OVERLAP
        || a.len().max(b.len()) > 60 * SR
        || lag < 0
        || lag > 10 * SR as i64
    {
        return Err("audio sync requires 0.5..60 seconds PCM and <=10 seconds lag".into());
    }
    if !a.iter().chain(b).all(|x| x.is_finite()) {
        return Err("nonfinite sync audio".into());
    }
    let size = (a.len() + b.len() - 1).next_power_of_two();
    workspace(
        size.saturating_mul(32)
            .saturating_add((a.len() + b.len()) * 16)
            .saturating_add((lag as usize * 2 + 1) * 8),
    )?;
    let min_overlap = MIN_OVERLAP.max(a.len().min(b.len()) / 2);
    let ap = Moments::prefix(a);
    let bp = Moments::prefix(b);
    let mut p = FftPlanner::<f32>::new();
    let forward = p.plan_fft_forward(size);
    let inverse = p.plan_fft_inverse(size);
    let mut x = vec![Complex32::default(); size];
    let mut y = vec![Complex32::default(); size];
    for (v, &s) in x.iter_mut().zip(a) {
        v.re = s;
    }
    for (v, &s) in y.iter_mut().zip(b.iter().rev()) {
        v.re = s;
    }
    let mut scratch = vec![
        Complex32::default();
        forward
            .get_inplace_scratch_len()
            .max(inverse.get_inplace_scratch_len())
    ];
    crate::guard::check();
    forward.process_with_scratch(&mut x, &mut scratch);
    crate::guard::check();
    forward.process_with_scratch(&mut y, &mut scratch);
    for (x, y) in x.iter_mut().zip(y) {
        *x *= y;
    }
    crate::guard::check();
    inverse.process_with_scratch(&mut x, &mut scratch);
    let mut scores = vec![f64::NAN; 2 * lag as usize + 1];
    let mut best = None::<(i64, f64, usize)>;
    for off in -lag..=lag {
        if off % 4096 == 0 {
            crate::guard::check();
        }
        let (i, j, n) = overlap(a.len(), b.len(), off);
        if n < min_overlap {
            continue;
        }
        let idx = (b.len() as i64 - 1 + off) as usize;
        let ab = x[idx].re as f64 / size as f64;
        if let Some(score) = normalized(
            ab,
            Moments::interval(&ap, i, n),
            Moments::interval(&bp, j, n),
            n,
        ) {
            scores[(off + lag) as usize] = score;
            if best.is_none_or(|(_, s, _)| score.abs() > s.abs()) {
                best = Some((off, score, n));
            }
        }
    }
    let (off, score, n) = best.ok_or("silent/constant audio or insufficient shared span")?;
    if score.abs() < min_score {
        return Err(format!(
            "audio correlation {:.3} below {min_score:.3}; no sync applied",
            score.abs()
        ));
    }
    // Distinct local maxima. A wide peak alone is not a competing alignment;
    // two similarly strong delayed peaks (including polarity-inverted repeats)
    // are ambiguous even when separated by less than a video frame.
    let mut second = 0f64;
    for (k, &s) in scores.iter().enumerate() {
        let candidate = k as i64 - lag;
        if (candidate - off).abs() <= PEAK_RADIUS || !s.is_finite() {
            continue;
        }
        let val = s.abs();
        let prev = k
            .checked_sub(1)
            .and_then(|q| scores.get(q))
            .filter(|q| q.is_finite())
            .map_or(-1., |q| q.abs());
        let next = scores
            .get(k + 1)
            .filter(|q| q.is_finite())
            .map_or(-1., |q| q.abs());
        if val >= prev && val >= next {
            second = second.max(val);
        }
    }
    if score.abs() - second < MARGIN {
        return Err(format!(
            "ambiguous audio sync: competing waveform peaks {:.3} / {second:.3}; no sync applied",
            score.abs()
        ));
    }
    // Free global FFT buffers before the smaller exact verification reads.
    drop(x);
    drop(scratch);
    drop(ap);
    drop(bp);
    drop(scores);
    let anchors = verify_regions(a, b, off, score.signum(), min_score)?;
    Ok(Match {
        offset: off,
        score: score.abs(),
        second,
        overlap: n,
        polarity: if score < 0. { -1 } else { 1 },
        anchors,
    })
}

fn direct(a: &[f32], b: &[f32]) -> Option<f64> {
    let mut am = Moments::default();
    let mut bm = Moments::default();
    let mut ab = 0.;
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (f64::from(x), f64::from(y));
        am.sum += x;
        bm.sum += y;
        am.squares += x * x;
        bm.squares += y * y;
        ab += x * y;
    }
    normalized(ab, am, bm, a.len())
}

fn verify_regions(
    a: &[f32],
    b: &[f32],
    off: i64,
    polarity: f64,
    threshold: f64,
) -> Result<Vec<i64>, String> {
    // Verify in separate regions across the full overlap. A single loud clap
    // is not evidence that 60 seconds of different recorder clocks agree.
    let (i, j, n) = overlap(a.len(), b.len(), off);
    let region = (n / 5).min(SR / 4);
    let search = 48i64;
    let mut chosen = Vec::new();
    for frac in [0.05, 0.50, 0.95] {
        crate::guard::check();
        let begin = ((n - region) as f64 * frac) as usize;
        let aa = &a[i + begin..i + begin + region];
        if energy(aa) / (region as f64) < MIN_RMS * MIN_RMS {
            continue;
        }
        let mut best = (0i64, -1f64);
        for delta in -search..=search {
            let bs = j as i64 + begin as i64 - delta;
            if bs < 0 || bs as usize + region > b.len() {
                continue;
            }
            if let Some(s) = direct(aa, &b[bs as usize..bs as usize + region]) {
                let s = s * polarity;
                if s > best.1 {
                    best = (delta, s);
                }
            }
        }
        if best.1 >= threshold.min(0.8) {
            if best.0.abs() > 2 {
                return Err(format!("audio sync clock mismatch: local peak moved {} samples; no constant offset applied",best.0));
            }
            chosen.push(off + best.0);
        } else if energy(&b[j + begin..j + begin + region]) / (region as f64) >= MIN_RMS * MIN_RMS {
            return Err(format!(
                "audio sync local regions disagree (peak {:.3}); no constant offset applied",
                best.1
            ));
        }
    }
    if chosen.len() < 2 {
        return Err(
            "audio sync needs agreeing waveform evidence in at least two separated time regions"
                .into(),
        );
    }
    Ok(chosen)
}

/// Retrieve the requested duration from the real source-relative sample
/// lattice. Decode the prefix in FFmpeg, not in RAM. No EQ, gain, effects,
/// reverse, synthetic synchronization audio, or editing proxy participates.
pub(crate) fn read_pcm(
    path: &str,
    in_point: f64,
    duration: f64,
    channel: Option<usize>,
) -> Result<(Vec<f32>, usize), String> {
    if !in_point.is_finite()
        || in_point < 0.
        || !duration.is_finite()
        || !(0.5..=60.).contains(&duration)
        || channel.is_some_and(|c| c > 1)
    {
        return Err("invalid sync source interval/channel".into());
    }
    let stamp = crate::proxy::stamp(std::path::Path::new(path))?;
    let header = crate::color::process::capture(
        Command::new("ffprobe").args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=start_time,channels,sample_rate:format=start_time",
            "-of",
            "json",
            path,
        ]),
        1 << 20,
        std::time::Duration::from_secs(30),
    )?;
    let header: serde_json::Value = serde_json::from_slice(&header).map_err(|e| e.to_string())?;
    let audio = header["streams"]
        .as_array()
        .and_then(|a| a.first())
        .ok_or("sync source has no audio stream")?;
    let ts = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.);
    // Existing flat audio export isn't yet a PTS-normalized multistream clock.
    // Do not claim the result remains sample-aligned there when stream zero is
    // actually displaced from the container origin.
    if (ts(&audio["start_time"]) - ts(&header["format"]["start_time"])).abs() > 0.5 / SR as f64 {
        return Err("unsupported sync source: audio PTS origin differs from media origin; conform the asset first".into());
    }
    if audio["channels"].as_u64().is_none_or(|n| n == 0 || n > 2) {
        return Err("sync audio source requires mono/stereo; map a recording channel first".into());
    }
    let first = (in_point * SR as f64).round();
    if first >= i64::MAX as f64 / 4. {
        return Err("source sample in-point overflow".into());
    }
    let first = first as usize;
    let n = (duration * SR as f64).floor() as usize;
    let last = first
        .checked_add(n)
        .ok_or("source sample out-point overflow")?;
    let cap = n * 8;
    workspace(cap.saturating_mul(2))?;
    let af=format!("aresample={SR}:first_pts=0,aformat=sample_fmts=flt:channel_layouts=stereo,atrim=start_sample={first}:end_sample={last}");
    let raw = crate::color::process::decode_capture(
        Command::new("ffmpeg").args([
            "-v",
            "error",
            "-nostdin",
            "-i",
            path,
            "-map",
            "0:a:0",
            "-vn",
            "-af",
            &af,
            "-ac",
            "2",
            "-ar",
            &SR.to_string(),
            "-f",
            "f32le",
            "-",
        ]),
        cap,
        crate::color::process::decode_deadline((duration * 24.).ceil() as usize),
    )?;
    if raw.len() % 8 != 0 || raw.len() / 8 < MIN_OVERLAP {
        return Err("insufficient complete sync source samples".into());
    }
    if crate::proxy::stamp(std::path::Path::new(path))? != stamp {
        return Err("sync source changed during decode".into());
    }
    // Dominant channel (avoid stereo cancellation). Explicit 0=L or 1=R
    // overrides the selection for recorders with multiple microphones.
    let mut power = [0f64; 2];
    let mut prev = [0f32; 2];
    let read = |f: &[u8], c: usize| f32::from_le_bytes(f[c * 4..c * 4 + 4].try_into().unwrap());
    for (i, f) in raw.chunks_exact(8).enumerate() {
        if i % 32768 == 0 {
            crate::guard::check();
        }
        for c in 0..2 {
            let x = read(f, c);
            if !x.is_finite() {
                return Err("nonfinite decoded sync audio".into());
            }
            if i > 0 {
                power[c] += (x - 0.8 * prev[c]).powi(2) as f64;
            }
            prev[c] = x;
        }
    }
    let ch = channel.unwrap_or(usize::from(power[1] > power[0]));
    // Zero-phase five-tap binomial low-pass gives recorders with different
    // native bandwidths a common comparison band without adding group delay.
    // Light pre-emphasis reduces DC/room rumble while retaining lower bands.
    let n = raw.len() / 8;
    let mut out = Vec::with_capacity(n);
    let at = |i: usize| read(&raw[i * 8..i * 8 + 8], ch);
    let mut prev = 0.;
    for i in 0..n {
        if i % 32768 == 0 {
            crate::guard::check();
        }
        let x = (at(i.saturating_sub(2))
            + 4. * at(i.saturating_sub(1))
            + 6. * at(i)
            + 4. * at((i + 1).min(n - 1))
            + at((i + 2).min(n - 1)))
            / 16.;
        out.push(if i == 0 { 0. } else { x - 0.8 * prev });
        prev = x;
    }
    Ok((out, ch))
}

#[derive(Clone, Debug)]
pub(crate) struct RecordedClock {
    pub label: String,
    pub fps: f64,
    pub drop: bool,
}
/// Non-drop fractional source clocks count nominal labels but run at the
/// actual rational media rate; existing explicit integer/drop utility remains
/// authoritative for those label forms.
pub(crate) fn seconds(label: &str, fps: f64, drop: bool) -> Result<f64, String> {
    if !drop && fps.fract() != 0. {
        for nominal in [24., 30., 48., 60., 120.] {
            let rate = nominal * 1000. / 1001.;
            if (rate - fps).abs() < 1e-4 {
                return crate::timecode::seconds(label, nominal, false).map(|v| v * nominal / rate);
            }
        }
    }
    crate::timecode::seconds(label, fps, drop)
}

pub(crate) fn recorded_clock(path: &str) -> Result<RecordedClock, String> {
    let stamp = crate::proxy::stamp(std::path::Path::new(path))?;
    let out=crate::color::process::capture(Command::new("ffprobe").args(["-v","error","-show_entries","stream=codec_type,r_frame_rate,avg_frame_rate,start_time:stream_tags=timecode:format=start_time:format_tags=timecode","-of","json",path]),1<<20,std::time::Duration::from_secs(30))?;
    let info: serde_json::Value = serde_json::from_slice(&out).map_err(|e| e.to_string())?;
    let streams = info["streams"]
        .as_array()
        .ok_or("missing recorded clock streams")?;
    let v = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .ok_or("recorded timecode requires camera video")?;
    let rate = |stream: &serde_json::Value, k: &str| -> Option<f64> {
        let (n, d) = stream[k].as_str()?.split_once('/')?;
        let (n, d) = (n.parse::<f64>().ok()?, d.parse::<f64>().ok()?);
        let r = n / d;
        (r.is_finite() && r >= 1. && r <= 120.).then_some(r)
    };
    let fps = rate(v, "r_frame_rate").ok_or("missing source timecode rate")?;
    if rate(v, "avg_frame_rate").is_none_or(|q| (q - fps).abs() > 1e-4) {
        return Err("recorded timecode needs a supported constant-rate camera stream; supply explicit in-point labels for VFR".into());
    }
    let ts = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.);
    if (ts(&v["start_time"]) - ts(&info["format"]["start_time"])).abs() > 0.5 / fps {
        return Err(
            "timecode origin differs from media origin; supply explicit in-point labels".into(),
        );
    }
    let mut labels = std::collections::BTreeSet::new();
    for s in streams {
        if let Some(tc) = s["tags"]["timecode"].as_str() {
            if s["codec_type"] == "data"
                && rate(s, "avg_frame_rate").is_none_or(|q| (q - fps).abs() > 1e-4)
            {
                return Err(
                    "recorded timecode track rate differs from video; supply explicit labels"
                        .into(),
                );
            }
            labels.insert(tc.to_owned());
        }
    }
    if let Some(tc) = info["format"]["tags"]["timecode"].as_str() {
        labels.insert(tc.to_owned());
    }
    if labels.len() != 1 {
        return Err("one unambiguous embedded SMPTE timecode is required".into());
    }
    let label = labels.pop_first().unwrap();
    let drop = label.contains(';');
    seconds(&label, fps, drop)?;
    if crate::proxy::stamp(std::path::Path::new(path))? != stamp {
        return Err("source changed during timecode probe".into());
    }
    Ok(RecordedClock { label, fps, drop })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn signal(n: usize) -> Vec<f32> {
        let mut x = 123456789u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as f32 / u32::MAX as f32 - 0.5
            })
            .collect()
    }
    #[test]
    fn full_rate_positive_negative_and_polarity() {
        let x = signal(100000);
        let a = &x[..80000];
        let b = x[917..80917]
            .iter()
            .map(|x| -0.5 * x + 0.03)
            .collect::<Vec<_>>();
        let m = correlate(a, &b, 1200, 0.75).unwrap();
        assert_eq!(m.offset, 917);
        assert_eq!(m.polarity, -1);
        let m = correlate(&b, a, 1200, 0.75).unwrap();
        assert_eq!(m.offset, -917);
    }
    #[test]
    fn no_signal_repeated_and_drifting_clocks_fail() {
        let x = signal(100000);
        assert!(correlate(&x[..70000], &vec![0.; 70000], 1200, 0.75).is_err());
        let rep = (0..72000).map(|i| x[i % 998]).collect::<Vec<_>>();
        assert!(correlate(&rep, &rep, 2000, 0.75)
            .unwrap_err()
            .contains("ambiguous"));
        let mut other = x[..80000].to_vec();
        other[40000..].copy_from_slice(&x[40005..80005]);
        assert!(correlate(&x[..80000], &other, 1000, 0.45).is_err());
    }
}
