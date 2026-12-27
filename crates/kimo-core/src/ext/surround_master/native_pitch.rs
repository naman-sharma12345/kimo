//! Narrow, linked-channel WSOLA film-speed profile. The 15 ms grain hop and
//! raised-cosine windows come from the vendored FilmCraft DSP
//! (kimo_fc_audio::stretch::Wsola, MIT OR Apache-2.0). Alignment is adapted
//! here: normalized multichannel correlation, one common candidate offset,
//! no cancellation-prone mono sum, fixed absolute-origin output lattice.
//! We refuse strong isolated transients/very weak waveform matches rather
//! than promise arbitrary material or phase-vocoder quality.
mod source;
use crate::model::{Clip, TimeMode};
use kimo_fc_audio::stretch::Wsola;
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
const SR: u64 = 48000;
const HOP: usize = 720;
const TOL: usize = 384;
const FRAME: usize = 24;
const MIN_CORRELATION: f64 = 0.55;
fn err(e: std::io::Error) -> String {
    e.to_string()
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Clock {
    pub start: u64,
    pub count: u64,
    in_sample: u64,
    num: u64,
    den: u64,
}
impl Clock {
    pub fn new(c: &Clip) -> Result<Self, String> {
        if !matches!(&c.time_mode, TimeMode::Normal)
            || c.time_remap.is_some()
            || c.speed_curve.is_some()
            || c.analytic_speed_curve.is_some()
            || c.audio.lead != 0.
            || c.audio.tail != 0.
            || c.reverse_picture.is_some()
        {
            return Err("pitch conform supports forward constant exact film speed, no split edit, nonlinear or reverse clock".into());
        }
        let (num, den) = if c.speed == 24. / 25. {
            (24, 25)
        } else if c.speed == 25. / 24. {
            (25, 24)
        } else if c.speed == 1. {
            (1, 1)
        } else {
            return Err(
                "pitch conform supports exact 24/25 or 25/24 film speed, or unity only".into(),
            );
        };
        let exact = |v: f64, label: &str| {
            let n = crate::audio::snap_sample(v * SR as f64);
            if n.is_finite() && n >= 0. && n < 9_007_199_254_740_992. && n.fract() == 0. {
                Ok(n as u64)
            } else {
                Err(format!(
                    "pitch conform {label} must be on the integer 48 kHz sample lattice"
                ))
            }
        };
        let start = exact(c.start, "timeline start")?;
        let count = exact(c.duration, "timeline duration")?;
        let s = exact(c.in_point, "source in-point")?;
        let scaled = s.checked_mul(den).ok_or("pitch source-in overflow")?;
        if count == 0 || scaled % num != 0 {
            return Err(
                "pitch conform needs nonempty duration and exact retimed source-in sample".into(),
            );
        }
        let in_sample = scaled / num;
        start
            .checked_add(count)
            .ok_or("pitch timeline end overflow")?;
        in_sample
            .checked_add(count)
            .ok_or("pitch source end overflow")?;
        Ok(Self {
            start,
            count,
            in_sample,
            num,
            den,
        })
    }
    fn end(self, input: u64) -> Result<u64, String> {
        let end = input
            .checked_mul(self.den)
            .ok_or("pitch output clock overflow")?
            / self.num;
        if self.in_sample + self.count > end {
            return Err("pitch conform clip exceeds actual retimed PCM extent".into());
        }
        Ok(end)
    }
}
/// Direct native files are bounded to a single production shot. Validate the
/// original-normalized signal, even on a cropped request, in one sequential
/// pass. A >1%-FS adjacent impulse capturing >=25% of derivative energy in
/// the local 64-difference window is an explicit refusal, not smeared audio.
fn transient_gate(file: &mut File, n: u64) -> Result<(), String> {
    file.seek(SeekFrom::Start(0)).map_err(err)?;
    let mut f = std::io::BufReader::with_capacity(65536, file);
    let mut previous = None::<[f64; 6]>;
    let mut ring = [[0f64; 6]; 64];
    let mut energy = [0f64; 6];
    for i in 0..n + 32 {
        if i % 4096 == 0 {
            crate::guard::check()
        }
        let mut delta = [0.; 6];
        if i < n {
            let mut b = [0u8; 24];
            f.read_exact(&mut b).map_err(err)?;
            let x = std::array::from_fn(|k| {
                f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap()) as f64
            });
            if x.iter().any(|v| !v.is_finite()) {
                return Err("nonfinite pitch source after native SRC".into());
            }
            if let Some(p) = previous {
                delta = std::array::from_fn(|k| (x[k] - p[k]).powi(2));
            }
            previous = Some(x);
        }
        let slot = i as usize % 64;
        for ch in 0..6 {
            energy[ch] = (energy[ch] - ring[slot][ch]).max(0.) + delta[ch];
        }
        ring[slot] = delta;
        if i >= 32 {
            let center = ring[(slot + 64 - 32) % 64];
            for ch in 0..6 {
                if center[ch] > 0.0001 && center[ch] >= 0.25 * energy[ch] {
                    return Err(format!("isolated hard transient at 48k source sample {} speaker {}; print this material with a reviewed transient-aware tool",i-32,super::NAMES[ch]));
                }
            }
        }
    }
    Ok(())
}

fn read_window(
    file: &mut File,
    pos: u64,
    n: usize,
    buffer: &mut Vec<[f32; 6]>,
    bytes: &mut Vec<u8>,
) -> Result<(), String> {
    let offset = pos
        .checked_mul(FRAME as u64)
        .ok_or("pitch PCM offset overflow")?;
    file.seek(SeekFrom::Start(offset)).map_err(err)?;
    bytes.resize(n * FRAME, 0);
    file.read_exact(bytes).map_err(err)?;
    buffer.clear();
    for b in bytes.chunks_exact(FRAME) {
        let x =
            std::array::from_fn(|k| f32::from_le_bytes(b[k * 4..k * 4 + 4].try_into().unwrap()));
        if x.iter().any(|v| !v.is_finite()) {
            return Err("nonfinite native pitch PCM".into());
        }
        buffer.push(x);
    }
    Ok(())
}
fn score(template: &[[f32; 6]], candidate: &[[f32; 6]], step: usize) -> Option<f64> {
    let (mut ab, mut aa, mut bb) = (0., 0., 0.);
    for (t, c) in template.iter().zip(candidate).step_by(step) {
        for k in 0..6 {
            let x = t[k] as f64;
            let y = c[k] as f64;
            ab += x * y;
            aa += x * x;
            bb += y * y;
        }
    }
    if aa <= 1e-18 || bb <= 1e-18 {
        None
    } else {
        Some(ab / (aa * bb).sqrt())
    }
}
fn rank(a: (u64, f64), b: (u64, f64), nominal: u64) -> bool {
    a.1 > b.1 + 1e-12
        || ((a.1 - b.1).abs() <= 1e-12
            && (a.0.abs_diff(nominal), a.0) < (b.0.abs_diff(nominal), b.0))
}
/// Absolute source-origin, deterministic coarse pass followed by full-rate
/// local search. Never choose a separate grain for one channel. The bounded
/// candidate slice is fully native; no unobserved zero-padding or extension.
fn align(
    template: &[[f32; 6]],
    candidate: &[[f32; 6]],
    lo: u64,
    hi: u64,
    nom: u64,
) -> Result<u64, String> {
    let len = template.len();
    let fallback = nom.clamp(lo, hi);
    if template.iter().flatten().all(|x| x.abs() <= 1e-10) {
        return Ok(fallback);
    }
    let mut best = Vec::<(u64, f64)>::with_capacity(4);
    for p in (lo..=hi).step_by(2).chain(std::iter::once(hi)) {
        let off = (p - lo) as usize;
        if let Some(s) = score(template, &candidate[off..off + len], 4) {
            let v = (p, s);
            let idx = best
                .iter()
                .position(|&b| rank(v, b, nom))
                .unwrap_or(best.len());
            if idx < 4 {
                best.insert(idx, v);
                best.truncate(4);
            }
        }
    }
    let mut full = None::<(u64, f64)>;
    for p in best
        .iter()
        .flat_map(|v| v.0.saturating_sub(2).max(lo)..=v.0.saturating_add(2).min(hi))
        .chain(std::iter::once(fallback))
    {
        let off = (p - lo) as usize;
        if let Some(s) = score(template, &candidate[off..off + len], 1) {
            let v = (p, s);
            if full.is_none_or(|b| rank(v, b, nom)) {
                full = Some(v);
            }
        }
    }
    // A fully quiet (but not necessarily exactly zero) continuation can
    // crossfade into the next nominal grain. Non-silent mismatch is refused.
    match full {
        Some((p, s)) if s >= MIN_CORRELATION => Ok(p),
        _ => Err("pitch conform has no sufficiently correlated shared six-channel overlap".into()),
    }
}
struct Engine {
    file: File,
    n: u64,
    total: u64,
    num: u64,
    den: u64,
    pos: u64,
    prior: u64,
    template: Vec<[f32; 6]>,
    candidate: Vec<[f32; 6]>,
    buf: Vec<u8>,
    output: Vec<[f32; 6]>,
    index: usize,
    w: Wsola,
}
impl Engine {
    fn new(mut file: File, n: u64, clock: Clock) -> Result<Self, String> {
        let total = clock.end(n)?;
        if clock.num != clock.den && n < (HOP * 2 + TOL) as u64 {
            return Err("pitch conform needs a native sample span of at least 38 ms".into());
        }
        crate::audio::reserve_audio(512 * 1024).map_err(|e| e.to_string())?;
        if clock.num != clock.den {
            transient_gate(&mut file, n)?;
        }
        let w = Wsola::new(SR as u32);
        if w.hop() != HOP || w.tolerance() != TOL {
            return Err("FilmCraft WSOLA geometry changed; unsupported pitch profile".into());
        }
        Ok(Self {
            file,
            n,
            total,
            num: clock.num,
            den: clock.den,
            pos: 0,
            prior: 0,
            template: Vec::new(),
            candidate: Vec::new(),
            buf: Vec::new(),
            output: Vec::new(),
            index: 0,
            w,
        })
    }
    fn next_hop(&mut self) -> Result<(), String> {
        crate::guard::check();
        if self.pos >= self.total {
            return Err("pitch output span exhausted".into());
        }
        let count = (self.total - self.pos).min(HOP as u64) as usize;
        if self.num == self.den || self.pos == 0 {
            read_window(
                &mut self.file,
                self.pos,
                count,
                &mut self.output,
                &mut self.buf,
            )?;
        } else {
            let cont = self.prior + HOP as u64;
            if cont + count as u64 > self.n {
                return Err("pitch continuation exceeds source".into());
            }
            read_window(
                &mut self.file,
                cont,
                count,
                &mut self.template,
                &mut self.buf,
            )?;
            let nominal = (self.pos * self.num + self.den / 2) / self.den;
            let next = (self.total - self.pos - count as u64).min(HOP as u64);
            let hi = nominal.saturating_add(TOL as u64).min(
                self.n
                    .checked_sub(count as u64 + next)
                    .ok_or("no native pitch handle")?,
            );
            let lo = nominal
                .saturating_sub(TOL as u64)
                .max(self.prior + HOP as u64 / 4);
            if lo > hi {
                return Err("no bounded forward grain fits remaining native pitch extent".into());
            }
            read_window(
                &mut self.file,
                lo,
                (hi - lo) as usize + count,
                &mut self.candidate,
                &mut self.buf,
            )?;
            let p = align(&self.template, &self.candidate, lo, hi, nominal)?;
            self.output.clear();
            for (i, (a, b)) in self
                .template
                .iter()
                .zip(&self.candidate[(p - lo) as usize..])
                .take(count)
                .enumerate()
            {
                let w = self.w.rise(i) as f64;
                self.output.push(std::array::from_fn(|k| {
                    if a[k] == b[k] {
                        a[k]
                    } else {
                        (a[k] as f64 * (1. - w) + b[k] as f64 * w) as f32
                    }
                }));
            }
            self.prior = p;
        }
        self.pos += count as u64;
        self.index = 0;
        Ok(())
    }
    fn seek_origin(&mut self, first: u64) -> Result<(), String> {
        if first >= self.total {
            return Err("pitch origin seek outside native span".into());
        }
        if self.num == self.den {
            self.pos = first;
            return Ok(());
        }
        while self.pos <= first {
            self.next_hop()?;
        }
        self.index = self.output.len() - (self.pos - first) as usize;
        Ok(())
    }
    fn next(&mut self) -> Result<[f32; 6], String> {
        if self.index == self.output.len() {
            self.next_hop()?;
        }
        let x = self.output[self.index];
        self.index += 1;
        Ok(x)
    }
}
pub(super) struct Reader {
    engine: Engine,
    pub rate: u32,
    _temp: Scratch,
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn scratch(dir: &Path) -> Result<Scratch, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    for _ in 0..32 {
        let p = dir.join(format!(
            "pitch-conform-{}",
            N.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(Scratch(p)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(err(e)),
        }
    }
    Err("could not reserve pitch scratch directory".into())
}
impl Reader {
    pub fn new(
        clock: Clock,
        path: &Path,
        pin: &str,
        bytes: u64,
        dir: &Path,
        local: u64,
        n: u64,
    ) -> Result<Self, String> {
        let tmp = scratch(dir)?;
        let (file, rate, count) = source::prepare(path, pin, bytes, &tmp.0)?;
        if n == 0 || local.checked_add(n).is_none_or(|end| end > clock.count) {
            return Err("pitch crop outside exact clip range".into());
        }
        let mut engine = Engine::new(file, count, clock)?;
        engine.seek_origin(clock.in_sample + local)?;
        Ok(Self {
            engine,
            rate,
            _temp: tmp,
        })
    }
    pub fn next(&mut self) -> Result<[f32; 6], String> {
        self.engine.next()
    }
}

#[derive(Default)]
pub(super) struct Audit {
    clips: Vec<Value>,
    count: usize,
}
impl Audit {
    pub fn record(
        &mut self,
        c: &Clip,
        clock: Clock,
        rate: u32,
        local: u64,
        n: u64,
    ) -> Result<(), String> {
        self.count = self
            .count
            .checked_add(1)
            .ok_or("pitch conform report overflow")?;
        if self.clips.len() < 256 {
            crate::audio::reserve_audio(4096).map_err(|e| e.to_string())?;
            self.clips.push(json!({"clip_id":c.id,"source_rate":rate,"target_rate":48000,"speed_num":clock.num,"speed_den":clock.den,
                "source_origin":"absolute","native_rate_conversion":if rate==96000{"rational_kaiser_128_f64_96_to_48k"}else{"none"},"retimed_source_in_sample":clock.in_sample,"rendered_span":[clock.in_sample+local,clock.in_sample+local+n]}))
        }
        Ok(())
    }
    pub fn finish(self) -> Option<Value> {
        (self.count>0).then(||json!({"method":"shared_six_channel_wsola_film_conform","hop_samples":HOP,"search_samples":TOL,
            "shared_phase":true,"processed_clip_count":self.count,"truncated_count":self.count-self.clips.len(),"reported_clips":self.clips}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn antiphase_does_not_cancel_alignment_guide() {
        // Every mono sum is exactly zero, so a traditional arithmetic mono
        // guide has no way to select the matching candidate.
        let signal = |i: usize| {
            let v = ((i * 73 + 17) % 251) as f32 / 251. - 0.5;
            [v, -v, 0.5 * v, -0.5 * v, 0., 0.]
        };
        let wanted = 143usize;
        let candidate = (0..400 + HOP).map(signal).collect::<Vec<_>>();
        let template = (wanted..wanted + HOP).map(signal).collect::<Vec<_>>();
        assert_eq!(
            align(&template, &candidate, 0, 400, 150).unwrap(),
            wanted as u64
        );
        let reversed = template.iter().map(|a| a.map(|v| -v)).collect::<Vec<_>>();
        assert!(align(&template, &reversed, 0, 0, 0).is_err());
    }
}
