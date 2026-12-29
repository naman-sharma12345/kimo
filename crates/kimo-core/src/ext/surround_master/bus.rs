//! Disk-backed intermediate. RAM for the summing/quantizing loop is constant;
//! stereo render stems may still require the existing mixer's memory budget.
use super::dynamics::Dynamics;
use super::noise_restore::Restorer;
use crate::audio::delivery_meter::{gain_candidates, Contract, CropPeakBound, Measurements, Meter, Mode, PeakSafe, Report};
use crate::audio::surround_graph::{
    Compressor, Convolution, Gain, Insert, Multiband, NoiseRestore, SpectralRepair, Stage, WaveformRepair,
};
use crate::deps::Sha256;
use std::collections::{BTreeMap, VecDeque};
use std::{
    fs::{File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
const BLOCK: usize = 4096;
fn reserve(bytes: usize) -> Result<(), String> {
    crate::audio::reserve_audio(bytes).map_err(|e| e.to_string())
}
pub(super) const IDENTITY: [[f32; 6]; 6] = [
    [1., 0., 0., 0., 0., 0.],
    [0., 1., 0., 0., 0., 0.],
    [0., 0., 1., 0., 0., 0.],
    [0., 0., 0., 1., 0., 0.],
    [0., 0., 0., 0., 1., 0.],
    [0., 0., 0., 0., 0., 1.],
];
fn read_frame(r: &mut impl Read) -> Result<[f32; 6], String> {
    let mut b = [0u8; 24];
    r.read_exact(&mut b)
        .map_err(|e| format!("read 5.1 PCM: {e}"))?;
    let a = std::array::from_fn(|c| f32::from_le_bytes(b[c * 4..c * 4 + 4].try_into().unwrap()));
    if a.iter().any(|x| !x.is_finite()) {
        return Err("nonfinite 5.1 PCM".into());
    }
    Ok(a)
}
fn write_frame(w: &mut impl Write, frame: [f32; 6]) -> Result<(), String> {
    let mut b = [0u8; 24];
    for (i, value) in frame.iter().enumerate() {
        if !value.is_finite() {
            return Err("surround processing produced non-finite PCM".into());
        }
        b[4 * i..4 * i + 4].copy_from_slice(&value.to_le_bytes());
    }
    w.write_all(&b).map_err(|e| format!("write 5.1 PCM: {e}"))
}

const CHANNEL_MASK: u32 = 0x60f; // FL, FR, FC, LFE, SL, SR, in WAVE bit order.

pub(super) struct Bus {
    f: File,
    frames: u64,
    path: PathBuf,
}
impl Bus {
    pub fn new(dir: &Path, frames: u64) -> Result<Self, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = dir.join(format!(
            "surround-bus-{}.f32le",
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let f = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        f.set_len(frames.checked_mul(24).ok_or("5.1 bus size overflow")?)
            .map_err(|e| e.to_string())?;
        Ok(Self { f, frames, path })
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
        reserve(BLOCK * 24)?;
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
    fn reader(&self) -> Result<BufReader<File>, String> {
        reserve(BLOCK * 24)?;
        Ok(BufReader::with_capacity(
            BLOCK * 24,
            File::open(&self.path).map_err(|e| e.to_string())?,
        ))
    }
    /// Read an exact six-channel float spool slice (no DSP or quantizer).
    pub(super) fn float_range(
        &self,
        range: std::ops::Range<u64>,
    ) -> Result<(u64, std::io::Take<File>), String> {
        if range.end > self.frames || range.end <= range.start {
            return Err("invalid float stem crop".into());
        }
        let bytes = (range.end - range.start)
            .checked_mul(24)
            .ok_or("float stem size overflow")?;
        let mut f = File::open(&self.path).map_err(|e| e.to_string())?;
        if f.metadata().map_err(|e| e.to_string())?.len()
            != self
                .frames
                .checked_mul(24)
                .ok_or("float spool size overflow")?
        {
            return Err("float stem spool has incorrect sample count".into());
        }
        f.seek(SeekFrom::Start(
            range
                .start
                .checked_mul(24)
                .ok_or("float stem offset overflow")?,
        ))
        .map_err(|e| e.to_string())?;
        Ok((bytes, f.take(bytes)))
    }
    pub fn release(self) -> Result<(), String> {
        drop(self.f);
        std::fs::remove_file(self.path).map_err(|e| e.to_string())
    }
    pub fn send(&self, to: &mut Bus, gain: &Gain, origin: u64) -> Result<(), String> {
        let mut r = self.reader()?;
        let constant = gain.keys.is_empty().then(|| gain.at(0) as f32);
        to.add(0, self.frames, &IDENTITY, 6, |i| {
            let x = read_frame(&mut r)?;
            let g = constant.unwrap_or_else(|| gain.at(origin + i) as f32);
            Ok(x.map(|x| x * g))
        })
    }
    /// Ordered continuous, latency-compensated FIRs (odd symmetric kernels).
    /// Zero padding belongs at the PROGRAM extent, not at a requested range.
    fn fir(&mut self, coeffs: &[f64], speaker: Option<usize>, dir: &Path) -> Result<(), String> {
        let mut next = Self::new(dir, self.frames)?;
        let rad = coeffs.len() / 2;
        reserve(coeffs.len() * size_of::<[f32; 6]>())?;
        let mut samples = VecDeque::with_capacity(coeffs.len());
        samples.resize(rad, [0f32; 6]);
        let mut r = self.reader()?;
        let mut fetched = 0u64;
        let mut read = || -> Result<[f32; 6], String> {
            if fetched >= self.frames {
                return Ok([0.; 6]);
            }
            fetched += 1;
            read_frame(&mut r)
        };
        for _ in 0..=rad {
            samples.push_back(read()?);
        }
        {
            reserve(BLOCK * 24)?;
            let mut w = BufWriter::with_capacity(BLOCK * 24, &mut next.f);
            for i in 0..self.frames {
                if i % BLOCK as u64 == 0 {
                    crate::guard::check();
                }
                let mut v = samples[rad];
                for ch in 0..6 {
                    if speaker.is_none_or(|k| k == ch) {
                        v[ch] = samples
                            .iter()
                            .zip(coeffs)
                            .map(|(v, &c)| v[ch] as f64 * c)
                            .sum::<f64>() as f32;
                    }
                }
                write_frame(&mut w, v)?;
                samples.pop_front();
                samples.push_back(read()?);
            }
            w.flush().map_err(|e| e.to_string())?;
        }
        drop(read);
        drop(r);
        let old = std::mem::replace(self, next);
        old.release()
    }
    fn compress(&mut self, c: &Compressor, key: Option<&Bus>, dir: &Path) -> Result<(), String> {
        if key.is_some_and(|k| k.frames != self.frames) {
            return Err("compressor key clock differs from signal clock".into());
        }
        let mut dynamics = Dynamics::new(c, self.frames)?;
        let mut input = self.reader()?;
        let mut key_reader = match key {
            Some(k) => k.reader()?,
            None => self.reader()?,
        };
        let mut next = Self::new(dir, self.frames)?;
        {
            reserve(BLOCK * 24)?;
            let mut out = BufWriter::with_capacity(BLOCK * 24, &mut next.f);
            for i in 0..self.frames {
                if i % BLOCK as u64 == 0 {
                    crate::guard::check();
                }
                let gain = dynamics.next_gain(|| read_frame(&mut key_reader))?;
                let x = read_frame(&mut input)?;
                write_frame(&mut out, x.map(|v| (v as f64 * gain) as f32))?;
            }
            out.flush().map_err(|e| e.to_string())?;
        }
        drop(input);
        drop(key_reader);
        let old = std::mem::replace(self, next);
        old.release()
    }
    fn noise_restore(&mut self, c: &NoiseRestore, origin: u64, dir: &Path) -> Result<(), String> {
        c.validate()?;
        if c.bypass() {
            return Ok(());
        }
        let local_start = c
            .noise_start_sample
            .checked_sub(origin)
            .ok_or("noise_restore profile begins before the programme span")?;
        let local_end = c
            .noise_end_sample
            .checked_sub(origin)
            .ok_or("noise_restore profile ends before the programme span")?;
        if local_end > self.frames {
            return Err("noise_restore profile extends outside the programme span".into());
        }
        let mut profile = self.reader()?;
        profile
            .seek(SeekFrom::Start(
                local_start
                    .checked_mul(24)
                    .ok_or("noise profile offset overflow")?,
            ))
            .map_err(|e| e.to_string())?;
        let mut restore = Restorer::learn(c, local_end - local_start, || read_frame(&mut profile))?;
        drop(profile);
        let mut input = self.reader()?;
        let mut next = Self::new(dir, self.frames)?;
        {
            reserve(BLOCK * 24)?;
            let mut out = BufWriter::with_capacity(BLOCK * 24, &mut next.f);
            restore.process(
                self.frames,
                || read_frame(&mut input),
                |x| write_frame(&mut out, x),
            )?;
            out.flush().map_err(|e| e.to_string())?;
        }
        drop(input);
        let old = std::mem::replace(self, next);
        old.release()
    }
    fn convolution(
        &mut self,
        p: &crate::model::Project,
        c: &Convolution,
        dir: &Path,
    ) -> Result<(), String> {
        let mut input = self.reader()?;
        let mut dry = self.reader()?;
        let mut next = Self::new(dir, self.frames)?;
        {
            reserve(BLOCK * 24)?;
            let mut out = BufWriter::with_capacity(BLOCK * 24, &mut next.f);
            super::convolution::process(
                p,
                c,
                self.frames,
                || read_frame(&mut input),
                || read_frame(&mut dry),
                |x| write_frame(&mut out, x),
            )?;
            out.flush().map_err(|e| e.to_string())?;
        }
        drop(input);
        drop(dry);
        let old = std::mem::replace(self, next);
        old.release()
    }
    fn spectral_repair(&mut self,c:&SpectralRepair,origin:u64,dir:&Path)->Result<(),String>{
        c.validate_span(origin,self.frames)?;
        if c.strokes.iter().all(|s|s.attenuation_db==0.){return Ok(());}
        let mut input=self.reader()?;
        let mut next=Self::new(dir,self.frames)?;
        {
            reserve(BLOCK*24)?;
            let mut out=BufWriter::with_capacity(BLOCK*24,&mut next.f);
            super::spectral_repair::process(c,origin,self.frames,||read_frame(&mut input),|x|write_frame(&mut out,x))?;
            out.flush().map_err(|e|e.to_string())?;
        }
        drop(input);let old=std::mem::replace(self,next);old.release()
    }
    fn waveform_repair(
        &mut self,
        c: &WaveformRepair,
        origin: u64,
        dir: &Path,
    ) -> Result<(), String> {
        let mut input = self.reader()?;
        let mut next = Self::new(dir, self.frames)?;
        {
            reserve(BLOCK * 24)?;
            let mut out = BufWriter::with_capacity(BLOCK * 24, &mut next.f);
            super::waveform_repair::process(
                c,
                origin,
                self.frames,
                || read_frame(&mut input),
                |x| write_frame(&mut out, x),
            )?;
            out.flush().map_err(|e| e.to_string())?;
        }
        drop(input);
        let old = std::mem::replace(self, next);
        old.release()
    }
    fn multiband(&mut self, c: &Multiband, dir: &Path) -> Result<(), String> {
        c.validate()?;
        if c.neutral() {
            return Ok(());
        }
        let count = c.bands.len();
        let active = c.bands.iter().filter(|b| !b.mute).count();
        let dynamics = c.bands.iter().any(|b| {
            !b.mute
                && b.compressor
                    .as_ref()
                    .is_some_and(|comp| comp.ratio != 1. || comp.makeup_db != 0.)
        });
        let pick = super::multiband::selected(c);
        let gains: Vec<_> = c
            .bands
            .iter()
            .map(|b| {
                if b.mute {
                    0.
                } else {
                    10f64.powf(b.gain_db / 20.)
                }
            })
            .collect();
        // Static band trims/mutes can stream directly into a replacement
        // bus. Dynamics require each audible split spool and one replacement
        // during compressor processing/rejoin. Never materialize muted bands.
        let extra = if dynamics { active + 1 } else { 1 };
        let disk = self
            .frames
            .checked_mul(24)
            .and_then(|v| v.checked_mul(extra as u64))
            .ok_or("multiband spool bytes overflow")?;
        if let Some(free) = super::stems::available_bytes(dir) {
            if disk > free {
                return Err(format!("disk_space_low: multiband needs {disk} additional spool bytes, only {free} available"));
            }
        }
        if !dynamics {
            let mut next = Self::new(dir, self.frames)?;
            {
                let mut input = self.reader()?;
                reserve(BLOCK * 24)?;
                let mut out = BufWriter::with_capacity(BLOCK * 24, &mut next.f);
                if active == 0 {
                    for i in 0..self.frames {
                        if i % 4096 == 0 {
                            crate::guard::check();
                        }
                        let x = read_frame(&mut input)?;
                        write_frame(
                            &mut out,
                            std::array::from_fn(|ch| if pick[ch] { 0. } else { x[ch] }),
                        )?;
                    }
                } else {
                    let original = std::cell::Cell::new([0f32; 6]);
                    let mut dry = self.reader()?;
                    let mut sum = [0.0f64; 6];
                    super::multiband::split(
                        c,
                        self.frames,
                        || read_frame(&mut input),
                        || {
                            let x = read_frame(&mut dry)?;
                            original.set(x);
                            Ok(x)
                        },
                        |k, x| {
                            for ch in 0..6 {
                                if pick[ch] {
                                    sum[ch] += x[ch] as f64 * gains[k];
                                }
                            }
                            if k + 1 == count {
                                let old = original.get();
                                write_frame(
                                    &mut out,
                                    std::array::from_fn(|ch| {
                                        if pick[ch] {
                                            sum[ch] as f32
                                        } else {
                                            old[ch]
                                        }
                                    }),
                                )?;
                                sum = [0.; 6];
                            }
                            Ok(())
                        },
                    )?;
                }
                out.flush().map_err(|e| e.to_string())?;
            }
            let old = std::mem::replace(self, next);
            return old.release();
        }
        let mut buses = Vec::with_capacity(count);
        for band in &c.bands {
            buses.push(if band.mute {
                None
            } else {
                Some(Self::new(dir, self.frames)?)
            });
        }
        {
            reserve(BLOCK * 24 * active)?;
            let mut writers = buses
                .iter_mut()
                .map(|b| {
                    b.as_mut()
                        .map(|b| BufWriter::with_capacity(BLOCK * 24, &mut b.f))
                })
                .collect::<Vec<_>>();
            let mut input = self.reader()?;
            let mut dry = self.reader()?;
            super::multiband::split(
                c,
                self.frames,
                || read_frame(&mut input),
                || read_frame(&mut dry),
                |k, x| {
                    if let Some(w) = &mut writers[k] {
                        write_frame(w, x)
                    } else {
                        Ok(())
                    }
                },
            )?;
            for w in writers.iter_mut().flatten() {
                w.flush().map_err(|e| e.to_string())?;
            }
        }
        for (band, bus) in c.bands.iter().zip(&mut buses) {
            if let (Some(comp), Some(bus)) = (&band.compressor, bus) {
                if comp.ratio != 1. || comp.makeup_db != 0. {
                    bus.compress(comp, None, dir)?;
                }
            }
        }
        let mut next = Self::new(dir, self.frames)?;
        {
            let mut readers = buses
                .iter()
                .map(|b| b.as_ref().map(Self::reader).transpose())
                .collect::<Result<Vec<_>, _>>()?;
            let mut input = self.reader()?;
            reserve(BLOCK * 24)?;
            let mut out = BufWriter::with_capacity(BLOCK * 24, &mut next.f);
            for i in 0..self.frames {
                if i % 4096 == 0 {
                    crate::guard::check();
                }
                let original = read_frame(&mut input)?;
                let mut sum = [0.0f64; 6];
                for (r, g) in readers.iter_mut().zip(&gains) {
                    if let Some(r) = r {
                        let v = read_frame(r)?;
                        for ch in 0..6 {
                            if pick[ch] {
                                sum[ch] += v[ch] as f64 * g;
                            }
                        }
                    }
                }
                write_frame(
                    &mut out,
                    std::array::from_fn(|ch| {
                        if pick[ch] {
                            sum[ch] as f32
                        } else {
                            original[ch]
                        }
                    }),
                )?;
            }
            out.flush().map_err(|e| e.to_string())?;
        }
        for b in buses.into_iter().flatten() {
            b.release()?;
        }
        let old = std::mem::replace(self, next);
        old.release()
    }
    #[cfg(test)]
    pub fn process(
        &mut self,
        stage: &Stage,
        origin: u64,
        dir: &Path,
        keys: &BTreeMap<String, Bus>,
    ) -> Result<(), String> {
        self.process_project(stage, origin, dir, keys, None)
    }
    pub fn process_project(
        &mut self,
        stage: &Stage,
        origin: u64,
        dir: &Path,
        keys: &BTreeMap<String, Bus>,
        project: Option<&crate::model::Project>,
    ) -> Result<(), String> {
        if stage.mute {
            self.f
                .set_len(0)
                .and_then(|_| self.f.set_len(self.frames * 24))
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        for insert in &stage.inserts {
            match insert {
                Insert::NoiseRestore(c) => self.noise_restore(c, origin, dir)?,
                Insert::WaveformRepair(c) => self.waveform_repair(c, origin, dir)?,
                Insert::SpectralRepair(c) => self.spectral_repair(c,origin,dir)?,
                Insert::Multiband(c) => self.multiband(c, dir)?,
                Insert::Convolution(c) => self.convolution(
                    project.ok_or("convolution requires the authored project")?,
                    c,
                    dir,
                )?,
                Insert::Compressor(c) => {
                    let key = c
                        .key_bus
                        .as_ref()
                        .map(|name| {
                            keys.get(name)
                                .ok_or_else(|| format!("compressor key bus '{name}' not processed"))
                        })
                        .transpose()?;
                    self.compress(c, key, dir)?
                }
                Insert::Fir { coeffs, speaker } => {
                    self.fir(coeffs, speaker.map(|s| s as usize), dir)?
                }
            }
        }
        if stage.gain.unity() && stage.channel_gain_db == [0.; 6] {
            return Ok(());
        }
        let channels = stage.channel_gain_db.map(|db| 10f64.powf(db / 20.));
        let constant = stage.gain.keys.is_empty().then(|| stage.gain.at(0));
        self.f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        reserve(BLOCK * 24)?;
        let mut b = vec![0u8; BLOCK * 24];
        let mut done = 0u64;
        while done < self.frames {
            crate::guard::check();
            let n = (self.frames - done).min(BLOCK as u64) as usize;
            let block = &mut b[..n * 24];
            let pos = done * 24;
            self.f.read_exact(block).map_err(|e| e.to_string())?;
            for (i, frame) in block.chunks_exact_mut(24).enumerate() {
                let g = constant.unwrap_or_else(|| stage.gain.at(origin + done + i as u64));
                for (ch, word) in frame.chunks_exact_mut(4).enumerate() {
                    let x = f32::from_le_bytes(word.try_into().unwrap()) as f64 * g * channels[ch];
                    let x = x as f32;
                    if !x.is_finite() {
                        return Err("surround stage produced nonfinite PCM".into());
                    }
                    word.copy_from_slice(&x.to_le_bytes());
                }
            }
            self.f
                .seek(SeekFrom::Start(pos))
                .and_then(|_| self.f.write_all(block))
                .map_err(|e| e.to_string())?;
            done += n as u64;
        }
        Ok(())
    }
    /// The final six-channel limiter has one gain history and linked peak
    /// detector. Replay all preceding samples; read future lookahead even
    /// across the requested output cut. Never limit a route in isolation.
    /// For a clip-resistant print without a limiter, fail rather than clip.
    /// Replay the exact existing programme-master limiter at its absolute
    /// time, then visit only the exported range. No per-chunk reset. This
    /// isolates the common mastering stream from the delivery gain/quantizer.
    pub(super) fn visit_final(
        &self,
        gain: f64,
        range: std::ops::Range<u64>,
        ceiling: Option<f64>,
        mut visit: impl FnMut([f64; 6]) -> Result<(), String>,
    ) -> Result<(), String> {
        if range.end > self.frames || range.end <= range.start {
            return Err("invalid master crop".into());
        }
        let mut input = self.reader()?;
        let mut ahead = self.reader()?;
        reserve(241 * size_of::<(u64, f64)>())?;
        let mut target = VecDeque::<(u64, f64)>::with_capacity(241);
        let limit = ceiling.map(|db| 10f64.powf(db / 20.));
        let mut next = 0u64;
        let mut applied = 1f64;
        let attack = 1. - (-3f64 / 240.).exp();
        let release = (-1f64 / (48000. * 0.08)).exp();
        let begin = if limit.is_some() { 0 } else { range.start };
        input
            .seek(SeekFrom::Start(begin * 24))
            .map_err(|e| e.to_string())?;
        for i in begin..range.end {
            if i % BLOCK as u64 == 0 {
                crate::guard::check();
            }
            let x = read_frame(&mut input)?;
            if let Some(ceil) = limit {
                if target.front().is_some_and(|(j, _)| *j < i) {
                    target.pop_front();
                }
                while next < (i + 241).min(self.frames) {
                    let hi = read_frame(&mut ahead)?
                        .iter()
                        .map(|v| v.abs() as f64 * gain)
                        .fold(0., f64::max);
                    let want = if hi > ceil { ceil / hi } else { 1. };
                    while target.back().is_some_and(|(_, v)| *v >= want) {
                        target.pop_back();
                    }
                    target.push_back((next, want));
                    next += 1;
                }
                let wanted = target.front().ok_or("surround limiter lookahead lost")?.1;
                applied = if wanted < applied {
                    applied + (wanted - applied) * attack
                } else {
                    wanted + (applied - wanted) * release
                };
            }
            if i < range.start {
                continue;
            }
            let mut linked = applied;
            if let Some(ceil) = limit {
                let hi = x
                    .iter()
                    .map(|v| v.abs() as f64 * gain * linked)
                    .fold(0., f64::max);
                if hi > ceil {
                    linked *= ceil / hi;
                }
            }
            let mut frame = x.map(|v| v as f64 * gain * linked);
            for (ch, v) in frame.iter_mut().enumerate() {
                if let Some(ceil) = limit {
                    if v.abs() <= ceil + 8. * f64::EPSILON {
                        *v = v.clamp(-ceil, ceil);
                    }
                }
                // An explicit normalize_gain contract may attenuate a finite
                // over-range RAW programme. No overflow can reach the writer.
                if !v.is_finite() || limit.is_some_and(|l| v.abs() > l) {
                    return Err(format!(
                        "surround master exceeds full scale on channel {}; lower output_gain_db",
                        ch + 1
                    ));
                }
            }
            visit(frame)?;
        }
        Ok(())
    }
    /// One scalar computed over the same complete, authored master
    /// programme for every delivery crop. The existing limiter stays
    /// inside visit_final, never re-driven by delivery gain.
    pub(super) fn peak_safe_gain(&self, gain: f64, ceiling: Option<f64>, contract: &Contract) -> Result<PeakSafe, String> {
        let mut b = CropPeakBound::new();
        self.visit_final(gain, 0..self.frames, ceiling, |x| b.push(x))?;
        b.finish(contract.max_true_peak_dbtp.ok_or("peak_safe ceiling missing")?)
    }
    fn verify_peak_safe_pcm24(path: &Path, frames: u64, expected_hash: &str) -> Result<Measurements, String> {
        let mut expected_header=Vec::new();
        header(&mut expected_header,frames).map_err(|e|e.to_string())?;
        let mut f=File::open(path).map_err(|e|e.to_string())?;
        let size=frames.checked_mul(18).and_then(|n|n.checked_add(expected_header.len() as u64)).ok_or("peak_safe WAVE size overflow")?;
        if f.metadata().map_err(|e|e.to_string())?.len()!=size{return Err("peak_safe reopened WAVE size mismatch".into())}
        let mut h=vec![0;expected_header.len()];
        f.read_exact(&mut h).map_err(|e|e.to_string())?;
        if h!=expected_header{return Err("peak_safe reopened WAVE header mismatch".into())}
        reserve(BLOCK*18)?;
        let mut buf=vec![0u8;BLOCK*18];
        let mut digest=Sha256::new();
        let mut meter=Meter::new(frames)?;
        let mut remaining=frames;
        while remaining>0 {
            crate::guard::check();
            let n=remaining.min(BLOCK as u64) as usize;
            let block=&mut buf[..n*18];
            f.read_exact(block).map_err(|e|e.to_string())?;
            digest.update(block);
            for words in block.chunks_exact(18) {
                meter.push(std::array::from_fn(|k|{
                    let w=&words[k*3..k*3+3];
                    i32::from_le_bytes([w[0],w[1],w[2],if w[2]&128==0{0}else{255}]) as f64/8388608.
                }))?;
            }
            remaining-=n as u64;
        }
        if digest.finish_hex()!=expected_hash{return Err("peak_safe reopened PCM24 digest mismatch".into())}
        meter.finish()
    }
    fn measure_raw(
        &self,
        gain: f64,
        range: std::ops::Range<u64>,
        ceiling: Option<f64>,
    ) -> Result<(Measurements, Vec<f64>), String> {
        let mut meter = Meter::new(range.end - range.start)?;
        self.visit_final(gain, range, ceiling, |f| meter.push(f))?;
        meter.finish_with_blocks()
    }
    fn write_quantized(
        &self,
        path: &Path,
        gain: f64,
        range: std::ops::Range<u64>,
        ceiling: Option<f64>,
        delivery_gain: f64,
        measure: bool,
        mut digest: Option<&mut Sha256>,
    ) -> Result<([f64; 6], bool, Option<Measurements>), String> {
        let frames = range.end - range.start;
        let mut meter = if measure {
            Some(Meter::new(frames)?)
        } else {
            None
        };
        reserve(BLOCK * 18)?;
        let mut dst =
            BufWriter::with_capacity(BLOCK * 18, File::create(path).map_err(|e| e.to_string())?);
        let rf64 = header(&mut dst, frames).map_err(|e| e.to_string())?;
        let mut peaks = [0f64; 6];
        self.visit_final(gain, range, ceiling, |v| {
            let mut frame = [0u8; 18];
            let mut actual = [0f64; 6];
            for ch in 0..6 {
                let sample = v[ch] * delivery_gain;
                if !sample.is_finite() || sample.abs() > 1. {
                    return Err(format!(
                        "surround master exceeds full scale on channel {}; lower output_gain_db",
                        ch + 1
                    ));
                }
                peaks[ch] = peaks[ch].max(sample.abs());
                let q = (sample * 8388608.).round().clamp(-8388608., 8388607.) as i32;
                frame[ch * 3..ch * 3 + 3].copy_from_slice(&q.to_le_bytes()[..3]);
                // These are EXACTLY the integer PCM values on disk, not
                // pre-quantizer values or a guessed metadata report.
                actual[ch] = q as f64 / 8388608.;
            }
            if let Some(m) = &mut meter {
                m.push(actual)?;
            }
            if let Some(d)=&mut digest { d.update(&frame); }
            dst.write_all(&frame)
                .map_err(|e| format!("write surround master: {e}"))
        })?;
        dst.flush().map_err(|e| e.to_string())?;
        dst.get_ref().sync_all().map_err(|e| e.to_string())?;
        let report = meter.map(Meter::finish).transpose()?;
        Ok((peaks, rf64, report))
    }
    /// Unchanged compatibility path for prints with no delivery contract.
    #[cfg(test)]
    pub fn finish_range(
        self,
        path: &Path,
        gain: f64,
        range: std::ops::Range<u64>,
        ceiling: Option<f64>,
    ) -> Result<([f64; 6], bool), String> {
        let (peak, rf64, _) = self.finish_delivery(path, gain, range, ceiling, None)?;
        Ok((peak, rf64))
    }
    pub fn finish_delivery(
        self,
        path: &Path,
        gain: f64,
        range: std::ops::Range<u64>,
        ceiling: Option<f64>,
        contract: Option<Contract>,
    ) -> Result<([f64; 6], bool, Option<Report>), String> {
        if range.end > self.frames || range.end <= range.start {
            return Err("invalid master crop".into());
        }
        let Some(contract) = contract else {
            let (peak, rf64, _) = self.write_quantized(path, gain, range, ceiling, 1., false, None)?;
            self.release()?;
            return Ok((peak, rf64, None));
        };
        if contract.mode == Mode::PeakSafe {
            let frames=range.end-range.start;
            let mut safe=self.peak_safe_gain(gain,ceiling,&contract)?;
            let mut digest=Sha256::new();
            let (peak,rf64,_)=self.write_quantized(path,gain,range,ceiling,safe.common_gain,false,Some(&mut digest))?;
            let hash=digest.finish_hex();
            let m=Self::verify_peak_safe_pcm24(path,frames,&hash)?;
            if contract.meets(&m)!=Some(true){return Err(contract.refusal(&m));}
            self.release()?;
            safe.pcm_sha256=Some(hash);
            return Ok((peak,rf64,Some(Report{contract,gain_db:safe.gain_db,target_met:Some(true),before_normalization:None,measurements:m,peak_safe:Some(safe)})));
        }
        if contract.mode != Mode::NormalizeGain {
            let (peak, rf64, m) = self.write_quantized(path, gain, range, ceiling, 1., true, None)?;
            let measurements = m.ok_or("missing final PCM measurements")?;
            let target_met = contract.meets(&measurements);
            if contract.mode == Mode::Verify && target_met != Some(true) {
                return Err(contract.refusal(&measurements));
            }
            self.release()?;
            return Ok((
                peak,
                rf64,
                Some(Report {
                    contract,
                    gain_db: 0.,
                    target_met,
                    before_normalization: None,
                    measurements,
                    peak_safe: None,
                }),
            ));
        }
        // One common scalar AFTER the authored master signal processing. In
        // particular, do not re-drive inserts or the limiter to chase a level.
        // The actual 24-bit output is independently remeasured, because a
        // uniform gain can change membership of the absolute loudness gate.
        let (before, blocks) = self.measure_raw(gain, range.clone(), ceiling)?;
        let target = contract
            .target_lufs
            .ok_or("normalize_gain target missing")?;
        let maximum = contract
            .max_true_peak_dbtp
            .ok_or("normalize_gain ceiling missing")?;
        let tp = before
            .true_peak_dbtp
            .ok_or("cannot normalize a silent surround programme")?;
        // Leave a tiny positive quantizer margin; final PCM measurement gates
        // actual conformance. +24/-96 dB are explicit bounded delivery trims.
        let upper = (maximum - tp - 0.001).min(24.);
        if upper < -96. {
            return Err(
                "normalization requires more than 96 dB attenuation; reduce the authored mix level"
                    .into(),
            );
        }
        let mut candidates = gain_candidates(blocks, target, -96., upper).into_iter();
        let mut db = candidates.next().ok_or(
            "normalize_gain requires a gated 400 ms programme block within the permitted common gain range"
        )?;
        let mut tried = [f64::NAN; 4];
        for attempt in 0..4 {
            tried[attempt] = db;
            let (peak, rf64, m) = self.write_quantized(
                path,
                gain,
                range.clone(),
                ceiling,
                10f64.powf(db / 20.),
                true,
                None,
            )?;
            let measurements = m.ok_or("missing normalized PCM measurements")?;
            if contract.meets(&measurements) == Some(true) {
                self.release()?;
                return Ok((
                    peak,
                    rf64,
                    Some(Report {
                        contract,
                        gain_db: db,
                        target_met: Some(true),
                        before_normalization: Some(before),
                        measurements,
                        peak_safe: None,
                    }),
                ));
            }
            let corrected = measurements.integrated_lufs.map(|actual| {
                let mut delta = target - actual;
                if let Some(peak) = measurements.true_peak_dbtp {
                    if peak > maximum {
                        delta = delta.min(maximum - peak - 0.001);
                    }
                }
                (db + delta).clamp(-96., upper)
            });
            let untried = |v: &f64| tried[..=attempt].iter().all(|p| (p - v).abs() >= 1e-7);
            // Prefer the local PCM-quantization correction on small errors;
            // otherwise try the next predicted raw interval. This cannot
            // accidentally cycle around an absolute-gate jump.
            let next = corrected
                .filter(|v| (v - db).abs() <= 0.02 && untried(v))
                .or_else(|| candidates.find(untried))
                .or_else(|| corrected.filter(untried));
            if attempt == 3 || next.is_none() {
                return Err(format!(
                    "cannot meet both delivery limits with a single common gain: {}",
                    contract.refusal(&measurements)
                ));
            }
            db = next.unwrap();
        }
        unreachable!()
    }
}
/// 24-bit WAVE_FORMAT_EXTENSIBLE; switch to RF64 before RIFF's 4 GiB ceiling.
pub(super) fn header(w: &mut impl Write, frames: u64) -> io::Result<bool> {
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

#[cfg(test)]
mod graph_bus_proof {
    use super::*;
    use crate::audio::surround_graph::{GainKey, Speaker};
    fn pcm(path: &Path) -> Vec<u8> {
        let b = std::fs::read(path).unwrap();
        assert_eq!(&b[..4], b"RIFF");
        b[68..].to_vec()
    }
    fn value(b: &[u8], i: usize, ch: usize) -> f64 {
        let p = (i * 6 + ch) * 3;
        let mut n = [0; 4];
        n[..3].copy_from_slice(&b[p..p + 3]);
        if n[2] & 128 != 0 {
            n[3] = 255;
        }
        i32::from_le_bytes(n) as f64 / 8388608.
    }
    #[test]
    fn disk_bus_rejects_session_limit_before_block_allocation() {
        let d =
            std::env::temp_dir().join(format!("kimo-surround-tiny-budget-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut bus = Bus::new(&d, 32).unwrap();
        let mut l = crate::resource_limits::current();
        l.memory_bytes = 32 * 1024;
        let scoped = crate::resource_limits::install(l);
        let mut read = false;
        let e = bus
            .add(0, 32, &IDENTITY, 6, |_| {
                read = true;
                Ok([0.; 6])
            })
            .unwrap_err();
        assert!(e.contains("audio resource limit"));
        assert!(!read);
        drop(scoped);
        bus.add(0, 32, &IDENTITY, 6, |_| Ok([0.25; 6])).unwrap();
        let path = d.join("master.wav");
        bus.finish_range(&path, 1., 0..32, None).unwrap();
        assert_eq!(value(&pcm(&path), 0, 0), 0.25);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn bus_graph_pre_master_cancellation_fir_ramp_and_range_state() {
        let d =
            std::env::temp_dir().join(format!("kimo-real-surround-graph-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let render = |range: std::ops::Range<u64>, file: &Path| {
            let mut above = Bus::new(&d, 9000).unwrap();
            let mut other = Bus::new(&d, 9000).unwrap();
            let mut master = Bus::new(&d, 9000).unwrap();
            above
                .add(0, 9000, &IDENTITY, 6, |i| {
                    let mut f = [0.; 6];
                    if i == 4096 {
                        f[0] = 1.5;
                    }
                    if i == 6010 {
                        f[0] = 1.5;
                        f[1] = 0.5;
                    }
                    Ok(f)
                })
                .unwrap();
            other
                .add(0, 9000, &IDENTITY, 6, |i| {
                    let mut f = [0.; 6];
                    if i == 4096 {
                        f[0] = -1.;
                    }
                    if i == 2000 || i == 4000 {
                        f[5] = 0.5;
                    }
                    Ok(f)
                })
                .unwrap();
            // This test uses the production disk accumulator including two buses.
            // Delay-compensated symmetric insert is applied after summation.
            other
                .process(
                    &Stage {
                        gain: Gain {
                            db: 0.,
                            keys: vec![
                                GainKey {
                                    sample: 2000,
                                    db: 0.,
                                },
                                GainKey {
                                    sample: 4000,
                                    db: 20. * 0.5f64.log10(),
                                },
                            ],
                        },
                        ..Default::default()
                    },
                    0,
                    &d,
                    &BTreeMap::new(),
                )
                .unwrap();
            // other[4096, FL] is now -.5. above 1.5 -> 1.0 before FIR.
            other.send(&mut above, &Gain::default(), 0).unwrap();
            above
                .process(
                    &Stage {
                        inserts: vec![Insert::Fir {
                            coeffs: vec![0.25, 0.5, 0.25],
                            speaker: Some(Speaker::FL),
                        }],
                        ..Default::default()
                    },
                    0,
                    &d,
                    &BTreeMap::new(),
                )
                .unwrap();
            above.send(&mut master, &Gain::default(), 0).unwrap();
            above.release().unwrap();
            other.release().unwrap();
            master
                .finish_range(file, 1., range, Some(20. * 0.5f64.log10()))
                .unwrap();
        };
        let whole = d.join("full.wav");
        render(0..9000, &whole);
        let b = pcm(&whole);
        assert_eq!(b.len(), 9000 * 18);
        // Previous .5 peak is untouched, center and group delay compensated.
        for (i, want) in [(4095, 0.25), (4096, 0.5), (4097, 0.25)] {
            assert!((value(&b, i, 0) - want).abs() < 2. / 8388608.);
        }
        assert!((value(&b, 2000, 5) - 0.5).abs() < 2. / 8388608.);
        assert!((value(&b, 4000, 5) - 0.25).abs() < 2. / 8388608.);
        assert!((value(&b, 6010, 0) - 0.5).abs() < 2. / 8388608.);
        assert!((value(&b, 6010, 1) - 1. / 3.).abs() < 2. / 8388608.);
        let a = d.join("crop.wav");
        render(3981..6000, &a);
        assert_eq!(pcm(&a), b[3981 * 18..6000 * 18]);
        let a = d.join("tail.wav");
        render(6000..7300, &a);
        assert_eq!(pcm(&a), b[6000 * 18..7300 * 18]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
#[cfg(test)]
mod delivery_tests {
    use super::*;
    fn fixture(dir: &Path, transient: bool) -> Bus {
        let n = 48000;
        let mut b = Bus::new(dir, n).unwrap();
        b.add(0, n, &IDENTITY, 6, |i| {
            let tone = (std::f64::consts::TAU * 1000. * i as f64 / 48000.).sin() as f32;
            Ok([
                tone * 0.025,
                0.,
                0.,
                if transient && i == n - 1 {
                    0.99
                } else {
                    tone * 0.12
                },
                0.,
                tone * 0.01,
            ])
        })
        .unwrap();
        b
    }
    #[test]
    fn normalization_lifts_subgate_programme_to_measurable_delivery() {
        let dir =
            std::env::temp_dir().join(format!("kimo-subgate-delivery-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("quiet-programme.wav");
        let n = 48000;
        let mut b = Bus::new(&dir, n).unwrap();
        b.add(0, n, &IDENTITY, 6, |i| {
            // Originally below -70 LUFS; within +24 dB it can legitimately
            // become an audible, conforming PCM programme at -54 LUFS.
            let tone = (std::f64::consts::TAU * 1000. * i as f64 / 48000.).sin() as f32;
            Ok([tone * 0.00025, 0., 0., 0., 0., 0.])
        })
        .unwrap();
        let (_, _, report) = b
            .finish_delivery(
                &path,
                1.,
                0..n,
                None,
                Some(Contract {
                    mode: Mode::NormalizeGain,
                    target_lufs: Some(-54.),
                    max_true_peak_dbtp: Some(-1.),
                    tolerance_lu: 0.02,
                }),
            )
            .unwrap();
        let report = report.unwrap();
        assert_eq!(report.target_met, Some(true));
        assert!(report
            .before_normalization
            .unwrap()
            .integrated_lufs
            .is_none());
        assert!((report.measurements.integrated_lufs.unwrap() + 54.).abs() <= 0.02);
        assert!(report.gain_db > 18. && report.gain_db < 24.);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn normalization_is_remeasured_from_actual_quantized_pcm_and_infeasible_peak_is_refused() {
        let dir =
            std::env::temp_dir().join(format!("kimo-wave-delivery-bus-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("normalized.wav");
        let rule = Contract {
            mode: Mode::NormalizeGain,
            target_lufs: Some(-23.),
            max_true_peak_dbtp: Some(-1.),
            tolerance_lu: 0.05,
        };
        let (_, _, report) = fixture(&dir, false)
            .finish_delivery(&file, 1., 0..48000, None, Some(rule.clone()))
            .unwrap();
        let report = report.unwrap();
        assert_eq!(report.target_met, Some(true));
        assert!(report.gain_db > 0.);
        let bytes = std::fs::read(&file).unwrap();
        assert_eq!(bytes.len(), 68 + 48000 * 18);
        let mut m = Meter::new(48000).unwrap();
        // Read back WAVE PCM24 with a completely separate integer decoder.
        for f in bytes[68..].chunks_exact(18) {
            let v = std::array::from_fn(|ch| {
                let s = &f[ch * 3..ch * 3 + 3];
                let high = if s[2] & 0x80 != 0 { 0xff } else { 0 };
                i32::from_le_bytes([s[0], s[1], s[2], high]) as f64 / 8388608.
            });
            m.push(v).unwrap();
        }
        let actual = m.finish().unwrap();
        assert_eq!(actual.integrated_lufs, report.measurements.integrated_lufs);
        assert_eq!(
            actual.true_peak_dbtp_per_channel,
            report.measurements.true_peak_dbtp_per_channel
        );
        let impossible = dir.join("infeasible.wav");
        let e = fixture(&dir, true)
            .finish_delivery(&impossible, 1., 0..48000, None, Some(rule))
            .unwrap_err();
        assert!(e.contains("cannot meet both delivery limits"), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod sidechain_tests {
    use super::*;
    use crate::audio::surround_graph::Detector;
    #[test]
    fn real_disk_bus_linked_key_rms_reduction_and_crop_pcm_oracle() {
        let dir =
            std::env::temp_dir().join(format!("kimo-sidechain-oracle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let n = 8800u64;
        let key: Vec<[f32; 6]> = (0..n)
            .map(|i| {
                let mut x = [0.; 6];
                if (1990..3190).contains(&i) || i == 5099 {
                    x[2] = 0.5;
                }
                x[3] = 0.7;
                x
            })
            .collect();
        let mut key_bus = Bus::new(&dir, n).unwrap();
        key_bus
            .add(0, n, &IDENTITY, 6, |i| Ok(key[i as usize]))
            .unwrap();
        let mut keys = BTreeMap::new();
        keys.insert("key".into(), key_bus);
        let c = Compressor {
            threshold_db: -20.,
            ratio: 4.,
            knee_db: 6.,
            attack_ms: 3.,
            release_ms: 30.,
            lookahead_ms: 2.5,
            detector: Detector::Rms,
            rms_ms: 4.,
            key_bus: Some("key".into()),
            ..Default::default()
        };
        let want = super::super::dynamics::tests::oracle(&c, &key);
        let input = [0.25, -0.125, 0.0625, 0.5, -0.25, 0.03125];
        let render = |range: std::ops::Range<u64>, file: &Path| {
            let mut b = Bus::new(&dir, n).unwrap();
            b.add(0, n, &IDENTITY, 6, |_| Ok(input)).unwrap();
            b.process(
                &Stage {
                    inserts: vec![Insert::Compressor(c.clone())],
                    ..Default::default()
                },
                0,
                &dir,
                &keys,
            )
            .unwrap();
            b.finish_range(file, 1., range, None).unwrap();
        };
        let full = dir.join("full.wav");
        render(0..n, &full);
        let bytes = std::fs::read(&full).unwrap();
        let data = &bytes[68..];
        for (i, frame) in data.chunks_exact(18).enumerate() {
            for ch in 0..6 {
                let b = &frame[3 * ch..3 * ch + 3];
                let high = if b[2] & 128 == 0 { 0 } else { 255 };
                let got = i32::from_le_bytes([b[0], b[1], b[2], high]) as f64 / 8388608.;
                assert!(
                    (got - input[ch] as f64 * want[i]).abs() < 1. / 8388608.,
                    "{i} {ch} {got}"
                );
            }
        }
        let cut = dir.join("crop.wav");
        render(2411..8003, &cut);
        assert_eq!(
            &std::fs::read(&cut).unwrap()[68..],
            &data[2411 * 18..8003 * 18]
        );
        for (_, b) in keys {
            b.release().unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod noise_bus_tests {
    use super::super::noise_restore::tests::{fixture, metrics};
    use super::*;
    fn floats(r: impl Read) -> Vec<[f32; 6]> {
        let mut r = r;
        let mut bytes = vec![];
        r.read_to_end(&mut bytes).unwrap();
        bytes
            .chunks_exact(24)
            .map(|b| {
                std::array::from_fn(|ch| {
                    f32::from_le_bytes(b[ch * 4..ch * 4 + 4].try_into().unwrap())
                })
            })
            .collect()
    }
    #[test]
    fn actual_disk_noise_restore_preserves_sample_extent_and_float_crop() {
        let dir =
            std::env::temp_dir().join(format!("kimo-noise-restore-spool-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (input, clean, c) = fixture();
        let n = input.len() as u64;
        let mut b = Bus::new(&dir, n).unwrap();
        b.add(0, n, &IDENTITY, 6, |i| Ok(input[i as usize]))
            .unwrap();
        let stage = Stage {
            inserts: vec![Insert::NoiseRestore(c.clone())],
            ..Default::default()
        };
        b.process(&stage, 0, &dir, &BTreeMap::new()).unwrap();
        let (len, r) = b.float_range(0..n).unwrap();
        assert_eq!(len, n * 24);
        let restored = floats(r);
        assert_eq!(restored.len(), input.len());
        let (noise, snr, tone) = metrics(&input, &restored, &clean);
        assert!(noise > 10. && snr > 8. && tone.abs() < 0.5);
        let (_, r) = b.float_range(38001..63003).unwrap();
        assert_eq!(floats(r), restored[38001..63003]);
        b.release().unwrap();
        let mut dry = Bus::new(&dir, n).unwrap();
        dry.add(0, n, &IDENTITY, 6, |i| Ok(input[i as usize]))
            .unwrap();
        let off = Stage {
            inserts: vec![Insert::NoiseRestore(NoiseRestore {
                strength: 0.,
                ..c.clone()
            })],
            ..Default::default()
        };
        dry.process(&off, 0, &dir, &BTreeMap::new()).unwrap();
        assert_eq!(floats(dry.float_range(0..n).unwrap().1), input);
        let invalid = Stage {
            inserts: vec![Insert::NoiseRestore(NoiseRestore {
                noise_start_sample: n - 1,
                noise_end_sample: n + 24000,
                ..c
            })],
            ..Default::default()
        };
        assert!(dry
            .process(&invalid, 0, &dir, &BTreeMap::new())
            .unwrap_err()
            .contains("outside"));
        assert_eq!(floats(dry.float_range(0..n).unwrap().1), input);
        dry.release().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod waveform_repair_bus_tests {
    use super::*;
    use crate::audio::surround_graph::{RepairRegion, Speaker};
    #[test]
    fn actual_disk_bus_repairs_only_marked_float_samples() {
        let dir = std::env::temp_dir().join(format!(
            "kimo-repair-bus-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let frames = 5000u64;
        let mut b = Bus::new(&dir, frames).unwrap();
        b.add(0, frames, &IDENTITY, 6, |i| {
            Ok([
                if (2400..2420).contains(&i) {
                    1.5
                } else {
                    0.125
                },
                -0.25,
                0.,
                0.,
                0.,
                0.25,
            ])
        })
        .unwrap();
        let stage = Stage {
            inserts: vec![Insert::WaveformRepair(WaveformRepair {
                regions: vec![RepairRegion {
                    start_sample: 2400,
                    end_sample: 2420,
                }],
                context_samples: 512,
                predictor_order: 16,
                speakers: vec![Speaker::FL],
            })],
            ..Default::default()
        };
        b.process(&stage, 0, &dir, &BTreeMap::new()).unwrap();
        let mut r = b.reader().unwrap();
        for _ in 0..frames {
            assert_eq!(
                read_frame(&mut r).unwrap(),
                [0.125, -0.25, 0., 0., 0., 0.25]
            );
        }
        drop(r);
        b.release().unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}

#[cfg(test)]
mod multiband_bus_tests {
    use super::*;
    use crate::audio::surround_graph::{Band, Detector, Speaker};
    #[test]
    fn actual_disk_multiband_compares_independent_compressor_oracle_and_unaffected_channels() {
        let dir = std::env::temp_dir().join(format!(
            "kimo-multiband-bus-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let n = 3300usize;
        let x: Vec<[f32; 6]> = (0..n)
            .map(|i| {
                let t = i as f64 * std::f64::consts::TAU / 48000.;
                let a = (0.13 * (1800. * t).sin() + 0.32 * (8000. * t).cos()) as f32;
                [a, -0.5 * a, 0.25, 0.375, 0., -0.125]
            })
            .collect();
        let comp = Compressor {
            threshold_db: -22.,
            ratio: 3.,
            knee_db: 2.,
            attack_ms: 0.2,
            release_ms: 5.,
            lookahead_ms: 1.,
            detector: Detector::Rms,
            rms_ms: 2.,
            detector_speakers: vec![Speaker::FL],
            ..Default::default()
        };
        let mut c = Multiband {
            crossovers_hz: vec![5000., 13000.],
            taps: 257,
            bands: vec![Band::default(); 3],
            speakers: vec![Speaker::FL, Speaker::FR],
        };
        // First prove exact neutral bypass, then actual independently
        // computed band dynamics and post-compression gain on the disk bus.
        let mut b = Bus::new(&dir, n as u64).unwrap();
        b.add(0, n as u64, &IDENTITY, 6, |i| Ok(x[i as usize]))
            .unwrap();
        let mut stage = Stage {
            inserts: vec![Insert::Multiband(c.clone())],
            ..Default::default()
        };
        b.process(&stage, 0, &dir, &BTreeMap::new()).unwrap();
        {
            let mut r = b.reader().unwrap();
            for f in &x {
                assert_eq!(read_frame(&mut r).unwrap(), *f);
            }
        }
        let split = super::super::multiband::tests::bands(&x, &c);
        // Static solo and all-muted dispatch use one streaming output,
        // never creating unnecessary per-band disk spools.
        let mut solo = Bus::new(&dir, n as u64).unwrap();
        solo.add(0, n as u64, &IDENTITY, 6, |i| Ok(x[i as usize]))
            .unwrap();
        let mut sc = c.clone();
        sc.bands[1].mute = true;
        sc.bands[2].mute = true;
        let mut solo_stage = Stage {
            inserts: vec![Insert::Multiband(sc.clone())],
            ..Default::default()
        };
        solo.process(&solo_stage, 0, &dir, &BTreeMap::new())
            .unwrap();
        {
            let mut reader = solo.reader().unwrap();
            for i in 0..n {
                let actual = read_frame(&mut reader).unwrap();
                for ch in 0..6 {
                    let expected = if ch < 2 { split[0][i][ch] } else { x[i][ch] };
                    assert_eq!(actual[ch], expected);
                }
            }
        }
        sc.bands[0].mute = true;
        solo_stage.inserts = vec![Insert::Multiband(sc)];
        solo.process(&solo_stage, 0, &dir, &BTreeMap::new())
            .unwrap();
        {
            let mut r = solo.reader().unwrap();
            for f in &x {
                assert_eq!(
                    read_frame(&mut r).unwrap(),
                    [0., 0., f[2], f[3], f[4], f[5]]
                );
            }
        }
        solo.release().unwrap();
        c.bands[1].compressor = Some(comp.clone());
        c.bands[2].gain_db = -6.;
        let dynamics = super::super::dynamics::tests::oracle(&comp, &split[1]);
        stage.inserts = vec![Insert::Multiband(c)];
        b.process(&stage, 0, &dir, &BTreeMap::new()).unwrap();
        let mut r = b.reader().unwrap();
        let mut maximum = 0.0f64;
        for i in 0..n {
            let y = read_frame(&mut r).unwrap();
            for ch in 0..6 {
                let want = if ch < 2 {
                    (split[0][i][ch] as f64
                        + (split[1][i][ch] as f64 * dynamics[i]) as f32 as f64
                        + split[2][i][ch] as f64 * 10f64.powf(-6. / 20.)) as f32
                } else {
                    x[i][ch]
                };
                maximum = maximum.max((want as f64 - y[ch] as f64).abs());
                if ch >= 2 {
                    assert_eq!(y[ch].to_bits(), x[i][ch].to_bits());
                }
            }
            assert!((y[1] + 0.5 * y[0]).abs() < 1e-6);
        }
        eprintln!("disk crossover + linked dynamics max scalar error {maximum:e}");
        assert!(maximum < 1e-7);
        drop(r);
        b.release().unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
